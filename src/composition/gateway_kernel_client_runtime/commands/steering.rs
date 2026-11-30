use super::{MutationOutcome, send_once};
use crate::adapter::inbound::kernel_protocol::{
    KernelCommand, KernelQuery, KernelQueryAnswer, QueryRequest,
};
use crate::application::port::outbound::kernel_gateway_port::{
    KernelGatewayPort, KernelGatewayReply,
};
use crate::domain::conversation::ConversationTurnSteerRequest;
use crate::domain::kernel_event::{KernelEvent, OperationStatus};
use crate::domain::kernel_spec::OperationState;

pub(super) fn command(request: &ConversationTurnSteerRequest) -> KernelCommand {
    KernelCommand::SteerTurn {
        thread_id: request.thread_id.clone(),
        expected_turn_id: request.expected_turn_id.clone(),
        prompt: request.prompt.clone(),
    }
}

pub(super) fn send_and_wait(
    gateway: &dyn KernelGatewayPort,
    request: &ConversationTurnSteerRequest,
) -> MutationOutcome {
    let outcome = send_once(gateway, command(request));
    let MutationOutcome::Accepted(op_id) = outcome else {
        return outcome;
    };
    // Admission does not prove that the provider applied the steering. Only a read of this
    // operation's terminal state can complete the UI's exact draft binding.
    let params = match serde_json::to_value(QueryRequest {
        query: KernelQuery::Operation { op_id },
    }) {
        Ok(params) => params,
        Err(_) => return MutationOutcome::Unknown,
    };
    let response = match gateway.request("akra/kernel/query", params, true) {
        Ok(KernelGatewayReply::Answer(value)) => value,
        Ok(_) => return MutationOutcome::Unknown,
        Err(error) => {
            tracing::warn!(%error, op_id, "TUI Gateway steering completion unavailable");
            return MutationOutcome::Unknown;
        }
    };
    let Ok(KernelQueryAnswer::Operation(operation)) = serde_json::from_value(response) else {
        return MutationOutcome::Unknown;
    };
    if operation.op_id != op_id {
        return MutationOutcome::Unknown;
    }
    match operation.state {
        OperationState::Done => MutationOutcome::Steered(op_id),
        OperationState::Rejected | OperationState::Failed => {
            MutationOutcome::Refused(failure_message(&operation))
        }
        OperationState::Accepted
        | OperationState::Running
        | OperationState::Lost
        | OperationState::Unknown => MutationOutcome::Unknown,
    }
}

fn failure_message(operation: &OperationStatus) -> String {
    operation
        .records
        .iter()
        .rev()
        .find_map(|record| match &record.event {
            KernelEvent::CommandCompleted {
                detail: Some(detail),
                ..
            } => Some(detail.clone()),
            KernelEvent::CommandCompleted {
                reason: Some(reason),
                ..
            }
            | KernelEvent::CommandRejected { reason, .. } => Some(reason.name().to_string()),
            _ => None,
        })
        .unwrap_or_else(|| {
            format!(
                "Gateway steering operation {} {}",
                operation.op_id,
                operation.state.name()
            )
        })
}
