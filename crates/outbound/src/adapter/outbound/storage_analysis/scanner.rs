use super::{
    index::{Observation, StorageIndex},
    native, worktree,
};
use crate::domain::storage_analysis::*;
use anyhow::{Result, anyhow};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

enum Event {
    Entry(Observation),
    Issue(i64, StorageIssue),
    Done(i64),
}

pub(super) struct ScanControl<'a> {
    pub root_volume_binding: native::RootVolumeBinding,
    pub cancelled: &'a AtomicBool,
    pub progress: &'a (dyn Fn(ScanProgress) + Sync),
    pub runtime_probe: Option<&'a super::StorageRuntimeProbe>,
    pub scheduling: &'a std::sync::Mutex<super::live::ScanSchedulingState>,
    /// The disk of the index has too little space for a larger index.
    pub low_space: &'a dyn Fn() -> bool,
}
/// The live readers see a commit. More commits write the same pages again.
const COMMIT_EVENTS: u32 = 4096;
const COMMIT_AFTER: Duration = Duration::from_millis(500);
const SPACE_CHECK: Duration = Duration::from_secs(1);
pub(super) fn scan(
    db: &mut StorageIndex,
    root: &Path,
    index_root: &Path,
    request: &ScanRequest,
    control: ScanControl<'_>,
) -> Result<()> {
    let ScanControl {
        root_volume_binding,
        cancelled,
        progress,
        runtime_probe,
        scheduling,
        low_space,
    } = control;
    let root = fs::canonicalize(root)?;
    let index_root = fs::canonicalize(index_root)?;
    // Scanned paths keep the spelling of the volume root (`C:\`), not the canonical one (`\\?\C:\`).
    let index_root = match index_root.strip_prefix(&root) {
        Ok(inside) => db.path("n1")?.join(inside),
        Err(_) => index_root,
    };
    let root_meta = native::metadata(&root, &root, None)?;
    if root_meta.issue.is_some() || !root_meta.directory {
        return Err(anyhow!("storage_unverified_root"));
    }
    native::verify_root_volume(&root, &root_meta, &request.volume_id, root_volume_binding)?;
    db.conn.execute(
        "UPDATE nodes SET object_key=?1 WHERE id=1",
        [root_meta.identity.clone()],
    )?;
    let volume = root_meta.volume.clone();
    let mut snapshot = db.snapshot()?;
    let abort = AtomicBool::new(false);
    let mut last = Instant::now();
    let mut first_file_reported = false;
    let mut since_commit = 0_u32;
    let mut committed = Instant::now();
    let mut space_checked: Option<Instant> = None;
    progress(ScanProgress {
        volume_id: request.volume_id.clone(),
        snapshot_id: snapshot.id.clone(),
        files_scanned: 0,
        directories_scanned: 0,
        known_allocated_bytes: "0".into(),
        state: StorageState::Running,
    });
    loop {
        if cancelled.load(Ordering::Acquire) {
            #[cfg(test)]
            super::live::record_cancel(scheduling);
            break;
        }
        if space_checked.is_none_or(|at| at.elapsed() >= SPACE_CHECK) {
            if low_space() {
                end_transaction(db, "ROLLBACK")?;
                return Err(anyhow!("storage_low_space"));
            }
            space_checked = Some(Instant::now());
        }
        if db.conn.is_autocommit() {
            db.conn.execute_batch("BEGIN IMMEDIATE")?;
        }
        let batch = super::live::select_batch(db, scheduling, request.options.concurrency)?;
        if batch.is_empty() {
            break;
        }
        let outcome = std::thread::scope(|scope| -> Result<()> {
            let (tx, rx) = sync_channel::<Event>(128);
            for (id, path) in batch {
                if cancelled.load(Ordering::Acquire) {
                    #[cfg(test)]
                    super::live::record_cancel(scheduling);
                    break;
                }
                let tx = tx.clone();
                let root = &root;
                let excluded = &index_root;
                let volume = &volume;
                let abort = &abort;
                scope.spawn(move || {
                    enumerate(
                        id,
                        path,
                        EnumerationContext {
                            root,
                            excluded,
                            volume,
                            cancelled,
                            abort,
                        },
                        tx,
                    )
                });
                #[cfg(test)]
                super::live::record_dispatch(scheduling, cancelled.load(Ordering::Acquire));
            }
            drop(tx);
            let mut failure = None;
            for event in rx {
                if failure.is_some() {
                    continue;
                }
                let write = match event {
                    Event::Entry(o) => {
                        if !o.directory {
                            snapshot.files_scanned += 1;
                        }
                        db.record(o).map(|_| ())
                    }
                    Event::Issue(id, issue) => db.mark_issue(id, issue),
                    Event::Done(id) => {
                        snapshot.directories_scanned += 1;
                        db.visited(id)
                    }
                };
                if let Err(error) = write {
                    abort.store(true, Ordering::Release);
                    failure = Some(error);
                }
                since_commit += 1;
                let first_file = !first_file_reported && snapshot.files_scanned > 0;
                if failure.is_none()
                    && (first_file
                        || since_commit >= COMMIT_EVENTS
                        || committed.elapsed() >= COMMIT_AFTER)
                {
                    let commit = db.save_snapshot(&snapshot).and_then(|_| {
                        db.conn
                            .execute_batch("COMMIT; BEGIN IMMEDIATE")
                            .map_err(Into::into)
                    });
                    if let Err(error) = commit {
                        abort.store(true, Ordering::Release);
                        failure = Some(error);
                    }
                    since_commit = 0;
                    committed = Instant::now();
                }
                if first_file || last.elapsed() >= Duration::from_millis(200) {
                    first_file_reported |= first_file;
                    progress(ScanProgress {
                        volume_id: request.volume_id.clone(),
                        snapshot_id: snapshot.id.clone(),
                        files_scanned: snapshot.files_scanned,
                        directories_scanned: snapshot.directories_scanned,
                        known_allocated_bytes: db.known_total.get().to_string(),
                        state: if cancelled.load(Ordering::Acquire) {
                            StorageState::Cancelled
                        } else {
                            StorageState::Running
                        },
                    });
                    last = Instant::now();
                }
            }
            if let Some(error) = failure {
                Err(error)
            } else {
                Ok(())
            }
        });
        if let Err(error) = outcome {
            let _ = end_transaction(db, "ROLLBACK");
            return Err(error);
        }
    }
    db.save_snapshot(&snapshot)?;
    end_transaction(db, "COMMIT")?;
    if cancelled.load(Ordering::Acquire) {
        // The host drops a cancelled result, so its sums stay unknown.
        db.conn
            .execute("UPDATE nodes SET unknown=1 WHERE kind='directory'", [])?;
    } else {
        db.aggregate()?;
        worktree::annotate(db, cancelled, runtime_probe)?;
    }
    let partial: bool = db
        .conn
        .query_row("SELECT unknown FROM nodes WHERE id=1", [], |r| r.get(0))?;
    snapshot.state = if cancelled.load(Ordering::Acquire) {
        StorageState::Cancelled
    } else if partial {
        StorageState::Partial
    } else {
        StorageState::Complete
    };
    snapshot.finished_at = Some(chrono::Utc::now().to_rfc3339());
    if partial {
        snapshot.issues.push(StorageIssue::one(
            "partial_observation",
            "Some paths or allocations could not be verified; inspect node reasons",
        ));
    }
    db.make_durable()?;
    db.save_snapshot(&snapshot)?;
    progress(ScanProgress {
        volume_id: request.volume_id.clone(),
        snapshot_id: snapshot.id.clone(),
        files_scanned: snapshot.files_scanned,
        directories_scanned: snapshot.directories_scanned,
        known_allocated_bytes: db.known_total.get().to_string(),
        state: snapshot.state,
    });
    Ok(())
}
fn end_transaction(db: &StorageIndex, how: &str) -> Result<()> {
    if !db.conn.is_autocommit() {
        db.conn.execute_batch(how)?;
    }
    Ok(())
}
fn stopped(cancelled: &AtomicBool, abort: &AtomicBool) -> bool {
    cancelled.load(Ordering::Acquire) || abort.load(Ordering::Acquire)
}
struct EnumerationContext<'a> {
    root: &'a Path,
    excluded: &'a Path,
    volume: &'a str,
    cancelled: &'a AtomicBool,
    abort: &'a AtomicBool,
}
fn enumerate(id: i64, path: PathBuf, context: EnumerationContext<'_>, tx: SyncSender<Event>) {
    let EnumerationContext {
        root,
        excluded,
        volume,
        cancelled,
        abort,
    } = context;
    if stopped(cancelled, abort) {
        return;
    }
    let handle = match native::metadata(&path, root, Some(volume)) {
        Ok(meta) if meta.directory && meta.issue.is_none() => meta,
        Ok(meta) => {
            let _ = tx.send(Event::Issue(
                id,
                meta.issue
                    .unwrap_or_else(|| StorageIssue::one("path_changed", "Directory was replaced")),
            ));
            let _ = tx.send(Event::Done(id));
            return;
        }
        Err(error) => {
            let _ = tx.send(Event::Issue(id, native::classify_error(&error)));
            let _ = tx.send(Event::Done(id));
            return;
        }
    };
    let entries = match fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(error) => {
            let _ = tx.send(Event::Issue(id, native::classify_error(&error.into())));
            let _ = tx.send(Event::Done(id));
            return;
        }
    };
    for entry in entries {
        if stopped(cancelled, abort) {
            return;
        }
        let entry = match entry {
            Ok(e) => e,
            Err(error) => {
                let _ = tx.send(Event::Issue(id, native::classify_error(&error.into())));
                continue;
            }
        };
        let child = entry.path();
        // Exclude the whole private index directory including journals, temporary files and other jobs.
        if child == excluded || child.starts_with(excluded) || native::repeats_volume(&child) {
            continue;
        }
        let meta = match native::metadata(&child, root, Some(volume)) {
            Ok(meta) => meta,
            Err(_) if native::is_mount_point(&child) => continue,
            Err(error) => {
                let _ = tx.send(Event::Issue(id, native::classify_error(&error)));
                continue;
            }
        };
        let observation = Observation {
            parent: id,
            name: entry.file_name().to_string_lossy().into_owned(),
            path: child,
            directory: meta.directory,
            logical: if meta.directory { 0 } else { meta.logical },
            allocated: meta.allocated,
            identity: meta.identity,
            one_path: meta.one_path,
            issue: meta.issue,
        };
        if tx.send(Event::Entry(observation)).is_err() {
            return;
        }
    }
    drop(handle);
    let _ = tx.send(Event::Done(id));
}
