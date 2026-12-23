use std::sync::Arc;

use anyhow::Result;

use super::app_server::{CodexAppServerAdapter, PlanningThreadLauncher};
use super::claude_cli::ClaudePlanningThreadLauncher;
use crate::application::port::conversation_stream::ConversationStreamSender;
use crate::application::port::outbound::parallel_agent_worker_port::{
    ParallelAgentWorkerPort, ParallelAgentWorkerResumeRequest,
    ParallelAgentWorkerStartAuthorization, ParallelAgentWorkerStreamRequest,
};
use crate::domain::parallel_agent_profile::ParallelAgentEngine;
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;

/// 계획 작업자의 엔진은 사용자의 환경에서만 고른다. 저장소의 파일은 실행할 프로세스를 바꾸지 못한다.
const PLANNING_WORKER_ENGINE_ENV_VAR: &str = "AKRA_PLANNING_WORKER_ENGINE";

pub(crate) fn planning_thread_launcher(
    codex: &Arc<CodexAppServerAdapter>,
) -> Arc<dyn PlanningThreadLauncher> {
    let value = std::env::var(PLANNING_WORKER_ENGINE_ENV_VAR).ok();
    match planning_worker_engine(value.as_deref()) {
        ParallelAgentEngine::Codex => codex.clone(),
        ParallelAgentEngine::Claude => Arc::new(ClaudePlanningThreadLauncher::new(
            codex.worker_execution_policy(),
            codex.planning_worker_contract(),
        )),
    }
}

fn planning_worker_engine(value: Option<&str>) -> ParallelAgentEngine {
    match value.map(str::trim) {
        None | Some("" | "codex") => ParallelAgentEngine::Codex,
        Some("claude") => ParallelAgentEngine::Claude,
        Some(_) => {
            let warning = format!(
                "{PLANNING_WORKER_ENGINE_ENV_VAR} must be codex or claude; planning workers use codex"
            );
            eprintln!("warning: {warning}");
            tracing::warn!(warning = %warning, "invalid planning worker engine");
            ParallelAgentEngine::Codex
        }
    }
}

/// 새 thread 는 프로필의 엔진으로, 이미 있는 thread 는 그 thread 를 만든 엔진으로 보낸다.
pub(crate) struct ParallelWorkerEngineAdapter {
    codex: Arc<dyn ParallelAgentWorkerPort>,
    claude: Arc<dyn ParallelAgentWorkerPort>,
}

impl ParallelWorkerEngineAdapter {
    pub(crate) fn new(
        codex: Arc<dyn ParallelAgentWorkerPort>,
        claude: Arc<dyn ParallelAgentWorkerPort>,
    ) -> Self {
        Self { codex, claude }
    }

    fn worker(&self, engine: ParallelAgentEngine) -> &dyn ParallelAgentWorkerPort {
        match engine {
            ParallelAgentEngine::Codex => self.codex.as_ref(),
            ParallelAgentEngine::Claude => self.claude.as_ref(),
        }
    }
}

impl ParallelAgentWorkerPort for ParallelWorkerEngineAdapter {
    fn run_authorized_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: ConversationStreamSender,
        start_authorization: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> Result<ConversationTurnTerminalReceipt> {
        self.worker(request.engine)
            .run_authorized_isolated_new_thread_stream(request, event_sender, start_authorization)
    }

    fn run_isolated_resumed_thread_stream(
        &self,
        request: ParallelAgentWorkerResumeRequest<'_>,
        event_sender: ConversationStreamSender,
        start_authorization: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> Result<ConversationTurnTerminalReceipt> {
        self.worker(ParallelAgentEngine::of_thread(request.thread_id))
            .run_isolated_resumed_thread_stream(request, event_sender, start_authorization)
    }

    fn archive_completed_isolated_thread(&self, cwd: &str, thread_id: &str) -> Result<()> {
        self.worker(ParallelAgentEngine::of_thread(thread_id))
            .archive_completed_isolated_thread(cwd, thread_id)
    }

    fn run_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        self.worker(request.engine)
            .run_isolated_new_thread_stream(request, event_sender)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::application::port::conversation_stream::conversation_stream_channel;
    use crate::domain::parallel_agent_profile::claude_thread_id;

    #[derive(Default)]
    struct RecordingWorker(Mutex<Vec<&'static str>>);

    impl ParallelAgentWorkerPort for RecordingWorker {
        fn run_isolated_new_thread_stream(
            &self,
            _request: ParallelAgentWorkerStreamRequest<'_>,
            _event_sender: ConversationStreamSender,
        ) -> Result<ConversationTurnTerminalReceipt> {
            self.0.lock().unwrap().push("new");
            anyhow::bail!("recorded")
        }

        fn run_isolated_resumed_thread_stream(
            &self,
            _request: ParallelAgentWorkerResumeRequest<'_>,
            _event_sender: ConversationStreamSender,
            _start_authorization: &dyn ParallelAgentWorkerStartAuthorization,
        ) -> Result<ConversationTurnTerminalReceipt> {
            self.0.lock().unwrap().push("resume");
            anyhow::bail!("recorded")
        }

        fn archive_completed_isolated_thread(&self, _cwd: &str, _thread_id: &str) -> Result<()> {
            self.0.lock().unwrap().push("archive");
            Ok(())
        }
    }

    #[test]
    fn a_new_thread_uses_the_profile_engine_and_an_existing_thread_keeps_its_own() {
        let codex = Arc::new(RecordingWorker::default());
        let claude = Arc::new(RecordingWorker::default());
        let adapter = ParallelWorkerEngineAdapter::new(codex.clone(), claude.clone());
        let allow = || Ok(());
        let run = |engine, thread_id: &str| {
            let _ = adapter.run_authorized_isolated_new_thread_stream(
                ParallelAgentWorkerStreamRequest {
                    engine,
                    cwd: "/tmp",
                    evidence_incoming_root: None,
                    prompt: "run",
                    developer_instructions: "",
                    service_name: "test",
                },
                conversation_stream_channel().0,
                &allow,
            );
            let _ = adapter.run_isolated_resumed_thread_stream(
                ParallelAgentWorkerResumeRequest {
                    cwd: "/tmp",
                    evidence_incoming_root: None,
                    thread_id,
                    prompt: "answer",
                    developer_instructions: "",
                    service_name: "test",
                },
                conversation_stream_channel().0,
                &allow,
            );
            adapter
                .archive_completed_isolated_thread("/tmp", thread_id)
                .unwrap();
        };

        run(ParallelAgentEngine::Codex, "019a-codex");
        assert_eq!(*codex.0.lock().unwrap(), ["new", "resume", "archive"]);
        assert!(claude.0.lock().unwrap().is_empty());

        run(ParallelAgentEngine::Claude, &claude_thread_id("session"));
        assert_eq!(*claude.0.lock().unwrap(), ["new", "resume", "archive"]);
        assert_eq!(codex.0.lock().unwrap().len(), 3);
    }

    #[test]
    fn planning_uses_claude_only_when_the_operator_names_it() {
        for value in [None, Some(""), Some("codex"), Some("gpt")] {
            assert_eq!(planning_worker_engine(value), ParallelAgentEngine::Codex);
        }
        assert_eq!(
            planning_worker_engine(Some(" claude ")),
            ParallelAgentEngine::Claude
        );
    }
}
