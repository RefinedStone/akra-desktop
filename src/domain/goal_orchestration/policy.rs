use super::model::{
    ExecutionObservation, ExecutionState, GoalAction, GoalControl, IntentKind, ObservationGap,
    PageState, PolicyInput, TaskState, UserAttention, VerificationResult,
};

pub fn next_action(input: &PolicyInput<'_>) -> GoalAction {
    match input.control {
        GoalControl::Stopped => return GoalAction::AskUser(UserAttention::Stopped),
        GoalControl::Paused => return GoalAction::Wait,
        GoalControl::AwaitingPlanApproval => {
            return GoalAction::AskUser(UserAttention::PlanApproval);
        }
        GoalControl::Running => {}
    }
    if !input.task.is_valid() {
        return GoalAction::AskUser(UserAttention::IdentityMismatch);
    }

    let binding = match input.state {
        TaskState::Queued => return GoalAction::RecordIntent(IntentKind::Start),
        TaskState::Completed => return GoalAction::Complete,
        TaskState::IntentRecorded(binding) | TaskState::DispatchClaimed { binding, .. } => binding,
    };
    if &binding.task != input.task || !binding.is_valid() {
        return GoalAction::AskUser(UserAttention::IdentityMismatch);
    }
    let Some(observation) = input.observation else {
        return GoalAction::Reobserve(ObservationGap::Missing);
    };
    if &observation.binding != binding {
        return GoalAction::AskUser(UserAttention::IdentityMismatch);
    }
    if matches!(
        input.state,
        TaskState::DispatchClaimed {
            observed_through,
            ..
        } if observation.revision <= observed_through
    ) || observation.revision < input.minimum_observation_revision
        || observation.observed_at_ms > input.now_ms
    {
        return GoalAction::Reobserve(ObservationGap::Superseded);
    }
    if input.now_ms - observation.observed_at_ms > input.observation_max_age_ms {
        return GoalAction::Reobserve(ObservationGap::Expired);
    }

    match observation.state {
        ExecutionState::ConfirmedNotSent if binding.turn_id.is_some() => {
            GoalAction::AskUser(UserAttention::ConflictingDeliveryEvidence)
        }
        ExecutionState::ConfirmedNotSent => {
            let action = if matches!(input.state, TaskState::IntentRecorded(_)) {
                GoalAction::ClaimDispatch
            } else {
                GoalAction::RearmUnsent
            };
            when_page_ready(input, observation, action)
        }
        ExecutionState::Running => recover_page_or(input, observation, GoalAction::Wait),
        ExecutionState::AwaitingApproval => GoalAction::AskUser(UserAttention::ToolApproval),
        ExecutionState::Ended => {
            if binding.target.conversation_id.is_none() || binding.turn_id.is_none() {
                return GoalAction::Reobserve(ObservationGap::UnboundTurn);
            }
            end_action(input, observation)
        }
        ExecutionState::Stopped => GoalAction::AskUser(UserAttention::Stopped),
        ExecutionState::IdentityMismatch => GoalAction::AskUser(UserAttention::IdentityMismatch),
        ExecutionState::Unknown(reason) => {
            recover_page_or(input, observation, GoalAction::Reobserve(reason))
        }
    }
}

fn end_action(input: &PolicyInput<'_>, observation: &ExecutionObservation) -> GoalAction {
    let Some(verification) = input
        .verification
        .filter(|receipt| receipt.binding == observation.binding)
    else {
        return GoalAction::Verify;
    };

    let action = verified_action(
        verification.result,
        input.automatic_resume_used,
        input.repair_authorized,
    );
    match action {
        GoalAction::RecordIntent(_) => when_page_ready(input, observation, action),
        _ => action,
    }
}

/// Only the disposition of already-bound evidence. The caller still owns identity,
/// freshness, page recovery and dispatch; an intent is never a permission to send.
pub(crate) fn verified_action(
    result: VerificationResult,
    automatic_resume_used: bool,
    repair_authorized: bool,
) -> GoalAction {
    match result {
        VerificationResult::Passed => GoalAction::Complete,
        VerificationResult::Incomplete if !automatic_resume_used => {
            GoalAction::RecordIntent(IntentKind::Resume)
        }
        VerificationResult::Incomplete => GoalAction::AskUser(UserAttention::ResumeExhausted),
        VerificationResult::Failed if repair_authorized => {
            GoalAction::RecordIntent(IntentKind::Repair)
        }
        VerificationResult::Failed => GoalAction::AskUser(UserAttention::RepairApproval),
        VerificationResult::Unavailable => {
            GoalAction::AskUser(UserAttention::VerificationUnavailable)
        }
    }
}

fn when_page_ready(
    input: &PolicyInput<'_>,
    observation: &ExecutionObservation,
    action: GoalAction,
) -> GoalAction {
    if observation.page == PageState::Ready {
        action
    } else {
        recover_page_or(
            input,
            observation,
            GoalAction::AskUser(UserAttention::PageRecoveryExhausted),
        )
    }
}

fn recover_page_or(
    input: &PolicyInput<'_>,
    observation: &ExecutionObservation,
    fallback: GoalAction,
) -> GoalAction {
    if observation.page == PageState::Disconnected && input.page_recoveries_remaining > 0 {
        GoalAction::RecoverPage
    } else {
        fallback
    }
}
