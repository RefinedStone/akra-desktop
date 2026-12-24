//! Durable delegation state and routing decisions.

pub mod policy;
pub mod usage;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const ISSUE_DRAFT_REVIEW_FEATURE: &str = "issue_draft_review";
pub const ISSUE_ASSESSMENT_FEATURE: &str = "issue_assessment";
pub const MAX_DELEGATION_DEPTH: u32 = 1;

/// What a ledger keeps instead of the account id.
pub fn account_fingerprint(account: &str) -> [u8; 32] {
    Sha256::digest(account.as_bytes()).into()
}

/// Authentication for a child submission. Never project the token into a job or log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationParentCallback {
    pub id: String,
    pub token: String,
}

impl std::fmt::Debug for DelegationParentCallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DelegationParentCallback")
            .field("id", &self.id)
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Dispatching,
    Running,
    Interrupted,
    AwaitingHuman,
    Succeeded,
    Failed,
    Cancelled,
    Expired,
}

impl State {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Expired
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    NotSent,
    Sending,
    Accepted,
    Observed,
    Uncertain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Working,
    Complete,
    Stopped,
    Failed,
    Disconnected,
    Blocked,
    Unreachable,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Delegation {
    pub id: String,
    pub caller: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub depth: u32,
    pub state: State,
    pub delivery: Delivery,
    pub phase: Phase,
    pub reason: Option<String>,
    pub conversation_url: Option<String>,
    pub outcome_unknown: bool,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<Attempt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallbacks: Vec<Fallback>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_progress_at: Option<i64>,
    #[serde(default)]
    pub session: ChatSession,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_backend: Option<String>,
    #[serde(default)]
    pub can_cancel: bool,
    #[serde(default)]
    pub can_retry: bool,
    /// 위임에 보낸 Codex 대화의 thread id 이다 (plan 43 §13). Desktop 이 그 대화 끝에 위임을 보인다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_thread_id: Option<String>,
    /// `dot_room` 이 받아들인 결과 뒤에 잰 계정 사용량 변화이다 (plan 43 §5.5). 재지 않았으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dot_usage: Option<DotUsage>,
    /// 봉투에 쓰는 dot subagent 의 모델과 effort 이다 (plan 45 §5.4). `dot_room` 위임에만 있다. 접수 때 기본값을 채운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dot_settings: Option<DotSettings>,
    /// 보낸 글의 앞 200 자이다 (plan 45 §5.4). 한 대화의 일 여럿을 글로 구별한다. 전체 글은 장부에만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_preview: Option<String>,
    /// 접수 때 정한 백엔드 종류이다 (plan 45 §5.4). 시도가 생기기 전 (줄의 일) 에도 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_backend: Option<String>,
    /// 보낸 쪽이다 (plan 45 §5.7). 보낸 쪽이 스스로 밝힌 값이므로 화면 표시에만 쓴다. 권한 판단에 쓰지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<DelegationOrigin>,
}

/// 위임을 보낸 쪽이다 (plan 45 §5.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DelegationOrigin {
    /// 사람이 Desktop 에서 보냈다.
    Human,
    /// Akra 가 실행한 Codex 턴이 `akra` CLI 로 보냈다.
    AgentTurn,
}

/// 위임 목록의 거르기이다 (plan 45 §5.4). 빈 칸은 거르지 않는다. 장부가 먼저 거르고 새것부터 100 건을 준다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DelegationListFilter {
    pub source_thread_id: Option<String>,
    pub backend: Option<String>,
    /// 앞 페이지의 마지막 일의 id 이다. 그 일보다 먼저 장부에 들어온 일만 준다. 시각이 아니라 장부의 순서로 자르므로
    /// 같은 시각의 일이나 시계가 뒤로 간 일도 빠지거나 겹치지 않는다.
    pub before_id: Option<String>,
}

pub const INSTRUCTION_PREVIEW_CHARS: usize = 200;

pub fn instruction_preview(instruction: &str) -> String {
    instruction
        .chars()
        .take(INSTRUCTION_PREVIEW_CHARS)
        .collect()
}

/// dot subagent 에 요청하는 모델과 effort 이다 (plan 45 §5.2). 접수 요청에서는 빈 칸이 정책의 기본값이다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DotSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// 사용자 정책이 허락한 dot subagent 의 모델과 effort 이다 (plan 45 §5.4). 목록은 기본값을 담는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DotChoices {
    pub models: Vec<String>,
    pub efforts: Vec<String>,
    pub default_model: String,
    pub default_effort: String,
}

/// 계정 사용량 변화 신호이다 (plan 43 §5.5). 같은 계정, 버킷, 창일 때만 숫자이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DotUsage {
    /// 퍼센트 포인트이다. 잴 수 없었으면 null 이다.
    pub points: Option<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChatSession {
    #[default]
    New,
    Continue {
        chat_url: String,
    },
}

impl ChatSession {
    pub fn selected_url(&self) -> Option<&str> {
        match self {
            Self::New => None,
            Self::Continue { chat_url } => Some(chat_url),
        }
    }

    pub fn valid(&self) -> bool {
        self.selected_url().is_none_or(|url| {
            url.strip_prefix("https://chatgpt.com/c/")
                .is_some_and(|id| {
                    id.len() == 36
                        && id.bytes().enumerate().all(|(index, byte)| {
                            if matches!(index, 8 | 13 | 18 | 23) {
                                byte == b'-'
                            } else {
                                byte.is_ascii_hexdigit()
                            }
                        })
                })
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MyTurn {
    pub id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Unavailable,
    Quota,
    Transient,
    Interrupted,
    NeedsHuman,
    Rejected,
    ResultInvalid,
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    #[default]
    ReadOnly,
    Idempotent,
    SideEffecting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSource {
    Browser,
    Stream,
    Callback,
    Coordinator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Evidence {
    pub source: EvidenceSource,
    pub at: i64,
    pub delivery: Delivery,
    pub phase: Phase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Attempt {
    pub id: String,
    pub backend: String,
    pub backend_kind: String,
    pub model: Option<String>,
    pub delivery: Delivery,
    pub phase: Phase,
    pub reason: Option<EndReason>,
    pub retry_at: Option<i64>,
    pub observations: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Recovery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumes: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Recovery {
    None,
    InProgress,
    Exhausted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Fallback {
    pub from: String,
    pub reason: EndReason,
    pub to: String,
    pub at: i64,
}

impl Attempt {
    pub fn record(&mut self, evidence: Evidence) {
        self.delivery = evidence.delivery;
        self.phase = evidence.phase;
        self.observations.push(evidence);
        if self.observations.len() > 16 {
            self.observations.remove(0);
        }
    }
}

pub fn can_fall_back(
    effect: Effect,
    delivery: Delivery,
    recovery_exhausted: bool,
    previous_stopped: bool,
) -> bool {
    match delivery {
        Delivery::NotSent => true,
        Delivery::Sending | Delivery::Uncertain => false,
        Delivery::Accepted | Delivery::Observed => match effect {
            Effect::ReadOnly => recovery_exhausted,
            Effect::Idempotent => recovery_exhausted && previous_stopped,
            Effect::SideEffecting => false,
        },
    }
}

pub fn select_backend<T>(
    choices: impl IntoIterator<Item = (T, bool, Option<i64>)>,
    now: i64,
) -> Option<T> {
    choices
        .into_iter()
        .find_map(|(backend, ready, closed_until)| {
            (ready && closed_until.is_none_or(|until| now >= until)).then_some(backend)
        })
}

#[derive(Debug, PartialEq, Eq)]
pub enum NextAction {
    Expire,
    Stop,
    Select,
    Observe,
    None,
}

pub fn next_action(job: &Delegation, stop_pending: bool, now: i64) -> NextAction {
    if stop_pending {
        NextAction::Stop
    } else if job.state.terminal() {
        NextAction::None
    } else if now >= job.effective_deadline() {
        NextAction::Expire
    } else if job.state == State::Queued && !job.outcome_unknown {
        NextAction::Select
    } else {
        NextAction::Observe
    }
}

impl Delegation {
    pub fn effective_deadline(&self) -> i64 {
        self.deadline
            .unwrap_or_else(|| self.created_at.saturating_add(policy::DEFAULT_DEADLINE_MS))
    }
    pub fn apply_observation(&mut self, delivery: Delivery, phase: Phase) {
        if delivery == Delivery::NotSent && phase == Phase::Unknown {
            return;
        }
        self.delivery = match (self.delivery, delivery) {
            (Delivery::Observed, Delivery::Accepted | Delivery::Sending | Delivery::NotSent) => {
                Delivery::Observed
            }
            (Delivery::Uncertain | Delivery::Accepted, Delivery::Sending | Delivery::NotSent) => {
                self.delivery
            }
            _ => delivery,
        };
        self.phase = phase;
        self.outcome_unknown = self.delivery == Delivery::Uncertain;
        self.state = match phase {
            Phase::Blocked => State::AwaitingHuman,
            Phase::Stopped | Phase::Failed if !self.outcome_unknown => State::Failed,
            Phase::Disconnected | Phase::Unreachable => State::Interrupted,
            Phase::Working | Phase::Complete
                if matches!(self.delivery, Delivery::Accepted | Delivery::Observed) =>
            {
                State::Running
            }
            _ if self.outcome_unknown => State::AwaitingHuman,
            _ => State::Dispatching,
        };
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BackendStatus {
    pub state: BackendState,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChatBackendStatus {
    #[serde(flatten)]
    pub status: BackendStatus,
    #[serde(default, alias = "accountMatch")]
    pub account_match: AccountMatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tunnel: Option<TunnelStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit: Option<Circuit>,
}

impl ChatBackendStatus {
    pub fn unavailable(reason: &str) -> Self {
        Self {
            status: BackendStatus {
                state: BackendState::Unavailable,
                reason: Some(reason.into()),
            },
            account_match: AccountMatch::Unknown,
            tunnel: None,
            circuit: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountMatch {
    #[default]
    Unknown,
    Match,
    Mismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Circuit {
    Open,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TunnelStatus {
    pub host: bool,
    pub manual: Option<bool>,
    pub readiness: Option<TunnelReadiness>,
    pub install: Option<TunnelInstall>,
    pub connection: Option<TunnelConnection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TunnelReadiness {
    Unknown,
    Ready,
    LoginRequired,
    Challenge,
    Unreachable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TunnelInstall {
    Ready,
    Missing,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TunnelConnection {
    Connected,
    Offline,
    Unknown,
}

/// `dot_room` 백엔드의 지금 상태이다 (plan 43 §13 의 dot 줄). dots 클라우드가 꺼졌으면 답에 없다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DotBackendStatus {
    #[serde(flatten)]
    pub status: BackendStatus,
    /// 정책이 고른 dot 의 이름이다. 읽지 못했으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit: Option<Circuit>,
    /// 보낼 때 고를 수 있는 값이다 (plan 45 §5.4). 정책이 꺼졌으면 없다. 옛 Gateway 도 주지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<DotChoices>,
    /// 지금 정책이 정하는 dot 경로의 판이다 (plan 45 §5.2). 뜻 없는 값이다. 보낼 때 `expected_dot_target` 으로 돌려준다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodexBackendStatus {
    #[serde(flatten)]
    pub status: BackendStatus,
    pub local_reads: bool,
    pub verified_text_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit: Option<Circuit>,
}

impl CodexBackendStatus {
    pub fn from_status(status: BackendStatus, verified_text_only: bool) -> Self {
        Self {
            status,
            local_reads: true,
            verified_text_only,
            circuit: None,
        }
    }

    pub fn gateway_unavailable() -> Self {
        Self::from_status(
            BackendStatus {
                state: BackendState::Unavailable,
                reason: Some("gateway_unavailable".into()),
            },
            false,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackendState {
    Ready,
    Unavailable,
}
