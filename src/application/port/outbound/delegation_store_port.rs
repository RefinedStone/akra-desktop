use anyhow::Result;

use crate::domain::delegation::policy::Route;
use crate::domain::delegation::usage::UsageChange;
use crate::domain::delegation::{ChatSession, Delegation, DelegationParentCallback, MyTurn};

#[derive(Default)]
pub(crate) struct SubmissionContext<'a> {
    pub account_digest: Option<&'a [u8]>,
    pub task_id: Option<&'a str>,
    pub parent_callback: Option<&'a DelegationParentCallback>,
    /// 위임에 보낸 Codex 대화이다 (plan 43 §13).
    pub source_thread_id: Option<&'a str>,
    /// 이 종류의 백엔드에만 보낸다 (예: Desktop 의 "dot 에 맡기기"). 경로에 없으면 제출을 거절한다.
    pub backend_kind: Option<&'a str>,
}

pub(crate) struct DelegationUsageProjection {
    pub delegations: Vec<Delegation>,
    pub unlinked: u64,
    pub truncated: bool,
}

pub(crate) struct Job {
    pub view: Delegation,
    pub instruction: String,
    pub stop_pending: bool,
    pub route: Route,
    pub account_digest: Option<Vec<u8>>,
}

pub(crate) trait DelegationStorePort: Send + Sync {
    #[cfg(test)]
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
    fn list(&self) -> Result<Vec<Delegation>>;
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
    fn take_stop(&self, id: &str) -> Result<bool>;
    fn circuit_until(&self, backend: &str) -> Result<Option<i64>>;
    /// 종류가 `kind` 인 시도 가운데 `since` 뒤에 고른(보내기를 허락한) 것을 센다.
    fn backend_started_since(&self, kind: &str, since: i64) -> Result<u32>;
    /// plan 43 §5.5: dot 시도 하나의 계정 사용량 변화를 적는다. 숫자로 적은 마지막 두 시도가 모두 상한을 넘으면
    /// 그 백엔드의 회로를 연다. 연 회로가 끝나는 시각을 돌려준다.
    fn record_dot_usage(
        &self,
        id: &str,
        backend: &str,
        change: UsageChange,
        at: i64,
    ) -> Result<Option<i64>>;
    /// 사용량 상한으로 연 마지막 `dot_room` 회로가 끝나는 시각이다. 연 적이 없으면 없다.
    fn dot_usage_hold_until(&self) -> Result<Option<i64>>;
    fn issue_callback_capability(&self, id: &str) -> Result<Option<String>>;
    fn checkpoint(&self, id: &str, token: &str, message: &str) -> Result<Option<Delegation>>;
    fn report(&self, id: &str, token: &str, result: &str) -> Result<Option<Delegation>>;
    fn retry(&self, id: &str, key: &str) -> Result<Option<Delegation>>;
}
