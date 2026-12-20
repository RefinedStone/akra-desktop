//! Inbound client contract for the framework-free Core runtime.

use std::time::Instant;

#[cfg(test)]
use crate::core::app::AppSnapshot;
use crate::core::app::{CoreDispatchOutcome, CoreInput};
use crate::domain::parallel_mode::ParallelModeSupervisorSnapshot;

/// Gateway protocol fixture; production has no terminal client.
#[cfg(test)]
pub(crate) trait NativeClientPort: Send {
    #[must_use = "dispatch outcomes carry projection events that the inbound adapter must apply"]
    fn dispatch_client_event(&mut self, event: NativeClientEvent) -> NativeClientDispatchOutcome;
    fn run_host_cycle(
        &mut self,
        now: Instant,
        wait: std::time::Duration,
        max_inputs: usize,
    ) -> Vec<NativeClientDispatchOutcome>;
    fn snapshot(&self) -> AppSnapshot;
    /// 이 클라이언트는 Gateway 의 커널에 붙어 그 값을 읽는다 (plan 18 K6-2). 커널을 프로세스 안에 쥐지 않는다.
    fn is_gateway_kernel_client(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParallelViewState {
    pub(crate) workspace_directory: String,
    pub(crate) supervisor_view_active: bool,
}

pub(crate) enum NativeClientEvent {
    Core(Box<CoreInput>),
    ParallelCommand(ParallelModeControlPlaneCommand),
    // 호스트 시계이다 (plan 18 K1-2). 깨우기 폴링과 정리 재시도는 병렬 제어부가 tick 마다 스스로 판단한다.
    ParallelTick {
        now: Instant,
    },
    // 클라이언트가 보는 병렬 작업 공간과 supervisor 화면 상태이다. supervisor 새로 고침은 이 화면이 열려 있고
    // 활동이 있을 때만 한다. 같은 값이 다시 와도 결과는 같다.
    #[cfg(test)]
    ParallelViewChanged(ParallelViewState),
}

impl NativeClientEvent {
    pub(crate) fn core(input: CoreInput) -> Self {
        Self::Core(Box::new(input))
    }
}

pub(crate) enum NativeClientDispatchOutcome {
    Core(CoreDispatchOutcome),
    Parallel(NativeParallelDispatchOutcome),
    Combined {
        core: CoreDispatchOutcome,
        parallel: NativeParallelDispatchOutcome,
    },
}

pub(crate) struct NativeParallelDispatchOutcome {
    pub(crate) presentation_events: Vec<ParallelModeControlPlanePresentationEvent>,
}

impl NativeParallelDispatchOutcome {
    pub(crate) fn from_events(
        presentation_events: Vec<ParallelModeControlPlanePresentationEvent>,
    ) -> Self {
        Self {
            presentation_events,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParallelModeControlPlaneCommand {
    Enable {
        workspace_directory: String,
    },
    Disable {
        workspace_directory: String,
    },
    InspectSupervisor {
        workspace_directory: String,
        reconcile_pool: bool,
        show_status: bool,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum ParallelModeControlPlanePresentationEvent {
    EnterProgress {
        workspace_directory: String,
        status_text: String,
    },
    SupervisorSnapshotChanged {
        workspace_directory: String,
        snapshot: Box<ParallelModeSupervisorSnapshot>,
    },
    StatusShown {
        workspace_directory: String,
        status_text: String,
    },
    ReadinessSnapshotChanged,
    ConversationRuntimeNotice,
    GlobalRuntimeNoticesChanged,
    PostTurnAutoFollowPromptConsumed,
    PlanningRuntimeRefreshRequested {
        workspace_directory: String,
    },
    ModeDisabled,
}
