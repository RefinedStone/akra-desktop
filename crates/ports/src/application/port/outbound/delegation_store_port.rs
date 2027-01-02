use anyhow::Result;

use crate::domain::delegation::policy::Route;
use crate::domain::delegation::usage::UsageChange;
use crate::domain::delegation::{
    ChatSession, Delegation, DelegationListFilter, DelegationOrigin, DelegationParentCallback,
    DotSettings, MyTurn,
};

#[derive(Default)]
pub struct SubmissionContext<'a> {
    pub account_digest: Option<&'a [u8]>,
    pub task_id: Option<&'a str>,
    pub parent_callback: Option<&'a DelegationParentCallback>,
    /// 위임에 보낸 Codex 대화이다 (plan 43 §13).
    pub source_thread_id: Option<&'a str>,
    /// 이 종류의 백엔드에만 보낸다 (예: Desktop 의 "dot 에 맡기기"). 경로에 없으면 제출을 거절한다.
    pub backend_kind: Option<&'a str>,
    /// dot subagent 의 모델과 effort 이다 (plan 45 §5.2). `backend_kind` 가 `dot_room` 일 때만 받는다.
    pub dot_settings: Option<&'a DotSettings>,
    /// 사람이 본 dot 경로의 판이다 (plan 45 §5.2). 접수 때의 경로와 다르면 장부에 넣지 않고 거절한다.
    pub expected_dot_target: Option<&'a str>,
    /// 보낸 쪽이다 (plan 45 §5.7). 표시에만 쓴다.
    pub origin: Option<DelegationOrigin>,
}

/// 보내기 전의 일만 취소한 결과이다 (plan 45 §5.5).
pub enum UnsentCancel {
    Cancelled(Delegation),
    /// 보내기가 먼저 시작되었다. 지금의 위임 값이다.
    AlreadySent(Delegation),
}

pub struct DelegationUsageProjection {
    pub delegations: Vec<Delegation>,
    pub unlinked: u64,
    pub truncated: bool,
}

pub struct Job {
    pub view: Delegation,
    pub instruction: String,
    pub stop_pending: bool,
    pub route: Route,
    pub account_digest: Option<Vec<u8>>,
}

pub trait DelegationStorePort: Send + Sync {
    #[cfg(any(test, feature = "test-support"))]
    fn submit(&self, key: &str, instruction: &str, caller: &str) -> Result<Delegation> {
        self.submit_with_route(key, instruction, caller, Ok(Route::default()))
    }
    fn submit_with_route(
        &self,
        key: &str,
        instruction: &str,
        caller: &str,
        route: Result<Route>,
    ) -> Result<Delegation> {
        self.submit_session(key, instruction, caller, route, ChatSession::New, None)
    }
    fn submit_session(
        &self,
        key: &str,
        instruction: &str,
        caller: &str,
        route: Result<Route>,
        session: ChatSession,
        account_digest: Option<&[u8]>,
    ) -> Result<Delegation> {
        self.submit_task_session(
            key,
            instruction,
            caller,
            route,
            session,
            SubmissionContext {
                account_digest,
                ..SubmissionContext::default()
            },
        )
    }
    fn submit_task_session(
        &self,
        key: &str,
        instruction: &str,
        caller: &str,
        route: Result<Route>,
        session: ChatSession,
        context: SubmissionContext<'_>,
    ) -> Result<Delegation>;
    fn task_usage(&self, task_id: &str) -> Result<DelegationUsageProjection>;
    fn find(&self, id: &str) -> Result<Option<Delegation>>;
    fn result(&self, id: &str) -> Result<Option<String>>;
    #[cfg(any(test, feature = "test-support"))]
    fn list(&self) -> Result<Vec<Delegation>> {
        self.list_filtered(&DelegationListFilter::default())
    }
    fn list_filtered(&self, filter: &DelegationListFilter) -> Result<Vec<Delegation>>;
    /// 장부의 기록 판이다 (plan 45 §5.7). 위임이 생기거나 상태가 바뀌면 커진다. 장부가 없으면 0 이다.
    fn revision(&self) -> Result<i64>;
    fn detail(&self, id: &str) -> Result<Option<Delegation>>;
    fn my_turn(&self) -> Result<Vec<MyTurn>>;
    fn active(&self) -> Result<Vec<Job>>;
    fn update(
        &self,
        old: &Delegation,
        next: &mut Delegation,
        result: Option<&str>,
        stop_pending: bool,
    ) -> Result<bool>;
    fn cancel(&self, id: &str) -> Result<Option<Delegation>>;
    fn cancel_unsent(&self, id: &str) -> Result<Option<UnsentCancel>>;
    fn take_stop(&self, id: &str) -> Result<bool>;
    fn circuit_until(&self, backend: &str) -> Result<Option<i64>>;
    /// 이 backend 의 자리를 쓰는 작업 수이다. `update` 가 보내기를 정할 때 세는 것과 같다.
    fn running(&self, backend: &str, kind: &str) -> Result<u32>;
    /// plan 43 §5.5: dot 시도 하나의 계정 사용량 변화를 적는다. 보여 주기만 한다: 다음 작업을 막지 않는다.
    fn record_dot_usage(&self, id: &str, backend: &str, change: UsageChange, at: i64)
    -> Result<()>;
    fn issue_callback_capability(&self, id: &str) -> Result<Option<String>>;
    fn checkpoint(&self, id: &str, token: &str, message: &str) -> Result<Option<Delegation>>;
    fn report(&self, id: &str, token: &str, result: &str) -> Result<Option<Delegation>>;
    fn retry(&self, id: &str, key: &str) -> Result<Option<Delegation>>;
}
