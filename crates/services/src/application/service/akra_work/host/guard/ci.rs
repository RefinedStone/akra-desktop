//! User-adopted GitHub Actions checks. The only effect is reading an existing result;
//! no generic repair, workflow dispatch, merge or command execution is allowed.
use super::*;
use crate::application::port::outbound::akra_work_code_port::{CiAttemptCursor, CiSnapshot};
use crate::application::port::outbound::akra_work_store_port::{CiAttemptWatermark, CiWatch};
use sha2::{Digest, Sha256};

const POLL: i64 = 15 * 60 * 1000;
const READS: u32 = 512;

fn digest(w: &Work) -> String {
    // Bind the actual decisions, not only the greatest revision number.
    let bytes = serde_json::to_vec(&(&w.goal, &w.decisions)).expect("serializable decisions");
    format!("{:x}", Sha256::digest(bytes))
}

fn ci_decision(w: &Work) -> DecisionVersion {
    DecisionVersion {
        id: format!("{}:{}", w.id, digest(w)),
        version: w.revision,
    }
}

fn valid_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_cursor(cursor: &CiAttemptCursor) -> bool {
    cursor.id > 0 && cursor.attempt > 0 && cursor.suite_id > 0 && cursor.app_id > 0
}

fn valid_snapshot(snapshot: &CiSnapshot, repository: &str, workflow_id: u64) -> bool {
    snapshot.repository_id == repository
        && snapshot.workflow_id == workflow_id
        && workflow_id > 0
        && valid_sha(&snapshot.head)
        && valid_sha(&snapshot.definition)
        && snapshot.path.starts_with(".github/workflows/")
        && !(snapshot.run.is_some() && snapshot.pending.is_some())
        && snapshot
            .run
            .as_ref()
            .is_none_or(|r| valid_cursor(&r.into()))
        && snapshot.pending.as_ref().is_none_or(valid_cursor)
}

fn same_definition(baseline: &CiSnapshot, current: &CiSnapshot) -> bool {
    valid_snapshot(current, &baseline.repository_id, baseline.workflow_id)
        && current.path == baseline.path
        && current.definition == baseline.definition
}

fn same_check(baseline: &CiSnapshot, current: &CiSnapshot) -> bool {
    same_definition(baseline, current)
        && baseline
            .run
            .as_ref()
            .zip(current.run.as_ref())
            .is_some_and(|(old, new)| old.app_id == new.app_id)
}

fn attempt_observation(snapshot: &CiSnapshot) -> Option<CiAttemptWatermark> {
    let (cursor, completed) = match (&snapshot.run, &snapshot.pending) {
        (Some(run), None) => (run.into(), Some(run.passed)),
        (None, Some(cursor)) => (cursor.clone(), None),
        _ => return None,
    };
    Some(CiAttemptWatermark {
        head: snapshot.head.clone(),
        cursor,
        completed,
    })
}

fn same_attempt_source(
    ci: &CiWatch,
    snapshot: &CiSnapshot,
    observation: &CiAttemptWatermark,
) -> bool {
    same_definition(&ci.baseline, snapshot)
        && ci
            .baseline
            .run
            .as_ref()
            .is_some_and(|base| base.app_id == observation.cursor.app_id)
}

fn evidence(s: &CiSnapshot) -> Option<String> {
    let r = s.run.as_ref()?;
    Some(format!(
        "github-actions:{}:{}:{}:{}:{}:{}:{}",
        s.workflow_id, s.definition, r.id, r.attempt, r.suite_id, r.app_id, r.passed
    ))
}

pub(super) fn adopt(
    w: &Work,
    workflow_id: u64,
    sha: &str,
    proof: &str,
    now: i64,
    code: &dyn AkraWorkCodePort,
) -> Result<Row> {
    ensure!(
        w.stage == WorkStage::Done && workflow_id > 0 && valid_sha(sha),
        "invalid CI adoption"
    );
    let repository = w.repository.as_ref().context("missing repository")?;
    let t = target(w)?;
    let baseline = code.ci_check(repository, workflow_id, Some(sha))?;
    ensure!(
        valid_snapshot(&baseline, &repository.id.0, workflow_id)
            && baseline.head == sha
            && baseline.run.as_ref().is_some_and(|r| r.passed),
        "no verified CI pass for integrated commit"
    );
    let id = format!("github-actions:{workflow_id}");
    let origin_version = evidence(&baseline).context("missing CI evidence")?;
    let check = AdoptedCheck {
        id: id.clone(),
        method_version: "github-actions-workflow-v1".into(),
        passed_commit: sha.into(),
        passed_evidence: format!("{proof}:{origin_version}"),
        passed_at: now,
        decision: ci_decision(w),
        sources: vec![AdoptedSource {
            project: t.project.clone(),
            kind: SourceKind::Commit,
            origin_ref: id.clone(),
            origin_version,
            tracking_ref: id,
        }],
    };
    let until = now.checked_add(WEEK).context("invalid clock")?;
    let policy = WatchPolicy {
        version: 1,
        read: true,
        recheck: true,
        until,
        calls: READS,
        repair: RepairMode::Notify,
    };
    let watch = Watch::new(t, check, policy).map_err(|_| anyhow::anyhow!("CI watch refused"))?;
    Ok(Row {
        work_id: w.id.clone(),
        version: 1,
        adoption_version: Some(w.version),
        path: String::new(),
        pointer: String::new(),
        expected: Value::Null,
        watch,
        last_commit: sha.into(),
        checked_at: 0,
        follow_up: None,
        dot: None,
        repairs_left: 0,
        deadline: 0,
        failed: false,
        ci: Some(CiWatch {
            baseline,
            current: None,
            decision_digest: digest(w),
            reads_left: READS - 1,
            until,
            attempts: Vec::new(),
        }),
    })
}

fn access(w: &Work, row: &Row, now: i64) -> Result<WatchAccess> {
    let t = target(w)?;
    let ci = row.ci.as_ref().context("missing CI watch")?;
    let source_version = ci
        .current
        .as_ref()
        .filter(|s| same_check(&ci.baseline, s))
        .and_then(evidence)
        .map_or(SourceVersion::Unknown, SourceVersion::Present);
    Ok(WatchAccess {
        target: t.clone(),
        decision: ci_decision(w),
        policy_version: 1,
        readable_projects: vec![t.project.clone()],
        enabled: true,
        cycle_enabled: false,
        allowed_dots: vec![],
        current_head: ci.current.as_ref().map(|s| s.head.clone()),
        current_sources: vec![ObservedSource {
            project: t.project,
            kind: SourceKind::Commit,
            tracking_ref: row.watch.check().id.clone(),
            resolved_ref: None,
            version: source_version,
        }],
        now,
    })
}

fn changed(w: &Work, row: &Row) -> bool {
    !target(w).is_ok_and(|t| t == *row.watch.target())
        || row
            .ci
            .as_ref()
            .is_some_and(|ci| ci.decision_digest != digest(w))
}

fn fresh_read(row: &Row, now: i64) -> bool {
    row.checked_at > 0 && now >= row.checked_at && now - row.checked_at < POLL
}

pub(super) fn act(w: &Work, row: &mut Row, action: Action, now: i64) -> Result<()> {
    ensure!(!changed(w, row), "CI criteria changed");
    let ci = row.ci.as_ref().context("missing CI watch")?;
    ensure!(
        ci.until > now
            && ci.reads_left > 0
            && w.stage == WorkStage::Done
            && !matches!(
                row.watch.state(),
                WatchState::Replaced | WatchState::Revoked
            ),
        "CI watch expired"
    );
    match action {
        Action::Recheck => {
            // A user requests a fresh read, never a workflow dispatch.
            // Keep historical evidence in the watch ledger; do not present the prior
            // run as current while a fresh read is due.
            row.ci.as_mut().context("missing CI watch")?.current = None;
            row.checked_at = 0;
        }
        Action::Later => {
            let access = access(w, row, now)?;
            ensure!(
                fresh_read(row, now)
                    && row.watch.current_state(&access) == Some(WatchState::ReproducedFailure),
                "CI failure not current"
            );
            let problem_id = row.watch.problem().context("no current problem")?.id;
            apply(row, &access, WatchEvent::Defer { problem_id })?;
        }
        _ => anyhow::bail!("CI checks are notification-only"),
    }
    Ok(())
}

fn poll_due(w: &Work, row: &Row, now: i64) -> bool {
    !changed(w, row)
        && !matches!(
            row.watch.state(),
            WatchState::Replaced | WatchState::Revoked
        )
        && w.stage == WorkStage::Done
        && row
            .ci
            .as_ref()
            .is_some_and(|ci| ci.until > now && ci.reads_left > 0)
        && now > 0
        && now >= row.checked_at
        && !fresh_read(row, now)
}

fn begin_read(w: &Work, row: &mut Row, now: i64) -> Result<u64> {
    ensure!(poll_due(w, row, now), "CI read not due");
    let ci = row.ci.as_mut().context("missing CI watch")?;
    ci.reads_left -= 1;
    ci.current = None;
    row.checked_at = now;
    Ok(ci.baseline.workflow_id)
}

/// An attempt cursor cannot regress, change run identity, or contradict a
/// completed result. A verified pending attempt can subsequently complete.
fn follows(old: &CiAttemptWatermark, new: &CiAttemptWatermark) -> bool {
    old.head == new.head
        && old.cursor.app_id == new.cursor.app_id
        && (new.cursor.attempt > old.cursor.attempt
            || (new.cursor == old.cursor
                && old
                    .completed
                    .is_none_or(|passed| new.completed == Some(passed))))
}

/// The durable watermark and the old completed observation ledger both
/// constrain results. Old serialized rows have no watermark field, so their
/// adopted receipt and original completed evidence must continue to count.
fn run_not_stale(row: &Row, snapshot: &CiSnapshot) -> bool {
    let Some(candidate) = attempt_observation(snapshot) else {
        return true;
    };
    let Some(ci) = row.ci.as_ref() else {
        return false;
    };
    if !same_attempt_source(ci, snapshot, &candidate) {
        return true; // Display as unknown; do not record a watermark.
    }
    let run_id = candidate.cursor.id;
    if let Some(base) = attempt_observation(&ci.baseline).filter(|base| base.cursor.id == run_id)
        && !follows(&base, &candidate)
    {
        return false;
    }
    if !ci
        .attempts
        .iter()
        .filter(|old| old.cursor.id == run_id)
        .all(|old| follows(old, &candidate))
    {
        return false;
    }
    let prefix = format!(
        "github-actions:{}:{}:{}:",
        snapshot.workflow_id, snapshot.definition, run_id
    );
    let current_evidence = evidence(snapshot);
    row.watch.results().iter().all(|old| {
        let Some(rest) = old.evidence.strip_prefix(&prefix) else {
            return true;
        };
        let Some(attempt) = rest.split(':').next().and_then(|s| s.parse::<u64>().ok()) else {
            return false;
        };
        old.ticket.observation.head.as_deref() == Some(snapshot.head.as_str())
            && (candidate.cursor.attempt > attempt
                || (candidate.cursor.attempt == attempt
                    && current_evidence.as_deref() == Some(old.evidence.as_str())))
    })
}

/// Called only after result authority and expiry are checked. No eviction:
/// one read can add at most one run, and the lifetime read budget is bounded.
fn remember_attempt(ci: &mut CiWatch, snapshot: &CiSnapshot) -> bool {
    let Some(candidate) = attempt_observation(snapshot) else {
        return true;
    };
    if !same_attempt_source(ci, snapshot, &candidate) {
        return true;
    }
    if let Some(old) = ci
        .attempts
        .iter_mut()
        .find(|old| old.cursor.id == candidate.cursor.id)
    {
        *old = candidate;
    } else if ci.attempts.len() < READS as usize {
        ci.attempts.push(candidate);
    } else {
        return false;
    }
    true
}

fn finish_read(w: &Work, row: &mut Row, now: i64, result: Option<CiSnapshot>) -> Result<()> {
    ensure!(
        !changed(w, row) && w.stage == WorkStage::Done && row.checked_at > 0,
        "CI reservation changed"
    );
    let result = result.filter(|s| run_not_stale(row, s));
    let repository = w.repository.as_ref().context("missing repository")?;
    let ci = row.ci.as_mut().context("missing CI watch")?;
    if now < row.checked_at || ci.until <= now {
        return Ok(());
    }
    ci.current = result.filter(|s| {
        valid_snapshot(s, &repository.id.0, ci.baseline.workflow_id) && remember_attempt(ci, s)
    });
    row.checked_at = now;
    if let Some(s) = &ci.current {
        row.last_commit = s.head.clone();
    }
    let access = access(w, row, now)?;
    let observation = Observation {
        target: access.target.clone(),
        sequence: row.watch.version() + 1,
        head: access.current_head.clone(),
        sources: access.current_sources.clone(),
        at: now,
    };
    apply(row, &access, WatchEvent::Observe(observation))?;
    if row.watch.state() == WatchState::Pending && row.watch.budget().can_send(now) {
        let request_id = format!("{}-ci-{}", row.work_id, row.watch.version());
        apply(row, &access, WatchEvent::ReserveRecheck { request_id })?;
        let ticket = row.watch.pending().cloned().context("missing CI ticket")?;
        let current = row
            .ci
            .as_ref()
            .and_then(|ci| ci.current.as_ref())
            .context("missing CI result")?;
        let run = current.run.as_ref().context("missing verified CI run")?;
        apply(
            row,
            &access,
            WatchEvent::Rechecked(RecheckResult {
                ticket,
                outcome: if run.passed {
                    CheckOutcome::Passed
                } else {
                    CheckOutcome::ReproducedFailure
                },
                evidence: evidence(current).context("missing CI evidence")?,
                at: now,
            }),
        )?;
    }
    Ok(())
}

fn card(w: &Work, row: &Row, now: i64) -> Result<Value> {
    let ci = row.ci.as_ref().context("missing CI watch")?;
    let access = access(w, row, now)?;
    let state = row.watch.current_state(&access);
    let status = if changed(w, row) || row.watch.state() == WatchState::Replaced {
        "replaced"
    } else if ci.until <= now
        || ci.reads_left == 0
        || w.stage != WorkStage::Done
        || row.watch.state() == WatchState::Revoked
    {
        "stopped"
    } else if !fresh_read(row, now) {
        "unknown"
    } else {
        match state {
            Some(WatchState::Passed) => "healthy",
            Some(WatchState::ReproducedFailure)
                if row.watch.problem().is_some_and(|p| p.deferred) =>
            {
                "paused"
            }
            Some(WatchState::ReproducedFailure) => "changed",
            _ => "unknown",
        }
    };
    let visible = ci
        .current
        .as_ref()
        .filter(|_| fresh_read(row, now) && !matches!(status, "replaced" | "stopped"));
    let current = visible.filter(|s| {
        matches!(status, "healthy" | "changed" | "paused") && same_check(&ci.baseline, s)
    });
    let base = ci
        .baseline
        .run
        .as_ref()
        .context("missing baseline receipt")?;
    Ok(json!({
        "workId":w.id, "version":row.version, "status":status, "kind":"ci",
        "path":ci.baseline.path, "pointer":"", "baseline":ci.baseline.head,
        "commit":visible.map(|s| &s.head), "checkedAt":row.checked_at,
        "repairsLeft":0, "deadline":0, "ready":false,
        "ci":{"workflowId":ci.baseline.workflow_id.to_string(), "provider":"github-actions",
            "baselineRun":base.id.to_string(), "baselineAttempt":base.attempt,
            "currentRun":current.and_then(|s|s.run.as_ref()).map(|r|r.id.to_string()),
            "currentAttempt":current.and_then(|s|s.run.as_ref()).map(|r|r.attempt),
            "readsLeft":ci.reads_left,"until":ci.until}
    }))
}

// A queued job owns a slot but no read budget. The lease remains in the actual
// blocking worker until the provider returns, including unwind or shutdown.
const MAX_ACTIVE_CI: usize = 2;

#[derive(Default)]
pub(in crate::application::service::akra_work) struct CiWorkers {
    active: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

struct CiLease {
    workers: Arc<CiWorkers>,
    work: String,
}

/// Release the active slot before waking waiters on both return and unwind.
/// A completion callback panic must not become a second panic inside unwinding.
struct CiCompletion<F: FnOnce()> {
    lease: Option<CiLease>,
    done: Option<F>,
}

impl<F: FnOnce()> Drop for CiCompletion<F> {
    fn drop(&mut self) {
        drop(self.lease.take());
        if let Some(done) = self.done.take() {
            let already_unwinding = std::thread::panicking();
            if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(done)) {
                if already_unwinding {
                    // Avoid both a double panic and a panic in the payload's destructor.
                    std::mem::forget(payload);
                } else {
                    std::panic::resume_unwind(payload);
                }
            }
        }
    }
}

impl CiWorkers {
    fn claim(self: &Arc<Self>, work: &str) -> Option<CiLease> {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.len() >= MAX_ACTIVE_CI || !active.insert(work.into()) {
            return None;
        }
        Some(CiLease {
            workers: self.clone(),
            work: work.into(),
        })
    }

    fn dispatch(
        self: &Arc<Self>,
        work: &str,
        run: impl FnOnce() + Send + 'static,
        done: impl FnOnce() + Send + 'static,
    ) -> bool {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return false;
        };
        let Some(lease) = self.claim(work) else {
            return false;
        };
        let completion = CiCompletion {
            lease: Some(lease),
            done: Some(done),
        };
        let _job = runtime.spawn_blocking(move || {
            let _completion = completion;
            run();
        });
        true
    }
    pub(in crate::application::service::akra_work) fn busy(&self) -> bool {
        !self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }
}

impl Drop for CiLease {
    fn drop(&mut self) {
        self.workers
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.work);
    }
}

// The host supplies its actual project epoch and clock; only local reservation
// and publication hold the scanner mutex. No provider I/O holds that mutex.
struct CiRead<'a> {
    ledger: &'a dyn ManyProjectStore,
    store: &'a dyn AkraWorkStorePort,
    fresh: &'a dyn Fn() -> Result<()>,
    now: &'a dyn Fn() -> i64,
    gate: &'a std::sync::Mutex<()>,
}

impl CiRead<'_> {
    fn ensure_current(&self, w: &Work, row: &Row) -> Result<()> {
        (self.fresh)()?;
        ensure!(
            self.ledger.watches()?.iter().any(|current| current == row),
            "CI watch changed"
        );
        ensure!(self.store.work(&w.id)?.as_ref() == Some(w), "work changed");
        (self.fresh)()
    }

    // The enclosing scanner already holds the local gate. Listing never
    // reserves a read, contacts the provider, or changes the durable ledger.
    fn cached(&self, w: &Work, row: &Row) -> Result<Value> {
        self.ensure_current(w, row)?;
        card(w, row, (self.now)())
    }

    fn poll(
        &self,
        w: &Work,
        row: &mut Row,
        reserved: impl FnOnce(),
        fetch: impl FnOnce(&crate::domain::akra_work::WorkRepository, u64) -> Result<Option<CiSnapshot>>,
    ) -> Result<()> {
        let workflow = {
            let _turn = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // A queued task may have been replaced, revoked or expired. It
            // spends nothing until the actual worker wins this reservation.
            self.ensure_current(w, row)?;
            let version = row.version;
            let workflow = begin_read(w, row, (self.now)())?;
            row.version += 1;
            (self.fresh)()?;
            // Persist the charge before I/O. A restart observes an unknown result.
            self.ledger.set_watch(w, version, Some(row), false)?;
            workflow
        };
        // Make the unknown reservation visible while the provider is blocked.
        reserved();
        // A concurrent revoke, decision edit, or new watch can win after the
        // reservation CAS. Re-read authority immediately before provider I/O.
        self.ensure_current(w, row)?;
        let current_time = (self.now)();
        ensure!(
            current_time >= row.checked_at
                && row.ci.as_ref().is_some_and(|ci| current_time < ci.until),
            "CI read reservation expired"
        );
        let repository = w.repository.as_ref().context("missing repository")?;
        // This may block the worker, not the scanner or a different watch.
        let result = fetch(repository, workflow)?;
        let _turn = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.ensure_current(w, row)?;
        let version = row.version;
        finish_read(w, row, (self.now)(), result)?;
        row.version += 1;
        (self.fresh)()?;
        // Work and watch CAS reject a concurrent user edit, revoke or replacement.
        self.ledger.set_watch(w, version, Some(row), false)?;
        Ok(())
    }
}

impl AkraWorkHost {
    pub(super) fn check_ci(&self, w: Work, row: Row, locks: u64) -> Result<Value> {
        let read = CiRead {
            ledger: self.watch_store()?,
            store: self.store.as_ref(),
            fresh: &|| self.fresh(locks),
            now: self.now.as_ref(),
            gate: &self.checking_watches,
        };
        read.cached(&w, &row)
    }

    pub(super) fn schedule_ci(self: &Arc<Self>, w: Work, row: Row, locks: u64) {
        let invalidated = changed(&w, &row)
            && !matches!(
                row.watch.state(),
                WatchState::Replaced | WatchState::Revoked
            );
        if self.planner.get().is_none() || !(invalidated || poll_due(&w, &row, (self.now)())) {
            return;
        }
        let host = self.clone();
        let changed = self.changes.clone();
        let work_id = w.id.clone();
        self.ci_workers.dispatch(
            &work_id,
            move || {
                if let Err(error) = host.observe_ci(w, row, locks) {
                    tracing::debug!(%error, "CI watch read not published");
                }
            },
            move || {
                // Wake other due watches skipped by the full pool only after
                // the actual worker returns, including its blocking provider.
                changed.send_replace(());
            },
        );
    }
    fn observe_ci(&self, w: Work, mut row: Row, locks: u64) -> Result<()> {
        let ledger = self.watch_store()?;
        let fresh = || {
            self.fresh(locks)?;
            ensure!(self.eligible(&w)? == locks, "CI project changed");
            Ok(())
        };
        let read = CiRead {
            ledger,
            store: self.store.as_ref(),
            fresh: &fresh,
            now: self.now.as_ref(),
            gate: &self.checking_watches,
        };
        if changed(&w, &row)
            && !matches!(
                row.watch.state(),
                WatchState::Replaced | WatchState::Revoked
            )
        {
            let _turn = self
                .checking_watches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            read.ensure_current(&w, &row)?;
            let access = access(&w, &row, (self.now)())?;
            let version = row.version;
            apply(&mut row, &access, WatchEvent::Invalidate)?;
            row.version += 1;
            fresh()?;
            ledger.set_watch(&w, version, Some(&row), false)?;
        } else {
            read.poll(
                &w,
                &mut row,
                || self.changes.send_replace(()),
                |repository, workflow| {
                    Ok(self
                        .planner
                        .get()
                        .context("planner missing")?
                        .code
                        .ci_check(repository, workflow, None)
                        .ok())
                },
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
