use super::*;

fn chain() -> (Journal, Driver) {
    let (j, mut d) = (Journal::default(), Driver::default());
    ready(&j, &mut d);
    let mut book = j.load().unwrap();
    let b = &mut book.goals[0];
    b.tasks.truncate(1);
    b.tasks[0].acceptance_criteria = vec!["file:result.txt".into()];
    b.project = Some(ProjectLink {
        id: "app".into(),
        after: vec!["a".into()],
    });
    for (id, after) in [("a", vec![]), ("c", vec!["one".into()])] {
        let mut goal = book.goals[0].clone();
        goal.id = id.into();
        goal.thread_id = id.into();
        goal.target = d.room(id).unwrap().target;
        goal.last = None;
        goal.project.as_mut().unwrap().after = after;
        book.goals.push(goal);
    }
    j.save(&mut book).unwrap();
    (j, d)
}

fn command(j: &Journal, d: &mut Driver, action: &str) -> Result<Value> {
    let g = item(j);
    let p = json!({"id":g.id,"revision":g.revision,"action":action,"confirmed":true});
    service(j).control(d, &p, 40)
}

#[test]
fn audit_cancelled_prerequisite_cannot_be_confirmed_without_evidence() {
    for missing in [false, true] {
        let (j, mut d) = chain();
        let mut book = j.load().unwrap();
        if missing {
            book.goals.remove(1);
        } else {
            book.goals[1].phase = Phase::Cancelled;
        }
        j.save(&mut book).unwrap();
        service(&j).tick(&mut d, 30).unwrap();
        let held = item(&j);
        assert_eq!(held.phase, Phase::Blocked);
        assert!(held.reason.contains("선행 목표"));
        assert!(command(&j, &mut d, "resume").is_err());
        assert!(command(&j, &mut d, "confirm").is_err());
        assert_eq!(item(&j), held);

        // Restart with an older journal that already allowed resume.
        let mut book: Book = serde_json::from_value(json!(j.load().unwrap())).unwrap();
        book.goals[0].phase = Phase::Verify;
        j.save(&mut book).unwrap();
        assert!(command(&j, &mut d, "confirm").is_err());
        for now in 41..45 {
            service(&j).tick(&mut d, now).unwrap();
        }
        assert_eq!(item(&j).index, 0);
        assert_eq!(d.send_rooms, ["t"]);
        let view = command(&j, &mut d, "list").unwrap();
        let b = view["goals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["id"] == "one")
            .unwrap();
        assert_eq!(b["projectGate"], "broken");
        assert_eq!(view["projects"][0]["complete"], false);
        assert_eq!(view["projects"][0]["done"], 0);
    }
}

pub(super) fn verified(g: &Goal) -> GoalVerificationRecord {
    GoalVerificationRecord {
        unresolved_failures: vec![],
        task_id: g.tasks[0].id.clone(),
        plan_version: g.plan_version,
        attempt: g.sequence,
        status: CriterionStatus::Passed,
        criteria: vec![CriterionVerification {
            index: 0,
            source: CriterionSource::WorkspaceFile,
            status: CriterionStatus::Passed,
        }],
        source: None,
        artifact_digest: None,
        next_check_at: None,
    }
}

#[test]
fn manual_and_automatic_completion_require_the_current_machine_evidence() {
    for case in [
        "absent",
        "incomplete",
        "version",
        "step",
        "attempt",
        "empty",
        "index",
        "source",
        "unavailable",
        "duplicate",
        "parent",
    ] {
        let (j, mut d) = chain();
        let mut book = j.load().unwrap();
        book.goals[1].phase = if case == "parent" {
            Phase::Paused
        } else {
            Phase::Done
        };
        let g = &mut book.goals[0];
        g.phase = Phase::Verify;
        g.auto = true;
        g.report = Some("ready".into());
        let mut record = verified(g);
        match case {
            "incomplete" => record.status = CriterionStatus::Unavailable,
            "version" => record.plan_version += 1,
            "step" => record.task_id = "old".into(),
            "attempt" => record.attempt += 1,
            "empty" => record.criteria.clear(),
            "index" => record.criteria[0].index = 1,
            "source" => record.criteria[0].source = CriterionSource::GithubCheck,
            "unavailable" => {
                record.status = CriterionStatus::Unavailable;
                record.criteria[0].status = CriterionStatus::Unavailable;
                record.criteria[0].source = CriterionSource::UserReview;
            }
            "duplicate" => record.criteria.push(record.criteria[0].clone()),
            _ => {}
        }
        g.verification = (case != "absent").then_some(record);
        j.save(&mut book).unwrap();
        assert!(command(&j, &mut d, "confirm").is_err(), "{case}");
        for now in 41..44 {
            service(&j).tick(&mut d, now).unwrap();
        }
        assert_eq!(item(&j).index, 0, "{case}");
        assert_eq!(d.send_rooms, ["t"], "{case}");
    }
}

#[test]
fn a_verified_project_runs_each_successor_once_and_counts_all_three() {
    let (j, mut d) = chain();
    for (now, room) in [(20, "a"), (30, "t"), (40, "c")] {
        service(&j).tick(&mut d, now).unwrap();
        assert_eq!(d.send_rooms.last().unwrap(), room);
        report(&mut d, "T1", "done", "ready");
        service(&j).tick(&mut d, now + 1).unwrap();
    }
    service(&j).tick(&mut d, 50).unwrap();
    assert_eq!(d.send_rooms, ["t", "a", "t", "c"]);
    let view = command(&j, &mut d, "list").unwrap();
    assert_eq!(view["projects"][0]["complete"], true);
    assert_eq!(view["projects"][0]["done"], 3);
    assert_eq!(item(&j).verified_steps.len(), 1);
}

#[test]
fn an_old_done_entry_cannot_hide_a_missing_prerequisite_from_the_next_goal() {
    let (j, mut d) = chain();
    let mut book = j.load().unwrap();
    book.goals.remove(1);
    book.goals[0].phase = Phase::Done;
    j.save(&mut book).unwrap();
    service(&j).tick(&mut d, 20).unwrap();
    let held = j.load().unwrap();
    assert_eq!(held.goals[1].phase, Phase::Blocked);
    assert_eq!(d.send_rooms, ["t"]);
    assert!(!project_summaries(&held.goals)[0].complete);
}

#[test]
fn a_legacy_manual_goal_can_still_confirm_qualitative_work() {
    let (j, mut d) = (Journal::default(), Driver::default());
    ready(&j, &mut d);
    let mut stored = json!(j.load().unwrap());
    stored.as_object_mut().unwrap().remove("schema");
    let old = stored["goals"][0].as_object_mut().unwrap();
    old.remove("planVersion");
    old.remove("verification");
    old.insert("phase".into(), json!("verify"));
    old.insert("report".into(), json!("ready to inspect"));
    let mut book: Book = serde_json::from_value(stored).unwrap();
    book.goals[0].tasks.truncate(1);
    j.save(&mut book).unwrap();
    command(&j, &mut d, "confirm").unwrap();
    assert_eq!(item(&j).phase, Phase::Done);
    assert_eq!(d.send_rooms, ["t"]);
}

#[test]
fn a_reopened_parent_holds_an_in_flight_result_and_a_linked_pull() {
    for pull in [false, true] {
        let (j, mut d) = chain();
        let mut book = j.load().unwrap();
        book.goals[1].phase = Phase::Done;
        if pull {
            book.goals[0].tasks[0].acceptance_criteria = vec!["pr-merge:6".into()];
        }
        j.save(&mut book).unwrap();
        let host = service(&j).with_pulls(Box::new(super::changes::Merged));
        if pull {
            host.control(&mut d, &super::changes::pull_request(&item(&j), 0, None), 6)
                .unwrap();
        } else {
            host.tick(&mut d, 6).unwrap();
            report(&mut d, "T1", "done", "ready");
        }
        let mut book = j.load().unwrap();
        book.goals[1].phase = Phase::Blocked;
        j.save(&mut book).unwrap();
        let p = json!({"action":"check","id":"one","revision":item(&j).revision});
        host.control(&mut d, &p, 12).unwrap();
        host.tick(&mut d, 13).unwrap();
        assert_eq!(item(&j).index, 0);
        assert!(!d.send_rooms.iter().any(|room| room == "c"));
        assert!(
            item(&j)
                .pull
                .as_ref()
                .is_none_or(|binding| binding.receipt.is_none())
        );
    }
}

#[test]
fn confirming_processes_checks_machine_criteria_without_resending_the_step() {
    for (action, report_text, status) in [
        ("confirmProcesses", "ready", CriterionStatus::Passed),
        ("confirmProcesses", "missing", CriterionStatus::Failed),
        ("check", "ready", CriterionStatus::Passed),
        ("check", "missing", CriterionStatus::Failed),
    ] {
        let (j, mut d) = (Journal::default(), Driver::default());
        ready(&j, &mut d);
        let mut book = j.load().unwrap();
        book.goals[0].tasks.truncate(1);
        book.goals[0].tasks[0].acceptance_criteria = vec!["file:result.txt".into()];
        j.save(&mut book).unwrap();
        service(&j).tick(&mut d, 12).unwrap();
        d.no_receipt = true;
        report(&mut d, "T1", "done", report_text);
        service(&j).tick(&mut d, 13).unwrap();
        let before = item(&j);
        assert!(before.process_unconfirmed && before.verification.is_none());
        assert!(command(&j, &mut d, "confirm").is_err());
        if action == "check" {
            d.observed = Some(Activity {
                available: true,
                calls: 1,
                terminal: true,
                account_match: AccountMatch::Match,
                room_match: Some(true),
                marker_observed_at: Some(40),
                observed_at: 40,
                ..Activity::default()
            });
        }
        command(&j, &mut d, action).unwrap();
        let checked = item(&j);
        assert_eq!(checked.phase, Phase::Verify);
        assert!(!checked.process_unconfirmed);
        let record = checked.verification.as_ref().unwrap();
        assert!(record.matches_step(&before));
        assert_eq!(record.status, status);
        assert_eq!(record.criteria[0].source, CriterionSource::WorkspaceFile);
        if action == "confirmProcesses" {
            command(&j, &mut d, "check").unwrap();
            assert_eq!(item(&j).verification, checked.verification);
        }
        assert_eq!(
            command(&j, &mut d, "confirm").is_ok(),
            status == CriterionStatus::Passed
        );
        service(&j).tick(&mut d, 41).unwrap();
        assert_eq!(
            item(&j).phase == Phase::Done,
            status == CriterionStatus::Passed
        );
        assert_eq!(d.sends.len(), 2);
    }
}

#[test]
fn restoring_a_prerequisite_rechecks_the_held_response_and_runs_the_successor_once() {
    let (j, mut d) = chain();
    let mut book = j.load().unwrap();
    book.goals[1].phase = Phase::Done;
    j.save(&mut book).unwrap();
    service(&j).tick(&mut d, 6).unwrap();
    report(&mut d, "T1", "done", "ready");
    let mut book = j.load().unwrap();
    book.goals[1].phase = Phase::Blocked;
    j.save(&mut book).unwrap();
    service(&j).tick(&mut d, 7).unwrap();
    let held = item(&j);
    assert_eq!(held.phase, Phase::Blocked);
    assert!(held.verification.is_none());
    assert!(command(&j, &mut d, "resume").is_err());

    let mut book: Book = serde_json::from_value(json!(j.load().unwrap())).unwrap();
    book.goals[1].phase = Phase::Done;
    book.goals[0].plan_version += 1;
    j.save(&mut book).unwrap();
    assert!(command(&j, &mut d, "resume").is_err());
    book.goals[0].plan_version -= 1;
    j.save(&mut book).unwrap();
    command(&j, &mut d, "resume").unwrap();
    let done = item(&j);
    assert_eq!(done.phase, Phase::Done);
    assert_eq!(done.sequence, held.sequence);
    assert_eq!(done.verified_steps.len(), 1);
    for now in 41..44 {
        service(&j).tick(&mut d, now).unwrap();
    }
    assert_eq!(d.send_rooms, ["t", "t", "c"]);
}

#[test]
fn unavailable_files_require_explicit_manual_confirmation_after_process_end() {
    for remote in [false, true] {
        let (j, mut d) = (Journal::default(), Driver::default());
        d.remote = remote;
        ready(&j, &mut d);
        let mut book = j.load().unwrap();
        let g = &mut book.goals[0];
        g.tasks.truncate(1);
        g.tasks[0].acceptance_criteria =
            vec!["file:result.txt".into(), "contains:result.txt:done".into()];
        g.auto = false;
        j.save(&mut book).unwrap();
        service(&j).tick(&mut d, 12).unwrap();
        d.no_receipt = true;
        report(&mut d, "T1", "done", "unreadable");
        service(&j).tick(&mut d, 13).unwrap();
        let before = item(&j);
        assert_eq!(before.phase, Phase::Verify);
        assert!(before.process_unconfirmed && before.verification.is_none());
        command(&j, &mut d, "confirmProcesses").unwrap();
        let checked = item(&j);
        assert!(!checked.process_unconfirmed);
        assert_eq!(
            checked.verification.as_ref().unwrap().status,
            CriterionStatus::Unavailable
        );
        assert!(command(&j, &mut d, "confirm").is_err());
        let p = json!({"id":checked.id,"revision":checked.revision,"action":"confirm","confirmed":true,"unavailableConfirmed":true});
        service(&j).control(&mut d, &p, 41).unwrap();
        let done = item(&j);
        assert_eq!(done.phase, Phase::Done);
        assert_eq!(
            done.verification, checked.verification,
            "machine evidence is never promoted"
        );
        assert_eq!(done.verified_steps.len(), 1);
        let confirmation = done.verified_steps[0].user_confirmation.as_ref().unwrap();
        assert_eq!(confirmation.confirmed_at, 41);
        assert_eq!(confirmation.criteria, done.tasks[0].acceptance_criteria);
        assert_eq!(
            Some(&confirmation.verification),
            checked.verification.as_ref()
        );
        assert!(done.reason.contains("사용자 직접 확인"));
        assert_eq!(j.load().unwrap().required_schema(), 5);
        let view = GoalService::snapshot(&j.load().unwrap());
        assert!(view["goals"][0].get("verifiedSteps").is_none());
        assert_eq!(
            view["goals"][0]["userConfirmedFiles"],
            serde_json::from_str::<Value>(include_str!(
                "../../../../../../../tests/fixtures/goal_unavailable_confirmation_v1.json"
            ))
            .unwrap()["userConfirmedFiles"]
        );
        let mut handed = done.clone();
        handed.previous_rooms.push("old-room".into());
        handed.last = None;
        let summary = super::super::handoff::summary(&handed).unwrap();
        assert!(summary["completed"][0].get("verified").is_none());
        assert_eq!(
            summary["completed"][0]["userConfirmedFiles"]["machineStatus"],
            "unavailable"
        );
        assert_eq!(d.sends.len(), 2, "no retry or real turn");
        let restored: Book = serde_json::from_value(json!(j.load().unwrap())).unwrap();
        assert_eq!(restored.goals[0], done);
    }
}

fn manual_unavailable() -> (Journal, Driver) {
    let (j, mut d) = (Journal::default(), Driver::default());
    ready(&j, &mut d);
    let mut book = j.load().unwrap();
    let g = &mut book.goals[0];
    g.tasks.truncate(1);
    g.tasks[0].acceptance_criteria = vec!["file:result.txt".into(), "looks right".into()];
    g.auto = false;
    j.save(&mut book).unwrap();
    service(&j).tick(&mut d, 12).unwrap();
    d.no_receipt = true;
    report(&mut d, "T1", "done", "unreadable");
    service(&j).tick(&mut d, 13).unwrap();
    command(&j, &mut d, "confirmProcesses").unwrap();
    (j, d)
}

fn attest(host: &GoalService, j: &Journal, d: &mut dyn GoalExecutorPort) -> Result<Value> {
    let g = item(j);
    host.control(
        d,
        &json!({"id":g.id,"revision":g.revision,"action":"confirm",
        "confirmed":true,"unavailableConfirmed":true}),
        41,
    )
}

#[test]
fn unavailable_confirmation_keeps_all_machine_and_authority_guards() {
    for case in [
        "auto",
        "failed",
        "pending",
        "absent",
        "version",
        "attempt",
        "step",
        "index",
        "duplicate",
        "source",
        "parent",
        "active",
        "process",
        "unapproved",
        "missing-confirmation",
        "old-revision",
        "host-check:x:y",
        "ci-check:1:Tests",
        "changes-only:src",
        "pr-merge:1",
        "file:",
        "file:../outside",
        "file:/absolute",
        "file:.git/config",
        "contains:result.txt:",
    ] {
        let (j, mut d) = manual_unavailable();
        let mut book = j.load().unwrap();
        let g = &mut book.goals[0];
        let record = g.verification.as_mut().unwrap();
        match case {
            "auto" => g.auto = true,
            "failed" => record.criteria[0].status = CriterionStatus::Failed,
            "pending" => record.criteria[0].status = CriterionStatus::Pending,
            "version" => record.plan_version += 1,
            "attempt" => record.attempt += 1,
            "step" => record.task_id = "old".into(),
            "index" => record.criteria[0].index = 2,
            "duplicate" => record.criteria[1] = record.criteria[0].clone(),
            "source" => record.criteria[0].source = CriterionSource::UserReview,
            "parent" => {
                g.project = Some(ProjectLink {
                    id: "p".into(),
                    after: vec!["missing".into()],
                })
            }
            "active" => g.active = Some("another".into()),
            "process" => g.process_unconfirmed = true,
            "unapproved" => g.approved = false,
            "absent" => g.verification = None,
            "missing-confirmation" | "old-revision" => (),
            text => {
                g.tasks[0].acceptance_criteria[0] = text.into();
                record.criteria[0].source = CriterionSource::for_criterion(text);
            }
        }
        j.save(&mut book).unwrap();
        let held = item(&j);
        let p = json!({"id":held.id,"revision":held.revision - u64::from(case == "old-revision"),
            "action":"confirm","confirmed":case != "missing-confirmation","unavailableConfirmed":true});
        assert!(service(&j).control(&mut d, &p, 41).is_err(), "{case}");
        assert_eq!(item(&j), held, "{case}");
        assert!(!held.can_finish_step(StepCompletion::Verified), "{case}");
        if case == "auto" {
            for now in 42..45 {
                service(&j).tick(&mut d, now).unwrap();
            }
            assert_eq!(item(&j).index, 0);
        }
        assert_eq!(d.sends.len(), 2, "{case}");
    }
}

struct FreshFiles(Evidence);
impl GoalVerifierPort for FreshFiles {
    fn verify(
        &self,
        _: &Room,
        task: &Task,
        _: VerifyGoalAttempt<'_>,
        _: &str,
    ) -> VerificationEvidence {
        let mut facts = test_evidence(self.0.clone());
        facts.criteria = task
            .acceptance_criteria
            .iter()
            .enumerate()
            .map(|(index, text)| CriterionVerification {
                index,
                source: CriterionSource::for_criterion(text),
                status: if index == 0 {
                    CriterionStatus::from(&self.0)
                } else {
                    CriterionStatus::Unavailable
                },
            })
            .collect();
        facts
    }
}

#[test]
fn manual_confirmation_rechecks_files_and_preserves_failures_until_machine_repair() {
    for result in [
        Evidence::Fail("missing".into()),
        Evidence::Pass,
        Evidence::Pending,
    ] {
        let (j, mut d) = manual_unavailable();
        let host = GoalService::new(Box::new(j.clone()), Box::new(FreshFiles(result.clone())));
        attest(&host, &j, &mut d).unwrap();
        let checked = item(&j);
        assert_eq!(checked.index, 0, "changed facts require a new decision");
        assert!(checked.verified_steps.is_empty());
        assert_eq!(
            checked.verification.as_ref().unwrap().criteria[0].status,
            CriterionStatus::from(&result)
        );
        assert_eq!(d.sends.len(), 2);
        if matches!(result, Evidence::Fail(_)) {
            // The file becomes inaccessible after the known failure. Rechecking must not erase it.
            let host = GoalService::new(
                Box::new(j.clone()),
                Box::new(FreshFiles(Evidence::NeedsReview)),
            );
            let mut book = j.load().unwrap();
            host.verify_step(
                &mut book.goals[0],
                &d.room("t").unwrap(),
                42,
                false,
                None,
                true,
            );
            j.save(&mut book).unwrap();
            assert_eq!(
                item(&j).verification.as_ref().unwrap().unresolved_failures,
                [0]
            );
            assert_eq!(j.load().unwrap().required_schema(), 5);
            assert!(attest(&host, &j, &mut d).is_err());
            // A real machine pass clears the old failure; qualitative work still needs its human check.
            let host = GoalService::new(
                Box::new(j.clone()),
                Box::new(FreshFiles(Evidence::NeedsReview)),
            );
            let mut book = j.load().unwrap();
            let repaired =
                GoalService::new(Box::new(j.clone()), Box::new(FreshFiles(Evidence::Pass)));
            repaired.verify_step(
                &mut book.goals[0],
                &d.room("t").unwrap(),
                43,
                false,
                None,
                true,
            );
            assert!(
                book.goals[0]
                    .verification
                    .as_ref()
                    .unwrap()
                    .unresolved_failures
                    .is_empty()
            );
            host.verify_step(
                &mut book.goals[0],
                &d.room("t").unwrap(),
                44,
                false,
                None,
                true,
            );
            j.save(&mut book).unwrap();
            attest(&host, &j, &mut d).unwrap();
            assert_eq!(item(&j).phase, Phase::Done);
        }
    }
}

#[test]
fn repaired_manual_attempt_can_still_attest_inaccessible_files_without_extra_turns() {
    let (j, mut d) = manual_unavailable();
    command(&j, &mut d, "rework").unwrap();
    service(&j).tick(&mut d, 42).unwrap();
    report(&mut d, "T1", "done", "unreadable");
    service(&j).tick(&mut d, 43).unwrap();
    command(&j, &mut d, "confirmProcesses").unwrap();
    assert_eq!(item(&j).repairs, 1);
    attest(&service(&j), &j, &mut d).unwrap();
    assert_eq!(item(&j).phase, Phase::Done);
    assert_eq!(d.sends.len(), 3);
}

#[test]
fn asking_for_a_repair_does_not_erase_a_known_machine_failure() {
    let (j, mut d) = manual_unavailable();
    let failed = GoalService::new(
        Box::new(j.clone()),
        Box::new(FreshFiles(Evidence::Fail("missing".into()))),
    );
    attest(&failed, &j, &mut d).unwrap();
    // A schema-3/4 journal contains the failed observation but not the new memory.
    let mut legacy = j.load().unwrap();
    legacy.goals[0].verification_failures = None;
    legacy.goals[0]
        .verification
        .as_mut()
        .unwrap()
        .unresolved_failures
        .clear();
    j.save(&mut legacy).unwrap();
    command(&j, &mut d, "rework").unwrap();
    let mut restored: Book = serde_json::from_value(json!(j.load().unwrap())).unwrap();
    assert!(restored.goals[0].verification.is_none());
    assert!(restored.goals[0].verification_failures.is_some());
    j.save(&mut restored).unwrap();
    service(&j).tick(&mut d, 42).unwrap();
    report(&mut d, "T1", "done", "unreadable");
    service(&j).tick(&mut d, 43).unwrap();
    command(&j, &mut d, "confirmProcesses").unwrap();
    assert_eq!(
        item(&j).verification.as_ref().unwrap().unresolved_failures,
        [0]
    );
    assert!(attest(&service(&j), &j, &mut d).is_err());
    assert_eq!(item(&j).index, 0);
}

#[test]
fn an_independent_step_cannot_erase_the_deferred_steps_failed_files() {
    let (j, mut d) = manual_unavailable();
    let failed = GoalService::new(
        Box::new(j.clone()),
        Box::new(FreshFiles(Evidence::Fail("missing".into()))),
    );
    attest(&failed, &j, &mut d).unwrap();
    let mut book = j.load().unwrap();
    let g = &mut book.goals[0];
    let mut independent = g.tasks[0].clone();
    independent.id = "T2".into();
    independent.depends_on.clear();
    g.tasks.push(independent);
    g.auto = true;
    j.save(&mut book).unwrap();
    command(&j, &mut d, "rework").unwrap();
    d.no_receipt = false;
    service(&j).tick(&mut d, 42).unwrap();
    report(
        &mut d,
        "T1",
        "blocked",
        r#"{"question":"Which target?","blockScope":"task","nextTaskId":"T2"}"#,
    );
    service(&j).tick(&mut d, 43).unwrap();
    let deferred = item(&j);
    assert_eq!(deferred.tasks[0].id, "T2");
    assert!(deferred.verification_failures.is_none());
    assert_eq!(
        deferred
            .deferred
            .as_ref()
            .unwrap()
            .verification_failures
            .as_ref()
            .unwrap()
            .task_id,
        "T1"
    );
    assert_eq!(j.load().unwrap().required_schema(), 5);
    let mut restored: Book = serde_json::from_value(json!(j.load().unwrap())).unwrap();
    j.save(&mut restored).unwrap();
    service(&j).tick(&mut d, 44).unwrap();
    report(&mut d, "T2", "done", "ready");
    service(&j).tick(&mut d, 45).unwrap();
    let held = item(&j);
    assert_eq!((held.phase, held.index), (Phase::Blocked, 1));
    assert_eq!(held.verification_failures.as_ref().unwrap().task_id, "T1");
    service(&j)
        .control(
            &mut d,
            &json!({"id":held.id,"revision":held.revision,"action":"auto","enabled":false}),
            46,
        )
        .unwrap();
    service(&j).control(&mut d, &json!({"id":"one","revision":item(&j).revision,"action":"answer","answer":"Stay in scope","confirmed":true}), 47).unwrap();
    service(&j).tick(&mut d, 48).unwrap();
    report(&mut d, "T1", "done", "unreadable");
    service(&j).tick(&mut d, 49).unwrap();
    assert_eq!(
        item(&j).verification.as_ref().unwrap().unresolved_failures,
        [0]
    );
    assert!(attest(&service(&j), &j, &mut d).is_err());
    assert_eq!(item(&j).index, 1);
}

struct ConfirmationRace {
    inner: Driver,
    reads: std::cell::Cell<usize>,
    at: usize,
    case: &'static str,
}
impl crate::application::port::outbound::goal_port::GoalBackendPort for ConfirmationRace {
    fn goal_backend(&self) -> crate::application::port::outbound::goal_port::GoalBackend {
        let mut backend = self.inner.goal_backend();
        if self.reads.get() >= self.at && self.case == "backend-id" {
            backend.id = "other";
        }
        backend
    }
}
impl GoalExecutorPort for ConfirmationRace {
    fn host_evidence(&self, intent: &ExecutionIntent) -> HostEvidence {
        if self.reads.get() >= self.at && self.case == "host-active" {
            HostEvidence::Active
        } else if self.reads.get() >= self.at && self.case == "host-unknown" {
            HostEvidence::Unknown
        } else {
            self.inner.host_evidence(intent)
        }
    }
    fn transfer(&mut self, from: &str, to: &str) -> Result<()> {
        self.inner.transfer(from, to)
    }
    fn submit(&mut self, room: &Room, key: &str, text: &str, planning: bool) -> Result<()> {
        self.inner.submit(room, key, text, planning)
    }
    fn stop(&mut self, thread: &str, key: &str) -> Result<()> {
        self.inner.stop(thread, key)
    }
    fn room(&self, thread: &str) -> Result<Room> {
        self.reads.set(self.reads.get() + 1);
        let mut room = self.inner.room(thread)?;
        if self.reads.get() >= self.at {
            match self.case {
                "busy" => room.busy = true,
                "cursor" => room.last = Some("new-turn".into()),
                "host" => room.host = "other".into(),
                "backend" => room.backend = "other".into(),
                "scope" => room.cwd = "other".into(),
                "thread" => room.thread_id = "other".into(),
                "target" => room.target.as_mut().unwrap().account_id = "other".into(),
                _ => {}
            }
        }
        Ok(room)
    }
    fn sample(&self, thread: &str, key: &str, now: i64) -> Sample {
        let mut sample = self.inner.sample(thread, key, now);
        if self.reads.get() < self.at {
            return sample;
        }
        match self.case {
            "running" => sample.activity.running = true,
            "pending" => sample.activity.pending = true,
            "approval" => sample.activity.approval = true,
            "identity" => sample.activity.identity_unconfirmed = true,
            "terminal-write" => sample.activity.terminal_write_failed = true,
            "account" => sample.activity.account_match = AccountMatch::Mismatch,
            "room-match" => sample.activity.room_match = Some(false),
            "not-complete" => sample.state = Outcome::Missing,
            field => {
                if let Outcome::Complete { answer, exact } = &mut sample.state {
                    if field == "inexact" {
                        *exact = false;
                    }
                    let mut report: Value = serde_json::from_str(answer).unwrap();
                    match field {
                        "task" => report["taskId"] = json!("T-other"),
                        "status" => report["status"] = json!("incomplete"),
                        "process" => report["processesFinished"] = json!(false),
                        "checkpoint" => report["checkpoint"] = json!("changed"),
                        _ => {}
                    }
                    *answer = report.to_string();
                }
            }
        }
        sample
    }
}

#[test]
fn manual_file_confirmation_rejects_changed_identity_and_activity_at_each_observation() {
    for at in [2, 1] {
        for case in [
            "busy",
            "cursor",
            "host",
            "backend",
            "scope",
            "thread",
            "target",
            "backend-id",
            "host-active",
            "host-unknown",
            "running",
            "pending",
            "approval",
            "identity",
            "terminal-write",
            "account",
            "room-match",
            "not-complete",
            "inexact",
            "task",
            "status",
            "process",
            "checkpoint",
        ] {
            let (j, inner) = manual_unavailable();
            let before = j.load().unwrap();
            let mut driver = ConfirmationRace {
                inner,
                reads: std::cell::Cell::new(0),
                at,
                case,
            };
            assert!(
                attest(&service(&j), &j, &mut driver).is_err(),
                "observation={at}, case={case}"
            );
            assert_eq!(
                j.load().unwrap(),
                before,
                "no audit/index/proof mutation: observation={at}, case={case}"
            );
            assert_eq!(driver.inner.sends.len(), 2);
        }
    }
}

#[test]
fn legacy_criteria_keep_the_same_manual_and_pull_choices_as_desktop() {
    let (journal, mut driver) = (Journal::default(), Driver::default());
    ready(&journal, &mut driver);
    let mut old = json!(journal.load().unwrap());
    old.as_object_mut().unwrap().remove("schema");
    old.as_object_mut().unwrap().remove("controls");
    for field in ["verified", "budget", "initialOptions"] {
        old["goals"][0].as_object_mut().unwrap().remove(field);
    }
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/goal_criteria.json"
    ))
    .unwrap();
    for case in cases {
        let text = case["text"].as_str().unwrap();
        old["goals"][0]["tasks"][0]["acceptanceCriteria"] = json!([text]);
        let book: Book = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(book.schema, 0);
        let mut goal = book.goals[0].clone();
        goal.phase = Phase::Verify;
        let mut draft = goal.clone();
        assert_eq!(
            plan::approve(&mut draft, 10, "test").is_ok(),
            case["invalid"] != true,
            "{text}"
        );
        let mut record = verified(&goal);
        record.criteria[0].source = CriterionSource::for_criterion(text);
        assert_eq!(json!(record.criteria[0].source), case["source"], "{text}");
        goal.verification = Some(record.clone());
        assert_eq!(
            goal.can_finish_step(StepCompletion::Verified),
            case["invalid"] != true && !goal.tasks[0].requires_pull(),
            "{text}"
        );
        record.status = CriterionStatus::Unavailable;
        record.criteria[0].status = CriterionStatus::Unavailable;
        goal.verification = Some(record);
        assert_eq!(
            goal.can_finish_step(StepCompletion::UserConfirmed),
            case["manual"] == "judgment",
            "{text}"
        );
        assert_eq!(
            goal.can_finish_step(StepCompletion::UserConfirmedUnavailableFiles),
            case["manual"] == "unavailableFile",
            "{text}"
        );

        // A second, qualitative criterion fills the required merge slot when testing review.
        let task = &mut goal.tasks[0];
        task.acceptance_criteria.push("merge".into());
        let link = |merge_index, review_index, number| PullLink {
            repository: "org/repo".into(),
            base: "dev".into(),
            head: "a".repeat(40),
            number,
            merge_index,
            review_index,
        };
        assert_eq!(link(0, None, 6).valid_for(task), case["merge"], "{text}");
        assert_eq!(
            link(1, Some(0), 6).valid_for(task),
            case["review"],
            "{text}"
        );
        assert_eq!(
            link(0, None, 7).valid_for(task),
            case["manual"] == "judgment",
            "{text}"
        );
        assert_eq!(
            link(1, Some(0), 7).valid_for(task),
            case["manual"] == "judgment",
            "{text}"
        );
        assert_eq!(json!(task)["acceptanceCriteria"], json!([text, "merge"]));
    }
}
