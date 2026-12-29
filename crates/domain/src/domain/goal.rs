//! Plan 40. The decision boundary has no clock, storage or provider dependency.
use crate::domain::delegation::{AccountMatch, Delivery, Phase as PagePhase, TunnelConnection};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deliverables: Vec<String>,
    pub acceptance_criteria: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicationSelection {
    pub epic_issue: Option<u64>,
    pub tasks: Vec<PublicationTask>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicationTask {
    pub task_id: String,
    pub issue_number: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Planning,
    Review,
    Queued,
    Running,
    Verify,
    Paused,
    Blocked,
    Uncertain,
    Stopping,
    Stopped,
    Done,
    Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Wait,
    Inspect,
    Hold(&'static str),
    Continue,
    Verify,
}

/// A live, non-secret admission observation. Ready does not grant send permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalReadiness {
    Ready,
    LoginRequired,
    AccountMismatch,
    AccountUnverified,
    DriverUnavailable,
    Manual,
    Challenge,
}

impl GoalReadiness {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Ready => "ChatGPT 계정 확인 완료",
            Self::LoginRequired => "ChatGPT 로그인이 필요합니다",
            Self::AccountMismatch => "원래 목표 실행 계정과 일치하지 않습니다",
            Self::AccountUnverified => "원래 목표 실행 계정을 확인할 수 없습니다",
            Self::DriverUnavailable => "ChatGPT 웹 실행기에 연결되지 않았습니다",
            Self::Manual => "ChatGPT 수동 창을 닫은 뒤 다시 시도하세요",
            Self::Challenge => "ChatGPT 브라우저 확인이 필요합니다",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Ready => "goal_ready",
            Self::LoginRequired => "goal_login_required",
            Self::AccountMismatch => "goal_account_mismatch",
            Self::AccountUnverified => "goal_account_unverified",
            Self::DriverUnavailable => "goal_driver_unavailable",
            Self::Manual => "goal_manual_window",
            Self::Challenge => "goal_auth_challenge",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Activity {
    pub available: bool,
    pub tool_receipt: ToolReceipt,
    pub terminal: bool,
    pub calls: u64,
    pub tool_at: Option<i64>,
    pub response_at: Option<i64>,
    pub pending: bool,
    pub running: bool,
    pub send_started_at: Option<i64>,
    pub progress_at: Option<i64>,
    pub observed_at: i64,
    pub marker_observed_at: Option<i64>,
    pub page_bound: bool,
    pub approval: bool,
    pub terminal_write_failed: bool,
    pub transport_lost_at: Option<i64>,
    pub identity_unconfirmed: bool,
    pub readiness_refusal: Option<GoalReadiness>,
    pub tunnel: Option<TunnelSignal>,
    pub account_match: AccountMatch,
    pub room_match: Option<bool>,
    pub draft: Option<bool>,
    pub retry_at: Option<i64>,
    pub phase: Option<PagePhase>,
    pub delivery: Option<Delivery>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TunnelSignal {
    pub observed_at: i64,
    pub connection: TunnelConnection,
}

/// Timing and availability of the local advisory receipt. No tool arguments,
/// transcript text, paths or session fingerprints cross this boundary.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ToolReceipt {
    pub state: ToolReceiptState,
    pub observed_at: Option<i64>,
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<ToolReceiptLimit>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToolReceiptLimit {
    LegacyReader,
    UnknownWriter,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToolReceiptState {
    #[default]
    Unobserved,
    NoToolHost,
    RemoteUnsupported,
    NotConfigured,
    UnboundTurn,
    Missing,
    Invalid,
    Expired,
    ChannelUnavailable,
    LocalAdvisory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Missing,
    NotSent,
    DriverMissing,
    StopUnknown,
    Conflict(GoalConflict),
    Live,
    Stopped,
    Failed,
    Complete { answer: String, exact: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalConflict {
    Account,
    Conversation,
    ToolHost,
    RecentTurn,
}

impl GoalConflict {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Account => "원래 목표 실행 계정 확인 필요 · 자동 전송 보류",
            Self::Conversation => "ChatGPT 대화방 불일치 · 자동 전송 보류",
            Self::ToolHost => "도구 호스트 변경 또는 연결 기록 없음 · 자동 전송 보류",
            Self::RecentTurn => "최근 요청 변경 · 자동 전송 보류",
        }
    }
}

impl std::fmt::Display for GoalConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for GoalConflict {}

#[derive(Clone, Debug)]
pub struct Room {
    pub target: Option<crate::domain::goal_orchestration::model::ExecutionTarget>,
    pub thread_id: String,
    pub host: String,
    pub cwd: String,
    pub remote: bool,
    pub last: Option<String>,
    pub busy: bool,
    pub backend: String,
}

#[derive(Clone, Debug)]
pub struct Sample {
    pub state: Outcome,
    pub activity: Activity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evidence {
    Pass,
    Fail(String),
    Pending,
    NeedsReview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CriterionSource {
    WorkspaceFile,
    HostVerification,
    GithubCheck,
    UserReview,
}

impl CriterionSource {
    /// The evidence a criterion needs before any explicit PR binding.
    pub fn for_criterion(text: &str) -> Self {
        if text.starts_with("file:")
            || text.starts_with("contains:")
            || text.starts_with(CHANGES_ONLY)
        {
            Self::WorkspaceFile
        } else if text.starts_with("host-check:") {
            Self::HostVerification
        } else if text.starts_with("ci-check:")
            || text.starts_with("pr-merge:")
            || text.starts_with("pr-review:")
        {
            Self::GithubCheck
        } else {
            Self::UserReview
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CriterionStatus {
    Passed,
    Failed,
    Pending,
    Unavailable,
}

impl From<&Evidence> for CriterionStatus {
    fn from(evidence: &Evidence) -> Self {
        match evidence {
            Evidence::Pass => Self::Passed,
            Evidence::Fail(_) => Self::Failed,
            Evidence::Pending => Self::Pending,
            Evidence::NeedsReview => Self::Unavailable,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CriterionVerification {
    pub index: usize,
    pub source: CriterionSource,
    pub status: CriterionStatus,
}

#[derive(Debug, PartialEq, Eq)]
pub struct VerificationEvidence {
    pub result: Evidence,
    pub criteria: Vec<CriterionVerification>,
    pub source: Option<GoalVerificationSource>,
    pub next_check_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalVerificationSource {
    pub tree: crate::domain::planning::evidence::TaskEvidenceTree,
    pub github_repository: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalVerificationRecord {
    /// Failed checks from this or earlier attempts remain until a machine pass repairs them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved_failures: Vec<usize>,
    pub plan_version: u64,
    pub task_id: String,
    pub attempt: u64,
    pub status: CriterionStatus,
    pub criteria: Vec<CriterionVerification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<GoalVerificationSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_digest: Option<String>,
    pub next_check_at: Option<i64>,
}
/// A retry alone does not repair a known machine failure. Kept outside the current
/// verification record because starting another attempt clears that record.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationFailures {
    pub plan_version: u64,
    pub task_id: String,
    pub criteria: Vec<usize>,
}

mod completion;
pub use completion::StepCompletion;
mod recovery;
pub use recovery::*;
mod continuation;
pub use continuation::*;
mod pull;
pub use pull::*;
mod autonomy;
mod changes;
pub use changes::*;
mod project;
pub use project::*;
mod queue;
pub use queue::*;
mod text;
pub use text::*;
