//! Public nested fields of the Goal wire response, not of the journal.
use crate::domain::goal::*;
use crate::domain::planning::evidence::TaskEvidenceTree;
use serde::{Serialize, Serializer};

pub(super) trait GoalFields {
    fn serialize_fields<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error>;
}

pub(super) struct WireRef<'a, T>(pub(super) &'a T);

impl<T: GoalFields> Serialize for WireRef<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize_fields(serializer)
    }
}

pub(super) fn one<T: GoalFields, S: Serializer>(
    value: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    WireRef(value).serialize(serializer)
}

pub(super) fn optional<T: GoalFields, S: Serializer>(
    value: &Option<T>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    value.as_ref().map(WireRef).serialize(serializer)
}

pub(super) fn many<T: GoalFields, S: Serializer>(
    values: &[T],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(values.iter().map(WireRef))
}

// A saved pre-edit plan is optional, but each task still uses the public projection.
impl<T: GoalFields> GoalFields for Vec<T> {
    fn serialize_fields<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        many(self, serializer)
    }
}

macro_rules! use_fields {
    ($($domain:ty => $fields:ident),+ $(,)?) => {
        $(impl GoalFields for $domain {
            fn serialize_fields<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $fields::serialize(self, serializer)
            }
        })+
    };
}

// Every nested object borrows named fields. No stored struct can add a wire key on its own.
use_fields! {
    Task => TaskFields,
    RecoveryStatus => RecoveryStatusFields,
    ToolReceipt => ToolReceiptFields,
    Event => EventFields,
    Decision => DecisionFields,
    Coordination => CoordinationFields,
    ProjectLink => ProjectLinkFields,
    ProjectSummary => ProjectSummaryFields,
    RoomHandoff => RoomHandoffFields,
    ContinuationCheck => ContinuationCheckFields,
    PullLink => PullLinkFields,
    PullReceipt => PullReceiptFields,
    GoalPull => GoalPullFields,
    CriterionVerification => CriterionVerificationFields,
    TaskEvidenceTree => TaskEvidenceTreeFields,
    GoalVerificationSource => GoalVerificationSourceFields,
    GoalVerificationRecord => GoalVerificationRecordFields,
}

#[derive(Serialize)]
#[serde(remote = "Task", rename_all = "camelCase")]
struct TaskFields {
    id: String,
    title: String,
    depends_on: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    scope: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    deliverables: Vec<String>,
    acceptance_criteria: Vec<String>,
}

#[derive(Serialize)]
#[serde(remote = "RecoveryStatus", rename_all = "camelCase")]
struct RecoveryStatusFields {
    state: RecoveryState,
    next_action: RecoveryAction,
    page_observed_at: Option<i64>,
    marker_observed_at: Option<i64>,
    tunnel_observed_at: Option<i64>,
    next_check_at: Option<i64>,
    can_stop: bool,
}

#[derive(Serialize)]
#[serde(remote = "ToolReceipt", rename_all = "camelCase")]
struct ToolReceiptFields {
    state: ToolReceiptState,
    observed_at: Option<i64>,
    expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<ToolReceiptLimit>,
}

#[derive(Serialize)]
#[serde(remote = "Event", rename_all = "camelCase")]
struct EventFields {
    at: i64,
    message: String,
    kind: EventKind,
}

#[derive(Serialize)]
#[serde(remote = "Decision", rename_all = "camelCase")]
struct DecisionFields {
    task_id: String,
    choice: String,
    reason: String,
}

#[derive(Serialize)]
#[serde(remote = "Coordination", rename_all = "camelCase")]
struct CoordinationFields {
    key: String,
    revision: u64,
    state: CoordinationState,
    at: i64,
}

#[derive(Serialize)]
#[serde(remote = "ProjectLink", rename_all = "camelCase")]
struct ProjectLinkFields {
    id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    after: Vec<String>,
}

#[derive(Serialize)]
#[serde(remote = "ProjectSummary", rename_all = "camelCase")]
struct ProjectSummaryFields {
    id: String,
    goals: Vec<String>,
    done: usize,
    cancelled: usize,
    complete: bool,
}

#[derive(Serialize)]
#[serde(remote = "RoomHandoff", rename_all = "camelCase")]
struct RoomHandoffFields {
    from: String,
    to: String,
    stage: RoomHandoffStage,
    requested_at: i64,
    first_attempt: Option<u64>,
    received_at: Option<i64>,
    verified_at: Option<i64>,
}

#[derive(Serialize)]
#[serde(remote = "ContinuationCheck", rename_all = "camelCase")]
struct ContinuationCheckFields {
    at: i64,
    result: ContinuationVerification,
}

#[derive(Serialize)]
#[serde(remote = "PullLink", rename_all = "camelCase")]
struct PullLinkFields {
    repository: String,
    number: u64,
    base: String,
    head: String,
    merge_index: usize,
    review_index: Option<usize>,
}

#[derive(Serialize)]
#[serde(remote = "PullReceipt", rename_all = "camelCase")]
struct PullReceiptFields {
    merge_commit: String,
    merged_at: i64,
    merged_by: String,
    reviewer: Option<String>,
    reviewed_at: Option<i64>,
    checks: Vec<String>,
    failed_checks: Vec<String>,
    observed_at: i64,
}

#[derive(Serialize)]
#[serde(remote = "GoalPull", rename_all = "camelCase")]
struct GoalPullFields {
    #[serde(serialize_with = "one")]
    link: PullLink,
    task_id: String,
    plan_version: u64,
    attempt: u64,
    linked_at: i64,
    #[serde(serialize_with = "optional")]
    receipt: Option<PullReceipt>,
    next_check_at: i64,
}

#[derive(Serialize)]
#[serde(remote = "CriterionVerification", rename_all = "camelCase")]
struct CriterionVerificationFields {
    index: usize,
    source: CriterionSource,
    status: CriterionStatus,
}

#[derive(Serialize)]
#[serde(remote = "TaskEvidenceTree", rename_all = "snake_case")]
struct TaskEvidenceTreeFields {
    head_commit_sha: String,
    tree_sha: String,
    worktree_clean: bool,
}

#[derive(Serialize)]
#[serde(remote = "GoalVerificationSource", rename_all = "camelCase")]
struct GoalVerificationSourceFields {
    #[serde(serialize_with = "one")]
    tree: TaskEvidenceTree,
    github_repository: Option<String>,
}

#[derive(Serialize)]
#[serde(remote = "GoalVerificationRecord", rename_all = "camelCase")]
struct GoalVerificationRecordFields {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unresolved_failures: Vec<usize>,
    plan_version: u64,
    task_id: String,
    attempt: u64,
    status: CriterionStatus,
    #[serde(serialize_with = "many")]
    criteria: Vec<CriterionVerification>,
    #[serde(serialize_with = "optional", skip_serializing_if = "Option::is_none")]
    source: Option<GoalVerificationSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artifact_digest: Option<String>,
    next_check_at: Option<i64>,
}
