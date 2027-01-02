//! 커널 호스트이다 (plan 18 K3-2). 커널(`NativeClientRuntime` + core)을 전용 OS 스레드에서 돌리고, 클라이언트는
//! `KernelClientHandle` 로 명령을 보내고, 조회하고, 이벤트를 받는다. 커널 상태는 이 스레드만 바꾼다. 비동기
//! 전송(Gateway)과는 채널로만 만나므로 core 와 application 은 tokio 를 모른다.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::application::port::inbound::issue_automation_policy_query_port::IssueAutomationPolicyInspection;
use crate::application::port::inbound::stored_command_port::{
    StoredCommand, StoredCommandOutcome, StoredCommandResult,
};
use crate::core::app::{
    AppCommand, AppEvent, AppSnapshot, CoreInput, PlanningRuntimeRefreshCorrelation,
    ThreadActivitySummary,
};
use crate::core::native_client_port::{
    NativeClientDispatchOutcome, NativeClientEvent, ParallelModeControlPlaneCommand,
    ParallelModeControlPlanePresentationEvent,
};
use crate::core::runtime::CoreInputWaker;
use crate::domain::issue_automation::collection::{
    IssueCollectionDetail, IssueCollectionPage, IssueCollectionQuery,
};
use crate::domain::issue_automation::decision::StoredIssueDecision;
use crate::domain::issue_work::IssueReference;
use crate::domain::kernel_event::{
    KernelCommandDescriptor, KernelEventPage, OperationReceipt, OperationStatus, ReasonCode,
    RecordedKernelEvent, TurnEndOutcome,
};
use crate::domain::parallel_mode::ParallelModeSupervisorSnapshot;
use crate::domain::planning::RuntimeProjection;
use crate::kernel::issue_observer::IssueCollectionHostView;
use crate::kernel::native_client_runtime::{
    ClientCommandDispatch, KernelClientCommand, NativeClientRuntime, PrDecisionStart,
    StoredCommandEnd,
};

/*
 * 커널 스레드는 다음 마감 시각까지만 잔다 (plan 19 Q3-4). 클라이언트, core, 병렬 완료, 이슈 관찰 완료는 커널
 * 스레드를 깨우므로 입력은 기다리지 않는다 (Q2-4). 마감이 없으면 이 시간까지 잔다. 이 값은 시계 일의 주기가 아니라
 * 안전망이다: 마감을 알리지 않는 시계 일이 생겨도 그 일이 멈추지 않고 이 시간 안에 한 번은 돈다.
 */
const HOST_IDLE_WAIT: Duration = Duration::from_secs(30);
/// 넘친 클라이언트에 `Resync` 를 다시 보내는 간격이다. 그 클라이언트가 비우는 일은 커널을 깨우지 않는다.
const HOST_RESYNC_RETRY_WAIT: Duration = Duration::from_millis(250);
/// 한 주기에 처리하는 core 입력 수이고, 한 주기 전에 처리하는 클라이언트 입력 수이다.
const HOST_MAX_INPUTS_PER_CYCLE: usize = 64;
/// 저장 명령의 답을 planning 읽기 때문에 미루는 최대 시간이다. 호출자가 답을 기다리는 시간(`KERNEL_CALL_TIMEOUT`)보다 짧다.
const STORED_COMMAND_REFRESH_WAIT: Duration = Duration::from_secs(5);
/// 클라이언트마다 쌓아 둘 이벤트 수이다. 넘치면 그 클라이언트에 `Resync` 를 보내고 증분은 버린다.
const CLIENT_EVENT_CAPACITY: usize = 1024;
/// 첫 클라이언트가 붙을 때, 이 시간 안에 감독 점검을 했으면 다시 하지 않는다. Gateway 는 같은 저장소의 다른 폴더로
/// 다시 붙을 때도 이전 붙음을 먼저 떼므로, 점검(push 준비 점검 포함)이 되풀이되지 않게 한다.
const SUPERVISOR_INSPECTION_REUSE: Duration = Duration::from_secs(60);
/// 붙기 요청에 커널 스레드가 답할 때까지 기다리는 최대 시간이다. 붙기 요청은 커널 스레드를 깨우므로 보통 바로 답한다.
const ATTACH_REPLY_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) type KernelClientId = u64;

/// 커널이 명령 하나를 처리한 결과이다 (plan 19 Q3-6).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum KernelCommandOutcome {
    /// 커널이 명령을 실행했다. `events` 는 그 처리에서 나온 core 이벤트이고, 요청한 클라이언트는 이것으로 거절
    /// 이유를 안다. 같은 이벤트는 모든 클라이언트에도 간다. `operation` 은 기록한 명령의 영수증이다.
    Handled {
        events: Vec<AppEvent>,
        operation: Option<OperationReceipt>,
        /// 저장 명령의 끝이다 (plan 18 K4-9d). core 명령은 없다.
        stored: Option<StoredCommandEnd>,
    },
    /// 같은 멱등 키의 같은 명령을 전에 받았다. 실행하지 않았다.
    Replayed(OperationReceipt),
    /// 그 멱등 키는 다른 명령에 썼다. 실행하지 않았다.
    KeyReused,
    /// 이 커널은 기록이 없어서 재전송을 가릴 수 없다. 키가 있는 명령을 실행하지 않았다.
    KeyUnavailable,
    /// 지우는 명령이 확인 없이 왔다 (plan 18 K4-5). 실행하지 않았다.
    ConfirmationRequired,
    /// 이슈 수집 등 core 밖 런타임 명령의 거절이다.
    Rejected(ReasonCode),
}

/// 커널 호출이 답을 받지 못한 이유이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KernelCallError {
    /// 커널 스레드가 끝났다.
    Stopped,
    /// 커널 스레드가 정한 시간 안에 답하지 않았다. 요청은 그 뒤에 처리될 수 있다.
    TimedOut,
}

impl std::fmt::Display for KernelCallError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped => formatter.write_str("the kernel stopped"),
            Self::TimedOut => formatter.write_str("the kernel did not answer in time"),
        }
    }
}

impl std::error::Error for KernelCallError {}

fn wait_reply<T>(answer: &Receiver<T>, timeout: Duration) -> Result<T, KernelCallError> {
    answer.recv_timeout(timeout).map_err(|error| match error {
        mpsc::RecvTimeoutError::Timeout => KernelCallError::TimedOut,
        mpsc::RecvTimeoutError::Disconnected => KernelCallError::Stopped,
    })
}

/// 클라이언트가 받는 이벤트이다. core 이벤트를 프로토콜 이벤트로 바꾸는 일은 inbound adapter 가 한다.
#[derive(Debug, Clone)]
pub(crate) enum KernelHostEvent {
    Core(Box<AppEvent>),
    /// 병렬 작업 상태가 바뀌었다 (plan 18 K3-6). 병렬 제어부 이벤트를 모은 지금 상태 전체이다.
    Parallel(Box<ParallelHostView>),
    /// planning 투영(큐)이 바뀌었다 (plan 18 K3-6). 바뀐 뒤의 투영 전체이다.
    Planning(Box<RuntimeProjection>),
    /// 이슈 수집 설정이나 관찰 판이 바뀌었다. 목록은 issues로 다시 읽는다.
    Issues(Box<IssueCollectionHostView>),
    /// 같은 장부 commit의 metadata와 catalog 판이다. 질문·메모를 포함하지 않는다.
    IssueDecision {
        decision: Box<crate::domain::kernel_event::IssueDecisionFactRecord>,
        revision: u64,
        reason: Option<crate::domain::kernel_spec::ReasonCode>,
    },
    /// 이벤트가 넘쳐 일부를 버렸다. 클라이언트는 조회로 다시 맞추고, 판단 기록은 마지막으로 받은 sequence 뒤를
    /// `history` 로 읽는다 (plan 19 Q3-3b).
    Resync,
    /// 판단 사건 하나를 기록했다 (plan 19 Q3-3b). sequence 는 기록과 같다.
    Recorded(Box<RecordedKernelEvent>),
}

/// 조회 결과이다. 클라이언트가 지금 상태를 다시 그릴 때 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KernelHostView {
    pub(crate) snapshot: AppSnapshot,
    pub(crate) thread_activity: Vec<ThreadActivitySummary>,
    pub(crate) parallel: ParallelHostView,
}

/// 저장소에 아직 없을 수 있는 확인 항목의 재료이다. 읽는 쪽이 저장된 것과 합친다.
pub(crate) struct LiveAttentionSources {
    pub decisions: Vec<StoredIssueDecision>,
    pub recent_turns: Vec<RecordedKernelEvent>,
}

/*
 * 커널의 병렬 작업 상태이다 (plan 18 K3-6). 병렬 제어부는 상태가 아니라 화면에 보일 이벤트를 낸다. 호스트가 그
 * 이벤트를 모아 지금 상태를 갖고, 바뀌면 클라이언트에 통째로 보낸다. 조회도 이 값을 준다.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParallelHostView {
    pub(crate) enabled: bool,
    /// 마지막 감독 스냅샷이다 (pool, 에이전트, 병합 큐, PR 검증). 클라이언트가 붙어 있는 동안 주기적으로 새로 고친다.
    pub(crate) supervisor: Option<Box<ParallelModeSupervisorSnapshot>>,
    /// 병렬 제어부가 마지막으로 알린 상태 문구이다.
    pub(crate) status: Option<String>,
}

impl ParallelHostView {
    /// 커널 작업 공간의 이벤트만 반영한다. 모드가 꺼지는 일은 `settle_parallel_state` 가 모드 값으로 다룬다.
    fn apply(
        &mut self,
        workspace: Option<&str>,
        event: &ParallelModeControlPlanePresentationEvent,
    ) {
        match event {
            ParallelModeControlPlanePresentationEvent::SupervisorSnapshotChanged {
                workspace_directory,
                snapshot,
            } if workspace == Some(workspace_directory.as_str()) => {
                self.supervisor = Some(snapshot.clone());
            }
            ParallelModeControlPlanePresentationEvent::EnterProgress {
                workspace_directory,
                status_text,
                ..
            }
            | ParallelModeControlPlanePresentationEvent::StatusShown {
                workspace_directory,
                status_text,
            } if workspace == Some(workspace_directory.as_str()) => {
                self.status = Some(status_text.clone());
            }
            _ => {}
        }
    }

    /// 닫힌 자동 실행의 명령 정리 상태이다. `unsettled` 가 없으면 남은 정리가 모두 끝났다.
    fn show_cleanup(&mut self, unsettled: Option<String>) {
        self.status =
            Some(unsettled.unwrap_or_else(|| "parallel mode: dispatch cleanup settled".into()));
    }
}

/// 클라이언트 입력함이다. 넣으면 커널 스레드를 깨운다 (plan 19 Q2-4). 커널 스레드는 core 입력함에서 기다린다.
#[derive(Clone)]
pub(crate) struct KernelInbox {
    inputs: Sender<KernelHostInput>,
    waker: CoreInputWaker,
}

impl KernelInbox {
    pub(crate) fn attention_view(
        &self,
        timeout: Duration,
    ) -> anyhow::Result<(KernelHostView, LiveAttentionSources)> {
        // 이 답은 첫 계획 읽기를 기다린다. 그래서 상태보다 먼저 묻는다.
        let (reply, answer) = mpsc::channel();
        self.send(KernelHostInput::LiveAttention { reply })?;
        let live = wait_reply(&answer, timeout)?.map_err(anyhow::Error::msg)?;
        let (reply, answer) = mpsc::channel();
        self.send(KernelHostInput::Query { reply })?;
        Ok((wait_reply(&answer, timeout)?, live))
    }
    /// 기록을 넣기만 하고 커널을 기다리지 않는다.
    pub(crate) fn record_observed_turn_end(
        &self,
        thread_id: String,
        turn_id: String,
        outcome: TurnEndOutcome,
    ) -> Result<(), KernelCallError> {
        self.send(KernelHostInput::ObservedTurnEnded {
            thread_id,
            turn_id,
            outcome,
        })
    }
    /// Gateway 가 본 PR 생성의 두 증거이다 (#2819). 기다리지 않는다.
    pub(crate) fn record_pr_creation_observed(
        &self,
        observation: crate::domain::pr_creation_offer::PrCreationObservation,
        poll: crate::domain::pr_creation_offer::PrPollEvidence,
    ) -> Result<(), KernelCallError> {
        self.send(KernelHostInput::PrCreationObserved {
            observation: Box::new(observation),
            poll: Box::new(poll),
        })
    }
    fn send(&self, input: KernelHostInput) -> Result<(), KernelCallError> {
        self.inputs
            .send(input)
            .map_err(|_| KernelCallError::Stopped)?;
        self.waker.wake();
        Ok(())
    }
}

enum KernelHostInput {
    Attach {
        reply: Sender<(KernelClientId, Receiver<KernelHostEvent>)>,
    },
    AttachTransient {
        reply: Sender<(KernelClientId, Receiver<KernelHostEvent>)>,
    },
    Command {
        command: KernelClientCommand,
        /// 기록과 멱등에 쓰는 설명이다 (plan 19 Q3-6). 없으면 기록하지 않고 영수증도 없다.
        descriptor: Option<KernelCommandDescriptor>,
        reply: Sender<KernelCommandOutcome>,
    },
    #[cfg(test)]
    Inputs(Vec<CoreInput>),
    #[cfg(test)]
    PauseForTest {
        entered: Sender<()>,
        release: Receiver<()>,
    },
    Query {
        reply: Sender<KernelHostView>,
    },
    IssueAutomation {
        reply: Sender<Result<IssueCollectionHostView, String>>,
    },
    IssueAutomationPolicy {
        reply: Sender<Option<IssueAutomationPolicyInspection>>,
    },
    LiveAttention {
        reply: Sender<Result<LiveAttentionSources, String>>,
    },
    Issues {
        query: IssueCollectionQuery,
        reply: Sender<Result<IssueCollectionPage, String>>,
    },
    Issue {
        issue: IssueReference,
        reply: Sender<Result<IssueCollectionDetail, String>>,
    },
    /// 판단 사건 기록을 cursor 로 읽는다 (plan 19 Q3-3).
    History {
        after: i64,
        limit: usize,
        reply: Sender<Result<KernelEventPage, String>>,
    },
    /// 연산 하나의 상태와 기록을 읽는다 (plan 18 K4-4).
    Operation {
        op_id: i64,
        reply: Sender<Result<OperationStatus, String>>,
    },
    Detach {
        client_id: KernelClientId,
    },
    /// Gateway 가 본 클라이언트 턴의 끝이다 (#2818). 답을 기다리지 않는다.
    ObservedTurnEnded {
        thread_id: String,
        turn_id: String,
        outcome: TurnEndOutcome,
    },
    /// Gateway 가 본 `gh pr create` 와 GitHub 읽기이다 (#2819). 답을 기다리지 않는다.
    PrCreationObserved {
        observation: Box<crate::domain::pr_creation_offer::PrCreationObservation>,
        poll: Box<crate::domain::pr_creation_offer::PrPollEvidence>,
    },
    Shutdown,
}

/// 커널이 한가해진 시각이다 (plan 18 K3-5). 클라이언트도 남은 일도 없으면 정해지고, 클라이언트가 붙거나 일이
/// 생기면 지워진다. 커널 스레드가 쓰고, 커널 목록이 커널을 내릴지 정할 때 읽는다.
#[derive(Clone, Default)]
struct KernelIdleClock(Arc<Mutex<KernelIdleState>>);

#[derive(Default)]
struct KernelIdleState {
    since: Option<Instant>,
    transient: bool,
    notification: Option<std::task::Waker>,
}

impl KernelIdleClock {
    fn record(&self, busy: bool, now: Instant) {
        let mut idle_since = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if busy {
            idle_since.since = None;
        } else if idle_since.since.is_none() {
            idle_since.since = Some(now);
            if let Some(notification) = &idle_since.notification {
                notification.wake_by_ref();
            }
        }
    }

    fn idle_since(&self) -> Option<Instant> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .since
    }
}

pub(crate) struct KernelHost {
    inbox: KernelInbox,
    thread: Option<JoinHandle<()>>,
    idle: KernelIdleClock,
}

impl KernelHost {
    pub(crate) fn reader(&self) -> KernelInbox {
        self.inbox.clone()
    }
    /// Observe an existing host without attaching a client or starting a repository.
    pub(crate) fn observe(&self, timeout: Duration) -> Result<KernelHostView, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox.send(KernelHostInput::Query { reply })?;
        wait_reply(&answer, timeout)
    }

    #[cfg(test)]
    pub(crate) fn pause_for_test(
        &self,
        entered: Sender<()>,
        release: Receiver<()>,
    ) -> Result<(), KernelCallError> {
        self.inbox
            .send(KernelHostInput::PauseForTest { entered, release })
    }

    pub(crate) fn start(runtime: NativeClientRuntime) -> std::io::Result<Self> {
        let (sender, inputs) = mpsc::channel();
        let inbox = KernelInbox {
            inputs: sender,
            waker: runtime.host_waker(),
        };
        let idle = KernelIdleClock::default();
        let host_idle = idle.clone();
        let thread = std::thread::Builder::new()
            .name("akra-kernel-host".to_string())
            .spawn(move || KernelHostLoop::new(runtime, inputs, host_idle).run())?;
        Ok(Self {
            inbox,
            thread: Some(thread),
            idle,
        })
    }

    /// 클라이언트도 남은 일도 없이 지난 시간이다. 클라이언트가 있거나 일이 남았으면 `None` 이다.
    pub(crate) fn idle_for(&self, now: Instant) -> Option<Duration> {
        self.idle
            .idle_since()
            .map(|since| now.saturating_duration_since(since))
    }

    /// 클라이언트 하나를 붙인다. 커널 스레드가 끝났으면 `Stopped`, 답이 늦으면 `TimedOut` 이다. 늦은 붙기는 커널이
    /// 답을 보내지 못하므로 스스로 지운다.
    pub(crate) fn attach(&self) -> Result<KernelClientHandle, KernelCallError> {
        self.attach_with_lifetime(false)
    }

    pub(crate) fn attach_with_lifetime(
        &self,
        transient: bool,
    ) -> Result<KernelClientHandle, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox
            .send(if transient {
                KernelHostInput::AttachTransient { reply }
            } else {
                KernelHostInput::Attach { reply }
            })
            .map_err(|_| KernelCallError::Stopped)?;
        let (client_id, events) = wait_reply(&answer, ATTACH_REPLY_TIMEOUT)?;
        Ok(KernelClientHandle {
            client_id,
            inbox: self.inbox.clone(),
            events,
        })
    }

    pub(crate) fn notify_when_idle(&self, notification: std::task::Waker) {
        self.idle
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .notification = Some(notification);
    }

    pub(crate) fn idle_is_transient(&self) -> bool {
        self.idle
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .transient
    }
}

impl Drop for KernelHost {
    fn drop(&mut self) {
        let _ = self.inbox.send(KernelHostInput::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 클라이언트 하나의 연결이다. 버리면 커널에서 떨어진다.
pub(crate) struct KernelClientHandle {
    client_id: KernelClientId,
    inbox: KernelInbox,
    events: Receiver<KernelHostEvent>,
}

/// 명령과 조회만 보내는 쪽이다. 이벤트를 받는 스레드가 핸들을 쥐는 동안 다른 작업이 명령을 보낼 때 쓴다.
/// 핸들이 떨어진 뒤에도 보낼 수 있지만, 그 클라이언트는 이벤트를 받지 않는다.
#[derive(Clone)]
pub(crate) struct KernelCommandSender {
    client_id: KernelClientId,
    inbox: KernelInbox,
}

impl KernelCommandSender {
    /// 명령을 커널에 넣는다. 커널이 처리한 뒤 그 처리에서 나온 core 이벤트를 돌려준다. 요청한 클라이언트는 이것으로
    /// 거절 이유를 안다. 같은 이벤트는 모든 클라이언트에도 간다. `TimedOut` 이어도 커널은 명령을 나중에 처리할 수 있다.
    #[cfg(test)]
    pub(crate) fn send_command(
        &self,
        command: AppCommand,
        timeout: Duration,
    ) -> Result<Vec<AppEvent>, KernelCallError> {
        self.send_described_command(KernelClientCommand::Core(command), None, timeout)
            .map(|outcome| match outcome {
                KernelCommandOutcome::Handled { events, .. } => events,
                KernelCommandOutcome::Replayed(_)
                | KernelCommandOutcome::KeyReused
                | KernelCommandOutcome::KeyUnavailable
                | KernelCommandOutcome::ConfirmationRequired
                | KernelCommandOutcome::Rejected(_) => Vec::new(),
            })
    }

    /*
     * 명령을 그 설명과 함께 커널에 넣는다 (plan 19 Q3-6). 커널은 설명으로 명령을 기록하고, 멱등 키로 재전송을 가린다.
     * 재전송이면 커널은 명령을 실행하지 않고 처음의 영수증을 돌려준다. 설명이 없는 명령(읽기 명령)은 기록하지 않는다.
     */
    pub(crate) fn send_described_command(
        &self,
        command: KernelClientCommand,
        descriptor: Option<KernelCommandDescriptor>,
        timeout: Duration,
    ) -> Result<KernelCommandOutcome, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox
            .send(KernelHostInput::Command {
                command,
                descriptor,
                reply,
            })
            .map_err(|_| KernelCallError::Stopped)?;
        wait_reply(&answer, timeout)
    }

    /// `after` 뒤의 판단 사건을 읽는다 (plan 19 Q3-3). 기록을 읽지 못하면 안쪽 `Err` 에 이유를 담는다.
    pub(crate) fn history(
        &self,
        after: i64,
        limit: usize,
        timeout: Duration,
    ) -> Result<Result<KernelEventPage, String>, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox.send(KernelHostInput::History {
            after,
            limit,
            reply,
        })?;
        wait_reply(&answer, timeout)
    }

    /// 연산 하나의 상태와 기록을 읽는다 (plan 18 K4-4). 기록을 읽지 못하면 안쪽 `Err` 에 이유를 담는다.
    pub(crate) fn operation(
        &self,
        op_id: i64,
        timeout: Duration,
    ) -> Result<Result<OperationStatus, String>, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox
            .send(KernelHostInput::Operation { op_id, reply })?;
        wait_reply(&answer, timeout)
    }

    pub(crate) fn issue_automation(
        &self,
        timeout: Duration,
    ) -> Result<Result<IssueCollectionHostView, String>, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox
            .send(KernelHostInput::IssueAutomation { reply })?;
        wait_reply(&answer, timeout)
    }

    pub(crate) fn issue_automation_policy(
        &self,
        timeout: Duration,
    ) -> Result<Option<IssueAutomationPolicyInspection>, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox
            .send(KernelHostInput::IssueAutomationPolicy { reply })?;
        wait_reply(&answer, timeout)
    }

    pub(crate) fn live_attention_sources(
        &self,
        timeout: Duration,
    ) -> Result<Result<LiveAttentionSources, String>, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox.send(KernelHostInput::LiveAttention { reply })?;
        wait_reply(&answer, timeout)
    }

    pub(crate) fn issues(
        &self,
        query: IssueCollectionQuery,
        timeout: Duration,
    ) -> Result<Result<IssueCollectionPage, String>, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox.send(KernelHostInput::Issues { query, reply })?;
        wait_reply(&answer, timeout)
    }

    pub(crate) fn issue(
        &self,
        issue: IssueReference,
        timeout: Duration,
    ) -> Result<Result<IssueCollectionDetail, String>, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox.send(KernelHostInput::Issue { issue, reply })?;
        wait_reply(&answer, timeout)
    }

    pub(crate) fn query(&self, timeout: Duration) -> Result<KernelHostView, KernelCallError> {
        let (reply, answer) = mpsc::channel();
        self.inbox
            .send(KernelHostInput::Query { reply })
            .map_err(|_| KernelCallError::Stopped)?;
        wait_reply(&answer, timeout)
    }

    /// 이 클라이언트를 커널에서 뗀다. 커널은 이벤트 채널을 닫고, 이벤트를 기다리던 쪽은 바로 끝을 본다.
    pub(crate) fn detach(&self) {
        let _ = self.inbox.send(KernelHostInput::Detach {
            client_id: self.client_id,
        });
    }
}

impl KernelClientHandle {
    pub(crate) fn client_id(&self) -> KernelClientId {
        self.client_id
    }

    pub(crate) fn commands(&self) -> KernelCommandSender {
        KernelCommandSender {
            client_id: self.client_id,
            inbox: self.inbox.clone(),
        }
    }

    #[cfg(test)]
    pub(crate) fn send_command(&self, command: AppCommand) -> Option<Vec<AppEvent>> {
        self.commands()
            .send_command(command, TEST_REPLY_TIMEOUT)
            .ok()
    }

    #[cfg(test)]
    pub(crate) fn query(&self) -> Option<KernelHostView> {
        self.commands().query(TEST_REPLY_TIMEOUT).ok()
    }

    #[cfg(test)]
    pub(crate) fn recv_event_timeout(&self, timeout: Duration) -> Option<KernelHostEvent> {
        self.recv_event(timeout).ok()
    }

    /// 이벤트를 기다린다. `Disconnected` 는 커널이 끝난 경우이다.
    pub(crate) fn recv_event(
        &self,
        timeout: Duration,
    ) -> Result<KernelHostEvent, mpsc::RecvTimeoutError> {
        self.events.recv_timeout(timeout)
    }

    /// 시험이 커널 입력(스트림 이벤트, 효과 완료)을 직접 넣는다. 한 묶음은 호스트 주기 사이에 끊기지 않는다.
    #[cfg(test)]
    pub(crate) fn send_inputs_for_test(&self, inputs: Vec<CoreInput>) {
        let _ = self.inbox.send(KernelHostInput::Inputs(inputs));
    }
}

#[cfg(test)]
const TEST_REPLY_TIMEOUT: Duration = Duration::from_secs(10);

impl Drop for KernelClientHandle {
    fn drop(&mut self) {
        let _ = self.inbox.send(KernelHostInput::Detach {
            client_id: self.client_id,
        });
    }
}

struct ClientSink {
    events: SyncSender<KernelHostEvent>,
    resync_pending: bool,
    transient: bool,
}

struct KernelHostLoop {
    clock: Box<dyn Fn() -> Instant + Send>,
    runtime: NativeClientRuntime,
    inputs: Receiver<KernelHostInput>,
    clients: BTreeMap<KernelClientId, ClientSink>,
    next_client_id: KernelClientId,
    thread_activity: Vec<ThreadActivitySummary>,
    parallel: ParallelHostView,
    planning: Box<RuntimeProjection>,
    last_supervisor_inspection: Option<Instant>,
    /// 병렬 보기에 알린 감독 화면 값이다. 조립 때는 화면이 없으므로 `false` 이다.
    supervisor_view_active: bool,
    idle: KernelIdleClock,
    /// 클라이언트 입력함에 처리하지 못한 입력이 남았다. 다음 주기는 기다리지 않는다.
    client_inputs_left: bool,
    /// 답을 미룬 저장 명령이다 (`hold_stored_answer`).
    held_stored_answers: Vec<HeldStoredAnswer>,
    /// 증거를 기다리는 PR 생성 등록 결정의 답이다 (#2819). 열쇠는 런타임이 준 번호이다.
    held_pr_decisions: BTreeMap<u64, Sender<KernelCommandOutcome>>,
    stored_plan: StoredPlanRead,
    held_attention: Vec<Sender<Result<LiveAttentionSources, String>>>,
}

/// 저장 명령의 미룬 답이다. 커널의 planning 이 `planning_revision` 에 닿거나 `deadline` 이 지나면 보낸다.
struct HeldStoredAnswer {
    reply: Sender<KernelCommandOutcome>,
    outcome: KernelCommandOutcome,
    planning_revision: i64,
    deadline: Instant,
}

/*
 * 저장 명령 뒤에 커널이 planning 을 다시 읽기 시작했으면, 그 읽기가 닿아야 하는 revision 이다. 성공한 명령은 그
 * 변경의 revision 이다. 낡은 revision 으로 거절된 명령은 저장소의 지금 revision 이다: 호출자는 답 바로 뒤에
 * `planning` 을 조회해서 그 값으로 다시 보낸다. 그 밖의 거절과 실패는 기다릴 값이 없다.
 */
/// 증거를 커널 밖에서 읽어야 하는 PR 생성 제안 결정이다.
fn is_pr_creation_decision(command: &KernelClientCommand) -> bool {
    matches!(
        command,
        KernelClientCommand::Stored(stored)
            if matches!(stored.as_ref(), StoredCommand::DecidePrCreationOffer { .. })
    )
}

/// 이 커널이 저장된 계획을 읽은 적이 있는가. 한 번 읽었으면 뒤의 실패는 마지막 계획을 남긴다.
#[derive(Debug, PartialEq)]
enum StoredPlanRead {
    Unread,
    Reading(PlanningRuntimeRefreshCorrelation),
    Read,
}

impl StoredPlanRead {
    fn observe(&mut self, event: &AppEvent) {
        if *self == Self::Read {
            return;
        }
        match event {
            AppEvent::PlanningRuntimeRefreshStarted { correlation } => {
                *self = Self::Reading(correlation.clone());
            }
            AppEvent::PlanningRuntimeRefreshed { result, .. } => {
                *self = if result.is_ok() {
                    Self::Read
                } else {
                    Self::Unread
                };
            }
            // 새 읽기가 밀어낸 이전 읽기의 취소는 세지 않는다.
            AppEvent::PlanningRuntimeRefreshCancelled { correlation }
                if *self == Self::Reading(correlation.clone()) =>
            {
                *self = Self::Unread;
            }
            _ => {}
        }
    }
}

fn stored_change_being_read(outcome: &KernelCommandOutcome) -> Option<i64> {
    let KernelCommandOutcome::Handled {
        events,
        stored: Some(StoredCommandEnd::Finished(end)),
        ..
    } = outcome
    else {
        return None;
    };
    let planning_revision = match end {
        StoredCommandOutcome::Done(
            StoredCommandResult::TaskCreated {
                planning_revision, ..
            }
            | StoredCommandResult::TaskUpdated {
                planning_revision, ..
            }
            | StoredCommandResult::TaskDeleted {
                planning_revision, ..
            }
            | StoredCommandResult::DirectionCreated {
                planning_revision, ..
            }
            | StoredCommandResult::DirectionUpdated {
                planning_revision, ..
            }
            | StoredCommandResult::DirectionDeleted {
                planning_revision, ..
            }
            | StoredCommandResult::PlanningFilesApplied {
                planning_revision, ..
            }
            | StoredCommandResult::DraftPromoted {
                planning_revision: Some(planning_revision),
                ..
            },
        ) => *planning_revision,
        StoredCommandOutcome::Rejected(rejection) => rejection.planning_revision?,
        StoredCommandOutcome::Done(
            StoredCommandResult::IssueAutomationModeChanged { .. }
            | StoredCommandResult::WorkHandedOver { .. }
            | StoredCommandResult::TaskVerificationRequested { .. }
            | StoredCommandResult::EvidencePrepared { .. }
            | StoredCommandResult::CriterionEvidenceRecorded { .. }
            | StoredCommandResult::CriterionWaived { .. }
            | StoredCommandResult::IssueAutonomyChanged { .. }
            | StoredCommandResult::IssueBindingPauseRequested { .. }
            | StoredCommandResult::IssueAccountQuotaRetryRequested { .. }
            | StoredCommandResult::PrCreationOfferDecided { .. }
            | StoredCommandResult::IssueDecisionResolved { .. }
            | StoredCommandResult::IssueDecisionRequested { .. }
            | StoredCommandResult::IssueIntervened { .. }
            | StoredCommandResult::PlanningFilesExported { .. }
            | StoredCommandResult::DraftPromoted {
                planning_revision: None,
                ..
            }
            | StoredCommandResult::ParallelAgentProfilesSaved { .. },
        ) => {
            return None;
        }
    };
    events
        .iter()
        .any(|event| matches!(event, AppEvent::PlanningRuntimeRefreshStarted { .. }))
        .then_some(planning_revision)
}

impl KernelHostLoop {
    fn new(
        runtime: NativeClientRuntime,
        inputs: Receiver<KernelHostInput>,
        idle: KernelIdleClock,
    ) -> Self {
        let parallel = ParallelHostView {
            enabled: runtime.parallel_mode_enabled(),
            ..ParallelHostView::default()
        };
        let planning = runtime.snapshot().planning_parallel.planning_runtime;
        Self {
            clock: Box::new(Instant::now),
            runtime,
            inputs,
            clients: BTreeMap::new(),
            next_client_id: 1,
            thread_activity: Vec::new(),
            parallel,
            planning,
            last_supervisor_inspection: None,
            supervisor_view_active: false,
            idle,
            client_inputs_left: false,
            held_stored_answers: Vec::new(),
            held_pr_decisions: BTreeMap::new(),
            stored_plan: StoredPlanRead::Unread,
            held_attention: Vec::new(),
        }
    }

    fn run(mut self) {
        // 저장된 계획을 먼저 읽는다. 읽지 않은 계획은 "할 일 없음" 으로 보인다.
        self.refresh_planning();
        while self.run_once() {}
    }

    /// One owner for client draining, idle accounting and the wait budget. A shutdown
    /// queued during the wait is eligible for the next client drain. The step that
    /// dequeues it stops before any tick.
    fn run_once(&mut self) -> bool {
        if !self.handle_pending_inputs() {
            return false;
        }
        let now = (self.clock)();
        self.record_idle(now);
        self.run_cycle_with_clock(self.next_wait(now));
        true
    }

    /*
     * 입력 없이 잘 수 있는 시간이다 (plan 19 Q3-4). 가장 가까운 마감까지이고, 마감이 지났으면 0 이다. `Resync` 를
     * 못 받은 클라이언트가 있으면 짧게만 잔다. 마감이 없으면 안전망 시간까지 잔다.
     */
    fn next_wait(&self, now: Instant) -> Duration {
        if self.client_inputs_left {
            return Duration::ZERO;
        }
        let until_deadline = self
            .runtime
            .next_deadline(now)
            .map_or(HOST_IDLE_WAIT, |deadline| {
                deadline.saturating_duration_since(now)
            });
        let resync_pending = self.clients.values().any(|client| client.resync_pending);
        let limit = if resync_pending {
            HOST_RESYNC_RETRY_WAIT
        } else {
            HOST_IDLE_WAIT
        };
        let until_held_answer = self
            .held_stored_answers
            .iter()
            .map(|held| held.deadline.saturating_duration_since(now))
            .min()
            .unwrap_or(limit);
        until_deadline.min(limit).min(until_held_answer)
    }

    /*
     * 클라이언트 입력을 `HOST_MAX_INPUTS_PER_CYCLE` 개까지 처리한다. 끝내라는 입력이 왔거나 보내는 쪽이 모두
     * 사라졌으면 `false` 이다. 클라이언트가 입력함을 계속 채워도 core 주기(내부 완료, `Tick`)가 돈다 (#2298).
     */
    fn handle_pending_inputs(&mut self) -> bool {
        for _ in 0..HOST_MAX_INPUTS_PER_CYCLE {
            match self.inputs.try_recv() {
                Ok(KernelHostInput::Shutdown) | Err(mpsc::TryRecvError::Disconnected) => {
                    return false;
                }
                Ok(input) => self.handle_input(input),
                Err(mpsc::TryRecvError::Empty) => {
                    self.client_inputs_left = false;
                    return true;
                }
            }
        }
        self.client_inputs_left = true;
        true
    }

    /// The seeded simulator supplies a fixed instant for a cycle, without sleeping.
    #[cfg(test)]
    fn run_cycle(&mut self, now: Instant, wait: Duration) {
        let clock = std::mem::replace(&mut self.clock, Box::new(move || now));
        self.run_cycle_with_clock(wait);
        self.clock = clock;
    }

    fn run_cycle_with_clock(&mut self, wait: Duration) {
        let (now, outcomes) =
            self.runtime
                .run_host_cycle_with_clock(&self.clock, wait, HOST_MAX_INPUTS_PER_CYCLE);
        for outcome in outcomes {
            self.publish_at(outcome, now);
        }
        self.sync_parallel_mode();
        self.finish_pr_creation_work();
        self.flush_pending_resyncs();
        self.send_due_stored_answers((self.clock)());
    }

    /// worker 가 증거를 읽은 등록 결정을 실행하고 들고 있던 답을 보낸다 (#2819).
    fn finish_pr_creation_work(&mut self) {
        for (ticket, dispatch) in self.runtime.finish_pr_creation_work() {
            let outcome = self.command_outcome(dispatch);
            if let Some(reply) = self.held_pr_decisions.remove(&ticket) {
                let _ = reply.send(outcome);
            }
        }
        self.broadcast_published_records();
    }

    /// 클라이언트도 남은 일도 없으면 한가한 시각을 정한다. 하나라도 있으면 지운다.
    fn record_idle(&self, now: Instant) {
        let busy = !self.clients.is_empty() || self.runtime.has_remaining_work();
        self.idle.record(busy, now);
    }

    fn handle_input(&mut self, input: KernelHostInput) {
        let transient = matches!(&input, KernelHostInput::AttachTransient { .. });
        match input {
            KernelHostInput::Attach { reply } | KernelHostInput::AttachTransient { reply } => {
                let client_id = self.next_client_id;
                self.next_client_id += 1;
                let (events, receiver) = mpsc::sync_channel(CLIENT_EVENT_CAPACITY);
                let first_client = self.clients.is_empty();
                self.clients.insert(
                    client_id,
                    ClientSink {
                        events,
                        resync_pending: false,
                        transient,
                    },
                );
                if first_client {
                    self.start_supervisor_view();
                }
                // 답하기 전에 지운다. 붙기가 끝난 뒤 커널 목록이 이 커널을 한가하다고 보지 않는다.
                self.idle.record(true, (self.clock)());
                if reply.send((client_id, receiver)).is_err() {
                    self.remove_client(client_id);
                }
            }
            KernelHostInput::Command {
                command,
                descriptor,
                reply,
            } if is_pr_creation_decision(&command) => {
                match self
                    .runtime
                    .begin_pr_creation_decision(command, descriptor.as_ref())
                {
                    PrDecisionStart::Done(dispatch) => {
                        let _ = reply.send(self.command_outcome(dispatch));
                    }
                    PrDecisionStart::Reading(ticket) => {
                        self.held_pr_decisions.insert(ticket, reply);
                    }
                }
                self.broadcast_published_records();
            }
            KernelHostInput::Command {
                command,
                descriptor,
                reply,
            } => {
                let outcome = self.handle_command(command, descriptor.as_ref());
                match stored_change_being_read(&outcome) {
                    Some(planning_revision) => {
                        self.hold_stored_answer(reply, outcome, planning_revision);
                    }
                    None => {
                        let _ = reply.send(outcome);
                    }
                }
            }
            #[cfg(test)]
            KernelHostInput::Inputs(inputs) => {
                for input in inputs {
                    let outcome = self
                        .runtime
                        .dispatch_client_event(NativeClientEvent::core(input));
                    self.publish(outcome);
                }
            }
            KernelHostInput::History {
                after,
                limit,
                reply,
            } => {
                // shortcut: 기록을 커널 스레드에서 읽는다 (한 쪽은 최대 500개). 읽기가 느려지면 읽기 전용 연결로 옮긴다.
                let page = self
                    .runtime
                    .kernel_event_history(after, limit)
                    .map_err(|error| format!("{error:#}"));
                let _ = reply.send(page);
            }
            KernelHostInput::IssueAutomation { reply } => {
                let state = self
                    .runtime
                    .issue_collection_view((self.clock)())
                    .map_err(|_| "issue collection local state could not be read".to_string());
                let _ = reply.send(state);
            }
            KernelHostInput::IssueAutomationPolicy { reply } => {
                let _ = reply.send(self.runtime.issue_automation_policy());
            }
            KernelHostInput::LiveAttention { reply } => {
                self.held_attention.push(reply);
                // 첫 읽기가 실패했으면 물을 때 다시 읽는다.
                if self.stored_plan == StoredPlanRead::Unread {
                    self.refresh_planning();
                }
                self.answer_held_attention();
            }
            KernelHostInput::Issues { query, reply } => {
                let page = self
                    .runtime
                    .issue_collection_page(&query)
                    .map_err(|_| "issue collection local state could not be read".to_string());
                let _ = reply.send(page);
            }
            KernelHostInput::Issue { issue, reply } => {
                let detail = self
                    .runtime
                    .issue_collection_detail(&issue)
                    .map_err(|_| "issue collection local state could not be read".to_string());
                let _ = reply.send(detail);
            }
            KernelHostInput::Operation { op_id, reply } => {
                let status = self
                    .runtime
                    .kernel_operation(op_id)
                    .map_err(|error| format!("{error:#}"));
                let _ = reply.send(status);
            }
            #[cfg(test)]
            KernelHostInput::PauseForTest { entered, release } => {
                let _ = entered.send(());
                assert!(
                    release.recv_timeout(Duration::from_secs(10)).is_ok(),
                    "host test barrier release missing"
                );
            }
            KernelHostInput::Query { reply } => {
                let _ = reply.send(KernelHostView {
                    snapshot: self.runtime.snapshot(),
                    thread_activity: self.thread_activity.clone(),
                    parallel: self.parallel.clone(),
                });
            }
            KernelHostInput::Detach { client_id } => self.remove_client(client_id),
            KernelHostInput::ObservedTurnEnded {
                thread_id,
                turn_id,
                outcome,
            } => {
                self.runtime
                    .record_observed_turn_end(thread_id, turn_id, outcome);
                self.broadcast_published_records();
            }
            KernelHostInput::PrCreationObserved { observation, poll } => {
                self.runtime
                    .record_pr_creation_observed(*observation, *poll);
                self.broadcast_published_records();
            }
            KernelHostInput::Shutdown => {}
        }
    }

    /// 클라이언트의 명령을 처리한다. 런타임이 명령을 기록하고 멱등 키로 재전송을 가린다 (plan 19 Q3-6).
    fn handle_command(
        &mut self,
        command: KernelClientCommand,
        descriptor: Option<&KernelCommandDescriptor>,
    ) -> KernelCommandOutcome {
        let dispatch = self.runtime.dispatch_client_command(command, descriptor);
        self.command_outcome(dispatch)
    }

    /// 런타임이 처리한 명령의 답을 만들고 그 화면 변화를 알린다.
    fn command_outcome(&mut self, dispatch: ClientCommandDispatch) -> KernelCommandOutcome {
        match dispatch {
            ClientCommandDispatch::Replayed(receipt) => KernelCommandOutcome::Replayed(receipt),
            ClientCommandDispatch::KeyReused => KernelCommandOutcome::KeyReused,
            ClientCommandDispatch::KeyUnavailable => KernelCommandOutcome::KeyUnavailable,
            ClientCommandDispatch::Rejected(reason) => KernelCommandOutcome::Rejected(reason),
            ClientCommandDispatch::ConfirmationRequired => {
                KernelCommandOutcome::ConfirmationRequired
            }
            ClientCommandDispatch::Ran {
                outcome,
                operation,
                stored,
            } => {
                let events = core_events(&outcome).to_vec();
                self.publish(outcome);
                self.sync_parallel_mode();
                KernelCommandOutcome::Handled {
                    events,
                    operation,
                    stored,
                }
            }
        }
    }

    /*
     * 저장 명령의 답을 미룬다 (plan 18 K4-9d). 변경은 이미 저장되어 있다. 커널의 planning 은 작업 스레드가 다시 읽은
     * 뒤에 바뀐다. 그 전에 답하면 명령 바로 뒤의 `planning` 조회가 낡은 revision 을 답한다. 커널은 멈추지 않고 다른
     * 입력을 처리한다. 읽기가 실패하거나 늦으면 마감에 답한다.
     */
    fn hold_stored_answer(
        &mut self,
        reply: Sender<KernelCommandOutcome>,
        outcome: KernelCommandOutcome,
        planning_revision: i64,
    ) {
        self.held_stored_answers.push(HeldStoredAnswer {
            reply,
            outcome,
            planning_revision,
            deadline: (self.clock)() + STORED_COMMAND_REFRESH_WAIT,
        });
        self.send_due_stored_answers((self.clock)());
    }

    /// 커널의 planning 이 그 변경에 닿았거나 마감이 지난 답을 보낸다.
    fn send_due_stored_answers(&mut self, now: Instant) {
        let read_revision = self.planning.planning_revision;
        let (due, held): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_stored_answers)
            .into_iter()
            .partition(|held| {
                read_revision.is_some_and(|revision| revision >= held.planning_revision)
                    || held.deadline <= now
            });
        self.held_stored_answers = held;
        for held in due {
            let _ = held.reply.send(held.outcome);
        }
    }

    /// core 이벤트와 병렬 제어부 이벤트를 모든 클라이언트에 나눈다. 원격 클라이언트는 보는 자리가 없고 thread 를
    /// 지정하므로(§3.2) 이벤트는 thread id 를 담고 모두에게 간다. 클라이언트별 대상은 K6 의 클라이언트별 보기와 함께 정한다.
    fn publish(&mut self, outcome: NativeClientDispatchOutcome) {
        self.publish_at(outcome, (self.clock)());
    }

    fn publish_at(&mut self, outcome: NativeClientDispatchOutcome, now: Instant) {
        let (core, parallel_events) = match outcome {
            NativeClientDispatchOutcome::Core(core) => (Some(core), Vec::new()),
            NativeClientDispatchOutcome::Parallel(parallel) => (None, parallel.presentation_events),
            NativeClientDispatchOutcome::Combined { core, parallel } => {
                (Some(core), parallel.presentation_events)
            }
        };
        if let Some(core) = core {
            for event in core.events {
                if let AppEvent::ThreadActivityChanged(activity) = &event {
                    self.thread_activity = activity.clone();
                }
                self.stored_plan.observe(&event);
                self.broadcast(KernelHostEvent::Core(Box::new(event)));
            }
            if core.snapshot.planning_parallel.planning_runtime != self.planning {
                self.planning = core.snapshot.planning_parallel.planning_runtime.clone();
                self.broadcast(KernelHostEvent::Planning(self.planning.clone()));
            }
            self.answer_held_attention();
        }
        self.broadcast_published_records();
        if let Some(state) = self.runtime.take_issue_collection_update(now) {
            self.broadcast(KernelHostEvent::Issues(Box::new(state)));
        }
        if parallel_events.is_empty() {
            return;
        }
        let before = self.parallel.clone();
        let workspace = self.runtime.execution_workspace().map(str::to_string);
        let mut planning_refresh = false;
        for event in &parallel_events {
            self.parallel.apply(workspace.as_deref(), event);
            // The event has no payload. The control plane owns the list of unsettled cleanups.
            if matches!(
                event,
                ParallelModeControlPlanePresentationEvent::GlobalRuntimeNoticesChanged
            ) {
                self.parallel
                    .show_cleanup(self.runtime.unsettled_parallel_cleanup());
            }
            planning_refresh |= self.is_planning_refresh_request(event);
        }
        self.settle_parallel_state(before);
        if planning_refresh {
            self.refresh_planning();
        }
    }

    fn broadcast_published_records(&mut self) {
        for record in self.runtime.take_published_kernel_records() {
            // 알림도 최신 재조회가 아니라 기록과 같은 확정 commit에서 만든다.
            let decision = match &record.event {
                crate::domain::kernel_event::KernelEvent::IssueDecisionRequested {
                    decision,
                    revision,
                } => Some((decision, *revision, None)),
                crate::domain::kernel_event::KernelEvent::IssueDecisionResolved {
                    decision,
                    revision,
                    reason,
                } => Some((decision, *revision, *reason)),
                _ => None,
            };
            if let Some((decision, revision, reason)) = decision {
                self.broadcast(KernelHostEvent::IssueDecision {
                    decision: Box::new(decision.clone()),
                    revision,
                    reason,
                });
            }
            self.broadcast(KernelHostEvent::Recorded(Box::new(record)));
        }
    }

    /// 병렬 제어부가 그 작업 공간의 planning 투영을 다시 읽으라고 알렸다. TUI 는 화면을 위해 이것을 따른다. 커널은
    /// 보는 클라이언트가 있을 때만 따른다. 새로 읽은 값이 필요한 클라이언트는 `refresh_planning` 을 보낸다.
    fn is_planning_refresh_request(
        &self,
        event: &ParallelModeControlPlanePresentationEvent,
    ) -> bool {
        matches!(
            event,
            ParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
                workspace_directory,
            } if !self.clients.is_empty()
                && self.runtime.execution_workspace()
                    == Some(workspace_directory.as_str())
        )
    }

    /// 읽지 않은 계획은 빈 계획과 같아 보인다. 읽는 동안은 답을 미루고, 읽지 못했으면 실패로 답한다.
    fn answer_held_attention(&mut self) {
        let has_plan = self.runtime.execution_workspace().is_some();
        if has_plan && matches!(self.stored_plan, StoredPlanRead::Reading(_)) {
            return;
        }
        for reply in std::mem::take(&mut self.held_attention) {
            let sources = if has_plan && self.stored_plan == StoredPlanRead::Unread {
                Err("the stored plan could not be read".to_string())
            } else {
                self.runtime
                    .live_attention_sources()
                    .map_err(|_| "issue decision local state could not be read".to_string())
            };
            let _ = reply.send(sources);
        }
    }

    fn refresh_planning(&mut self) {
        let Some(workspace_directory) = self.runtime.execution_workspace().map(str::to_string)
        else {
            return;
        };
        let command = AppCommand::RefreshPlanningRuntime {
            workspace_directory,
        };
        let outcome = self
            .runtime
            .dispatch_client_event(NativeClientEvent::core(CoreInput::Command(command)));
        self.publish(outcome);
    }

    /// 병렬 모드는 병렬 제어부 이벤트 없이도 바뀐다 (예: 명령, 작업 완료). 주기마다 보고 바뀌었으면 알린다.
    fn sync_parallel_mode(&mut self) {
        let before = self.parallel.clone();
        self.settle_parallel_state(before);
    }

    /*
     * 병렬 모드 값을 맞추고, 상태가 바뀌었으면 보낸다. 모드가 꺼지면 epoch 가 닫혀 감독 스냅샷이 더 새로 고쳐지지
     * 않는다. 그래서 이전 스냅샷(멈춘 에이전트, 병합 큐)을 버리고, 보는 클라이언트가 있으면 다시 점검한다.
     */
    fn settle_parallel_state(&mut self, before: ParallelHostView) {
        self.parallel.enabled = self.runtime.parallel_mode_enabled();
        let turned_off = before.enabled && !self.parallel.enabled;
        if turned_off {
            self.parallel.supervisor = None;
        }
        if self.parallel != before {
            self.broadcast(KernelHostEvent::Parallel(Box::new(self.parallel.clone())));
        }
        if turned_off && !self.clients.is_empty() {
            self.inspect_supervisor(true);
        }
    }

    fn broadcast(&mut self, event: KernelHostEvent) {
        self.retain_clients(|client| deliver(client, event.clone()));
    }

    fn retain_clients(&mut self, mut retain: impl FnMut(&mut ClientSink) -> bool) {
        let mut last_removed = None;
        self.clients.retain(|_, client| {
            let retained = retain(client);
            if !retained {
                last_removed = Some(client.transient);
            }
            retained
        });
        if self.clients.is_empty()
            && let Some(transient) = last_removed
        {
            self.idle
                .0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .transient = transient;
        }
        self.stop_supervisor_view_without_clients();
    }

    fn remove_client(&mut self, client_id: KernelClientId) {
        if let Some(client) = self.clients.remove(&client_id)
            && self.clients.is_empty()
        {
            self.idle
                .0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .transient = client.transient;
        }
        self.stop_supervisor_view_without_clients();
    }

    /*
     * 보는 클라이언트가 생겼다 (K3-6). 병렬 모드의 epoch 가 열려 있으면 tick 이 감독 스냅샷을 주기적으로 새로 고친다.
     * epoch 가 없으면(병렬 모드를 켜지 않았다) 새로 고침이 돌지 않으므로, TUI 가 병렬 화면을 열 때처럼 pool 을 바꾸지
     * 않는 점검을 한 번 한다.
     */
    fn start_supervisor_view(&mut self) {
        self.set_supervisor_view(true);
        self.inspect_supervisor(false);
    }

    /// pool 을 바꾸지 않는 감독 점검을 한다. `force` 가 아니면 최근 점검이 있을 때 건너뛴다.
    fn inspect_supervisor(&mut self, force: bool) {
        let now = (self.clock)();
        let recent = self
            .last_supervisor_inspection
            .is_some_and(|last| now.saturating_duration_since(last) < SUPERVISOR_INSPECTION_REUSE);
        if recent && !force {
            return;
        }
        let Some(workspace_directory) = self.runtime.execution_workspace().map(str::to_string)
        else {
            return;
        };
        self.last_supervisor_inspection = Some(now);
        let inspect = ParallelModeControlPlaneCommand::InspectSupervisor {
            workspace_directory,
            reconcile_pool: false,
            show_status: false,
        };
        let outcome = self
            .runtime
            .dispatch_client_event(NativeClientEvent::ParallelCommand(inspect));
        self.publish(outcome);
    }

    /// 보는 클라이언트가 없으면 감독 스냅샷 새로 고침을 멈춘다. 화면이 없을 때의 조립 값과 같다.
    fn stop_supervisor_view_without_clients(&mut self) {
        if self.clients.is_empty() {
            self.set_supervisor_view(false);
        }
    }

    /// 병렬 보기의 감독 화면 값을 바꾼다. 작업 공간은 그대로 두고, 바뀔 때만 병렬 보기 이벤트를 넣는다.
    fn set_supervisor_view(&mut self, active: bool) {
        if self.supervisor_view_active == active {
            return;
        }
        if self.runtime.execution_workspace().is_none() {
            return;
        }
        self.supervisor_view_active = active;
        self.runtime.set_supervisor_subscription(active);
    }

    /// 이벤트를 버린 클라이언트에 `Resync` 를 보낸다. 새 이벤트가 없어도 다음 주기에 알린다.
    fn flush_pending_resyncs(&mut self) {
        self.retain_clients(flush_resync);
    }
}

/// 이벤트 하나를 보낸다. 받는 쪽이 사라졌으면 `false` 이다.
/// dispatch 결과의 core 이벤트이다. 병렬 제어부 이벤트는 명령 응답에 넣지 않는다.
fn core_events(outcome: &NativeClientDispatchOutcome) -> &[AppEvent] {
    match outcome {
        NativeClientDispatchOutcome::Core(core)
        | NativeClientDispatchOutcome::Combined { core, .. } => &core.events,
        NativeClientDispatchOutcome::Parallel(_) => &[],
    }
}

fn deliver(client: &mut ClientSink, event: KernelHostEvent) -> bool {
    if !flush_resync(client) {
        return false;
    }
    if client.resync_pending {
        return true;
    }
    match client.events.try_send(event) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            client.resync_pending = true;
            true
        }
        Err(TrySendError::Disconnected(_)) => false,
    }
}

/// 밀린 `Resync` 를 보낸다. 아직 자리가 없으면 다음에 다시 보낸다. 받는 쪽이 사라졌으면 `false` 이다.
fn flush_resync(client: &mut ClientSink) -> bool {
    if !client.resync_pending {
        return true;
    }
    match client.events.try_send(KernelHostEvent::Resync) {
        Ok(()) => {
            client.resync_pending = false;
            true
        }
        Err(TrySendError::Full(_)) => true,
        Err(TrySendError::Disconnected(_)) => false,
    }
}

#[cfg(test)]
mod simulation;
#[cfg(test)]
mod supervisor_view_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::app::{CoreEffectCompletion, PlanningRuntimeRefreshSnapshot, TurnStreamEvent};
    use crate::core::native_client_port::{NativeParallelDispatchOutcome, ParallelViewState};
    use crate::domain::conversation_runtime_envelope::{
        ConversationRuntimeConfigurationRequest, ConversationRuntimeEnvelope,
    };
    use crate::domain::planning::RuntimeProjection;
    use crate::domain::planning::TurnSnapshotCapture;
    use crate::domain::turn_terminal::{
        ConversationTurnApplicationDelivery, ConversationTurnTerminalReceipt,
    };
    use crate::kernel::native_client_runtime::tests::{
        post_turn_correlation, post_turn_execution, recording_runtime_for_test,
    };

    const EVENT_TIMEOUT: Duration = Duration::from_secs(10);

    fn wait_for(
        client: &KernelClientHandle,
        mut matches: impl FnMut(&KernelHostEvent) -> bool,
    ) -> bool {
        let deadline = Instant::now() + EVENT_TIMEOUT;
        while Instant::now() < deadline {
            if client
                .recv_event_timeout(Duration::from_millis(100))
                .is_some_and(|event| matches(&event))
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_kernel_reads_its_stored_plan_without_a_command() {
        // 현황판은 붙기만 하고 `refresh_planning` 을 보내지 않는다. 읽지 않은 계획은 "할 일 없음" 으로 보였다.
        struct SentEffects(Sender<crate::core::app::CoreEffect>);
        impl crate::core::runtime::CoreEffectExecutor for SentEffects {
            fn run_effect(&self, effect: crate::core::app::CoreEffect) -> Option<CoreInput> {
                let _ = self.0.send(effect);
                None
            }
        }
        let planning = crate::test_utils::kernel_services::test_planning_services(Arc::new(
            crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter::new(),
        ));
        let parallel =
            crate::test_utils::kernel_services::test_parallel_mode_control_plane_composition(
                planning,
            );
        let (sender, effects) = mpsc::channel();
        let (mut runtime, core_inputs) = NativeClientRuntime::new_with_effect_executor_for_test(
            parallel,
            Box::new(SentEffects(sender)),
        );
        runtime.bind_repository_workspace("/repo").unwrap();
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        let started_read = || match effects.recv_timeout(EVENT_TIMEOUT) {
            Ok(crate::core::app::CoreEffect::LoadPlanningRuntime { correlation }) => correlation,
            other => panic!("expected a plan read, got {other:?}"),
        };
        let end_read = |correlation, result| {
            let completion = CoreEffectCompletion::PlanningRuntimeLoaded {
                correlation,
                result,
            };
            core_inputs
                .send(CoreInput::EffectCompleted(completion))
                .expect("the kernel should take the plan");
        };
        let ask = || {
            let reader = host.reader();
            std::thread::spawn(move || {
                let answer = reader.attention_view(EVENT_TIMEOUT);
                answer.err().map(|error| error.to_string())
            })
        };
        let unread = Some("the stored plan could not be read".to_string());

        let first = started_read();
        assert_eq!(first.workspace_directory, "/repo");
        // 읽지 못한 계획을 빈 계획으로 답하지 않는다. 다음 질문은 다시 읽고 그 끝을 기다린다.
        let client = host.attach().expect("attach");
        end_read(first, Err("locked".to_string()));
        assert!(wait_for(&client, |event| matches!(
            event,
            KernelHostEvent::Core(core) if matches!(**core, AppEvent::PlanningRuntimeRefreshed { .. })
        )));
        let asked = ask();
        end_read(started_read(), Err("locked".to_string()));
        assert_eq!(asked.join().unwrap(), unread);

        let asked = ask();
        end_read(
            started_read(),
            Ok(Box::new(PlanningRuntimeRefreshSnapshot::new(
                RuntimeProjection::invalid("stored plan"),
            ))),
        );
        // 이 시험의 커널에는 이슈 저장소가 없다. 계획을 읽은 뒤의 답은 그 사실이다.
        let read = Some("issue decision local state could not be read".to_string());
        assert_eq!(asked.join().unwrap(), read);
        assert_eq!(ask().join().unwrap(), read);
        assert!(
            effects.try_recv().is_err(),
            "a plan that was read is not read again"
        );
    }

    #[test]
    fn a_client_drives_the_kernel_through_the_host_thread() {
        let (mut runtime, turns) = recording_runtime_for_test();
        let turn = runtime.begin_test_turn_submission();
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        let client = host.attach().expect("a client should attach");
        assert_eq!(client.client_id(), 1);

        assert!(
            client
                .send_command(AppCommand::SetAutoFollowMaxTurns { value: 2 })
                .is_some()
        );
        assert_eq!(
            client
                .query()
                .expect("the host should answer queries")
                .snapshot
                .conversation_runtime
                .auto_follow
                .max_auto_turns,
            2
        );

        let mut inputs = Vec::new();
        for event in [
            TurnStreamEvent::ThreadPrepared {
                thread_id: "thread-1".to_string(),
                title: "Hosted loop".to_string(),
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
            inputs.push(CoreInput::ConversationStreamUpdated {
                correlation: turn,
                event,
            });
        }
        // The host starts the evaluation while it handles the terminal. The test completion is in
        // the same batch, so it lands before the real worker's completion can.
        let correlation = post_turn_correlation(1);
        inputs.push(CoreInput::EffectCompleted(
            CoreEffectCompletion::PostTurnEvaluationCompleted {
                correlation: correlation.clone(),
                execution: Box::new(post_turn_execution(&correlation)),
            },
        ));
        client.send_inputs_for_test(inputs);
        assert!(
            wait_for(&client, |event| matches!(
                event,
                KernelHostEvent::Core(core) if matches!(**core, AppEvent::PostTurnEvaluationStarted(_))
            )),
            "the host should start the evaluation by itself"
        );
        assert!(
            wait_for(&client, |event| matches!(
                event,
                KernelHostEvent::Core(core) if matches!(
                    **core,
                    AppEvent::AutoFollowTurnSubmissionResolved { admitted: true, .. }
                )
            )),
            "the client should learn that the follow-up turn was submitted"
        );
        let deadline = Instant::now() + EVENT_TIMEOUT;
        while turns.lock().expect("recorded turns should lock").is_empty() {
            assert!(Instant::now() < deadline, "the follow-up turn should run");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            turns.lock().expect("recorded turns should lock").as_slice(),
            [("thread-1".to_string(), "continue".to_string())]
        );
    }

    #[test]
    fn a_client_submits_a_prompt_to_a_thread_the_tui_does_not_show() {
        // plan 18 K3-3b: core prepares the prompt and submits the turn to the addressed thread.
        let (runtime, turns) = recording_runtime_for_test();
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        let client = host.attach().expect("a client should attach");
        // 파일 아래 경로라서 실제 worker(준비, 병렬 pool 잠금)는 아무것도 만들지 못한다. 시험은 준비 결과를 직접
        // 넣는다.
        let workspace = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml/workspace");

        assert!(
            client
                .send_command(AppCommand::LoadSessionCatalog(
                    crate::core::app::SessionCatalogLoadIntent::ensure_loaded(10, workspace),
                ))
                .is_some()
        );
        assert!(
            wait_for(&client, |event| matches!(
                event,
                KernelHostEvent::Core(core) if matches!(
                    &**core,
                    AppEvent::SessionCatalogChanged(crate::core::app::SessionCatalogSnapshot::Ready(_))
                )
            )),
            "the kernel should list thread-2"
        );

        // 한 묶음이라 실제 준비 worker 의 결과보다 먼저 들어간다.
        client.send_inputs_for_test(vec![
            CoreInput::Command(AppCommand::SubmitThreadPrompt(Box::new(
                crate::core::app::ThreadPromptSubmission {
                    turn_overrides: None,
                    workspace_directory: workspace.to_string(),
                    thread_id: "thread-2".to_string(),
                    prompt: "fix the test".to_string(),
                    op_id: None,
                },
            ))),
            CoreInput::EffectCompleted(CoreEffectCompletion::ManualPromptPrepared(Box::new(
                crate::domain::planning::ManualPromptOutcome::PromptReady {
                    correlation: crate::domain::planning::ManualPromptCorrelation {
                        request_id: 1,
                        generation: 1,
                        workspace_directory: workspace.to_string(),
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
            ))),
        ]);
        assert!(
            wait_for(&client, |event| matches!(
                event,
                KernelHostEvent::Core(core) if matches!(
                    &**core,
                    AppEvent::ThreadPromptSubmitted {
                        thread_id,
                        outcome: crate::core::app::ThreadPromptOutcome::Submitted {
                            admission: crate::core::app::TurnSubmissionAdmission::Accepted { .. },
                            ..
                        },
                    } if thread_id == "thread-2"
                )
            )),
            "the client should learn that the turn was submitted"
        );
        let deadline = Instant::now() + EVENT_TIMEOUT;
        while turns.lock().expect("recorded turns should lock").is_empty() {
            assert!(Instant::now() < deadline, "the turn should run");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            turns.lock().expect("recorded turns should lock").as_slice(),
            [("thread-2".to_string(), "planned prompt".to_string())]
        );
        assert!(
            client
                .query()
                .expect("the host should answer queries")
                .snapshot
                .conversation_runtime
                .active_turn
                .is_none(),
            "the shown slot did not move"
        );
    }

    #[test]
    fn an_idle_kernel_sleeps_until_an_input_even_with_a_watching_client() {
        // plan 19 Q3-4: without a deadline the host waits the idle (safety) time, not a 250 ms period.
        let (mut host, _events) = host_loop_with_client();
        let now = Instant::now();
        assert_eq!(host.next_wait(now), HOST_IDLE_WAIT);

        // A watching client alone sets no deadline: without an open epoch a refresh would be dropped.
        host.set_supervisor_view(true);
        assert_eq!(host.next_wait(now), HOST_IDLE_WAIT);

        host.clients
            .get_mut(&1)
            .expect("the test client is attached")
            .resync_pending = true;
        assert_eq!(
            host.next_wait(now),
            HOST_RESYNC_RETRY_WAIT,
            "a client that missed events gets its Resync soon"
        );
    }

    #[test]
    fn the_cycle_reads_the_clock_after_the_wait() {
        // plan 19 Q3-4: the wait can be long. A clock read before the wait would give core a stale time.
        let (mut host, _events) = host_loop_with_client();
        let wait = Duration::from_millis(40);
        let started = Instant::now();
        let read_at = std::sync::Arc::new(std::sync::OnceLock::new());
        let first_read = read_at.clone();
        host.clock = Box::new(move || {
            let now = Instant::now();
            first_read.get_or_init(|| now);
            now
        });
        host.run_cycle_with_clock(wait);
        let read_at = read_at.get().expect("the cycle reads the clock");
        assert!(
            read_at.duration_since(started) >= wait,
            "the clock was read {:?} after the cycle started; the wait is {wait:?}",
            read_at.duration_since(started)
        );
    }

    #[test]
    fn a_busy_client_inbox_lets_an_internal_input_run_before_the_backlog_drains() {
        // #2298: the host drained the whole client inbox before each core cycle.
        struct IgnoredEffects;
        impl crate::core::runtime::CoreEffectExecutor for IgnoredEffects {
            fn run_effect(&self, _effect: crate::core::app::CoreEffect) -> Option<CoreInput> {
                None
            }
        }
        let planning = crate::test_utils::kernel_services::test_planning_services(Arc::new(
            crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter::new(),
        ));
        let parallel =
            crate::test_utils::kernel_services::test_parallel_mode_control_plane_composition(
                planning,
            );
        let (runtime, core_inputs) = NativeClientRuntime::new_with_effect_executor_for_test(
            parallel,
            Box::new(IgnoredEffects),
        );
        let (inbox, inputs) = mpsc::channel();
        let mut host = KernelHostLoop::new(runtime, inputs, KernelIdleClock::default());
        let max_auto_turns = |host: &KernelHostLoop| {
            host.runtime
                .snapshot()
                .conversation_runtime
                .auto_follow
                .max_auto_turns
        };

        // An internal completion waits in the core mailbox behind more client inputs than one budget.
        core_inputs
            .send(CoreInput::Command(AppCommand::SetAutoFollowMaxTurns {
                value: 7,
            }))
            .expect("the runtime keeps the core mailbox");
        for _ in 0..HOST_MAX_INPUTS_PER_CYCLE + 5 {
            inbox
                .send(KernelHostInput::Inputs(vec![CoreInput::Command(
                    AppCommand::SetAutoFollowMaxTurns { value: 1 },
                )]))
                .expect("the host keeps the inbox");
        }

        let now = Instant::now();
        assert!(host.handle_pending_inputs());
        assert_eq!(
            host.next_wait(now),
            Duration::ZERO,
            "client inputs are left"
        );
        host.run_cycle(now, host.next_wait(now));
        assert_eq!(
            max_auto_turns(&host),
            7,
            "the internal input ran before the client backlog drained"
        );

        assert!(host.handle_pending_inputs());
        assert_eq!(
            max_auto_turns(&host),
            1,
            "the rest of the client inputs ran after the internal input"
        );
        assert!(!host.client_inputs_left, "the client inbox is empty");
    }

    #[test]
    fn client_commands_wake_the_kernel_instead_of_waiting_for_the_cycle() {
        // plan 19 Q2-4: before the wake, each command waited for the rest of the host wait.
        let (runtime, _turns) = recording_runtime_for_test();
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        let client = host.attach().expect("a client should attach");
        const COMMANDS: u32 = 10;
        let started = Instant::now();
        for _ in 0..COMMANDS {
            assert!(client.send_command(AppCommand::Noop).is_some());
        }
        let elapsed = started.elapsed();
        // 깨우지 않으면 명령마다 남은 대기(마감이 없으면 HOST_IDLE_WAIT)를 기다린다.
        assert!(
            elapsed < Duration::from_secs(1),
            "{COMMANDS} commands took {elapsed:?}; the idle wait is {HOST_IDLE_WAIT:?}"
        );
    }

    /// 기록 조회를 돌려주는 가짜 기록이다. 사건 `i` 의 sequence 는 `i + 1` 이다.
    struct PagedLog(Vec<crate::domain::kernel_event::KernelEvent>);

    /// 마지막 sequence 가 41 인 기록이다. 쓰기는 버린다.
    struct ResumedLog;

    impl crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort for ResumedLog {
        fn append_kernel_events(
            &self,
            _workspace_dir: &str,
            _records: &[RecordedKernelEvent],
        ) -> anyhow::Result<()> {
            Ok(())
        }

        fn load_kernel_events(
            &self,
            _workspace_dir: &str,
            _kinds: &[&str],
        ) -> anyhow::Result<Vec<crate::domain::kernel_event::KernelEvent>> {
            Ok(Vec::new())
        }

        fn last_kernel_event_sequence(&self, _workspace_dir: &str) -> anyhow::Result<i64> {
            Ok(41)
        }
    }

    #[test]
    fn a_client_receives_each_record_with_the_sequence_after_the_log() {
        // plan 19 Q3-3b: the kernel numbers records after the stored log and sends them live.
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(Arc::new(ResumedLog), "/workspace");
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        let client = host.attach().expect("a client should attach");
        assert!(
            client
                .send_command(AppCommand::SubmitThreadPrompt(Box::new(
                    crate::core::app::ThreadPromptSubmission {
                        turn_overrides: None,
                        workspace_directory: "/workspace".to_string(),
                        thread_id: "thread-9".to_string(),
                        prompt: "hello".to_string(),
                        op_id: None,
                    },
                )))
                .is_some()
        );
        let mut recorded = None;
        assert!(
            wait_for(&client, |event| match event {
                KernelHostEvent::Recorded(record) => {
                    recorded = Some(record.as_ref().clone());
                    true
                }
                _ => false,
            }),
            "the refusal should be sent as a record"
        );
        let record = recorded.expect("a record arrived");
        assert_eq!(record.sequence, 42);
        assert_eq!(
            record.event,
            crate::domain::kernel_event::KernelEvent::ThreadPromptRejected {
                thread_id: "thread-9".to_string(),
                reason: crate::domain::kernel_event::ReasonCode::UnknownThread,
            }
        );
    }

    impl crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort for PagedLog {
        fn append_kernel_events(
            &self,
            _workspace_dir: &str,
            _records: &[RecordedKernelEvent],
        ) -> anyhow::Result<()> {
            Ok(())
        }

        fn load_kernel_events(
            &self,
            _workspace_dir: &str,
            _kinds: &[&str],
        ) -> anyhow::Result<Vec<crate::domain::kernel_event::KernelEvent>> {
            Ok(Vec::new())
        }

        fn load_kernel_events_after(
            &self,
            _workspace_dir: &str,
            after: i64,
            limit: usize,
        ) -> anyhow::Result<KernelEventPage> {
            let records = self
                .0
                .iter()
                .enumerate()
                .map(
                    |(index, event)| crate::domain::kernel_event::RecordedKernelEvent {
                        sequence: index as i64 + 1,
                        recorded_at: "now".to_string(),
                        event: event.clone(),
                    },
                )
                .filter(|record| record.sequence > after)
                .take(limit)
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
    fn a_resent_command_runs_once_and_gets_the_first_receipt() {
        // plan 19 Q3-6: the host records the command before it runs it and tells resends apart by the key.
        use crate::domain::conversation::ConversationTurnSteerRequest;
        use crate::domain::kernel_event::{
            KernelCommandDescriptor, KernelEvent, OperationReceipt, ReasonCode,
        };
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(Arc::new(PagedLog(Vec::new())), "/workspace");
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        let client = host.attach().expect("a client should attach");
        let commands = client.commands();
        let steer = || {
            AppCommand::SteerTurn(ConversationTurnSteerRequest {
                thread_id: "thread-9".to_string(),
                expected_turn_id: "turn-1".to_string(),
                prompt: "go on".to_string(),
            })
        };
        let described = |fingerprint: &str| {
            Some(KernelCommandDescriptor {
                command: crate::domain::kernel_spec::KernelCommandKind::SteerTurn,
                thread_id: "thread-9".to_string(),
                fingerprint: fingerprint.to_string(),
                idempotency_key: Some("key-1".to_string()),
                caller: None,
                confirmed: false,
            })
        };
        let send = |fingerprint: &str| {
            commands
                .send_described_command(
                    KernelClientCommand::Core(steer()),
                    described(fingerprint),
                    TEST_REPLY_TIMEOUT,
                )
                .expect("the host should answer")
        };
        let rejected = Some(ReasonCode::NoMatchingTurn);

        let KernelCommandOutcome::Handled {
            events, operation, ..
        } = send("fp-1")
        else {
            panic!("the first command should run");
        };
        assert_eq!(
            operation,
            Some(OperationReceipt {
                op_id: 1,
                rejection: rejected,
                replayed: false,
            })
        );
        assert!(
            events
                .iter()
                .any(|event| event.command_rejection().is_some())
        );
        assert_eq!(
            send("fp-1"),
            KernelCommandOutcome::Replayed(OperationReceipt {
                op_id: 1,
                rejection: rejected,
                replayed: true,
            })
        );
        assert_eq!(send("fp-2"), KernelCommandOutcome::KeyReused);

        // 처음 명령만 기록에 남는다: 받음, 거절. 재전송과 키 충돌은 기록하지 않는다.
        let mut kinds = Vec::new();
        while let Some(event) = client.recv_event_timeout(Duration::from_millis(200)) {
            if let KernelHostEvent::Recorded(record) = event {
                kinds.push((record.sequence, record.event.kind()));
                if let KernelEvent::CommandReceived { op_id, .. } = &record.event {
                    assert_eq!(*op_id, record.sequence);
                }
            }
        }
        assert_eq!(kinds, [(1, "command_received"), (2, "command_rejected")]);
    }

    #[test]
    fn a_client_reads_the_kernel_history_page_by_page() {
        // plan 19 Q3-3: the host thread reads the attached log for a client's history query.
        let started = |turn_id: &str| crate::domain::kernel_event::KernelEvent::TurnStarted {
            thread_id: "thread-1".to_string(),
            turn_id: turn_id.to_string(),
            op_id: None,
        };
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(
            Arc::new(PagedLog(vec![
                started("turn-1"),
                started("turn-2"),
                started("turn-3"),
            ])),
            "/workspace",
        );
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        let client = host.attach().expect("a client should attach");
        let commands = client.commands();

        let first = commands
            .history(0, 2, TEST_REPLY_TIMEOUT)
            .expect("the host should answer")
            .expect("the log should read");
        assert_eq!(
            first
                .records
                .iter()
                .map(|record| record.event.clone())
                .collect::<Vec<_>>(),
            [started("turn-1"), started("turn-2")]
        );
        let rest = commands
            .history(first.next_after, 2, TEST_REPLY_TIMEOUT)
            .expect("the host should answer")
            .expect("the log should read");
        assert_eq!(
            rest.records
                .iter()
                .map(|record| record.event.clone())
                .collect::<Vec<_>>(),
            [started("turn-3")]
        );
        assert_eq!(rest.next_after, 3);
    }

    #[test]
    fn a_slow_client_gets_resync_instead_of_blocking_the_kernel() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut client = ClientSink {
            events: sender,
            resync_pending: false,
            transient: false,
        };
        let event = KernelHostEvent::Core(Box::new(AppEvent::ThreadActivityChanged(Vec::new())));
        assert!(deliver(&mut client, event.clone()));
        assert!(
            deliver(&mut client, event.clone()),
            "a full queue drops, not blocks"
        );
        assert!(client.resync_pending);
        assert!(matches!(receiver.try_recv(), Ok(KernelHostEvent::Core(_))));
        assert!(deliver(&mut client, event.clone()));
        assert!(
            matches!(receiver.try_recv(), Ok(KernelHostEvent::Resync)),
            "the client learns it missed events before new ones"
        );
        drop(receiver);
        assert!(!deliver(&mut client, event), "a gone client is dropped");
    }

    /// 병렬 보기가 `/repo` 인 호스트 고리와, 직접 넣은 클라이언트 하나의 수신자이다.
    fn host_loop_with_client() -> (KernelHostLoop, Receiver<KernelHostEvent>) {
        let (mut runtime, _turns) = recording_runtime_for_test();
        let _ = runtime.dispatch_client_event(NativeClientEvent::ParallelViewChanged(
            ParallelViewState {
                workspace_directory: "/repo".to_string(),
                supervisor_view_active: false,
            },
        ));
        let (_inbox, inputs) = mpsc::channel();
        let mut host = KernelHostLoop::new(runtime, inputs, KernelIdleClock::default());
        let (sender, receiver) = mpsc::sync_channel(4);
        host.clients.insert(
            1,
            ClientSink {
                events: sender,
                resync_pending: false,
                transient: false,
            },
        );
        (host, receiver)
    }

    #[test]
    fn explicit_parallel_command_accepts_then_reports_readiness_failure_without_replaying() {
        use crate::domain::kernel_event::OperationReceipt;
        use crate::kernel_protocol::{CommandRequest, KernelCommand, KernelCommandInput};

        // Real readiness rejects this missing repository. No test hook forces the mode on/off.
        let workspace = crate::test_utils::platform_safe_temp_dir()
            .join(format!(
                "akra-missing-parallel-{:016x}",
                rand::random::<u64>()
            ))
            .to_string_lossy()
            .into_owned();
        assert!(!std::path::Path::new(&workspace).exists());
        let (mut runtime, turns) = recording_runtime_for_test();
        runtime.attach_kernel_event_log(Arc::new(PagedLog(Vec::new())), &workspace);
        let _ = runtime.dispatch_client_event(NativeClientEvent::ParallelViewChanged(
            ParallelViewState {
                workspace_directory: workspace.clone(),
                supervisor_view_active: false,
            },
        ));
        let (_inbox, inputs) = mpsc::channel();
        let mut host = KernelHostLoop::new(runtime, inputs, KernelIdleClock::default());
        let (sender, receiver) = mpsc::sync_channel(64);
        host.clients.insert(
            1,
            ClientSink {
                events: sender,
                resync_pending: false,
                transient: false,
            },
        );
        let request = CommandRequest {
            command: KernelCommand::EnableParallel {},
            idempotency_key: Some("explicit-enable".into()),
        };
        let descriptor = request.descriptor().unwrap().unwrap();
        let KernelCommandInput::Parallel {
            workspace_directory,
            enabled,
        } = request.command.into_input(&workspace).unwrap()
        else {
            panic!("enable must be a parallel runtime command");
        };
        let KernelCommandOutcome::Handled {
            operation: Some(receipt),
            stored: None,
            ..
        } = host.handle_command(
            KernelClientCommand::Parallel {
                workspace_directory,
                enabled,
            },
            Some(&descriptor),
        )
        else {
            panic!("the host must acknowledge the accepted enable request");
        };
        assert_eq!(receipt.rejection, None);
        assert!(!receipt.replayed);
        // The accepted receipt is not readiness success. Existing asynchronous entry decides it.
        let deadline = Instant::now() + EVENT_TIMEOUT;
        while host.runtime.parallel_mode_enabled() {
            host.run_cycle(Instant::now(), Duration::from_millis(5));
            assert!(Instant::now() < deadline, "readiness did not finish");
        }
        assert!(!host.parallel.enabled);
        assert!(
            host.parallel
                .status
                .as_deref()
                .is_some_and(|status| !status.is_empty())
        );
        assert!(
            receiver.try_iter().any(|event| matches!(
                event,
                KernelHostEvent::Parallel(view) if !view.enabled && view.status.is_some()
            )),
            "clients must receive the failed state, not just acceptance"
        );
        assert_eq!(
            host.handle_command(
                KernelClientCommand::Parallel {
                    workspace_directory: workspace.clone(),
                    enabled: true,
                },
                Some(&descriptor),
            ),
            KernelCommandOutcome::Replayed(OperationReceipt {
                replayed: true,
                ..receipt
            }),
        );
        assert!(
            !host.runtime.parallel_mode_enabled(),
            "replay must not retry entry"
        );
        let conflict = CommandRequest {
            command: KernelCommand::DisableParallel {},
            idempotency_key: Some("explicit-enable".into()),
        }
        .descriptor()
        .unwrap()
        .unwrap();
        assert_eq!(
            host.handle_command(
                KernelClientCommand::Parallel {
                    workspace_directory: workspace,
                    enabled: false,
                },
                Some(&conflict),
            ),
            KernelCommandOutcome::KeyReused,
        );
        assert!(turns.lock().unwrap().is_empty());
    }

    #[test]
    fn parallel_control_plane_events_reach_clients_as_one_state() {
        // K3-6: clients get the whole parallel state, and only when it changes.
        let (mut host, receiver) = host_loop_with_client();

        host.publish(NativeClientDispatchOutcome::Parallel(
            NativeParallelDispatchOutcome::from_events(vec![
                ParallelModeControlPlanePresentationEvent::ModeDisabled,
            ]),
        ));
        assert!(
            receiver.try_recv().is_err(),
            "a disabled mode that was already off changes nothing"
        );

        host.publish(NativeClientDispatchOutcome::Parallel(
            NativeParallelDispatchOutcome::from_events(vec![
                ParallelModeControlPlanePresentationEvent::StatusShown {
                    workspace_directory: "/repo".to_string(),
                    status_text: "pool reconciled".to_string(),
                },
            ]),
        ));
        assert!(matches!(
            receiver.try_recv(),
            Ok(KernelHostEvent::Parallel(view))
                if !view.enabled && view.status.as_deref() == Some("pool reconciled")
        ));
        assert_eq!(
            host.parallel.status.as_deref(),
            Some("pool reconciled"),
            "a query answers with the same state"
        );

        host.publish(NativeClientDispatchOutcome::Parallel(
            NativeParallelDispatchOutcome::from_events(vec![
                ParallelModeControlPlanePresentationEvent::StatusShown {
                    workspace_directory: "/other".to_string(),
                    status_text: "another workspace".to_string(),
                },
            ]),
        ));
        assert!(
            receiver.try_recv().is_err(),
            "an event of another workspace does not change the kernel state"
        );
    }

    #[test]
    fn a_failed_cleanup_of_old_parallel_work_reaches_clients() {
        let notices_changed = || {
            NativeClientDispatchOutcome::Parallel(NativeParallelDispatchOutcome::from_events(vec![
                ParallelModeControlPlanePresentationEvent::GlobalRuntimeNoticesChanged,
            ]))
        };
        let status = |receiver: &Receiver<KernelHostEvent>| match receiver.try_recv() {
            Ok(KernelHostEvent::Parallel(view)) => view.status.unwrap(),
            other => panic!("the clients should get the parallel state: {other:?}"),
        };

        let (mut host, receiver) = host_loop_with_client();
        host.runtime.record_failed_parallel_cleanup_for_test(1);
        host.runtime.record_failed_parallel_cleanup_for_test(2);
        host.publish(notices_changed());
        let oldest = status(&receiver);
        assert!(
            oldest.contains("epoch: 1") && oldest.contains("database busy"),
            "{oldest}"
        );

        let (mut host, receiver) = host_loop_with_client();
        host.publish(notices_changed());
        assert_eq!(status(&receiver), "parallel mode: dispatch cleanup settled");
    }

    fn supervisor_snapshot_for_test() -> Box<ParallelModeSupervisorSnapshot> {
        use crate::domain::parallel_mode::{
            ParallelModeAgentRosterSnapshot, ParallelModeDistributorSnapshot,
            ParallelModePoolBoardSnapshot, ParallelModeSupervisorDetailSnapshot,
            ParallelModeSupervisorState,
        };
        Box::new(ParallelModeSupervisorSnapshot::new(
            ParallelModeSupervisorState::Supervise,
            "/repo",
            ParallelModePoolBoardSnapshot::new(2, "pool", "reconciled", Vec::new()),
            ParallelModeAgentRosterSnapshot::new(Vec::new(), "no agents"),
            ParallelModeSupervisorDetailSnapshot::new(None, "no session"),
            ParallelModeDistributorSnapshot::new(Vec::new(), Vec::new(), "head", ""),
            None,
        ))
    }

    #[test]
    fn a_parallel_mode_that_turns_off_drops_the_old_board_and_inspects_again() {
        // K3-6 review: without an epoch the board stops refreshing, so the kernel must not keep showing it.
        let (mut host, receiver) = host_loop_with_client();
        host.runtime.force_parallel_mode_for_test("/repo", true);
        host.sync_parallel_mode();
        assert!(matches!(
            receiver.try_recv(),
            Ok(KernelHostEvent::Parallel(view)) if view.enabled
        ));
        host.parallel.supervisor = Some(supervisor_snapshot_for_test());
        assert_eq!(host.last_supervisor_inspection, None);

        host.runtime.force_parallel_mode_for_test("/repo", false);
        host.sync_parallel_mode();

        assert!(matches!(
            receiver.try_recv(),
            Ok(KernelHostEvent::Parallel(view)) if !view.enabled && view.supervisor.is_none()
        ));
        assert!(
            host.last_supervisor_inspection.is_some(),
            "an attached client gets a fresh board from a new inspection"
        );
    }

    #[test]
    fn the_kernel_reads_planning_again_only_for_its_workspace_while_a_client_watches() {
        let (mut host, receiver) = host_loop_with_client();
        let request = |workspace: &str| {
            NativeClientDispatchOutcome::Parallel(NativeParallelDispatchOutcome::from_events(vec![
                ParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
                    workspace_directory: workspace.to_string(),
                },
            ]))
        };

        host.publish(request("/other"));
        assert!(receiver.try_recv().is_err(), "another workspace is ignored");

        host.publish(request("/repo"));
        assert!(matches!(
            receiver.try_recv(),
            Ok(KernelHostEvent::Core(event))
                if matches!(*event, AppEvent::PlanningRuntimeRefreshStarted { .. })
        ));

        host.clients.clear();
        let refresh = ParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
            workspace_directory: "/repo".to_string(),
        };
        assert!(
            !host.is_planning_refresh_request(&refresh),
            "without clients nobody looks at the queue"
        );
    }

    #[test]
    fn a_stored_command_answers_after_the_kernel_reads_its_change() {
        // plan 18 K4-9d: a `planning` query directly after the answer must see the planning that was read again.
        use crate::application::port::inbound::stored_command_port::{
            StoredCommand, StoredCommandOutcome, StoredCommandPort, StoredCommandResult,
        };
        struct Deleted;
        impl StoredCommandPort for Deleted {
            fn execute(&self, _command: StoredCommand) -> anyhow::Result<StoredCommandOutcome> {
                Ok(StoredCommandOutcome::Done(
                    StoredCommandResult::TaskDeleted {
                        task_id: "task-1".to_string(),
                        planning_revision: 8,
                    },
                ))
            }
        }
        let (mut host, _receiver) = host_loop_with_client();
        host.runtime
            .attach_stored_commands(Arc::new(Deleted), "/repo");
        let delete = |host: &mut KernelHostLoop| {
            let (reply, answer) = mpsc::channel();
            host.handle_input(KernelHostInput::Command {
                command: KernelClientCommand::Stored(Box::new(StoredCommand::DeleteTask {
                    task_id: "task-1".to_string(),
                    expected_planning_revision: 7,
                })),
                descriptor: None,
                reply,
            });
            answer
        };

        let answer = delete(&mut host);
        assert!(
            answer.try_recv().is_err(),
            "the answer waits for the planning read"
        );
        // The kernel takes other inputs while the answer waits.
        let (reply, view) = mpsc::channel();
        host.handle_input(KernelHostInput::Query { reply });
        assert!(view.try_recv().is_ok());

        // The read of an older change does not send the answer.
        host.planning.planning_revision = Some(7);
        host.send_due_stored_answers(Instant::now());
        assert!(answer.try_recv().is_err());
        host.planning.planning_revision = Some(8);
        host.send_due_stored_answers(Instant::now());
        assert!(matches!(
            answer.try_recv(),
            Ok(KernelCommandOutcome::Handled {
                stored: Some(_),
                ..
            })
        ));

        // A read that never reaches the change: the answer goes out at its deadline.
        host.planning.planning_revision = None;
        let late = delete(&mut host);
        let now = Instant::now();
        assert_eq!(
            host.next_wait(now).max(STORED_COMMAND_REFRESH_WAIT),
            STORED_COMMAND_REFRESH_WAIT,
            "the kernel wakes at the deadline of a held answer"
        );
        host.send_due_stored_answers(now + STORED_COMMAND_REFRESH_WAIT);
        assert!(late.try_recv().is_ok());
        assert!(host.held_stored_answers.is_empty());
    }

    #[test]
    fn a_command_refused_for_a_stale_revision_waits_for_the_current_planning() {
        // plan 18 K4-9d: the caller reads `planning` after the refusal and sends the command again.
        use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
        use crate::domain::kernel_event::ReasonCode;
        let refused = |reason, planning_revision| KernelCommandOutcome::Handled {
            events: vec![AppEvent::PlanningRuntimeRefreshStarted {
                correlation: PlanningRuntimeRefreshCorrelation::new(1, "/repo"),
            }],
            operation: None,
            stored: Some(StoredCommandEnd::Finished(StoredCommandOutcome::Rejected(
                StoredCommandRejection {
                    reason,
                    message: "refused".to_string(),
                    planning_revision,
                },
            ))),
        };
        assert_eq!(
            stored_change_being_read(&refused(ReasonCode::PlanningRevisionStale, Some(9))),
            Some(9)
        );
        // A locked planning did not change. The answer does not wait.
        assert_eq!(
            stored_change_being_read(&refused(ReasonCode::PlanningLocked, None)),
            None
        );
    }

    #[test]
    fn a_changed_planning_projection_reaches_clients() {
        // K3-6: the planning queue goes out whenever the core snapshot changes it.
        let (mut host, receiver) = host_loop_with_client();
        let mut snapshot = host.runtime.snapshot();
        let core = |snapshot: &AppSnapshot| crate::core::app::CoreDispatchOutcome {
            events: Vec::new(),
            effects: Vec::new(),
            snapshot: Arc::new(snapshot.clone()),
        };

        host.publish(NativeClientDispatchOutcome::Core(core(&snapshot)));
        assert!(
            receiver.try_recv().is_err(),
            "an unchanged queue is not sent"
        );

        *snapshot.planning_parallel.planning_runtime =
            RuntimeProjection::ready("fragment".to_string(), "1 task".to_string(), None);
        host.publish(NativeClientDispatchOutcome::Core(core(&snapshot)));
        assert!(matches!(
            receiver.try_recv(),
            Ok(KernelHostEvent::Planning(projection))
                if projection.queue_summary() == Some("1 task")
        ));
    }

    #[test]
    fn a_pending_resync_goes_out_without_a_new_event() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut client = ClientSink {
            events: sender,
            resync_pending: false,
            transient: false,
        };
        let event = KernelHostEvent::Core(Box::new(AppEvent::ThreadActivityChanged(Vec::new())));
        assert!(deliver(&mut client, event.clone()));
        assert!(deliver(&mut client, event));
        assert!(client.resync_pending);

        assert!(flush_resync(&mut client), "a full queue keeps the resync");
        assert!(client.resync_pending);
        assert!(matches!(receiver.try_recv(), Ok(KernelHostEvent::Core(_))));
        assert!(flush_resync(&mut client));
        assert!(
            matches!(receiver.try_recv(), Ok(KernelHostEvent::Resync)),
            "the next host cycle tells the client even when no event follows"
        );
        assert!(!client.resync_pending);
    }

    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + EVENT_TIMEOUT;
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_kernel_is_idle_only_without_clients_and_work() {
        let (runtime, _turns) = recording_runtime_for_test();
        let host = KernelHost::start(runtime).expect("kernel host thread should start");
        assert!(
            wait_until(|| host.idle_for(Instant::now()).is_some()),
            "a kernel without clients and work becomes idle"
        );

        let client = host.attach().expect("a client should attach");
        assert_eq!(
            host.idle_for(Instant::now()),
            None,
            "an attached client clears the idle time before attach returns"
        );

        drop(client);
        assert!(
            wait_until(|| host.idle_for(Instant::now()).is_some()),
            "the kernel is idle again after the client leaves"
        );
    }

    /// 이미 한가한 시각이 정해진 호스트 고리에서 `record_idle` 을 한 번 부르고 한가한지 돌려준다.
    fn idle_after_record(runtime: NativeClientRuntime) -> bool {
        let (_inbox, inputs) = mpsc::channel();
        let idle = KernelIdleClock::default();
        idle.record(false, Instant::now());
        let host = KernelHostLoop::new(runtime, inputs, idle.clone());

        host.record_idle(Instant::now());

        idle.idle_since().is_some()
    }

    #[test]
    fn remaining_work_keeps_the_kernel_busy() {
        let (runtime, _turns) = recording_runtime_for_test();
        assert!(
            idle_after_record(runtime),
            "without clients and work the idle mark stays"
        );

        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.begin_test_turn_submission();
        assert!(!idle_after_record(runtime), "a turn is remaining work");

        let (runtime, _turns) = recording_runtime_for_test();
        runtime.force_parallel_epoch_for_test("/repo", 7);
        assert!(
            !idle_after_record(runtime),
            "an open parallel automation epoch is remaining work"
        );
    }

    #[test]
    fn transient_disconnect_does_not_mark_pending_work_idle() {
        let (mut runtime, _turns) = recording_runtime_for_test();
        runtime.begin_test_turn_submission();
        let (_sender, inputs) = mpsc::channel();
        let idle = KernelIdleClock::default();
        let mut host = KernelHostLoop::new(runtime, inputs, idle.clone());
        let (reply, answer) = mpsc::channel();
        host.handle_input(KernelHostInput::AttachTransient { reply });
        let (client_id, _events) = answer.recv().expect("attached");
        host.handle_input(KernelHostInput::Detach { client_id });
        host.record_idle(Instant::now());
        assert!(idle.0.lock().unwrap().transient);
        assert_eq!(
            idle.idle_since(),
            None,
            "pending work prevents transient unload"
        );
    }

    #[test]
    fn dropped_transient_event_receivers_keep_the_disconnect_policy() {
        for resync in [true, false] {
            let (mut host, receiver) = host_loop_with_client();
            host.clients.get_mut(&1).unwrap().transient = true;
            drop(receiver);
            if resync {
                host.clients.get_mut(&1).unwrap().resync_pending = true;
                host.flush_pending_resyncs();
            } else {
                host.broadcast(KernelHostEvent::Resync);
            }
            host.record_idle(Instant::now());
            assert!(host.idle.0.lock().unwrap().transient);
            assert!(host.idle.idle_since().is_some());
        }
    }

    #[test]
    fn stopping_the_host_closes_the_parallel_automation_epoch() {
        // K3-5: worker threads of a dropped kernel must not dispatch next to a new kernel.
        let (runtime, _turns) = recording_runtime_for_test();
        runtime.force_parallel_epoch_for_test("/repo", 7);
        let epoch_is_active = runtime.parallel_automation_probe_for_test();
        assert!(epoch_is_active("/repo", 7));
        let host = KernelHost::start(runtime).expect("kernel host thread should start");

        drop(host);

        assert!(
            !epoch_is_active("/repo", 7),
            "the host thread closes the epoch before the kernel releases its lock"
        );
    }
}
