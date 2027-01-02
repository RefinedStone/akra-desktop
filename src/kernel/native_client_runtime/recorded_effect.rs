//! Failed persistence is not permission to call a provider. Settle only this local effect.
use crate::core::app::{CoreEffect, CoreEffectCompletion, CoreInput, TurnStreamEvent};
use crate::domain::kernel_event::{KernelEvent, OperationEnd};
use crate::domain::planning::{ManualPromptOutcome, RuntimeProjection};
use crate::kernel::kernel_event_recorder::{WriteBarrier, WriteOutcome};

pub(super) struct RecordedEffect {
    pub(super) sequence: i64,
    pub(super) barrier: WriteBarrier,
    pub(super) effect: CoreEffect,
    operation: Option<(i64, String)>,
    queue_settlement: Option<KernelEvent>,
}

impl RecordedEffect {
    pub(super) fn new(
        sequence: i64,
        barrier: WriteBarrier,
        effect: CoreEffect,
        operation: Option<(i64, String)>,
        queue_settlement: Option<KernelEvent>,
    ) -> Self {
        Self {
            sequence,
            barrier,
            effect,
            operation,
            queue_settlement,
        }
    }

    pub(super) fn blocked(self, outcome: WriteOutcome) -> (CoreInput, Vec<KernelEvent>) {
        tracing::warn!(
            sequence = self.sequence,
            ?outcome,
            "effect withheld because its record was not confirmed"
        );
        let message = blocked_message(outcome);
        let record = self
            .operation
            .map(|(op_id, thread_id)| KernelEvent::CommandCompleted {
                op_id,
                thread_id,
                result: OperationEnd::Failed,
                reason: None,
                detail: Some(message.clone()),
                task_mutation: None,
            });
        // Close a recovered queue and its failed operation in the same transaction. If this
        // diagnostic cannot persist either, the still-open queue is safe to restore: no effect ran.
        let queue_closure = self.queue_settlement.map(|mut event| {
            if let KernelEvent::ThreadPromptSettled { settlement, .. } = &mut event {
                *settlement = crate::domain::kernel_event::ThreadPromptSettlement::RejectedAgain;
            }
            event
        });
        let records = queue_closure.into_iter().chain(record).collect();
        (blocked_input(self.effect, message), records)
    }
}

fn blocked_message(outcome: WriteOutcome) -> String {
    let reason = match outcome {
        WriteOutcome::Failed => "kernel_record_write_failed",
        WriteOutcome::Dropped => "kernel_record_backlog_dropped",
        _ => "kernel_record_writer_stopped",
    };
    format!(
        "{reason}: request not dispatched because its durable record was not confirmed. \
         Restore event storage, inspect operation/history and provider state before recovery; \
         do not blindly resend an uncertain request."
    )
}

fn blocked_input(effect: CoreEffect, message: String) -> CoreInput {
    match effect {
        CoreEffect::SubmitTurn { correlation, .. } => CoreInput::ConversationStreamUpdated {
            correlation,
            event: TurnStreamEvent::Failed { message },
        },
        CoreEffect::SteerTurn { correlation, .. } => {
            CoreInput::EffectCompleted(CoreEffectCompletion::TurnSteered {
                correlation,
                result: Err(message),
            })
        }
        CoreEffect::PrepareManualPrompt(request) => CoreInput::EffectCompleted(
            CoreEffectCompletion::ManualPromptPrepared(Box::new(ManualPromptOutcome::Rejected {
                correlation: request.correlation,
                transcript_text: request.raw_prompt.trim().to_string(),
                runtime_projection: Box::new(RuntimeProjection::invalid(&message)),
                reason: message,
            })),
        ),
        // Only waits_for_its_record effects enter this queue. Keep an unexpected variant inert.
        _ => CoreInput::ConversationRuntimeNotice(message),
    }
}

/// Persistence owns this failure, but there must still be only one terminal fact per operation.
pub(super) fn merge_failure_records(events: &mut Vec<KernelEvent>, failures: Vec<KernelEvent>) {
    for failure in failures {
        if let KernelEvent::CommandCompleted { op_id, .. } = &failure {
            events.retain(|event| !matches!(event, KernelEvent::CommandCompleted { op_id: recorded, .. } if recorded == op_id));
        }
        if !events.contains(&failure) {
            events.push(failure);
        }
    }
}
