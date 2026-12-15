mod binding_pause;
mod issue_timeline;
mod pr_creation_offer;
#[cfg(test)]
pub(crate) use pr_creation_offer::PrCreationWorker;
pub(crate) use pr_creation_offer::{PrDecisionStart, unix_seconds_text};
#[cfg(test)]
mod task_evidence_tests;
#[cfg(test)]
mod task_verification_tests;

use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

use crate::application::port::inbound::issue_automation_policy_query_port::IssueAutomationPolicyInspection;
use crate::application::port::inbound::stored_command_port::issue_confirmation::VerifiedHumanConfirmation;
use crate::application::port::inbound::stored_command_port::{
    StoredCommand, StoredCommandOutcome, StoredCommandPort, StoredCommandResult,
};
use crate::application::port::outbound::conversation_thread_turn_options_port::ConversationThreadTurnOptionsPort;
#[cfg(test)]
use crate::application::port::outbound::conversation_thread_turn_options_port::NoopConversationThreadTurnOptionsPort;
use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
use crate::application::port::outbound::repository_state_port::RepositoryStatePort;
use crate::application::service::conversation_service::ConversationService;
#[cfg(test)]
use crate::application::service::github_review_poller_service::GithubReviewPollerService;
use crate::application::service::issue_collection::IssueCollectionService;
use crate::application::service::parallel_mode::control_plane::{
    ParallelModeControlPlaneBackgroundEvent,
    ParallelModeControlPlaneCommand as ApplicationParallelModeControlPlaneCommand,
    ParallelModeControlPlaneComposition,
    ParallelModeControlPlaneEpochSnapshot as ApplicationParallelModeControlPlaneEpochSnapshot,
    ParallelModeControlPlaneEventSink, ParallelModeControlPlaneHandle,
    ParallelModeControlPlaneLoadingStage as ApplicationParallelModeControlPlaneLoadingStage,
    ParallelModeControlPlanePresentationEvent as ApplicationParallelModeControlPlanePresentationEvent,
    ParallelModeControlPlanePresentationProjection as ApplicationParallelModeControlPlanePresentationProjection,
};
use crate::application::service::parallel_mode::turn::ParallelModeTurnService;
use crate::application::service::planning::PlanningServices;
use crate::application::service::post_turn_evaluation::PostTurnEvaluationService;
use crate::application::service::session_service::SessionService;
use crate::application::service::startup_service::StartupService;
use crate::application::service::task_evidence::TaskEvidenceService;
use crate::application::service::task_verification::{
    TaskVerificationHandle, TaskVerificationService, VerificationWake,
};
use crate::composition::core_effect_runner::CoreEffectRunner;
use crate::composition::issue_observer::{
    IssueCollectionHostView, IssueObserver, IssueObserverCommittedFact,
};
use crate::composition::kernel_event_recorder::KernelEventRecorder;
use crate::composition::repository_observer::RepositoryObserver;
use crate::core::app::{
    AppCommand, AppEvent, AppSnapshot, ConversationRuntimeSnapshot, CoreDispatchOutcome, CoreInput,
    ParallelModeProjection, PostTurnEvaluationCorrelation, PostTurnHostStep,
    PostTurnRouteResolution, PostTurnRouteWork, RevisionedPlanningParallelProjection,
};
#[cfg(test)]
use crate::core::app::{GithubReviewPollingSetupRequest, TurnSubmissionCorrelation};
use crate::core::native_client_port::{
    NativeClientDispatchOutcome, NativeClientEvent, NativeClientPort,
    NativeParallelDispatchOutcome, ParallelModeControlPlaneCommand,
    ParallelModeControlPlaneEpochSnapshot, ParallelModeControlPlaneLoadingStage,
    ParallelModeControlPlanePresentationEvent, ParallelModeControlPlanePresentationProjection,
    ParallelModeDispatchCleanupCorrelation, ParallelModeGlobalRuntimeNoticeProjection,
    ParallelViewState,
};
#[cfg(test)]
use crate::core::runtime::CoreInputSender;
use crate::core::runtime::{CoreEffectExecutor, CoreInputWaker, CoreRuntime, core_input_channel};
#[cfg(test)]
use crate::domain::github_review::GithubPullRequestTarget;
use crate::domain::issue_automation::collection::{
    IssueCollectionDetail, IssueCollectionMode, IssueCollectionPage, IssueCollectionProjection,
    IssueCollectionQuery,
};
use crate::domain::issue_work::IssueReference;
use crate::domain::kernel_event::{
    APPROVAL_KINDS, AUTO_FOLLOW_KINDS, ApprovalResolution, CALLER_NAME_MAX_CHARS, COMMAND_KINDS,
    CommandMemory, CommandRecall, KernelCommandDescriptor, KernelEvent, KernelEventPage,
    KernelEventStream, MAX_KERNEL_EVENT_PAGE, OPERATION_KINDS, OperationEnd, OperationReceipt,
    OperationStatus, REPOSITORY_KINDS, ReasonCode, RecordedKernelEvent, RepositoryState,
    THREAD_PROMPT_QUEUE_KINDS, command_failure_detail, last_repository_state, open_approvals,
    open_queued_thread_prompts, restart_closures,
};
#[cfg(test)]
use crate::domain::parallel_mode::ParallelModeAutomationTrigger;
use crate::domain::planning::PostTurnContinuationAction;

/*
 * 클라이언트가 커널에 낸 명령이다. core 명령, 로컬 데이터를 바꾸는 저장 명령, 관찰을 요청하는 명령을 나눈다.
 * 저장 명령과 관찰 요청은 core를 지나지 않고 런타임이 해당 실행기를 부른다.
 */
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum KernelClientCommand {
    Core(AppCommand),
    /// Explicit pool control; issue autonomy and Start decisions never emit this command.
    Parallel {
        workspace_directory: String,
        enabled: bool,
    },
    // 저장 명령은 작업의 필드를 모두 가져서 크다. 상자에 넣어 커널의 입력을 작게 둔다.
    Stored(Box<StoredCommand>),
    /// Gateway가 main 확인 증거를 검증한 저장 명령이다. 원문 증거는 커널에 전달하지 않는다.
    ConfirmedStored {
        command: Box<StoredCommand>,
        confirmation: Box<VerifiedHumanConfirmation>,
    },
    /// 이슈 읽기를 요청한다. 진행 중인 읽기가 있으면 그 요청에 합친다.
    SyncIssues,
}

/// 저장 명령의 끝이다. 실패는 원인의 글을 가진다. 그 글은 완료 기록의 `detail` 과 같다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StoredCommandEnd {
    Finished(StoredCommandOutcome),
    Failed(String),
}

/// 클라이언트의 명령 하나를 처리한 결과이다 (plan 19 Q3-6).
pub(crate) enum ClientCommandDispatch {
    /// 명령을 실행했다. `operation` 은 기록한 명령의 영수증이다. 기록이 없는 커널과 설명이 없는 명령은 없다.
    /// `stored` 는 저장 명령의 끝이다. core 명령은 없다.
    Ran {
        outcome: NativeClientDispatchOutcome,
        operation: Option<OperationReceipt>,
        stored: Option<StoredCommandEnd>,
    },
    /// 같은 멱등 키의 같은 명령을 전에 받았다. 실행하지 않았다.
    Replayed(OperationReceipt),
    /// 이 멱등 키는 다른 명령에 썼다. 실행하지 않았다.
    KeyReused,
    /// 기록이 없는 커널이 멱등 키가 있는 명령을 받았다. 재전송을 가릴 수 없으므로 실행하지 않았다.
    KeyUnavailable,
    /// 지우는 명령이 확인 없이 왔다 (plan 18 K4-5). 실행하지 않았고 기록하지도 않았다.
    ConfirmationRequired,
    /// core를 거치지 않는 런타임 명령의 명시적 거절이다.
    Rejected(ReasonCode),
}

/// 클라이언트의 명령을 받은 결과이다 (plan 19 Q3-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandAdmission {
    /// 처음 받은 명령이다. 기록했다. 값은 연산 id 이다. 부르는 쪽이 명령을 실행한다.
    Recorded(i64),
    /// 기록이 없는 커널이 키가 없는 명령을 받았다. 부르는 쪽이 명령을 실행한다.
    Unrecorded,
    /// 기록이 없는 커널이 키가 있는 명령을 받았다. 실행하지 않는다.
    KeyUnavailable,
    /// 같은 멱등 키의 같은 명령을 전에 받았다. 실행하지 않는다.
    Replayed(OperationReceipt),
    /// 이 멱등 키는 다른 명령에 썼다. 실행하지 않는다.
    KeyReused,
}

/*
 * NativeClientRuntime is the composition-owned client runtime boundary used by
 * the native shell. It privately owns both the framework-free Core driver and
 * the application-owned parallel control-plane handle. Inbound adapters
 * dispatch one typed ClientEvent contract and read immutable projections;
 * construction of either effect path stays private to composition.
 */
pub(crate) struct NativeClientRuntime {
    core: NativeCoreRuntime,
    parallel_control_plane: ParallelModeControlPlaneHandle<NativeParallelModeControlPlaneEventSink>,
    parallel_completion_rx: Receiver<ParallelModeControlPlaneBackgroundEvent>,
    next_poll_lane: NativeClientPollLane,
    // 병렬 tick 은 커널의 고정된 대표 checkout 을 우선 사용한다. UI 구독과 분리한다.
    repository_workspace: Option<String>,
    supervisor_view_active: bool,
    parallel_view: Option<ParallelViewState>,
    // GitHub 리뷰 폴링 설정 값과 마지막으로 설정을 요청한 작업 공간이다 (plan 18 K2-6).
    github_review_polling: Option<crate::core::app::GithubReviewPollingSettings>,
    github_review_setup_workspace: Option<String>,
    // core 에 마지막으로 알린 병렬 모드 값이다 (plan 18 K3-3b). 병렬 제어부 값과 다르면 다시 알린다.
    core_parallel_mode: Option<bool>,
    // 판단 사건 기록기이다 (plan 19 Q3-1). 화면 없는 커널만 붙인다. 없으면 기록용 사건은 버린다.
    kernel_events: Option<KernelEventRecorder>,
    // 판단 사건 기록과 그 작업 공간이다 (plan 19 Q3-3). 클라이언트의 기록 조회가 읽는다.
    kernel_event_log: Option<(Arc<dyn KernelEventLogPort>, String)>,
    /// 기록을 붙인 이 커널 실행의 cursor 범위이다 (#3738).
    kernel_stream: Option<KernelEventStream>,
    // 저장 명령의 실행기와 그 작업 공간이다 (plan 18 K4-9d). 저장소 커널만 붙인다. 없으면 저장 명령은 실패한다.
    stored_commands: Option<(Arc<dyn StoredCommandPort>, String)>,
    // PR 생성 제안, 만료 확인, 증거를 기다리는 등록 결정이다 (#2819). 저장소 커널만 붙인다.
    pr_creation_offers: Option<pr_creation_offer::PrCreationOffers>,
    // 마지막으로 정한 기록 sequence 이다 (plan 19 Q3-3b). 저장소 커널은 잠금으로 하나뿐이라 커널이 정한다.
    last_kernel_sequence: i64,
    // 작업 공간의 git 관찰자와 마지막으로 기록한 상태이다 (plan 20 §4.1). 기록이 붙은 커널만 관찰한다.
    repository_observer: Option<RepositoryObserver>,
    repository_state: Option<RepositoryState>,
    issue_collection: Option<Arc<IssueCollectionService>>,
    issue_observer: Option<IssueObserver>,
    task_evidence: Option<Arc<TaskEvidenceService>>,
    task_verification: Option<Arc<TaskVerificationService>>,
    task_evidence_outbox_deadline: Option<Instant>,
    binding_pause:
        Option<Arc<crate::application::service::issue_binding_pause::IssueBindingPauseService>>,
    binding_admission:
        Option<Arc<crate::application::service::issue_binding_admission::IssueBindingAdmission>>,
    binding_pause_outbox_deadline: Option<Instant>,
    // Only controls idle lifetime. Execution always revalidates live policy and durable authority.
    issue_automation_keepalive: Cell<bool>,
    published_issue_change: bool,
    // 클라이언트에 아직 보내지 않은 기록이다 (plan 19 Q3-3b). 커널 호스트가 꺼내 `recorded` 이벤트로 보낸다.
    published_kernel_records: Vec<RecordedKernelEvent>,
    /*
     * 방금 낸 기록이다 (plan 18 K4-4). 기록기는 따로 쓰므로 방금 낸 사건은 아직 저장소에 없을 수 있다. 연산 조회는
     * 저장소에서 읽은 기록 뒤에 이 값을 잇는다. 그래서 명령의 답을 받자마자 조회해도 그 명령이 보인다.
     */
    recent_kernel_records: std::collections::VecDeque<RecordedKernelEvent>,
    /// 멱등 키로 기억하는 처리한 명령이다 (plan 19 Q3-6). 기록의 투영이고, 기록을 붙일 때 다시 만든다.
    command_memory: CommandMemory,
    // 마지막 주기가 입력 상한에서 멈췄다 (plan 19 Q3-4). 입력함에 남은 입력은 호스트를 다시 깨우지 않으므로, 다음
    // 주기는 기다리지 않는다.
    inputs_left_after_cycle: bool,
}

struct NativeCoreRuntime {
    runtime: CoreRuntime<Box<dyn CoreEffectExecutor + Send>>,
}

/*
 * Production service wiring is consumed here, before the inbound TUI boundary.
 * The TUI receives only the runtime facade and immutable capability truth.
 * Control-plane handle, event sink, and completion mailbox ownership stay
 * private to this composition boundary.
 */
#[cfg(test)]
struct NativeBindingPauseAttachment {
    service: Arc<crate::application::service::issue_binding_pause::IssueBindingPauseService>,
    admission: Arc<crate::application::service::issue_binding_admission::IssueBindingAdmission>,
    workspace: String,
    log: Arc<dyn KernelEventLogPort>,
}

/// TUI 가 저장소 커널 owner 일 때 붙이는 호스트 검증이다. 런타임의 waker 가 있어야 만들 수 있어서 bind 때 만든다.
#[cfg(test)]
struct NativeTaskVerificationAttachment {
    handle: TaskVerificationHandle,
    evidence: Arc<TaskEvidenceService>,
    build: Box<dyn FnOnce(VerificationWake) -> anyhow::Result<Arc<TaskVerificationService>>>,
}

#[cfg(test)]
pub(crate) struct NativeTuiApplicationComposition {
    core_runtime: NativeCoreRuntime,
    parallel_control_plane: ParallelModeControlPlaneComposition,
    binding_pause_attachment: Option<NativeBindingPauseAttachment>,
    task_verification_attachment: Option<NativeTaskVerificationAttachment>,
}

#[cfg(test)]
pub(crate) struct BoundNativeTuiApplication {
    client_runtime: NativeClientRuntime,
}

#[derive(Clone)]
struct NativeParallelModeControlPlaneEventSink {
    tx: SyncSender<ParallelModeControlPlaneBackgroundEvent>,
    // 커널 스레드는 core 입력함에서 기다린다. 병렬 완료를 넣으면 깨운다 (plan 19 Q2-4).
    waker: CoreInputWaker,
}

impl ParallelModeControlPlaneEventSink for NativeParallelModeControlPlaneEventSink {
    fn send_control_plane_event(&self, event: ParallelModeControlPlaneBackgroundEvent) {
        if self.tx.send(event).is_ok() {
            self.waker.wake();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeClientPollLane {
    Core,
    Parallel,
}

/// 한 dispatch 에서 호스트가 하는 턴 뒤 단계의 최대 수이다. 단계마다 상태가 바뀌므로 보통 1~3 개로 끝난다.
const MAX_POST_TURN_HOST_STEPS: usize = 8;

/// 연산 조회가 저장소 뒤에 잇는 최근 기록의 수이다 (plan 18 K4-4). 기록기가 아직 쓰지 못한 기록을 덮을 만큼이면 된다.
const RECENT_KERNEL_RECORDS: usize = 2048;

/*
 * 턴 뒤 단계의 결과를 넣을 자리이다 (plan 19 Q2-2). core 는 그 단계가 생긴 사건의 결과 안에 표시 이벤트를 둔다.
 * 화면은 이벤트를 차례로 적용하므로, 결과를 그 자리에 넣어 뒤의 이벤트(예: planning 새로 고침 시작)보다 앞에 둔다.
 * 단계는 표시가 아니라 상태에서 정한다. 표시가 없으면(놓친 사건을 다음 비교가 이어 갈 때) 끝에 붙인다.
 */
fn post_turn_anchor_index(events: &[AppEvent], step: &PostTurnHostStep) -> Option<usize> {
    match step {
        PostTurnHostStep::StartEvaluation {
            planning_workspace_directory: wanted,
        } => events.iter().position(|event| {
            matches!(
                event,
                AppEvent::PostTurnEvaluationDue { planning_workspace_directory }
                    if planning_workspace_directory == wanted
            )
        }),
        PostTurnHostStep::RouteContinuation(work) => route_marker_index(events, &work.correlation),
        // 끝낼 평가가 여럿이라 자리도 여럿이다. 호스트가 평가마다 `route_marker_index` 로 찾는다.
        PostTurnHostStep::SettleWithoutContinuation { .. } => None,
        // 다시 내는 프롬프트는 표시가 없다. 결과는 이 dispatch 의 다른 결과 뒤에 붙는다.
        PostTurnHostStep::ResubmitQueuedThreadPrompt => None,
    }
}

fn route_marker_index(
    events: &[AppEvent],
    correlation: &PostTurnEvaluationCorrelation,
) -> Option<usize> {
    events.iter().position(|event| {
        matches!(
            event,
            AppEvent::PostTurnContinuationRoutingRequested { correlation: marked, .. }
                if marked == correlation
        )
    })
}

/// 단계 결과를 자리의 표시 이벤트 대신 넣는다. 자리가 없으면 끝에 붙인다.
fn splice_post_turn_step(
    target: &mut CoreDispatchOutcome,
    anchor: Option<usize>,
    step_outcome: CoreDispatchOutcome,
) {
    let range = match anchor {
        Some(index) => index..index + 1,
        None => target.events.len()..target.events.len(),
    };
    target.events.splice(range, step_outcome.events);
    target.effects.extend(step_outcome.effects);
    target.snapshot = step_outcome.snapshot;
}

/// 표시 이벤트는 호스트 안에서만 쓴다. 클라이언트에 보내기 전에 남은 것을 지운다.
fn strip_post_turn_markers(outcome: &mut CoreDispatchOutcome) {
    outcome.events.retain(|event| {
        !matches!(
            event,
            AppEvent::PostTurnEvaluationDue { .. }
                | AppEvent::PostTurnContinuationRoutingRequested { .. }
        )
    });
}

/// 그 thread 의 자동 후속 설정이 병렬 경로를 허락하면 병렬 제어부에 묻는다.
fn route_parallel_post_turn_when_allowed<T>(
    runtime: &ConversationRuntimeSnapshot,
    route: impl FnOnce() -> T,
) -> Option<T> {
    runtime
        .auto_follow
        .parallel_post_turn_continuation_allowed()
        .then(route)
}

const fn post_turn_route_resolution(
    auto_follow_prompt_queued: bool,
    parallel_consumed_prompt: bool,
    single_session_auto_follow_allowed: bool,
) -> PostTurnRouteResolution {
    if parallel_consumed_prompt {
        return PostTurnRouteResolution::ParallelConsumed;
    }
    if auto_follow_prompt_queued && single_session_auto_follow_allowed {
        return PostTurnRouteResolution::AutoSubmit;
    }
    PostTurnRouteResolution::NoContinuation
}

fn application_parallel_command(
    command: ParallelModeControlPlaneCommand,
) -> ApplicationParallelModeControlPlaneCommand {
    match command {
        ParallelModeControlPlaneCommand::OpenEpoch {
            workspace_directory,
        } => ApplicationParallelModeControlPlaneCommand::OpenEpoch {
            workspace_directory,
        },
        ParallelModeControlPlaneCommand::Enable {
            workspace_directory,
        } => ApplicationParallelModeControlPlaneCommand::Enable {
            workspace_directory,
        },
        ParallelModeControlPlaneCommand::Disable {
            workspace_directory,
        } => ApplicationParallelModeControlPlaneCommand::Disable {
            workspace_directory,
        },
        ParallelModeControlPlaneCommand::InspectSupervisor {
            workspace_directory,
            reconcile_pool,
            show_status,
        } => ApplicationParallelModeControlPlaneCommand::InspectSupervisor {
            workspace_directory,
            reconcile_pool,
            show_status,
        },
        ParallelModeControlPlaneCommand::RefreshSupervisor {
            workspace_directory,
        } => ApplicationParallelModeControlPlaneCommand::RefreshSupervisor {
            workspace_directory,
        },
        ParallelModeControlPlaneCommand::RequestDispatch {
            workspace_directory,
            trigger,
        } => ApplicationParallelModeControlPlaneCommand::RequestDispatch {
            workspace_directory,
            trigger,
        },
        ParallelModeControlPlaneCommand::RequestDispatchForEpoch {
            workspace_directory,
            trigger,
            epoch_id,
        } => ApplicationParallelModeControlPlaneCommand::RequestDispatchForEpoch {
            workspace_directory,
            trigger,
            epoch_id,
        },
    }
}

fn client_loading_stage(
    stage: ApplicationParallelModeControlPlaneLoadingStage,
) -> ParallelModeControlPlaneLoadingStage {
    match stage {
        ApplicationParallelModeControlPlaneLoadingStage::ReconcilingPool => {
            ParallelModeControlPlaneLoadingStage::ReconcilingPool
        }
    }
}

fn client_presentation_event(
    event: ApplicationParallelModeControlPlanePresentationEvent,
) -> ParallelModeControlPlanePresentationEvent {
    match event {
        ApplicationParallelModeControlPlanePresentationEvent::EnterProgress {
            workspace_directory,
            epoch_id: _,
            effect_id: _,
            readiness_snapshot,
            loading_stage,
            status_text,
        } => ParallelModeControlPlanePresentationEvent::EnterProgress {
            workspace_directory,
            readiness_snapshot,
            loading_stage: client_loading_stage(loading_stage),
            status_text,
        },
        ApplicationParallelModeControlPlanePresentationEvent::ReadinessSnapshotChanged {
            workspace_directory,
            snapshot,
        } => ParallelModeControlPlanePresentationEvent::ReadinessSnapshotChanged {
            workspace_directory,
            snapshot,
        },
        ApplicationParallelModeControlPlanePresentationEvent::SupervisorSnapshotChanged {
            workspace_directory,
            snapshot,
        } => ParallelModeControlPlanePresentationEvent::SupervisorSnapshotChanged {
            workspace_directory,
            snapshot,
        },
        ApplicationParallelModeControlPlanePresentationEvent::StatusShown {
            workspace_directory,
            status_text,
        } => ParallelModeControlPlanePresentationEvent::StatusShown {
            workspace_directory,
            status_text,
        },
        ApplicationParallelModeControlPlanePresentationEvent::ConversationRuntimeNotice {
            workspace_directory,
            notice,
        } => ParallelModeControlPlanePresentationEvent::ConversationRuntimeNotice {
            workspace_directory,
            notice,
        },
        ApplicationParallelModeControlPlanePresentationEvent::GlobalRuntimeNoticesChanged => {
            ParallelModeControlPlanePresentationEvent::GlobalRuntimeNoticesChanged
        }
        ApplicationParallelModeControlPlanePresentationEvent::PostTurnAutoFollowPromptConsumed => {
            ParallelModeControlPlanePresentationEvent::PostTurnAutoFollowPromptConsumed
        }
        ApplicationParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
            workspace_directory,
        } => ParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
            workspace_directory,
        },
        ApplicationParallelModeControlPlanePresentationEvent::ModeDisabled { .. } => {
            ParallelModeControlPlanePresentationEvent::ModeDisabled
        }
    }
}

fn client_presentation_events(
    events: Vec<ApplicationParallelModeControlPlanePresentationEvent>,
) -> Vec<ParallelModeControlPlanePresentationEvent> {
    events.into_iter().map(client_presentation_event).collect()
}

fn client_control_plane_projection(
    projection: ApplicationParallelModeControlPlanePresentationProjection,
) -> ParallelModeControlPlanePresentationProjection {
    ParallelModeControlPlanePresentationProjection {
        mode_enabled: projection.mode_enabled,
        control_effect_in_flight: projection.control_effect_in_flight,
        last_dispatch_withheld_reason: projection.last_dispatch_withheld_reason,
        global_runtime_notices: projection
            .global_runtime_notices
            .into_iter()
            .map(|projection| ParallelModeGlobalRuntimeNoticeProjection {
                cleanup_correlation: ParallelModeDispatchCleanupCorrelation {
                    operation_id: projection.cleanup_correlation.operation_id,
                    workspace_directory: projection.cleanup_correlation.workspace_directory,
                    epoch_id: projection.cleanup_correlation.epoch_id,
                    command_identity: projection.cleanup_correlation.command_identity,
                },
                notice: projection.notice,
            })
            .collect(),
    }
}

fn client_epoch_snapshot(
    snapshot: ApplicationParallelModeControlPlaneEpochSnapshot,
) -> ParallelModeControlPlaneEpochSnapshot {
    ParallelModeControlPlaneEpochSnapshot {
        workspace_directory: snapshot.workspace_directory,
        current_epoch_id: snapshot.current_epoch_id,
    }
}

#[cfg(test)]
impl NativeTuiApplicationComposition {
    pub(in crate::composition) fn from_services(
        startup_service: StartupService,
        session_service: SessionService,
        conversation_service: ConversationService,
        parallel_control_plane: ParallelModeControlPlaneComposition,
        thread_turn_options_port: Arc<dyn ConversationThreadTurnOptionsPort>,
    ) -> Self {
        let planning_feature = parallel_control_plane.planning().clone();
        let parallel_mode_turn_service = parallel_control_plane.parallel_mode_turn_service();
        let core_runtime = NativeCoreRuntime::new(
            startup_service,
            session_service,
            conversation_service,
            planning_feature,
            parallel_mode_turn_service,
            thread_turn_options_port.clone(),
        );
        Self {
            core_runtime,
            parallel_control_plane,
            binding_pause_attachment: None,
            task_verification_attachment: None,
        }
    }

    /// TUI keeps its existing runtime and does not start a new issue observer.
    #[cfg(test)]
    pub(in crate::composition) fn with_issue_binding_pause(
        mut self,
        service: Arc<crate::application::service::issue_binding_pause::IssueBindingPauseService>,
        admission: Arc<crate::application::service::issue_binding_admission::IssueBindingAdmission>,
        workspace: String,
        log: Arc<dyn KernelEventLogPort>,
    ) -> Self {
        self.binding_pause_attachment = Some(NativeBindingPauseAttachment {
            service,
            admission,
            workspace,
            log,
        });
        self
    }

    /// 병렬 완료와 같은 handle 및 workspace의 증거 서비스를 받아 완료 outbox도 전달한다.
    #[cfg(test)]
    pub(in crate::composition) fn with_task_verification(
        mut self,
        handle: TaskVerificationHandle,
        evidence: Arc<TaskEvidenceService>,
        build: impl FnOnce(VerificationWake) -> anyhow::Result<Arc<TaskVerificationService>> + 'static,
    ) -> Self {
        self.task_verification_attachment = Some(NativeTaskVerificationAttachment {
            handle,
            evidence,
            build: Box::new(build),
        });
        self
    }

    pub(crate) fn bind_client_runtime(self) -> BoundNativeTuiApplication {
        let mut client_runtime =
            NativeClientRuntime::from_parts(self.core_runtime, self.parallel_control_plane);
        if let Some(binding) = self.binding_pause_attachment {
            client_runtime.attach_kernel_event_log(binding.log, &binding.workspace);
            client_runtime
                .attach_issue_binding_pause(binding.service, binding.admission)
                .expect("one TUI binding owner");
        }
        if let Some(verification) = self.task_verification_attachment {
            client_runtime.attach_owned_task_verification(&verification.handle, verification.build);
            client_runtime.attach_task_evidence(verification.evidence);
        }
        BoundNativeTuiApplication { client_runtime }
    }
}

impl NativeClientRuntime {
    /// Headless client ingress owns core and parallel-control construction.
    /// No TUI wrapper, clipboard probe or terminal adapter is initialized.
    pub(in crate::composition) fn from_services(
        startup_service: StartupService,
        session_service: SessionService,
        conversation_service: ConversationService,
        parallel_control_plane: ParallelModeControlPlaneComposition,
        thread_turn_options_port: Arc<dyn ConversationThreadTurnOptionsPort>,
    ) -> Self {
        let planning_feature = parallel_control_plane.planning().clone();
        let parallel_mode_turn_service = parallel_control_plane.parallel_mode_turn_service();
        let core = NativeCoreRuntime::new(
            startup_service,
            session_service,
            conversation_service,
            planning_feature,
            parallel_mode_turn_service,
            thread_turn_options_port,
        );
        Self::from_parts(core, parallel_control_plane)
    }
}

impl NativeCoreRuntime {
    fn new(
        startup_service: StartupService,
        session_service: SessionService,
        conversation_service: ConversationService,
        planning_feature: PlanningServices,
        parallel_mode_turn_service: ParallelModeTurnService,
        thread_turn_options_port: Arc<dyn ConversationThreadTurnOptionsPort>,
    ) -> Self {
        Self::new_with_effect_runner_configuration(
            startup_service,
            session_service,
            conversation_service,
            planning_feature,
            parallel_mode_turn_service,
            thread_turn_options_port,
            |runner| runner,
        )
    }

    fn new_with_effect_runner_configuration(
        startup_service: StartupService,
        session_service: SessionService,
        conversation_service: ConversationService,
        planning_feature: PlanningServices,
        parallel_mode_turn_service: ParallelModeTurnService,
        thread_turn_options_port: Arc<dyn ConversationThreadTurnOptionsPort>,
        configure_effect_runner: impl FnOnce(CoreEffectRunner) -> CoreEffectRunner,
    ) -> Self {
        let (input_sender, input_receiver) = core_input_channel();
        let post_turn_evaluation_service = PostTurnEvaluationService::new(
            planning_feature.clone(),
            parallel_mode_turn_service.clone(),
        );
        let effect_runner = configure_effect_runner(CoreEffectRunner::new(
            startup_service,
            session_service,
            conversation_service,
            planning_feature,
            parallel_mode_turn_service,
            post_turn_evaluation_service,
            thread_turn_options_port,
            input_sender,
        ));

        Self {
            runtime: CoreRuntime::new(Box::new(effect_runner), input_receiver),
        }
    }
}

/// 런타임을 버리면 병렬 제어부의 작업 스레드가 더는 배분하지 못한다. 커널은 호스트 스레드에서 런타임을 버린 뒤
/// 저장소 잠금을 푼다. 그렇지 않으면 같은 저장소의 다음 커널과 이전 작업 스레드가 같은 큐를 배분할 수 있다 (K3-5).
impl Drop for NativeClientRuntime {
    fn drop(&mut self) {
        if let Some(admission) = &self.binding_admission {
            admission.close_all();
        }
        // A post-turn worker may still hold a strong service reference. Close
        // execution authority before observers, parallel work, and the OS lock end.
        if let Some(service) = self.task_verification.as_ref() {
            service.shutdown();
        }
        // 다른 필드를 버리거나 기록을 flush하기 전에 관찰 commit 경계를 닫는다.
        if let Some(mut observer) = self.issue_observer.take() {
            let committed = observer.cancel_and_take_committed();
            self.record_issue_committed(committed);
        }
        self.parallel_control_plane.stop_automation();
    }
}

impl NativeClientRuntime {
    const PARALLEL_COMPLETION_CAPACITY: usize = 256;

    fn from_parts(
        core: NativeCoreRuntime,
        parallel_control_plane: ParallelModeControlPlaneComposition,
    ) -> Self {
        let (parallel_completion_tx, parallel_completion_rx) =
            mpsc::sync_channel(Self::PARALLEL_COMPLETION_CAPACITY);
        let parallel_control_plane =
            parallel_control_plane.bind_event_sink(NativeParallelModeControlPlaneEventSink {
                tx: parallel_completion_tx,
                waker: core.runtime.input_waker(),
            });
        Self {
            core,
            parallel_control_plane,
            parallel_completion_rx,
            next_poll_lane: NativeClientPollLane::Core,
            repository_workspace: None,
            supervisor_view_active: false,
            parallel_view: None,
            github_review_polling: None,
            github_review_setup_workspace: None,
            core_parallel_mode: None,
            kernel_events: None,
            kernel_event_log: None,
            kernel_stream: None,
            stored_commands: None,
            pr_creation_offers: None,
            last_kernel_sequence: 0,
            repository_observer: None,
            repository_state: None,
            issue_collection: None,
            issue_observer: None,
            task_evidence: None,
            task_verification: None,
            task_evidence_outbox_deadline: None,
            binding_pause: None,
            binding_admission: None,
            binding_pause_outbox_deadline: None,
            issue_automation_keepalive: Cell::new(false),
            published_issue_change: false,
            published_kernel_records: Vec::new(),
            recent_kernel_records: std::collections::VecDeque::new(),
            command_memory: CommandMemory::default(),
            inputs_left_after_cycle: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        startup_service: StartupService,
        session_service: SessionService,
        conversation_service: ConversationService,
        planning_feature: PlanningServices,
        parallel_mode_turn_service: ParallelModeTurnService,
        parallel_control_plane: ParallelModeControlPlaneComposition,
    ) -> Self {
        Self::from_parts(
            NativeCoreRuntime::new(
                startup_service,
                session_service,
                conversation_service,
                planning_feature,
                parallel_mode_turn_service,
                Arc::new(NoopConversationThreadTurnOptionsPort),
            ),
            parallel_control_plane,
        )
    }

    /// 효과 실행기를 시험이 정한다 (plan 19 Q1). 시험은 돌려받은 core 입력함의 보내는 쪽으로 효과의 완료를 넣는다.
    #[cfg(test)]
    pub(crate) fn new_with_effect_executor_for_test(
        parallel_control_plane: ParallelModeControlPlaneComposition,
        effect_executor: Box<dyn CoreEffectExecutor + Send>,
    ) -> (Self, CoreInputSender) {
        Self::new_with_turn_concurrency_for_test(
            parallel_control_plane,
            effect_executor,
            crate::core::app::TurnConcurrencyPolicy::default(),
        )
    }

    /// 동시 턴 수를 정한 시험용 커널이다. 커널 시뮬레이션이 값 2 를 돌린다 (plan 18 Q5-3).
    #[cfg(test)]
    pub(crate) fn new_with_turn_concurrency_for_test(
        parallel_control_plane: ParallelModeControlPlaneComposition,
        effect_executor: Box<dyn CoreEffectExecutor + Send>,
        policy: crate::core::app::TurnConcurrencyPolicy,
    ) -> (Self, CoreInputSender) {
        let (input_sender, input_receiver) = core_input_channel();
        let core = NativeCoreRuntime {
            runtime: CoreRuntime::new_with_turn_concurrency(
                effect_executor,
                input_receiver,
                policy,
            ),
        };
        (Self::from_parts(core, parallel_control_plane), input_sender)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn new_with_github_review_polling_setup_loader(
        startup_service: StartupService,
        session_service: SessionService,
        conversation_service: ConversationService,
        planning_feature: PlanningServices,
        parallel_mode_turn_service: ParallelModeTurnService,
        parallel_control_plane: ParallelModeControlPlaneComposition,
        loader: impl Fn(
            &GithubReviewPollingSetupRequest,
        )
            -> anyhow::Result<Option<(GithubPullRequestTarget, GithubReviewPollerService)>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::from_parts(
            NativeCoreRuntime::new_with_effect_runner_configuration(
                startup_service,
                session_service,
                conversation_service,
                planning_feature,
                parallel_mode_turn_service,
                Arc::new(NoopConversationThreadTurnOptionsPort),
                |runner| runner.with_github_review_polling_setup_loader(loader),
            ),
            parallel_control_plane,
        )
    }

    #[must_use = "dispatch outcomes carry projection events that the inbound adapter must apply"]
    pub(crate) fn dispatch_client_event(
        &mut self,
        event: NativeClientEvent,
    ) -> NativeClientDispatchOutcome {
        match event {
            NativeClientEvent::Core(input) => self.dispatch_core_input(*input),
            NativeClientEvent::ParallelCommand(command) => NativeClientDispatchOutcome::Parallel(
                NativeParallelDispatchOutcome::from_events(client_presentation_events(
                    self.parallel_control_plane
                        .handle_command(application_parallel_command(command)),
                )),
            ),
            NativeClientEvent::ParallelTick { now } => {
                let events = match self.execution_workspace().map(str::to_string) {
                    Some(workspace) => self.parallel_control_plane.tick(
                        now,
                        workspace,
                        self.supervisor_view_active,
                    ),
                    None => Vec::new(),
                };
                NativeClientDispatchOutcome::Parallel(NativeParallelDispatchOutcome::from_events(
                    client_presentation_events(events),
                ))
            }
            NativeClientEvent::ParallelViewChanged(view) => {
                self.supervisor_view_active = view.supervisor_view_active;
                self.parallel_view = Some(view);
                NativeClientDispatchOutcome::Parallel(NativeParallelDispatchOutcome::from_events(
                    Vec::new(),
                ))
            }
            NativeClientEvent::ClearParallelDispatchWithheldReason => {
                self.parallel_control_plane.clear_dispatch_withheld_reason();
                NativeClientDispatchOutcome::Parallel(NativeParallelDispatchOutcome::from_events(
                    Vec::new(),
                ))
            }
        }
    }

    pub(crate) fn poll_pending_client_event(&mut self) -> Option<NativeClientDispatchOutcome> {
        // 앞의 병렬 완료가 병렬 모드를 바꿨을 수 있다. core 입력을 꺼내기 전에 맞춘다.
        self.report_parallel_mode_to_core();
        let lanes = match self.next_poll_lane {
            NativeClientPollLane::Core => {
                [NativeClientPollLane::Core, NativeClientPollLane::Parallel]
            }
            NativeClientPollLane::Parallel => {
                [NativeClientPollLane::Parallel, NativeClientPollLane::Core]
            }
        };
        for lane in lanes {
            let outcome = match lane {
                NativeClientPollLane::Core => self
                    .core
                    .runtime
                    .poll_pending_input()
                    .map(|outcome| self.reconcile_post_turn(outcome)),
                NativeClientPollLane::Parallel => match self.parallel_completion_rx.try_recv() {
                    Ok(completion) => Some(self.dispatch_parallel_completion(completion)),
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
                },
            };
            if let Some(outcome) = outcome {
                self.next_poll_lane = match lane {
                    NativeClientPollLane::Core => NativeClientPollLane::Parallel,
                    NativeClientPollLane::Parallel => NativeClientPollLane::Core,
                };
                return Some(outcome);
            }
        }
        None
    }

    fn dispatch_core_input(&mut self, input: CoreInput) -> NativeClientDispatchOutcome {
        self.report_parallel_mode_to_core();
        let outcome = self.core.runtime.dispatch_input(input);
        self.reconcile_post_turn(outcome)
    }

    /*
     * core 가 아는 병렬 모드 값을 병렬 제어부 값에 맞춘다 (plan 18 K3-3b). core 는 thread 지정 프롬프트를 받을 때와
     * 준비가 끝나 제출할 때 이 값을 본다. 호스트는 core 입력을 넣기 전마다 값을 다시 읽어 바뀌었을 때만 알린다.
     * shortcut: 병렬 제어부는 공유 상태라 다른 스레드도 바꿀 수 있다. 커널 대기(`wait`) 중에 바뀌면 그 대기에서
     * 깨어난 core 입력 하나는 이전 값을 본다. 병렬 제어부를 커널에 합칠 때(plan 19 Q5) 없앤다.
     */
    fn report_parallel_mode_to_core(&mut self) {
        let enabled = self.parallel_mode_enabled();
        if self.core_parallel_mode == Some(enabled) {
            return;
        }
        self.core_parallel_mode = Some(enabled);
        // core 에 바로 넣는다. 턴 뒤 단계는 이 보고를 부른 바깥 dispatch 가 상태를 보고 한다 (plan 19 Q2-2).
        let outcome = self
            .core
            .runtime
            .dispatch_command(AppCommand::SetParallelModeEnabled(enabled));
        debug_assert!(
            outcome.events.is_empty(),
            "reporting the parallel mode only updates core state"
        );
    }

    /*
     * 턴 뒤 단계를 상태에서 고른다 (plan 19 Q2-2). core 가 고른 단계를 하고 다시 묻는다. 평가 시작은 호스트가 병렬
     * 값(사용 여부, epoch)을 붙인다 (plan 18 K1-4). 경로 결정은 병렬 제어부에 묻고, AutoSubmit 이면 자동 후속 턴을
     * 제출한다 (plan 18 K1-5). 이전에는 core 결과의 표시 이벤트를 따라 단계를 이어 붙였다. 턴 뒤 일이 모두 끝나고
     * 커널이 쉬면, 원격 준비가 큐에 남긴 프롬프트를 다시 낸다 (plan 19 Q2-3).
     */
    fn reconcile_post_turn(
        &mut self,
        mut core_outcome: CoreDispatchOutcome,
    ) -> NativeClientDispatchOutcome {
        let mut parallel_events = Vec::new();
        let mut routed = false;
        for _ in 0..MAX_POST_TURN_HOST_STEPS {
            let Some(step) = self.core.runtime.next_post_turn_host_step() else {
                break;
            };
            let anchor = post_turn_anchor_index(&core_outcome.events, &step);
            match step {
                PostTurnHostStep::StartEvaluation {
                    planning_workspace_directory,
                } => {
                    let started = self.start_post_turn_evaluation(&planning_workspace_directory);
                    splice_post_turn_step(&mut core_outcome, anchor, started);
                }
                PostTurnHostStep::SettleWithoutContinuation { correlations } => {
                    // 끝낼 평가마다 그 평가의 표시 자리를 따로 찾는다.
                    for correlation in correlations {
                        let anchor = route_marker_index(&core_outcome.events, &correlation);
                        let settled = self.resolve_post_turn_route(
                            correlation,
                            PostTurnRouteResolution::NoContinuation,
                        );
                        splice_post_turn_step(&mut core_outcome, anchor, settled);
                    }
                }
                PostTurnHostStep::RouteContinuation(work) => {
                    routed = true;
                    let (resolved, submitted, events) = self.route_post_turn_continuation(*work);
                    splice_post_turn_step(&mut core_outcome, anchor, resolved);
                    if let Some(submitted) = submitted {
                        splice_post_turn_step(&mut core_outcome, None, submitted);
                    }
                    parallel_events.extend(events);
                }
                PostTurnHostStep::ResubmitQueuedThreadPrompt => {
                    let resubmitted = self
                        .core
                        .runtime
                        .dispatch_command(AppCommand::ResubmitQueuedThreadPrompt);
                    splice_post_turn_step(&mut core_outcome, anchor, resubmitted);
                }
            }
        }
        debug_assert!(
            self.core.runtime.next_post_turn_host_step().is_none(),
            "post-turn host steps must settle within one dispatch"
        );
        strip_post_turn_markers(&mut core_outcome);
        // 판단 사건은 화면용 이벤트와 따로 꺼낸다. 기록기가 없으면(TUI) 버린다 (plan 19 Q3-2).
        let events = self.core.runtime.take_kernel_records();
        self.record_kernel_events(events);
        if !routed {
            return NativeClientDispatchOutcome::Core(core_outcome);
        }
        NativeClientDispatchOutcome::Combined {
            core: core_outcome,
            parallel: NativeParallelDispatchOutcome {
                presentation_events: parallel_events,
            },
        }
    }

    fn start_post_turn_evaluation(
        &mut self,
        planning_workspace_directory: &str,
    ) -> CoreDispatchOutcome {
        let command = AppCommand::EvaluateCompletedTurn {
            parallel_mode_enabled: self.parallel_mode_enabled(),
            parallel_automation_epoch_id: self
                .current_parallel_epoch_id_for_workspace(planning_workspace_directory),
        };
        self.core.runtime.dispatch_command(command)
    }

    fn resolve_post_turn_route(
        &mut self,
        correlation: PostTurnEvaluationCorrelation,
        resolution: PostTurnRouteResolution,
    ) -> CoreDispatchOutcome {
        self.core
            .runtime
            .dispatch_command(AppCommand::ResolvePostTurnContinuation {
                correlation,
                resolution,
            })
    }

    /*
     * 경로를 기다리는 평가 하나의 경로를 고른다. 병렬 제어부가 그 평가의 자동 후속 프롬프트를 쓰면 병렬 경로이다.
     * 아니면 그 thread 가 자동 후속을 더 낼 수 있을 때 AutoSubmit 이다. 돌려주는 값은 경로 결정 결과, 자동 후속
     * 제출 결과(AutoSubmit 일 때), 병렬 제어부의 화면 이벤트이다.
     */
    fn route_post_turn_continuation(
        &mut self,
        work: PostTurnRouteWork,
    ) -> (
        CoreDispatchOutcome,
        Option<CoreDispatchOutcome>,
        Vec<ParallelModeControlPlanePresentationEvent>,
    ) {
        let PostTurnRouteWork {
            correlation,
            execution,
            runtime,
        } = work;
        let queued_prompt = match &execution.evaluation.action {
            PostTurnContinuationAction::QueueAutoPrompt(queued) => Some(queued.as_ref().clone()),
            PostTurnContinuationAction::SkipAutoFollow { .. } => None,
        };
        let parallel_outcome = route_parallel_post_turn_when_allowed(&runtime, || {
            self.parallel_control_plane.continue_post_turn_queue(
                execution.runtime_projection_workspace_directory.clone(),
                execution.evaluation.provenance.parallel_queue_signal,
                queued_prompt.is_some(),
                execution
                    .evaluation
                    .runtime_projection
                    .has_actionable_queue_head(),
            )
        });
        let parallel_consumed_prompt = parallel_outcome
            .as_ref()
            .is_some_and(|outcome| outcome.auto_follow_prompt_consumed);
        let parallel_events = parallel_outcome
            .map(|outcome| client_presentation_events(outcome.presentation_events))
            .unwrap_or_default();
        let resolution = post_turn_route_resolution(
            queued_prompt.is_some(),
            parallel_consumed_prompt,
            runtime.auto_follow.can_queue_next(),
        );
        let auto_follow_submission = match (&resolution, queued_prompt) {
            (PostTurnRouteResolution::AutoSubmit, Some(queued)) => {
                Some(crate::core::app::AutoFollowTurnSubmission {
                    source: correlation.clone(),
                    completed_turn_id: execution.evaluation.provenance.completed_turn_id.clone(),
                    prompt: queued.prompt,
                    transcript_text: queued.transcript_text,
                    mode_label: queued.mode_label,
                    parallel_mode_enabled: self.parallel_mode_enabled(),
                })
            }
            _ => None,
        };
        let resolved = self.resolve_post_turn_route(correlation, resolution);
        let submitted = auto_follow_submission.map(|submission| {
            self.core
                .runtime
                .dispatch_command(AppCommand::SubmitAutoFollowTurn(Box::new(submission)))
        });
        (resolved, submitted, parallel_events)
    }

    fn dispatch_parallel_completion(
        &mut self,
        completion: ParallelModeControlPlaneBackgroundEvent,
    ) -> NativeClientDispatchOutcome {
        // 주기적인 제어면 조회는 원격 수집 주기와 실패 backoff를 앞당기지 않는다.
        // 현재 작업자의 종료(성공 또는 실패)만 저장된 작업 상태의 재평가를 깨운다.
        if let ParallelModeControlPlaneBackgroundEvent::WorkerEvent { event, .. } = &completion
            && self.current_parallel_epoch_id_for_workspace(&event.workspace_directory)
                == Some(event.epoch_id)
            && let Some(observer) = &mut self.issue_observer
        {
            let now = Instant::now();
            observer.request_sync(now);
            observer.request_tracking(now);
        }
        NativeClientDispatchOutcome::Parallel(NativeParallelDispatchOutcome::from_events(
            client_presentation_events(
                self.parallel_control_plane
                    .handle_background_event(completion),
            ),
        ))
    }

    #[cfg(test)]
    pub(crate) fn dispatch_parallel_completion_for_test(
        &mut self,
        completion: ParallelModeControlPlaneBackgroundEvent,
    ) -> NativeClientDispatchOutcome {
        self.dispatch_parallel_completion(completion)
    }

    pub(crate) fn snapshot(&self) -> AppSnapshot {
        self.core.runtime.snapshot()
    }

    /// 커널의 대표 checkout 이 화면의 작업 공간보다 우선한다. 독립 TUI 는 기존 보기를 사용한다.
    pub(super) fn execution_workspace(&self) -> Option<&str> {
        self.repository_workspace.as_deref().or_else(|| {
            self.parallel_view
                .as_ref()
                .map(|view| view.workspace_directory.as_str())
                .filter(|path| !path.trim().is_empty())
        })
    }

    /// 커널 기동 경계에서만 대표 실행 공간을 설정한다. 빈 경로는 오류다.
    pub(super) fn bind_repository_workspace(&mut self, workspace: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            !workspace.trim().is_empty(),
            "repository kernel workspace is missing"
        );
        anyhow::ensure!(
            self.repository_workspace
                .as_deref()
                .is_none_or(|bound| bound == workspace),
            "repository kernel workspace cannot change while running"
        );
        self.repository_workspace = Some(workspace.to_string());
        Ok(())
    }

    /// 감독 구독은 실행 작업 공간에 영향을 주지 않는다.
    pub(super) fn set_supervisor_subscription(&mut self, active: bool) {
        self.supervisor_view_active = active;
    }

    #[cfg(test)]
    pub(crate) fn supervisor_subscription_for_test(&self) -> bool {
        self.supervisor_view_active
    }

    #[cfg(test)]
    pub(crate) fn parallel_view_for_test(&self) -> Option<&ParallelViewState> {
        self.parallel_view.as_ref()
    }

    /*
     * 다음 시계 일의 마감 시각이다. core, 병렬 제어부, 이슈 관찰 중 가장 가까운 마감이다.
     * 커널 호스트는 이 시각까지만 자고, 마감이 없으면 입력이 올 때까지 잔다.
     * 화면 구독이 없어도 실행 경로가 알려지면 병렬 기한을 계산한다.
     */
    pub(crate) fn next_deadline(&self, now: Instant) -> Option<Instant> {
        if self.inputs_left_after_cycle {
            return Some(now);
        }
        let core = self.core.runtime.next_deadline(now);
        let parallel = self.execution_workspace().and_then(|_| {
            self.parallel_control_plane
                .next_deadline(now, self.supervisor_view_active)
        });
        let issues = self
            .issue_observer
            .as_ref()
            .and_then(|observer| observer.next_deadline(now));
        [
            core,
            parallel,
            issues,
            self.task_evidence_outbox_deadline,
            self.binding_pause_outbox_deadline,
            self.binding_pause
                .as_ref()
                .and_then(|service| service.next_deadline()),
            self.task_verification
                .as_ref()
                .and_then(|service| service.next_deadline()),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub(crate) fn run_host_cycle(
        &mut self,
        now: Instant,
        wait: Duration,
        max_inputs: usize,
    ) -> Vec<NativeClientDispatchOutcome> {
        self.run_host_cycle_with_clock(&|| now, wait, max_inputs)
    }

    /*
     * 한 주기이다. 입력을 최대 `wait` 만큼 기다린 뒤에 시계를 읽는다 (plan 19 Q3-4). 기다림이 길 수 있으므로, 기다리기
     * 전의 시각을 `Tick` 에 주면 마감이 지났는데도 일을 시작하지 않는다.
     */
    pub(crate) fn run_host_cycle_with_clock(
        &mut self,
        clock: &dyn Fn() -> Instant,
        wait: Duration,
        max_inputs: usize,
    ) -> Vec<NativeClientDispatchOutcome> {
        let mut outcomes = Vec::new();
        self.report_parallel_mode_to_core();
        if !wait.is_zero()
            && let Some(outcome) = self.core.runtime.wait_pending_input(wait)
        {
            outcomes.push(self.reconcile_post_turn(outcome));
        }
        let now = clock();
        while outcomes.len() < max_inputs {
            let Some(outcome) = self.poll_pending_client_event() else {
                break;
            };
            outcomes.push(outcome);
        }
        self.inputs_left_after_cycle = outcomes.len() >= max_inputs;
        // `Tick` 은 마감이 없어도 넣는다. 이 dispatch 가 앞의 병렬 완료가 바꾼 병렬 모드를 core 에 알리고 턴 뒤
        // 단계를 다시 본다.
        outcomes.push(self.dispatch_core_input(CoreInput::Tick { now }));
        outcomes.push(self.dispatch_client_event(NativeClientEvent::ParallelTick { now }));
        if let Some(outcome) = self.start_github_review_polling_setup_when_due() {
            outcomes.push(outcome);
        }
        if let Some(current) = self
            .repository_observer
            .as_ref()
            .and_then(RepositoryObserver::latest)
        {
            self.record_repository_state(current);
        }
        self.poll_binding_pause(now);
        self.poll_issue_observer(now);
        self.expire_pr_creation_offers(now);
        if self
            .task_verification
            .as_ref()
            .is_some_and(|service| service.poll(now))
        {
            self.drain_task_evidence_outbox(now);
        }
        if self
            .task_evidence_outbox_deadline
            .is_some_and(|deadline| deadline <= now)
        {
            self.drain_task_evidence_outbox(now);
        }
        outcomes
    }

    /*
     * GitHub 리뷰 폴링 설정 시작을 호스트가 정한다 (plan 18 K2-6). 이전에는 TUI 가 첫 화면을 그린 뒤 보냈다.
     * 시작 점검이 성공한 뒤, 작업 공간이 처음 정해지거나 바뀔 때 한 번 보낸다. 작업 공간은 화면이 알린
     * planning 작업 공간이고, 화면이 없으면 시작 점검의 작업 공간이다. 탐색은 worker 에서 하므로 화면을
     * 막지 않는다.
     */
    fn start_github_review_polling_setup_when_due(
        &mut self,
    ) -> Option<NativeClientDispatchOutcome> {
        let settings = self.github_review_polling.as_ref()?;
        let startup_workspace = self.core.runtime.startup_ready_workspace()?;
        let workspace_directory = self
            .execution_workspace()
            .map(str::to_string)
            .unwrap_or(startup_workspace);
        if self.github_review_setup_workspace.as_deref() == Some(workspace_directory.as_str()) {
            return None;
        }
        let request = settings.request_for(&workspace_directory);
        self.github_review_setup_workspace = Some(workspace_directory);
        Some(
            self.dispatch_core_input(CoreInput::Command(AppCommand::SetupGithubReviewPolling(
                request,
            ))),
        )
    }

    pub(crate) fn revisioned_planning_parallel_projection(
        &self,
    ) -> RevisionedPlanningParallelProjection {
        self.core.runtime.revisioned_planning_parallel_projection()
    }

    pub(crate) fn parallel_mode_projection(&self) -> ParallelModeProjection {
        self.core.runtime.parallel_mode_projection()
    }

    pub(crate) fn parallel_mode_enabled(&self) -> bool {
        self.parallel_control_plane.mode_enabled()
    }

    /// `run_host_cycle` 의 기다림을 깨우는 손잡이이다 (plan 19 Q2-4). 커널 호스트가 클라이언트 입력을 넣을 때 쓴다.
    /// 입력을 넣지 못하고 깨우기만 한다.
    pub(crate) fn host_waker(&self) -> CoreInputWaker {
        self.core.runtime.input_waker()
    }

    /*
     * `after` 뒤의 판단 사건을 읽는다 (plan 19 Q3-3). 기록이 없는 커널은 빈 쪽을 돌려준다.
     * 방금 발행한 사건은 기록기보다 먼저 보일 수 있으므로 연산 조회와 같은 최근 기록을 합친다.
     */
    pub(crate) fn kernel_event_history(
        &self,
        after: i64,
        limit: usize,
    ) -> anyhow::Result<KernelEventPage> {
        let Some((log, workspace_dir)) = &self.kernel_event_log else {
            return Ok(KernelEventPage {
                records: Vec::new(),
                next_after: after,
                recorder: None,
                stream: None,
            });
        };
        let limit = limit.clamp(1, MAX_KERNEL_EVENT_PAGE);
        // Read the durable boundary first. A writer completing between these reads cannot
        // make the query lose the recent records that woke an event waiter.
        let stored_end = log.last_kernel_event_sequence(workspace_dir)?;
        let mut page = log.load_kernel_events_after(workspace_dir, after, limit)?;
        if page.next_after >= stored_end {
            for record in &self.recent_kernel_records {
                if page.records.len() == limit {
                    break;
                }
                if record.sequence > page.next_after {
                    page.next_after = record.sequence;
                    page.records.push(record.clone());
                }
            }
        }
        page.recorder = self.kernel_events.as_ref().map(KernelEventRecorder::health);
        page.stream = self.kernel_stream.clone();
        Ok(page)
    }

    /*
     * 클라이언트의 명령 하나를 처리한다 (plan 19 Q3-6). 설명이 있으면 먼저 받은 것을 기록하고 멱등 키를 본다.
     * 재전송은 실행하지 않고 처음의 영수증을 돌려준다. 실행한 명령을 core 가 바로 거절했으면 그 거절도 기록한다.
     * 설명이 없는 명령(읽기 명령)은 기록하지 않고 그냥 실행한다.
     */
    pub(crate) fn dispatch_client_command(
        &mut self,
        command: KernelClientCommand,
        descriptor: Option<&KernelCommandDescriptor>,
    ) -> ClientCommandDispatch {
        let admission = match self.admit_client_command(descriptor) {
            Ok(admission) => admission,
            Err(answered) => return *answered,
        };
        let command = match command {
            KernelClientCommand::Core(command) => command,
            KernelClientCommand::Parallel {
                workspace_directory,
                enabled,
            } => return self.dispatch_parallel_mode(workspace_directory, enabled, admission),
            KernelClientCommand::Stored(stored) => {
                return self.dispatch_stored_command(
                    *stored,
                    admission,
                    descriptor.and_then(|value| value.caller.as_deref()),
                    None,
                );
            }
            KernelClientCommand::ConfirmedStored {
                command,
                confirmation,
            } => {
                return self.dispatch_stored_command(
                    *command,
                    admission,
                    descriptor.and_then(|value| value.caller.as_deref()),
                    Some(*confirmation),
                );
            }
            KernelClientCommand::SyncIssues => return self.dispatch_issue_sync(),
        };
        // 기록한 명령은 연산 id 를 가진다. core 가 그 명령이 만든 기록에 같은 id 를 싣는다 (plan 18 K4-4).
        let command = match admission {
            Some(CommandAdmission::Recorded(op_id)) => command.with_operation(op_id),
            _ => command,
        };
        let outcome =
            self.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(command)));
        let operation = match (descriptor, admission) {
            (Some(descriptor), Some(CommandAdmission::Recorded(op_id))) => {
                let rejection = match &outcome {
                    NativeClientDispatchOutcome::Core(core)
                    | NativeClientDispatchOutcome::Combined { core, .. } => {
                        core.events.iter().find_map(AppEvent::command_rejection)
                    }
                    NativeClientDispatchOutcome::Parallel(_) => None,
                };
                if let Some(reason) = rejection {
                    // 스펙의 표가 이 명령의 거절 이유를 모두 적어야 한다 (plan 18 K4-1). 시험과 시뮬레이션이 잡는다.
                    debug_assert!(
                        descriptor.command.spec().rejections.contains(&reason),
                        "the spec of `{}` does not list the rejection `{}`",
                        descriptor.command.name(),
                        reason.name()
                    );
                    self.reject_command(op_id, &descriptor.thread_id, reason);
                }
                Some(OperationReceipt {
                    op_id,
                    rejection,
                    replayed: false,
                })
            }
            _ => None,
        };
        ClientCommandDispatch::Ran {
            outcome,
            operation,
            stored: None,
        }
    }

    /// Accept explicit pool control through the same readiness/stop path as the TUI.
    /// The operation is accepted, not completed: clients observe the applied state and failures
    /// through the parallel query/events after asynchronous entry finishes.
    fn dispatch_parallel_mode(
        &mut self,
        workspace_directory: String,
        enabled: bool,
        admission: Option<CommandAdmission>,
    ) -> ClientCommandDispatch {
        let command = if enabled {
            ParallelModeControlPlaneCommand::Enable {
                workspace_directory,
            }
        } else {
            ParallelModeControlPlaneCommand::Disable {
                workspace_directory,
            }
        };
        let outcome = self.dispatch_client_event(NativeClientEvent::ParallelCommand(command));
        let operation = match admission {
            Some(CommandAdmission::Recorded(op_id)) => Some(OperationReceipt {
                op_id,
                rejection: None,
                replayed: false,
            }),
            _ => None,
        };
        ClientCommandDispatch::Ran {
            outcome,
            operation,
            stored: None,
        }
    }

    /*
     * 저장 명령 하나를 실행한다 (plan 18 K4-9d). 이 커널이 저장소 잠금을 쥐고 있으므로 실행기를 바로 부른다. 실행은
     * 동기이다: 돌아올 때 변경은 저장되어 있고 그 끝도 기록되어 있다. 성공과 실패는 `command_completed`, 거절은
     * `command_rejected` 이다.
     *
     * planning 명령은 끝난 뒤 그 투영을 다시 읽는다. 이슈 모드는 저장 결과의 epoch를 즉시 적용하며
     * planning 읽기나 그 완료 대기를 만들지 않는다.
     */
    fn dispatch_stored_command(
        &mut self,
        command: StoredCommand,
        admission: Option<CommandAdmission>,
        caller: Option<&str>,
        human_confirmation: Option<VerifiedHumanConfirmation>,
    ) -> ClientCommandDispatch {
        let kind = command.kind();
        let is_issue_command = matches!(
            &command,
            StoredCommand::SetIssueAutomationMode { .. }
                | StoredCommand::SetIssueAutonomy { .. }
                | StoredCommand::SetIssueBindingPaused { .. }
                | StoredCommand::RetryIssueAccountQuota { .. }
                | StoredCommand::AnswerIssueDecision { .. }
                | StoredCommand::AskIssueDecision { .. }
                | StoredCommand::InterveneIssue { .. }
                | StoredCommand::ApplyIssueCommentRequest { .. }
        );
        let is_binding_pause_command =
            matches!(&command, StoredCommand::SetIssueBindingPaused { .. });
        let is_evidence_command = matches!(
            &command,
            StoredCommand::PrepareEvidence { .. }
                | StoredCommand::RecordEvidence { .. }
                | StoredCommand::WaiveCriterion { .. }
                | StoredCommand::RequestTaskVerification { .. }
        );
        let context =
            crate::application::port::inbound::stored_command_port::StoredCommandContext {
                caller: caller.map(str::to_string),
                channel: "kernel".to_string(),
                at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                human_confirmation,
            };
        let op_id = match admission {
            Some(CommandAdmission::Recorded(op_id)) => Some(op_id),
            _ => None,
        };
        let (end, workspace_directory) = match &self.stored_commands {
            Some((port, workspace_directory)) => (
                match port.execute_with_context(command, &context) {
                    Ok(outcome) => StoredCommandEnd::Finished(outcome),
                    Err(error) => {
                        StoredCommandEnd::Failed(command_failure_detail(&error.to_string()))
                    }
                },
                Some(workspace_directory.clone()),
            ),
            None => (
                StoredCommandEnd::Failed(
                    "this kernel has no stored command executor; nothing was changed".to_string(),
                ),
                None,
            ),
        };
        if let StoredCommandEnd::Finished(StoredCommandOutcome::Done(
            StoredCommandResult::IssueAutomationModeChanged {
                previous,
                projection,
                changed,
            },
        )) = &end
        {
            self.replace_issue_projection((**projection).clone(), Instant::now());
            if *changed {
                self.record_kernel_events(vec![KernelEvent::issue_automation_mode_changed(
                    *previous,
                    projection.state.config.mode,
                    projection.state.epoch,
                    projection.state.revision,
                    caller,
                )]);
            }
        }
        if let StoredCommandEnd::Finished(StoredCommandOutcome::Done(
            StoredCommandResult::IssueDecisionResolved {
                fact,
                changed: true,
                catalog_revision,
                ..
            }
            | StoredCommandResult::IssueDecisionRequested {
                fact,
                changed: true,
                catalog_revision,
            },
        )) = &end
        {
            self.record_issue_decision(fact, *catalog_revision);
        }
        if let StoredCommandEnd::Finished(StoredCommandOutcome::Done(
            StoredCommandResult::IssueIntervened { receipt },
        )) = &end
        {
            if receipt.changed {
                self.published_issue_change = true;
                if let Some(observer) = &mut self.issue_observer {
                    observer.request_sync(Instant::now());
                }
            }
            self.record_kernel_events(KernelEvent::issue_intervened(receipt));
        }
        if matches!(
            &end,
            StoredCommandEnd::Finished(StoredCommandOutcome::Done(
                StoredCommandResult::IssueAutonomyChanged { changed: true, .. }
                    | StoredCommandResult::IssueAccountQuotaRetryRequested { accepted: true }
            ))
        ) {
            self.published_issue_change = true;
            if let Some(observer) = &mut self.issue_observer {
                observer.request_sync(Instant::now());
            }
        }
        if is_binding_pause_command {
            self.published_issue_change = true;
        }
        if let StoredCommandEnd::Finished(StoredCommandOutcome::Done(result)) = &end {
            self.record_pr_creation_decision(result);
        }
        if is_issue_command {
            self.refresh_issue_autonomy_keepalive();
        }
        let rejection = match &end {
            StoredCommandEnd::Finished(StoredCommandOutcome::Rejected(rejection)) => {
                // 스펙의 표가 이 명령의 거절 이유를 모두 적어야 한다 (plan 18 K4-1).
                debug_assert!(
                    kind.spec().rejections.contains(&rejection.reason),
                    "the spec of `{}` does not list the rejection `{}`",
                    kind.name(),
                    rejection.reason.name()
                );
                Some(rejection.reason)
            }
            _ => None,
        };
        if let Some(op_id) = op_id {
            match (&end, rejection) {
                (_, Some(reason)) => self.reject_command(op_id, "", reason),
                (StoredCommandEnd::Failed(detail), None) => {
                    self.record_kernel_events(vec![KernelEvent::CommandCompleted {
                        task_mutation: None,
                        op_id,
                        thread_id: String::new(),
                        result: OperationEnd::Failed,
                        reason: None,
                        detail: Some(detail.clone()),
                    }]);
                }
                (StoredCommandEnd::Finished(outcome), None) => {
                    self.record_kernel_events(vec![KernelEvent::CommandCompleted {
                        task_mutation: match outcome {
                            StoredCommandOutcome::Done(result) => result.task_mutation_record(),
                            _ => None,
                        },
                        op_id,
                        thread_id: String::new(),
                        result: OperationEnd::Done,
                        reason: None,
                        detail: None,
                    }]);
                }
            }
        }
        if is_binding_pause_command {
            self.drain_binding_pause_outbox(Instant::now());
        }
        if is_evidence_command {
            self.drain_task_evidence_outbox(Instant::now());
        }
        let outcome =
            match workspace_directory.filter(|_| !is_issue_command && !is_evidence_command) {
                Some(workspace_directory) => self.dispatch_client_event(NativeClientEvent::core(
                    CoreInput::Command(AppCommand::RefreshPlanningRuntime {
                        workspace_directory,
                    }),
                )),
                None => NativeClientDispatchOutcome::Parallel(
                    NativeParallelDispatchOutcome::from_events(Vec::new()),
                ),
            };
        ClientCommandDispatch::Ran {
            outcome,
            operation: op_id.map(|op_id| OperationReceipt {
                op_id,
                rejection,
                replayed: false,
            }),
            stored: Some(end),
        }
    }

    /*
     * 명령을 받을지 정한다. 받으면 그 기록이고, 답이 이미 정해졌으면(확인 필요, 재전송, 키 문제) 그 답이다.
     *
     * 스펙의 효과 등급을 커널이 검사한다 (plan 18 K4-5, K-D1). 지우는 명령은 확인이 있어야 한다. 입구는 검사하지
     * 않는다. 그래서 모든 입구가 같은 규칙을 따른다. 받지 않은 명령은 연산이 아니므로 기록하지 않는다.
     */
    fn admit_client_command(
        &mut self,
        descriptor: Option<&KernelCommandDescriptor>,
    ) -> Result<Option<CommandAdmission>, Box<ClientCommandDispatch>> {
        if descriptor.is_some_and(|descriptor| {
            descriptor.command.spec().effect
                == crate::domain::kernel_spec::CommandEffect::Destructive
                && !descriptor.confirmed
        }) {
            return Err(Box::new(ClientCommandDispatch::ConfirmationRequired));
        }
        let admission = descriptor.map(|descriptor| self.admit_command(descriptor));
        match admission {
            Some(CommandAdmission::Replayed(receipt)) => {
                Err(Box::new(ClientCommandDispatch::Replayed(receipt)))
            }
            Some(CommandAdmission::KeyReused) => Err(Box::new(ClientCommandDispatch::KeyReused)),
            Some(CommandAdmission::KeyUnavailable) => {
                Err(Box::new(ClientCommandDispatch::KeyUnavailable))
            }
            Some(CommandAdmission::Recorded(_) | CommandAdmission::Unrecorded) | None => {
                Ok(admission)
            }
        }
    }

    /*
     * 저장 명령의 실행기를 붙인다 (plan 18 K4-9d). 저장소 잠금을 쥐 커널(Gateway 의 커널)이 붙인다. `workspace_dir`
     * 은 실행 뒤에 planning 을 다시 읽을 작업 공간이다.
     */
    pub(crate) fn attach_stored_commands(
        &mut self,
        port: Arc<dyn StoredCommandPort>,
        workspace_dir: &str,
    ) {
        self.stored_commands = Some((port, workspace_dir.to_string()));
    }

    /*
     * 클라이언트의 명령을 처리하기 전에 받는다 (plan 19 Q3-6). 같은 멱등 키의 같은 명령을 전에 받았으면 처음의
     * 영수증을 돌려주고, 부르는 쪽은 명령을 실행하지 않는다. 처음이면 `command_received` 를 기록한다. 그 기록의
     * sequence 가 연산 id 이다. 기록이 없는 커널(TUI, 기록을 읽지 못한 커널)은 영수증이 없고, 키가 있는 명령을
     * 실행하지 않는다. 가릴 수 없는 재전송을 조용히 두 번 실행하지 않기 위해서이다.
     */
    fn admit_command(&mut self, descriptor: &KernelCommandDescriptor) -> CommandAdmission {
        if self.kernel_events.is_none() {
            return match descriptor.idempotency_key {
                Some(_) => CommandAdmission::KeyUnavailable,
                None => CommandAdmission::Unrecorded,
            };
        }
        // 기록이 지운 범위의 명령은 잊는다. 다시 조립한 커널이 기억하는 범위와 같다.
        self.command_memory
            .forget_trimmed(self.last_kernel_sequence);
        if let Some(key) = &descriptor.idempotency_key {
            match self.command_memory.recall(key, &descriptor.fingerprint) {
                CommandRecall::Same(receipt) => return CommandAdmission::Replayed(receipt),
                CommandRecall::Different => return CommandAdmission::KeyReused,
                CommandRecall::Unknown => {}
            }
        }
        let op_id = self.last_kernel_sequence + 1;
        self.record_kernel_events(vec![KernelEvent::CommandReceived {
            op_id,
            command: descriptor.command.name().to_string(),
            thread_id: descriptor.thread_id.clone(),
            fingerprint: descriptor.fingerprint.clone(),
            idempotency_key: descriptor.idempotency_key.clone(),
            // 받을 때의 규칙을 적는다. 연산의 상태는 이 값으로 계산한다 (plan 18 K4-4).
            completion: Some(descriptor.command.spec().completion),
            caller: descriptor
                .caller
                .as_deref()
                .map(|caller| caller.chars().take(CALLER_NAME_MAX_CHARS).collect()),
        }]);
        if let Some(key) = &descriptor.idempotency_key {
            self.command_memory
                .remember(key, op_id, &descriptor.fingerprint);
        }
        CommandAdmission::Recorded(op_id)
    }

    /// 받은 명령을 커널이 바로 거절했다 (plan 19 Q3-6). 기록하고, 같은 키의 재전송에 같은 거절을 답하게 기억한다.
    fn reject_command(&mut self, op_id: i64, thread_id: &str, reason: ReasonCode) {
        self.command_memory.reject(op_id, reason);
        self.record_kernel_events(vec![KernelEvent::CommandRejected {
            op_id,
            thread_id: thread_id.to_string(),
            reason,
        }]);
    }

    /// 사건에 번호를 붙여 기록기에 넘기고, 클라이언트에 보낼 자리에 둔다. 기록기가 없으면(TUI) 버린다.
    fn record_kernel_events(&mut self, events: Vec<KernelEvent>) {
        if self.kernel_events.is_none() {
            return;
        }
        let records = self.number_kernel_records(events);
        if let Some(recorder) = &self.kernel_events {
            recorder.record(records.clone());
        }
        self.recent_kernel_records.extend(records.iter().cloned());
        while self.recent_kernel_records.len() > RECENT_KERNEL_RECORDS {
            self.recent_kernel_records.pop_front();
        }
        self.published_kernel_records.extend(records);
    }

    /*
     * 연산 하나의 상태와 기록을 읽는다 (plan 18 K4-4). 상태는 저장하지 않고 그 연산의 기록에서 계산한다. 기록이 없는
     * 커널은 `unknown` 을 답한다.
     *
     * shortcut: 연산 id 뒤의 기록을 모두 읽어 거른다 (보존 한도는 10,000개, 한 쪽은 500개). 연산 조회가 잦아지면
     * 저장소에 연산 id 로 읽는 조회를 더한다.
     */
    pub(crate) fn kernel_operation(&self, op_id: i64) -> anyhow::Result<OperationStatus> {
        // 연산 id 는 기록의 sequence 이고 1 부터이다. 그보다 작은 값은 기록을 읽지 않고 답한다.
        if op_id < 1 {
            return Ok(OperationStatus::from_records(op_id, Vec::new()));
        }
        let mut records = Vec::new();
        if let Some((log, workspace_dir)) = &self.kernel_event_log {
            let mut after = op_id - 1;
            loop {
                let page =
                    log.load_kernel_events_after(workspace_dir, after, MAX_KERNEL_EVENT_PAGE)?;
                let read_to_the_end = page.next_after == after;
                after = page.next_after;
                records.extend(page.records);
                if read_to_the_end {
                    break;
                }
            }
        }
        let stored_to = records.last().map_or(op_id - 1, |record| record.sequence);
        records.extend(
            self.recent_kernel_records
                .iter()
                .filter(|record| record.sequence > stored_to)
                .cloned(),
        );
        Ok(OperationStatus::from_records(op_id, records))
    }

    /// 사건에 기록 sequence 와 시각을 붙인다 (plan 19 Q3-3b). 기록과 실시간 이벤트가 같은 sequence 를 쓴다.
    fn number_kernel_records(&mut self, events: Vec<KernelEvent>) -> Vec<RecordedKernelEvent> {
        let recorded_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
        events
            .into_iter()
            .map(|event| {
                self.last_kernel_sequence += 1;
                RecordedKernelEvent {
                    sequence: self.last_kernel_sequence,
                    recorded_at: recorded_at.clone(),
                    event,
                }
            })
            .collect()
    }

    /*
     * Gateway 가 본 클라이언트 턴의 끝을 기록한다 (#2818). core 를 거치지 않으므로 커널의 턴 자리, 제출, 연산을 바꾸지
     * 않는다. 기록기가 없는 커널(TUI)은 버린다.
     */
    pub(crate) fn record_observed_turn_end(
        &mut self,
        thread_id: String,
        turn_id: String,
        outcome: crate::domain::kernel_event::TurnEndOutcome,
    ) {
        self.record_kernel_events(vec![KernelEvent::ObservedTurnEnded {
            thread_id,
            turn_id,
            outcome,
        }]);
    }

    /// 클라이언트에 보낼 새 기록을 꺼낸다 (plan 19 Q3-3b). 커널 호스트가 dispatch 결과를 나눈 뒤 부른다.
    pub(crate) fn take_published_kernel_records(&mut self) -> Vec<RecordedKernelEvent> {
        std::mem::take(&mut self.published_kernel_records)
    }

    /*
     * 판단 사건 기록을 붙인다 (plan 19 Q3-1). 먼저 그 작업 공간의 기록에서 끝나지 않은 남긴 프롬프트를 읽어 core 에
     * 되돌린다. core 는 쉴 때 그 프롬프트를 한 번 다시 낸다 (Q2-3). 기록의 마지막 sequence 도 읽는다 (Q3-3b). 하나라도
     * 읽지 못하면 기록을 붙이지 않는다. sequence 를 모르면 쓸 때 이미 있는 sequence 와 부딪힌다.
     *
     * 이전 커널이 열어 둔 승인은 잃은 것으로 닫는다 (Q3-5). 그 요청은 이전 커널의 app-server 접속에 온 것이라서 이
     * 커널은 답할 수 없다. 클라이언트는 기록에서 "요청, 잃음"을 보고 그 일을 다시 낼지 정한다.
     */
    pub(crate) fn attach_kernel_event_log(
        &mut self,
        log: Arc<dyn KernelEventLogPort>,
        workspace_dir: &str,
    ) {
        let read = log
            .load_kernel_events(workspace_dir, &THREAD_PROMPT_QUEUE_KINDS)
            .and_then(|prompts| {
                let approvals = log.load_kernel_events(workspace_dir, &APPROVAL_KINDS)?;
                let commands = log.load_kernel_events(workspace_dir, &COMMAND_KINDS)?;
                let operations = log.load_kernel_events(workspace_dir, &OPERATION_KINDS)?;
                let configuration = log.load_kernel_events(workspace_dir, &AUTO_FOLLOW_KINDS)?;
                Ok((
                    prompts,
                    approvals,
                    commands,
                    operations,
                    configuration,
                    log.last_kernel_event_sequence(workspace_dir)?,
                ))
            });
        let (open, lost_approvals, lost_work, last_sequence) = match read {
            Ok((prompts, approvals, commands, operations, configuration, last_sequence)) => {
                if let Some(KernelEvent::AutoFollowConfigured {
                    max_auto_turns,
                    continuation_paused,
                }) = configuration.last()
                {
                    self.core
                        .runtime
                        .dispatch_command(AppCommand::SetAutoFollowMaxTurns {
                            value: *max_auto_turns,
                        });
                    if *continuation_paused {
                        self.core
                            .runtime
                            .dispatch_command(AppCommand::PausePostTurnContinuation);
                    }
                    // Restoring policy is not a new configuration change.
                    self.core.runtime.take_kernel_records();
                }
                // 이전 커널이 받은 명령의 멱등 키를 되돌린다 (Q3-6). 재전송은 커널을 다시 켜도 한 번만 실행된다.
                self.command_memory = CommandMemory::from_events(commands);
                (
                    open_queued_thread_prompts(prompts),
                    open_approvals(approvals),
                    // 이전 커널이 열어 둔 턴과 연산이다 (K4-4). 큐에 남은 프롬프트의 연산은 여기에 없다.
                    restart_closures(&operations),
                    last_sequence,
                )
            }
            Err(error) => {
                tracing::warn!(
                    error_chars = error.to_string().chars().count(),
                    "kernel event log read failed; the kernel records nothing and restores nothing"
                );
                return;
            }
        };
        self.last_kernel_sequence = last_sequence;
        self.kernel_stream = Some(KernelEventStream {
            id: format!("{:032x}", rand::random::<u128>()),
            base: last_sequence,
        });
        self.kernel_events = Some(KernelEventRecorder::start(
            log.clone(),
            workspace_dir.to_string(),
        ));
        self.kernel_event_log = Some((log, workspace_dir.to_string()));
        self.record_kernel_events(
            lost_approvals
                .iter()
                .map(|approval| approval.resolved(ApprovalResolution::Lost))
                .collect(),
        );
        // 열린 턴과 연산도 잃은 것으로 닫는다 (K4-4). 되돌린 프롬프트를 다시 내기 전에 적는다.
        self.record_kernel_events(lost_work);
        self.drain_issue_work_outbox();
        self.drain_task_evidence_outbox(Instant::now());
        self.drain_binding_pause_outbox(Instant::now());
        if !open.is_empty() {
            // 아직 클라이언트가 없다. 결과는 조회로 보인다. 기록용 사건은 이 dispatch 안에서 기록된다.
            let _ = self.dispatch_core_input(CoreInput::Command(
                AppCommand::RestoreQueuedThreadPrompts(open),
            ));
        }
    }

    /*
     * 작업 공간의 git 상태를 관찰한다 (plan 20 §4.1). 기록이 붙은 뒤에 부른다. 기록이 없는 커널은 관찰하지 않는다.
     * 기록의 마지막 상태에서 시작하므로 커널이 꺼진 동안의 변화도 사건 하나가 된다. 그 기록을 읽지 못하면 첫 관찰로
     * 시작한다.
     */
    pub(crate) fn attach_repository_observer(&mut self, port: Arc<dyn RepositoryStatePort>) {
        let Some((log, workspace_dir)) = &self.kernel_event_log else {
            return;
        };
        self.repository_state = log
            .load_kernel_events(workspace_dir, &REPOSITORY_KINDS)
            .ok()
            .and_then(last_repository_state);
        self.repository_observer = Some(RepositoryObserver::start(port, workspace_dir.clone()));
    }

    /// 공급자 호출 없이 저장된 기본 설정을 읽은 뒤 관찰자를 붙인다.
    // 이슈 수집은 조립 계층이 소유한다. 호스트/조립용 메서드를 UI에 제공하는 facade로 넓히지 않는다.
    pub(super) fn attach_issue_collection(
        &mut self,
        service: Arc<IssueCollectionService>,
    ) -> anyhow::Result<()> {
        self.issue_observer = Some(IssueObserver::new(service.clone(), self.host_waker())?);
        self.issue_collection = Some(service);
        self.refresh_issue_autonomy_keepalive();
        self.drain_issue_work_outbox();
        Ok(())
    }

    pub(super) fn attach_task_evidence(&mut self, service: Arc<TaskEvidenceService>) {
        self.task_evidence = Some(service);
        self.drain_task_evidence_outbox(Instant::now());
    }

    pub(super) fn attach_task_verification(
        &mut self,
        service: Arc<TaskVerificationService>,
        handle: &TaskVerificationHandle,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.task_verification.is_none(),
            "host verification is already attached to this runtime"
        );
        let attached = service
            .initialize_live_owner(
                &chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            )
            .and_then(|()| handle.attach(&service));
        if let Err(error) = attached {
            service.shutdown();
            return Err(error);
        }
        self.task_verification = Some(service);
        self.drain_task_evidence_outbox(Instant::now());
        Ok(())
    }

    /// 저장소 커널 owner 만 부른다. 실패하면 검증은 쓸 수 없고(fail-closed) recipe 가 있는 완료는 보류된다.
    pub(super) fn attach_owned_task_verification(
        &mut self,
        handle: &TaskVerificationHandle,
        build: impl FnOnce(VerificationWake) -> anyhow::Result<Arc<TaskVerificationService>>,
    ) -> Option<Arc<TaskVerificationService>> {
        let waker = self.host_waker();
        let attached = build(Arc::new(move || waker.wake())).and_then(|service| {
            self.attach_task_verification(service.clone(), handle)
                .map(|()| service)
        });
        match attached {
            Ok(service) => Some(service),
            Err(error) => {
                tracing::warn!(
                    error = %format!("{error:#}"),
                    "host verification is unavailable; completions with a verification recipe stay held"
                );
                None
            }
        }
    }

    fn drain_task_evidence_outbox(&mut self, now: Instant) {
        let (Some(service), Some((log, workspace))) =
            (self.task_evidence.clone(), self.kernel_event_log.clone())
        else {
            self.task_evidence_outbox_deadline = None;
            return;
        };
        // 이 메서드와 recorder enqueue는 같은 kernel thread가 호출한다. 이 검사부터 직접 append까지
        // 앞선 sequence의 새 enqueue는 없다. 기존 writer를 기다리거나 별도 스레드를 만들지 않는다.
        if self
            .kernel_events
            .as_ref()
            .is_some_and(|recorder| !recorder.is_caught_up())
        {
            self.task_evidence_outbox_deadline = now.checked_add(Duration::from_secs(1));
            return;
        }
        let result = super::task_evidence_outbox::drain(
            &service,
            log.as_ref(),
            &workspace,
            &mut self.last_kernel_sequence,
        );
        self.recent_kernel_records
            .extend(result.records.iter().cloned());
        while self.recent_kernel_records.len() > RECENT_KERNEL_RECORDS {
            self.recent_kernel_records.pop_front();
        }
        self.published_kernel_records.extend(result.records);
        self.task_evidence_outbox_deadline = if result.retry {
            tracing::warn!("task evidence remains in the durable outbox");
            now.checked_add(Duration::from_secs(1))
        } else if result.more {
            Some(now)
        } else {
            None
        };
    }

    #[cfg(test)]
    pub(crate) fn attach_issue_observer_for_test(&mut self, observer: IssueObserver) {
        self.issue_observer = Some(observer);
    }

    pub(super) fn issue_collection_view(
        &self,
        now: Instant,
    ) -> anyhow::Result<IssueCollectionHostView> {
        let mut view = self
            .issue_observer
            .as_ref()
            .map(|observer| observer.view(now))
            .ok_or_else(|| anyhow::anyhow!("issue collection is unavailable"))?;
        // 표시와 조회는 실제 장부를 읽는다. 진행 중인 worker의 스케줄러 epoch는 바꾸지 않는다.
        if let Some(service) = &self.issue_collection {
            self.issue_automation_keepalive.set(false);
            view.projection = service.projection()?;
            view.autonomy = service.autonomy_state();
            view.binding_pause = view.projection.state.binding_id.as_ref().and_then(|id| {
                service
                    .binding_pause_service()
                    .and_then(|pause| pause.state(id).ok())
            });
            self.remember_issue_autonomy(&view.autonomy);
        }
        if view.projection.state.config.mode == IssueCollectionMode::Off {
            view.collecting = false;
            view.next_poll_after_ms = None;
        }
        Ok(view)
    }

    pub(super) fn issue_collection_page(
        &self,
        query: &IssueCollectionQuery,
    ) -> anyhow::Result<IssueCollectionPage> {
        self.issue_collection
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("issue collection is unavailable"))?
            .issues(query)
    }

    pub(super) fn live_attention_sources(
        &self,
    ) -> anyhow::Result<super::attention::LiveAttentionSources> {
        let decisions = self
            .issue_collection
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("issue collection is unavailable"))?
            .open_decisions()?;
        let recent_turns = self
            .recent_kernel_records
            .iter()
            .filter(|record| {
                matches!(
                    record.event,
                    KernelEvent::TurnStarted { .. }
                        | KernelEvent::TurnEnded { .. }
                        | KernelEvent::ObservedTurnEnded { .. }
                )
            })
            .cloned()
            .collect();
        Ok(super::attention::LiveAttentionSources {
            decisions,
            recent_turns,
        })
    }

    pub(super) fn issue_automation_policy(&self) -> Option<IssueAutomationPolicyInspection> {
        self.issue_collection
            .as_ref()
            .and_then(|service| service.policy_inspection())
    }

    pub(super) fn issue_collection_detail(
        &self,
        issue: &IssueReference,
    ) -> anyhow::Result<IssueCollectionDetail> {
        let mut detail = self
            .issue_collection
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("issue collection is unavailable"))?
            .issue(issue)?;
        if detail.item.is_some() {
            detail.timeline = Some(self.issue_timeline(issue));
        }
        Ok(detail)
    }

    fn replace_issue_projection(&mut self, projection: IssueCollectionProjection, now: Instant) {
        if let Some(observer) = &mut self.issue_observer {
            self.published_issue_change |= observer.replace_projection(projection, now);
        }
    }

    fn dispatch_issue_sync(&mut self) -> ClientCommandDispatch {
        let Some(observer) = &mut self.issue_observer else {
            return ClientCommandDispatch::Rejected(ReasonCode::KernelUnreachable);
        };
        if !observer.request_sync(Instant::now()) {
            return ClientCommandDispatch::Rejected(ReasonCode::IssueAutomationOff);
        }
        ClientCommandDispatch::Ran {
            outcome: NativeClientDispatchOutcome::Parallel(
                NativeParallelDispatchOutcome::from_events(Vec::new()),
            ),
            operation: None,
            stored: None,
        }
    }

    fn poll_issue_observer(&mut self, now: Instant) {
        let execution_enabled = self.parallel_mode_enabled();
        let Some(observer) = &mut self.issue_observer else {
            return;
        };
        let at_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        observer.set_execution_enabled(execution_enabled, now);
        let cycle = observer.poll(now, at_unix_ms);
        self.published_issue_change |= cycle.changed;
        if cycle.changed {
            self.refresh_issue_autonomy_keepalive();
        }
        self.record_issue_committed(cycle.committed);
    }

    /// 저장 확정 결과만 전달한다. 외부 클라이언트는 이 기록 경계를 직접 호출하지 않는다.
    /// fact는 ID·판·상태만 가지며 질문이나 답변 note를 포함하지 않는다.
    fn record_issue_decision(
        &mut self,
        fact: &crate::domain::issue_automation::decision::IssueDecisionFact,
        revision: u64,
    ) {
        let event =
            if fact.state == crate::domain::issue_automation::decision::IssueDecisionState::Open {
                KernelEvent::issue_decision_requested(fact, revision)
            } else {
                KernelEvent::issue_decision_resolved(fact, revision)
            };
        self.published_issue_change = true;
        if let Some(observer) = &mut self.issue_observer {
            let now = Instant::now();
            observer.request_sync(now);
            observer.request_tracking(now);
        }
        self.record_kernel_events(vec![event]);
    }

    #[cfg(test)]
    pub(crate) fn record_issue_decision_for_test(
        &mut self,
        fact: &crate::domain::issue_automation::decision::IssueDecisionFact,
        revision: u64,
    ) {
        self.record_issue_decision(fact, revision);
    }

    fn record_issue_committed(&mut self, committed: Vec<IssueObserverCommittedFact>) {
        let records = committed
            .into_iter()
            .flat_map(|fact| match fact {
                IssueObserverCommittedFact::Intervened(receipt) => {
                    KernelEvent::issue_intervened(&receipt)
                }
                IssueObserverCommittedFact::Tracked(fact) => vec![KernelEvent::issue_tracked(
                    &fact.issue,
                    fact.binding_id.as_str(),
                    fact.revision,
                )],
                IssueObserverCommittedFact::Coordinated(fact) => vec![match *fact {
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::AccountQuotaChanged =>
                        return Vec::new(),
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::FeedbackPosted(event) =>
                        KernelEvent::issue_feedback_posted(&event),
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::Triaged(fact) => KernelEvent::issue_triaged(
                        &fact.issue, fact.binding_id.as_str(), fact.revision, fact.gate_revision, &fact.policy_version,
                    ),
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::Decision { fact, revision } => {
                        if fact.state == crate::domain::issue_automation::decision::IssueDecisionState::Open {
                            KernelEvent::issue_decision_requested(&fact, revision)
                        } else { KernelEvent::issue_decision_resolved(&fact, revision) }
                    }
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::DecisionReminded(event) =>
                        KernelEvent::issue_decision_reminded(&event),
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::DecisionArbiterFinished(event) =>
                        KernelEvent::issue_decision_arbiter_finished(&event),
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::WorkSubmitted {
                        event_id, issue, work_order_id, task_ids, revision } => KernelEvent::IssueWorkSubmitted {
                            event_id, issue: (&issue).into(), work_order_id, task_ids, revision },
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::WorkPermitGranted {
                        event_id, issue, work_order_id, source_sha, gate_revision, delivery, revision } => KernelEvent::IssueWorkPermitGranted {
                            event_id, issue: (&issue).into(), work_order_id, source_sha, gate_revision, delivery, revision },
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::ExecutionProgressed {
                        event_id, issue, work_order_id, progress, revision } => KernelEvent::IssueExecutionProgressed {
                            event_id, issue: (&issue).into(), work_order_id, progress, revision },
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::Integrated {
                        event_id, issue, work_order_id, integration, revision } => KernelEvent::IssueIntegrated {
                            event_id, issue: (&issue).into(), work_order_id, integration, revision },
                    crate::application::service::issue_coordinator::IssueCoordinatorFact::ExternalClosed {
                        event_id, issue, observation_revision, revision, .. } => KernelEvent::IssueClosed {
                            event_id,
                            issue: (&issue).into(),
                            origin: crate::domain::kernel_event::IssueClosureRecordOrigin::ProviderObservation,
                            intent_id: None,
                            actor_id: None,
                            closure_event_id: None,
                            observation_revision: Some(observation_revision),
                            revision,
                        },
                }],
                IssueObserverCommittedFact::Triaged(fact) => vec![KernelEvent::issue_triaged(
                    &fact.issue,
                    fact.binding_id.as_str(),
                    fact.revision,
                    fact.gate_revision,
                    &fact.policy_version,
                )],
            })
            .collect::<Vec<_>>();
        for record in records {
            if record.issue_work_event_id().is_some() {
                self.record_issue_work_event(record);
            } else {
                self.record_kernel_events(vec![record]);
            }
        }
    }

    /// Observe가 Off여도 과거 확정 사실은 재접속 때 전달한다. 원격 호출은 없다.
    fn drain_issue_work_outbox(&mut self) {
        let Some(coordinator) = self
            .issue_collection
            .as_ref()
            .and_then(|service| service.coordinator_service())
        else {
            return;
        };
        loop {
            let Ok(pending) = coordinator.pending_facts() else {
                return;
            };
            if pending.is_empty() {
                return;
            }
            self.record_issue_committed(
                pending
                    .clone()
                    .into_iter()
                    .map(Box::new)
                    .map(IssueObserverCommittedFact::Coordinated)
                    .collect(),
            );
            if coordinator.pending_facts().ok().as_ref() == Some(&pending) {
                return;
            }
        }
    }

    /// outbox 사실은 kernel append 확정 후에만 ack한다. ack 유실은 영속 receipt로 중복을 막는다.
    fn record_issue_work_event(&mut self, event: KernelEvent) {
        let Some(event_id) = event.issue_work_event_id().map(str::to_owned) else {
            return;
        };
        let Some((log, workspace)) = self.kernel_event_log.clone() else {
            return;
        };
        let result = (|| -> anyhow::Result<()> {
            if !log.has_issue_work_event(&workspace, &event_id)? {
                let records = self.number_kernel_records(vec![event]);
                log.append_kernel_events(&workspace, &records)?;
                self.recent_kernel_records.extend(records.iter().cloned());
                while self.recent_kernel_records.len() > RECENT_KERNEL_RECORDS {
                    self.recent_kernel_records.pop_front();
                }
                self.published_kernel_records.extend(records);
            }
            if let Some(coordinator) = self
                .issue_collection
                .as_ref()
                .and_then(|service| service.coordinator_service())
            {
                coordinator.acknowledge_event(&event_id)?;
            }
            Ok(())
        })();
        if result.is_err() {
            tracing::warn!("issue work event remains in the durable outbox");
        }
    }

    pub(super) fn take_issue_collection_update(
        &mut self,
        now: Instant,
    ) -> Option<IssueCollectionHostView> {
        if !std::mem::take(&mut self.published_issue_change) {
            return None;
        }
        // 로컬 읽기 실패를 낡은 투영으로 감추지 않는다. 명시 조회는 오류를 반환한다.
        self.issue_collection_view(now).ok()
    }

    /// 관찰한 상태가 지난 기록과 다르면 사건을 기록한다. 같은 상태는 기록하지 않는다.
    fn record_repository_state(&mut self, current: RepositoryState) {
        if let Some(event) = current.change_from(self.repository_state.as_ref()) {
            self.repository_state = Some(current);
            self.record_kernel_events(vec![event]);
        }
    }

    /// 커널에 남은 일이 있다 (plan 18 K3-5). core 의 턴·승인·자동 후속·평가·planning 작업, 또는 병렬 제어부의
    /// 일(켜진 병렬 모드, 열린 epoch, 진행 중인 제어 효과, 배분된 작업 스레드)이다. 커널을 내려도 되는지 볼 때 쓴다.
    /// 확인된 Gated/Auto는 클라이언트가 없어도 진행한다. Observe/Propose의 읽기는 idle 종료를 막지 않는다.
    pub(crate) fn has_remaining_work(&self) -> bool {
        self.core.runtime.has_remaining_work()
            || self.parallel_control_plane.has_remaining_work()
            || self.issue_automation_keepalive.get()
            || self.task_evidence_outbox_deadline.is_some()
            || self.has_pending_pr_creation_decision()
            || self.binding_pause_outbox_deadline.is_some()
            || self
                .binding_pause
                .as_ref()
                .is_some_and(|service| service.has_pending())
            || self
                .binding_admission
                .as_ref()
                .is_some_and(|admission| admission.has_inflight())
            || self
                .task_verification
                .as_ref()
                .is_some_and(|service| service.has_pending())
    }

    /// Called only when attachment, issue commands or observer state changes, never by idle checks.
    fn refresh_issue_autonomy_keepalive(&self) {
        self.issue_automation_keepalive.set(false);
        if let Some(service) = &self.issue_collection {
            self.remember_issue_autonomy(&service.autonomy_state());
        }
    }

    fn remember_issue_autonomy(
        &self,
        autonomy: &crate::domain::issue_automation::autonomy::IssueAutonomyProjection,
    ) {
        use crate::domain::issue_automation::IssueAutomationAutonomy;
        use crate::domain::issue_automation::autonomy::IssueAutonomyProjection;
        self.issue_automation_keepalive.set(matches!(
            autonomy,
            IssueAutonomyProjection::Ready(state)
                if !state.pending
                    && matches!(
                        state.effective_level,
                        IssueAutomationAutonomy::Gated | IssueAutomationAutonomy::Auto
                    )
        ));
    }

    /// 런타임을 다른 스레드로 옮긴 뒤에도 병렬 epoch 를 확인한다.
    #[cfg(test)]
    pub(crate) fn parallel_automation_probe_for_test(
        &self,
    ) -> impl Fn(&str, u64) -> bool + Send + 'static {
        let control_plane = self.parallel_control_plane.clone();
        move |workspace_directory, epoch_id| {
            control_plane.automation_epoch_is_active(workspace_directory, epoch_id)
        }
    }

    pub(crate) fn parallel_control_plane_projection(
        &self,
    ) -> ParallelModeControlPlanePresentationProjection {
        client_control_plane_projection(self.parallel_control_plane.presentation_projection())
    }

    pub(crate) fn parallel_epoch_snapshot(&self) -> ParallelModeControlPlaneEpochSnapshot {
        client_epoch_snapshot(self.parallel_control_plane.epoch_snapshot())
    }

    pub(crate) fn current_parallel_epoch_id_for_workspace(
        &self,
        workspace_directory: &str,
    ) -> Option<u64> {
        self.parallel_control_plane
            .current_epoch_id_for_workspace(workspace_directory)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn last_parallel_automation_trigger(&self) -> Option<ParallelModeAutomationTrigger> {
        self.parallel_control_plane.last_automation_trigger()
    }

    #[cfg(test)]
    pub(crate) fn begin_test_turn_submission(&mut self) -> TurnSubmissionCorrelation {
        self.core.runtime.begin_test_turn_submission()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn test_post_turn_evaluation_is_in_flight(
        &self,
        thread_id: &str,
        completed_turn_id: &str,
    ) -> bool {
        self.core
            .runtime
            .test_post_turn_evaluation_is_in_flight(thread_id, completed_turn_id)
    }

    #[cfg(test)]
    pub(crate) fn force_parallel_mode_for_test(
        &self,
        workspace_directory: impl Into<String>,
        enabled: bool,
    ) {
        self.parallel_control_plane
            .force_mode_for_test(workspace_directory, enabled);
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn force_parallel_initial_pool_reset_completed_for_test(&self, completed: bool) {
        self.parallel_control_plane
            .force_initial_pool_reset_completed_for_test(completed);
    }

    #[cfg(test)]
    pub(crate) fn force_parallel_epoch_for_test(
        &self,
        workspace_directory: impl Into<String>,
        epoch_id: u64,
    ) {
        self.parallel_control_plane
            .force_epoch_for_test(workspace_directory, epoch_id);
    }

    #[cfg(test)]
    pub(crate) fn parallel_automation_epoch_is_active_for_test(
        &self,
        workspace_directory: &str,
        epoch_id: u64,
    ) -> bool {
        self.parallel_control_plane
            .automation_epoch_is_active(workspace_directory, epoch_id)
    }

    #[cfg(test)]
    pub(crate) fn recv_parallel_completion_for_test(
        &self,
        timeout: Duration,
    ) -> ParallelModeControlPlaneBackgroundEvent {
        self.parallel_completion_rx
            .recv_timeout(timeout)
            .expect("parallel completion should return through the private client-runtime mailbox")
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn force_parallel_supervisor_refresh_in_flight_for_test(
        &self,
        workspace_directory: impl Into<String>,
        epoch_id: u64,
    ) -> crate::application::service::parallel_mode::control_plane::ParallelModeControlPlaneEffectId
    {
        self.parallel_control_plane
            .force_supervisor_refresh_in_flight_for_test(workspace_directory, epoch_id)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn parallel_control_effect_in_flight_for_test(&self) -> bool {
        self.parallel_control_plane.control_effect_in_flight()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn parallel_supervisor_refresh_in_flight_for_test(&self) -> bool {
        self.parallel_control_plane.supervisor_refresh_in_flight()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn parallel_orchestrator_wake_in_flight_for_test(&self) -> bool {
        self.parallel_control_plane.orchestrator_wake_in_flight()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn parallel_supervisor_refresh_due_for_test(
        &self,
        now: Instant,
        activity_pulse_visible: bool,
    ) -> bool {
        self.parallel_control_plane
            .supervisor_refresh_due(now, activity_pulse_visible)
    }
}

impl NativeClientPort for NativeClientRuntime {
    fn run_host_cycle(
        &mut self,
        now: Instant,
        wait: Duration,
        max_inputs: usize,
    ) -> Vec<NativeClientDispatchOutcome> {
        NativeClientRuntime::run_host_cycle(self, now, wait, max_inputs)
    }

    fn dispatch_client_event(&mut self, event: NativeClientEvent) -> NativeClientDispatchOutcome {
        NativeClientRuntime::dispatch_client_event(self, event)
    }

    #[cfg(test)]
    fn poll_pending_client_event(&mut self) -> Option<NativeClientDispatchOutcome> {
        NativeClientRuntime::poll_pending_client_event(self)
    }

    fn snapshot(&self) -> AppSnapshot {
        NativeClientRuntime::snapshot(self)
    }

    fn revisioned_planning_parallel_projection(&self) -> RevisionedPlanningParallelProjection {
        NativeClientRuntime::revisioned_planning_parallel_projection(self)
    }

    fn parallel_mode_projection(&self) -> ParallelModeProjection {
        NativeClientRuntime::parallel_mode_projection(self)
    }

    fn parallel_mode_enabled(&self) -> bool {
        NativeClientRuntime::parallel_mode_enabled(self)
    }

    #[cfg(test)]
    fn current_parallel_epoch_id_for_workspace(&self, workspace_directory: &str) -> Option<u64> {
        NativeClientRuntime::current_parallel_epoch_id_for_workspace(self, workspace_directory)
    }

    fn parallel_control_plane_projection(&self) -> ParallelModeControlPlanePresentationProjection {
        NativeClientRuntime::parallel_control_plane_projection(self)
    }

    fn parallel_epoch_snapshot(&self) -> ParallelModeControlPlaneEpochSnapshot {
        NativeClientRuntime::parallel_epoch_snapshot(self)
    }

    #[cfg(test)]
    fn dispatch_parallel_completion_for_test(
        &mut self,
        event: ParallelModeControlPlaneBackgroundEvent,
    ) -> NativeClientDispatchOutcome {
        NativeClientRuntime::dispatch_parallel_completion_for_test(self, event)
    }

    #[cfg(test)]
    fn begin_test_turn_submission(&mut self) -> TurnSubmissionCorrelation {
        NativeClientRuntime::begin_test_turn_submission(self)
    }

    #[cfg(test)]
    fn force_parallel_mode_for_test(&self, workspace_directory: &str, enabled: bool) {
        NativeClientRuntime::force_parallel_mode_for_test(self, workspace_directory, enabled);
    }

    #[cfg(test)]
    fn force_parallel_epoch_for_test(&self, workspace_directory: &str, epoch_id: u64) {
        NativeClientRuntime::force_parallel_epoch_for_test(self, workspace_directory, epoch_id);
    }

    #[cfg(test)]
    fn parallel_automation_epoch_is_active_for_test(
        &self,
        workspace_directory: &str,
        epoch_id: u64,
    ) -> bool {
        NativeClientRuntime::parallel_automation_epoch_is_active_for_test(
            self,
            workspace_directory,
            epoch_id,
        )
    }

    #[cfg(test)]
    fn recv_parallel_completion_for_test(
        &self,
        timeout: Duration,
    ) -> ParallelModeControlPlaneBackgroundEvent {
        NativeClientRuntime::recv_parallel_completion_for_test(self, timeout)
    }
}

#[cfg(test)]
mod issue_observer_tests;

#[cfg(test)]
pub(crate) mod tests {
    mod binding_pause;
    use std::cell::Cell;
    use std::sync::Arc;

    use super::*;
    use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
    use crate::core::app::PostTurnAuthoritySnapshot;
    use crate::core::app::{
        CoreEffect, CoreEffectCompletion, ParallelPeekLoadCorrelation,
        PlanningRuntimeRefreshCorrelation, TurnStreamEvent,
    };
    use crate::domain::conversation::{
        ConversationRuntimeControlTruth, ConversationSnapshot, ConversationTurnOptions,
    };
    use crate::domain::conversation_runtime_envelope::{
        ConversationRuntimeConfigurationRequest, ConversationRuntimeEnvelope,
    };
    use crate::domain::planning::{
        PlanningWorkerPanelState, PostTurnExecution, PostTurnOutcome, PostTurnProvenance,
        PostTurnQueuedPrompt, RuntimeProjection, TurnSnapshotCapture,
    };
    use crate::domain::recent_sessions::{SessionCatalog, SessionCatalogRequest};
    use crate::domain::turn_terminal::{
        ConversationTurnApplicationDelivery, ConversationTurnTerminalReceipt,
    };
    use crate::test_utils::kernel_services::{
        test_parallel_mode_control_plane_composition, test_planning_services,
    };

    #[test]
    fn route_resolution_prioritizes_parallel_consumption_then_exact_auto_submit_gate() {
        assert_eq!(
            post_turn_route_resolution(true, true, true),
            PostTurnRouteResolution::ParallelConsumed
        );
        assert_eq!(
            post_turn_route_resolution(true, false, true),
            PostTurnRouteResolution::AutoSubmit
        );
        assert_eq!(
            post_turn_route_resolution(true, false, false),
            PostTurnRouteResolution::NoContinuation
        );
        assert_eq!(
            post_turn_route_resolution(false, false, true),
            PostTurnRouteResolution::NoContinuation
        );
    }

    #[test]
    fn parallel_post_turn_route_requires_the_thread_policy_gate() {
        let mut snapshot = AppSnapshot::initial();
        let route_calls = Cell::new(0);

        snapshot
            .conversation_runtime
            .auto_follow
            .continuation_paused = true;
        let blocked = route_parallel_post_turn_when_allowed(&snapshot.conversation_runtime, || {
            route_calls.set(route_calls.get() + 1);
        });
        assert!(blocked.is_none());
        assert_eq!(route_calls.get(), 0);

        snapshot
            .conversation_runtime
            .auto_follow
            .parallel_rearmed_after_stop = true;
        let allowed = route_parallel_post_turn_when_allowed(&snapshot.conversation_runtime, || {
            route_calls.set(route_calls.get() + 1);
        });
        assert_eq!(allowed, Some(()));
        assert_eq!(route_calls.get(), 1);
    }

    #[test]
    fn a_stale_route_marker_does_nothing_without_an_awaiting_route() {
        // plan 19 Q2-2: the host takes its steps from the post-turn state, not from markers. A marker whose
        // evaluation no longer awaits a route cannot reach the parallel control plane, and it never reaches clients.
        let mut runtime = native_client_runtime_for_routing_test();
        let stale = post_turn_correlation(7);
        let outcome = CoreDispatchOutcome {
            events: vec![
                AppEvent::ParallelModeSupervisorSnapshotInvalidated,
                routing_event(&stale),
                AppEvent::PostTurnEvaluationDue {
                    planning_workspace_directory: "/workspace".to_string(),
                },
            ],
            effects: Vec::new(),
            snapshot: Arc::new(AppSnapshot::initial()),
        };

        let NativeClientDispatchOutcome::Core(reconciled) = runtime.reconcile_post_turn(outcome)
        else {
            panic!("no route was taken, so the outcome stays Core-only");
        };
        assert_eq!(
            reconciled.events,
            vec![AppEvent::ParallelModeSupervisorSnapshotInvalidated]
        );
        assert!(reconciled.effects.is_empty());
    }

    #[test]
    fn a_step_result_replaces_its_marker_before_later_events() {
        let post_turn = post_turn_correlation(7);
        let refresh = PlanningRuntimeRefreshCorrelation::new(3, "/workspace");
        let mut resolved_snapshot = AppSnapshot::initial();
        resolved_snapshot.revision = 2;
        let mut outcome = CoreDispatchOutcome {
            events: vec![
                AppEvent::ParallelModeSupervisorSnapshotInvalidated,
                routing_event(&post_turn),
                AppEvent::PlanningRuntimeRefreshStarted {
                    correlation: refresh.clone(),
                },
            ],
            effects: vec![CoreEffect::LoadParallelPeekConversation {
                correlation: ParallelPeekLoadCorrelation::new(1, "thread-initial"),
            }],
            snapshot: Arc::new(AppSnapshot::initial()),
        };
        let resolved = CoreDispatchOutcome {
            events: vec![
                AppEvent::SnapshotChanged(Arc::new(resolved_snapshot.clone())),
                AppEvent::PostTurnEvaluationCompleted {
                    correlation: post_turn.clone(),
                    execution: Box::new(post_turn_execution(&post_turn)),
                    route_resolution: PostTurnRouteResolution::NoContinuation,
                },
            ],
            effects: vec![CoreEffect::LoadParallelPeekConversation {
                correlation: ParallelPeekLoadCorrelation::new(2, "thread-resolved"),
            }],
            snapshot: Arc::new(resolved_snapshot),
        };
        let anchor = route_marker_index(&outcome.events, &post_turn);
        assert_eq!(anchor, Some(1));
        splice_post_turn_step(&mut outcome, anchor, resolved);

        assert!(matches!(
            outcome.events.as_slice(),
            [
                AppEvent::ParallelModeSupervisorSnapshotInvalidated,
                AppEvent::SnapshotChanged(_),
                AppEvent::PostTurnEvaluationCompleted {
                    correlation,
                    route_resolution: PostTurnRouteResolution::NoContinuation,
                    ..
                },
                AppEvent::PlanningRuntimeRefreshStarted {
                    correlation: refresh_correlation,
                },
            ] if correlation == &post_turn && refresh_correlation == &refresh
        ));
        assert_eq!(outcome.effects.len(), 2);
        assert_eq!(outcome.snapshot.revision, 2);
    }

    #[test]
    fn anchors_match_the_step_and_a_missing_anchor_appends() {
        let current = post_turn_correlation(8);
        let events = vec![
            routing_event(&post_turn_correlation(7)),
            AppEvent::PostTurnEvaluationDue {
                planning_workspace_directory: "/other".to_string(),
            },
            AppEvent::PostTurnEvaluationDue {
                planning_workspace_directory: "/workspace".to_string(),
            },
        ];
        let route = PostTurnHostStep::RouteContinuation(Box::new(PostTurnRouteWork {
            correlation: current.clone(),
            execution: Box::new(post_turn_execution(&current)),
            runtime: AppSnapshot::initial().conversation_runtime,
        }));
        let evaluation = PostTurnHostStep::StartEvaluation {
            planning_workspace_directory: "/workspace".to_string(),
        };

        assert_eq!(post_turn_anchor_index(&events, &route), None);
        assert_eq!(post_turn_anchor_index(&events, &evaluation), Some(2));

        let mut outcome = CoreDispatchOutcome {
            events: vec![AppEvent::ParallelModeSupervisorSnapshotInvalidated],
            effects: Vec::new(),
            snapshot: Arc::new(AppSnapshot::initial()),
        };
        let appended = CoreDispatchOutcome {
            events: vec![AppEvent::ThreadActivityChanged(Vec::new())],
            effects: Vec::new(),
            snapshot: Arc::new(AppSnapshot::initial()),
        };
        splice_post_turn_step(&mut outcome, None, appended);
        assert_eq!(
            outcome.events,
            vec![
                AppEvent::ParallelModeSupervisorSnapshotInvalidated,
                AppEvent::ThreadActivityChanged(Vec::new()),
            ]
        );
    }

    #[test]
    fn missed_post_turn_markers_are_picked_up_on_the_next_dispatch() {
        // plan 19 Q2-2: core inputs that bypass the host drop their markers. The next host dispatch (a Tick)
        // still sees the due evaluation and then the awaiting route in the post-turn state and continues.
        let mut runtime = native_client_runtime_for_routing_test();
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
            AppCommand::PausePostTurnContinuation,
        )));
        let turn_correlation = runtime.begin_test_turn_submission();
        for event in completed_turn_stream_events("thread-1", "turn-1") {
            let _ = runtime
                .core
                .runtime
                .dispatch_input(CoreInput::ConversationStreamUpdated {
                    correlation: turn_correlation,
                    event,
                });
        }
        assert!(matches!(
            runtime.core.runtime.next_post_turn_host_step(),
            Some(PostTurnHostStep::StartEvaluation { .. })
        ));

        let NativeClientDispatchOutcome::Core(started) =
            runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Tick {
                now: Instant::now(),
            }))
        else {
            panic!("starting an evaluation is a Core-only step");
        };
        assert!(
            started
                .events
                .iter()
                .any(|event| matches!(event, AppEvent::PostTurnEvaluationStarted(_))),
            "the started evaluation reaches clients after the Tick events: {:?}",
            started.events
        );
        let correlation = match &runtime.snapshot().conversation_runtime.post_turn {
            PostTurnAuthoritySnapshot::Evaluating { correlation, .. } => correlation.clone(),
            other => panic!("the next dispatch should start the evaluation: {other:?}"),
        };

        let _ = runtime
            .core
            .runtime
            .dispatch_input(CoreInput::EffectCompleted(
                CoreEffectCompletion::PostTurnEvaluationCompleted {
                    correlation: correlation.clone(),
                    execution: Box::new(post_turn_execution(&correlation)),
                },
            ));
        let NativeClientDispatchOutcome::Combined { core, .. } =
            runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Tick {
                now: Instant::now(),
            }))
        else {
            panic!("the next dispatch should route the awaiting evaluation");
        };
        assert!(core.events.iter().any(|event| matches!(
            event,
            AppEvent::PostTurnEvaluationCompleted { correlation: completed, .. }
                if completed == &correlation
        )));
        assert!(runtime.core.runtime.next_post_turn_host_step().is_none());
    }

    /// 호스트를 거치지 않고 core 에 직접 넣어 경로 대기를 만든다. 표시 이벤트는 그대로 버려진다.
    fn await_route_bypassing_host(
        runtime: &mut NativeClientRuntime,
        thread_id: &str,
        turn_id: &str,
    ) -> PostTurnEvaluationCorrelation {
        let turn_correlation = runtime.begin_test_turn_submission();
        for event in completed_turn_stream_events(thread_id, turn_id) {
            let _ = runtime
                .core
                .runtime
                .dispatch_input(CoreInput::ConversationStreamUpdated {
                    correlation: turn_correlation,
                    event,
                });
        }
        let started = runtime
            .core
            .runtime
            .dispatch_command(AppCommand::EvaluateCompletedTurn {
                parallel_mode_enabled: false,
                parallel_automation_epoch_id: None,
            });
        let [CoreEffect::EvaluatePostTurn { correlation, .. }] = started.effects.as_slice() else {
            panic!("the due evaluation should start: {:?}", started.effects);
        };
        let correlation = correlation.clone();
        let _ = runtime
            .core
            .runtime
            .dispatch_input(CoreInput::EffectCompleted(
                CoreEffectCompletion::PostTurnEvaluationCompleted {
                    correlation: correlation.clone(),
                    execution: Box::new(post_turn_execution(&correlation)),
                },
            ));
        correlation
    }

    #[test]
    fn the_host_settles_several_awaiting_routes_without_the_parallel_control_plane() {
        let mut runtime = native_client_runtime_for_routing_test();
        let background = await_route_bypassing_host(&mut runtime, "thread-1", "turn-1");
        let _ = runtime
            .core
            .runtime
            .dispatch_command(AppCommand::InvalidateConversationLoad);
        let shown = await_route_bypassing_host(&mut runtime, "thread-2", "turn-2");
        assert!(matches!(
            runtime.core.runtime.next_post_turn_host_step(),
            Some(PostTurnHostStep::SettleWithoutContinuation { correlations })
                if correlations == vec![shown.clone(), background.clone()]
        ));

        let NativeClientDispatchOutcome::Core(settled) =
            runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Tick {
                now: Instant::now(),
            }))
        else {
            panic!("settling without continuation never asks the parallel control plane");
        };
        assert!(settled.events.iter().any(|event| matches!(
            event,
            AppEvent::PostTurnEvaluationCompleted {
                correlation,
                route_resolution: PostTurnRouteResolution::NoContinuation,
                ..
            } if correlation == &shown
        )));
        assert!(runtime.core.runtime.next_post_turn_host_step().is_none());
    }

    #[test]
    fn a_stale_marker_is_dropped_while_the_awaiting_route_is_routed_at_the_end() {
        let mut runtime = native_client_runtime_for_routing_test();
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
            AppCommand::PausePostTurnContinuation,
        )));
        let current = await_route_bypassing_host(&mut runtime, "thread-1", "turn-1");
        let stale = post_turn_correlation(99);
        let outcome = CoreDispatchOutcome {
            events: vec![
                routing_event(&stale),
                AppEvent::ParallelModeSupervisorSnapshotInvalidated,
            ],
            effects: Vec::new(),
            snapshot: Arc::new(AppSnapshot::initial()),
        };

        let NativeClientDispatchOutcome::Combined { core, .. } =
            runtime.reconcile_post_turn(outcome)
        else {
            panic!("the awaiting route is routed");
        };
        // 오래된 표시는 지워지고, 경로 결정 결과는 표시가 없으므로 원래 이벤트 뒤에 붙는다.
        assert!(matches!(
            core.events.first(),
            Some(AppEvent::ParallelModeSupervisorSnapshotInvalidated)
        ));
        assert!(core.events.iter().skip(1).any(|event| matches!(
            event,
            AppEvent::PostTurnEvaluationCompleted { correlation, .. } if correlation == &current
        )));
        assert!(
            !core.events.iter().any(|event| matches!(
                event,
                AppEvent::PostTurnContinuationRoutingRequested { .. }
            ))
        );
    }

    fn completed_turn_stream_events(thread_id: &str, turn_id: &str) -> [TurnStreamEvent; 3] {
        [
            TurnStreamEvent::ThreadPrepared {
                thread_id: thread_id.to_string(),
                title: "Native routing".to_string(),
                cwd: "/workspace".to_string(),
                runtime_envelope: Box::<ConversationRuntimeEnvelope>::default(),
            },
            TurnStreamEvent::TurnStarted {
                turn_id: turn_id.to_string(),
                runtime_request: Box::<ConversationRuntimeConfigurationRequest>::default(),
            },
            TurnStreamEvent::TurnTerminal {
                receipt: ConversationTurnTerminalReceipt::completed(thread_id, turn_id, Vec::new())
                    .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
                execution_snapshot_capture: Some(TurnSnapshotCapture::capture_failed(
                    "/workspace",
                    "test capture skipped".to_string(),
                )),
            },
        ]
    }

    #[test]
    fn a_cycle_that_stops_at_the_input_limit_does_not_wait_before_the_next_one() {
        // plan 19 Q3-4: inputs left in a mailbox do not wake the host again. The deadline is "now" until a
        // cycle drains them, so they do not wait for the next clock deadline (or the 30 s safety net).
        struct IgnoredEffects;
        impl CoreEffectExecutor for IgnoredEffects {
            fn run_effect(&self, _effect: CoreEffect) -> Option<CoreInput> {
                None
            }
        }
        let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
        let parallel = test_parallel_mode_control_plane_composition(planning);
        let (mut runtime, core_inputs) = NativeClientRuntime::new_with_effect_executor_for_test(
            parallel,
            Box::new(IgnoredEffects),
        );
        let now = Instant::now();
        assert_eq!(
            runtime.next_deadline(now),
            None,
            "an idle runtime has no deadline"
        );

        for _ in 0..3 {
            core_inputs
                .send(CoreInput::Command(AppCommand::Noop))
                .expect("the runtime keeps the receiver");
        }
        let _ = runtime.run_host_cycle(now, Duration::ZERO, 2);
        assert_eq!(
            runtime.next_deadline(now),
            Some(now),
            "one input is still in the mailbox"
        );

        let _ = runtime.run_host_cycle(now, Duration::ZERO, 2);
        assert_eq!(
            runtime.next_deadline(now),
            None,
            "the mailbox is empty again"
        );
    }

    #[test]
    fn exact_runtime_route_settles_once_and_drops_duplicate_completion() {
        let mut runtime = native_client_runtime_for_routing_test();
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
            AppCommand::PausePostTurnContinuation,
        )));
        let turn_correlation = runtime.begin_test_turn_submission();
        for event in [
            TurnStreamEvent::ThreadPrepared {
                thread_id: "thread-1".to_string(),
                title: "Native routing".to_string(),
                cwd: "/workspace".to_string(),
                runtime_envelope: Box::<ConversationRuntimeEnvelope>::default(),
            },
            TurnStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::<ConversationRuntimeConfigurationRequest>::default(),
            },
            TurnStreamEvent::TurnTerminal {
                receipt: ConversationTurnTerminalReceipt::completed(
                    "thread-1",
                    "turn-1",
                    Vec::new(),
                )
                .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
                execution_snapshot_capture: Some(TurnSnapshotCapture::capture_failed(
                    "/workspace",
                    "test capture skipped".to_string(),
                )),
            },
        ] {
            let _ = runtime.dispatch_client_event(NativeClientEvent::core(
                CoreInput::ConversationStreamUpdated {
                    correlation: turn_correlation,
                    event,
                },
            ));
        }
        // 턴이 끝나면 호스트가 평가를 시작한다 (plan 18 K1-4).
        let correlation = match &runtime
            .core
            .runtime
            .snapshot()
            .conversation_runtime
            .post_turn
        {
            PostTurnAuthoritySnapshot::Evaluating { correlation, .. } => correlation.clone(),
            other => panic!("the host should start the post-turn evaluation: {other:?}"),
        };
        let completion =
            CoreInput::EffectCompleted(CoreEffectCompletion::PostTurnEvaluationCompleted {
                correlation: correlation.clone(),
                execution: Box::new(post_turn_execution(&correlation)),
            });

        let NativeClientDispatchOutcome::Combined { core, parallel } =
            runtime.dispatch_client_event(NativeClientEvent::core(completion.clone()))
        else {
            panic!("an exact route must return the combined Core/parallel outcome");
        };
        assert!(parallel.presentation_events.is_empty());
        assert_eq!(
            core.events
                .iter()
                .filter(|event| matches!(
                    event,
                    AppEvent::PostTurnEvaluationCompleted {
                        correlation: completed,
                        route_resolution: PostTurnRouteResolution::NoContinuation,
                        ..
                    } if completed == &correlation
                ))
                .count(),
            1
        );
        assert!(
            !core.events.iter().any(|event| matches!(
                event,
                AppEvent::PostTurnContinuationRoutingRequested { .. }
            ))
        );
        assert!(matches!(
            &core.snapshot.conversation_runtime.post_turn,
            PostTurnAuthoritySnapshot::Settled {
                correlation: settled,
                resolution: PostTurnRouteResolution::NoContinuation,
            } if settled == &correlation
        ));

        let NativeClientDispatchOutcome::Core(duplicate) =
            runtime.dispatch_client_event(NativeClientEvent::core(completion))
        else {
            panic!("a duplicate completion must remain a Core-only no-op");
        };
        assert!(duplicate.events.is_empty());
        assert!(duplicate.effects.is_empty());
    }

    #[derive(Debug)]
    struct UnusedNativeRuntimePort;

    impl crate::application::port::outbound::startup_probe_port::StartupProbePort
        for UnusedNativeRuntimePort
    {
        fn load_startup_context(
            &self,
        ) -> anyhow::Result<
            crate::application::port::outbound::startup_probe_port::AppServerStartupContext,
        > {
            unreachable!("routing test does not run startup effects")
        }
    }

    impl crate::application::port::outbound::session_catalog_port::SessionCatalogPort
        for UnusedNativeRuntimePort
    {
        fn load_session_catalog(
            &self,
            _request: SessionCatalogRequest,
        ) -> anyhow::Result<SessionCatalog> {
            unreachable!("routing test does not run session effects")
        }
    }

    impl crate::application::port::outbound::interactive_turn_runtime_port::InteractiveTurnRuntimePort
        for UnusedNativeRuntimePort
    {
        fn runtime_control_truth(&self) -> ConversationRuntimeControlTruth {
            ConversationRuntimeControlTruth::codex_app_server()
        }

        fn load_conversation_snapshot(
            &self,
            _thread_id: &str,
        ) -> anyhow::Result<ConversationSnapshot> {
            unreachable!("routing test does not run conversation load effects")
        }

        fn request_stop_all_sessions(&self) -> anyhow::Result<()> {
            unreachable!("routing test does not run stop effects")
        }

        fn run_new_thread_stream(
            &self,
            _cwd: &str,
            _prompt: &str,
            _image_paths: &[String],
            _options: ConversationTurnOptions,
            _event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
        ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
            unreachable!("routing test does not run turn effects")
        }

        fn run_turn_stream(
            &self,
            _thread_id: &str,
            _prompt: &str,
            _image_paths: &[String],
            _options: ConversationTurnOptions,
            _event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
        ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
            unreachable!("routing test does not run turn effects")
        }
    }

    /// 턴 실행 요청만 기록하는 포트이다. 실제 app-server 는 부르지 않는다.
    #[derive(Clone, Default)]
    struct RecordingTurnRuntimePort {
        turns: Arc<std::sync::Mutex<Vec<(String, String)>>>,
        gate: TurnGate,
    }

    /// 닫혀 있으면 기록한 턴이 끝나지 않는다. 시험이 커널을 바쁘게 둔다 (G2, #2804).
    #[derive(Clone, Default)]
    pub(crate) struct TurnGate {
        state: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
        pub(crate) selections: Arc<std::sync::Mutex<Vec<ConversationTurnOptions>>>,
    }

    impl TurnGate {
        pub(crate) fn closed() -> Self {
            let gate = Self::default();
            *gate.state.0.lock().expect("turn gate should lock") = true;
            gate
        }

        pub(crate) fn open(&self) {
            *self.state.0.lock().expect("turn gate should lock") = false;
            self.state.1.notify_all();
        }

        fn wait(&self) {
            let mut closed = self.state.0.lock().expect("turn gate should lock");
            while *closed {
                closed = self.state.1.wait(closed).expect("turn gate should lock");
            }
        }
    }

    impl crate::application::port::outbound::startup_probe_port::StartupProbePort
        for RecordingTurnRuntimePort
    {
        fn load_startup_context(
            &self,
        ) -> anyhow::Result<
            crate::application::port::outbound::startup_probe_port::AppServerStartupContext,
        > {
            unreachable!("headless test does not run startup effects")
        }
    }

    impl crate::application::port::outbound::session_catalog_port::SessionCatalogPort
        for RecordingTurnRuntimePort
    {
        /// 커널 호스트 시험이 thread 를 지정할 수 있게 `thread-2` 하나를 알린다 (plan 18 K3-3b). 그 thread 는 요청한
        /// 작업 공간에서 돈다: 다른 작업 공간의 thread 는 받지 않는다 (#2303).
        fn load_session_catalog(
            &self,
            request: SessionCatalogRequest,
        ) -> anyhow::Result<SessionCatalog> {
            Ok(crate::domain::recent_sessions::RecentSessions {
                items: vec![crate::domain::session_summary::SessionSummary {
                    id: "thread-2".to_string(),
                    name: Some("Listed thread".to_string()),
                    preview: String::new(),
                    cwd: request
                        .current_workspace_directory
                        .unwrap_or_else(|| "/workspace".to_string()),
                    source: "test".to_string(),
                    model_provider: "test".to_string(),
                    updated_at_epoch: 1,
                    status_type: "ready".to_string(),
                    path: String::new(),
                    git_branch: None,
                }],
                warnings: Vec::new(),
                next_cursor: None,
            }
            .into())
        }
    }

    impl crate::application::port::outbound::interactive_turn_runtime_port::InteractiveTurnRuntimePort
        for RecordingTurnRuntimePort
    {
        fn runtime_control_truth(&self) -> ConversationRuntimeControlTruth {
            ConversationRuntimeControlTruth::codex_app_server()
        }

        fn load_conversation_snapshot(
            &self,
            _thread_id: &str,
        ) -> anyhow::Result<ConversationSnapshot> {
            unreachable!("headless test does not run conversation load effects")
        }

        fn request_stop_all_sessions(&self) -> anyhow::Result<()> {
            unreachable!("headless test does not run stop effects")
        }

        fn run_new_thread_stream(
            &self,
            _cwd: &str,
            _prompt: &str,
            _image_paths: &[String],
            _options: ConversationTurnOptions,
            _event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
        ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
            unreachable!("headless test continues an existing thread")
        }

        fn run_turn_stream_with_overrides(
            &self,
            thread_id: &str,
            prompt: &str,
            image_paths: &[String],
            options: ConversationTurnOptions,
            overrides: Option<crate::domain::conversation::ConversationTurnSelection>,
            event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
        ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
            if let Some(selection) = overrides {
                use crate::application::port::conversation_stream::ConversationStreamEvent as Event;

                if selection.options.model.as_deref() == Some("unavailable") {
                    let message = crate::domain::conversation::TURN_SELECTION_UNAVAILABLE;
                    let _ = event_sender.send(Event::Failed {
                        message: message.to_string(),
                    });
                    anyhow::bail!(message);
                }
                self.gate.selections.lock().unwrap().push(selection.options);
                self.turns
                    .lock()
                    .unwrap()
                    .push((thread_id.to_string(), prompt.to_string()));
                self.gate.wait();
                let _ = event_sender.send(Event::ThreadPrepared {
                    thread_id: thread_id.to_string(),
                    cwd: selection.thread_cwd,
                    title: "Selected turn".into(),
                    runtime_envelope: Box::default(),
                });
                let _ = event_sender.send(Event::TurnStarted {
                    turn_id: "selected-turn-1".to_string(),
                    runtime_request: Box::default(),
                });
                let _ = event_sender.send(Event::TurnTerminal {
                    receipt: ConversationTurnTerminalReceipt::completed(
                        thread_id,
                        "selected-turn-1",
                        Vec::new(),
                    ),
                });
                anyhow::bail!(crate::domain::conversation::TURN_SELECTION_RESTORE_FAILED);
            }
            self.run_turn_stream(thread_id, prompt, image_paths, options, event_sender)
        }

        fn run_turn_stream(
            &self,
            thread_id: &str,
            prompt: &str,
            _image_paths: &[String],
            _options: ConversationTurnOptions,
            _event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
        ) -> anyhow::Result<ConversationTurnTerminalReceipt> {
            self.turns
                .lock()
                .expect("recorded turns should lock")
                .push((thread_id.to_string(), prompt.to_string()));
            self.gate.wait();
            Err(anyhow::anyhow!("headless test stops after the follow-up turn starts"))
        }
    }

    /*
     * 헤드리스 시험이다 (plan 18 K1-6). TUI 없이 런타임 호스트의 주기만으로
     * 턴 종료 -> 평가 시작 -> AutoSubmit -> 다음 턴 제출이 이어지는지 본다.
     */
    #[test]
    fn host_cycle_runs_turn_end_evaluation_and_auto_follow_without_a_client() {
        run_auto_follow_loop_with_host_cycles(false);
    }

    #[test]
    fn the_host_reports_parallel_mode_before_a_thread_prompt() {
        // plan 18 K3-3b: a client cannot claim the parallel mode; the host reports its control plane.
        let (mut runtime, _turns) = recording_runtime_for_test();
        let NativeClientDispatchOutcome::Core(outcome) = runtime.dispatch_client_event(
            NativeClientEvent::core(CoreInput::Command(AppCommand::SubmitThreadPrompt(
                Box::new(crate::core::app::ThreadPromptSubmission {
                    turn_overrides: None,
                    workspace_directory: "/workspace".to_string(),
                    thread_id: "thread-9".to_string(),
                    prompt: "fix the test".to_string(),
                    op_id: None,
                }),
            ))),
        ) else {
            panic!("a thread prompt is a core command");
        };
        // #2804: core does not know the thread yet, so it reads the session list before it decides.
        assert!(
            outcome
                .effects
                .iter()
                .any(|effect| matches!(effect, CoreEffect::LoadSessionCatalog { .. })),
            "parallel mode is off in the host, so core checks the thread: {:?}",
            outcome.effects
        );
    }

    #[test]
    fn the_host_resubmits_a_queued_thread_prompt_when_the_blocking_turn_ends() {
        // plan 19 Q2-3: the prompt was prepared while another turn ran. No client sends it again.
        let (mut runtime, turns) = recording_runtime_for_test();
        let stream = |runtime: &mut NativeClientRuntime, correlation, event| {
            runtime.dispatch_client_event(NativeClientEvent::core(
                CoreInput::ConversationStreamUpdated { correlation, event },
            ))
        };
        let start_turn = |runtime: &mut NativeClientRuntime, turn_id: &str| {
            let correlation = runtime.begin_test_turn_submission();
            for event in [
                TurnStreamEvent::ThreadPrepared {
                    thread_id: "thread-1".to_string(),
                    title: "Queued prompt".to_string(),
                    cwd: "/workspace".to_string(),
                    runtime_envelope: Box::<ConversationRuntimeEnvelope>::default(),
                },
                TurnStreamEvent::TurnStarted {
                    turn_id: turn_id.to_string(),
                    runtime_request: Box::<ConversationRuntimeConfigurationRequest>::default(),
                },
            ] {
                let _ = stream(runtime, correlation, event);
            }
            correlation
        };
        let failed = || TurnStreamEvent::Failed {
            message: "turn closed".to_string(),
        };
        // 첫 턴이 thread-1 을 core 가 아는 thread 로 만든다.
        let first = start_turn(&mut runtime, "turn-1");
        let _ = stream(&mut runtime, first, failed());
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
            AppCommand::SubmitThreadPrompt(Box::new(crate::core::app::ThreadPromptSubmission {
                turn_overrides: None,
                workspace_directory: "/workspace".to_string(),
                thread_id: "thread-1".to_string(),
                prompt: "fix the test".to_string(),
                op_id: None,
            })),
        )));
        let blocking = start_turn(&mut runtime, "turn-2");
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::EffectCompleted(
            CoreEffectCompletion::ManualPromptPrepared(Box::new(
                crate::domain::planning::ManualPromptOutcome::PromptReady {
                    correlation: crate::domain::planning::ManualPromptCorrelation {
                        request_id: 1,
                        generation: 1,
                        workspace_directory: "/workspace".to_string(),
                    },
                    transcript_text: "fix the test".to_string(),
                    runtime_projection: Box::new(
                        crate::application::service::planning::PlanningRuntimeProjection::invalid(
                            "test",
                        ),
                    ),
                    intake: Box::new(
                        crate::domain::planning::ManualPromptIntakeOutcome::TaskCommitted {
                            committed_task_id: "task-1".to_string(),
                            committed_planning_revision: 1,
                            handoff: crate::domain::planning::ManualPromptMainSessionHandoff {
                                prompt: "planned prompt".to_string(),
                                transcript_text: "fix the test".to_string(),
                                task: None,
                            },
                        },
                    ),
                },
            )),
        )));
        assert!(runtime.has_remaining_work(), "the queued prompt is work");
        // A real turn end brings the evaluation's planning projection. Without one the kernel reads planning first (#2803).
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(
            CoreInput::RuntimeProjectionChanged {
                workspace_directory: "/workspace".to_string(),
                projection: Box::new(
                    crate::application::service::planning::PlanningRuntimeProjection::ready_with_queue_projection(
                        "fragment".to_string(),
                        "queue".to_string(),
                        None,
                        None,
                        crate::domain::planning::PriorityQueueProjection {
                            next_task: None,
                            active_tasks: Vec::new(),
                            proposed_tasks: Vec::new(),
                            skipped_tasks: Vec::new(),
                        },
                    ),
                ),
            },
        ));

        let NativeClientDispatchOutcome::Core(ended) = stream(&mut runtime, blocking, failed())
        else {
            panic!("a stream update is a core input");
        };
        assert!(
            ended.events.iter().any(|event| matches!(
                event,
                AppEvent::ThreadPromptSubmitted {
                    outcome: crate::core::app::ThreadPromptOutcome::Submitted {
                        admission: crate::core::app::TurnSubmissionAdmission::Accepted { .. },
                        ..
                    },
                    ..
                }
            )),
            "the same dispatch that ends the turn resubmits the prompt: {:?}",
            ended.events
        );
        let deadline = Instant::now() + WORKER_COMPLETION_TIMEOUT_FOR_HOST_TEST;
        while turns.lock().expect("recorded turns should lock").is_empty() {
            assert!(Instant::now() < deadline, "the resubmitted turn should run");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            turns.lock().expect("recorded turns should lock").as_slice(),
            [("thread-1".to_string(), "planned prompt".to_string())]
        );
    }

    #[derive(Default)]
    struct MemoryKernelEventLog(std::sync::Mutex<Vec<crate::domain::kernel_event::KernelEvent>>);

    impl KernelEventLogPort for MemoryKernelEventLog {
        fn append_kernel_events(
            &self,
            _workspace_dir: &str,
            records: &[RecordedKernelEvent],
        ) -> anyhow::Result<()> {
            self.0
                .lock()
                .expect("log should lock")
                .extend(records.iter().map(|record| record.event.clone()));
            Ok(())
        }

        /// 실제 기록처럼 다음 커널이 이전 기록 뒤로 번호를 이어 가게 한다.
        fn last_kernel_event_sequence(&self, _workspace_dir: &str) -> anyhow::Result<i64> {
            Ok(self.0.lock().expect("log should lock").len() as i64)
        }

        fn load_kernel_events(
            &self,
            _workspace_dir: &str,
            kinds: &[&str],
        ) -> anyhow::Result<Vec<crate::domain::kernel_event::KernelEvent>> {
            let stored = self.0.lock().expect("log should lock");
            Ok(stored
                .iter()
                .filter(|event| kinds.contains(&event.kind()))
                .cloned()
                .collect())
        }

        /// 저장된 차례가 sequence 이다 (1 부터).
        fn load_kernel_events_after(
            &self,
            _workspace_dir: &str,
            after: i64,
            limit: usize,
        ) -> anyhow::Result<KernelEventPage> {
            let stored = self.0.lock().expect("log should lock");
            let records = stored
                .iter()
                .zip(1..)
                .filter(|(_, sequence)| *sequence > after)
                .take(limit)
                .map(|(event, sequence)| RecordedKernelEvent {
                    sequence,
                    recorded_at: String::new(),
                    event: event.clone(),
                })
                .collect::<Vec<_>>();
            let next_after = records.last().map_or(after, |record| record.sequence);
            Ok(KernelEventPage {
                records,
                next_after,
                recorder: None,
                stream: None,
            })
        }
    }

    #[test]
    fn each_kernel_run_names_its_history_cursor_range() {
        let state = |head: &str| RepositoryState {
            head: head.to_string(),
            branch: None,
        };
        let log = Arc::new(MemoryKernelEventLog::default());
        let (mut first, _turns) = recording_runtime_for_test();
        assert_eq!(first.kernel_event_history(0, 10).unwrap().stream, None);
        first.attach_kernel_event_log(log.clone(), "/workspace");
        first.record_repository_state(state("a"));
        first.record_repository_state(state("b"));
        let before = first.kernel_event_history(0, 10).unwrap().stream.unwrap();
        assert_eq!(before.base, 0);
        drop(first);

        let (mut second, _turns) = recording_runtime_for_test();
        second.attach_kernel_event_log(log.clone(), "/workspace");
        let after = second.kernel_event_history(0, 10).unwrap();
        let stream = after.stream.unwrap();
        // A client that holds cursor 2 of the old run sees a new id and a base it can trust.
        assert_ne!(stream.id, before.id);
        assert_eq!(stream.base, 2);
        assert_eq!(after.next_after, 2);
    }

    #[test]
    fn a_repository_change_is_recorded_once_and_a_restart_continues_from_the_log() {
        use crate::domain::kernel_event::KernelEvent;
        // plan 20 §4.1: the observer thread only reads. This test gives the kernel the states directly.
        struct NoRepository;
        impl RepositoryStatePort for NoRepository {
            fn repository_state(
                &self,
                _workspace: &str,
            ) -> anyhow::Result<Option<RepositoryState>> {
                Ok(None)
            }
        }
        let state = |head: &str| RepositoryState {
            head: head.to_string(),
            branch: Some("main".to_string()),
        };
        let changes = |runtime: &mut NativeClientRuntime| {
            runtime
                .take_published_kernel_records()
                .into_iter()
                .map(|record| match record.event {
                    KernelEvent::RepositoryChanged {
                        head,
                        previous_head,
                        ..
                    } => (record.sequence, head, previous_head),
                    other => panic!("unexpected record {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let log = Arc::new(MemoryKernelEventLog::default());
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_repository_observer(Arc::new(NoRepository));
        assert!(
            runtime.repository_observer.is_none(),
            "a kernel without a log does not observe"
        );
        runtime.attach_kernel_event_log(log.clone(), "/workspace");
        runtime.attach_repository_observer(Arc::new(NoRepository));
        runtime.record_repository_state(state("a"));
        runtime.record_repository_state(state("a"));
        runtime.record_repository_state(state("b"));
        assert_eq!(
            changes(&mut runtime),
            [
                (1, "a".to_string(), None),
                (2, "b".to_string(), Some("a".to_string())),
            ]
        );
        drop(runtime);

        // The next kernel starts from the last recorded state. A change made while no kernel ran is one record.
        let (mut restarted, _turns) = recording_runtime_for_test();
        restarted.attach_kernel_event_log(log.clone(), "/workspace");
        restarted.attach_repository_observer(Arc::new(NoRepository));
        restarted.record_repository_state(state("b"));
        restarted.record_repository_state(state("c"));
        assert_eq!(
            changes(&mut restarted),
            [(3, "c".to_string(), Some("b".to_string()))]
        );
    }

    #[test]
    fn history_query_sees_published_records_before_the_async_writer() {
        use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
        use crate::domain::kernel_event::{KernelCommandDescriptor, KernelEvent};
        use crate::domain::kernel_spec::KernelCommandKind;

        // The writer never exposes its batches to reads. No thread timing can make
        // this test pass without the recent-record overlay.
        struct DelayedLog;
        impl KernelEventLogPort for DelayedLog {
            fn append_kernel_events(
                &self,
                _: &str,
                _: &[RecordedKernelEvent],
            ) -> anyhow::Result<()> {
                Ok(())
            }
            fn load_kernel_events(&self, _: &str, _: &[&str]) -> anyhow::Result<Vec<KernelEvent>> {
                Ok(Vec::new())
            }
        }
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(Arc::new(DelayedLog), "/workspace");
        for command in [
            KernelCommandKind::PauseAutoFollow,
            KernelCommandKind::SetAutoFollowMaxTurns,
        ] {
            runtime.admit_command(&KernelCommandDescriptor {
                command,
                thread_id: String::new(),
                fingerprint: command.name().to_string(),
                idempotency_key: None,
                caller: None,
                confirmed: false,
            });
        }
        let first = runtime.kernel_event_history(0, 1).unwrap();
        assert_eq!(first.records.len(), 1);
        // #2300: the history answer carries the recorder state. Nothing failed here.
        assert!(first.recorder.is_some_and(|recorder| !recorder.degraded));
        assert_eq!(first.next_after, 1);
        let second = runtime.kernel_event_history(first.next_after, 1).unwrap();
        assert_eq!(second.records.len(), 1);
        assert_eq!(second.next_after, 2);
        assert!(
            runtime
                .kernel_event_history(second.next_after, 1)
                .unwrap()
                .records
                .is_empty()
        );
    }

    #[test]
    fn the_operation_query_sees_a_command_at_once_and_a_restart_closes_it_as_lost() {
        // plan 18 K4-4: the state is computed from the records. Nothing else is stored.
        use crate::domain::kernel_event::{KernelCommandDescriptor, KernelEvent, OperationEnd};
        use crate::domain::kernel_spec::{KernelCommandKind, OperationState};
        let described = |command| KernelCommandDescriptor {
            command,
            thread_id: "thread-1".to_string(),
            fingerprint: "fp-1".to_string(),
            idempotency_key: None,
            caller: None,
            confirmed: false,
        };
        let state_and_kinds = |runtime: &NativeClientRuntime, op_id: i64| {
            let status = runtime
                .kernel_operation(op_id)
                .expect("the operation should read");
            let kinds = status
                .records
                .iter()
                .map(|record| (record.sequence, record.event.kind()))
                .collect::<Vec<_>>();
            (status.state, kinds)
        };
        let log = Arc::new(MemoryKernelEventLog::default());
        let (mut runtime, _turns) = recording_runtime_for_test();
        assert_eq!(
            state_and_kinds(&runtime, 1),
            (OperationState::Unknown, Vec::new()),
            "a kernel without a log knows no operation"
        );
        runtime.attach_kernel_event_log(log.clone(), "/workspace");
        assert_eq!(
            runtime.admit_command(&described(KernelCommandKind::SubmitPrompt)),
            CommandAdmission::Recorded(1)
        );
        assert_eq!(
            runtime.admit_command(&described(KernelCommandKind::PauseAutoFollow)),
            CommandAdmission::Recorded(2)
        );
        // The recorder writes on its own thread. The query still sees the command it just recorded.
        assert_eq!(
            state_and_kinds(&runtime, 1),
            (OperationState::Accepted, vec![(1, "command_received")])
        );
        assert_eq!(
            state_and_kinds(&runtime, 2),
            (OperationState::Done, vec![(2, "command_received")]),
            "this command ends when the kernel accepts it"
        );
        assert_eq!(
            state_and_kinds(&runtime, 3),
            (OperationState::Unknown, Vec::new())
        );
        // An id below the first sequence is unknown. The smallest integer once overflowed here.
        for no_operation in [0, -1, i64::MIN] {
            assert_eq!(
                state_and_kinds(&runtime, no_operation),
                (OperationState::Unknown, Vec::new())
            );
        }
        drop(runtime);

        // The previous kernel stopped while operation 1 was open. The new kernel closes it once.
        let (mut restarted, _turns) = recording_runtime_for_test();
        restarted.attach_kernel_event_log(log.clone(), "/workspace");
        let lost = KernelEvent::CommandCompleted {
            task_mutation: None,
            op_id: 1,
            thread_id: "thread-1".to_string(),
            result: OperationEnd::Lost,
            reason: None,
            detail: None,
        };
        assert_eq!(
            restarted
                .take_published_kernel_records()
                .iter()
                .map(|record| &record.event)
                .collect::<Vec<_>>(),
            [&lost]
        );
        assert_eq!(
            state_and_kinds(&restarted, 1),
            (
                OperationState::Lost,
                vec![(1, "command_received"), (3, "command_completed")]
            )
        );
        drop(restarted);
        let (mut third, _turns) = recording_runtime_for_test();
        third.attach_kernel_event_log(log.clone(), "/workspace");
        assert!(third.take_published_kernel_records().is_empty());
        drop(third);
        assert_eq!(log.0.lock().expect("log should lock").len(), 3);
    }

    #[test]
    fn a_new_kernel_resubmits_the_open_queued_prompts_from_its_event_log() {
        // plan 19 Q3-1: the previous kernel queued task-1 and settled task-2 before it stopped.
        use crate::domain::kernel_event::{
            KernelEvent, QueuedThreadPrompt, ThreadPromptSettlement,
        };
        let queued = |task_id: &str, prompt: &str| QueuedThreadPrompt {
            thread_id: "thread-1".to_string(),
            workspace_directory: "/workspace".to_string(),
            handoff: crate::domain::planning::ManualPromptMainSessionHandoff {
                prompt: prompt.to_string(),
                transcript_text: "fix the test".to_string(),
                task: None,
            },
            task_id: task_id.to_string(),
            op_id: None,
        };
        let log = Arc::new(MemoryKernelEventLog::default());
        log.0.lock().expect("log should lock").extend([
            KernelEvent::ThreadPromptQueued(queued("task-1", "planned prompt")),
            KernelEvent::ThreadPromptQueued(queued("task-2", "settled prompt")),
            queued("task-2", "settled prompt").settled(ThreadPromptSettlement::Submitted),
        ]);
        let (mut runtime, turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(log.clone(), "/workspace");

        // #2803: the new kernel reads planning before it resubmits. The host cycle takes that read's completion.
        let deadline = Instant::now() + WORKER_COMPLETION_TIMEOUT_FOR_HOST_TEST;
        while turns.lock().expect("recorded turns should lock").is_empty() {
            assert!(Instant::now() < deadline, "the restored turn should run");
            let _ = runtime.run_host_cycle(Instant::now(), Duration::from_millis(50), 16);
        }
        assert_eq!(
            turns.lock().expect("recorded turns should lock").as_slice(),
            [("thread-1".to_string(), "planned prompt".to_string())],
            "only the open queued prompt runs"
        );
        drop(runtime);
        let recorded = log.0.lock().expect("log should lock");
        // plan 19 Q3-2: the turn submission is recorded with the settlement, in the same dispatch.
        assert_eq!(
            recorded[3..],
            [
                queued("task-1", "planned prompt").settled(ThreadPromptSettlement::Submitted),
                KernelEvent::TurnSubmitted {
                    thread_id: "thread-1".to_string(),
                    submission: 1,
                    origin: crate::domain::kernel_event::TurnOrigin::ManualIntake,
                    op_id: None,
                },
            ],
            "the resubmission is recorded before the runtime is gone"
        );
    }

    #[test]
    fn a_new_kernel_closes_the_approvals_the_previous_kernel_left_open() {
        // plan 19 Q3-5: the request came to the previous kernel's connection. The new kernel cannot
        // answer it, so it records the approval as lost. It does so once.
        use crate::domain::kernel_event::{
            ApprovalRequestKind, ApprovalResolution, KernelEvent, PendingApproval,
        };
        let approval = |approval_id: &str| {
            PendingApproval::new(
                "thread-1",
                Some("turn-1"),
                approval_id,
                ApprovalRequestKind::CommandExecution,
                "Command execution requested.",
            )
        };
        let log = Arc::new(MemoryKernelEventLog::default());
        log.0.lock().expect("log should lock").extend([
            KernelEvent::ApprovalRequested(approval("decided")),
            approval("decided").resolved(ApprovalResolution::Accepted),
            KernelEvent::ApprovalRequested(approval("open")),
        ]);

        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(log.clone(), "/workspace");
        let published = runtime.take_published_kernel_records();
        assert_eq!(
            published
                .iter()
                .map(|record| &record.event)
                .collect::<Vec<_>>(),
            [&approval("open").resolved(ApprovalResolution::Lost)],
            "clients that attach later receive the record"
        );
        drop(runtime);
        assert_eq!(
            log.0.lock().expect("log should lock")[3..],
            [approval("open").resolved(ApprovalResolution::Lost)]
        );

        let (mut second, _turns) = recording_runtime_for_test();
        second.attach_kernel_event_log(log.clone(), "/workspace");
        assert!(second.take_published_kernel_records().is_empty());
        drop(second);
        assert_eq!(log.0.lock().expect("log should lock").len(), 4);
    }

    #[test]
    fn a_resent_command_is_admitted_once_even_after_a_restart() {
        // plan 19 Q3-6: the kernel remembers the key in its log. A resend gets the first receipt.
        use crate::domain::kernel_event::{
            KernelCommandDescriptor, KernelEvent, OperationReceipt, ReasonCode,
        };
        let described = |key: Option<&str>, fingerprint: &str| KernelCommandDescriptor {
            command: crate::domain::kernel_spec::KernelCommandKind::SteerTurn,
            thread_id: "thread-1".to_string(),
            fingerprint: fingerprint.to_string(),
            idempotency_key: key.map(str::to_string),
            caller: None,
            confirmed: false,
        };
        let first_receipt = OperationReceipt {
            op_id: 1,
            rejection: Some(ReasonCode::NoMatchingTurn),
            replayed: true,
        };
        let log = Arc::new(MemoryKernelEventLog::default());
        let (mut runtime, _turns) = recording_runtime_for_test();
        // 기록이 없는 커널은 재전송을 가릴 수 없다. 키가 있는 명령을 실행하지 않고, 키가 없는 명령은 그냥 실행한다.
        assert_eq!(
            runtime.admit_command(&described(Some("key-1"), "fp-1")),
            CommandAdmission::KeyUnavailable
        );
        assert!(matches!(
            runtime.dispatch_client_command(
                KernelClientCommand::Core(AppCommand::Noop),
                Some(&described(Some("key-1"), "fp-1"))
            ),
            ClientCommandDispatch::KeyUnavailable
        ));
        assert!(matches!(
            runtime.dispatch_client_command(
                KernelClientCommand::Core(AppCommand::Noop),
                Some(&described(None, "fp-1"))
            ),
            ClientCommandDispatch::Ran {
                operation: None,
                ..
            }
        ));
        assert!(runtime.take_published_kernel_records().is_empty());
        runtime.attach_kernel_event_log(log.clone(), "/workspace");

        assert_eq!(
            runtime.admit_command(&described(Some("key-1"), "fp-1")),
            CommandAdmission::Recorded(1)
        );
        runtime.reject_command(1, "thread-1", ReasonCode::NoMatchingTurn);
        assert_eq!(
            runtime.admit_command(&described(Some("key-1"), "fp-1")),
            CommandAdmission::Replayed(first_receipt)
        );
        assert_eq!(
            runtime.admit_command(&described(Some("key-1"), "fp-2")),
            CommandAdmission::KeyReused
        );
        // 키가 없는 명령은 매번 새 연산이다.
        assert_eq!(
            runtime.admit_command(&described(None, "fp-1")),
            CommandAdmission::Recorded(3)
        );
        let published = runtime.take_published_kernel_records();
        assert_eq!(
            published
                .iter()
                .map(|record| (record.sequence, record.event.kind()))
                .collect::<Vec<_>>(),
            [
                (1, "command_received"),
                (2, "command_rejected"),
                (3, "command_received")
            ]
        );
        assert!(
            matches!(
                &published[0].event,
                KernelEvent::CommandReceived { op_id: 1, .. }
            ),
            "the operation id is the sequence of the record"
        );
        drop(runtime);

        let (mut restarted, _turns) = recording_runtime_for_test();
        restarted.attach_kernel_event_log(log.clone(), "/workspace");
        assert_eq!(
            restarted.admit_command(&described(Some("key-1"), "fp-1")),
            CommandAdmission::Replayed(first_receipt),
            "the new kernel answers the resend with the first receipt"
        );
        assert_eq!(
            restarted.admit_command(&described(Some("key-1"), "fp-2")),
            CommandAdmission::KeyReused
        );
        // 이전 커널이 열어 둔 steer(연산 3)는 새 커널이 `lost` 로 닫는다 (plan 18 K4-4b). 그 기록이 4 이다.
        // 새 명령의 연산 id 는 그 뒤로 이어진다. 이전 연산과 겹치지 않는다.
        assert_eq!(
            restarted.admit_command(&described(Some("key-2"), "fp-1")),
            CommandAdmission::Recorded(5)
        );
        drop(restarted);
        let recorded = log.0.lock().expect("log should lock");
        assert_eq!(recorded.len(), 5);
        assert!(
            matches!(
                &recorded[3],
                KernelEvent::CommandCompleted {
                    op_id: 3,
                    result: crate::domain::kernel_event::OperationEnd::Lost,
                    ..
                }
            ),
            "{:?}",
            recorded[3]
        );
    }

    #[test]
    fn a_stored_command_runs_on_the_kernel_that_holds_the_lock_and_records_its_end() {
        // plan 18 K4-9d: the runtime calls the executor at once. The command does not pass the core.
        use crate::application::port::inbound::stored_command_port::{
            StoredCommandRejection, StoredCommandResult, StoredTaskFields,
        };
        use crate::domain::kernel_event::{KernelCommandDescriptor, KernelEvent};
        use crate::domain::kernel_spec::KernelCommandKind;

        // The executor answers with prepared ends, in order, and keeps what it was asked to run.
        struct Scripted {
            ends: std::sync::Mutex<Vec<anyhow::Result<StoredCommandOutcome>>>,
            ran: std::sync::Mutex<Vec<KernelCommandKind>>,
        }
        impl StoredCommandPort for Scripted {
            fn execute(&self, command: StoredCommand) -> anyhow::Result<StoredCommandOutcome> {
                self.ran.lock().unwrap().push(command.kind());
                self.ends.lock().unwrap().remove(0)
            }
        }
        let update = || {
            KernelClientCommand::Stored(Box::new(StoredCommand::UpdateTask {
                task_id: "task-1".to_string(),
                task: StoredTaskFields {
                    acceptance: None,
                    direction_id: None,
                    title: "Title".to_string(),
                    description: None,
                    status: None,
                    base_priority: None,
                    dynamic_priority_delta: None,
                    priority_reason: None,
                    depends_on: Vec::new(),
                    blocked_by: Vec::new(),
                },
                expected_planning_revision: 7,
            }))
        };
        let described = KernelCommandDescriptor {
            command: KernelCommandKind::UpdateTask,
            thread_id: String::new(),
            fingerprint: "fp".to_string(),
            idempotency_key: None,
            confirmed: false,
            caller: Some("akra-admin".to_string()),
        };
        let done = StoredCommandOutcome::Done(StoredCommandResult::TaskUpdated {
            task_id: "task-1".to_string(),
            planning_revision: 8,
        });
        let stale = StoredCommandOutcome::Rejected(StoredCommandRejection {
            reason: ReasonCode::PlanningRevisionStale,
            message: "planning changed; reload and retry".to_string(),
            planning_revision: Some(8),
        });
        let executor = Arc::new(Scripted {
            ends: std::sync::Mutex::new(vec![
                Ok(done.clone()),
                Ok(stale.clone()),
                Err(anyhow::anyhow!("the store is not writable")),
            ]),
            ran: std::sync::Mutex::default(),
        });
        let log = Arc::new(MemoryKernelEventLog::default());
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(log.clone(), "/workspace");

        // A kernel without an executor does not run the command. It says so, and the end is recorded.
        let ClientCommandDispatch::Ran {
            stored: Some(StoredCommandEnd::Failed(cause)),
            ..
        } = runtime.dispatch_client_command(update(), Some(&described))
        else {
            panic!("a kernel without an executor fails the stored command");
        };
        assert!(cause.contains("no stored command executor"), "{cause}");
        runtime.take_published_kernel_records();

        runtime.attach_stored_commands(executor.clone(), "/workspace");
        let mut ends = Vec::new();
        for _ in 0..3 {
            let ClientCommandDispatch::Ran {
                operation, stored, ..
            } = runtime.dispatch_client_command(update(), Some(&described))
            else {
                panic!("the stored command should run");
            };
            let records = runtime
                .take_published_kernel_records()
                .into_iter()
                .map(|record| record.event)
                .collect::<Vec<_>>();
            ends.push((
                operation.expect("a receipt"),
                stored.expect("an end"),
                records,
            ));
        }
        assert_eq!(executor.ran.lock().unwrap().len(), 3);

        let (receipt, end, records) = &ends[0];
        assert_eq!(*end, StoredCommandEnd::Finished(done));
        assert_eq!(receipt.rejection, None);
        assert!(matches!(
            records.as_slice(),
            [
                KernelEvent::CommandReceived { command, caller, .. },
                KernelEvent::CommandCompleted {
                    result: OperationEnd::Done,
                    detail: None,
                    task_mutation: Some(task_mutation),
                    ..
                },
            ] if command == "update_task" && caller.as_deref() == Some("akra-admin")
                && task_mutation.task_id == "task-1" && task_mutation.planning_revision == 8
        ));

        // A refusal of the executor is a rejection of the command: the receipt and the record name the reason.
        let (receipt, end, records) = &ends[1];
        assert_eq!(*end, StoredCommandEnd::Finished(stale));
        assert_eq!(receipt.rejection, Some(ReasonCode::PlanningRevisionStale));
        assert!(matches!(
            records.as_slice(),
            [
                KernelEvent::CommandReceived { .. },
                KernelEvent::CommandRejected {
                    reason: ReasonCode::PlanningRevisionStale,
                    ..
                },
            ]
        ));

        // Another error is a failure. The cause is in the end and in the record.
        let (receipt, end, records) = &ends[2];
        assert_eq!(
            *end,
            StoredCommandEnd::Failed("the store is not writable".to_string())
        );
        assert_eq!(receipt.rejection, None);
        assert!(matches!(
            records.as_slice(),
            [
                KernelEvent::CommandReceived { .. },
                KernelEvent::CommandCompleted {
                    result: OperationEnd::Failed,
                    detail: Some(detail),
                    ..
                },
            ] if detail == "the store is not writable"
        ));
    }

    #[test]
    fn the_kernel_refuses_a_destructive_command_without_confirmation_and_records_the_caller() {
        // plan 18 K4-5: the kernel checks the effect of the spec. The inbound adapters do not.
        use crate::domain::kernel_event::{
            CALLER_NAME_MAX_CHARS, KernelCommandDescriptor, KernelEvent,
        };
        use crate::domain::kernel_spec::KernelCommandKind;
        let described = |confirmed, caller: Option<String>| KernelCommandDescriptor {
            command: KernelCommandKind::ResetPlanning,
            thread_id: String::new(),
            fingerprint: "fp-1".to_string(),
            idempotency_key: None,
            confirmed,
            caller,
        };
        let log = Arc::new(MemoryKernelEventLog::default());
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(log.clone(), "/workspace");
        assert!(matches!(
            runtime.dispatch_client_command(
                KernelClientCommand::Core(AppCommand::Noop),
                Some(&described(false, None))
            ),
            ClientCommandDispatch::ConfirmationRequired
        ));
        assert!(
            runtime.take_published_kernel_records().is_empty(),
            "a command that the kernel did not take is not an operation"
        );

        let long_name = "x".repeat(CALLER_NAME_MAX_CHARS + 20);
        assert!(matches!(
            runtime.dispatch_client_command(
                KernelClientCommand::Core(AppCommand::Noop),
                Some(&described(true, Some(long_name)))
            ),
            ClientCommandDispatch::Ran {
                operation: Some(_),
                ..
            }
        ));
        let published = runtime.take_published_kernel_records();
        let KernelEvent::CommandReceived { caller, .. } = &published[0].event else {
            panic!("the first record is the received command: {published:?}");
        };
        assert_eq!(
            caller.as_deref().map(|caller| caller.chars().count()),
            Some(CALLER_NAME_MAX_CHARS),
            "the client chooses the name, so the record bounds it"
        );
    }

    #[test]
    fn host_cycle_finishes_the_auto_follow_loop_of_a_conversation_the_client_left() {
        // plan 18 K2-3: the client opens a new draft while the turn runs. The left conversation
        // still ends, gets evaluated, and submits its follow-up turn in the background.
        run_auto_follow_loop_with_host_cycles(true);
    }

    /// 턴 실행 요청을 기록하는 런타임이다. 커널 호스트 시험도 쓴다 (plan 18 K3-2).
    pub(crate) type RecordedTurns = Arc<std::sync::Mutex<Vec<(String, String)>>>;

    pub(crate) fn recording_runtime_for_test() -> (NativeClientRuntime, RecordedTurns) {
        let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
        recording_runtime_with_planning(TurnGate::default(), planning)
    }

    pub(crate) fn recording_runtime_with_turn_gate_for_test(
        gate: TurnGate,
    ) -> (NativeClientRuntime, RecordedTurns) {
        use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
        use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;

        // Gateway fixtures actually prepare prompts. As in production, Windows needs a private
        // workspace store: direct filesystem staging intentionally rejects writes there.
        let db = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let planning = PlanningServices::from_ports(
            Arc::new(FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(
                db.clone(),
            )),
            db.clone(),
            db,
            Arc::new(NoopPlanningWorkerPort),
        );
        recording_runtime_with_planning(gate, planning)
    }

    fn recording_runtime_with_planning(
        gate: TurnGate,
        planning: PlanningServices,
    ) -> (NativeClientRuntime, RecordedTurns) {
        let parallel = test_parallel_mode_control_plane_composition(planning.clone());
        let parallel_turns = parallel.parallel_mode_turn_service();
        let port = Arc::new(RecordingTurnRuntimePort {
            gate,
            ..RecordingTurnRuntimePort::default()
        });
        let turns = port.turns.clone();
        let runtime = NativeClientRuntime::new_for_test(
            StartupService::new(port.clone()),
            SessionService::new(port.clone()),
            ConversationService::new(port),
            planning,
            parallel_turns,
            parallel,
        );
        (runtime, turns)
    }

    /// 정책 query 경로만 붙인다. 조회 자체가 장부를 초기화하는지 구별하기 위해 관찰자는 시작하지 않는다.
    pub(crate) fn recording_runtime_with_issue_queries_for_test(
        service: Arc<IssueCollectionService>,
    ) -> (NativeClientRuntime, RecordedTurns) {
        let (mut runtime, turns) = recording_runtime_for_test();
        runtime.issue_collection = Some(service);
        (runtime, turns)
    }

    fn run_auto_follow_loop_with_host_cycles(leave_conversation_while_running: bool) {
        let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
        let parallel = test_parallel_mode_control_plane_composition(planning.clone());
        let parallel_turns = parallel.parallel_mode_turn_service();
        let port = Arc::new(RecordingTurnRuntimePort::default());
        let turns = port.turns.clone();
        let mut runtime = NativeClientRuntime::new_for_test(
            StartupService::new(port.clone()),
            SessionService::new(port.clone()),
            ConversationService::new(port),
            planning,
            parallel_turns,
            parallel,
        );
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
            AppCommand::SetAutoFollowMaxTurns { value: 2 },
        )));
        let turn_correlation = runtime.begin_test_turn_submission();
        for event in [
            TurnStreamEvent::ThreadPrepared {
                thread_id: "thread-1".to_string(),
                title: "Headless loop".to_string(),
                cwd: "/workspace".to_string(),
                runtime_envelope: Box::<ConversationRuntimeEnvelope>::default(),
            },
            TurnStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::<ConversationRuntimeConfigurationRequest>::default(),
            },
        ] {
            let _ = runtime.dispatch_client_event(NativeClientEvent::core(
                CoreInput::ConversationStreamUpdated {
                    correlation: turn_correlation,
                    event,
                },
            ));
        }
        if leave_conversation_while_running {
            let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
                AppCommand::InvalidateConversationLoad,
            )));
            assert!(
                runtime
                    .snapshot()
                    .conversation_runtime
                    .active_turn
                    .is_none()
            );
        }
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(
            CoreInput::ConversationStreamUpdated {
                correlation: turn_correlation,
                event: TurnStreamEvent::TurnTerminal {
                    receipt: ConversationTurnTerminalReceipt::completed(
                        "thread-1",
                        "turn-1",
                        Vec::new(),
                    )
                    .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
                    execution_snapshot_capture: Some(TurnSnapshotCapture::capture_failed(
                        "/workspace",
                        "test capture skipped".to_string(),
                    )),
                },
            },
        ));
        let correlation = match &runtime.snapshot().conversation_runtime.post_turn {
            PostTurnAuthoritySnapshot::Evaluating { correlation, .. } => correlation.clone(),
            // The shown draft has no evaluation; the left conversation evaluates its first one.
            PostTurnAuthoritySnapshot::Idle if leave_conversation_while_running => {
                post_turn_correlation(1)
            }
            other => panic!("the host should start the post-turn evaluation: {other:?}"),
        };
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::EffectCompleted(
            CoreEffectCompletion::PostTurnEvaluationCompleted {
                correlation: correlation.clone(),
                execution: Box::new(post_turn_execution(&correlation)),
            },
        )));

        let mut client_saw_auto_follow = false;
        let deadline = Instant::now() + WORKER_COMPLETION_TIMEOUT_FOR_HOST_TEST;
        while turns.lock().expect("recorded turns should lock").is_empty() {
            assert!(
                Instant::now() < deadline,
                "the host should submit the follow-up turn without a client"
            );
            for outcome in runtime.run_host_cycle(Instant::now(), Duration::from_millis(50), 16) {
                let (NativeClientDispatchOutcome::Core(core)
                | NativeClientDispatchOutcome::Combined { core, .. }) = outcome
                else {
                    continue;
                };
                client_saw_auto_follow |= core.events.iter().any(|event| {
                    matches!(event, AppEvent::AutoFollowTurnSubmissionResolved { .. })
                });
            }
        }
        assert_eq!(
            turns.lock().expect("recorded turns should lock").as_slice(),
            [("thread-1".to_string(), "continue".to_string())]
        );
        if leave_conversation_while_running {
            assert!(
                !client_saw_auto_follow,
                "the follow-up turn of a left conversation must not reach the shown transcript"
            );
        }
    }

    const WORKER_COMPLETION_TIMEOUT_FOR_HOST_TEST: Duration = Duration::from_secs(10);

    #[test]
    fn parallel_tick_waits_for_a_view_and_keeps_the_latest_one() {
        let mut runtime = native_client_runtime_for_routing_test();
        let NativeClientDispatchOutcome::Parallel(before_view) =
            runtime.dispatch_client_event(NativeClientEvent::ParallelTick {
                now: Instant::now(),
            })
        else {
            panic!("a parallel tick should route to the parallel lane");
        };
        assert!(
            before_view.presentation_events.is_empty(),
            "no workspace is known before the client reports its view"
        );

        let view = ParallelViewState {
            workspace_directory: "/workspace".to_string(),
            supervisor_view_active: false,
        };
        for _ in 0..2 {
            let _ =
                runtime.dispatch_client_event(NativeClientEvent::ParallelViewChanged(view.clone()));
        }
        assert_eq!(runtime.parallel_view.as_ref(), Some(&view));
    }

    #[test]
    fn bound_execution_workspace_is_independent_of_tui_views_and_subscribers() {
        let mut runtime = native_client_runtime_for_routing_test();
        let now = Instant::now();
        assert_eq!(runtime.execution_workspace(), None);
        assert_eq!(runtime.next_deadline(now), None);
        runtime.bind_repository_workspace("/repo/primary").unwrap();
        runtime.force_parallel_mode_for_test("/repo/primary", true);
        runtime.force_parallel_epoch_for_test("/repo/primary", 1);
        assert!(!runtime.supervisor_subscription_for_test());
        assert!(runtime.parallel_view_for_test().is_none());

        for active in [false, true, true, false, true, false] {
            runtime.set_supervisor_subscription(active);
            let _ = runtime.dispatch_client_event(NativeClientEvent::ParallelTick { now });
            assert_eq!(runtime.execution_workspace(), Some("/repo/primary"));
            assert_eq!(runtime.supervisor_subscription_for_test(), active);
        }
        let _ = runtime.dispatch_client_event(NativeClientEvent::ParallelViewChanged(
            ParallelViewState {
                workspace_directory: "/repo/unrelated".into(),
                supervisor_view_active: true,
            },
        ));
        assert_eq!(runtime.execution_workspace(), Some("/repo/primary"));
        assert!(
            runtime
                .bind_repository_workspace("/other/repository")
                .is_err()
        );
        assert_eq!(runtime.execution_workspace(), Some("/repo/primary"));
        runtime.set_supervisor_subscription(false);
        assert_eq!(runtime.execution_workspace(), Some("/repo/primary"));
    }

    #[test]
    fn host_cycle_starts_github_review_polling_setup_once_per_workspace_after_startup() {
        // plan 18 K2-6: the host, not the TUI first frame, decides when GitHub review setup starts.
        use crate::core::app::{
            GithubReviewPollingSettings, GithubReviewPollingSetupMode, StartupAttachmentSnapshot,
            StartupCheckCorrelation, StartupDiagnosticSnapshot, StartupReadySnapshot,
        };
        fn setup_count(outcomes: Vec<NativeClientDispatchOutcome>) -> usize {
            outcomes
                .into_iter()
                .filter(|outcome| {
                    let (NativeClientDispatchOutcome::Core(core)
                    | NativeClientDispatchOutcome::Combined { core, .. }) = outcome
                    else {
                        return false;
                    };
                    core.events.iter().any(|event| {
                        matches!(event, AppEvent::GithubReviewPollingSetupStarted { .. })
                    })
                })
                .count()
        }
        let diagnostic = |detail: &str| StartupDiagnosticSnapshot {
            ok: true,
            detail: detail.to_string(),
        };
        let mut runtime = native_client_runtime_for_routing_test();
        runtime.github_review_polling = Some(GithubReviewPollingSettings {
            mode: GithubReviewPollingSetupMode::Explicit {
                target: crate::domain::github_review::GithubPullRequestTarget::new(
                    "acme/widgets",
                    42,
                ),
            },
            poll_interval: Duration::from_secs(60),
        });

        assert_eq!(
            setup_count(runtime.run_host_cycle(Instant::now(), Duration::ZERO, 16)),
            0,
            "no setup before the startup checks succeed"
        );
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::Command(
            AppCommand::RunStartupChecks {
                workspace_directory: "/tmp/workspace".to_string(),
            },
        )));
        let _ = runtime.dispatch_client_event(NativeClientEvent::core(CoreInput::EffectCompleted(
            CoreEffectCompletion::StartupChecksLoaded {
                correlation: StartupCheckCorrelation::new(1, "/tmp/workspace"),
                result: Ok(Box::new(StartupReadySnapshot {
                    cwd: "/tmp/workspace".to_string(),
                    workspace_path: "/tmp/workspace".to_string(),
                    can_continue: true,
                    codex_binary: diagnostic("/usr/bin/codex"),
                    workspace: diagnostic("git repo: /tmp/workspace"),
                    app_server_initialize: diagnostic("initialized"),
                    account: diagnostic("authenticated"),
                    attachment: StartupAttachmentSnapshot {
                        mode_label: "provider-launched".to_string(),
                        recovery_anchor_label: "provider-thread-id".to_string(),
                    },
                    warnings: Vec::new(),
                    schema_snapshot: "embedded schema".to_string(),
                })),
            },
        )));

        assert_eq!(
            setup_count(runtime.run_host_cycle(Instant::now(), Duration::ZERO, 16)),
            1,
            "the startup workspace starts the setup without a client"
        );
        assert_eq!(
            setup_count(runtime.run_host_cycle(Instant::now(), Duration::ZERO, 16)),
            0,
            "the same workspace does not start the setup again"
        );
        let _ = runtime.dispatch_client_event(NativeClientEvent::ParallelViewChanged(
            ParallelViewState {
                workspace_directory: "/tmp/other".to_string(),
                supervisor_view_active: false,
            },
        ));
        assert_eq!(
            setup_count(runtime.run_host_cycle(Instant::now(), Duration::ZERO, 16)),
            1,
            "a new shown workspace starts a new setup for the standalone TUI"
        );
        runtime.bind_repository_workspace("/tmp/primary").unwrap();
        assert_eq!(
            setup_count(runtime.run_host_cycle(Instant::now(), Duration::ZERO, 16)),
            1
        );
        let _ = runtime.dispatch_client_event(NativeClientEvent::ParallelViewChanged(
            ParallelViewState {
                workspace_directory: "/tmp/unrelated".into(),
                supervisor_view_active: false,
            },
        ));
        assert_eq!(
            setup_count(runtime.run_host_cycle(Instant::now(), Duration::ZERO, 16)),
            0
        );
        assert_eq!(runtime.execution_workspace(), Some("/tmp/primary"));
    }

    fn native_client_runtime_for_routing_test() -> NativeClientRuntime {
        let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
        let parallel = test_parallel_mode_control_plane_composition(planning.clone());
        let parallel_turns = parallel.parallel_mode_turn_service();
        let port = Arc::new(UnusedNativeRuntimePort);
        NativeClientRuntime::new_for_test(
            StartupService::new(port.clone()),
            SessionService::new(port.clone()),
            ConversationService::new(port),
            planning,
            parallel_turns,
            parallel,
        )
    }

    fn routing_event(correlation: &PostTurnEvaluationCorrelation) -> AppEvent {
        AppEvent::PostTurnContinuationRoutingRequested {
            correlation: correlation.clone(),
            execution: Box::new(post_turn_execution(correlation)),
        }
    }

    pub(crate) fn post_turn_correlation(generation: u64) -> PostTurnEvaluationCorrelation {
        PostTurnEvaluationCorrelation::new(
            generation,
            "thread-1",
            "turn-1",
            "/workspace",
            "/workspace",
        )
    }

    pub(crate) fn post_turn_execution(
        correlation: &PostTurnEvaluationCorrelation,
    ) -> PostTurnExecution {
        PostTurnExecution {
            thread_id: correlation.thread_id.clone(),
            completed_turn_id: correlation.completed_turn_id.clone(),
            runtime_projection_workspace_directory: correlation.turn_workspace_directory.clone(),
            evaluation: PostTurnOutcome {
                provenance: PostTurnProvenance::new(correlation.completed_turn_id.clone()),
                runtime_projection: RuntimeProjection::uninitialized(),
                planning_repair_state: None,
                runtime_notices: Vec::new(),
                action: PostTurnContinuationAction::QueueAutoPrompt(Box::new(
                    PostTurnQueuedPrompt {
                        prompt: "continue".to_string(),
                        mode_label: "planning queue".to_string(),
                        transcript_text: "continue".to_string(),
                    },
                )),
                operator_alerts: Vec::new(),
            },
            planning_worker_panel_state: PlanningWorkerPanelState::default(),
        }
    }
}
