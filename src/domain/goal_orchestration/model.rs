#[derive(Clone, PartialEq, Eq)]
pub struct GoalTaskKey {
    pub workspace_id: String,
    pub goal_id: String,
    pub plan_version: u64,
    pub task_id: String,
}

impl GoalTaskKey {
    pub(super) fn is_valid(&self) -> bool {
        [&self.workspace_id, &self.goal_id, &self.task_id]
            .into_iter()
            .all(|id| !id.trim().is_empty())
    }
}

/// Identity references for private storage. Do not project them into diagnostics.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExecutionTarget {
    pub account_id: String,
    pub profile_id: String,
    pub tool_host_id: String,
    pub connector_id: Option<String>,
    pub thread_id: String,
    pub conversation_id: Option<String>,
}

/// An attempt can have several requests. Each request can bind to at most one turn.
#[derive(Clone, PartialEq, Eq)]
pub struct ExecutionBinding {
    pub task: GoalTaskKey,
    pub attempt_id: String,
    pub request_id: String,
    pub target: ExecutionTarget,
    pub turn_id: Option<String>,
}

impl ExecutionBinding {
    pub(super) fn is_valid(&self) -> bool {
        let target = &self.target;
        [
            Some(&self.attempt_id),
            Some(&self.request_id),
            Some(&target.account_id),
            Some(&target.profile_id),
            Some(&target.tool_host_id),
            Some(&target.thread_id),
            target.connector_id.as_ref(),
            target.conversation_id.as_ref(),
            self.turn_id.as_ref(),
        ]
        .into_iter()
        .flatten()
        .all(|id| !id.trim().is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentKind {
    Start,
    Resume,
    Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalControl {
    AwaitingPlanApproval,
    Running,
    Paused,
    Stopped,
}

/// Projection of the committed task journal.
pub enum TaskState<'a> {
    Queued,
    IntentRecorded(&'a ExecutionBinding),
    DispatchClaimed {
        binding: &'a ExecutionBinding,
        /// Observation watermark committed with the claim.
        observed_through: u64,
    },
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationGap {
    Missing,
    Expired,
    Superseded,
    UnboundTurn,
    NotConfigured,
    Unsupported,
    ChannelUnavailable,
    DispatchUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionState {
    /// The adapter positively proved this request was never sent.
    ConfirmedNotSent,
    Running,
    AwaitingApproval,
    /// The bound turn and any work it left running have ended.
    Ended,
    Stopped,
    IdentityMismatch,
    Unknown(ObservationGap),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageState {
    Ready,
    Disconnected,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ExecutionObservation {
    pub binding: ExecutionBinding,
    pub revision: u64,
    pub observed_at_ms: u64,
    pub state: ExecutionState,
    pub page: PageState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationResult {
    Passed,
    /// Host evidence identifies a checkpoint and remaining work for this attempt.
    Incomplete,
    /// Host verification identified failed acceptance criteria.
    Failed,
    Unavailable,
}

pub struct TaskVerification {
    pub binding: ExecutionBinding,
    pub result: VerificationResult,
}

pub struct PolicyInput<'a> {
    pub task: &'a GoalTaskKey,
    pub control: GoalControl,
    pub state: TaskState<'a>,
    pub observation: Option<&'a ExecutionObservation>,
    /// The last accepted observation revision for this request, from the journal.
    pub minimum_observation_revision: u64,
    pub verification: Option<&'a TaskVerification>,
    pub now_ms: u64,
    pub observation_max_age_ms: u64,
    pub page_recoveries_remaining: u8,
    pub automatic_resume_used: bool,
    pub repair_authorized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserAttention {
    PlanApproval,
    ToolApproval,
    Stopped,
    IdentityMismatch,
    ConflictingDeliveryEvidence,
    PageRecoveryExhausted,
    ResumeExhausted,
    RepairApproval,
    VerificationUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalAction {
    Wait,
    RecordIntent(IntentKind),
    /// Acquire the durable dispatch claim for the current request before sending it.
    ClaimDispatch,
    /// Re-arm the same key in the journal using fresh proof of non-delivery.
    RearmUnsent,
    Reobserve(ObservationGap),
    RecoverPage,
    Verify,
    AskUser(UserAttention),
    Complete,
}
