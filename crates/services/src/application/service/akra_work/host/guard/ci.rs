//! User-adopted GitHub Actions checks. The only effect is reading an existing result;
//! no generic repair, workflow dispatch, merge or command execution is allowed.
use super::*;
use crate::application::port::outbound::akra_work_code_port::CiSnapshot;
use crate::application::port::outbound::akra_work_store_port::CiWatch;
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

fn valid_snapshot(snapshot: &CiSnapshot, repository: &str, workflow_id: u64) -> bool {
    snapshot.repository_id == repository
        && snapshot.workflow_id == workflow_id
        && workflow_id > 0
        && valid_sha(&snapshot.head)
        && valid_sha(&snapshot.definition)
        && snapshot.path.starts_with(".github/workflows/")
        && snapshot
            .run
            .as_ref()
            .is_none_or(|r| r.id > 0 && r.attempt > 0 && r.suite_id > 0 && r.app_id > 0)
}

fn same_check(baseline: &CiSnapshot, current: &CiSnapshot) -> bool {
    valid_snapshot(current, &baseline.repository_id, baseline.workflow_id)
        && current.path == baseline.path
        && current.definition == baseline.definition
        && baseline
            .run
            .as_ref()
            .zip(current.run.as_ref())
            .is_some_and(|(old, new)| old.app_id == new.app_id)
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
    target(w).is_ok_and(|t| t != *row.watch.target())
        || row
            .ci
            .as_ref()
            .is_some_and(|ci| ci.decision_digest != digest(w))
}

pub(super) fn act(w: &Work, row: &mut Row, action: Action, now: i64) -> Result<()> {
    ensure!(!changed(w, row), "CI criteria changed");
    let ci = row.ci.as_ref().context("missing CI watch")?;
    ensure!(
        ci.until > now && ci.reads_left > 0 && w.stage == WorkStage::Done,
        "CI watch expired"
    );
    match action {
        Action::Recheck => {
            // A user requests a fresh read, never a workflow dispatch.
            // Keep the last result until the fresh read commits; use zero as a durable due marker.
            row.checked_at = 0;
        }
        Action::Later => {
            let access = access(w, row, now)?;
            ensure!(
                row.watch.current_state(&access) == Some(WatchState::ReproducedFailure),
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
        && now >= row.checked_at
        && (row.checked_at == 0 || now - row.checked_at >= POLL)
}

fn begin_read(w: &Work, row: &mut Row, now: i64) -> Result<u64> {
    ensure!(poll_due(w, row, now), "CI read not due");
    let ci = row.ci.as_mut().context("missing CI watch")?;
    ci.reads_left -= 1;
    ci.current = None;
    row.checked_at = now;
    Ok(ci.baseline.workflow_id)
}

fn finish_read(w: &Work, row: &mut Row, now: i64, result: Option<CiSnapshot>) -> Result<()> {
    let repository = w.repository.as_ref().context("missing repository")?;
    let ci = row.ci.as_mut().context("missing CI watch")?;
    if now < row.checked_at || ci.until <= now {
        return Ok(());
    }
    ci.current = result.filter(|s| valid_snapshot(s, &repository.id.0, ci.baseline.workflow_id));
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
    } else if row.checked_at == 0 || now < row.checked_at || now - row.checked_at >= POLL {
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

impl AkraWorkHost {
    pub(super) fn check_ci(&self, w: Work, mut row: Row, locks: u64) -> Result<Value> {
        let now = (self.now)();
        let ledger = self.watch_store()?;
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
            let version = row.version;
            let workflow = begin_read(&w, &mut row, now)?;
            row.version += 1;
            self.fresh(locks)?;
            // Persist the charge before I/O. A restart observes an unknown result,
            // not a previous pass, and waits until the next bounded read.
            ledger.set_watch(&w, version, Some(&row), false)?;
            self.fresh(locks)?;
            let repository = w.repository.as_ref().context("missing repository")?;
            let result = self
                .planner
                .get()
                .context("planner missing")?
                .code
                .ci_check(repository, workflow, None)
                .ok();
            let version = row.version;
            finish_read(&w, &mut row, (self.now)(), result)?;
            row.version += 1;
            self.fresh(locks)?;
            // Work and watch CAS reject a concurrent user edit, revoke or replacement.
            ledger.set_watch(&w, version, Some(&row), false)?;
            self.changes.send_replace(());
        }
        self.fresh(locks)?;
        ensure!(
            ledger.watches()?.iter().any(|current| current == &row),
            "CI watch changed"
        );
        ensure!(self.store.work(&w.id)?.as_ref() == Some(&w), "work changed");
        self.fresh(locks)?;
        card(&w, &row, (self.now)())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::akra_work_code_port::{CiRun, CodeFile, PinnedFile};
    use crate::domain::akra_work::{Budget, WorkRepository, speech::ProjectKey};

    const NOW: i64 = 1_000_000;
    fn work() -> Work {
        Work {
            id: "work".into(),
            version: 4,
            project: "alpha".into(),
            project_id: Some(ProjectKey {
                id: "project".into(),
                generation: 1,
            }),
            repository: Some(WorkRepository {
                id: "R_1".into(),
                workspace: "fixture".into(),
                base_branch: "dev".into(),
            }),
            goal: "feature".into(),
            check: None,
            revision: 3,
            stage: WorkStage::Done,
            decisions: vec![],
            questions: vec![],
            sheet: vec![],
            chunks: vec![],
            budget: Budget {
                sends_left: 9,
                until: NOW + WEEK,
            },
        }
    }
    fn snapshot(head: char, run: u64, passed: bool) -> CiSnapshot {
        CiSnapshot {
            repository_id: "R_1".into(),
            head: head.to_string().repeat(40),
            workflow_id: 42,
            path: ".github/workflows/ci.yml".into(),
            definition: "f".repeat(40),
            run: Some(CiRun {
                id: run,
                attempt: 1,
                suite_id: run + 100,
                app_id: 123,
                passed,
            }),
        }
    }
    struct Code(CiSnapshot);
    impl AkraWorkCodePort for Code {
        fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
            unreachable!()
        }
        fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
            unreachable!()
        }
        fn read_at(&self, _: &str, revision: &str, _: &str) -> Result<Option<PinnedFile>> {
            Ok(Some(PinnedFile {
                commit: revision.into(),
                text: "{\"flag\":true}".into(),
            }))
        }
        fn ci_check(&self, _: &WorkRepository, _: u64, _: Option<&str>) -> Result<CiSnapshot> {
            Ok(self.0.clone())
        }
    }
    fn adopted(w: &Work) -> Row {
        adopt(
            w,
            42,
            &"a".repeat(40),
            "independent-review",
            NOW,
            &Code(snapshot('a', 1, true)),
        )
        .unwrap()
    }
    fn read(w: &Work, row: &mut Row, now: i64, s: Option<CiSnapshot>) -> String {
        begin_read(w, row, now).unwrap();
        finish_read(w, row, now, s).unwrap();
        card(w, row, now).unwrap()["status"]
            .as_str()
            .unwrap()
            .into()
    }

    #[test]
    fn adoption_requires_the_exact_completed_pass_and_preserves_old_json_rows() {
        let w = work();
        for s in [
            snapshot('b', 1, true),
            snapshot('a', 1, false),
            CiSnapshot {
                run: None,
                ..snapshot('a', 1, true)
            },
            CiSnapshot {
                repository_id: "R_2".into(),
                ..snapshot('a', 1, true)
            },
            CiSnapshot {
                workflow_id: 43,
                ..snapshot('a', 1, true)
            },
        ] {
            assert!(adopt(&w, 42, &"a".repeat(40), "proof", NOW, &Code(s)).is_err());
        }
        let old = track(
            &w,
            "preferences.json".into(),
            "/flag".into(),
            &"a".repeat(40),
            "proof",
            NOW,
            &Code(snapshot('a', 1, true)),
        )
        .unwrap();
        let value = serde_json::to_value(&old).unwrap();
        assert!(value.get("ci").is_none());
        assert_eq!(serde_json::from_value::<Row>(value).unwrap(), old);
        let row = adopted(&w);
        assert_eq!(
            serde_json::from_value::<Row>(serde_json::to_value(&row).unwrap()).unwrap(),
            row
        );
        assert_eq!(row.repairs_left, 0);
    }

    #[test]
    fn exact_rechecks_notify_once_and_recovery_never_dispatches() {
        let mut w = work();
        let original = w.clone();
        let mut row = adopted(&w);
        assert_eq!(
            read(&w, &mut row, NOW, Some(snapshot('a', 1, true))),
            "healthy"
        );
        let mut now = NOW + POLL;
        for n in 0..10 {
            assert_eq!(
                read(&w, &mut row, now, Some(snapshot('b', 2, false))),
                "changed"
            );
            let id = row.watch.problem().unwrap().id;
            if n == 0 {
                let current_access = access(&original, &row, now).unwrap();
                assert!(reserve(&mut w, &mut row, &current_access, true).is_err());
                assert!(act(&w, &mut row, Action::Grant, now).is_err());
                assert!(act(&w, &mut row, Action::Once, now).is_err());
                assert!(act(&w, &mut row, Action::Reconfirm, now).is_err());
            }
            assert_eq!(row.watch.problem().unwrap().id, id);
            assert!(!poll_due(&w, &row, now + 1));
            now += POLL;
        }
        // Only one incident despite ten reads of the same run.
        assert_eq!(row.watch.results().len(), 1);
        act(&w, &mut row, Action::Later, now - 1).unwrap();
        assert_eq!(card(&w, &row, now - 1).unwrap()["status"], "paused");
        let mut rerun = snapshot('b', 2, true);
        rerun.run.as_mut().unwrap().attempt = 2;
        assert_eq!(read(&w, &mut row, now, Some(rerun)), "healthy");
        assert_eq!(row.watch.history().len(), 1);
        assert_eq!(w, original);
        assert!(row.follow_up.is_none() && row.dot.is_none());
    }

    #[test]
    fn unavailable_or_replaced_sources_are_never_pass_or_failure() {
        let w = work();
        let mut row = adopted(&w);
        let variants = [
            None,
            Some(CiSnapshot {
                run: None,
                ..snapshot('b', 2, true)
            }),
            Some(CiSnapshot {
                path: ".github/workflows/moved.yml".into(),
                ..snapshot('b', 2, false)
            }),
            Some(CiSnapshot {
                definition: "c".repeat(40),
                ..snapshot('b', 2, true)
            }),
            Some(CiSnapshot {
                repository_id: "R_2".into(),
                ..snapshot('b', 2, false)
            }),
            Some(CiSnapshot {
                workflow_id: 43,
                ..snapshot('b', 2, true)
            }),
            Some(CiSnapshot {
                run: Some(CiRun {
                    app_id: 124,
                    ..snapshot('b', 2, false).run.unwrap()
                }),
                ..snapshot('b', 2, false)
            }),
        ];
        for (i, s) in variants.into_iter().enumerate() {
            assert_eq!(read(&w, &mut row, NOW + i as i64 * POLL, s), "unknown");
            assert!(row.watch.problem().is_none());
        }
        let mut altered = w.clone();
        altered.goal = "new decision".into();
        assert!(!poll_due(&altered, &row, NOW + 10 * POLL));
        assert_eq!(
            card(&altered, &row, NOW + 10 * POLL).unwrap()["status"],
            "replaced"
        );
        assert!(act(&altered, &mut row, Action::Recheck, NOW + 10 * POLL).is_err());
    }

    #[test]
    fn restart_pending_read_and_expiry_do_not_inherit_success_or_repeat_reads() {
        let w = work();
        let mut row = adopted(&w);
        assert_eq!(
            read(&w, &mut row, NOW, Some(snapshot('a', 1, true))),
            "healthy"
        );
        let before = row.ci.as_ref().unwrap().reads_left;
        begin_read(&w, &mut row, NOW + POLL).unwrap();
        let mut restarted: Row =
            serde_json::from_value(serde_json::to_value(&row).unwrap()).unwrap();
        assert_eq!(restarted.ci.as_ref().unwrap().reads_left, before - 1);
        assert_eq!(
            card(&w, &restarted, NOW + POLL + 1).unwrap()["status"],
            "unknown"
        );
        assert!(!poll_due(&w, &restarted, NOW + POLL + 1));
        assert!(!poll_due(&w, &restarted, NOW - 1));
        act(&w, &mut restarted, Action::Recheck, NOW + POLL + 1).unwrap();
        assert_eq!(
            read(
                &w,
                &mut restarted,
                NOW + POLL + 1,
                Some(snapshot('b', 2, false))
            ),
            "changed"
        );
        assert!(!poll_due(&w, &restarted, NOW + WEEK));
        assert_eq!(
            card(&w, &restarted, NOW + WEEK).unwrap()["status"],
            "stopped"
        );
        assert!(act(&w, &mut restarted, Action::Recheck, NOW + WEEK).is_err());
    }
}
