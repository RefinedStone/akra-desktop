use super::model::*;
use super::next_action;

fn binding() -> ExecutionBinding {
    ExecutionBinding {
        task: GoalTaskKey {
            workspace_id: "workspace".into(),
            goal_id: "goal".into(),
            plan_version: 1,
            task_id: "task".into(),
        },
        attempt_id: "attempt".into(),
        request_id: "request".into(),
        target: ExecutionTarget {
            account_id: "account".into(),
            profile_id: "profile".into(),
            tool_host_id: "host".into(),
            connector_id: Some("connector".into()),
            thread_id: "thread".into(),
            conversation_id: Some("conversation".into()),
        },
        turn_id: Some("turn".into()),
    }
}

fn observation(binding: &ExecutionBinding, state: ExecutionState) -> ExecutionObservation {
    ExecutionObservation {
        binding: binding.clone(),
        revision: 3,
        observed_at_ms: 950,
        state,
        page: PageState::Ready,
    }
}

fn input<'a>(
    binding: &'a ExecutionBinding,
    observation: Option<&'a ExecutionObservation>,
) -> PolicyInput<'a> {
    PolicyInput {
        task: &binding.task,
        control: GoalControl::Running,
        state: TaskState::DispatchClaimed {
            binding,
            observed_through: 2,
        },
        observation,
        minimum_observation_revision: 3,
        verification: None,
        now_ms: 1000,
        observation_max_age_ms: 100,
        page_recoveries_remaining: 2,
        automatic_resume_used: false,
        repair_authorized: false,
    }
}

#[test]
fn plan_approval_and_durable_intent_precede_dispatch() {
    let binding = ExecutionBinding {
        turn_id: None,
        ..binding()
    };
    let mut input = input(&binding, None);
    input.state = TaskState::Queued;
    input.control = GoalControl::AwaitingPlanApproval;
    assert_eq!(
        next_action(&input),
        GoalAction::AskUser(UserAttention::PlanApproval)
    );
    input.control = GoalControl::Running;
    assert_eq!(
        next_action(&input),
        GoalAction::RecordIntent(IntentKind::Start)
    );

    input.state = TaskState::IntentRecorded(&binding);
    assert_eq!(
        next_action(&input),
        GoalAction::Reobserve(ObservationGap::Missing)
    );

    let unsent = observation(&binding, ExecutionState::ConfirmedNotSent);
    input.observation = Some(&unsent);
    assert_eq!(next_action(&input), GoalAction::ClaimDispatch);
    assert_eq!(next_action(&input), GoalAction::ClaimDispatch);
    input.state = TaskState::DispatchClaimed {
        binding: &binding,
        observed_through: unsent.revision,
    };
    assert_eq!(
        next_action(&input),
        GoalAction::Reobserve(ObservationGap::Superseded)
    );
    let reconciled = ExecutionObservation {
        revision: 4,
        ..unsent.clone()
    };
    input.observation = Some(&reconciled);
    assert_eq!(next_action(&input), GoalAction::RearmUnsent);
}

#[test]
fn ambiguous_delivery_and_approval_never_emit_a_send() {
    let binding = binding();
    for (state, expected) in [
        (
            ExecutionState::Unknown(ObservationGap::DispatchUnknown),
            GoalAction::Reobserve(ObservationGap::DispatchUnknown),
        ),
        (
            ExecutionState::Unknown(ObservationGap::Unsupported),
            GoalAction::Reobserve(ObservationGap::Unsupported),
        ),
        (ExecutionState::Running, GoalAction::Wait),
        (
            ExecutionState::AwaitingApproval,
            GoalAction::AskUser(UserAttention::ToolApproval),
        ),
    ] {
        let observation = observation(&binding, state);
        let input = input(&binding, Some(&observation));
        assert_eq!(next_action(&input), expected, "{state:?}");
    }
}

#[test]
fn stale_and_out_of_order_signals_cannot_rearm_a_dispatch() {
    let binding = ExecutionBinding {
        turn_id: None,
        ..binding()
    };
    for (revision, time, expected) in [
        (3, 900, GoalAction::RearmUnsent),
        (3, 899, GoalAction::Reobserve(ObservationGap::Expired)),
        (2, 999, GoalAction::Reobserve(ObservationGap::Superseded)),
        (3, 1001, GoalAction::Reobserve(ObservationGap::Superseded)),
    ] {
        let observation = ExecutionObservation {
            revision,
            observed_at_ms: time,
            ..observation(&binding, ExecutionState::ConfirmedNotSent)
        };
        assert_eq!(next_action(&input(&binding, Some(&observation))), expected);
    }
}

#[test]
fn a_known_turn_cannot_be_rearmed_by_conflicting_delivery_evidence() {
    let binding = binding();
    let unsent = observation(&binding, ExecutionState::ConfirmedNotSent);
    let input = input(&binding, Some(&unsent));
    assert_eq!(
        next_action(&input),
        GoalAction::AskUser(UserAttention::ConflictingDeliveryEvidence)
    );
}

#[test]
fn observation_must_match_the_whole_binding() {
    let binding = binding();
    let changes: [fn(&mut ExecutionBinding); 10] = [
        |b| b.task.plan_version += 1,
        |b| b.attempt_id = "other".into(),
        |b| b.request_id = "other".into(),
        |b| b.target.account_id = "other".into(),
        |b| b.target.profile_id = "other".into(),
        |b| b.target.tool_host_id = "other".into(),
        |b| b.target.connector_id = None,
        |b| b.target.thread_id = "other".into(),
        |b| b.target.conversation_id = None,
        |b| b.turn_id = None,
    ];
    for change in changes {
        let mut wrong = observation(&binding, ExecutionState::Ended);
        change(&mut wrong.binding);
        assert_eq!(
            next_action(&input(&binding, Some(&wrong))),
            GoalAction::AskUser(UserAttention::IdentityMismatch)
        );
    }
    let mut wrong_task = binding.task.clone();
    wrong_task.workspace_id = "other".into();
    let mut input = input(&binding, None);
    input.task = &wrong_task;
    assert_eq!(
        next_action(&input),
        GoalAction::AskUser(UserAttention::IdentityMismatch)
    );
}

#[test]
fn an_unbound_end_cannot_verify_and_a_foreign_receipt_cannot_complete() {
    let binding = binding();
    let mut unbound = binding.clone();
    unbound.turn_id = None;
    let end = observation(&unbound, ExecutionState::Ended);
    assert_eq!(
        next_action(&input(&unbound, Some(&end))),
        GoalAction::Reobserve(ObservationGap::UnboundTurn)
    );

    let end = observation(&binding, ExecutionState::Ended);
    let foreign = TaskVerification {
        binding: unbound,
        result: VerificationResult::Passed,
    };
    let mut input = input(&binding, Some(&end));
    assert_eq!(next_action(&input), GoalAction::Verify);
    input.verification = Some(&foreign);
    assert_eq!(next_action(&input), GoalAction::Verify);
}

#[test]
fn a_terminal_turn_needs_bound_evidence_and_resume_and_repair_have_distinct_authority() {
    let binding = binding();
    let observation = observation(&binding, ExecutionState::Ended);
    for (result, resumed, repair_authorized, expected) in [
        (
            VerificationResult::Passed,
            false,
            false,
            GoalAction::Complete,
        ),
        (
            VerificationResult::Incomplete,
            false,
            false,
            GoalAction::RecordIntent(IntentKind::Resume),
        ),
        (
            VerificationResult::Incomplete,
            true,
            true,
            GoalAction::AskUser(UserAttention::ResumeExhausted),
        ),
        (
            VerificationResult::Failed,
            false,
            false,
            GoalAction::AskUser(UserAttention::RepairApproval),
        ),
        (
            VerificationResult::Failed,
            true,
            true,
            GoalAction::RecordIntent(IntentKind::Repair),
        ),
        (
            VerificationResult::Unavailable,
            false,
            true,
            GoalAction::AskUser(UserAttention::VerificationUnavailable),
        ),
    ] {
        let verification = TaskVerification {
            binding: binding.clone(),
            result,
        };
        let mut input = input(&binding, Some(&observation));
        input.verification = Some(&verification);
        input.automatic_resume_used = resumed;
        input.repair_authorized = repair_authorized;
        assert_eq!(next_action(&input), expected, "{result:?}");
    }
}

#[test]
fn page_recovery_does_not_consume_or_grant_follow_up_authority() {
    let binding = binding();
    let mut running = observation(&binding, ExecutionState::Running);
    running.page = PageState::Disconnected;
    let mut policy = input(&binding, Some(&running));
    policy.automatic_resume_used = true;
    assert_eq!(next_action(&policy), GoalAction::RecoverPage);
    policy.page_recoveries_remaining = 0;
    assert_eq!(next_action(&policy), GoalAction::Wait);

    let mut ended = observation(&binding, ExecutionState::Ended);
    ended.page = PageState::Disconnected;
    let receipt = TaskVerification {
        binding: binding.clone(),
        result: VerificationResult::Incomplete,
    };
    let mut policy = input(&binding, Some(&ended));
    policy.verification = Some(&receipt);
    assert_eq!(next_action(&policy), GoalAction::RecoverPage);
    policy.page_recoveries_remaining = 0;
    assert_eq!(
        next_action(&policy),
        GoalAction::AskUser(UserAttention::PageRecoveryExhausted)
    );
}

#[test]
fn user_stop_wins_over_late_success_or_failed_verification() {
    let binding = binding();
    let ended = observation(&binding, ExecutionState::Ended);
    for result in [
        VerificationResult::Passed,
        VerificationResult::Incomplete,
        VerificationResult::Failed,
    ] {
        let late = TaskVerification {
            binding: binding.clone(),
            result,
        };
        let mut input = input(&binding, Some(&ended));
        input.verification = Some(&late);
        input.repair_authorized = true;
        input.control = GoalControl::Stopped;
        assert_eq!(
            next_action(&input),
            GoalAction::AskUser(UserAttention::Stopped)
        );
    }
}
