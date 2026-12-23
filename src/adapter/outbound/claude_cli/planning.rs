//! 숨은 계획 작업자의 턴을 Claude 로 실행한다. 계약과 지침은 Codex 계획 작업자와 같다.
use std::path::PathBuf;

use anyhow::{Context, Result};

use super::{ClaudeCliWorkerAdapter, Session, Turn};
use crate::adapter::outbound::app_server::{
    PlanningThreadLauncher, PlanningWorkerContract, WorkerExecutionPolicy, WorkerStopSignal,
};
use crate::application::port::conversation_stream::ConversationStreamSender;
use crate::application::port::planning_task_tool_contract::{
    PLANNING_TOOL_PARENT_THREAD_ID_ENV, PLANNING_TOOL_PARENT_TURN_ID_ENV,
};
use crate::domain::planning::PostTurnContinuationPermit;
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;

pub(crate) struct ClaudePlanningThreadLauncher {
    pub(super) worker: ClaudeCliWorkerAdapter,
    contract: PlanningWorkerContract,
}

impl ClaudePlanningThreadLauncher {
    /// 계획 작업자는 작업자 stop 요청이 아니라 `continuation_permit` 으로 멈춘다. Codex 와 같다.
    pub(crate) fn new(policy: WorkerExecutionPolicy, contract: PlanningWorkerContract) -> Self {
        Self {
            worker: ClaudeCliWorkerAdapter::new(policy, WorkerStopSignal::default()),
            contract,
        }
    }

    /// Claude 에는 skill 파일을 턴 입력으로 붙이는 방법이 없다. 내용을 프롬프트 앞에 넣는다.
    fn prompt_with_skill(&self, prompt: &str) -> Result<String> {
        let path = PathBuf::from(&self.contract.skill_path);
        let skill = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read the planning skill {}", path.display()))?;
        Ok(format!("{skill}\n\n{prompt}"))
    }
}

impl PlanningThreadLauncher for ClaudePlanningThreadLauncher {
    fn run_hidden_planning_thread(
        &self,
        workspace_directory: &str,
        prompt: &str,
        parent_thread_id: Option<&str>,
        parent_turn_id: Option<&str>,
        event_sender: ConversationStreamSender,
        continuation_permit: Option<PostTurnContinuationPermit>,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let environment = [
            (PLANNING_TOOL_PARENT_THREAD_ID_ENV, parent_thread_id),
            (PLANNING_TOOL_PARENT_TURN_ID_ENV, parent_turn_id),
        ]
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?.trim())))
        .filter(|(_, value)| !value.is_empty())
        .collect();
        self.worker.run(
            Turn {
                cwd: workspace_directory,
                evidence_root: None,
                prompt: &self.prompt_with_skill(prompt)?,
                service_name: self.contract.service_name,
                session: Session::Ephemeral {
                    developer_instructions: self.contract.developer_instructions,
                },
                environment,
                continuation_permit,
                approvals: None,
            },
            &event_sender,
            None,
        )
    }
}
