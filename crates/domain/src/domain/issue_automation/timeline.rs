//! 이슈의 최근 표시 결과와 조회 상한이다. Kernel journal 해석은 application service가 소유한다.
use super::execution::IssueExecutionAttempts;
use crate::domain::kernel_text::kernel_texts;

pub const ISSUE_TIMELINE_LIMIT: usize = 20;
pub const ISSUE_TIMELINE_READ_LIMIT: usize = ISSUE_TIMELINE_LIMIT + 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueTimelineProjection {
    Ready {
        entries: Vec<IssueTimelineEntry>,
        /// 현재 보존된 기록 중 표시 범위보다 앞선 사건이 더 있다.
        has_older: bool,
    },
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueTimelineEntry {
    pub sequence: i64,
    pub recorded_at: String,
    pub kind: String,
    pub code: IssueTimelineCode,
    /// 실행 기록에만 있다.
    pub attempts: Option<IssueExecutionAttempts>,
}

kernel_texts! {
    /// 진행 기록 한 줄의 뜻이다.
    pub enum IssueTimelineCode {
        Tracked => "Tracking of the issue started.",
        Triaged => "The policy assessment of the issue was recorded.",
        StartRequested => "A decision to start the work was requested.",
        SpecRequested => "A decision on the requirements was requested.",
        PlanRequested => "A decision on the work plan was requested.",
        DeliveryRequested => "A decision to submit the changes was requested.",
        MergeRequested => "A decision to merge the changes was requested.",
        CloseRequested => "A decision to close the issue was requested.",
        DecisionAnswered => "The answer to the decision was recorded.",
        DecisionExpired => "The time limit of the decision request expired.",
        DecisionWithdrawn => "The decision request was withdrawn.",
        DecisionSuperseded => "The earlier decision request ended, because its basis changed.",
        DecisionRecorded => "The state of the decision request was recorded.",
        DecisionReminded => "The time limit to answer the decision request is near.",
        ArbiterApplied => "The answer of the arbiter was recorded.",
        ArbiterWaiting => "The arbiter review is done. The decision waits for the answer of a person.",
        ArbiterSuperseded => "The earlier arbiter request ended, because its basis changed.",
        ArbiterDiscarded => "The decision that was made first was kept, and the arbiter result was discarded.",
        WorkLinked => "The issue was linked to an implementation task.",
        Held => "The issue work was put on hold.",
        Released => "The hold on the issue work was released.",
        PermitRevoked => "The earlier work permit was revoked.",
        DeliveryPermitted => "The permit to submit the changes was recorded.",
        WorkPermitted => "The permit to run the implementation was recorded.",
        Integrated => "The merge of the changes was confirmed.",
        Closed => "The approved request to close the issue was confirmed.",
        ClosedElsewhere => "The issue was observed closed from the outside.",
        CommentCreated => "The new status comment was confirmed.",
        CommentUpdated => "The update of the status comment was confirmed.",
        LabelAdded => "The added status label was confirmed.",
        LabelRemoved => "The removed status label was confirmed.",
        BoardFieldSet => "The change of the board field was confirmed.",
        Recorded => "The issue record was confirmed.",
        AttemptsExhausted => "The limit of run attempts is reached.",
        ReworkNeeded => "The verification found that more work is necessary.",
        ObserveAgain => "The verification result must be checked again.",
        ContractRecovery => "The merge evidence or the verification settings must be checked.",
        IdentityConflict => "The identity of the verification target must be checked.",
        PullRequestClosed => "The linked PR was found closed.",
        QueueRecovery => "The queue of the earlier follow-up work must be checked.",
        Queued => "The implementation task is queued.",
        Running => "The implementation task is running.",
        InReview => "The PR verification is in progress.",
        Done => "The merge of the implementation was recorded.",
        Failed => "The stop of the implementation task was recorded.",
    }
}
