// isolated worker thread 시작은 app-server I/O, 현재 repo의 worktree 상태, Codex session
// bootstrap에 닿는 outbound 작업이다. 실패는 정책 오류가 아니라 실행 환경의 정상적인 결과일 수
// 있으므로 port는 `anyhow::Result`로 adapter 실패를 그대로 올린다.
use anyhow::Result;
use std::path::Path;

// parallel worker도 일반 conversation stream과 같은 `ConversationStreamEvent` 계약을 쓴다.
// 이 공유 vocabulary 덕분에 dispatch worker는 worker 전용 protocol을 새로 만들지 않고도
// final assistant text, completion, failure, tool activity를 기존 reducer 관점으로 관찰할 수 있다.
use crate::application::port::conversation_stream::ConversationStreamSender;
use crate::domain::parallel_agent_profile::ParallelAgentEngine;
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;

#[derive(Debug, Clone, PartialEq, Eq)]
// `ParallelAgentWorkerStreamRequest`는 application layer가 확정한 sub-session prompt 경계이다.
// adapter는 thread metadata와 turn prompt를 재조립하지 않고 app-server protocol로만 매핑한다.
pub struct ParallelAgentWorkerStreamRequest<'a> {
    pub engine: ParallelAgentEngine,
    pub cwd: &'a str,
    /// Optional host-prepared generation root; never a caller-selected arbitrary directory.
    pub evidence_incoming_root: Option<&'a Path>,
    pub prompt: &'a str,
    pub developer_instructions: &'a str,
    pub service_name: &'a str,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ParallelAgentWorkerResumeRequest<'a> {
    pub cwd: &'a str,
    pub evidence_incoming_root: Option<&'a Path>,
    pub thread_id: &'a str,
    pub prompt: &'a str,
    /// For an engine whose session does not keep the instructions of its first turn.
    pub developer_instructions: &'a str,
    pub service_name: &'a str,
}

impl std::fmt::Debug for ParallelAgentWorkerResumeRequest<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ParallelAgentWorkerResumeRequest")
            .field("thread_id", &self.thread_id)
            .finish_non_exhaustive()
    }
}

/// A Build selection is distinct from an ordinary worker's inherited settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImplementationModelSelection {
    Unmanaged,
    Auto,
    Manual(crate::domain::akra_work::engine::ModelChoice),
}

/// The model selection was not dispatchable; no model turn was requested.
#[derive(Debug)]
pub struct WorkerStartDeferred;
impl std::fmt::Display for WorkerStartDeferred {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("worker start deferred: implementation settings unavailable or changed")
    }
}
impl std::error::Error for WorkerStartDeferred {}

/// Revalidate the application-owned claim after reattachment and immediately before turn/start.
pub trait ParallelAgentWorkerStartAuthorization: Send + Sync {
    /// Resolve at each turn, including reattachment.
    fn implementation_model(&self) -> Result<ImplementationModelSelection> {
        Ok(ImplementationModelSelection::Unmanaged)
    }

    fn validate_implementation_model(&self, expected: &ImplementationModelSelection) -> Result<()> {
        if self.implementation_model()? != *expected {
            return Err(WorkerStartDeferred.into());
        }
        Ok(())
    }

    fn acquire_for_implementation_model(
        &self,
        expected: &ImplementationModelSelection,
    ) -> Result<Box<dyn crate::application::port::agent_action::AgentActionGuard>> {
        let guard = self.acquire()?;
        self.validate_implementation_model(expected)?;
        Ok(guard)
    }

    fn validate(&self) -> Result<()>;
    fn acquire(&self) -> Result<Box<dyn crate::application::port::agent_action::AgentActionGuard>> {
        self.validate()?;
        Ok(Box::new(()))
    }
}

impl<F> ParallelAgentWorkerStartAuthorization for F
where
    F: Fn() -> Result<()> + Send + Sync,
{
    fn validate(&self) -> Result<()> {
        self()
    }
}

// `ParallelAgentWorkerPort`는 parallel mode가 leased worktree에서 isolated Codex session을
// 시작하기 위해 outbound app-server adapter에 요구하는 최소 계약이다. 일반
// `InteractiveTurnRuntimePort`와 달리 기존 user thread에 붙지 않고, distributor가 slot에 배정한
// 단일 작업을 새 thread로 분리해 실행한다.
//
// 이 port가 별도 trait인 이유는 parallel dispatch가 main conversation UI와 다른 lifecycle을 갖기
// 때문이다. dispatch worker는 stream을 수집해 slot result로 환원하고, PR/merge/delivery는 상위
// distributor가 나중에 담당한다. port를 분리하면 adapter는 같은 app-server transport를 쓰더라도
// "사용자 대화 turn"과 "고립된 작업자 실행"의 계약을 혼동하지 않는다.
pub trait ParallelAgentWorkerPort: Send + Sync {
    /// Production adapters acquire inside the actual turn/start boundary. The compatibility
    /// adapter retains admission through its entire call and never retries without the guard.
    fn run_authorized_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: ConversationStreamSender,
        start_authorization: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let guard = start_authorization.acquire()?;
        guard.validate()?;
        self.run_isolated_new_thread_stream(request, event_sender)
    }

    /// Read/resume the exact existing thread and start one answer turn. No thread/start fallback.
    fn run_isolated_resumed_thread_stream(
        &self,
        _request: ParallelAgentWorkerResumeRequest<'_>,
        _event_sender: ConversationStreamSender,
        _start_authorization: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> Result<ConversationTurnTerminalReceipt> {
        anyhow::bail!("isolated worker continuation is unavailable")
    }

    /// Called only after the application has ruled out AwaitingUser and committed completion.
    fn archive_completed_isolated_thread(&self, _cwd: &str, _thread_id: &str) -> Result<()> {
        Ok(())
    }

    // leased worktree directory에서 isolated new thread를 시작하고 app-server가 확정한
    // terminal receipt를 반환한다. `Ok`는 transport 성공이며, caller는 receipt의 outcome과
    // stream에 투영된 terminal event가 일치하는지를 다시 검증해야 한다.
    fn run_isolated_new_thread_stream(
        &self,
        // slot worktree, turn prompt, thread metadata를 담은 실행 요청이다.
        request: ParallelAgentWorkerStreamRequest<'_>,
        // dispatch worker가 소유한 stream receiver와 짝을 이루는 sender이다. outbound adapter는
        // thread prepared, message completed, tool activity, terminal completion 같은 app-server
        // event를 이 통로로 전달하고, dispatch worker는 그 흐름을 slot 상태로 축약한다.
        event_sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt>;
}

#[derive(Debug, Default)]
// `NoopParallelAgentWorkerPort`는 테스트 fixture나 parallel worker capability가 비활성인 구성에서
// 쓰는 fallback이다. stream을 시작하지 않으며 terminal 완료를 꾸며내지 않는다.
pub struct NoopParallelAgentWorkerPort;

impl ParallelAgentWorkerPort for NoopParallelAgentWorkerPort {
    // noop 구현은 실제 isolated worker를 만들지 않는다. 인자를 모두 underscore로 받아 "계약은
    // 만족하지만 사용하지 않는다"는 의도를 Rust 경고 없이 표현한다.
    fn run_isolated_new_thread_stream(
        &self,
        // noop에서는 실행 요청을 사용하지 않는다.
        _request: ParallelAgentWorkerStreamRequest<'_>,
        // noop은 stream events를 보내지 않으므로 sender도 사용하지 않는다.
        _event_sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        anyhow::bail!("parallel agent worker capability is unavailable")
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NoopParallelAgentWorkerPort, ParallelAgentWorkerPort, ParallelAgentWorkerStreamRequest,
    };
    use crate::application::port::conversation_stream::conversation_stream_channel;

    #[test]
    fn noop_worker_does_not_invent_a_completed_terminal_receipt() {
        let (event_sender, _event_receiver) = conversation_stream_channel();

        let error = NoopParallelAgentWorkerPort
            .run_isolated_new_thread_stream(
                ParallelAgentWorkerStreamRequest {
                    engine: Default::default(),
                    cwd: "/tmp/workspace",
                    evidence_incoming_root: None,
                    prompt: "run",
                    developer_instructions: "",
                    service_name: "test",
                },
                event_sender,
            )
            .expect_err("disabled worker capability must fail closed");

        assert!(error.to_string().contains("capability is unavailable"));
    }
}
