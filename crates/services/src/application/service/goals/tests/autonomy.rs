use super::*;

fn start(j: &Journal, d: &mut Driver, independent: bool) {
    let mut tasks = proposed_tasks();
    if independent {
        tasks[2]["dependsOn"] = json!([]);
    }
    proposed(j, d, &tasks.to_string());
    let host = service(j);
    host.control(
        d,
        &json!({"action":"auto","id":"one","revision":item(j).revision,"enabled":true}),
        10,
    )
    .unwrap();
    host.tick(d, 11).unwrap();
}

#[test]
fn decision_survives_restart_and_answer_only_requeues_the_current_task() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    report(
        &mut d,
        "T1",
        "blocked",
        r#"{"question":"Which target?","decision":"Reuse","decisionReason":"Avoid duplicate","blockScope":"task","nextTaskId":"T3"}"#,
    );
    service(&j).tick(&mut d, 12).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.resumes, g.index), (Phase::Blocked, 0, 0));
    assert_eq!(g.decisions.len(), 1);
    assert_eq!(
        commands::decision_question(&g).as_deref(),
        Some("Which target?")
    );
    assert_eq!(g.tasks[0].id, "T1");
    let s = service(&j);
    let mut cmd = json!({"action":"answer","id":"one","revision":g.revision,"answer":"dev only","confirmed":false});
    assert!(s.control(&mut d, &cmd, 13).is_err());
    cmd["confirmed"] = json!(true);
    d.room_backend = Some("wrong".into());
    assert!(s.control(&mut d, &cmd, 14).is_err());
    d.room_backend = None;
    s.control(&mut d, &cmd, 15).unwrap();
    assert!(s.control(&mut d, &cmd, 16).is_err());
    s.tick(&mut d, 17).unwrap();
    let prompt = &d.sends.last().unwrap().1;
    for key in ["dev only", "Which target?", "T1", "decisionReason", "test"] {
        assert!(prompt.contains(key), "{key}");
    }
    assert_eq!(d.sends.len(), 3);
    assert_eq!(item(&j).index, 0);
    assert!(
        !s.control(&mut d, &json!({"action":"list"}), 18)
            .unwrap()
            .to_string()
            .contains("dev only")
    );
}

#[test]
fn scoped_hold_runs_only_an_independent_task_then_restores_the_question() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, true);
    report(
        &mut d,
        "T1",
        "blocked",
        r#"{"question":"Which target?","blockScope":"task","nextTaskId":"T3"}"#,
    );
    service(&j).tick(&mut d, 12).unwrap();
    let g = item(&j);
    assert_eq!(g.tasks[0].id, "T3");
    assert!(g.checkpoints.is_empty());
    service(&j).tick(&mut d, 13).unwrap();
    assert_eq!(item(&j).phase, Phase::Running);
    report(&mut d, "T3", "done", "manual");
    service(&j).tick(&mut d, 14).unwrap();
    let g = item(&j);
    assert_eq!((g.phase, g.index), (Phase::Blocked, 1), "{}", g.reason);
    assert_eq!(g.tasks[1].id, "T1");
    assert_eq!(
        commands::decision_question(&g).as_deref(),
        Some("Which target?")
    );
    assert_eq!(g.checkpoints, ["manual"]);
    assert!(g.decisions.is_empty());
}

/// A goal in the mode of #3706 with full automation, at the first step of its approved plan.
fn start_verified(j: &Journal, d: &mut Driver, tasks: &serde_json::Value) {
    let host = service(j);
    let plan = json!({"action":"plan","threadId":"t","requestId":"one","goal":"test","auto":true,"verified":true});
    host.control(d, &plan, 1).unwrap();
    let mut changed = plan.clone();
    changed["verified"] = json!(false);
    assert!(
        host.control(d, &changed, 2).is_err(),
        "the mode is fixed at creation"
    );
    host.tick(d, 3).unwrap();
    assert!(d.sends[0].1.contains("사용자를 기다린다"));
    d.answer = Some(tasks.to_string());
    host.tick(d, 4).unwrap();
    host.tick(d, 5).unwrap();
    assert_eq!(item(j).phase, Phase::Running);
}

#[test]
fn a_verified_goal_never_passes_a_criterion_that_only_a_person_can_check() {
    let j = Journal::default();
    let mut d = Driver::default();
    start_verified(&j, &mut d, &proposed_tasks());
    report(&mut d, "T1", "done", "manual");
    for now in 6..9 {
        service(&j).tick(&mut d, now).unwrap();
    }
    let g = item(&j);
    assert_eq!((g.phase, g.index), (Phase::Verify, 0), "{}", g.reason);
    assert_eq!(d.sends.len(), 2);
    // Automation off and on again does not stand in for the person either.
    for (enabled, now) in [(false, 9), (true, 10)] {
        let revision = item(&j).revision;
        let toggle = json!({"action":"auto","id":"one","revision":revision,"enabled":enabled});
        service(&j).control(&mut d, &toggle, now).unwrap();
    }
    assert_eq!(item(&j).index, 0);
    let revision = item(&j).revision;
    let confirm = json!({"action":"confirm","id":"one","revision":revision,"confirmed":true});
    service(&j).control(&mut d, &confirm, 11).unwrap();
    assert_eq!((item(&j).phase, item(&j).index), (Phase::Queued, 1));
}

#[test]
fn a_verified_goal_keeps_the_approved_order_and_ignores_a_proposed_next_step() {
    for (status, second_needs, proposed_next, next) in [
        ("done", json!([]), "T3", "T2"),
        ("blocked", json!([]), "T3", "T2"),
        // T2 needs the blocked step, so the kernel takes the next independent one.
        ("blocked", json!(["T1"]), "T2", "T3"),
    ] {
        let mut tasks = proposed_tasks();
        tasks[1]["dependsOn"] = second_needs;
        tasks[2]["dependsOn"] = json!([]);
        let j = Journal::default();
        let mut d = Driver::default();
        start_verified(&j, &mut d, &tasks);
        let prompt = &d.sends.last().unwrap().1;
        assert!(prompt.contains(r#""lastStep":false"#));
        for absent in ["upcoming", "nextTaskId", "회귀 시험"] {
            assert!(!prompt.contains(absent), "{absent}");
        }
        report(
            &mut d,
            "T1",
            status,
            &json!({"question":"Which target?","blockScope":"task","nextTaskId":proposed_next})
                .to_string(),
        );
        service(&j).tick(&mut d, 6).unwrap();
        if status == "done" {
            let revision = item(&j).revision;
            let confirm =
                json!({"action":"confirm","id":"one","revision":revision,"confirmed":true});
            service(&j).control(&mut d, &confirm, 7).unwrap();
        }
        let g = item(&j);
        assert_eq!(g.phase, Phase::Queued, "{}", g.reason);
        assert_eq!(g.tasks[g.index].id, next);
        assert_eq!(g.deferred.is_some(), status == "blocked");
    }
}

#[test]
fn an_older_automatic_goal_keeps_its_mode() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    let stored = serde_json::to_value(item(&j)).unwrap();
    assert!(stored.get("verified").is_none());
    assert_eq!(j.load().unwrap().required_schema(), 1);
    assert!(d.sends.last().unwrap().1.contains("upcoming"));
    report(&mut d, "T1", "done", "manual");
    service(&j).tick(&mut d, 12).unwrap();
    assert_eq!(item(&j).index, 1);
}

#[test]
fn exhausted_legacy_goal_accepts_a_decision_without_losing_verified_steps() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    let mut g = item(&j);
    g.last = g.active.take();
    g.report = Some("done".into());
    g.finish_step(StepCompletion::UserConfirmed, 15);
    g.resumes = 3;
    g.report = Some(r#"{"remainingCondition":"Choose"}"#.into());
    g.change(
        Phase::Blocked,
        "자동 이어가기 후 미완료 · 사용자 확인 필요",
        16,
    );
    assert_eq!(commands::decision_question(&g).as_deref(), Some("Choose"));
    g.process_unconfirmed = true;
    assert!(commands::decision_question(&g).is_none());
    g.process_unconfirmed = false;
    g.repairs = 1;
    g.guidance = Some("chosen".into());
    let text = advance::instruction(&g, false).unwrap();
    assert!(text.contains("chosen") && text.contains("T2") && text.contains("test"));
    assert_eq!(g.checkpoints, ["done"]);
}

#[test]
fn existing_result_decision_reaches_later_steps_without_authorizing_new_actions() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    let policy = "기존 결과와 신규 작업";
    assert!(plan::prompt("test", true, false, false).contains(policy));
    assert!(!plan::prompt("test", false, false, false).contains(policy));
    let proof = r#"{"confirmed":"dev contains sha","decision":"Keep historical merge","decisionReason":"verified tree and checks"}"#;
    report(&mut d, "T1", "done", proof);
    service(&j).tick(&mut d, 12).unwrap();
    // The test verifier requires review for arbitrary structured checkpoints.
    assert_eq!(item(&j).phase, Phase::Verify);
    assert!(item(&j).verified_decisions().is_empty());
    service(&j)
        .control(
            &mut d,
            &json!({"action":"confirm","id":"one","revision":item(&j).revision,"confirmed":true}),
            13,
        )
        .unwrap();
    service(&j).tick(&mut d, 14).unwrap();
    report(&mut d, "T2", "done", "ready");
    service(&j).tick(&mut d, 15).unwrap();
    let mut g = item(&j);
    assert_eq!(g.index, 2);
    assert_eq!(g.decisions.len(), 1);
    let prompt = advance::instruction(&g, false).unwrap();
    for text in [
        "기존 PR",
        "신규 PR",
        "소급",
        "권한이 아니다",
        "Keep historical merge",
        "verified tree and checks",
    ] {
        assert!(prompt.contains(text), "{text}");
    }
    g.auto = false;
    assert!(
        !advance::instruction(&g, false)
            .unwrap()
            .contains("Keep historical merge")
    );
    g.auto = true;
    g.checkpoints[0] = "replacement".into();
    assert!(g.verified_decisions().is_empty());
}

#[test]
fn final_step_cannot_override_an_explicitly_unfinished_goal() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    let mut g = item(&j);
    g.last = g.active.take();
    let partial = r#"{"goalComplete":false,"remainingCondition":"Seven on hold"}"#;
    g.report = Some(partial.into());
    g.finish_step(StepCompletion::UserConfirmed, 12);
    assert_eq!(g.index, 1);
    g.report = Some("ready".into());
    g.finish_step(StepCompletion::UserConfirmed, 13);
    g.report = Some(partial.into());
    g.finish_step(StepCompletion::UserConfirmed, 14);
    assert_eq!(
        (g.phase, g.index, g.checkpoints.len()),
        (Phase::Blocked, 2, 2)
    );
    assert_eq!(
        commands::decision_question(&g).as_deref(),
        Some("Seven on hold")
    );
    g.report = Some(r#"{"goalComplete":true}"#.into());
    g.finish_step(StepCompletion::UserConfirmed, 15);
    g.recheck_completion(16);
    assert_eq!(g.phase, Phase::Done);
    g.checkpoints[2] = r#"{"epicComplete":false,"remainingCondition":"Held"}"#.into();
    g.recheck_completion(17);
    g.recheck_completion(18);
    assert_eq!(
        (g.phase, g.index, g.checkpoints.len()),
        (Phase::Blocked, 2, 2)
    );
    assert_eq!(commands::decision_question(&g).as_deref(), Some("Held"));
    assert!(!g.holds_slot());
}

#[test]
fn a_coordinator_answer_resumes_once_and_never_becomes_user_guidance() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    report(&mut d, "T1", "blocked", r#"{"question":"Merge now?"}"#);
    service(&j).tick(&mut d, 12).unwrap();
    let g = item(&j);
    assert_eq!(g.phase, Phase::Blocked);
    let s = service(&j);
    let advice = json!({"id":"one","revision":g.revision,"planVersion":g.plan_version,
        "taskId":"T1","answer":"merge it"});

    // Gateway clients cannot send a coordinator answer as a control.
    let mut control = advice.clone();
    control["action"] = json!("advise");
    assert!(s.control(&mut d, &control, 13).is_err());
    let mut stale = advice.clone();
    stale["planVersion"] = json!(g.plan_version + 1);
    assert!(s.advise(&mut d, &stale, 13).is_err());
    let mut other_step = advice.clone();
    other_step["taskId"] = json!("T2");
    assert!(s.advise(&mut d, &other_step, 13).is_err());

    s.advise(&mut d, &advice, 14).unwrap();
    let resumed = item(&j);
    assert_eq!(resumed.phase, Phase::Queued);
    assert_eq!(resumed.guidance, None);
    assert_eq!(resumed.advice.len(), 1);
    // A second answer to the same question, by a person or an AI, finds no open question.
    assert!(s.advise(&mut d, &advice, 15).is_err());
    let human =
        json!({"action":"answer","id":"one","revision":g.revision,"answer":"no","confirmed":true});
    assert!(s.control(&mut d, &human, 15).is_err());

    s.tick(&mut d, 16).unwrap();
    let prompt = &d.sends.last().unwrap().1;
    assert!(prompt.contains("coordinatorAdvice"));
    assert!(prompt.contains("사용자 지시나 승인이 아니다"));
    assert!(!prompt.contains("\"guidance\""));
    assert!(
        !s.control(&mut d, &json!({"action":"list"}), 17)
            .unwrap()
            .to_string()
            .contains("merge it")
    );
}

#[test]
fn a_late_coordinator_answer_after_a_user_answer_is_refused() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    report(&mut d, "T1", "blocked", r#"{"question":"Which target?"}"#);
    service(&j).tick(&mut d, 12).unwrap();
    let g = item(&j);
    let s = service(&j);
    let human =
        json!({"action":"answer","id":"one","revision":g.revision,"answer":"dev","confirmed":true});
    s.control(&mut d, &human, 13).unwrap();
    let late = json!({"id":"one","revision":g.revision,"planVersion":g.plan_version,
        "taskId":"T1","answer":"main"});
    assert!(s.advise(&mut d, &late, 14).is_err());
    assert!(item(&j).advice.is_empty());
}

fn coordinated_block(j: &Journal, d: &mut Driver, question: &str) -> GoalService {
    start(j, d, false);
    let mut book = j.load().unwrap();
    book.goals[0].coordinate = true;
    j.save(&mut book).unwrap();
    report(
        d,
        "T1",
        "blocked",
        &json!({"question": question}).to_string(),
    );
    let s = service(j);
    s.tick(d, 12).unwrap();
    assert_eq!(item(j).phase, Phase::Blocked);
    s
}

#[test]
fn an_automatic_goal_asks_once_for_a_new_plan_and_then_a_person_reviews() {
    let mut cycle = proposed_tasks();
    cycle[0]["dependsOn"] = json!(["T3"]);
    for (second, phase) in [
        (cycle.to_string(), Phase::Review),
        (proposed_tasks().to_string(), Phase::Queued),
    ] {
        let j = Journal::default();
        let mut d = Driver::default();
        let s = service(&j);
        let plan =
            json!({"action":"plan","threadId":"t","requestId":"one","goal":"test","auto":true});
        s.control(&mut d, &plan, 1).unwrap();
        s.tick(&mut d, 2).unwrap();
        d.answer = Some(cycle.to_string());
        s.tick(&mut d, 3).unwrap();
        assert_eq!((item(&j).phase, item(&j).approved), (Phase::Queued, false));
        s.tick(&mut d, 4).unwrap();
        assert_eq!(d.sends.len(), 2);
        let reason = item(&j).plan_refusal.unwrap();
        assert!(!d.sends[0].1.contains("직전 계획은 승인할 수 없었다"));
        assert!(
            d.sends[1]
                .1
                .contains(&format!("직전 계획은 승인할 수 없었다. 이유: {reason}"))
        );
        d.answer = Some(second);
        s.tick(&mut d, 5).unwrap();
        assert_eq!(item(&j).phase, phase);
        assert_eq!(item(&j).approved, phase == Phase::Queued);
        s.tick(&mut d, 6).unwrap();
        assert_eq!(d.sends.len(), 2 + usize::from(phase == Phase::Queued));
    }
}

#[test]
fn a_coordinator_request_counts_in_the_budget_and_is_not_sent_without_one() {
    for (last_request, until, asked) in [(9, 100, true), (1, 100, false), (9, 13, false)] {
        let j = Journal::default();
        let mut d = Driver::default();
        let s = coordinated_block(&j, &mut d, "Which target branch?");
        let mut book = j.load().unwrap();
        let g = &mut book.goals[0];
        g.sequence = 1;
        g.budget = Some(Budget {
            last_request,
            until,
        });
        j.save(&mut book).unwrap();
        let sends = d.sends.len();
        s.tick(&mut d, 13).unwrap();
        assert_eq!(d.sends.len(), sends + usize::from(asked));
        let g = item(&j);
        assert_eq!(
            g.budget.unwrap().last_request,
            last_request - u64::from(asked)
        );
        assert_eq!((g.phase, g.coordination.is_some()), (Phase::Blocked, asked));
        if asked {
            continue;
        }
        // The question waits for a person. The answer keeps the budget, so nothing is sent yet.
        let answer = json!({"action":"answer","id":g.id,"revision":g.revision,"answer":"dev","confirmed":true});
        s.control(&mut d, &answer, 14).unwrap();
        s.tick(&mut d, 15).unwrap();
        assert_eq!((item(&j).phase, d.sends.len()), (Phase::Paused, sends));
        assert_eq!(item(&j).budget, g.budget);
    }
}

#[test]
fn a_coordinator_answer_is_requested_once_and_resumes_the_step_once() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Which target branch?");
    let sends = d.sends.len();

    s.tick(&mut d, 13).unwrap();
    assert_eq!(d.sends.len(), sends + 1);
    let (key, text) = d.sends.last().unwrap().clone();
    assert!(text.starts_with("프로젝트 조정 역할"));
    assert!(text.contains("Which target branch?"));
    let sent = item(&j);
    assert!(sent.holds_slot());
    assert_eq!(sent.coordination.as_ref().unwrap().key, key);

    // A restart and repeated ticks read the same request; nothing is sent again.
    s.tick(&mut d, 14).unwrap();
    service(&j).tick(&mut d, 15).unwrap();
    assert_eq!(d.sends.len(), sends + 1);

    d.answer = Some(json!({"answer":"dev, as the goal says"}).to_string());
    s.tick(&mut d, 16).unwrap();
    let answered = item(&j);
    assert_eq!(answered.phase, Phase::Queued);
    assert_eq!(answered.guidance, None);
    assert_eq!(answered.advice.len(), 1);
    assert_eq!(
        answered.coordination.as_ref().unwrap().state,
        CoordinationState::Answered
    );
    s.tick(&mut d, 17).unwrap();
    assert_eq!(d.sends.len(), sends + 2);
    assert!(d.sends.last().unwrap().1.contains("coordinatorAdvice"));
}

#[test]
fn a_coordinator_hands_a_question_outside_the_delegation_to_the_user() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Merge without review?");
    s.tick(&mut d, 13).unwrap();
    d.answer = Some(json!({"needsUser":true,"reason":"merge is not delegated"}).to_string());
    s.tick(&mut d, 14).unwrap();
    let held = item(&j);
    assert_eq!(held.phase, Phase::Blocked);
    assert!(held.advice.is_empty());
    assert_eq!(
        held.coordination.as_ref().unwrap().state,
        CoordinationState::Escalated
    );
    let sends = d.sends.len();
    // The same question is not sent to the coordinator again; the person answers it.
    s.tick(&mut d, 15).unwrap();
    assert_eq!(d.sends.len(), sends);
    let question = commands::decision_question(&held);
    assert_eq!(question.as_deref(), Some("Merge without review?"));
    let human = json!({"action":"answer","id":"one","revision":held.revision,"answer":"no","confirmed":true});
    s.control(&mut d, &human, 16).unwrap();
    assert_eq!(item(&j).guidance.as_deref(), Some("no"));
}

#[test]
fn a_coordinator_request_that_never_ran_leaves_the_question_answerable() {
    // The host keeps an unsent turn as the last turn of the room.
    for (stopped_by_user, unsent) in [(false, true), (true, true), (true, false)] {
        let case = format!("stopped {stopped_by_user}, unsent {unsent}");
        let j = Journal::default();
        let mut d = Driver::default();
        let s = coordinated_block(&j, &mut d, "Which target branch?");
        let mut book = j.load().unwrap();
        let g = &mut book.goals[0];
        // The coordinator request takes the last but one.
        let last_request = g.sequence + 2;
        g.budget = Some(Budget {
            last_request,
            until: 100,
        });
        j.save(&mut book).unwrap();
        let before = item(&j).last;
        s.tick(&mut d, 13).unwrap();
        assert!(d.sends.last().unwrap().0.starts_with("goal-coordination-"));
        assert_eq!(item(&j).budget.unwrap().last_request, last_request - 1);
        if stopped_by_user {
            action(&s, &mut d, &j, "stop");
        }
        d.unsent = unsent;
        s.tick(&mut d, 14).unwrap();
        let held = item(&j);
        let state = held.coordination.as_ref().unwrap().state;
        assert_eq!(state, CoordinationState::Failed, "{case}");
        assert_eq!(held.last, before, "{case}");

        let human = json!({"action":"answer","id":"one","revision":held.revision,"answer":"dev","confirmed":true});
        s.control(&mut d, &human, 15).unwrap();
        let answered = item(&j);
        assert_eq!(answered.guidance.as_deref(), Some("dev"), "{case}");
        // Only a request that was sent stays in the count.
        assert_eq!(
            answered.budget.unwrap().last_request,
            last_request - u64::from(!unsent),
            "{case}"
        );
        let sends = d.sends.len();
        s.tick(&mut d, 16).unwrap();
        s.tick(&mut d, 17).unwrap();
        assert_eq!(d.sends.len(), sends + 1, "{case}");
    }
}

#[test]
fn a_user_stop_or_a_long_live_turn_ends_the_coordinator_request() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Which target branch?");
    s.tick(&mut d, 13).unwrap();
    let sent = item(&j);
    assert!(sent.holds_slot());

    // A stop reaches the coordinator request although it is not the goal's active turn.
    let stop = json!({"action":"stop","id":"one","revision":sent.revision});
    s.control(&mut d, &stop, 14).unwrap();
    let stopped = item(&j);
    assert!(d.stopped);
    assert!(!stopped.holds_slot());
    assert_eq!(stopped.phase, Phase::Blocked);
    assert_eq!(
        stopped.coordination.as_ref().unwrap().state,
        CoordinationState::Failed
    );
    // The stopped turn became the room's last turn; the person can still answer.
    let human = json!({"action":"answer","id":"one","revision":stopped.revision,"answer":"dev","confirmed":true});
    s.control(&mut d, &human, 15).unwrap();
    assert_eq!(item(&j).guidance.as_deref(), Some("dev"));
    // Accepting the answer alone isn't enough: the new turn must dispatch exactly once.
    let before = d.sends.len();
    service(&j).tick(&mut d, 16).unwrap();
    assert_eq!(item(&j).phase, Phase::Running);
    assert_eq!(d.sends.len(), before + 1);
    assert!(d.sends.last().unwrap().1.contains("dev"));

    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Which target branch?");
    s.tick(&mut d, 13).unwrap();
    s.tick(&mut d, 13 + 29 * 60 * 1000).unwrap();
    assert!(item(&j).holds_slot());
    s.tick(&mut d, 13 + 31 * 60 * 1000).unwrap();
    assert!(d.stopped);
    assert!(!item(&j).holds_slot());
}

#[test]
fn a_goal_without_coordination_waits_for_the_user() {
    let j = Journal::default();
    let mut d = Driver::default();
    start(&j, &mut d, false);
    report(&mut d, "T1", "blocked", r#"{"question":"Which?"}"#);
    let s = service(&j);
    s.tick(&mut d, 12).unwrap();
    let sends = d.sends.len();
    s.tick(&mut d, 13).unwrap();
    assert_eq!(d.sends.len(), sends);
    assert!(item(&j).coordination.is_none());
}

#[test]
fn a_human_boundary_beats_contradictory_worker_hints_and_survives_restart() {
    for (status, flag, no_receipt) in [
        ("blocked", json!(true), false),
        ("done", json!(true), false),
        ("incomplete", json!(true), true),
        ("blocked", json!("true"), false),
    ] {
        let j = Journal::default();
        let mut d = Driver::default();
        start(&j, &mut d, true);
        let mut book = j.load().unwrap();
        book.goals[0].coordinate = true;
        j.save(&mut book).unwrap();
        let checkpoint = json!({
            "question":"Change scope?", "needsUser":flag,
            "decision":"Expand", "decisionReason":"Only a proposal",
            "blockScope":"task","nextTaskId":"T3"
        });
        d.no_receipt = no_receipt;
        report(&mut d, "T1", status, &checkpoint.to_string());
        let sends = d.sends.len();
        service(&j).tick(&mut d, 12).unwrap();
        service(&j).tick(&mut d, 13).unwrap();
        if no_receipt {
            let end = json!({"action":"confirmProcesses","id":"one","revision":item(&j).revision,
                "confirmed":true});
            service(&j).control(&mut d, &end, 13).unwrap();
        }
        // Reopen the serialized journal; no scheduling flag or unrelated revision
        // change may turn this question into a coordinator call.
        let saved = serde_json::to_string(&j.load().unwrap()).unwrap();
        let restored = Journal(Arc::new(Mutex::new(serde_json::from_str(&saved).unwrap())));
        let s = service(&restored);
        let held = item(&restored);
        assert_eq!(held.phase, Phase::Blocked);
        assert!(held.checkpoints.is_empty() && held.decisions.is_empty());
        assert!(held.deferred.is_none());
        assert_eq!(held.tasks[0].id, "T1");
        assert_eq!(
            commands::decision_question(&held).as_deref(),
            Some("Change scope?")
        );
        let advice = json!({"id":"one","revision":held.revision,"planVersion":held.plan_version,
            "taskId":"T1","answer":"expand"});
        assert!(s.advise(&mut d, &advice, 14).is_err());
        s.tick(&mut d, 15).unwrap();
        assert_eq!(d.sends.len(), sends);
        let reply = json!({"action":"answer","id":"one","revision":held.revision,
            "requestKey":"confirmed-answer-1","confirmed":true,"answer":"Stay in scope"});
        s.control(&mut d, &reply, 16).unwrap();
        assert_eq!(s.control(&mut d, &reply, 17).unwrap()["replayed"], true);
        s.tick(&mut d, 18).unwrap();
        assert_eq!(item(&restored).phase, Phase::Running);
        assert_eq!(d.sends.len(), sends + 1);
        assert!(d.sends.last().unwrap().1.contains("Stay in scope"));
    }
}

#[test]
fn an_escalation_is_final_for_this_question_not_for_the_next_worker_turn() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Choose a target?");
    s.tick(&mut d, 13).unwrap();
    d.answer = Some(json!({"answer":"main","needsUser":"true"}).to_string());
    s.tick(&mut d, 14).unwrap();
    let sent = d.sends.len();
    let toggle =
        json!({"action":"autoHandoff","id":"one","revision":item(&j).revision,"enabled":true});
    s.control(&mut d, &toggle, 15).unwrap();
    service(&j).tick(&mut d, 16).unwrap();
    assert_eq!(d.sends.len(), sent);
    let held = item(&j);
    assert_eq!(held.phase, Phase::Blocked);
    assert!(held.advice.is_empty());
    let late = json!({"id":"one","revision":held.revision,"planVersion":held.plan_version,
        "taskId":"T1","answer":"main"});
    assert!(s.advise(&mut d, &late, 17).is_err());
    let answer = json!({"action":"answer","id":"one","revision":held.revision,"confirmed":true,"answer":"dev only"});
    s.control(&mut d, &answer, 18).unwrap();
    s.tick(&mut d, 19).unwrap();
    report(
        &mut d,
        "T1",
        "blocked",
        r#"{"question":"Which test?","needsUser":false}"#,
    );
    s.tick(&mut d, 20).unwrap();
    s.tick(&mut d, 21).unwrap();
    assert_eq!(item(&j).coordinations, 2);
    assert!(d.sends.last().unwrap().1.contains("Which test?"));
}

#[test]
fn manual_mode_neither_reuses_coordinator_advice_nor_accepts_a_new_one() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Which test?");
    s.tick(&mut d, 13).unwrap();
    d.answer = Some(json!({"answer":"choose-test-1"}).to_string());
    s.tick(&mut d, 14).unwrap();
    assert_eq!(item(&j).advice.len(), 1);
    s.control(
        &mut d,
        &json!({"action":"auto","id":"one","revision":item(&j).revision,"enabled":false}),
        15,
    )
    .unwrap();
    s.tick(&mut d, 16).unwrap();
    let prompt = &d.sends.last().unwrap().1;
    assert!(!prompt.contains("choose-test-1"));
    assert!(prompt.contains("별도 허가 없이"));
    report(&mut d, "T1", "blocked", r#"{"question":"Which test?"}"#);
    s.tick(&mut d, 17).unwrap();
    let held = item(&j);
    assert_eq!(held.phase, Phase::Blocked);
    let advice = json!({"id":"one","revision":held.revision,"planVersion":held.plan_version,
        "taskId":"T1","answer":"choose-test-2"});
    assert!(s.advise(&mut d, &advice, 18).is_err());
    assert_eq!(item(&j), held);
}

#[test]
fn a_human_question_and_pr_evidence_are_separate_gates() {
    struct Source(Option<i64>);
    impl GoalPullReaderPort for Source {
        fn observe(&self, _: &Room, _: &GoalPull, _: &str) -> PullObservation {
            self.0.map_or(PullObservation::Open, |at| {
                PullObservation::Merged(PullReceipt {
                    merge_commit: "b".repeat(40),
                    merged_at: 10,
                    merged_by: "tester".into(),
                    reviewer: Some("independent".into()),
                    reviewed_at: Some(9),
                    checks: vec!["Tests".into()],
                    failed_checks: vec![],
                    observed_at: at,
                })
            })
        }
    }
    for link_first in [false, true] {
        let j = Journal::default();
        let mut d = Driver::default();
        start(&j, &mut d, false);
        let mut book = j.load().unwrap();
        book.goals[0].tasks.truncate(1);
        book.goals[0].tasks[0].acceptance_criteria = vec![
            "pr-review:6".into(),
            "pr-merge:6".into(),
            "ci-check:6:Tests".into(),
        ];
        j.save(&mut book).unwrap();
        report(
            &mut d,
            "T1",
            "done",
            r#"{"question":"Expand scope?","needsUser":true}"#,
        );
        service(&j).tick(&mut d, 12).unwrap();
        let saved = serde_json::to_string(&j.load().unwrap()).unwrap();
        let j = Journal(Arc::new(Mutex::new(serde_json::from_str(&saved).unwrap())));
        let link = |j: &Journal| {
            json!({"action":"linkPr","id":"one","confirmed":true,
            "revision":item(j).revision,"link":{"repository":"o/r","base":"dev","number":6,
            "head":"a".repeat(40),"mergeIndex":1,"reviewIndex":0}})
        };
        let s = service(&j).with_pulls(Box::new(Source(Some(14))));
        let sends = d.sends.len();
        if link_first {
            s.control(&mut d, &link(&j), 13).unwrap();
            let refresh = json!({"action":"check","id":"one","revision":item(&j).revision});
            s.control(&mut d, &refresh, 14).unwrap();
            s.tick(&mut d, 31_000).unwrap();
            assert_eq!(item(&j).index, 0);
            assert!(item(&j).pull.as_ref().unwrap().receipt.is_none());
        }
        let current = item(&j);
        assert_eq!(
            commands::decision_question(&current).as_deref(),
            Some("Expand scope?")
        );
        assert!(current.awaiting_decision);
        let reply = json!({"action":"answer","id":"one","confirmed":true,
            "revision":current.revision,"answer":"Keep current scope"});
        service(&j).control(&mut d, &reply, 32_000).unwrap();
        let held = item(&j);
        assert_eq!(held.phase, Phase::Blocked);
        assert!(!held.awaiting_decision);
        assert_eq!(held.guidance.as_deref(), Some("Keep current scope"));
        service(&j).tick(&mut d, 32_001).unwrap();
        assert_eq!(item(&j).index, 0);
        if !link_first {
            service(&j).control(&mut d, &link(&j), 32_002).unwrap();
        }
        service(&j)
            .with_pulls(Box::new(Source(None)))
            .tick(&mut d, 64_000)
            .unwrap();
        assert_eq!(item(&j).index, 0);
        service(&j)
            .with_pulls(Box::new(Source(Some(94_000))))
            .tick(&mut d, 94_000)
            .unwrap();
        assert_eq!(item(&j).index, 1);
        assert_eq!(item(&j).phase, Phase::Done);
        assert_eq!(item(&j).pull_history.len(), 1);
        assert_eq!(d.sends.len(), sends);
    }
}

#[test]
fn a_provisional_human_boundary_requires_original_and_process_end_before_answer() {
    for screen in [false, true] {
        let j = Journal::default();
        let mut d = Driver::default();
        start(&j, &mut d, true);
        d.screen_answer = screen;
        d.no_receipt = true;
        d.answer = Some(format!(
            r#"{{"taskId":"T1","status":"done","checkpoint":{{"confirmed":"{}","question":"Expand scope?","nextTaskId":"T3","needsUser":true}},"processesFinished":true}}"#,
            "x".repeat(2100),
        ));
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        let held = item(&j);
        assert_eq!(held.phase, Phase::Verify);
        assert!(held.human_boundary_pending());
        assert!(commands::decision_question(&held).is_none());
        let send_count = d.sends.len();
        let link = json!({"action":"linkPr","id":"one","revision":held.revision,
            "confirmed":true,"link":{"repository":"o/r","base":"dev","number":6,"head":"a".repeat(40),"mergeIndex":0}});
        let refusal = s.control(&mut d, &link, 13).unwrap_err();
        assert!(refusal.to_string().contains("PR 검증 대상 단계"));
        assert!(item(&j).pull.is_none());
        for action in ["confirm", "rework", "answer"] {
            assert!(
                s.control(
                    &mut d,
                    &json!({"action":action,"id":"one","revision":held.revision,
                "confirmed":true,"answer":"looks good"}),
                    13
                )
                .is_err()
            );
        }
        s.tick(&mut d, 14).unwrap();
        assert!(item(&j).human_boundary_pending());
        if screen {
            let token = json!({"action":"confirmProcesses","id":"one","revision":item(&j).revision,"confirmed":true});
            s.control(&mut d, &token, 15).unwrap();
            let parked = item(&j);
            assert_eq!(parked.phase, Phase::Verify);
            assert!(!parked.holds_slot());
            assert!(parked.human_boundary_pending());
            assert!(commands::decision_question(&parked).is_none());
            d.screen_answer = false;
            let original = d.answer.clone();
            report(&mut d, "T1", "done", "ready");
            let token = json!({"action":"confirmProcesses","id":"one","revision":parked.revision,"confirmed":true});
            assert!(s.control(&mut d, &token, 16).is_err());
            d.answer = original;
        }
        let token = json!({"action":"confirmProcesses","id":"one","revision":item(&j).revision,"confirmed":true});
        s.control(&mut d, &token, 17).unwrap();
        let held = item(&j);
        assert_eq!(held.phase, Phase::Blocked);
        assert_eq!(held.tasks[0].id, "T1");
        assert_eq!(
            commands::decision_question(&held).as_deref(),
            Some("Expand scope?")
        );
        assert!(held.checkpoints.is_empty());
        s.tick(&mut d, 18).unwrap();
        assert_eq!(d.sends.len(), send_count);
        assert!(
            s.control(
                &mut d,
                &json!({"action":"answer","id":"one","revision":held.revision,
            "confirmed":true,"answer":"No"}),
                19
            )
            .is_ok()
        );
        s.tick(&mut d, 20).unwrap();
        assert_eq!(item(&j).phase, Phase::Running);
        assert_eq!(d.sends.len(), send_count + 1);
    }
}

#[test]
fn a_late_stopped_coordinator_can_update_the_cursor_after_the_user_has_answered() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Which target?");
    s.tick(&mut d, 13).unwrap();
    let stop = json!({"action":"stop","id":"one","revision":item(&j).revision});
    s.control(&mut d, &stop, 14).unwrap();
    let late = d.sends.pop().unwrap();
    let room = d.send_rooms.pop().unwrap();
    let old_cursor = item(&j).last;
    let reply = json!({"action":"answer","id":"one","revision":item(&j).revision,
        "confirmed":true,"answer":"dev"});
    s.control(&mut d, &reply, 15).unwrap();
    assert_eq!(item(&j).last, old_cursor);
    d.sends.push(late);
    d.send_rooms.push(room);
    let sends = d.sends.len();
    d.stop_unconfirmed = true;
    service(&j).tick(&mut d, 16).unwrap();
    assert_eq!(item(&j).phase, Phase::Queued);
    assert_eq!(item(&j).guidance.as_deref(), Some("dev"));
    assert_eq!(d.sends.len(), sends);
    d.stop_unconfirmed = false;
    service(&j).tick(&mut d, 17).unwrap();
    assert_eq!(item(&j).phase, Phase::Running);
    assert_eq!(d.sends.len(), sends + 1);
    assert!(d.sends.last().unwrap().1.contains("dev"));
}

#[test]
fn a_pending_coordinator_cursor_does_not_starve_an_independent_goal_after_restart() {
    for end in ["stopped", "never sent", "end not saved"] {
        let j = Journal::default();
        let mut d = Driver::default();
        let s = coordinated_block(&j, &mut d, "Which target?");
        if end == "never sent" {
            // The coordinator request takes the last one, and gives it back.
            let mut book = j.load().unwrap();
            let g = &mut book.goals[0];
            g.budget = Some(Budget {
                last_request: g.sequence + 1,
                until: 100,
            });
            j.save(&mut book).unwrap();
        }
        s.tick(&mut d, 13).unwrap();
        let stop = json!({"action":"stop","id":"one","revision":item(&j).revision});
        s.control(&mut d, &stop, 14).unwrap();
        let late = d.sends.pop().unwrap();
        let room = d.send_rooms.pop().unwrap();
        let reply = json!({"action":"answer","id":"one","revision":item(&j).revision,
            "confirmed":true,"answer":"dev only"});
        s.control(&mut d, &reply, 15).unwrap();
        d.sends.push(late);
        d.send_rooms.push(room);
        d.stop_unconfirmed = true;
        let mut book = j.load().unwrap();
        let mut other = Goal::create(
            "other".into(),
            "Independent goal".into(),
            d.room("other").unwrap(),
            15,
        );
        other.phase = Phase::Queued;
        other.approved = true;
        other.plan_version = 1;
        other.tasks = vec![Task {
            id: "T1".into(),
            title: "Independent task".into(),
            acceptance_criteria: vec!["test".into()],
            ..Task::default()
        }];
        book.goals.push(other);
        let saved = serde_json::to_string(&book).unwrap();
        let j = Journal(Arc::new(Mutex::new(serde_json::from_str(&saved).unwrap())));
        let s = service(&j);
        let sends = d.sends.len();
        s.tick(&mut d, 16).unwrap();
        let running = j.load().unwrap();
        assert_eq!(running.goals[0].phase, Phase::Queued);
        assert_eq!(running.goals[0].guidance.as_deref(), Some("dev only"));
        assert_eq!(running.goals[1].phase, Phase::Running);
        assert_eq!(d.sends.len(), sends + 1);
        assert_eq!(d.send_rooms.last().map(String::as_str), Some("other"));

        // Goal B verifies independently; A's unresolved coordinator is still the same
        // durable cursor when B releases the one execution slot.
        d.stopped = false;
        report(&mut d, "T1", "done", "ready");
        s.tick(&mut d, 17).unwrap();
        assert!(!j.load().unwrap().goals[1].holds_slot());
        d.stopped = true;
        s.tick(&mut d, 18).unwrap();
        assert_eq!(item(&j).phase, Phase::Queued);
        assert_eq!(d.sends.len(), sends + 1);

        d.stop_unconfirmed = false;
        d.unsent = end == "never sent";
        let write_failed = end == "end not saved";
        d.observed = write_failed.then(|| Activity {
            terminal_write_failed: true,
            ..Activity::default()
        });
        s.tick(&mut d, 19).unwrap();
        if !write_failed {
            assert_eq!(item(&j).phase, Phase::Running);
            assert_eq!(d.sends.len(), sends + 2);
            assert_eq!(d.send_rooms.last().map(String::as_str), Some("t"));
            assert!(d.sends.last().unwrap().1.contains("dev only"));
            d.stopped = false;
            s.tick(&mut d, 20).unwrap();
            assert_eq!(d.sends.len(), sends + 2);
        } else {
            assert_eq!(item(&j).phase, Phase::Blocked);
            assert_eq!(item(&j).guidance.as_deref(), Some("dev only"));
            assert_eq!(d.sends.len(), sends + 1);
        }
    }
}

#[test]
fn a_remote_goal_can_answer_only_at_its_original_cursor() {
    for human in [false, true] {
        let j = Journal::default();
        let mut d = Driver {
            remote: true,
            ..Default::default()
        };
        start(&j, &mut d, false);
        report(&mut d, "T1", "blocked", r#"{"question":"Which test?"}"#);
        let s = service(&j);
        s.tick(&mut d, 12).unwrap();
        let held = item(&j);
        let old_cursor = held.last.clone();
        let mut book = j.load().unwrap();
        // Identical, terminal coordinator key must still be rejected in a remote room
        // if it would require changing the stored last turn.
        let key = "late-remote-coordination".to_owned();
        book.goals[0].coordination = Some(Coordination {
            key: key.clone(),
            revision: held.revision,
            state: CoordinationState::Answered,
            at: 12,
        });
        j.save(&mut book).unwrap();
        d.sends.push((key, "late".into()));
        d.send_rooms.push("t".into());
        let reply = json!({"action":"answer","id":"one","revision":held.revision,
            "answer":"unit","confirmed":true,"planVersion":held.plan_version,"taskId":"T1"});
        assert!(s.control(&mut d, &reply, 13).is_err());
        assert!(s.advise(&mut d, &reply, 13).is_err());
        assert_eq!(item(&j).last, old_cursor);
        d.sends.pop();
        d.send_rooms.pop();
        if human {
            s.control(&mut d, &reply, 14).unwrap();
        } else {
            s.advise(&mut d, &reply, 14).unwrap();
        }
        let sends = d.sends.len();
        s.tick(&mut d, 15).unwrap();
        assert_eq!(item(&j).phase, Phase::Running);
        assert_eq!(d.sends.len(), sends + 1);
    }
}

#[test]
fn a_legacy_coordinator_record_does_not_hold_a_new_worker_question() {
    let j = Journal::default();
    let mut d = Driver::default();
    let s = coordinated_block(&j, &mut d, "Choose target?");
    s.tick(&mut d, 13).unwrap();
    d.answer = Some(r#"{"needsUser":true}"#.into());
    s.tick(&mut d, 14).unwrap();
    let old = item(&j).coordination.unwrap();
    let reply = json!({"action":"answer","id":"one","revision":item(&j).revision,
        "confirmed":true,"answer":"dev"});
    s.control(&mut d, &reply, 15).unwrap();
    s.tick(&mut d, 16).unwrap();
    report(&mut d, "T1", "blocked", r#"{"question":"Which test?"}"#);
    s.tick(&mut d, 17).unwrap();
    let mut legacy = j.load().unwrap();
    assert!(legacy.goals[0].coordination.is_none());
    legacy.goals[0].coordination = Some(old.clone());
    let j = Journal(Arc::new(Mutex::new(
        serde_json::from_str(&serde_json::to_string(&legacy).unwrap()).unwrap(),
    )));
    service(&j).tick(&mut d, 18).unwrap();
    assert_eq!(item(&j).coordinations, 2);
    assert_ne!(item(&j).coordination.unwrap().key, old.key);
    assert!(d.sends.last().unwrap().1.contains("Which test?"));
}
