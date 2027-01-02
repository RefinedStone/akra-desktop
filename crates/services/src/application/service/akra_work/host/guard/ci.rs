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
        merge_refusal: None,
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
    } else if ci.until <= now || ci.reads_left == 0 || w.stage != WorkStage::Done {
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
    let current = ci.current.as_ref().filter(|s| same_check(&ci.baseline, s));
    let base = ci
        .baseline
        .run
        .as_ref()
        .context("missing baseline receipt")?;
    Ok(json!({
        "workId":w.id, "version":row.version, "status":status, "kind":"ci",
        "path":ci.baseline.path, "pointer":"", "baseline":ci.baseline.head,
        "commit":ci.current.as_ref().map(|s| &s.head), "checkedAt":row.checked_at,
        "repairsLeft":0, "deadline":0, "ready":false,
        "ci":{"workflowId":ci.baseline.workflow_id.to_string(), "provider":"github-actions",
            "baselineRun":base.id.to_string(), "baselineAttempt":base.attempt,
            "currentRun":current.and_then(|s|s.run.as_ref()).map(|r|r.id.to_string()),
            "currentAttempt":current.and_then(|s|s.run.as_ref()).map(|r|r.attempt),
            "readsLeft":ci.reads_left,"until":ci.until}
    }))
}

// Keep the reservation, authority reread, read-only provider request and result CAS together.
// The host supplies its actual project epoch and clock; tests can race the same phase.
struct CiRead<'a> {
    ledger: &'a dyn ManyProjectStore,
    store: &'a dyn AkraWorkStorePort,
    fresh: &'a dyn Fn() -> Result<()>,
    now: &'a dyn Fn() -> i64,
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

    fn poll(
        &self,
        w: &Work,
        row: &mut Row,
        now: i64,
        fetch: impl FnOnce(&crate::domain::akra_work::WorkRepository, u64) -> Result<Option<CiSnapshot>>,
    ) -> Result<()> {
        let version = row.version;
        let workflow = begin_read(w, row, now)?;
        row.version += 1;
        (self.fresh)()?;
        // Persist the charge before I/O. A restart observes an unknown result,
        // not a previous pass, and waits until the next bounded read.
        self.ledger.set_watch(w, version, Some(row), false)?;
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
        let result = fetch(repository, workflow)?;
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
    pub(super) fn check_ci(&self, w: Work, mut row: Row, locks: u64) -> Result<Value> {
        let now = (self.now)();
        let ledger = self.watch_store()?;
        let read = CiRead {
            ledger,
            store: self.store.as_ref(),
            fresh: &|| self.fresh(locks),
            now: self.now.as_ref(),
        };
        if changed(&w, &row)
            && !matches!(
                row.watch.state(),
                WatchState::Replaced | WatchState::Revoked
            )
        {
            let access = access(&w, &row, now)?;
            let version = row.version;
            apply(&mut row, &access, WatchEvent::Invalidate)?;
            row.version += 1;
            self.fresh(locks)?;
            ledger.set_watch(&w, version, Some(&row), false)?;
            self.changes.send_replace(());
        } else if poll_due(&w, &row, now) {
            read.poll(&w, &mut row, now, |repository, workflow| {
                Ok(self
                    .planner
                    .get()
                    .context("planner missing")?
                    .code
                    .ci_check(repository, workflow, None)
                    .ok())
            })?;
            self.changes.send_replace(());
        }
        read.ensure_current(&w, &row)?;
        card(&w, &row, (self.now)())
    }
}

#[cfg(test)]
mod tests;
