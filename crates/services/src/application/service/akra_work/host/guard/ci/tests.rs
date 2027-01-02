mod host_phase;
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
        pending: None,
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
    let mut first_incident = None;
    for n in 0..10 {
        assert_eq!(
            read(&w, &mut row, now, Some(snapshot('b', 2, false))),
            "changed"
        );
        let id = row.watch.problem().unwrap().id;
        assert_eq!(*first_incident.get_or_insert(id), id);
        if n == 0 {
            let current_access = access(&original, &row, now).unwrap();
            assert!(reserve(&mut w, &mut row, &current_access, true).is_err());
            assert!(act(&w, &mut row, Action::Grant, now).is_err());
            assert!(act(&w, &mut row, Action::Once, now).is_err());
            assert!(act(&w, &mut row, Action::Reconfirm, now).is_err());
        }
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
    let mut restarted: Row = serde_json::from_value(serde_json::to_value(&row).unwrap()).unwrap();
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

#[test]
fn explicit_recheck_clears_current_receipt_and_cannot_defer_stale_failure() {
    let w = work();
    let mut row = adopted(&w);
    assert_eq!(
        read(&w, &mut row, NOW, Some(snapshot('b', 2, false))),
        "changed"
    );
    assert!(act(&w, &mut row, Action::Later, NOW + POLL).is_err());
    act(&w, &mut row, Action::Recheck, NOW + 1).unwrap();
    let view = card(&w, &row, NOW + 1).unwrap();
    assert_eq!(view["status"], "unknown");
    assert_eq!(view["ci"]["currentRun"], Value::Null);
    assert_eq!(view["commit"], Value::Null);
    assert!(act(&w, &mut row, Action::Later, NOW + 1).is_err());
    assert_eq!(row.watch.results().len(), 1);
    assert_eq!(
        read(&w, &mut row, NOW + 1, Some(snapshot('b', 2, false))),
        "changed"
    );
}

#[test]
fn a_rerun_cannot_regress_after_restart_or_provider_unavailability() {
    let w = work();
    let mut row = adopted(&w);
    let mut failure = snapshot('b', 2, false);
    failure.run.as_mut().unwrap().attempt = 2;
    assert_eq!(read(&w, &mut row, NOW, Some(failure.clone())), "changed");
    let incident = row.watch.problem().unwrap().id;
    assert_eq!(read(&w, &mut row, NOW + POLL, None), "unknown");
    let mut row: Row = serde_json::from_value(serde_json::to_value(&row).unwrap()).unwrap();

    let mut contradictory = failure.clone();
    contradictory.run.as_mut().unwrap().passed = true;
    let mut wrong_head = failure.clone();
    wrong_head.head = "c".repeat(40);
    for (index, candidate) in [snapshot('b', 2, true), contradictory, wrong_head]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            read(
                &w,
                &mut row,
                NOW + (2 + index as i64) * POLL,
                Some(candidate)
            ),
            "unknown"
        );
        assert_eq!(row.watch.problem().unwrap().id, incident);
        assert_eq!(row.watch.results().len(), 1);
        assert_eq!(
            card(&w, &row, NOW + (2 + index as i64) * POLL).unwrap()["ci"]["currentRun"],
            Value::Null
        );
    }

    let run = failure.run.as_mut().unwrap();
    run.attempt = 3;
    run.passed = true;
    assert_eq!(read(&w, &mut row, NOW + 5 * POLL, Some(failure)), "healthy");
    assert_eq!(row.watch.history().len(), 1);
    assert_eq!(
        read(&w, &mut row, NOW + 6 * POLL, Some(snapshot('b', 2, false))),
        "unknown"
    );
    assert_eq!(
        read(&w, &mut row, NOW + 7 * POLL, Some(snapshot('c', 3, true))),
        "healthy"
    );
}

#[test]
fn delayed_result_cannot_reappear_after_reservation_expires() {
    let w = work();
    let mut row = adopted(&w);
    begin_read(&w, &mut row, NOW + WEEK - 1).unwrap();
    finish_read(&w, &mut row, NOW + WEEK, Some(snapshot('b', 2, false))).unwrap();
    assert!(row.ci.as_ref().unwrap().current.is_none());
    assert_eq!(card(&w, &row, NOW + WEEK).unwrap()["status"], "stopped");
    assert!(row.watch.results().is_empty());
}

fn attempt(head: char, run: u64, number: u64, passed: bool) -> CiSnapshot {
    let mut snapshot = snapshot(head, run, passed);
    snapshot.run.as_mut().unwrap().attempt = number;
    snapshot
}

fn pending(head: char, run: u64, number: u64) -> CiSnapshot {
    let mut snapshot = attempt(head, run, number, false);
    snapshot.pending = snapshot.run.take().as_ref().map(Into::into);
    snapshot
}

#[test]
fn pending_higher_attempt_survives_recheck_outage_and_restart() {
    let w = work();
    let mut row = adopted(&w);
    assert_eq!(
        read(&w, &mut row, NOW, Some(attempt('b', 2, 2, true))),
        "healthy"
    );
    assert_eq!(
        read(&w, &mut row, NOW + POLL, Some(pending('b', 2, 3))),
        "unknown"
    );
    assert_eq!(
        card(&w, &row, NOW + POLL).unwrap()["ci"]["currentRun"],
        Value::Null
    );
    act(&w, &mut row, Action::Recheck, NOW + POLL + 1).unwrap();
    assert_eq!(read(&w, &mut row, NOW + POLL + 1, None), "unknown");
    let mut row: Row = serde_json::from_value(serde_json::to_value(&row).unwrap()).unwrap();
    assert_eq!(
        read(
            &w,
            &mut row,
            NOW + 2 * POLL + 1,
            Some(attempt('b', 2, 2, true))
        ),
        "unknown"
    );
    assert_eq!(
        row.ci
            .as_ref()
            .unwrap()
            .attempts
            .last()
            .unwrap()
            .cursor
            .attempt,
        3
    );
    assert_eq!(
        read(
            &w,
            &mut row,
            NOW + 3 * POLL + 1,
            Some(attempt('b', 2, 3, false))
        ),
        "changed"
    );
    let incident = row.watch.problem().unwrap().id;
    assert_eq!(
        read(
            &w,
            &mut row,
            NOW + 4 * POLL + 1,
            Some(attempt('b', 2, 3, true))
        ),
        "unknown"
    );
    assert_eq!(row.watch.problem().unwrap().id, incident);
    assert_eq!(
        read(
            &w,
            &mut row,
            NOW + 5 * POLL + 1,
            Some(attempt('b', 2, 4, true))
        ),
        "healthy"
    );
}

#[test]
fn pending_attempt_watermark_survives_head_a_to_b_to_a() {
    let w = work();
    let mut row = adopted(&w);
    assert_eq!(read(&w, &mut row, NOW, Some(pending('b', 2, 5))), "unknown");
    assert_eq!(
        read(&w, &mut row, NOW + POLL, Some(attempt('c', 3, 1, true))),
        "healthy"
    );
    assert_eq!(
        read(&w, &mut row, NOW + 2 * POLL, Some(attempt('b', 2, 4, true))),
        "unknown"
    );
    let mut wrong_suite = attempt('b', 2, 5, true);
    wrong_suite.run.as_mut().unwrap().suite_id += 1;
    assert_eq!(
        read(&w, &mut row, NOW + 3 * POLL, Some(wrong_suite)),
        "unknown"
    );
    assert_eq!(
        read(&w, &mut row, NOW + 4 * POLL, Some(attempt('b', 2, 5, true))),
        "healthy"
    );
    assert_eq!(row.ci.as_ref().unwrap().attempts.len(), 2);
}

#[test]
fn unbound_pending_receipts_cannot_poison_attempt_floors() {
    let w = work();
    let mut row = adopted(&w);
    let mut wrong_app = pending('b', 2, 9);
    wrong_app.pending.as_mut().unwrap().app_id += 1;
    let mut wrong_path = pending('b', 2, 9);
    wrong_path.path = ".github/workflows/moved.yml".into();
    let mut wrong_definition = pending('b', 2, 9);
    wrong_definition.definition = "e".repeat(40);
    let mut wrong_repo = pending('b', 2, 9);
    wrong_repo.repository_id = "other".into();
    let mut wrong_workflow = pending('b', 2, 9);
    wrong_workflow.workflow_id = 43;
    let mut zero_attempt = pending('b', 2, 0);
    zero_attempt.pending.as_mut().unwrap().suite_id = 0;
    let mut both = pending('b', 2, 9);
    both.run = attempt('b', 2, 9, true).run;
    for (i, invalid) in [
        wrong_app,
        wrong_path,
        wrong_definition,
        wrong_repo,
        wrong_workflow,
        zero_attempt,
        both,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            read(&w, &mut row, NOW + i as i64 * POLL, Some(invalid)),
            "unknown"
        );
        assert!(row.ci.as_ref().unwrap().attempts.is_empty());
        assert!(row.watch.results().is_empty());
    }
    assert_eq!(
        read(&w, &mut row, NOW + 7 * POLL, Some(attempt('b', 2, 2, true))),
        "healthy"
    );
}

#[test]
fn watermark_bound_is_fail_closed_without_evicting_old_identity() {
    let w = work();
    let mut row = adopted(&w);
    row.ci.as_mut().unwrap().attempts = (2..2 + u64::from(READS))
        .map(|id| attempt_observation(&pending('b', id, 3)).unwrap())
        .collect();
    let first = row.ci.as_ref().unwrap().attempts[0].clone();
    assert_eq!(
        read(&w, &mut row, NOW, Some(attempt('c', 10000, 1, true))),
        "unknown"
    );
    assert_eq!(row.ci.as_ref().unwrap().attempts.len(), READS as usize);
    assert_eq!(row.ci.as_ref().unwrap().attempts[0], first);
    assert_eq!(
        read(&w, &mut row, NOW + POLL, Some(attempt('b', 2, 2, true))),
        "unknown"
    );
    assert_eq!(
        read(&w, &mut row, NOW + 2 * POLL, Some(attempt('b', 2, 3, true))),
        "healthy"
    );
    assert_eq!(row.ci.as_ref().unwrap().attempts.len(), READS as usize);
}

#[test]
fn legacy_completed_evidence_and_verified_pending_are_monotonic() {
    let w = work();
    let mut row = adopted(&w);
    assert_eq!(
        read(&w, &mut row, NOW, Some(attempt('b', 2, 3, true))),
        "healthy"
    );
    // Prior versions have the completed observation ledger, but no new field.
    let mut legacy = serde_json::to_value(&row).unwrap();
    legacy["ci"].as_object_mut().unwrap().remove("attempts");
    let mut row: Row = serde_json::from_value(legacy).unwrap();
    assert!(row.ci.as_ref().unwrap().attempts.is_empty());
    assert_eq!(
        read(&w, &mut row, NOW + POLL, Some(pending('b', 2, 2))),
        "unknown"
    );
    assert_eq!(
        read(
            &w,
            &mut row,
            NOW + 2 * POLL,
            Some(attempt('b', 2, 3, false))
        ),
        "unknown"
    );
    assert!(row.ci.as_ref().unwrap().attempts.is_empty());
    assert_eq!(
        read(&w, &mut row, NOW + 3 * POLL, Some(pending('b', 2, 4))),
        "unknown"
    );
    assert_eq!(
        read(&w, &mut row, NOW + 4 * POLL, Some(attempt('c', 2, 4, true))),
        "unknown"
    );
    assert_eq!(
        read(&w, &mut row, NOW + 5 * POLL, Some(attempt('b', 2, 4, true))),
        "healthy"
    );
}
