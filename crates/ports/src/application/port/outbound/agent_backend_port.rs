use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::Deserialize;

use crate::domain::delegation::policy::DotRoute;
use crate::domain::delegation::usage::UsageChange;
use crate::domain::delegation::{
    BackendStatus, ChatSession, Delivery, DotChoices, DotSettings, Phase, Recovery,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Observation {
    pub delivery: Delivery,
    pub phase: Phase,
    pub reason: Option<String>,
    pub conversation_url: Option<String>,
    #[serde(default)]
    pub recovery_exhausted: bool,
    pub recovery: Option<Recovery>,
    pub resumes: Option<u32>,
    pub retry_at: Option<i64>,
    /// The ChatGPT tool approval card the page shows now (plan 37 B9). Only the chat driver reports it.
    pub approval: Option<ApprovalCard>,
    /// Optional for old page drivers and non-browser backends.
    pub page_activity: Option<PageActivity>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageActivity {
    pub observed_at: Option<i64>,
    pub progress_at: Option<i64>,
    pub room_match: bool,
    pub draft: Option<bool>,
}

/// A new card has a new id, even for the same tool.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct ApprovalCard {
    pub id: String,
    pub app: String,
    pub tool: Option<String>,
    pub details: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackendHealth {
    #[serde(flatten)]
    pub status: BackendStatus,
    pub retry_at: Option<i64>,
    /// 사람에게 보일 백엔드의 이름이다. `dot_room` 만 정책이 고른 dot 의 이름을 준다.
    #[serde(default)]
    pub name: Option<String>,
    /// `dot_room` 만 지금 정책의 고를 값을 준다 (plan 45 §5.4).
    #[serde(default)]
    pub dot_choices: Option<DotChoices>,
    /// `dot_room` 만 지금 정책의 경로 판을 준다 (plan 45 §5.2).
    #[serde(default)]
    pub dot_target_version: Option<String>,
}

pub(crate) struct Dispatch<'a> {
    pub attempt_id: &'a str,
    pub job_id: &'a str,
    pub instruction: &'a str,
    pub max_resumes: Option<u32>,
    pub chat_session: Option<(&'a ChatSession, &'a str)>,
    pub callback_token: &'a str,
    pub callback_workspace: &'a str,
    pub model: Option<&'a str>,
    pub profile: Option<TextDispatchProfile>,
    pub timeout: std::time::Duration,
    /// `dot_room` 시도가 제출 때 묶은 값이다 (plan 43 §5.4.1). 다른 백엔드는 없다.
    pub dot: Option<&'a DotRoute>,
    /// `dot_room` 시도의 봉투에 쓰는 모델과 effort 이다 (plan 45 §5.3). 없으면 `dot` 의 기본값이다.
    pub dot_settings: Option<&'a DotSettings>,
}

#[derive(Clone, Copy)]
pub(crate) struct TextDispatchProfile {
    pub developer_instructions: &'static str,
    pub accepts_reply: fn(&str) -> bool,
}

pub(crate) struct BackendCapabilities {
    /// Enforced tool and network isolation for untrusted inputs.
    pub defensive_isolation: bool,
}

pub(crate) trait AgentBackendPort: Send + Sync {
    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            defensive_isolation: false,
        }
    }
    fn health(&self) -> BoxFuture<'_, BackendHealth>;
    fn dispatch<'a>(&'a self, request: Dispatch<'a>) -> BoxFuture<'a, Result<Observation>>;
    fn observe<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<Observation>>;
    /// `observe` 에 제출 때 묶은 dot 값을 함께 넘긴다. `dot_room` 은 재시작 뒤 이 값으로 원래 dot 의 방을 읽는다.
    fn observe_bound<'a>(
        &'a self,
        attempt_id: &'a str,
        _dot: Option<&'a DotRoute>,
    ) -> BoxFuture<'a, Result<Observation>> {
        self.observe(attempt_id)
    }
    fn collect<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<String>>;
    fn stop<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<()>>;
    fn forget(&self, _attempt_id: &str) {}
    /// plan 43 §5.5: 받아들인 결과 바로 뒤에 그 시도의 계정 사용량 변화를 읽는다. `dot_room` 만 잰다.
    fn usage_change<'a>(&'a self, _attempt_id: &'a str) -> BoxFuture<'a, UsageChange> {
        Box::pin(async { UsageChange::Unknown })
    }
}
