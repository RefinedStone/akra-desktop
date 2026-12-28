use super::index::{Observation, StorageIndex};
use super::*;
use crate::domain::storage_analysis::hotspots::should_expand;
use rusqlite::Connection;
use std::{fs, sync::atomic::Ordering};

struct Fixture {
    base: PathBuf,
    source: PathBuf,
    index: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let base =
            std::env::temp_dir().join(format!("akra-storage-test-{}", rand::random::<u64>()));
        let source = base.join("source");
        let index = base.join("indexes");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&index).unwrap();
        Self {
            base,
            source,
            index,
        }
    }
    fn adapter(&self) -> NativeStorageAnalysisAdapter {
        NativeStorageAnalysisAdapter::fixture(self.index.clone(), self.source.clone())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}
fn query(id: &str, node: &str) -> StorageQuery {
    StorageQuery {
        snapshot_id: id.into(),
        node_id: node.into(),
        limit: 100,
        cursor: None,
        sort: StorageSort::AllocatedDesc,
        name_filter: None,
        extension_filter: None,
        recursive: false,
        scope_root_id: None,
    }
}
fn request(id: &str) -> ScanRequest {
    ScanRequest {
        job_id: id.into(),
        volume_id: "fixture-volume".into(),
        options: ScanOptions { concurrency: 2 },
    }
}
pub(super) fn run(adapter: &NativeStorageAnalysisAdapter, id: &str) -> StorageSnapshot {
    adapter
        .scan(&request(id), &AtomicBool::new(false), &|_| {})
        .unwrap()
}

#[test]
fn storage_analysis_real_metadata_hardlinks_and_no_reenumeration() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.source.join("branch")).unwrap();
    fs::write(fixture.source.join("a.bin"), vec![1_u8; 8192]).unwrap();
    fs::write(fixture.source.join("branch/b.bin"), vec![2_u8; 4096]).unwrap();
    fs::hard_link(
        fixture.source.join("a.bin"),
        fixture.source.join("branch/link.bin"),
    )
    .unwrap();
    let adapter = fixture.adapter();
    let s = run(&adapter, "fixture");
    assert_eq!(s.state, StorageState::Complete);
    assert_eq!(s.files_scanned, 3);
    let root = adapter.get_node("fixture", "n1", None).unwrap();
    let page = adapter.list_children(&query("fixture", "n1")).unwrap();
    let total: u64 = page.items.iter().map(StorageNode::known_bytes).sum();
    assert_eq!(root.known_bytes(), total);
    assert_eq!(root.logical_bytes, "12288");
    assert_eq!(
        page.items
            .iter()
            .map(|n| n.logical_bytes.parse::<u64>().unwrap())
            .sum::<u64>(),
        12288
    );
    assert!(
        page.items
            .iter()
            .any(|n| n.kind == StorageNodeKind::SharedFiles)
    );
    // Only a file with a second path needs a place in the table of shared files.
    let shared: i64 = Connection::open(fixture.index.join("fixture/index.sqlite3"))
        .unwrap()
        .query_row("SELECT count(*) FROM objects", [], |r| r.get(0))
        .unwrap();
    assert_eq!(shared, 1);
    let mut all = query("fixture", "n1");
    all.recursive = true;
    let files = adapter.list_files(&all).unwrap().items;
    let owner = |name: &str| {
        let file = files.iter().find(|n| n.name == name).unwrap();
        let folder = file.parent_id.clone().unwrap();
        (file.allocation_owner_id.clone().unwrap(), folder)
    };
    let (alone, its_folder) = owner("b.bin");
    assert_eq!(alone, its_folder);
    assert_eq!(owner("link.bin").0, "n1");
    // Removing original content cannot affect frozen query results or cause a second traversal.
    fs::remove_dir_all(&fixture.source).unwrap();
    let again = adapter.list_children(&query("fixture", "n1")).unwrap();
    assert_eq!(again, page);
    let mut files = query("fixture", "n1");
    files.recursive = true;
    assert_eq!(adapter.list_files(&files).unwrap().items.len(), 3);
    adapter.cleanup("fixture").unwrap();
    assert!(!fixture.index.join("fixture").exists());
}

#[test]
fn storage_analysis_counts_a_file_that_moves_during_the_scan_once() {
    let f = Fixture::new();
    let mut db = synthetic(&f, "moved");
    let seen = |parent, name: &str, bytes, identity: &str| {
        db.record(Observation {
            parent,
            name: name.into(),
            path: name.into(),
            directory: false,
            logical: bytes,
            allocated: Some(bytes),
            identity: Some(identity.into()),
            one_path: true,
            issue: None,
        })
        .unwrap();
    };
    let (from, to) = (directory(&db, 1, "from"), directory(&db, 1, "to"));
    seen(from, "stays", 100, "stays");
    seen(from, "old-name", 4096, "moves");
    seen(to, "new-name", 4096, "moves");
    seen(from, "small", 10, "grows");
    seen(to, "large", 20, "grows");
    finish(&mut db);
    assert_eq!(db.known_total.get(), 4196);
    let root = db.get_node("n1", None).unwrap();
    assert_eq!(root.known_bytes(), 4196);
    assert!(root.issues.iter().any(|i| i.code == "metadata_changed"));
    let known = |id| db.get_node(&format!("n{id}"), None).unwrap().known_bytes();
    assert_eq!((known(from), known(to)), (100, 0));
}

#[test]
fn storage_analysis_stops_before_the_disk_is_full() {
    static READS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let fixture = Fixture::new();
    for name in 0..400 {
        fs::write(fixture.source.join(format!("{name}.bin")), "").unwrap();
    }
    let mut adapter = fixture.adapter();
    // Another program takes the space after the first file.
    adapter.free_bytes = |_| match READS.fetch_add(1, Ordering::Relaxed) {
        0 => Some(u64::MAX),
        _ => Some(MIN_FREE_BYTES),
    };
    let error = adapter
        .scan(&request("full"), &AtomicBool::new(false), &|_| {})
        .unwrap_err();
    assert_eq!(error.to_string(), "storage_low_space");
    let written: i64 = Connection::open(fixture.index.join("full/index.sqlite3"))
        .unwrap()
        .query_row("SELECT count(*) FROM nodes WHERE kind='file'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(written < 400, "{written}");
    // The host removes the index of a failed scan.
    adapter.cleanup("full").unwrap();
    assert!(!fixture.index.join("full").exists());
}

#[test]
fn storage_analysis_paging_scope_and_cursor_are_bound() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.source.join("private")).unwrap();
    for name in ["a.bin", "b.bin", "c.txt"] {
        fs::write(fixture.source.join(name), [0; 4096]).unwrap();
    }
    fs::write(fixture.source.join("private/secret.txt"), [0; 4096]).unwrap();
    let adapter = fixture.adapter();
    run(&adapter, "pages");
    let mut q = query("pages", "n1");
    q.limit = 1;
    let first = adapter.list_files(&q).unwrap();
    q.cursor = first.next_cursor.clone();
    let second = adapter.list_files(&q).unwrap();
    assert_ne!(first.items[0].id, second.items[0].id);
    q.sort = StorageSort::Name;
    assert!(adapter.list_files(&q).is_err());
    let private = adapter
        .list_children(&query("pages", "n1"))
        .unwrap()
        .items
        .into_iter()
        .find(|n| n.name == "private")
        .unwrap();
    let scoped = adapter
        .get_node("pages", &private.id, Some(&private.id))
        .unwrap();
    assert!(scoped.parent_id.is_none());
    assert!(scoped.ratio.denominator_bytes.is_none());
    assert!(adapter.get_node("pages", "n1", Some(&private.id)).is_err());
    assert!(!adapter.is_descendant("pages", "n1", &private.id).unwrap());
    assert!(
        adapter
            .get_node("pages", "n9999", Some(&private.id))
            .is_err()
    );
}

#[test]
fn storage_analysis_cancel_before_dispatch_never_enumerates() {
    let fixture = Fixture::new();
    fs::write(fixture.source.join("file"), [0; 4096]).unwrap();
    let adapter = fixture.adapter();
    let cancelled = AtomicBool::new(true);
    let s = adapter
        .scan(&request("cancel"), &cancelled, &|_| {})
        .unwrap();
    assert_eq!(s.state, StorageState::Cancelled);
    assert_eq!(s.files_scanned, 0);
    assert_eq!(s.directories_scanned, 0);
    assert_eq!(
        adapter.get_node("cancel", "n1", None).unwrap().state,
        StorageState::Partial
    );
}
fn directory(db: &StorageIndex, parent: i64, name: &str) -> i64 {
    db.record(Observation {
        parent,
        name: name.into(),
        path: PathBuf::from(name),
        directory: true,
        logical: 0,
        allocated: Some(0),
        identity: Some(name.into()),
        one_path: false,
        issue: None,
    })
    .unwrap()
}
fn file(db: &StorageIndex, parent: i64, name: &str, bytes: u64, identity: &str) -> i64 {
    db.record(Observation {
        parent,
        name: name.into(),
        path: PathBuf::from(name),
        directory: false,
        logical: bytes,
        allocated: Some(bytes),
        identity: Some(identity.into()),
        one_path: false,
        issue: None,
    })
    .unwrap()
}
fn synthetic(fixture: &Fixture, id: &str) -> StorageIndex {
    let dir = fixture.index.join(id);
    fs::create_dir(&dir).unwrap();
    StorageIndex::create(
        &dir,
        id,
        &StorageVolume {
            capacity_bytes: None,
            available_bytes: None,
            id: "fixture-volume".into(),
            label: "fixture".into(),
            root_path: fixture.source.to_string_lossy().into_owned(),
            kind: "fixture".into(),
            supported: true,
        },
    )
    .unwrap()
}
fn finish(db: &mut StorageIndex) {
    db.conn.execute("UPDATE nodes SET pending=0", []).unwrap();
    db.aggregate().unwrap();
    db.finish(StorageState::Complete, None).unwrap();
}

#[test]
fn storage_analysis_hardlink_lca_is_independent_of_all_discovery_orders() {
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let f = Fixture::new();
        let mut db = synthetic(&f, "lca");
        let a = directory(&db, 1, "A");
        let b = directory(&db, a, "B");
        let c = directory(&db, 1, "C");
        let parents = [a, b, c];
        for i in order {
            file(&db, parents[i], &format!("link{i}"), 4096, "same-file");
        }
        finish(&mut db);
        assert_eq!(db.get_node("n1", None).unwrap().known_bytes(), 4096);
        assert_eq!(
            db.get_node(&format!("n{a}"), None).unwrap().known_bytes(),
            0
        );
        assert_eq!(
            db.get_node(&format!("n{b}"), None).unwrap().known_bytes(),
            0
        );
        let children = db.page(&query("lca", "n1"), false).unwrap();
        assert_eq!(
            children
                .items
                .iter()
                .filter(|n| n.kind == StorageNodeKind::SharedFiles)
                .map(StorageNode::known_bytes)
                .sum::<u64>(),
            4096
        );
    }
}

#[test]
fn storage_analysis_four_examples_conserve_nonoverlapping_hotspots() {
    let f = Fixture::new();
    let mut db = synthetic(&f, "examples");
    let gib = 1024_u64.pow(3);
    let mib = 1024_u64.pow(2);
    let cache = directory(&db, 1, "cache");
    for i in 0..16 {
        let c = directory(&db, cache, &format!("c{i}"));
        file(&db, c, "data", 64 * mib, &format!("cache{i}"));
    }
    let build = directory(&db, 1, "build");
    let obj = directory(&db, build, "obj");
    file(&db, obj, "data", 768 * mib, "object");
    file(&db, build, "direct", 256 * mib, "direct");
    let dev = directory(&db, 1, "dev");
    let tree = directory(&db, dev, "worktree");
    file(&db, tree, "data", 3 * gib, "worktree");
    file(&db, dev, "rest", 97 * gib, "dev-rest");
    let downloads = directory(&db, 1, "downloads");
    file(&db, downloads, "image", 8 * gib, "image");
    finish(&mut db);
    let summary = db
        .hotspots(&query("examples", "n1"), &HotspotThresholds::default())
        .unwrap();
    assert_eq!(
        summary
            .items
            .iter()
            .map(|x| x.included_bytes.parse::<u64>().unwrap())
            .sum::<u64>(),
        110 * gib
    );
    assert!(
        summary
            .items
            .iter()
            .any(|x| x.node.id == format!("n{cache}")
                && x.role == "folder"
                && x.included_bytes == gib.to_string())
    );
    assert!(
        summary
            .items
            .iter()
            .any(|x| x.node.id == format!("n{build}")
                && x.role == "remainder"
                && x.included_bytes == (256 * mib).to_string())
    );
    assert!(
        summary
            .items
            .iter()
            .any(|x| x.node.id == format!("n{tree}") && x.role == "folder")
    );
    assert!(
        summary
            .items
            .iter()
            .any(|x| x.node.id == format!("n{downloads}") && x.role == "folder")
    );
    let t = HotspotThresholds::default();
    assert!(should_expand(3 * gib, 100 * gib, &t).unwrap());
}

#[test]
fn storage_analysis_identity_unknown_is_not_a_known_unique_allocation() {
    let f = Fixture::new();
    let mut db = synthetic(&f, "unknown");
    db.record(Observation {
        parent: 1,
        name: "unknown".into(),
        path: "unknown".into(),
        directory: false,
        logical: 8000,
        allocated: Some(8192),
        identity: None,
        one_path: false,
        issue: Some(StorageIssue::one("identity_unknown", "Cannot deduplicate")),
    })
    .unwrap();
    file(&db, 1, "sparse", 0, "sparse");
    finish(&mut db);
    let root = db.get_node("n1", None).unwrap();
    assert!(root.allocated_bytes.is_none());
    assert_eq!(root.known_bytes(), 0);
    let entries = db.page(&query("unknown", "n1"), true).unwrap();
    assert_eq!(
        entries
            .items
            .iter()
            .find(|n| n.name == "sparse")
            .unwrap()
            .allocated_bytes
            .as_deref(),
        Some("0")
    );
}

#[test]
fn storage_analysis_cancel_during_scan_saves_terminal_state() {
    let fixture = Fixture::new();
    for i in 0..20 {
        fs::create_dir(fixture.source.join(format!("d{i}"))).unwrap();
    }
    let adapter = fixture.adapter();
    let cancel = AtomicBool::new(false);
    let s = adapter
        .scan(&request("cancel-progress"), &cancel, &|_| {
            cancel.store(true, Ordering::Release);
        })
        .unwrap();
    assert_eq!(s.state, StorageState::Cancelled);
    assert_eq!(s.directories_scanned, 0);
}

#[cfg(windows)]
#[test]
fn storage_analysis_windows_junction_does_not_escape_or_cycle() {
    let f = Fixture::new();
    let junction = f.source.join("loop");
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&f.source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "directory junction fixture should be available without symlink privilege"
    );
    let adapter = f.adapter();
    let s = run(&adapter, "junction");
    assert_eq!(s.state, StorageState::Partial);
    let loop_node = adapter
        .list_children(&query("junction", "n1"))
        .unwrap()
        .items
        .into_iter()
        .find(|n| n.name == "loop")
        .unwrap();
    assert_eq!(loop_node.state, StorageState::Partial);
    assert!(loop_node.allocated_bytes.is_none());
    fs::remove_dir(junction).unwrap();
}

#[test]
#[ignore = "explicit local filesystem measurement; never scans outside its generated fixture"]
fn storage_analysis_bounded_fixture_benchmark() {
    use std::sync::Mutex;
    use std::time::Instant;
    let fixture = Fixture::new();
    for group in 0..16 {
        let dir = fixture.source.join(format!("small-{group}"));
        fs::create_dir(&dir).unwrap();
        for i in 0..128 {
            fs::write(dir.join(format!("{i:04}.bin")), vec![1_u8; 1024]).unwrap();
        }
    }
    for group in 0..4 {
        let dir = fixture.source.join(format!("large-{group}"));
        fs::create_dir(&dir).unwrap();
        for i in 0..8 {
            fs::write(dir.join(format!("{i:04}.bin")), vec![2_u8; 1024 * 1024]).unwrap();
        }
    }
    let adapter = fixture.adapter();
    let mut expected = None;
    for concurrency in [1, 4] {
        for run in 0..3 {
            let id = format!("benchmark-{concurrency}-{run}");
            let started = Instant::now();
            let timing = Mutex::new((None, None));
            let req = ScanRequest {
                job_id: id.clone(),
                volume_id: "fixture-volume".into(),
                options: ScanOptions { concurrency },
            };
            let snapshot = adapter
                .scan(&req, &AtomicBool::new(false), &|progress| {
                    let mut t = timing.lock().unwrap();
                    if t.0.is_none() {
                        t.0 = Some(started.elapsed().as_micros());
                    }
                    if progress.files_scanned > 0 && t.1.is_none() {
                        t.1 = Some(started.elapsed().as_micros());
                    }
                })
                .unwrap();
            let elapsed = started.elapsed().as_micros();
            let root = adapter.get_node(&id, "n1", None).unwrap();
            let actual = (
                snapshot.files_scanned,
                root.known_allocated_bytes.clone(),
                snapshot.state.clone(),
            );
            if let Some(expected) = &expected {
                assert_eq!(&actual, expected);
            } else {
                expected = Some(actual.clone());
            }
            assert_eq!(actual.0, 2080);
            assert_eq!(actual.2, StorageState::Complete);
            let t = timing.lock().unwrap();
            let index_bytes = fs::metadata(fixture.index.join(&id).join("index.sqlite3"))
                .unwrap()
                .len();
            eprintln!(
                "{}",
                serde_json::json!({"kind":"storage_fixture","concurrency":concurrency,"run":run,
                "first_progress_us":t.0,"first_files_us":t.1,"elapsed_us":elapsed,"index_bytes":index_bytes,
                "files":actual.0,"known_allocated_bytes":actual.1,"device_kind":"unmeasured",
                "cold_cache_controlled":false,"hdd_measured":false})
            );
        }
    }
    let cancelled = AtomicBool::new(false);
    let cancel_at = Mutex::new(None);
    let started = Instant::now();
    let snapshot = adapter
        .scan(
            &ScanRequest {
                job_id: "benchmark-cancel".into(),
                volume_id: "fixture-volume".into(),
                options: ScanOptions { concurrency: 4 },
            },
            &cancelled,
            &|progress| {
                if progress.files_scanned > 0 && progress.state == StorageState::Running {
                    let mut at = cancel_at.lock().unwrap();
                    if at.is_none() {
                        *at = Some((Instant::now(), progress.files_scanned));
                        cancelled.store(true, Ordering::Release);
                    }
                }
            },
        )
        .unwrap();
    let at = cancel_at.lock().unwrap();
    let (cancel_time, observed) =
        at.expect("first observed file must publish progress before completion");
    assert_eq!(snapshot.state, StorageState::Cancelled);
    assert!(snapshot.files_scanned < 2080);
    eprintln!(
        "{}",
        serde_json::json!({"kind":"storage_fixture_cancel","cancel_to_terminal_us":cancel_time.elapsed().as_micros(),
        "elapsed_us":started.elapsed().as_micros(),"observed_when_cancelled":observed,"observed_at_terminal":snapshot.files_scanned,
        "directories_completed":snapshot.directories_scanned,"state":snapshot.state})
    );
}

#[test]
fn storage_analysis_reveal_rejects_replaced_paths_and_cleanup_keeps_unowned_data() {
    let f = Fixture::new();
    fs::write(f.source.join("file.bin"), [0; 4096]).unwrap();
    let adapter = f.adapter();
    run(&adapter, "ownership");
    let file = adapter
        .list_files(&query("ownership", "n1"))
        .unwrap()
        .items
        .remove(0);
    assert!(adapter.reveal_path("ownership", &file.id).is_ok());
    fs::rename(f.source.join("file.bin"), f.source.join("original.bin")).unwrap();
    fs::write(f.source.join("file.bin"), [1; 4096]).unwrap();
    assert!(adapter.reveal_path("ownership", &file.id).is_err());
    let unowned = f.index.join("ownership/user-note.txt");
    fs::write(&unowned, "keep").unwrap();
    assert!(adapter.cleanup("ownership").is_err());
    assert!(unowned.exists());
    fs::remove_file(unowned).unwrap();
    adapter.cleanup("ownership").unwrap();
}

#[test]
fn storage_analysis_volume_loss_is_distinct_from_missing_file() {
    let changed = anyhow!("storage_volume_changed");
    assert_eq!(native::classify_error(&changed).code, "volume_changed");
    let missing = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::NotFound));
    assert_eq!(native::classify_error(&missing).code, "disappeared");
    let device = anyhow::Error::from(std::io::Error::from_raw_os_error(1167));
    assert_eq!(native::classify_error(&device).code, "drive_disconnected");
}

#[test]
fn storage_analysis_orphan_scan_is_interrupted_without_automatic_restart() {
    let f = Fixture::new();
    drop(synthetic(&f, "orphan"));
    let adapter = f.adapter();
    assert_eq!(
        adapter.snapshot("orphan").unwrap().state,
        StorageState::Interrupted
    );
    assert!(adapter.get_node("orphan", "n1", None).is_err());
}

#[test]
fn storage_analysis_index_of_a_killed_commit_can_be_read_and_cleaned() {
    let f = Fixture::new();
    let db = synthetic(&f, "hot");
    let dir = f.index.join("hot");
    let files = ["index.sqlite3", "index.sqlite3-journal"];
    // A small cache writes pages to the index before the commit, as a big scan does.
    db.conn
        .execute_batch("PRAGMA cache_size=4; BEGIN IMMEDIATE")
        .unwrap();
    for n in 0..500 {
        directory(&db, 1, &format!("{n:0>200}"));
    }
    for file in files {
        fs::copy(dir.join(file), f.base.join(file)).unwrap();
    }
    drop(db);
    let leave_hot_journal = || {
        for file in files {
            fs::copy(f.base.join(file), dir.join(file)).unwrap();
        }
    };
    let adapter = f.adapter();

    leave_hot_journal();
    assert_eq!(
        adapter.snapshot("hot").unwrap().state,
        StorageState::Interrupted
    );
    assert!(!dir.join("index.sqlite3-journal").exists());
    leave_hot_journal();
    adapter.cleanup("hot").unwrap();
    assert!(!dir.exists());
}

#[test]
fn storage_analysis_sums_of_many_folders_take_few_commits() {
    let f = Fixture::new();
    let db = synthetic(&f, "sums");
    db.conn.execute_batch("BEGIN").unwrap();
    for n in 0..5_000 {
        let folder = directory(&db, 1, &format!("folder-{n}"));
        file(&db, folder, "data", 4096, &format!("file-{n}"));
    }
    db.conn.execute_batch("COMMIT").unwrap();
    // SQLite counts the commits in the header of the index.
    let commits = || {
        let index = fs::read(f.index.join("sums/index.sqlite3")).unwrap();
        u32::from_be_bytes(index[24..28].try_into().unwrap())
    };
    let before = commits();
    db.aggregate().unwrap();
    assert_eq!(commits() - before, 2);
    let known: String = db
        .conn
        .query_row("SELECT known FROM nodes WHERE id=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(known.parse::<u64>().unwrap(), 5_000 * 4096);
}

#[test]
fn storage_analysis_git_observation_preserves_index_and_protection_reasons() {
    let f = Fixture::new();
    let git = |args: &[&str]| {
        let mut command = crate::git_subprocess::command(["-C"]);
        command.arg(&f.source).args(args);
        let output = crate::subprocess::command_output_with_timeout(
            &mut command,
            "storage fixture Git",
            std::time::Duration::from_secs(5),
        )
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    fs::write(f.source.join("tracked.txt"), "original").unwrap();
    git(&["add", "tracked.txt"]);
    git(&[
        "-c",
        "user.name=Storage Fixture",
        "-c",
        "user.email=storage@example.invalid",
        "commit",
        "-qm",
        "fixture",
    ]);
    fs::write(f.source.join("tracked.txt"), "staged").unwrap();
    git(&["add", "tracked.txt"]);
    let linked = f.source.join("linked");
    git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "linked-fixture",
        linked.to_str().unwrap(),
    ]);
    // A normal content-status check could execute these repository-local helpers.
    git(&[
        "config",
        "filter.storageTrap.clean",
        "echo filter-executed > ../filter-was-run; cat",
    ]);
    git(&[
        "config",
        "diff.storageTrap.command",
        "echo diff-executed > ../diff-was-run",
    ]);
    git(&[
        "config",
        "diff.storageTrap.textconv",
        "echo textconv-executed > ../textconv-was-run",
    ]);
    fs::write(
        f.source.join(".gitattributes"),
        "tracked.txt filter=storageTrap diff=storageTrap\n",
    )
    .unwrap();
    fs::write(f.source.join("tracked.txt"), "modified again after staging").unwrap();
    fs::write(f.source.join("untracked.txt"), "local data").unwrap();
    fs::write(f.source.join("Cargo.toml"), "[package]\nname='fixture'\n").unwrap();
    fs::create_dir(f.source.join("target")).unwrap();
    fs::write(f.source.join("target/cache"), "cache").unwrap();
    fs::create_dir(f.source.join("Library")).unwrap();
    fs::create_dir(f.source.join("ProjectSettings")).unwrap();
    let before = fs::read(f.source.join(".git/index")).unwrap();
    let adapter = f.adapter().with_runtime_probe(StorageRuntimeProbe {
        observe: Arc::new(|_| {
            vec![StorageEvidence {
                code: "active_slot".into(),
                detail: "fixture running slot".into(),
                text: None,
                observed_at: "fixture".into(),
            }]
        }),
        known_roots: Arc::new(|_| StorageRuntimeRoots {
            paths: Vec::new(),
            complete: true,
        }),
    });
    run(&adapter, "git-evidence");
    assert_eq!(before, fs::read(f.source.join(".git/index")).unwrap());
    let root = adapter.get_node("git-evidence", "n1", None).unwrap();
    for code in [
        "main_checkout",
        "active_slot",
        "index_changes",
        "untracked_files",
        "worktree_stat_changes",
        "status_unknown",
        "upstream_unknown",
    ] {
        assert!(
            root.protection.iter().any(|e| e.code == code),
            "missing {code}: {:?}",
            root.protection
        );
    }
    let target = adapter
        .list_children(&query("git-evidence", "n1"))
        .unwrap()
        .items
        .into_iter()
        .find(|n| n.name == "target")
        .unwrap();
    assert!(
        target
            .classification
            .iter()
            .any(|c| c.kind == "candidate_target")
    );
    assert!(
        !serde_json::to_string(&target)
            .unwrap()
            .contains("deletable")
    );
    for name in ["filter-was-run", "diff-was-run", "textconv-was-run"] {
        assert!(
            !f.base.join(name).exists(),
            "metadata queries must not execute content helpers"
        );
    }
    let db = StorageIndex::open(&f.index.join("git-evidence")).unwrap();
    let cached: u64 = db
        .conn
        .query_row("SELECT count(*) FROM git_worktree_cache", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        cached, 1,
        "main and linked worktrees share one disk-backed common-directory observation"
    );
    let children = adapter.list_children(&query("git-evidence", "n1")).unwrap();
    let linked = children.items.iter().find(|n| n.name == "linked").unwrap();
    assert!(
        linked
            .protection
            .iter()
            .any(|e| e.code == "linked_worktree")
    );
    let library = children.items.iter().find(|n| n.name == "Library").unwrap();
    assert!(
        library
            .classification
            .iter()
            .any(|c| c.kind == "candidate_library")
    );
}

#[test]
fn storage_analysis_priority_keeps_oldest_work_fair_and_never_redispatches() {
    let f = Fixture::new();
    let db = synthetic(&f, "priority");
    db.visited(1).unwrap();
    let ids = (0..12)
        .map(|i| directory(&db, 1, &format!("d{i}")))
        .collect::<Vec<_>>();
    let state = std::sync::Mutex::new(super::live::ScanSchedulingState::default());
    for id in ids.iter().rev().take(8) {
        state.lock().unwrap().enqueue(*id).unwrap();
    }
    let first = super::live::select_batch(&db, &state, 4).unwrap();
    assert_eq!(
        first.iter().map(|x| x.0).collect::<Vec<_>>(),
        vec![ids[11], ids[10], ids[9], ids[0]]
    );
    let second = super::live::select_batch(&db, &state, 4).unwrap();
    assert_eq!(
        second.iter().map(|x| x.0).collect::<Vec<_>>(),
        vec![ids[8], ids[7], ids[6], ids[1]]
    );
    let all = first
        .iter()
        .chain(second.iter())
        .map(|x| x.0)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(all.len(), 8);
}

#[test]
fn storage_analysis_live_pages_use_indexes_and_are_separate_from_evidence() {
    let f = Fixture::new();
    let db = synthetic(&f, "live");
    for i in 0..5 {
        directory(&db, 1, &format!("d{i}"));
    }
    let mut query = StorageLiveQuery {
        job_id: "live".into(),
        node_id: "n1".into(),
        cursor: None,
        limit: 2,
    };
    let first = super::live::children(&f.index.join("live"), &query).unwrap();
    assert_eq!(first.revision, 0);
    assert_eq!(first.items.len(), 2);
    assert!(!first.enumeration_complete);
    assert!(first.total_count.is_none());
    assert!(!serde_json::to_string(&first).unwrap().contains("allocated"));
    query.cursor = first.next_cursor.clone();
    let second = super::live::children(&f.index.join("live"), &query).unwrap();
    assert_ne!(first.items[0].id, second.items[0].id);
    query.node_id = first.items[0].id.clone();
    assert!(super::live::children(&f.index.join("live"), &query).is_err());
    let plan = db
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {}", super::live::CHILDREN_SQL))
        .unwrap()
        .query_map(rusqlite::params![1, 0, 101], |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join(" ");
    assert!(plan.contains("node_parent"), "{plan}");
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    // Mutable discovery metadata must never be returned by the frozen snapshot endpoint.
    assert!(db.get_node("n1", None).is_err());
}

#[test]
fn storage_analysis_live_browse_can_prioritize_during_real_scan() {
    let f = Fixture::new();
    for i in 0..24 {
        let dir = f.source.join(format!("d{i:03}"));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("data"), [1; 4096]).unwrap();
    }
    let adapter = f.adapter();
    let observed = std::sync::Mutex::new(false);
    let req = ScanRequest {
        job_id: "live-real".into(),
        volume_id: "fixture-volume".into(),
        options: ScanOptions { concurrency: 1 },
    };
    let snapshot = adapter
        .scan(&req, &AtomicBool::new(false), &|progress| {
            if progress.files_scanned > 0
                && progress.state == StorageState::Running
                && !*observed.lock().unwrap()
            {
                let page = adapter
                    .live_children(&StorageLiveQuery {
                        job_id: "live-real".into(),
                        node_id: "n1".into(),
                        cursor: None,
                        limit: 24,
                    })
                    .unwrap();
                assert_eq!(page.revision, 0);
                assert_eq!(page.items.len(), 24);
                let target = page.items.last().unwrap();
                assert!(adapter.prioritize("live-real", &target.id).unwrap().queued);
                assert!(!adapter.prioritize("live-real", &target.id).unwrap().queued);
                assert!(adapter.get_node("live-real", "n1", None).is_err());
                *observed.lock().unwrap() = true;
            }
        })
        .unwrap();
    assert!(*observed.lock().unwrap());
    assert_eq!(snapshot.state, StorageState::Complete);
    assert!(adapter.prioritize("live-real", "n1").is_err());
    assert_eq!(
        adapter.get_node("live-real", "n1", None).unwrap().revision,
        1
    );
}

#[test]
fn storage_analysis_unobserved_git_metadata_is_not_followed() {
    let fixture = Fixture::new();
    let outside = fixture.base.join("external-git");
    fs::create_dir_all(outside.join("objects")).unwrap();
    fs::create_dir(outside.join("refs")).unwrap();
    fs::write(outside.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(fixture.source.join(".git"), "gitdir: ../external-git\n").unwrap();
    let adapter = fixture.adapter();
    run(&adapter, "unobserved-git");
    let root = adapter.get_node("unobserved-git", "n1", None).unwrap();
    assert!(
        root.protection
            .iter()
            .any(|e| e.code == "git_metadata_unverified")
    );
    assert!(root.protection.iter().any(|e| e.code == "status_unknown"));
    let db = StorageIndex::open(&fixture.index.join("unobserved-git")).unwrap();
    let count: u64 = db
        .conn
        .query_row("SELECT count(*) FROM git_worktree_cache", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        count, 0,
        "unobserved Git directories must not reach a Git command"
    );
}

#[cfg(windows)]
#[test]
fn storage_analysis_reparse_git_metadata_is_not_followed() {
    let fixture = Fixture::new();
    let outside = fixture.base.join("external-git");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let junction = fixture.source.join(".git");
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside)
        .output()
        .unwrap();
    assert!(output.status.success());
    let adapter = fixture.adapter();
    let snapshot = run(&adapter, "reparse-git");
    assert_eq!(snapshot.state, StorageState::Partial);
    let root = adapter.get_node("reparse-git", "n1", None).unwrap();
    assert!(
        root.protection
            .iter()
            .any(|e| e.code == "git_metadata_unverified")
    );
    let db = StorageIndex::open(&fixture.index.join("reparse-git")).unwrap();
    let count: u64 = db
        .conn
        .query_row("SELECT count(*) FROM git_worktree_cache", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
    fs::remove_dir(junction).unwrap();
}

#[test]
fn storage_analysis_cleanup_counts_each_folder_once_and_names_its_place() {
    let f = Fixture::new();
    let repository = f.source.join("shop");
    let linked = f.source.join("shop-worktrees/coupon");
    fs::create_dir_all(&repository).unwrap();
    let git = |args: &[&str]| {
        let mut command = crate::git_subprocess::command(["-C"]);
        command.arg(&repository).args(args);
        let output = crate::subprocess::command_output_with_timeout(
            &mut command,
            "storage fixture Git",
            std::time::Duration::from_secs(5),
        )
        .unwrap();
        assert!(output.status.success());
    };
    git(&["init", "-q"]);
    fs::write(repository.join("Cargo.toml"), "[package]\nname='shop'\n").unwrap();
    fs::write(repository.join(".gitignore"), "target\n").unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Storage Fixture",
        "-c",
        "user.email=storage@example.invalid",
        "commit",
        "-qm",
        "fixture",
    ]);
    git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "coupon",
        linked.to_str().unwrap(),
    ]);
    // The packages in the build result belong to the build result.
    let inner = repository.join("target/web/node_modules");
    fs::create_dir_all(&inner).unwrap();
    fs::write(repository.join("target/web/package.json"), "{}").unwrap();
    fs::write(inner.join("package.bin"), vec![1; 300_000]).unwrap();
    fs::create_dir(linked.join("target")).unwrap();
    fs::write(linked.join("target/cache.bin"), vec![1; 200_000]).unwrap();
    // A folder with the name only is not a build result.
    fs::create_dir_all(f.source.join("photos/target")).unwrap();
    fs::write(f.source.join("photos/target/a.jpg"), vec![1; 400_000]).unwrap();

    let adapter = f.adapter();
    run(&adapter, "cleanup");
    let cleanup = adapter.cleanup_candidates("cleanup", 100).unwrap();
    let bytes = |group: &StorageCleanupGroup| group.total_bytes.parse::<u64>().unwrap();
    let paths = |group: &StorageCleanupGroup| {
        group
            .items
            .iter()
            .map(|item| PathBuf::from(&item.path))
            .collect::<Vec<_>>()
    };
    let root = fs::canonicalize(&f.source).unwrap();
    let place = |relative: &str| {
        relative
            .split('/')
            .fold(root.clone(), |path, part| path.join(part))
    };
    assert_eq!(
        paths(&cleanup.rebuildable),
        [place("shop/target"), place("shop-worktrees/coupon/target")]
    );
    assert!(!cleanup.rebuildable.provisional);
    let sizes: u64 = cleanup
        .rebuildable
        .items
        .iter()
        .map(|item| item.node.known_bytes())
        .sum();
    assert_eq!(bytes(&cleanup.rebuildable), sizes);
    let worktree = &cleanup.worktrees.items[0];
    assert_eq!(paths(&cleanup.worktrees), [place("shop-worktrees/coupon")]);
    assert_eq!(
        bytes(&cleanup.worktrees),
        worktree.node.known_bytes() - cleanup.rebuildable.items[1].node.known_bytes(),
        "a build result in a worktree is counted once"
    );
    let main = PathBuf::from(worktree.main_checkout.as_ref().unwrap());
    assert_eq!(fs::canonicalize(main).unwrap(), place("shop"));
    let repositories: Vec<_> = cleanup
        .rebuildable
        .items
        .iter()
        .map(|item| item.repository.as_ref().unwrap().name.as_str())
        .collect();
    assert_eq!(repositories, ["shop", "coupon"]);

    let first = adapter.cleanup_candidates("cleanup", 1).unwrap();
    assert_eq!(first.rebuildable.items.len(), 1);
    assert_eq!(first.rebuildable.total_count, 2);
    assert_eq!(
        first.rebuildable.total_bytes,
        cleanup.rebuildable.total_bytes
    );

    // An index of an earlier version has no such list. It must not look like an empty list.
    let old = Connection::open(f.index.join("cleanup/index.sqlite3")).unwrap();
    old.execute_batch("DROP TABLE cleanup_worktrees").unwrap();
    drop(old);
    assert_eq!(
        adapter
            .cleanup_candidates("cleanup", 1)
            .unwrap_err()
            .to_string(),
        "storage_cleanup_unavailable"
    );
}
