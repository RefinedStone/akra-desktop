//! 다른 엔진의 작업자가 Codex 작업자와 같은 실행 정책, 증거 폴더 검사, stop 요청을 쓰게 한다.
use std::path::Path;

use anyhow::Result;

use super::connection::AppServerTurnInterruptSignal;
use super::protocol::SandboxModeValue;
use super::{
    CodexAppServerAdapter, PLANNING_WORKER_DEVELOPER_INSTRUCTIONS, PLANNING_WORKER_SERVICE_NAME,
    worker_evidence::WorkerEvidenceRoot,
};
use crate::domain::conversation_runtime_envelope::{
    ConversationRuntimeApprovalPolicy, ConversationRuntimeSandboxPolicy,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerExecutionPolicy {
    pub approval: ConversationRuntimeApprovalPolicy,
    pub sandbox: ConversationRuntimeSandboxPolicy,
}

/// 계획 작업자가 엔진과 관계없이 지키는 지침이다.
pub(crate) struct PlanningWorkerContract {
    pub service_name: &'static str,
    pub developer_instructions: &'static str,
    pub skill_path: String,
}

#[derive(Clone, Default)]
pub(crate) struct WorkerStopSignal(AppServerTurnInterruptSignal);

/// 만든 뒤에 온 stop 요청만 본다. 앞 턴을 향한 stop 이 새 턴을 멈추지 않는다.
pub(crate) struct WorkerStopWatch {
    signal: AppServerTurnInterruptSignal,
    observed_generation: u64,
}

impl WorkerStopSignal {
    pub(crate) fn watch(&self) -> WorkerStopWatch {
        WorkerStopWatch {
            signal: self.0.clone(),
            observed_generation: self.0.current_generation(),
        }
    }

    #[cfg(all(test, unix))]
    pub(crate) fn stop_all(&self) {
        self.0.request_stop_all_sessions();
    }

    #[cfg(all(test, unix))]
    pub(crate) fn stop_turn(&self, thread_id: &str, turn_id: &str) {
        self.0.request_turn_interrupt(thread_id, turn_id);
    }
}

impl WorkerStopWatch {
    pub(crate) fn requested(&self, thread_id: &str, turn_id: &str) -> bool {
        self.signal.requested_after(self.observed_generation)
            || self.signal.take_turn_interrupt(thread_id, turn_id)
    }
}

impl CodexAppServerAdapter {
    pub(crate) fn worker_execution_policy(&self) -> WorkerExecutionPolicy {
        WorkerExecutionPolicy {
            approval: self.execution_policy.approval_policy.runtime_policy(),
            sandbox: self.execution_policy.sandbox_mode.runtime_policy(),
        }
    }

    pub(crate) fn planning_worker_contract(&self) -> PlanningWorkerContract {
        PlanningWorkerContract {
            service_name: PLANNING_WORKER_SERVICE_NAME,
            developer_instructions: PLANNING_WORKER_DEVELOPER_INSTRUCTIONS,
            skill_path: self
                .planning_worker_skill_adapter
                .queue_mutation_skill_path(),
        }
    }

    pub(crate) fn worker_stop_signal(&self) -> WorkerStopSignal {
        WorkerStopSignal(self.turn_interrupt_signal.clone())
    }
}

/// workspace-write 작업자에게 쓰기를 더 허용할 수 있는 폴더는 host 가 만든 증거 폴더뿐이다.
pub(crate) fn verified_evidence_root(root: Option<&Path>) -> Result<Option<String>> {
    let root = WorkerEvidenceRoot::prepare(root, SandboxModeValue::WorkspaceWrite)?;
    root.map(|root| {
        root.verify()?;
        Ok(root.value().to_string())
    })
    .transpose()
}
