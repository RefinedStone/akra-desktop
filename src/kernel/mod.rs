/*
 * 저장소 커널을 실행하는 계층이다 (#3933). 커널 호스트의 스레드 하나가 런타임을 가지고, 런타임이 core 와 붙은 기능을
 * 돌린다. `composition` 이 이 계층을 만들고 잇는다. 이 계층은 `composition` 과 adapter 를 모른다.
 *
 * 입구는 아래의 이름만 쓴다. 나머지 모듈은 `composition` 이 커널을 조립할 때 쓴다.
 */
pub(crate) use kernel_host::{
    KernelCallError, KernelClientHandle, KernelCommandOutcome, KernelCommandSender,
    KernelHostEvent, ParallelHostView,
};
pub(crate) use native_client_runtime::{KernelClientCommand, StoredCommandEnd};

pub(crate) mod core_effect_runner;
pub(crate) mod core_effect_worker;
pub(crate) mod core_turn_submission;
pub(crate) mod issue_observer;
pub(crate) mod kernel_event_recorder;
pub(crate) mod kernel_host;
pub(crate) mod native_client_runtime;
pub(crate) mod repository_observer;
pub(crate) mod stored_command_recording;
pub(crate) mod task_evidence_outbox;
