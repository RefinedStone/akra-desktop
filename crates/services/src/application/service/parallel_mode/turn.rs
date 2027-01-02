use crate::application::port::conversation_stream::ConversationStreamEvent;
use crate::application::port::inbound::work_context_port::ContextSelectionRequest;
use crate::application::port::outbound::parallel_agent_worker_port::{
    ImplementationModelSelection, WorkerStartDeferred,
};
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelWorkerCommitOutcome;
use crate::application::service::parallel_mode::{
    ParallelModeOfficialCompletionReport, ParallelModeOrchestratorTrigger, ParallelModeService,
};
use crate::application::service::task_verification::TaskVerificationContinuation;
use crate::domain::handed_work::HANDED_WORK_MARK;
use crate::domain::parallel_mode::{ParallelModeSlotLeaseRequest, ParallelModeSlotLeaseSnapshot};
use crate::domain::planning::{ParallelTurnHandoff, PostTurnContinuationPermit};
use std::sync::Arc;

pub type ParallelTurnSlotLeaseHandoff = ParallelTurnHandoff;

pub(crate) struct ParallelWorkOrderLaunchFailure {
    pub detail: String,
    pub preserve_lease: bool,
}

fn append_work_order_instructions(
    prompt: &str,
    instructions: &[crate::application::port::outbound::planning_work_order_repository_port::PlanningWorkInstruction],
) -> String {
    let mut prompt = prompt.to_owned();
    for instruction in instructions {
        let text = format!(
            "Operator instruction [{}]:\n{}",
            instruction.command_id, instruction.message
        );
        if !prompt.contains(&text) {
            prompt.push_str("\n\n");
            prompt.push_str(&text);
        }
    }
    prompt
}

fn slot_lease_request_from_handoff(
    handoff: &ParallelTurnSlotLeaseHandoff,
) -> ParallelModeSlotLeaseRequest {
    let mut request =
        ParallelModeSlotLeaseRequest::from_task_identity(&handoff.task_id, &handoff.task_title);
    request.start_commit_sha = handoff.start_commit_sha.clone();
    request
}
#[derive(Debug, Clone, PartialEq, Eq)]
/*
이 요청 타입은 TUI가 "대화 스트림을 시작한다"는 한 가지 동작을 application 계층으로 넘길 때
필요한 입력을 담는다. 평소에는 현재 workspace와 thread_id를 그대로 사용하지만, 병렬 모드에서는
`slot_lease_handoff`가 함께 들어와 "먼저 빈 슬롯 worktree를 빌린 뒤 그 worktree에서 새 thread를
시작하라"는 의미가 된다. 그래서 이 타입은 대화 런타임과 병렬 슬롯 런타임 사이의 작은 경계
객체다.
*/
pub struct ParallelTurnStreamLaunchRequest {
    pub workspace_directory: String,
    pub thread_id: Option<String>,
    pub prompt: String,
    pub slot_lease_handoff: Option<ParallelTurnSlotLeaseHandoff>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
/*
launch outcome은 실제 스트림 실행에 사용할 요청을 다시 돌려준다. 병렬 슬롯을 빌린 경우
`request.workspace_directory`가 원래 저장소에서 슬롯 worktree로 바뀌고 `thread_id`가 `None`이
된다. 슬롯마다 별도의 Codex thread를 시작해야 주 저장소의 대화와 슬롯 대화가 섞이지 않기
때문이다.

`invalidate_supervisor_snapshot`은 TUI 캐시 무효화 신호다. lease 획득은 감독자 패널의 슬롯 상태를
바꾸므로, 상위 화면은 이 값을 보고 최신 pool/roster/detail을 다시 읽는다.
*/
pub struct ParallelTurnStreamLaunchOutcome {
    pub request: ParallelTurnStreamLaunchRequest,
    pub expected_lease: Option<ParallelModeSlotLeaseSnapshot>,
    pub launch_notice: Option<String>,
    pub invalidate_supervisor_snapshot: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
/*
스트림 이벤트 outcome은 "대화 런타임에서 관측한 이벤트가 슬롯 lease 상태를 바꾸었는가"를 알려
준다. `ThreadPrepared`는 thread id를 lease에 기록하고, `TurnStarted`는 슬롯을 running 상태로
전환한다. 이 구분이 있어야 시작 직전 실패와 실행 중 실패를 다르게 처리할 수 있다.
*/
pub struct ParallelTurnStreamEventOutcome {
    pub runtime_notice: Option<String>,
    pub invalidate_supervisor_snapshot: bool,
    pub turn_started_observed: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
/*
completion outcome은 스트림 자체가 끝났을 때 supervisor를 다시 읽어야 하는지와 사용자에게 보여 줄
runtime notice를 담는다. 이 타입은 official completion 이전의 "대화 런타임 종료"만 표현하고,
작업 결과 통합은 뒤의 official completion/distributor 경로가 이어받는다.
*/
pub struct ParallelTurnStreamCompletionOutcome {
    pub runtime_notice: Option<String>,
    pub invalidate_supervisor_snapshot: bool,
}

#[derive(Debug, Clone, Copy)]
struct ParallelTurnStreamCompletionEvidence<'a> {
    saw_turn_started: bool,
    saw_failed_before_turn_started: bool,
    saw_failed_event: bool,
    terminal_failure_observed: bool,
    terminal_failure_detail: Option<&'a str>,
    terminal_failure_persisted: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParallelTurnStreamLifecycleEventOutcome {
    pub runtime_notice: Option<String>,
    pub invalidate_supervisor_snapshot: bool,
    pub should_stop_stream_forwarding: bool,
}
#[derive(Clone)]
/*
Stream lifecycle keeps the per-turn evidence needed to reconcile a parallel slot
after the conversation stream closes. Inbound adapters forward stream events and
map outcomes to UI messages; they do not own the lease state flags.
*/
pub struct ParallelTurnStreamLifecycle {
    turn_service: ParallelModeTurnService,
    workspace_directory: String,
    expected_lease: Option<ParallelModeSlotLeaseSnapshot>,
    pub saw_turn_started: bool,
    pub saw_failed_before_turn_started: bool,
    pub saw_failed_event: bool,
    terminal_failure_detail: Option<String>,
    terminal_failure_persisted: bool,
}
impl std::fmt::Debug for ParallelTurnStreamLifecycle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ParallelTurnStreamLifecycle")
            .field("workspace_directory", &self.workspace_directory)
            .field("saw_turn_started", &self.saw_turn_started)
            .field(
                "saw_failed_before_turn_started",
                &self.saw_failed_before_turn_started,
            )
            .field("saw_failed_event", &self.saw_failed_event)
            .field("terminal_failure_detail", &self.terminal_failure_detail)
            .field(
                "terminal_failure_persisted",
                &self.terminal_failure_persisted,
            )
            .finish()
    }
}
impl ParallelTurnStreamLifecycle {
    fn new(
        turn_service: ParallelModeTurnService,
        workspace_directory: impl Into<String>,
        expected_lease: Option<ParallelModeSlotLeaseSnapshot>,
    ) -> Self {
        Self {
            turn_service,
            workspace_directory: workspace_directory.into(),
            expected_lease,
            saw_turn_started: false,
            saw_failed_before_turn_started: false,
            saw_failed_event: false,
            terminal_failure_detail: None,
            terminal_failure_persisted: false,
        }
    }

    pub fn observe_event(
        &mut self,
        event: &ConversationStreamEvent,
    ) -> ParallelTurnStreamLifecycleEventOutcome {
        let outcome = self.turn_service.sync_stream_event_inner(
            &self.workspace_directory,
            self.expected_lease.as_ref(),
            event,
        );
        self.saw_turn_started |= outcome.turn_started_observed;

        let should_stop_stream_forwarding = matches!(
            event,
            ConversationStreamEvent::TurnTerminal { .. } | ConversationStreamEvent::Failed { .. }
        );
        let terminal_failure = matches!(event, ConversationStreamEvent::Failed { .. })
            || matches!(
                event,
                ConversationStreamEvent::TurnTerminal { receipt }
                    if !receipt.is_completed_and_confirmed()
            );
        if terminal_failure {
            self.saw_failed_event = true;
            self.terminal_failure_detail = Some(stream_terminal_failure_detail(event));
            if !self.saw_turn_started {
                self.saw_failed_before_turn_started = true;
            }
        }

        let mut runtime_notice = outcome.runtime_notice;
        let mut invalidate_supervisor_snapshot = outcome.invalidate_supervisor_snapshot;
        if terminal_failure && self.saw_turn_started {
            let failure_detail = self
                .terminal_failure_detail
                .as_deref()
                .expect("terminal failure detail should accompany a terminal failure");
            let (failure_outcome, persisted) = self.turn_service.record_running_turn_failure_inner(
                &self.workspace_directory,
                self.expected_lease.as_ref(),
                failure_detail,
            );
            runtime_notice = failure_outcome.runtime_notice;
            invalidate_supervisor_snapshot |= failure_outcome.invalidate_supervisor_snapshot;
            self.terminal_failure_persisted |= persisted;
        }

        ParallelTurnStreamLifecycleEventOutcome {
            runtime_notice,
            invalidate_supervisor_snapshot,
            should_stop_stream_forwarding,
        }
    }

    pub fn finalize_after_stream_completion(
        &self,
        terminal_failure_observed: bool,
    ) -> ParallelTurnStreamCompletionOutcome {
        self.turn_service.finalize_stream_completion_inner(
            &self.workspace_directory,
            self.expected_lease.as_ref(),
            ParallelTurnStreamCompletionEvidence {
                saw_turn_started: self.saw_turn_started,
                saw_failed_before_turn_started: self.saw_failed_before_turn_started,
                saw_failed_event: self.saw_failed_event,
                terminal_failure_observed,
                terminal_failure_detail: self.terminal_failure_detail.as_deref(),
                terminal_failure_persisted: self.terminal_failure_persisted,
            },
        )
    }
}
#[derive(Clone)]
/*
이 서비스는 TUI의 conversation stream lifecycle과 `ParallelModeService`의 slot lease 상태 기계를
이어 주는 얇은 application 서비스다. 대화 런타임은 ThreadPrepared, TurnStarted, terminal failure
같은 스트림 사건을 알고 있고, 병렬 모드 서비스는 lease 파일과 planning authority 상태를 알고
있다. 이 타입은 두 세계가 서로의 세부 구현을 직접 알지 않도록 상태 전이 호출만 번역한다.
*/
pub struct ParallelModeTurnService {
    parallel_mode_service: ParallelModeService,
    automation_guard: Option<super::ParallelModeAutomationGuard>,
    pub(super) captured_action: Option<super::binding_action::CapturedTaskAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelOfficialCompletionDurableProof {
    CommitReadyRecord,
    CommitReadyAwaitingAutomation,
    DistributorQueueRecord,
}

impl ParallelOfficialCompletionDurableProof {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::CommitReadyRecord => "commit_ready_record",
            Self::CommitReadyAwaitingAutomation => "commit_ready_awaiting_automation",
            Self::DistributorQueueRecord => "distributor_queue_record",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelOfficialCompletionFinalizeFailureStage {
    CommitReadyPersistence,
    DistributorEnqueue,
}

impl ParallelOfficialCompletionFinalizeFailureStage {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::CommitReadyPersistence => "commit_ready_persistence",
            Self::DistributorEnqueue => "distributor_enqueue",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParallelOfficialCompletionFinalizeOutcome {
    Durable {
        notices: Vec<String>,
        proof: ParallelOfficialCompletionDurableProof,
        expected_lease: Box<ParallelModeSlotLeaseSnapshot>,
    },
    Failed {
        notices: Vec<String>,
        stage: ParallelOfficialCompletionFinalizeFailureStage,
    },
}

enum ParallelOfficialCompletionSuccessPreparation {
    Durable {
        notices: Vec<String>,
        proof: ParallelOfficialCompletionDurableProof,
        expected_lease: Box<ParallelModeSlotLeaseSnapshot>,
        should_run_delivery_tick: bool,
    },
    Failed {
        notices: Vec<String>,
        stage: ParallelOfficialCompletionFinalizeFailureStage,
    },
}
impl std::fmt::Debug for ParallelModeTurnService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ParallelModeTurnService")
            .finish_non_exhaustive()
    }
}
impl ParallelModeTurnService {
    pub(crate) fn validate_worker_continuation_start(
        &self,
        workspace: &str,
        claim: &crate::application::port::outbound::planning_authority_port::PlanningWorkerContinuationClaim,
    ) -> Result<(), String> {
        let resolution = super::pool::resolve_workspace_slot_lease_with_runtime(
            self.parallel_mode_service.parallel_runtime.as_ref(),
            self.parallel_mode_service.planning_authority.as_ref(),
            &claim.lease.worktree_path,
        )?
        .ok_or_else(|| "답변을 받을 작업 공간의 현재 소유권을 확인하지 못했습니다.".to_string())?;
        if !resolution.lease.same_generation_as(&claim.lease) {
            return Err("답변을 받을 작업 공간의 실행 세대가 바뀌었습니다.".into());
        }
        self.parallel_mode_service
            .planning_authority
            .validate_worker_continuation_start(workspace, claim)
            .map_err(|_| "답변 전달의 실행 경계가 바뀌어 전송을 보류했습니다.".to_string())
    }

    /// Call this only when no turn was asked for. Returns the notice for the user.
    pub(crate) fn reject_unstarted_worker_continuation(
        &self,
        workspace: &str,
        claim: &crate::application::port::outbound::planning_authority_port::PlanningWorkerContinuationClaim,
    ) -> String {
        match self
            .parallel_mode_service
            .planning_authority
            .reject_unstarted_worker_continuation(workspace, claim)
        {
            Ok(_) => "답변을 보내지 않았습니다. 작업 공간을 보존하고 답변을 다시 기다립니다.",
            Err(_) => {
                "답변을 보내지 않은 것을 저장하지 못했습니다. 전달 불명 기록과 작업 공간을 보존합니다."
            }
        }
        .into()
    }

    pub(crate) fn acknowledge_worker_continuation(
        &self,
        workspace: &str,
        claim: &crate::application::port::outbound::planning_authority_port::PlanningWorkerContinuationClaim,
        thread_id: &str,
        turn_id: &str,
    ) -> Result<(), String> {
        self.parallel_mode_service
            .planning_authority
            .acknowledge_worker_continuation(workspace, claim, thread_id, turn_id)
            .map(|_| ())
            .map_err(|_| {
                "답변 전달 확인을 저장하지 못했습니다. 자동으로 다시 보내지 않습니다.".to_string()
            })
    }

    pub(crate) fn preserve_worker_awaiting_user(
        &self,
        workspace: &str,
        expected: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<bool, String> {
        self.parallel_mode_service
            .planning_authority
            .preserve_worker_awaiting_user(workspace, expected)
            .map_err(|_| {
                "사용자 답변 대기 상태를 확인하지 못해 작업 공간을 보존했습니다.".to_string()
            })
    }

    pub fn new(parallel_mode_service: ParallelModeService) -> Self {
        Self {
            parallel_mode_service,
            automation_guard: None,
            captured_action: None,
        }
    }

    pub(crate) fn prepare_worker_evidence_incoming(
        &self,
        workspace: &str,
        expected: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<Option<std::path::PathBuf>, String> {
        self.parallel_mode_service
            .prepare_worker_evidence_incoming(workspace, expected)
    }

    pub(crate) fn for_task_action(&self, workspace: &str, task_id: &str) -> Result<Self, String> {
        let mut service = self.clone();
        if service.captured_action.is_none() {
            service.captured_action = Some(
                self.parallel_mode_service
                    .capture_task_action(workspace, task_id)
                    .map_err(|error| error.to_string())?,
            );
        }
        service
            .validate_captured_worker_action(workspace, task_id)
            .map_err(|error| error.to_string())?;
        Ok(service)
    }

    /// A manual turn still runs if capture fails; only its automatic completion is closed.
    pub fn capture_issue_completion_action(
        &self,
        expected: &ParallelModeSlotLeaseSnapshot,
    ) -> anyhow::Result<Option<crate::domain::planning::IssueBindingActionCapture>> {
        let resolution = super::pool::resolve_workspace_slot_lease_with_runtime(
            self.parallel_mode_service.parallel_runtime.as_ref(),
            self.parallel_mode_service.planning_authority.as_ref(),
            &expected.worktree_path,
        )
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("completion launch lease is unavailable"))?;
        if !resolution.lease.same_generation_as(expected)
            || resolution.lease.delivery_target != expected.delivery_target
        {
            anyhow::bail!("completion launch lease changed before capture");
        }
        // The Git root is the slot worktree. Issue references are scoped to the primary
        // authority workspace, so capture must use the same canonical root as the ledger.
        let workspace = resolution
            .context
            .canonical_repo_root
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("completion authority workspace is not UTF-8"))?;
        Ok(self
            .parallel_mode_service
            .capture_task_action(workspace, &expected.task_id)?
            .issue_capture())
    }

    pub fn for_completion_capture(
        &self,
        workspace: &str,
        expected: &ParallelModeSlotLeaseSnapshot,
        capture: Option<&crate::domain::planning::IssueBindingActionCapture>,
    ) -> anyhow::Result<Self> {
        let mut service = self.clone();
        if let Some(capture) = capture {
            service.captured_action = Some(super::binding_action::restore_issue_capture(
                self.parallel_mode_service.planning_authority.as_ref(),
                self.parallel_mode_service.issue_binding.as_ref(),
                workspace,
                &expected.task_id,
                capture,
            )?);
        }
        // Missing capture is not permission to adopt today's generation. The caller's
        // acquire_completion_action performs the ordinary/issue lineage check next.
        Ok(service)
    }

    pub(super) fn validate_captured_worker_action(
        &self,
        workspace: &str,
        task_id: &str,
    ) -> anyhow::Result<()> {
        let action = self
            .captured_action
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("worker action was not captured"))?;
        super::binding_action::validate(
            self.parallel_mode_service.planning_authority.as_ref(),
            self.parallel_mode_service.issue_binding.as_ref(),
            workspace,
            task_id,
            action,
        )
    }

    pub(super) fn implementation_model(
        &self,
        workspace: &str,
        task_id: &str,
    ) -> anyhow::Result<ImplementationModelSelection> {
        let service = &self.parallel_mode_service;
        let Some(store) = &service.engine_settings else {
            return Ok(ImplementationModelSelection::Unmanaged);
        };
        // The durable handover identifies Build even on resume. Never trust prompt text.
        if service
            .planning_authority
            .handed_work_for_task(workspace, task_id)
            .map_err(|_| WorkerStartDeferred)?
            .is_none()
        {
            return Ok(ImplementationModelSelection::Unmanaged);
        }
        let mut settings = store.try_load().map_err(|_| WorkerStartDeferred)?;
        if !settings.allows(crate::domain::akra_work::engine::Engine::Codex, None) {
            return Err(WorkerStartDeferred.into());
        }
        Ok(settings
            .stages
            .remove(&crate::domain::akra_work::attempt::Role::Build)
            .map_or(
                ImplementationModelSelection::Auto,
                ImplementationModelSelection::Manual,
            ))
    }

    pub(super) fn validate_handed_work_start(
        &self,
        workspace: &str,
        task_id: &str,
    ) -> anyhow::Result<()> {
        self.parallel_mode_service
            .validate_handed_work_start(workspace, task_id)
    }

    pub(super) fn validate_claimed_worker_launch(
        &self,
        workspace: &str,
        lease: &ParallelModeSlotLeaseSnapshot,
    ) -> anyhow::Result<()> {
        let action = self
            .captured_action
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("worker action was not captured"))?;
        if action.identity.is_none() {
            return self
                .parallel_mode_service
                .planning_authority
                .validate_work_order_launch_start(workspace, lease, None);
        }
        let resolution = super::pool::resolve_workspace_slot_lease_with_runtime(
            self.parallel_mode_service.parallel_runtime.as_ref(),
            self.parallel_mode_service.planning_authority.as_ref(),
            &lease.worktree_path,
        )
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("worker launch lease is unavailable"))?;
        if !resolution.lease.same_generation_as(lease)
            || resolution.lease.delivery_target != lease.delivery_target
        {
            anyhow::bail!("worker launch lease changed before turn/start");
        }
        self.parallel_mode_service
            .planning_authority
            .validate_work_order_launch_start(workspace, lease, action.identity.as_ref())
    }

    pub fn with_automation_guard(
        mut self,
        automation_guard: super::ParallelModeAutomationGuard,
    ) -> Self {
        self.automation_guard = Some(automation_guard);
        self
    }

    pub fn automation_epoch_is_active(&self, workspace_directory: &str, epoch_id: u64) -> bool {
        self.automation_guard
            .as_ref()
            .is_none_or(|guard| guard.is_active(workspace_directory, epoch_id))
    }

    /// 후보 prompt 생성 뒤 접수한 지시도 lease 확보 후 다시 읽는다. issue 모듈은 알지 않는다.
    pub(crate) fn work_order_launch_prompt(
        &self,
        workspace: &str,
        lease: &ParallelModeSlotLeaseSnapshot,
        prompt: &str,
    ) -> Result<String, ParallelWorkOrderLaunchFailure> {
        use crate::application::port::outbound::planning_work_order_repository_port::PlanningWorkOrderLaunchError;
        // 모르면 시작하지 않는다. 표지가 없는 대화는 빌린 글까지 이 프로젝트의 말로 모인다.
        let handed = self
            .parallel_mode_service
            .planning_authority
            .handed_work_for_task(workspace, &lease.task_id)
            .map_err(|error| ParallelWorkOrderLaunchFailure {
                preserve_lease: false,
                detail: format!("handed work terms are unavailable: {error}"),
            })?;
        // 같은 transaction에서 현재 control/permit/lease와 지시 목록을 고정한다.
        let instructions = self
            .parallel_mode_service
            .planning_authority
            .claim_work_order_launch(workspace, lease)
            .map_err(|error| ParallelWorkOrderLaunchFailure {
                preserve_lease: matches!(
                    error.downcast_ref::<PlanningWorkOrderLaunchError>(),
                    Some(PlanningWorkOrderLaunchError::AlreadyClaimed)
                ),
                detail: format!("work order launch was withheld: {error}"),
            })?;
        let mut prompt = append_work_order_instructions(prompt, &instructions);
        if handed.is_some() {
            prompt.insert_str(0, &format!("{HANDED_WORK_MARK}\n\n"));
        }
        if let Some(context) = &self.parallel_mode_service.work_context {
            let selection = ContextSelectionRequest {
                cwd: workspace.to_owned(),
                task_id: Some(lease.task_id.clone()),
                paths: Vec::new(),
            };
            match context.capture_manifest(&selection, None) {
                Ok(capture) => {
                    let manifest = capture.manifest;
                    let entries: Vec<_> = manifest
                        .entries
                        .into_iter()
                        .filter(|entry| entry.selected)
                        .collect();
                    if !entries.is_empty() {
                        let data = serde_json::json!({ "taskId": lease.task_id, "manifestId": manifest.id, "entries": entries });
                        prompt.push_str("\n\nTask document manifest (observed ledger metadata):\n");
                        prompt.push_str(&data.to_string());
                    }
                }
                Err(_) => prompt.push_str("\n\nTask document manifest unavailable."),
            }
        }
        Ok(prompt)
    }

    /// No model turn was dispatched: return the exact reservation before normal cleanup.
    pub(crate) fn defer_unstarted_work_order(
        &self,
        workspace: &str,
        lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Option<String> {
        if let Err(error) = self
            .parallel_mode_service
            .planning_authority
            .defer_unstarted_work_order_launch(workspace, lease)
        {
            return Some(format!("deferred reservation was preserved: {error}"));
        }
        self.release_unstarted_work_order_after_control(lease)
    }

    pub(crate) fn release_unstarted_work_order_after_control(
        &self,
        lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Option<String> {
        self.parallel_mode_service
            .release_unstarted_work_order_lease_for_control(lease)
            .err()
            .map(|error| format!("withheld work order lease was preserved: {error}"))
    }

    /// 배분된 작업 스레드가 도는 동안 쥔다. guard 가 없으면 세지 않는다.
    pub(crate) fn enter_dispatch_worker(&self) -> Option<super::ParallelDispatchWorkerActivity> {
        self.automation_guard
            .as_ref()
            .map(super::ParallelModeAutomationGuard::enter_dispatch_worker)
    }

    /// 오래 걸리는 planning 갱신이 결과를 적용할 때 쓰는 epoch permit 이다. guard 가 없으면 `Ok(None)` 이고
    /// 막지 않는다. epoch 가 닫혔으면 `Err` 이다.
    pub(crate) fn automation_epoch_continuation_permit(
        &self,
        workspace_directory: &str,
        epoch_id: u64,
    ) -> Result<Option<PostTurnContinuationPermit>, super::ParallelModeAutomationEpochClosed> {
        self.automation_guard
            .as_ref()
            .map(|guard| guard.epoch_continuation_permit(workspace_directory, epoch_id))
            .transpose()
    }

    pub(crate) fn automation_permit(
        &self,
        workspace_directory: &str,
        epoch_id: u64,
    ) -> Option<super::ParallelModeAutomationPermit> {
        self.automation_guard
            .as_ref()
            .map(|guard| guard.permit(workspace_directory, epoch_id))
    }

    pub fn stream_lifecycle(
        &self,
        workspace_directory: impl Into<String>,
    ) -> ParallelTurnStreamLifecycle {
        ParallelTurnStreamLifecycle::new(self.clone(), workspace_directory, None)
    }

    pub fn stream_lifecycle_for_lease(
        &self,
        expected_lease: ParallelModeSlotLeaseSnapshot,
    ) -> ParallelTurnStreamLifecycle {
        ParallelTurnStreamLifecycle::new(
            self.clone(),
            expected_lease.worktree_path.clone(),
            Some(expected_lease),
        )
    }

    /*
    스트림을 실제로 띄우기 전 병렬 슬롯 lease가 필요한지 판단하는 진입점이다.
    `slot_lease_handoff`가 없으면 일반 대화이므로 입력 요청을 그대로 돌려주고, 있으면 application
    service가 domain helper로 lease request를 만든 뒤 `ParallelModeService::acquire_slot_lease`로
    비어 있는 슬롯을 하나 확보한다.

    lease가 성공하면 반환 요청을 슬롯 worktree 기준으로 다시 작성한다. 여기서 `thread_id`를 비우는
    것이 중요하다. 기존 thread를 재사용하면 root workspace의 대화 기록과 슬롯 작업 대화가 연결될
    수 있으므로, 슬롯 작업은 항상 leased worktree의 새 thread로 시작한다.
    */
    pub fn prepare_stream_launch(
        &self,
        request: ParallelTurnStreamLaunchRequest,
    ) -> Result<ParallelTurnStreamLaunchOutcome, String> {
        let Some(slot_lease_request) = request
            .slot_lease_handoff
            .as_ref()
            .map(slot_lease_request_from_handoff)
        else {
            return Ok(ParallelTurnStreamLaunchOutcome {
                request,
                expected_lease: None,
                launch_notice: None,
                invalidate_supervisor_snapshot: false,
            });
        };
        let lease = self
            .parallel_mode_service
            .acquire_slot_lease(&request.workspace_directory, slot_lease_request)?;
        Ok(ParallelTurnStreamLaunchOutcome {
            request: ParallelTurnStreamLaunchRequest {
                workspace_directory: lease.worktree_path.clone(),
                thread_id: None,
                prompt: request.prompt,
                slot_lease_handoff: None,
            },
            expected_lease: Some(lease.clone()),
            launch_notice: Some(format!(
                "slot lease acquired before stream launch / slot: {} / agent: {} / task: {}",
                lease.slot_id, lease.agent_id, lease.task_id
            )),
            invalidate_supervisor_snapshot: true,
        })
    }

    /*
    대화 스트림은 여러 이벤트를 순서대로 방출하지만, 병렬 슬롯 상태에 의미가 있는 이벤트는
    일부뿐이다. `ThreadPrepared`는 Codex app-server가 새 thread id를 확정했다는 뜻이므로 lease에
    thread id를 저장한다. `TurnStarted`는 실제 turn이 시작되었다는 뜻이므로 슬롯을 running으로
    바꾼다.

    이 함수가 `turn_started_observed`를 따로 반환하는 이유는 완료 처리에서 "시작도 못한 lease"와
    "시작한 뒤 실패한 turn"을 구분하기 위해서다. 시작 전 실패는 슬롯을 즉시 release할 수 있지만,
    시작 후 성공은 공식 완료/검증/통합 큐 단계로 이어져야 한다.
    */
    pub(crate) fn sync_stream_event_for_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        event: &ConversationStreamEvent,
    ) -> ParallelTurnStreamEventOutcome {
        self.sync_stream_event_inner(&expected_lease.worktree_path, Some(expected_lease), event)
    }

    fn sync_stream_event_inner(
        &self,
        workspace_directory: &str,
        expected_lease: Option<&ParallelModeSlotLeaseSnapshot>,
        event: &ConversationStreamEvent,
    ) -> ParallelTurnStreamEventOutcome {
        if let ConversationStreamEvent::ThreadPrepared { thread_id, cwd, .. } = event {
            if cwd != workspace_directory {
                return ParallelTurnStreamEventOutcome {
                    runtime_notice: Some(
                        "slot lease thread-prepared cwd did not match the expected worktree"
                            .to_string(),
                    ),
                    invalidate_supervisor_snapshot: false,
                    turn_started_observed: false,
                };
            }
            /*
            ThreadPrepared는 lease가 아직 Running이 되기 전의 식별자 결합 단계다.
            같은 workspace가 slot worktree가 아니면 service가 Ok(None)을 돌려주므로,
            root conversation 이벤트가 병렬 슬롯 상태를 건드리지 않는다.
            */
            let transition = match expected_lease {
                Some(expected) => self
                    .parallel_mode_service
                    .record_workspace_slot_thread_prepared_for_lease(expected, thread_id),
                None => self
                    .parallel_mode_service
                    .record_workspace_slot_thread_prepared(workspace_directory, thread_id),
            };
            return match transition {
                Ok(Some(_)) => ParallelTurnStreamEventOutcome {
                    runtime_notice: None,
                    invalidate_supervisor_snapshot: true,
                    turn_started_observed: false,
                },
                Ok(None) => ParallelTurnStreamEventOutcome {
                    runtime_notice: None,
                    invalidate_supervisor_snapshot: false,
                    turn_started_observed: false,
                },
                Err(error) => ParallelTurnStreamEventOutcome {
                    runtime_notice: Some(format!(
                        "slot lease thread-prepared transition failed: {error}"
                    )),
                    invalidate_supervisor_snapshot: false,
                    turn_started_observed: false,
                },
            };
        }
        if !matches!(event, ConversationStreamEvent::TurnStarted { .. }) {
            /*
            Streaming delta, tool output, completion 같은 이벤트는 슬롯 lifecycle에
            직접 의미가 없다. 여기서 false outcome으로 접어야 TUI가 불필요하게
            supervisor snapshot을 다시 읽지 않는다.
            */
            return ParallelTurnStreamEventOutcome {
                runtime_notice: None,
                invalidate_supervisor_snapshot: false,
                turn_started_observed: false,
            };
        }
        let transition = match expected_lease {
            Some(expected) => self
                .parallel_mode_service
                .mark_workspace_slot_running_for_lease(expected),
            None => self
                .parallel_mode_service
                .mark_workspace_slot_running(workspace_directory),
        };
        match transition {
            /*
            Ok(None) still returns turn_started_observed=true. The conversation
            runtime did see a turn begin, even if this workspace has no matching
            slot lease; completion cleanup needs that stream-level fact.
            */
            Ok(Some(_)) => ParallelTurnStreamEventOutcome {
                runtime_notice: None,
                invalidate_supervisor_snapshot: true,
                turn_started_observed: true,
            },
            Ok(None) => ParallelTurnStreamEventOutcome {
                runtime_notice: None,
                invalidate_supervisor_snapshot: false,
                turn_started_observed: true,
            },
            Err(error) => ParallelTurnStreamEventOutcome {
                runtime_notice: Some(format!("slot lease running transition failed: {error}")),
                invalidate_supervisor_snapshot: false,
                turn_started_observed: true,
            },
        }
    }

    /*
    스트림 종료 시점에는 단순히 lease를 없애면 안 된다. turn이 시작되기도 전에 실패했다면 슬롯
    worktree에 의미 있는 작업이 없으므로 lease를 release한다. 반대로 turn이 정상적으로 시작되고
    실패 이벤트 없이 끝났다면, 슬롯은 곧바로 reusable이 아니라 "공식 완료를 기다리는 작업 결과"가
    된다. 이후 official completion이 작업 요약/검증 결과를 기록하고 distributor queue에 넘긴다.

    `saw_failed_before_turn_started`, `saw_failed_event`, `terminal_failure_observed`를 나눠 받는
    것은 스트림 이벤트의 실패 시점이 슬롯 정리 정책을 바꾸기 때문이다.
    */
    #[cfg(any(test, feature = "test-support"))]
    pub fn finalize_stream_completion(
        &self,
        workspace_directory: &str,
        saw_turn_started: bool,
        saw_failed_before_turn_started: bool,
        saw_failed_event: bool,
        terminal_failure_observed: bool,
    ) -> ParallelTurnStreamCompletionOutcome {
        self.finalize_stream_completion_inner(
            workspace_directory,
            None,
            ParallelTurnStreamCompletionEvidence {
                saw_turn_started,
                saw_failed_before_turn_started,
                saw_failed_event,
                terminal_failure_observed,
                terminal_failure_detail: None,
                terminal_failure_persisted: false,
            },
        )
    }

    pub(crate) fn finalize_stream_completion_for_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        saw_turn_started: bool,
        saw_failed_before_turn_started: bool,
        saw_failed_event: bool,
        terminal_failure_observed: bool,
    ) -> ParallelTurnStreamCompletionOutcome {
        self.finalize_stream_completion_inner(
            &expected_lease.worktree_path,
            Some(expected_lease),
            ParallelTurnStreamCompletionEvidence {
                saw_turn_started,
                saw_failed_before_turn_started,
                saw_failed_event,
                terminal_failure_observed,
                terminal_failure_detail: None,
                terminal_failure_persisted: false,
            },
        )
    }

    pub(crate) fn settle_unexpected_worker_panic_for_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Vec<String> {
        if self
            .parallel_mode_service
            .planning_authority
            .worker_task_requires_preservation(
                &expected_lease.worktree_path,
                &expected_lease.task_id,
            )
            .unwrap_or(true)
        {
            return vec![
                "작업자 종료 후에도 답변 대기 또는 전달 불명 상태의 작업 공간을 보존합니다.".into(),
            ];
        }
        let mut notices = Vec::new();
        /*
         * An outer worker panic loses the local stream evidence, and the isolated
         * app-server worker may still be unwinding. Releasing the worktree here
         * could discard or race user-visible changes. Fence the exact lease
         * generation, preserve it as Running, then persist a failed session detail
         * so supervisor recovery sees a terminal state instead of a live zombie.
         */
        match self
            .parallel_mode_service
            .mark_workspace_slot_running_for_lease(expected_lease)
        {
            Ok(Some(_)) => {}
            Ok(None) => notices.push(
                "parallel worker panic settlement skipped because the captured slot lease no longer exists"
                    .to_string(),
            ),
            Err(error) => notices.push(format!(
                "parallel worker panic could not fence the captured slot lease: {error}"
            )),
        }

        let (failure, _) = self.record_running_turn_failure_inner(
            &expected_lease.worktree_path,
            Some(expected_lease),
            "parallel worker exited unexpectedly before durable stream settlement",
        );
        if let Some(notice) = failure.runtime_notice {
            notices.push(notice);
        }
        notices
    }

    fn finalize_stream_completion_inner(
        &self,
        workspace_directory: &str,
        expected_lease: Option<&ParallelModeSlotLeaseSnapshot>,
        evidence: ParallelTurnStreamCompletionEvidence<'_>,
    ) -> ParallelTurnStreamCompletionOutcome {
        if let Some(expected) = expected_lease
            && self
                .parallel_mode_service
                .planning_authority
                .worker_task_requires_preservation(workspace_directory, &expected.task_id)
                .unwrap_or(true)
        {
            return ParallelTurnStreamCompletionOutcome {
                runtime_notice: Some(
                    "사용자 답변 또는 전달 확인을 기다리는 작업 공간을 보존합니다.".into(),
                ),
                invalidate_supervisor_snapshot: true,
            };
        }
        let ParallelTurnStreamCompletionEvidence {
            saw_turn_started,
            saw_failed_before_turn_started,
            saw_failed_event,
            terminal_failure_observed,
            terminal_failure_detail,
            terminal_failure_persisted,
        } = evidence;
        if should_release_unstarted_slot_lease(
            saw_turn_started,
            saw_failed_before_turn_started,
            terminal_failure_observed,
        ) {
            /*
            Startup failure release is intentionally narrow. It only runs before
            TurnStarted because after that point the slot worktree may contain
            meaningful user-visible changes or failure evidence for inspection.
            */
            let transition = match expected_lease {
                Some(expected) => self
                    .parallel_mode_service
                    .release_workspace_slot_lease_after_failed_start_for_lease(expected),
                None => self
                    .parallel_mode_service
                    .release_workspace_slot_lease_after_failed_start(workspace_directory),
            };
            return match transition {
                Ok(Some(lease)) => ParallelTurnStreamCompletionOutcome {
                    runtime_notice: Some(format!(
                        "slot lease released after startup failure / slot: {} / agent: {}",
                        lease.slot_id, lease.agent_id
                    )),
                    invalidate_supervisor_snapshot: true,
                },
                Ok(None) => ParallelTurnStreamCompletionOutcome {
                    runtime_notice: None,
                    invalidate_supervisor_snapshot: false,
                },
                Err(error) => ParallelTurnStreamCompletionOutcome {
                    runtime_notice: Some(format!(
                        "slot lease release failed after startup failure: {error}"
                    )),
                    invalidate_supervisor_snapshot: false,
                },
            };
        }
        if saw_turn_started && (saw_failed_event || terminal_failure_observed) {
            if terminal_failure_persisted {
                return ParallelTurnStreamCompletionOutcome {
                    runtime_notice: None,
                    invalidate_supervisor_snapshot: false,
                };
            }
            let failure_detail = terminal_failure_detail.unwrap_or(
                "conversation stream ended without a confirmed successful terminal after TurnStarted",
            );
            return self
                .record_running_turn_failure_inner(
                    workspace_directory,
                    expected_lease,
                    failure_detail,
                )
                .0;
        }
        if should_mark_cleanup_pending_after_success(
            saw_turn_started,
            saw_failed_event,
            terminal_failure_observed,
        ) {
            // Successful leased turns now wait for post-turn official completion/distributor
            // orchestration before cleanup and slot return.
            return ParallelTurnStreamCompletionOutcome {
                runtime_notice: None,
                invalidate_supervisor_snapshot: false,
            };
        }

        if should_promote_missing_turn_started_before_success(
            saw_turn_started,
            saw_failed_event,
            terminal_failure_observed,
        ) {
            let transition = match expected_lease {
                Some(expected) => self
                    .parallel_mode_service
                    .mark_workspace_slot_running_for_lease(expected),
                None => self
                    .parallel_mode_service
                    .mark_workspace_slot_running(workspace_directory),
            };
            return match transition {
                Ok(Some(lease)) => ParallelTurnStreamCompletionOutcome {
                    runtime_notice: Some(format!(
                        "slot lease running transition inferred from terminal completion / slot: {} / agent: {}",
                        lease.slot_id, lease.agent_id
                    )),
                    invalidate_supervisor_snapshot: true,
                },
                Ok(None) => ParallelTurnStreamCompletionOutcome {
                    runtime_notice: None,
                    invalidate_supervisor_snapshot: false,
                },
                Err(error) => ParallelTurnStreamCompletionOutcome {
                    runtime_notice: Some(format!(
                        "slot lease running transition could not be inferred from terminal completion: {error}"
                    )),
                    invalidate_supervisor_snapshot: false,
                },
            };
        }

        ParallelTurnStreamCompletionOutcome {
            runtime_notice: None,
            invalidate_supervisor_snapshot: false,
        }
    }

    fn record_running_turn_failure_inner(
        &self,
        workspace_directory: &str,
        expected_lease: Option<&ParallelModeSlotLeaseSnapshot>,
        failure_detail: &str,
    ) -> (ParallelTurnStreamCompletionOutcome, bool) {
        let transition = match expected_lease {
            Some(expected) => self
                .parallel_mode_service
                .mark_workspace_official_completion_failed_for_lease(expected, failure_detail),
            None => self
                .parallel_mode_service
                .mark_workspace_official_completion_failed(workspace_directory, failure_detail),
        };
        match transition {
            Ok(Some(detail)) => (
                ParallelTurnStreamCompletionOutcome {
                    runtime_notice: Some(format!(
                        "running slot recorded failed after non-success terminal / session: {} / {}",
                        detail.session_key, failure_detail
                    )),
                    invalidate_supervisor_snapshot: true,
                },
                true,
            ),
            Ok(None) => (
                ParallelTurnStreamCompletionOutcome {
                    runtime_notice: Some(
                        "running slot failure was not recorded because the expected lease generation no longer matched"
                            .to_string(),
                    ),
                    invalidate_supervisor_snapshot: true,
                },
                false,
            ),
            Err(error) => (
                ParallelTurnStreamCompletionOutcome {
                    runtime_notice: Some(format!(
                        "running slot failure could not be recorded after non-success terminal: {error}"
                    )),
                    invalidate_supervisor_snapshot: true,
                },
                false,
            ),
        }
    }

    /*
    official completion은 슬롯 agent가 낸 결과를 planning authority의 언어로 다시 정리하는
    단계다. 여기서는 완료 turn id, refresh 순서, 최종 답변, 검증 요약을 `ParallelModeService`에
    넘겨 슬롯 lease를 "공식 완료 진행 중" 상태로 전환한다. 이 단계를 거쳐야 distributor가 어떤
    task 결과를 어떤 순서로 통합할지 안정적으로 판단할 수 있다.
    */
    pub(crate) fn begin_official_completion_for_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        completed_turn_id: &str,
        refresh_order: Option<u64>,
        latest_main_reply: Option<&str>,
        validation_summary: Option<&str>,
    ) -> Result<Option<ParallelModeOfficialCompletionReport>, String> {
        self.parallel_mode_service
            .begin_workspace_official_completion_for_lease(
                expected_lease,
                completed_turn_id,
                refresh_order,
                latest_main_reply,
                validation_summary,
                None,
            )
    }
    pub(crate) fn prepare_host_owned_worker_commit(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<ParallelWorkerCommitOutcome, String> {
        self.parallel_mode_service
            .prepare_workspace_worker_commit(expected_lease)
    }

    pub fn automatic_completion_continuation(
        &self,
        workspace: &str,
        epoch_id: Option<u64>,
        continuation: Option<PostTurnContinuationPermit>,
    ) -> Arc<dyn TaskVerificationContinuation> {
        use super::automatic_verification::AutomaticCompletionContinuation;
        let continuation = match (&self.automation_guard, epoch_id) {
            (Some(guard), Some(epoch)) => {
                let permit = guard.permit(workspace, epoch);
                AutomaticCompletionContinuation::Epoch(match continuation {
                    Some(continuation) => permit.with_continuation_permit(continuation),
                    None => permit,
                })
            }
            (Some(_), None) => AutomaticCompletionContinuation::Closed,
            (None, _) => match continuation {
                Some(continuation) => AutomaticCompletionContinuation::PostTurn(continuation),
                None => AutomaticCompletionContinuation::Unrestricted,
            },
        };
        Arc::new(match &self.captured_action {
            Some(action) => {
                AutomaticCompletionContinuation::Binding(Box::new(continuation), action.clone())
            }
            None => continuation,
        })
    }

    /// A callback without its launch identity cannot adopt a new issue generation after Resume.
    pub fn acquire_completion_action(
        &self,
        workspace: &str,
        expected: &ParallelModeSlotLeaseSnapshot,
    ) -> anyhow::Result<Box<dyn crate::application::port::agent_action::AgentActionGuard>> {
        if let Some(action) = &self.captured_action {
            self.validate_captured_worker_action(workspace, &expected.task_id)?;
            return action.acquire();
        }
        if self
            .parallel_mode_service
            .planning_authority
            .worker_action_identity_for_task(workspace, &expected.task_id)?
            .is_some_and(|identity| identity.origin == "issue_automation")
        {
            anyhow::bail!("issue completion has no captured launch generation");
        }
        Ok(Box::new(()))
    }

    pub fn prepare_automatic_verification_for_official_completion(
        &self,
        workspace: &str,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        completed_turn_id: &str,
        continuation: Arc<dyn TaskVerificationContinuation>,
    ) -> Result<
        crate::application::service::task_verification::AutomaticTaskVerificationOutcome,
        String,
    > {
        self.parallel_mode_service
            .prepare_automatic_verification_for_official_completion(
                workspace,
                expected_lease,
                completed_turn_id,
                continuation,
            )
    }

    pub(crate) fn verify_host_commit_for_official_completion(
        &self,
        workspace: &str,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        source_commit_sha: &str,
        completed_turn_id: &str,
        continuation: Arc<dyn TaskVerificationContinuation>,
    ) -> Result<
        crate::application::service::task_verification::AutomaticTaskVerificationOutcome,
        String,
    > {
        self.parallel_mode_service
            .verify_host_commit_for_official_completion(
                workspace,
                expected_lease,
                source_commit_sha,
                completed_turn_id,
                continuation,
            )
    }
    pub(crate) fn mark_official_completion_failed_for_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        failure_detail: &str,
    ) {
        let _ = self
            .mark_official_completion_failed_for_lease_with_notice(expected_lease, failure_detail);
    }

    pub(crate) fn mark_official_completion_failed_for_lease_with_notice(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        failure_detail: &str,
    ) -> Option<String> {
        match self
            .parallel_mode_service
            .mark_workspace_official_completion_failed_for_lease(expected_lease, failure_detail)
        {
            Ok(Some(_)) => None,
            Ok(None) => Some(
                "official completion failure was not recorded because the captured slot lease generation is stale"
                    .to_string(),
            ),
            Err(error) => Some(format!(
                "official completion failure state could not be recorded: {error}"
            )),
        }
    }

    pub(crate) fn mark_official_completion_refreshing_for_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Option<String> {
        match self
            .parallel_mode_service
            .mark_workspace_official_completion_refreshing_for_lease(expected_lease)
        {
            Ok(Some(_)) => None,
            Ok(None) => Some(
                "official completion refreshing was not recorded because the captured slot lease generation is stale"
                    .to_string(),
            ),
            Err(error) => Some(format!(
                "official completion refreshing state could not be recorded: {error}"
            )),
        }
    }

    /*
    official completion이 성공하면 슬롯 결과는 commit-ready 상태가 되고, distributor queue에
    들어간다. 즉, agent worktree에서 나온 변경을 바로 통합하지 않고 queue record로 한 번
    직렬화한다. 병렬 agent는 여러 개지만 prerelease 통합은 한 줄로 처리해야 충돌과 순서 의존성을
    관리할 수 있기 때문이다.

    마지막 `run_orchestrator_tick`은 방금 enqueue한 결과를 계기로 queue 처리를 한 번 더 진행하게
    한다. 이 덕분에 사용자가 별도 새로고침을 누르지 않아도 공식 완료 직후 통합 오케스트레이션이
    이어질 수 있다.
    */
    #[cfg(any(test, feature = "test-support"))]
    pub fn finalize_official_completion_success(
        &self,
        workspace_directory: &str,
        authority_refresh_outcome: &str,
    ) -> ParallelOfficialCompletionFinalizeOutcome {
        self.finalize_official_completion_success_inner(
            workspace_directory,
            None,
            authority_refresh_outcome,
            None,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn finalize_official_completion_success_for_epoch(
        &self,
        workspace_directory: &str,
        planning_workspace_directory: &str,
        epoch_id: u64,
        authority_refresh_outcome: &str,
    ) -> ParallelOfficialCompletionFinalizeOutcome {
        self.finalize_official_completion_success_inner(
            workspace_directory,
            None,
            authority_refresh_outcome,
            Some((planning_workspace_directory, epoch_id)),
        )
    }

    pub(crate) fn finalize_official_completion_success_for_epoch_and_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        planning_workspace_directory: &str,
        epoch_id: u64,
        authority_refresh_outcome: &str,
    ) -> ParallelOfficialCompletionFinalizeOutcome {
        self.finalize_official_completion_success_inner(
            &expected_lease.worktree_path,
            Some(expected_lease),
            authority_refresh_outcome,
            Some((planning_workspace_directory, epoch_id)),
        )
    }

    fn finalize_official_completion_success_inner(
        &self,
        workspace_directory: &str,
        expected_lease: Option<&ParallelModeSlotLeaseSnapshot>,
        authority_refresh_outcome: &str,
        automation_epoch: Option<(&str, u64)>,
    ) -> ParallelOfficialCompletionFinalizeOutcome {
        match self.prepare_official_completion_success_inner(
            workspace_directory,
            expected_lease,
            authority_refresh_outcome,
            automation_epoch,
        ) {
            ParallelOfficialCompletionSuccessPreparation::Durable {
                mut notices,
                proof,
                expected_lease,
                should_run_delivery_tick,
            } => {
                if should_run_delivery_tick {
                    notices.extend(self.run_official_completion_delivery_tick_inner(
                        workspace_directory,
                        automation_epoch,
                    ));
                }
                ParallelOfficialCompletionFinalizeOutcome::Durable {
                    notices,
                    proof,
                    expected_lease,
                }
            }
            ParallelOfficialCompletionSuccessPreparation::Failed { notices, stage } => {
                ParallelOfficialCompletionFinalizeOutcome::Failed { notices, stage }
            }
        }
    }

    pub fn mark_official_completion_success_for_post_turn_for_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        authority_refresh_outcome: &str,
    ) -> ParallelOfficialCompletionFinalizeOutcome {
        match self
            .parallel_mode_service
            .mark_workspace_commit_ready_for_lease(expected_lease, authority_refresh_outcome)
        {
            Ok(Some(persistence)) => ParallelOfficialCompletionFinalizeOutcome::Durable {
                notices: persistence.notices,
                proof: ParallelOfficialCompletionDurableProof::CommitReadyRecord,
                expected_lease: Box::new(persistence.lease),
            },
            Ok(None) => ParallelOfficialCompletionFinalizeOutcome::Failed {
                notices: vec![
                    "commit-ready state was not recorded because the captured slot lease generation is stale"
                        .to_string(),
                ],
                stage: ParallelOfficialCompletionFinalizeFailureStage::CommitReadyPersistence,
            },
            Err(error) => ParallelOfficialCompletionFinalizeOutcome::Failed {
                notices: vec![format!(
                    "commit-ready state could not be recorded after official refresh: {error}"
                )],
                stage: ParallelOfficialCompletionFinalizeFailureStage::CommitReadyPersistence,
            },
        }
    }

    pub fn run_official_completion_delivery_tick_for_post_turn(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
        planning_workspace_directory: &str,
        epoch_id: u64,
        continuation_permit: &PostTurnContinuationPermit,
    ) -> ParallelOfficialCompletionFinalizeOutcome {
        let Some(permit) = self
            .automation_permit(planning_workspace_directory, epoch_id)
            .map(|permit| permit.with_continuation_permit(continuation_permit.clone()))
        else {
            return ParallelOfficialCompletionFinalizeOutcome::Durable {
                notices: vec![
                    "parallel result remains commit-ready because no guarded automation epoch is available"
                        .to_string(),
                ],
                proof: ParallelOfficialCompletionDurableProof::CommitReadyAwaitingAutomation,
                expected_lease: Box::new(expected_lease.clone()),
            };
        };
        let mut notices = match self
            .parallel_mode_service
            .enqueue_workspace_commit_ready_result_for_lease_guarded(expected_lease, &permit)
        {
            Ok(Some(item)) => vec![format!(
                "commit-ready result entered the distributor queue / agent: {} / task: {} / state: {}",
                item.source_agent,
                item.task_title,
                item.queue_state.label()
            )],
            Ok(None) if !permit.is_active() => {
                return ParallelOfficialCompletionFinalizeOutcome::Durable {
                    notices: vec![
                        "parallel result remains commit-ready because its automation epoch or post-turn continuation was closed"
                            .to_string(),
                    ],
                    proof: ParallelOfficialCompletionDurableProof::CommitReadyAwaitingAutomation,
                    expected_lease: Box::new(expected_lease.clone()),
                };
            }
            Ok(None) => {
                return ParallelOfficialCompletionFinalizeOutcome::Failed {
                    notices: vec![
                        "distributor enqueue did not persist a queue record after official refresh because the current running lease or commit-ready session no longer matched"
                            .to_string(),
                    ],
                    stage: ParallelOfficialCompletionFinalizeFailureStage::DistributorEnqueue,
                };
            }
            Err(error) => {
                return ParallelOfficialCompletionFinalizeOutcome::Failed {
                    notices: vec![
                        format!("distributor enqueue failed after official refresh: {error}"),
                        "the durable commit-ready result remains available for distributor enqueue recovery"
                            .to_string(),
                    ],
                    stage: ParallelOfficialCompletionFinalizeFailureStage::DistributorEnqueue,
                };
            }
        };
        if !permit.is_active() {
            notices.push(
                "parallel result remains queued because its automation epoch was closed"
                    .to_string(),
            );
            return ParallelOfficialCompletionFinalizeOutcome::Durable {
                notices,
                proof: ParallelOfficialCompletionDurableProof::DistributorQueueRecord,
                expected_lease: Box::new(expected_lease.clone()),
            };
        }
        match self.parallel_mode_service.run_orchestrator_tick_guarded(
            &expected_lease.worktree_path,
            ParallelModeOrchestratorTrigger::PlanningRefreshCompleted,
            &permit,
        ) {
            Ok(tick_result) => notices.extend(tick_result.notices),
            Err(error) => notices.push(format!(
                "orchestrator tick failed after official refresh: {error}"
            )),
        }
        ParallelOfficialCompletionFinalizeOutcome::Durable {
            notices,
            proof: ParallelOfficialCompletionDurableProof::DistributorQueueRecord,
            expected_lease: Box::new(expected_lease.clone()),
        }
    }

    fn prepare_official_completion_success_inner(
        &self,
        workspace_directory: &str,
        expected_lease: Option<&ParallelModeSlotLeaseSnapshot>,
        authority_refresh_outcome: &str,
        automation_epoch: Option<(&str, u64)>,
    ) -> ParallelOfficialCompletionSuccessPreparation {
        let mut notices = Vec::new();
        let automation_is_active = || {
            automation_epoch.is_none_or(|(planning_workspace_directory, epoch_id)| {
                self.automation_epoch_is_active(planning_workspace_directory, epoch_id)
            })
        };
        // commit_ready is the recovery source for a missing distributor queue record.
        // Enqueue must not run unless this durable state was actually persisted.
        let commit_ready = match expected_lease {
            Some(expected) => self
                .parallel_mode_service
                .mark_workspace_commit_ready_for_lease(expected, authority_refresh_outcome),
            None => self
                .parallel_mode_service
                .mark_workspace_commit_ready(workspace_directory, authority_refresh_outcome),
        };
        let commit_ready = match commit_ready {
            Ok(Some(persistence)) => persistence,
            Ok(None) => {
                notices.push(
                    "commit-ready state was not recorded after official refresh because the current running lease no longer matched"
                        .to_string(),
                );
                return ParallelOfficialCompletionSuccessPreparation::Failed {
                    notices,
                    stage: ParallelOfficialCompletionFinalizeFailureStage::CommitReadyPersistence,
                };
            }
            Err(error) => {
                notices.push(format!(
                    "commit-ready state could not be recorded after official refresh: {error}"
                ));
                return ParallelOfficialCompletionSuccessPreparation::Failed {
                    notices,
                    stage: ParallelOfficialCompletionFinalizeFailureStage::CommitReadyPersistence,
                };
            }
        };
        notices.extend(commit_ready.notices);
        let durable_lease = Box::new(commit_ready.lease);
        if !automation_is_active() {
            notices.push(
                "parallel result was durably marked commit-ready and awaits a new automation epoch"
                    .to_string(),
            );
            return ParallelOfficialCompletionSuccessPreparation::Durable {
                notices,
                proof: ParallelOfficialCompletionDurableProof::CommitReadyAwaitingAutomation,
                expected_lease: durable_lease,
                should_run_delivery_tick: false,
            };
        }
        // epoch 를 확인한 뒤 닫혀도 큐에 넣지 않도록, guard 가 있으면 epoch 안에서 commit 한다.
        let enqueue = match automation_epoch.and_then(|(planning_workspace_directory, epoch_id)| {
            self.automation_permit(planning_workspace_directory, epoch_id)
        }) {
            Some(permit) => self
                .parallel_mode_service
                .enqueue_workspace_commit_ready_result_for_lease_guarded(&durable_lease, &permit),
            None => self
                .parallel_mode_service
                .enqueue_workspace_commit_ready_result_for_lease(&durable_lease),
        };
        match enqueue {
            Ok(Some(item)) => notices.push(format!(
                "commit-ready result entered the distributor queue / agent: {} / task: {} / state: {}",
                item.source_agent,
                item.task_title,
                item.queue_state.label()
            )),
            Ok(None) if !automation_is_active() => {
                notices.push(
                    "parallel result was durably marked commit-ready and awaits a new automation epoch"
                        .to_string(),
                );
                return ParallelOfficialCompletionSuccessPreparation::Durable {
                    notices,
                    proof: ParallelOfficialCompletionDurableProof::CommitReadyAwaitingAutomation,
                    expected_lease: durable_lease,
                    should_run_delivery_tick: false,
                };
            }
            Ok(None) => {
                notices.push(
                    "distributor enqueue did not persist a queue record after official refresh because the current running lease or commit-ready session no longer matched"
                        .to_string(),
                );
                return ParallelOfficialCompletionSuccessPreparation::Failed {
                    notices,
                    stage: ParallelOfficialCompletionFinalizeFailureStage::DistributorEnqueue,
                };
            }
            Err(error) => {
                /*
                Without an enqueue record there is no queue head for the
                orchestrator to process, so stop here and preserve the enqueue
                error as the actionable notice.
                */
                notices.push(format!(
                    "distributor enqueue failed after official refresh: {error}"
                ));
                notices.push(
                    "the durable commit-ready result remains available for distributor enqueue recovery"
                        .to_string(),
                );
                return ParallelOfficialCompletionSuccessPreparation::Failed {
                    notices,
                    stage: ParallelOfficialCompletionFinalizeFailureStage::DistributorEnqueue,
                };
            }
        }
        if !automation_is_active() {
            notices.push(
                "parallel result remains queued because its automation epoch was closed"
                    .to_string(),
            );
            return ParallelOfficialCompletionSuccessPreparation::Durable {
                notices,
                proof: ParallelOfficialCompletionDurableProof::DistributorQueueRecord,
                expected_lease: durable_lease,
                should_run_delivery_tick: false,
            };
        }
        ParallelOfficialCompletionSuccessPreparation::Durable {
            notices,
            proof: ParallelOfficialCompletionDurableProof::DistributorQueueRecord,
            expected_lease: durable_lease,
            should_run_delivery_tick: true,
        }
    }

    fn run_official_completion_delivery_tick_inner(
        &self,
        workspace_directory: &str,
        automation_epoch: Option<(&str, u64)>,
    ) -> Vec<String> {
        let mut notices = Vec::new();
        let tick_result = match automation_epoch {
            None => self.parallel_mode_service.run_orchestrator_tick(
                workspace_directory,
                ParallelModeOrchestratorTrigger::PlanningRefreshCompleted,
            ),
            Some((planning_workspace_directory, epoch_id)) => {
                let Some(permit) = self.automation_permit(planning_workspace_directory, epoch_id)
                else {
                    return vec![
                        "parallel result remains queued because no guarded automation epoch is available"
                            .to_string(),
                    ];
                };
                self.parallel_mode_service.run_orchestrator_tick_guarded(
                    workspace_directory,
                    ParallelModeOrchestratorTrigger::PlanningRefreshCompleted,
                    &permit,
                )
            }
        };
        match tick_result {
            Ok(tick_result) => notices.extend(tick_result.notices),
            Err(error) => notices.push(format!(
                "orchestrator tick failed after official refresh: {error}"
            )),
        }
        notices
    }
}

fn stream_terminal_failure_detail(event: &ConversationStreamEvent) -> String {
    match event {
        ConversationStreamEvent::Failed { message } => {
            format!("conversation stream failed: {}", message.trim())
        }
        ConversationStreamEvent::TurnTerminal { receipt } => format!(
            "conversation turn ended without confirmed completion: {}",
            receipt.status_error_summary()
        ),
        _ => "conversation stream ended without confirmed completion".to_string(),
    }
}
fn should_release_unstarted_slot_lease(
    saw_turn_started: bool,
    saw_failed_before_turn_started: bool,
    terminal_failure_observed: bool,
) -> bool {
    /*
    Release is based on evidence that the agent never began useful work. A direct
    pre-start failure is enough, and a terminal failure with no TurnStarted event
    covers transports that report only the final failure.
    */
    saw_failed_before_turn_started || (!saw_turn_started && terminal_failure_observed)
}
fn should_mark_cleanup_pending_after_success(
    saw_turn_started: bool,
    saw_failed_event: bool,
    terminal_failure_observed: bool,
) -> bool {
    /*
    A successful running turn does not immediately return the slot. It becomes a
    candidate for official completion/distributor handoff only when the stream
    both started and ended without any failure signal.
    */
    saw_turn_started && !saw_failed_event && !terminal_failure_observed
}
fn should_promote_missing_turn_started_before_success(
    saw_turn_started: bool,
    saw_failed_event: bool,
    terminal_failure_observed: bool,
) -> bool {
    /*
    A confirmed completed terminal without TurnStarted is an event-ordering anomaly,
    but the terminal receipt still proves the worker executed. Promote the slot to Running so
    official completion can capture the result instead of leaving a Leased slot
    orphaned.
    */
    !saw_turn_started && !saw_failed_event && !terminal_failure_observed
}
#[cfg(test)]
mod tests {
    #[test]
    fn work_order_instructions_survive_an_old_candidate_prompt_without_duplicate_append() {
        use crate::application::port::outbound::planning_work_order_repository_port::PlanningWorkInstruction;
        let instructions = vec![PlanningWorkInstruction {
            command_id: "steer-1".to_owned(),
            message: "새 지시".to_owned(),
        }];
        let once = super::append_work_order_instructions("기존 후보 prompt", &instructions);
        assert!(once.contains("Operator instruction [steer-1]:\n새 지시"));
        let twice = super::append_work_order_instructions(&once, &instructions);
        assert_eq!(once, twice);
        // 본문에 ID 마커만 있어도 실제 지시 내용은 누락되지 않는다.
        let marker_only =
            super::append_work_order_instructions("Operator instruction [steer-1]:", &instructions);
        assert!(marker_only.contains("새 지시"));
    }

    use super::{
        ParallelTurnSlotLeaseHandoff, should_mark_cleanup_pending_after_success,
        should_promote_missing_turn_started_before_success, should_release_unstarted_slot_lease,
        slot_lease_request_from_handoff,
    };

    #[test]
    fn startup_failure_requests_unstarted_slot_release() {
        assert!(should_release_unstarted_slot_lease(false, true, true));
    }
    #[test]
    fn running_turn_does_not_request_unstarted_slot_release() {
        assert!(!should_release_unstarted_slot_lease(true, false, true));
    }
    #[test]
    fn successful_running_turn_is_cleanup_candidate() {
        assert!(should_mark_cleanup_pending_after_success(
            true, false, false
        ));
    }
    #[test]
    fn terminal_success_without_turn_started_promotes_running_state() {
        assert!(should_promote_missing_turn_started_before_success(
            false, false, false
        ));
        assert!(!should_promote_missing_turn_started_before_success(
            true, false, false
        ));
        assert!(!should_promote_missing_turn_started_before_success(
            false, true, false
        ));
    }
    #[test]
    fn slot_lease_handoff_maps_to_domain_request_inside_turn_service_boundary() {
        let handoff = ParallelTurnSlotLeaseHandoff::new(
            " task-r1-turn-bridge ",
            "Move slot lease request out of TUI",
        );
        let request = slot_lease_request_from_handoff(&handoff);

        assert_eq!(request.task_id, "task-r1-turn-bridge");
        assert_eq!(request.task_title, "Move slot lease request out of TUI");
        assert_eq!(request.agent_id, "agent-task-r1-turn-bridge");
        assert_eq!(request.task_slug, "task-r1-turn-bridge");
    }
    #[test]
    fn start_commit_kernel_handoff_reaches_the_slot_request_unchanged() {
        for start in ["a".repeat(40), String::new(), "HEAD".into()] {
            let handoff =
                ParallelTurnSlotLeaseHandoff::new("task", "Task").with_start_commit_sha(&start);
            assert_eq!(
                slot_lease_request_from_handoff(&handoff).start_commit_sha,
                Some(start)
            );
        }
    }
}
