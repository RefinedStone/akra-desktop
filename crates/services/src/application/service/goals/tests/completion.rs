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
