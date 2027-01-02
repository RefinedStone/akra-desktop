//! Kernel journal을 중립적인 이슈 표시 결과로 옮긴다. 조회는 실행이나 원격 재확인을 시작하지 않는다.
use std::collections::BTreeMap;

use crate::domain::issue_automation::arbiter::IssueArbiterFinishedOutcome;
use crate::domain::issue_automation::decision::IssueDecisionState;
use crate::domain::issue_automation::execution::{
    IssueExecutionAttempts, IssueExecutionProgress, IssueExecutionState,
    IssueExecutionTerminalClass,
};
use crate::domain::issue_automation::timeline::{
    ISSUE_TIMELINE_LIMIT, IssueTimelineCode, IssueTimelineEntry, IssueTimelineProjection,
};
use crate::domain::issue_work::IssueReference;
use crate::domain::kernel_event::{
    IssueClosureRecordOrigin, IssueDecisionGateRecord, IssueFeedbackRecordAction, KernelEvent,
    RecordedKernelEvent, issue_event_matches,
};

/// 저장이 아직 끝나지 않은 실제 runtime 기록도 합친다. 시각이 역전되어도 sequence 순서를 지킨다.
pub fn project_issue_timeline<'a>(
    issue: &IssueReference,
    stored: &'a [RecordedKernelEvent],
    recent: impl IntoIterator<Item = &'a RecordedKernelEvent>,
) -> IssueTimelineProjection {
    let mut records = BTreeMap::<i64, &RecordedKernelEvent>::new();
    for record in stored.iter().chain(recent) {
        if let Some(previous) = records.insert(record.sequence, record)
            && previous != record
        {
            return IssueTimelineProjection::Unavailable;
        }
    }
    let mut matching = records
        .into_values()
        .rev()
        .filter(|record| issue_event_matches(&record.event, issue));
    let mut entries = matching
        .by_ref()
        .take(ISSUE_TIMELINE_LIMIT)
        .map(|record| {
            let (code, attempts) = event_code(&record.event);
            IssueTimelineEntry {
                sequence: record.sequence,
                recorded_at: record.recorded_at.clone(),
                kind: record.event.kind().to_string(),
                code,
                attempts,
            }
        })
        .collect::<Vec<_>>();
    let has_older = matching.next().is_some();
    entries.reverse();
    IssueTimelineProjection::Ready { entries, has_older }
}

fn event_code(event: &KernelEvent) -> (IssueTimelineCode, Option<IssueExecutionAttempts>) {
    let code = match event {
        KernelEvent::IssueTracked { .. } => IssueTimelineCode::Tracked,
        KernelEvent::IssueTriaged { .. } => IssueTimelineCode::Triaged,
        KernelEvent::IssueDecisionRequested { decision, .. } => match decision.gate {
            IssueDecisionGateRecord::Start => IssueTimelineCode::StartRequested,
            IssueDecisionGateRecord::Spec => IssueTimelineCode::SpecRequested,
            IssueDecisionGateRecord::Plan => IssueTimelineCode::PlanRequested,
            IssueDecisionGateRecord::Delivery => IssueTimelineCode::DeliveryRequested,
            IssueDecisionGateRecord::Merge => IssueTimelineCode::MergeRequested,
            IssueDecisionGateRecord::Close => IssueTimelineCode::CloseRequested,
        },
        KernelEvent::IssueDecisionResolved { decision, .. } => match decision.state {
            IssueDecisionState::Answered => IssueTimelineCode::DecisionAnswered,
            IssueDecisionState::Expired => IssueTimelineCode::DecisionExpired,
            IssueDecisionState::Withdrawn => IssueTimelineCode::DecisionWithdrawn,
            IssueDecisionState::Superseded => IssueTimelineCode::DecisionSuperseded,
            IssueDecisionState::Open => IssueTimelineCode::DecisionRecorded,
        },
        KernelEvent::IssueDecisionReminded { .. } => IssueTimelineCode::DecisionReminded,
        KernelEvent::IssueDecisionArbiterFinished { outcome, .. } => match outcome {
            IssueArbiterFinishedOutcome::Applied {} => IssueTimelineCode::ArbiterApplied,
            IssueArbiterFinishedOutcome::Waiting { .. } => IssueTimelineCode::ArbiterWaiting,
            IssueArbiterFinishedOutcome::Superseded {} => IssueTimelineCode::ArbiterSuperseded,
            IssueArbiterFinishedOutcome::Discarded {} => IssueTimelineCode::ArbiterDiscarded,
        },
        KernelEvent::IssueWorkSubmitted { .. } => IssueTimelineCode::WorkLinked,
        KernelEvent::IssueHeld { .. } => IssueTimelineCode::Held,
        KernelEvent::IssueReleased { .. } => IssueTimelineCode::Released,
        KernelEvent::IssueWorkPermitRevoked { .. } => IssueTimelineCode::PermitRevoked,
        KernelEvent::IssueWorkPermitGranted { delivery: true, .. } => {
            IssueTimelineCode::DeliveryPermitted
        }
        KernelEvent::IssueWorkPermitGranted {
            delivery: false, ..
        } => IssueTimelineCode::WorkPermitted,
        KernelEvent::IssueExecutionProgressed { progress, .. } => {
            return (execution_code(progress), Some(progress.attempts));
        }
        KernelEvent::IssueIntegrated { .. } => IssueTimelineCode::Integrated,
        KernelEvent::IssueClosed { origin, .. } => match origin {
            IssueClosureRecordOrigin::ConfirmedFeedback => IssueTimelineCode::Closed,
            IssueClosureRecordOrigin::ProviderObservation => IssueTimelineCode::ClosedElsewhere,
        },
        KernelEvent::IssueFeedbackPosted { action, .. } => match action {
            IssueFeedbackRecordAction::CommentCreated => IssueTimelineCode::CommentCreated,
            IssueFeedbackRecordAction::CommentUpdated => IssueTimelineCode::CommentUpdated,
            IssueFeedbackRecordAction::LabelAdded => IssueTimelineCode::LabelAdded,
            IssueFeedbackRecordAction::LabelRemoved => IssueTimelineCode::LabelRemoved,
            IssueFeedbackRecordAction::BoardFieldSet => IssueTimelineCode::BoardFieldSet,
        },
        // 좌표가 있는 지원 사건만 project_issue_timeline의 필터를 통과한다.
        _ => IssueTimelineCode::Recorded,
    };
    (code, None)
}

fn execution_code(progress: &IssueExecutionProgress) -> IssueTimelineCode {
    if progress.attempts_exhausted {
        IssueTimelineCode::AttemptsExhausted
    } else if let Some(terminal) = &progress.terminal {
        match terminal.classification {
            IssueExecutionTerminalClass::ReworkNeeded => IssueTimelineCode::ReworkNeeded,
            IssueExecutionTerminalClass::ObserveAgain => IssueTimelineCode::ObserveAgain,
            IssueExecutionTerminalClass::ContractRecovery => IssueTimelineCode::ContractRecovery,
            IssueExecutionTerminalClass::IdentityConflict => IssueTimelineCode::IdentityConflict,
            IssueExecutionTerminalClass::PullRequestClosed => IssueTimelineCode::PullRequestClosed,
            IssueExecutionTerminalClass::QueueRecovery => IssueTimelineCode::QueueRecovery,
        }
    } else {
        match progress.state {
            IssueExecutionState::Queued => IssueTimelineCode::Queued,
            IssueExecutionState::Running => IssueTimelineCode::Running,
            IssueExecutionState::InReview => IssueTimelineCode::InReview,
            IssueExecutionState::Done => IssueTimelineCode::Done,
            IssueExecutionState::Failed => IssueTimelineCode::Failed,
        }
    }
}

#[cfg(test)]
mod tests;
