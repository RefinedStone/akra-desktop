//! S0 reads the same synthetic observation as the service. Only the service owns effects.
use super::*;
use crate::domain::goal_orchestration::{model::*, next_action};

fn policy_for_sample(goal: &Goal, driver: &Driver, now: i64) -> GoalAction {
    let intent = goal.execution.as_ref().unwrap();
    let binding = ExecutionBinding {
        task: GoalTaskKey {
            workspace_id: intent.scope.clone(),
            goal_id: intent.goal.clone(),
            plan_version: intent.plan_version,
            task_id: intent.task.clone(),
        },
        attempt_id: format!("{}-{}", intent.goal, intent.generation),
        request_id: intent.request.clone(),
        target: intent.target.clone().unwrap(),
        turn_id: Some(intent.request.clone()),
    };
    let sample = driver.sample(&intent.thread, &intent.request, now);
    let room = driver.room(&intent.thread).unwrap();
    let mut observed = binding.clone();
    observed.task.workspace_id = room.cwd;
    observed.target = room.target.unwrap();
    observed.turn_id = room.last;
    let state = match sample.state {
        Outcome::Missing => ExecutionState::Unknown(ObservationGap::DispatchUnknown),
        Outcome::Stopped => ExecutionState::Stopped,
        Outcome::Live => ExecutionState::Running,
        Outcome::Complete { exact: true, .. } => ExecutionState::Ended,
        _ => panic!("unexpected synthetic observation"),
    };
    let observation = ExecutionObservation {
        binding: observed,
        revision: goal.revision + 1,
        observed_at_ms: sample.activity.observed_at.try_into().unwrap(),
        state,
        page: PageState::Ready,
    };
    // Both terminal samples deliberately offer a passing result, including the foreign scope.
    let receipt = TaskVerification {
        binding: observation.binding.clone(),
        result: VerificationResult::Passed,
    };
    next_action(&PolicyInput {
        task: &binding.task,
        control: if goal.stop_requested {
            GoalControl::Stopped
        } else {
            GoalControl::Running
        },
        state: TaskState::DispatchClaimed {
            binding: &binding,
            observed_through: goal.revision,
        },
        observation: Some(&observation),
        minimum_observation_revision: goal.revision,
        verification: (state == ExecutionState::Ended).then_some(&receipt),
        now_ms: now.try_into().unwrap(),
        observation_max_age_ms: PAGE_MAX_AGE_MS as u64,
        page_recoveries_remaining: 0,
        automatic_resume_used: false,
        repair_authorized: true,
    })
}

#[test]
fn plan40_policy_and_tick_share_the_same_request_and_never_double_dispatch() {
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../../../../../tests/fixtures/goal_contract_v1.json"
    ))
    .unwrap();
    let scenarios = contract["scenarios"].as_array().unwrap();
    for case in scenarios {
        let case = case.as_str().unwrap();
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        let generation = journal.load().unwrap().generation;
        driver.lost = case == "deliveryUnknown";
        service(&journal).tick(&mut driver, 12).unwrap();
        let request = item(&journal).active.unwrap();
        assert_eq!(driver.sends[1].0, request);
        // The failed submit records Uncertain separately from the pre-send reservation.
        assert_eq!(
            journal.load().unwrap().generation,
            generation + 1 + u64::from(driver.lost)
        );
        let expected = match case {
            "normal" => {
                report(&mut driver, "T1", "done", "ready");
                GoalAction::Complete
            }
            "deliveryUnknown" => {
                assert_eq!(item(&journal).phase, Phase::Uncertain);
                GoalAction::Reobserve(ObservationGap::DispatchUnknown)
            }
            "stopped" => {
                let host = service(&journal);
                action(&host, &mut driver, &journal, "stop");
                host.tick(&mut driver, 13).unwrap();
                assert!(driver.stopped);
                GoalAction::AskUser(UserAttention::Stopped)
            }
            "invalidScope" => {
                report(&mut driver, "T1", "done", "ready");
                driver.room_cwd = Some("foreign");
                GoalAction::AskUser(UserAttention::IdentityMismatch)
            }
            "reconnected" => {
                driver.observed = Some(Activity {
                    observed_at: 13,
                    phase: Some(PagePhase::Disconnected),
                    ..driver.sample("t", &request, 13).activity
                });
                service(&journal).tick(&mut driver, 13).unwrap();
                assert_eq!(
                    item(&journal).recovery.unwrap().state,
                    RecoveryState::PageDisconnected
                );
                driver.observed = None;
                GoalAction::Wait
            }
            _ => panic!("uncovered case {case}"),
        };
        let before = journal.load().unwrap();
        assert_eq!(
            policy_for_sample(&before.goals[0], &driver, 14),
            expected,
            "{case}"
        );
        assert_eq!(journal.load().unwrap(), before);
        service(&journal).tick(&mut driver, 14).unwrap();
        let after = item(&journal);
        assert_eq!(
            journal.load().unwrap().generation,
            before.generation + 1,
            "{case}"
        );
        assert_eq!(driver.sends.len(), 2, "{case}: one plan + one execution");
        assert_eq!(after.index, usize::from(case == "normal"), "{case}");
        if case == "normal" {
            assert_eq!(after.checkpoints, ["ready"]);
            assert_eq!(after.phase, Phase::Queued);
            assert!(after.active.is_none());
            continue;
        }
        assert!(after.checkpoints.is_empty(), "{case}");
        if case == "stopped" {
            assert_eq!(after.phase, Phase::Stopped);
            assert_eq!(after.last.as_ref(), Some(&request));
            assert!(after.active.is_none());
            continue;
        }
        assert_eq!(after.active.as_ref(), Some(&request), "{case}");
        if case == "reconnected" {
            assert_eq!(after.phase, Phase::Running);
            assert_eq!(after.recovery.unwrap().state, RecoveryState::Observing);
            assert!(
                after
                    .events
                    .iter()
                    .any(|event| event.kind == EventKind::Reconnected)
            );
        } else {
            assert_eq!(after.phase, Phase::Uncertain, "{case}");
            if case == "deliveryUnknown" {
                assert_eq!(
                    after.recovery.unwrap().state,
                    RecoveryState::DeliveryUnknown
                );
                let before_list = journal.load().unwrap();
                let listed = service(&journal)
                    .control(&mut driver, &json!({"action":"list"}), 15)
                    .unwrap();
                let actual = &listed["goals"][0];
                let golden = &contract["deliveryUnknownSnapshot"]["goals"][0];
                // Compare the shared state, not timestamps or fixture-specific history.
                for field in ["phase", "hasActive", "canRetryNotSent"] {
                    assert_eq!(actual[field], golden[field], "{field}");
                }
                for field in ["reason", "global", "canCheck", "canRetryNotSent"] {
                    assert_eq!(
                        actual["turnBlock"][field], golden["turnBlock"][field],
                        "{field}"
                    );
                }
                assert_eq!(actual["recovery"]["state"], golden["recovery"]["state"]);
                assert_eq!(journal.load().unwrap(), before_list);
                assert_eq!(driver.sends.len(), 2);
            }
        }
    }
}

#[test]
fn plan40_rechecking_unfinished_work_does_not_waive_page_evidence() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    let room = driver.room("t").unwrap();
    let initial = item(&journal);
    assert!(initial.recovery.is_none(), "no page marker");
    for (report, confirmed_end, rechecking, expected) in [
        ("ready", false, false, (Phase::Verify, 0, 0, 0)),
        ("ready", false, true, (Phase::Queued, 1, 0, 0)),
        ("missing", false, true, (Phase::Queued, 0, 0, 1)),
        ("partial", false, true, (Phase::Blocked, 0, 0, 0)),
        ("partial", true, false, (Phase::Queued, 0, 1, 0)),
    ] {
        let mut goal = initial.clone();
        goal.last = goal.active.take();
        goal.report = Some(report.into());
        goal.pending_evidence = rechecking;
        host.verify_step(
            &mut goal,
            &room,
            13,
            report == "partial",
            None,
            confirmed_end,
        );
        assert_eq!(
            (goal.phase, goal.index, goal.resumes, goal.repairs),
            expected,
            "{report}"
        );
    }
    assert_eq!(item(&journal), initial);
    assert_eq!(driver.sends.len(), 2);
}
