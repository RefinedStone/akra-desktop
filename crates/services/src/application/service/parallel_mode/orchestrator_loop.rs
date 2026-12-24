use crate::application::port::conversation_stream::{
    ConversationRuntimeEnvelopeProjection, ConversationRuntimeEnvelopeProjectionRejection,
    ConversationStreamEvent, conversation_stream_channel,
};
use crate::application::port::outbound::parallel_agent_worker_port::{
    ParallelAgentWorkerPort, ParallelAgentWorkerResumeRequest, ParallelAgentWorkerStreamRequest,
};
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelWorkerCommitDisposition;
use crate::application::service::parallel_mode::turn::{
    ParallelModeTurnService, ParallelOfficialCompletionFinalizeFailureStage,
    ParallelOfficialCompletionFinalizeOutcome,
};
use crate::application::service::planning::{
    PlanningOfficialCompletionRefreshRequest, PlanningRuntimeProjection,
    PlanningRuntimeWorkspaceStatus, PlanningServices, PlanningTaskHandoff,
};
use crate::application::service::task_verification::{
    AutomaticTaskVerificationOutcome, with_verification_commit,
};
use crate::diagnostics::event_log;
use crate::domain::parallel_agent_profile::{ParallelAgentEngine, ParallelAgentProfileConfig};
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeAutomationTrigger,
    ParallelModeControlPlaneWorkerEvent, ParallelModeControlPlaneWorkerEventKind,
    ParallelModeDispatchCommandSnapshot, ParallelModeDispatchOutcome,
    ParallelModeReadinessSnapshot, ParallelModeRuntimeEvent, ParallelModeSlotLeaseRequest,
    ParallelModeSlotLeaseSnapshot, ParallelModeSupervisorSnapshot,
};
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;
use crate::panic_observation::catch_redacted_worker_unwind;
use chrono::Utc;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;

mod continuation;

use super::ParallelModeService;
use super::pool::load_pool_runtime_context_with_runtime;

pub struct ParallelModeDispatchOrchestratorTickRequest {
    pub workspace_directory: String,
    pub trigger: ParallelModeAutomationTrigger,
    pub epoch_id: u64,
    pub enqueue_trigger: Option<ParallelModeAutomationTrigger>,
    pub planning: PlanningServices,
    pub worker_port: Arc<dyn ParallelAgentWorkerPort>,
    pub turn_service: ParallelModeTurnService,
    pub event_sender: Sender<ParallelModeOrchestratorLoopEvent>,
}

#[derive(Debug, Clone)]
pub struct ParallelModeDispatchOrchestratorTickResult {
    pub workspace_directory: String,
    pub readiness_snapshot: ParallelModeReadinessSnapshot,
    pub supervisor_snapshot: ParallelModeSupervisorSnapshot,
    pub outcome: ParallelModeDispatchOutcome,
}

#[derive(Debug, Clone)]
pub enum ParallelModeOrchestratorLoopEvent {
    ConversationRuntimeNotice(String),
    WorkerEvent(ParallelModeControlPlaneWorkerEvent),
}

impl ParallelModeService {
    fn load_dispatch_agent_profiles(
        &self,
        workspace_directory: &str,
    ) -> Result<ParallelAgentProfileConfig, String> {
        if let Some(profile_service) = self.parallel_agent_profile_service.as_ref() {
            return profile_service.load_config(workspace_directory);
        }
        #[cfg(test)]
        {
            Ok(ParallelAgentProfileConfig::default())
        }
        #[cfg(not(test))]
        {
            Err("parallel agent profile repository is not configured".to_string())
        }
    }

    pub fn enqueue_dispatch_commands_for_trigger(
        &self,
        workspace_dir: &str,
        trigger: ParallelModeAutomationTrigger,
        planning_projection: &PlanningRuntimeProjection,
        epoch_id: Option<u64>,
    ) -> Result<usize, String> {
        self.enqueue_dispatch_commands_for_event(
            workspace_dir,
            parallel_runtime_event_for_dispatch_trigger(trigger),
            planning_projection,
            epoch_id,
        )
    }

    pub fn run_dispatch_orchestrator_tick(
        &self,
        request: ParallelModeDispatchOrchestratorTickRequest,
    ) -> ParallelModeDispatchOrchestratorTickResult {
        let workspace_directory = request.workspace_directory;
        let planning_projection = request
            .planning
            .runtime
            .load_runtime_projection_or_invalid(&workspace_directory);
        let readiness_snapshot = self.inspect_readiness(&workspace_directory, &planning_projection);

        if !request
            .turn_service
            .automation_epoch_is_active(&workspace_directory, request.epoch_id)
        {
            let supervisor_snapshot = self.build_supervisor_snapshot(
                &workspace_directory,
                false,
                Some(&readiness_snapshot),
            );
            let mut outcome = ParallelModeDispatchOutcome::new(
                request.trigger,
                workspace_directory.clone(),
                request.epoch_id,
            );
            outcome.blocked_reason =
                Some("parallel automation epoch closed before orchestrator dispatch".to_string());
            outcome.status_copy_input = outcome.status_detail();
            return ParallelModeDispatchOrchestratorTickResult {
                workspace_directory,
                readiness_snapshot,
                supervisor_snapshot,
                outcome,
            };
        }

        if readiness_snapshot.allows_parallel_mode() {
            continuation::dispatch_queued(
                self,
                continuation::ContinuationDispatchContext {
                    workspace: &workspace_directory,
                    epoch_id: request.epoch_id,
                    planning: &request.planning,
                    worker_port: &request.worker_port,
                    turn_service: &request.turn_service,
                    event_sender: &request.event_sender,
                },
            );
        }

        let (supervisor_snapshot, outcome) = if readiness_snapshot.allows_parallel_mode() {
            let enqueue_error = if let Some(enqueue_trigger) = request.enqueue_trigger {
                let runtime_event = parallel_runtime_event_for_dispatch_trigger(enqueue_trigger);
                match self.enqueue_dispatch_commands_for_event(
                    &workspace_directory,
                    runtime_event,
                    &planning_projection,
                    Some(request.epoch_id),
                ) {
                    Ok(_) => None,
                    Err(error) => {
                        event_log::emit_lazy("parallel_dispatch_command_enqueue_failed", || {
                            serde_json::json!({
                                "trigger": enqueue_trigger.label(),
                                "workspace": &workspace_directory,
                                "epoch_id": request.epoch_id,
                                "error": &error,
                            })
                        });
                        Some(format!("dispatch command enqueue failed: {error}"))
                    }
                }
            } else {
                None
            };
            let outcome = loop {
                match self.claim_next_dispatch_command(&workspace_directory) {
                    Ok(Some(mut command)) => {
                        if let Some(command_epoch_id) = command.epoch_id
                            && command_epoch_id != request.epoch_id
                        {
                            let replacement = request.enqueue_trigger.map(|enqueue_trigger| {
                                ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
                                    enqueue_trigger,
                                    command.queue_head_signature.clone(),
                                    Some(request.epoch_id),
                                    Utc::now().to_rfc3339(),
                                )
                            });
                            if let Some(replacement) = replacement {
                                if let Err(error) =
                                    self.update_dispatch_command(&workspace_directory, &replacement)
                                {
                                    let mut outcome = ParallelModeDispatchOutcome::new(
                                        request.trigger,
                                        workspace_directory.clone(),
                                        request.epoch_id,
                                    );
                                    outcome.blocked_reason = Some(format!(
                                        "stale dispatch command replacement failed: {error}"
                                    ));
                                    outcome.status_copy_input = outcome.status_detail();
                                    break outcome;
                                }
                                continue;
                            }
                            command.mark_canceled(
                                format!(
                                    "stale durable dispatch command belongs to epoch {command_epoch_id} while current epoch is {}",
                                    request.epoch_id
                                ),
                                Utc::now().to_rfc3339(),
                            );
                            if let Err(error) =
                                self.update_dispatch_command(&workspace_directory, &command)
                            {
                                let mut outcome = ParallelModeDispatchOutcome::new(
                                    request.trigger,
                                    workspace_directory.clone(),
                                    request.epoch_id,
                                );
                                outcome.blocked_reason = Some(format!(
                                    "stale dispatch command retirement failed: {error}"
                                ));
                                outcome.status_copy_input = outcome.status_detail();
                                break outcome;
                            }
                            continue;
                        }
                        let command_epoch_id = command.epoch_id.unwrap_or(request.epoch_id);
                        let outcome = dispatch_parallel_queue_pool(
                            self,
                            ParallelModeDispatchExecutionContext {
                                workspace_directory: &workspace_directory,
                                planning_projection: &planning_projection,
                                worker_port: request.worker_port,
                                turn_service: request.turn_service,
                                planning: request.planning,
                                event_sender: request.event_sender.clone(),
                                trigger: command.trigger,
                                epoch_id: command_epoch_id,
                            },
                        );
                        persist_dispatch_command_outcome(
                            self,
                            &workspace_directory,
                            &mut command,
                            &outcome,
                        );
                        break outcome;
                    }
                    Ok(None) => {
                        if let Some(enqueue_trigger) = request.enqueue_trigger {
                            match self.recover_fresh_running_dispatch_command(
                                &workspace_directory,
                                &planning_projection,
                                enqueue_trigger,
                                request.epoch_id,
                            ) {
                                Ok(true) => continue,
                                Ok(false) => {}
                                Err(error) => {
                                    let mut outcome = ParallelModeDispatchOutcome::new(
                                        request.trigger,
                                        workspace_directory.clone(),
                                        request.epoch_id,
                                    );
                                    outcome.blocked_reason = Some(format!(
                                        "fresh running dispatch recovery failed: {error}"
                                    ));
                                    outcome.status_copy_input = outcome.status_detail();
                                    break outcome;
                                }
                            }
                        }
                        let mut outcome = ParallelModeDispatchOutcome::new(
                            request.trigger,
                            workspace_directory.clone(),
                            request.epoch_id,
                        );
                        outcome.blocked_reason =
                            Some(enqueue_error.unwrap_or_else(|| {
                                "no pending durable dispatch command".to_string()
                            }));
                        outcome.status_copy_input = outcome.status_detail();
                        break outcome;
                    }
                    Err(error) => {
                        let mut outcome = ParallelModeDispatchOutcome::new(
                            request.trigger,
                            workspace_directory.clone(),
                            request.epoch_id,
                        );
                        outcome.blocked_reason =
                            Some(format!("dispatch command claim failed: {error}"));
                        outcome.status_copy_input = outcome.status_detail();
                        break outcome;
                    }
                }
            };
            let supervisor_snapshot = self.build_supervisor_snapshot(
                &workspace_directory,
                true,
                Some(&readiness_snapshot),
            );
            (supervisor_snapshot, outcome)
        } else {
            let supervisor_snapshot = self.build_supervisor_snapshot(
                &workspace_directory,
                false,
                Some(&readiness_snapshot),
            );
            let cause = readiness_snapshot
                .top_alert
                .as_deref()
                .unwrap_or("inspect the readiness panel before retrying");
            let mut outcome = ParallelModeDispatchOutcome::new(
                request.trigger,
                workspace_directory.clone(),
                request.epoch_id,
            );
            outcome.blocked_reason = Some(format!(
                "readiness: {} / {cause}",
                readiness_snapshot.readiness_label()
            ));
            outcome.status_copy_input = outcome.blocked_reason.clone().unwrap_or_default();
            (supervisor_snapshot, outcome)
        };

        ParallelModeDispatchOrchestratorTickResult {
            workspace_directory,
            readiness_snapshot,
            supervisor_snapshot,
            outcome,
        }
    }
}

struct ParallelModeDispatchExecutionContext<'a> {
    workspace_directory: &'a str,
    planning_projection: &'a PlanningRuntimeProjection,
    worker_port: Arc<dyn ParallelAgentWorkerPort>,
    turn_service: ParallelModeTurnService,
    planning: PlanningServices,
    event_sender: Sender<ParallelModeOrchestratorLoopEvent>,
    trigger: ParallelModeAutomationTrigger,
    epoch_id: u64,
}

fn dispatch_parallel_queue_pool(
    service: &ParallelModeService,
    context: ParallelModeDispatchExecutionContext<'_>,
) -> ParallelModeDispatchOutcome {
    /*
     * Dispatch is the handoff bridge from planning queue to parallel worker.
     * The service chooses candidates, leases slots, assembles handoffs, and starts
     * worker execution through the existing worker port. Inbound adapters only wake
     * this loop and project its result.
     */
    let workspace_directory = context.workspace_directory;
    let trigger = context.trigger;
    let epoch_id = context.epoch_id;
    let mut outcome =
        ParallelModeDispatchOutcome::new(trigger, workspace_directory.to_string(), epoch_id);
    if !context
        .turn_service
        .automation_epoch_is_active(workspace_directory, epoch_id)
    {
        outcome.blocked_reason =
            Some("parallel automation epoch closed before dispatch".to_string());
        outcome.status_copy_input = outcome.status_detail();
        return outcome;
    }

    let dispatch_plan = match service.build_dispatch_plan(
        workspace_directory,
        context.planning_projection,
        usize::MAX,
    ) {
        Ok(plan) => plan,
        Err(error) => {
            outcome.blocked_reason = Some(error);
            outcome.status_copy_input = outcome.status_detail();
            event_log::emit_lazy("parallel_dispatch_blocked", || {
                serde_json::json!({
                    "trigger": trigger.label(),
                    "workspace": workspace_directory,
                    "epoch_id": epoch_id,
                    "blocked_reason": outcome.blocked_reason,
                })
            });
            return outcome;
        }
    };
    outcome.idle_slot_count = dispatch_plan.idle_slot_count;
    outcome.candidate_task_ids = dispatch_plan
        .candidates
        .iter()
        .map(|task| task.task_id.clone())
        .collect();
    event_log::emit_lazy("parallel_dispatch_plan_built", || {
        serde_json::json!({
            "trigger": trigger.label(),
            "workspace": workspace_directory,
            "epoch_id": epoch_id,
            "idle_slot_count": dispatch_plan.idle_slot_count,
            "candidate_task_ids": &outcome.candidate_task_ids,
            "excluded_task_ids": &dispatch_plan.excluded_task_ids,
        })
    });
    if dispatch_plan.idle_slot_count == 0 {
        outcome.blocked_reason = Some("no idle slot is available for auto dispatch".to_string());
        outcome.status_copy_input = outcome.status_detail();
        event_log::emit_lazy("parallel_dispatch_blocked", || {
            serde_json::json!({
                "trigger": trigger.label(),
                "workspace": workspace_directory,
                "epoch_id": epoch_id,
                "idle_slot_count": outcome.idle_slot_count,
                "task_ids": outcome.candidate_task_ids,
                "blocked_reason": outcome.blocked_reason,
            })
        });
        return outcome;
    }
    if dispatch_plan.candidates.is_empty() {
        let reason = if dispatch_plan.excluded_task_ids.is_empty() {
            "no actionable queue task to auto dispatch".to_string()
        } else {
            format!(
                "no undispatched queue task available for auto dispatch / excluded: {}",
                dispatch_plan.excluded_task_ids.join(", ")
            )
        };
        outcome.blocked_reason = Some(reason);
        outcome.status_copy_input = outcome.status_detail();
        event_log::emit_lazy("parallel_dispatch_blocked", || {
            serde_json::json!({
                "trigger": trigger.label(),
                "workspace": workspace_directory,
                "epoch_id": epoch_id,
                "idle_slot_count": outcome.idle_slot_count,
                "task_ids": outcome.candidate_task_ids,
                "blocked_reason": outcome.blocked_reason,
            })
        });
        return outcome;
    }

    let mut launched_titles = Vec::new();
    let mut blocked_details = Vec::new();
    let agent_profiles = match service.load_dispatch_agent_profiles(workspace_directory) {
        Ok(config) => config,
        Err(error) => {
            outcome.blocked_reason = Some(format!(
                "parallel agent profile configuration is unavailable: {error}"
            ));
            outcome.status_copy_input = outcome.status_detail();
            event_log::emit_lazy("parallel_dispatch_blocked", || {
                serde_json::json!({
                    "trigger": trigger.label(),
                    "workspace": workspace_directory,
                    "epoch_id": epoch_id,
                    "blocked_reason": outcome.blocked_reason,
                })
            });
            return outcome;
        }
    };
    let mut used_agent_ids = active_parallel_agent_ids(service, workspace_directory);
    for task in dispatch_plan.candidates {
        if !context
            .turn_service
            .automation_epoch_is_active(workspace_directory, epoch_id)
        {
            blocked_details.push("parallel automation epoch closed during dispatch".to_string());
            break;
        }
        let selected_profile = agent_profiles.select_available_profile(&used_agent_ids);
        if let Some(profile) = selected_profile.as_ref() {
            used_agent_ids.insert(profile.agent_id.clone());
        }
        let handoff = selected_profile
            .as_ref()
            .map(|profile| {
                context
                    .planning
                    .runtime
                    .build_sub_session_task_handoff_with_agent_profile(&task, profile)
            })
            .unwrap_or_else(|| {
                context
                    .planning
                    .runtime
                    .build_sub_session_task_handoff(&task)
            });
        let lease_request = if let Some(profile) = selected_profile.as_ref() {
            ParallelModeSlotLeaseRequest::from_task_identity_with_agent_id(
                &handoff.task.task_id,
                &handoff.task.task_title,
                profile.agent_id.clone(),
            )
        } else {
            ParallelModeSlotLeaseRequest::from_task_identity(
                &handoff.task.task_id,
                &handoff.task.task_title,
            )
        };
        let worker_turn_service = match context
            .turn_service
            .for_task_action(workspace_directory, &handoff.task.task_id)
        {
            Ok(service) => service,
            Err(error) => {
                blocked_details.push(format!("{}: {error}", handoff.task.task_id));
                continue;
            }
        };
        match service.acquire_slot_lease(workspace_directory, lease_request) {
            Ok(lease) => {
                if !context
                    .turn_service
                    .automation_epoch_is_active(workspace_directory, epoch_id)
                {
                    let _ = context.turn_service.finalize_stream_completion(
                        &lease.worktree_path,
                        false,
                        true,
                        true,
                        true,
                    );
                    blocked_details
                        .push("parallel automation epoch closed before worker launch".to_string());
                    break;
                }
                event_log::emit_lazy("parallel_dispatch_slot_lease_acquired", || {
                    serde_json::json!({
                        "trigger": trigger.label(),
                        "workspace": workspace_directory,
                        "epoch_id": epoch_id,
                        "slot_id": &lease.slot_id,
                        "agent_id": &lease.agent_id,
                        "task_id": &handoff.task.task_id,
                        "task_title": &handoff.task.task_title,
                        "agent_profile_id": selected_profile.as_ref().map(|profile| profile.agent_id.as_str()),
                        "worktree": &lease.worktree_path,
                        "service_name": &handoff.service_name,
                        "prompt_chars": handoff.prompt.chars().count(),
                        "developer_instructions_chars": handoff.developer_instructions.chars().count(),
                    })
                });
                let worker_request = ParallelDispatchWorkerRequest {
                    engine: selected_profile
                        .as_ref()
                        .map(|profile| profile.engine)
                        .unwrap_or_default(),
                    continuation: None,
                    planning_workspace_directory: workspace_directory.to_string(),
                    worktree_directory: lease.worktree_path.clone(),
                    automation_epoch_id: epoch_id,
                    prompt: handoff.prompt,
                    developer_instructions: handoff.developer_instructions,
                    service_name: handoff.service_name,
                    handoff_task: handoff.task.clone(),
                    expected_lease: lease,
                };
                spawn_parallel_dispatch_worker(
                    worker_request,
                    context.worker_port.clone(),
                    worker_turn_service,
                    context.planning.clone(),
                    context.event_sender.clone(),
                );
                outcome.launched_task_ids.push(handoff.task.task_id.clone());
                launched_titles.push(handoff.task.task_title);
            }
            Err(error) => blocked_details.push(format!("{}: {error}", handoff.task.task_id)),
        }
    }
    let launched_count = launched_titles.len();
    if launched_count == 0 {
        outcome.blocked_reason = Some(format!(
            "worker launch blocked / {}",
            blocked_details.join(" | ")
        ));
        outcome.status_copy_input = outcome.status_detail();
        event_log::emit_lazy("parallel_dispatch_blocked", || {
            serde_json::json!({
                "trigger": trigger.label(),
                "workspace": workspace_directory,
                "epoch_id": epoch_id,
                "idle_slot_count": outcome.idle_slot_count,
                "task_ids": outcome.candidate_task_ids,
                "blocked_reason": outcome.blocked_reason,
            })
        });
        return outcome;
    }

    let mut status = format!(
        "auto dispatched {launched_count} worker(s) / tasks: {}",
        launched_titles.join(" | ")
    );
    if !blocked_details.is_empty() {
        status.push_str(&format!(" / blocked: {}", blocked_details.join(" | ")));
    }
    outcome.status_copy_input = status;
    event_log::emit_lazy("parallel_dispatch_launched", || {
        serde_json::json!({
            "trigger": trigger.label(),
            "workspace": workspace_directory,
            "epoch_id": epoch_id,
            "idle_slot_count": outcome.idle_slot_count,
            "task_ids": outcome.candidate_task_ids,
            "launched_count": outcome.launched_task_ids.len(),
        })
    });
    outcome
}

fn active_parallel_agent_ids(
    service: &ParallelModeService,
    workspace_directory: &str,
) -> BTreeSet<String> {
    load_pool_runtime_context_with_runtime(
        service.parallel_runtime.as_ref(),
        service.planning_authority.as_ref(),
        workspace_directory,
    )
    .map(|context| {
        context
            .slot_leases
            .values()
            .map(|lease| lease.agent_id.clone())
            .collect()
    })
    .unwrap_or_default()
}

fn parallel_runtime_event_for_dispatch_trigger(
    trigger: ParallelModeAutomationTrigger,
) -> ParallelModeRuntimeEvent {
    match trigger {
        ParallelModeAutomationTrigger::MainTurnPostEvaluation => {
            ParallelModeRuntimeEvent::AutoFollowQueued
        }
        ParallelModeAutomationTrigger::ParallelOfficialCompletion => {
            ParallelModeRuntimeEvent::ParallelCompletionFinalized
        }
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch => {
            ParallelModeRuntimeEvent::TaskIntakeCommitted
        }
    }
}

fn persist_dispatch_command_outcome(
    service: &ParallelModeService,
    workspace_directory: &str,
    command: &mut ParallelModeDispatchCommandSnapshot,
    outcome: &ParallelModeDispatchOutcome,
) {
    let timestamp = Utc::now().to_rfc3339();
    let owner_token = command.owner_token.clone().unwrap_or_default();
    if outcome.blocked_reason.is_some() && outcome.launched_task_ids.is_empty() {
        command.mark_blocked(outcome.status_detail(), timestamp);
    } else {
        command.mark_completed(outcome.status_detail(), timestamp);
    }
    if let Err(error) = service.finish_dispatch_command(workspace_directory, command, &owner_token)
    {
        event_log::emit_lazy("parallel_dispatch_command_update_failed", || {
            serde_json::json!({
                "workspace": workspace_directory,
                "command_id": &command.command_id,
                "state": command.state.label(),
                "error": error,
            })
        });
    }
}

/* 병렬 슬롯 워커는 TUI 스레드 밖에서 Codex 세션 스트림을 끝까지 소비하고,
 * 그 결과를 다시 슬롯 상태와 planning 권위 파일 갱신으로 접속한다. 이 파일의
 * 경계는 UI 이벤트 처리보다 넓어서, 실패를 런타임 notice로 남기면서도 마지막에는
 * supervisor snapshot 무효화를 반드시 보내는 것이 호출 계약이다.
 */
#[derive(Debug, Clone)]
struct ParallelDispatchWorkerRequest {
    // 새 thread 를 실행할 엔진이다. 이어 가기는 이 값 대신 thread id 가 가리키는 엔진을 쓴다.
    engine: ParallelAgentEngine,
    // planning workspace는 official completion refresh가 반영될 authoritative root이다.
    planning_workspace_directory: String,
    // worktree는 실제 isolated Codex turn이 실행되는 slot checkout이다.
    worktree_directory: String,
    // automation epoch lets the UI drop delayed completion chaining after :parallel off.
    automation_epoch_id: u64,
    // prompt는 queue head handoff를 worker thread에 전달하는 최종 user-facing 입력이다.
    prompt: String,
    // developer_instructions/service_name은 application prompt assembly가 정한 app-server thread metadata다.
    developer_instructions: String,
    service_name: String,
    // handoff_task는 notice, completion contract, refresh prompt가 같은 task를 가리키게 하는 연결 키이다.
    handoff_task: PlanningTaskHandoff,
    // launch 시점 lease identity와 frozen delivery target을 completion 전에 다시 검증한다.
    expected_lease: ParallelModeSlotLeaseSnapshot,
    continuation: Option<Box<crate::application::port::outbound::planning_authority_port::PlanningWorkerContinuationClaim>>,
}

// 스트림 이벤트는 순서대로 오지만, 최종 판단에는 "시작 전 실패", "실패 이벤트",
// confirmed completed terminal, "마지막 답변"을 한 번에 보존해야 한다.
#[derive(Debug, Clone, Default)]
struct ParallelDispatchWorkerStreamState {
    /*
     * started 여부와 failed-before-started 여부를 둘 다 보관한다. 같은 Failed 이벤트라도 thread가
     * 시작된 뒤의 실패는 running slot completion 실패이고, 시작 전 실패는 lease를 release할 수
     * 있는 unstarted-slot 실패로 처리해야 하기 때문이다.
     */
    saw_turn_started: bool,
    continuation_acknowledged: bool,
    saw_failed_before_turn_started: bool,
    saw_failed_event: bool,
    prepared_thread_id: Option<String>,
    started_turn_id: Option<String>,
    /*
     * A confirmed completed terminal is the only official-completion success entry. Even when
     * the app-server finishes response text, another terminal outcome cannot authorize an
     * authority-ledger completion contract.
     */
    turn_completed: Option<ParallelDispatchTurnCompleted>,
    terminal_receipt: Option<ConversationTurnTerminalReceipt>,
    runtime_projection: ConversationRuntimeEnvelopeProjection,
    // main reply는 official completion prompt의 증거 문맥으로 쓰되, slot 성공 판정 자체는 typed receipt가 맡는다.
    latest_main_reply: Option<String>,
}
#[derive(Debug, Clone)]
struct ParallelDispatchTurnCompleted {
    receipt: ConversationTurnTerminalReceipt,
}

impl ParallelDispatchTurnCompleted {
    fn from_receipt(receipt: ConversationTurnTerminalReceipt) -> Option<Self> {
        receipt
            .is_completed_and_confirmed()
            .then_some(Self { receipt })
    }
}

struct ParallelDispatchWorkerRunResult {
    notices: Vec<String>,
    worker_event_kind: ParallelModeControlPlaneWorkerEventKind,
}

struct ParallelDispatchWorkerSettlement {
    workspace_directory: String,
    automation_epoch_id: u64,
    task_id: String,
    task_title: String,
    expected_lease: ParallelModeSlotLeaseSnapshot,
    turn_service: ParallelModeTurnService,
    outer_tx: Sender<ParallelModeOrchestratorLoopEvent>,
}

struct ParallelDispatchOfficialCompletionOutcome {
    notices: Vec<String>,
    official_completion_refresh_succeeded: bool,
    awaiting_user: bool,
}

impl ParallelDispatchOfficialCompletionOutcome {
    fn failed(notices: Vec<String>) -> Self {
        Self {
            notices,
            official_completion_refresh_succeeded: false,
            awaiting_user: false,
        }
    }

    fn succeeded(notices: Vec<String>) -> Self {
        Self {
            notices,
            official_completion_refresh_succeeded: true,
            awaiting_user: false,
        }
    }

    fn awaiting_user(notices: Vec<String>) -> Self {
        Self {
            notices,
            official_completion_refresh_succeeded: false,
            awaiting_user: true,
        }
    }
}

impl ParallelDispatchWorkerRunResult {
    fn launch_failed(notices: Vec<String>) -> Self {
        Self {
            notices,
            worker_event_kind: ParallelModeControlPlaneWorkerEventKind::LaunchFailed,
        }
    }

    fn stream_failed(notices: Vec<String>) -> Self {
        Self {
            notices,
            worker_event_kind: ParallelModeControlPlaneWorkerEventKind::StreamFailed,
        }
    }

    fn completed(notices: Vec<String>) -> Self {
        Self {
            notices,
            worker_event_kind: ParallelModeControlPlaneWorkerEventKind::Completed,
        }
    }
}

fn spawn_parallel_dispatch_worker(
    request: ParallelDispatchWorkerRequest,
    worker_port: Arc<dyn ParallelAgentWorkerPort>,
    turn_service: ParallelModeTurnService,
    planning: PlanningServices,
    outer_tx: Sender<ParallelModeOrchestratorLoopEvent>,
) {
    let workspace_directory = request.planning_workspace_directory.clone();
    let automation_epoch_id = request.automation_epoch_id;
    let task_id = request.handoff_task.task_id.clone();
    let task_title = request.handoff_task.task_title.clone();
    let expected_lease = request.expected_lease.clone();
    let panic_settlement_service = turn_service.clone();
    // 스레드를 만들기 전에 센다. 커널을 내려도 되는지 볼 때 작업 스레드가 빠지지 않는다.
    let activity = turn_service.enter_dispatch_worker();
    thread::spawn(move || {
        let _activity = activity;
        /*
         * Background worker는 TUI event loop를 직접 만지지 않는다. 모든 결과는 notice message와
         * supervisor snapshot invalidation으로 되돌아가며, sender 실패는 이미 UI가 내려가는 중이라는
         * 의미라 worker thread 안에서 추가 복구를 시도하지 않는다.
         */
        settle_parallel_dispatch_worker(
            ParallelDispatchWorkerSettlement {
                workspace_directory,
                automation_epoch_id,
                task_id,
                task_title,
                expected_lease,
                turn_service: panic_settlement_service,
                outer_tx,
            },
            || {
                event_log::emit_lazy("parallel_worker_thread_started", || {
                    parallel_worker_thread_started_trace_payload(&request)
                });
                run_parallel_dispatch_worker(request, worker_port, turn_service, planning)
            },
        );
    });
}

fn settle_parallel_dispatch_worker<Work>(settlement: ParallelDispatchWorkerSettlement, work: Work)
where
    Work: FnOnce() -> ParallelDispatchWorkerRunResult,
{
    let ParallelDispatchWorkerSettlement {
        workspace_directory,
        automation_epoch_id,
        task_id,
        task_title,
        expected_lease,
        turn_service,
        outer_tx,
    } = settlement;
    let result = catch_redacted_worker_unwind(work).unwrap_or_else(|_| {
        let mut notices = vec![format!(
            "parallel worker failed unexpectedly / task: {task_title}"
        )];
        let settlement = catch_redacted_worker_unwind(|| {
            turn_service.settle_unexpected_worker_panic_for_lease(&expected_lease)
        });
        match settlement {
            Ok(settlement_notices) => notices.extend(settlement_notices),
            Err(_) => notices
                .push("parallel worker panic settlement also failed unexpectedly".to_string()),
        }
        ParallelDispatchWorkerRunResult::stream_failed(notices)
    });
    let completion =
        ParallelModeOrchestratorLoopEvent::WorkerEvent(ParallelModeControlPlaneWorkerEvent::new(
            workspace_directory,
            automation_epoch_id,
            task_id,
            task_title,
            result.worker_event_kind,
            result.notices,
        ));
    let _ = catch_redacted_worker_unwind(|| {
        let _ = outer_tx.send(completion);
    });
}

fn run_parallel_dispatch_worker(
    mut request: ParallelDispatchWorkerRequest,
    worker_port: Arc<dyn ParallelAgentWorkerPort>,
    turn_service: ParallelModeTurnService,
    planning: PlanningServices,
) -> ParallelDispatchWorkerRunResult {
    let turn_service = match turn_service.for_task_action(
        &request.planning_workspace_directory,
        &request.handoff_task.task_id,
    ) {
        Ok(service) => service,
        Err(error) => return ParallelDispatchWorkerRunResult::launch_failed(vec![error]),
    };

    // 배분한 뒤 epoch 가 닫혔으면(병렬 모드 끔, 커널 종료) 턴을 시작하지 않고 slot 을 돌려준다.
    // shortcut: 이 확인과 턴 시작 사이의 아주 짧은 틈은 남는다. 턴 시작을 epoch commit 안에 넣으려면 worker port 가
    // 시작 확인 callback 을 받아야 한다. 그 틈에서 시작한 턴은 끝난 뒤 epoch 확인에서 큐를 바꾸지 않는다.
    if !turn_service.automation_epoch_is_active(
        &request.planning_workspace_directory,
        request.automation_epoch_id,
    ) {
        if request.continuation.is_some() {
            return ParallelDispatchWorkerRunResult::launch_failed(vec![
                "답변 전달 전에 자동 실행이 중단됐습니다. 전달 불명 기록과 작업 공간을 보존합니다."
                    .into(),
            ]);
        }
        // lease 세대로 막는다. 늦은 작업 스레드가 새 epoch 가 다시 빌린 slot 을 돌려주면 안 된다.
        let _ = turn_service.finalize_stream_completion_for_lease(
            &request.expected_lease,
            false,
            true,
            true,
            true,
        );
        return ParallelDispatchWorkerRunResult::launch_failed(vec![format!(
            "parallel automation epoch closed before worker launch / task: {}",
            request.handoff_task.task_title
        )]);
    }
    if let Some(claim) = request.continuation.as_deref() {
        if let Err(notice) = turn_service
            .validate_worker_continuation_start(&request.planning_workspace_directory, claim)
        {
            return ParallelDispatchWorkerRunResult::launch_failed(vec![notice]);
        }
    } else {
        request.prompt = match turn_service.work_order_launch_prompt(
            &request.planning_workspace_directory,
            &request.expected_lease,
            &request.prompt,
        ) {
            Ok(prompt) => prompt,
            Err(failure) => {
                let mut notices = vec![failure.detail];
                // 중복 실행자는 먼저 claim한 worker의 미시작 lease도 건드리지 않는다.
                if !failure.preserve_lease
                    && let Some(notice) = turn_service
                        .release_unstarted_work_order_after_control(&request.expected_lease)
                {
                    notices.push(notice);
                }
                return ParallelDispatchWorkerRunResult::launch_failed(notices);
            }
        };
    }
    let (evidence_incoming_root, evidence_notice) = match turn_service
        .prepare_worker_evidence_incoming(
            &request.planning_workspace_directory,
            &request.expected_lease,
        ) {
        Ok(root) => (root, None),
        Err(_) => (
            None,
            Some(super::worker_evidence::EVIDENCE_PREPARATION_NOTICE.to_string()),
        ),
    };
    let (event_tx, event_rx) = conversation_stream_channel();
    let service_request = request.clone();
    event_log::emit_lazy("parallel_worker_stream_starting", || {
        parallel_worker_stream_starting_trace_payload(&request)
    });
    let stream_worker_port = worker_port.clone();
    let launch_turn_service = turn_service.clone();
    let service_thread = thread::spawn(move || {
        /*
         * ParallelAgentWorkerPort owns app-server execution. This outer worker keeps
         * the receiver side so it can reduce stream events while the isolated worker
         * is still running, then joins to capture transport-level errors.
         */
        catch_redacted_worker_unwind(|| {
            let start_authorization = super::worker_action::WorkerStartAuthorization {
                turn: launch_turn_service,
                workspace: service_request.planning_workspace_directory.clone(),
                epoch: service_request.automation_epoch_id,
                lease: service_request.expected_lease.clone(),
                continuation: service_request.continuation.clone(),
            };
            if let Some(claim) = service_request.continuation.as_deref() {
                stream_worker_port.run_isolated_resumed_thread_stream(
                    ParallelAgentWorkerResumeRequest {
                        cwd: &service_request.worktree_directory,
                        evidence_incoming_root: evidence_incoming_root.as_deref(),
                        thread_id: &claim.request.question.thread_id,
                        prompt: &service_request.prompt,
                        developer_instructions: &service_request.developer_instructions,
                        service_name: &service_request.service_name,
                    },
                    event_tx,
                    &start_authorization,
                )
            } else {
                stream_worker_port.run_authorized_isolated_new_thread_stream(
                    ParallelAgentWorkerStreamRequest {
                        engine: service_request.engine,
                        cwd: &service_request.worktree_directory,
                        evidence_incoming_root: evidence_incoming_root.as_deref(),
                        prompt: &service_request.prompt,
                        developer_instructions: &service_request.developer_instructions,
                        service_name: &service_request.service_name,
                    },
                    event_tx,
                    &start_authorization,
                )
            }
        })
    });

    let mut notices = evidence_notice.into_iter().collect::<Vec<_>>();
    let mut stream_state = ParallelDispatchWorkerStreamState::default();

    // TurnTerminal 또는 transport Failed 이후의 이벤트는 official completion 판단에 쓰지 않는다.
    // 워커 스레드 join은 별도로 수행해 스트림 포트 자체의 오류까지 notice로 남긴다.
    while let Ok(event) = event_rx.recv() {
        emit_parallel_worker_stream_event(&request, &event);
        sync_parallel_dispatch_worker_event(&turn_service, &request, &event, &mut stream_state)
            .into_iter()
            .for_each(|notice| notices.push(notice));
        if matches!(
            event,
            ConversationStreamEvent::TurnTerminal { .. } | ConversationStreamEvent::Failed { .. }
        ) {
            break;
        }
    }

    // Disconnect the bounded stream before joining. This converts any invalid
    // post-terminal producer send into a channel error instead of a blocked join.
    drop(event_rx);

    let mut producer_receipt = None;
    match service_thread.join() {
        Ok(Ok(Ok(receipt))) => {
            producer_receipt = Some(receipt);
            event_log::emit_lazy("parallel_worker_stream_joined", || {
                serde_json::json!({
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "result": "ok",
                    "saw_turn_started": stream_state.saw_turn_started,
                    "saw_failed_event": stream_state.saw_failed_event,
                    "turn_completed": stream_state.turn_completed.is_some(),
                })
            });
        }
        Ok(Ok(Err(error))) => {
            /*
             * A port error may happen after the event stream already emitted TurnTerminal
             * or Failed. Only synthesize a failure flag when the stream itself did not
             * provide a terminal event, otherwise finalize_stream_completion would double
             * count the failure class.
             */
            if !stream_state.saw_failed_event {
                stream_state.saw_failed_event = true;
                if !stream_state.saw_turn_started {
                    stream_state.saw_failed_before_turn_started = true;
                }
            }
            notices.push(format!(
                "parallel worker stream returned an error / task: {} / {error}",
                request.handoff_task.task_title
            ));
            event_log::emit_lazy("parallel_worker_stream_joined", || {
                serde_json::json!({
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "result": "error",
                    "error": error.to_string(),
                    "saw_turn_started": stream_state.saw_turn_started,
                    "saw_failed_event": stream_state.saw_failed_event,
                    "turn_completed": stream_state.turn_completed.is_some(),
                })
            });
        }
        Ok(Err(_)) | Err(_) => {
            /*
             * Panic is treated like a terminal stream failure, but we still preserve
             * saw_turn_started so the turn service can distinguish a dirty running
             * slot from a launch failure that can be released.
             */
            if !stream_state.saw_failed_event {
                stream_state.saw_failed_event = true;
                if !stream_state.saw_turn_started {
                    stream_state.saw_failed_before_turn_started = true;
                }
            }
            notices.push(format!(
                "parallel worker stream panicked / task: {}",
                request.handoff_task.task_title
            ));
            event_log::emit_lazy("parallel_worker_stream_joined", || {
                serde_json::json!({
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "result": "panic",
                    "saw_turn_started": stream_state.saw_turn_started,
                    "saw_failed_event": stream_state.saw_failed_event,
                    "turn_completed": stream_state.turn_completed.is_some(),
                })
            });
        }
    }

    match (&stream_state.terminal_receipt, &producer_receipt) {
        (Some(observed), Some(returned)) if observed == returned => {
            if !returned.is_completed_and_confirmed() {
                stream_state.saw_failed_event = true;
                if !stream_state.saw_turn_started {
                    stream_state.saw_failed_before_turn_started = true;
                }
            } else if stream_state.prepared_thread_id.as_deref()
                != Some(returned.thread_id.as_str())
                || stream_state.started_turn_id.as_deref() != Some(returned.turn_id.as_str())
            {
                stream_state.saw_failed_event = true;
                stream_state.turn_completed = None;
                notices.push(format!(
                    "parallel worker terminal receipt did not match prepared/started identity / task: {}",
                    request.handoff_task.task_title
                ));
            }
        }
        (Some(_), Some(_)) => {
            stream_state.saw_failed_event = true;
            if !stream_state.saw_turn_started {
                stream_state.saw_failed_before_turn_started = true;
            }
            notices.push(format!(
                "parallel worker terminal receipt did not match the producer result / task: {}",
                request.handoff_task.task_title
            ));
        }
        (None, Some(returned)) => {
            stream_state.saw_failed_event = true;
            if !stream_state.saw_turn_started {
                stream_state.saw_failed_before_turn_started = true;
            }
            notices.push(format!(
                "parallel worker stream ended without a terminal receipt event / task: {} / producer terminal: {} / delivery: {:?}",
                request.handoff_task.task_title,
                returned.status_error_summary(),
                returned.application_delivery
            ));
        }
        (Some(_), None) | (None, None) => {}
    }

    // 채널이 정상 종료돼도 완료 이벤트가 없으면 슬롯은 실패로 닫아야 한다. 그래야
    // 병렬 supervisor가 같은 worktree를 성공 슬롯으로 오인하지 않는다.
    if !stream_state.saw_failed_event && stream_state.turn_completed.is_none() {
        stream_state.saw_failed_event = true;
        if !stream_state.saw_turn_started {
            stream_state.saw_failed_before_turn_started = true;
        }
        notices.push(format!(
            "parallel worker stream ended without a confirmed completed terminal / task: {}",
            request.handoff_task.task_title
        ));
    }

    if request.continuation.is_some() && !stream_state.continuation_acknowledged {
        notices.push(
            "답변 전달 ACK를 확정하지 못했습니다. 같은 답변을 자동 재전송하지 않습니다.".into(),
        );
        return ParallelDispatchWorkerRunResult::stream_failed(notices);
    }
    if !stream_state.saw_failed_event {
        match turn_service.preserve_worker_awaiting_user(
            &request.planning_workspace_directory,
            &request.expected_lease,
        ) {
            Ok(true) => {
                notices.push(
                    "사용자 답변을 기다리며 같은 작업 스레드와 작업 공간을 보존합니다.".into(),
                );
                return ParallelDispatchWorkerRunResult::completed(notices);
            }
            Ok(false) => {}
            Err(notice) => {
                notices.push(notice);
                return ParallelDispatchWorkerRunResult::stream_failed(notices);
            }
        }
    }

    let completion = turn_service.finalize_stream_completion_for_lease(
        &request.expected_lease,
        stream_state.saw_turn_started,
        stream_state.saw_failed_before_turn_started,
        stream_state.saw_failed_event,
        stream_state.saw_failed_event && stream_state.turn_completed.is_none(),
    );
    if let Some(notice) = completion.runtime_notice {
        notices.push(notice);
    }
    event_log::emit_lazy("parallel_worker_stream_finalized", || {
        serde_json::json!({
            "worktree": &request.worktree_directory,
            "task_id": &request.handoff_task.task_id,
            "saw_turn_started": stream_state.saw_turn_started,
            "saw_failed_before_turn_started": stream_state.saw_failed_before_turn_started,
            "saw_failed_event": stream_state.saw_failed_event,
            "turn_completed": stream_state.turn_completed.is_some(),
            "invalidate_supervisor_snapshot": completion.invalidate_supervisor_snapshot,
        })
    });

    if stream_state.saw_failed_event {
        /*
         * Once any stream failure is observed, do not attempt official completion refresh.
         * The planning ledger must not record an authoritative completion for a slot whose
         * app-server turn did not reach a clean terminal success.
         */
        return if stream_state.saw_failed_before_turn_started {
            ParallelDispatchWorkerRunResult::launch_failed(notices)
        } else {
            ParallelDispatchWorkerRunResult::stream_failed(notices)
        };
    }

    let Some(turn_completed) = stream_state.turn_completed else {
        /*
         * This branch is defensive after the generic missing-completion failure above.
         * Keeping it explicit protects future changes that might add non-failed terminal
         * events without an official completion contract.
         */
        turn_service.mark_official_completion_failed_for_lease(
            &request.expected_lease,
            "parallel worker stream ended without a confirmed completed terminal",
        );
        return ParallelDispatchWorkerRunResult::stream_failed(notices);
    };

    let official_completion = run_parallel_dispatch_official_completion(
        &request,
        &turn_service,
        &planning,
        &turn_completed,
        stream_state.latest_main_reply.as_deref(),
    );
    notices.extend(official_completion.notices);
    if official_completion.awaiting_user {
        // Keep the same worker thread/worktree available for a human answer. This
        // terminal turn does not archive the thread or reserve official refresh.
        ParallelDispatchWorkerRunResult::completed(notices)
    } else if official_completion.official_completion_refresh_succeeded {
        let archive_guard = turn_service.acquire_completion_action(
            &request.planning_workspace_directory,
            &request.expected_lease,
        );
        let Ok(archive_guard) = archive_guard else {
            return ParallelDispatchWorkerRunResult::completed(notices);
        };
        if archive_guard.validate().is_err() {
            return ParallelDispatchWorkerRunResult::completed(notices);
        }
        if let Err(_error) = worker_port.archive_completed_isolated_thread(
            &request.worktree_directory,
            &turn_completed.receipt.thread_id,
        ) {
            notices.push("완료 스레드의 보관 처리를 확인하지 못했습니다.".into());
        }
        ParallelDispatchWorkerRunResult::completed(notices)
    } else {
        ParallelDispatchWorkerRunResult::stream_failed(notices)
    }
}

fn emit_parallel_worker_stream_event(
    request: &ParallelDispatchWorkerRequest,
    event: &ConversationStreamEvent,
) {
    match event {
        ConversationStreamEvent::ThreadPrepared {
            thread_id,
            title,
            cwd,
            ..
        } => event_log::emit_lazy("parallel_worker_stream_event", || {
            serde_json::json!({
                "event": "thread_prepared",
                "worktree": &request.worktree_directory,
                "task_id": &request.handoff_task.task_id,
                "thread_id": thread_id,
                "title": title,
                "cwd": cwd,
            })
        }),
        ConversationStreamEvent::TurnStarted { turn_id, .. } => {
            event_log::emit_lazy("parallel_worker_stream_event", || {
                serde_json::json!({
                    "event": "turn_started",
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "turn_id": turn_id,
                })
            })
        }
        ConversationStreamEvent::AgentMessageCompleted {
            item_id,
            phase,
            text,
        } => event_log::emit_lazy("parallel_worker_stream_event", || {
            parallel_worker_agent_message_completed_trace_payload(request, item_id, phase, text)
        }),
        ConversationStreamEvent::TurnTerminal { receipt } => {
            event_log::emit_lazy("parallel_worker_stream_event", || {
                serde_json::json!({
                    "event": "turn_terminal",
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "thread_id": &receipt.thread_id,
                    "turn_id": &receipt.turn_id,
                    "outcome": receipt.outcome.status_label(),
                    "application_delivery": format!("{:?}", receipt.application_delivery),
                    "changed_planning_file_paths": &receipt.observations.changed_planning_file_paths,
                })
            })
        }
        ConversationStreamEvent::Failed { message } => {
            event_log::emit_lazy("parallel_worker_stream_event", || {
                serde_json::json!({
                    "event": "failed",
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "message": message,
                })
            })
        }
        _ => {}
    }
}

fn sync_parallel_dispatch_worker_event(
    turn_service: &ParallelModeTurnService,
    request: &ParallelDispatchWorkerRequest,
    event: &ConversationStreamEvent,
    stream_state: &mut ParallelDispatchWorkerStreamState,
) -> Vec<String> {
    let mut notices = Vec::new();
    if let ConversationStreamEvent::ThreadPrepared { cwd, thread_id, .. } = event
        && (cwd != &request.expected_lease.worktree_path
            || request
                .continuation
                .as_deref()
                .is_some_and(|claim| thread_id != &claim.request.question.thread_id))
    {
        stream_state.saw_failed_event = true;
        stream_state.saw_failed_before_turn_started = true;
        notices.push(format!(
            "parallel worker applied cwd did not match the leased worktree / task: {}",
            request.handoff_task.task_title
        ));
        return notices;
    }

    stream_state.runtime_projection.apply_event(event);
    if let Some(rejection) = stream_state.runtime_projection.last_rejection.take() {
        stream_state.saw_failed_event = true;
        if !stream_state.saw_turn_started {
            stream_state.saw_failed_before_turn_started = true;
        }
        let rejection = match rejection {
            ConversationRuntimeEnvelopeProjectionRejection::EnvelopeNotPrepared => {
                "envelope not prepared"
            }
            ConversationRuntimeEnvelopeProjectionRejection::Observation(_) => {
                "correlation mismatch"
            }
        };
        notices.push(format!(
            "parallel worker runtime envelope projection was rejected ({rejection}) / task: {}",
            request.handoff_task.task_title
        ));
    }

    if let Some(claim) = request.continuation.as_deref() {
        if let ConversationStreamEvent::TurnStarted { turn_id, .. } = event {
            if stream_state.saw_failed_event
                || stream_state.prepared_thread_id.as_deref()
                    != Some(claim.request.question.thread_id.as_str())
            {
                stream_state.saw_failed_event = true;
                stream_state.saw_failed_before_turn_started = true;
                return notices;
            }
            match turn_service.acknowledge_worker_continuation(
                &request.planning_workspace_directory,
                claim,
                &claim.request.question.thread_id,
                turn_id,
            ) {
                Ok(()) => stream_state.continuation_acknowledged = true,
                Err(notice) => {
                    stream_state.saw_failed_event = true;
                    stream_state.saw_failed_before_turn_started = true;
                    notices.push(notice);
                    return notices;
                }
            }
        }
        if !stream_state.continuation_acknowledged {
            if let ConversationStreamEvent::ThreadPrepared { thread_id, .. } = event {
                stream_state.prepared_thread_id = Some(thread_id.clone());
            }
            // Unknown owns the persisted session label until the ACK transaction succeeds.
            return notices;
        }
    }

    let outcome = turn_service.sync_stream_event_for_lease(&request.expected_lease, event);
    stream_state.saw_turn_started |= outcome.turn_started_observed;
    if let Some(notice) = outcome.runtime_notice {
        notices.push(notice);
    }

    match event {
        ConversationStreamEvent::ThreadPrepared { thread_id, .. } => {
            stream_state.prepared_thread_id = Some(thread_id.clone());
        }
        ConversationStreamEvent::TurnStarted { turn_id, .. } => {
            stream_state.started_turn_id = Some(turn_id.clone());
        }
        ConversationStreamEvent::AgentMessageCompleted { text, .. } => {
            let text = text.trim();
            if !text.is_empty() {
                /*
                 * Keep the latest non-empty completed assistant message. Hidden parallel
                 * workers may emit intermediate assistant messages, but the completion
                 * refresh prompt should use the final answer as the operator-facing proof.
                 */
                stream_state.latest_main_reply = Some(text.to_string());
            }
        }
        ConversationStreamEvent::TurnTerminal { receipt } => {
            /*
             * changed_planning_file_paths is copied out before the loop stops because the
             * receiver exits on TurnTerminal. Later stream noise should not alter the
             * official completion validation summary for this slot.
             */
            stream_state.terminal_receipt = Some(receipt.clone());
            let runtime_ready = stream_state
                .runtime_projection
                .runtime_envelope
                .as_ref()
                .is_some_and(|envelope| envelope.turn_request.is_some());
            let runtime_gap = stream_state
                .runtime_projection
                .runtime_envelope
                .as_ref()
                .is_some_and(|envelope| envelope.projection_gap.is_some());
            if !runtime_ready {
                stream_state.saw_failed_event = true;
                notices.push(format!(
                    "parallel worker terminal arrived without a prepared runtime envelope and turn request / task: {}",
                    request.handoff_task.task_title
                ));
            } else if runtime_gap {
                stream_state.saw_failed_event = true;
                notices.push(format!(
                    "parallel worker runtime envelope has an observation gap / task: {}",
                    request.handoff_task.task_title
                ));
            } else if receipt.is_completed_and_confirmed() {
                stream_state.turn_completed =
                    ParallelDispatchTurnCompleted::from_receipt(receipt.clone());
            } else {
                stream_state.saw_failed_event = true;
                if !stream_state.saw_turn_started {
                    stream_state.saw_failed_before_turn_started = true;
                }
                notices.push(format!(
                    "parallel worker terminal outcome was not confirmed completed / task: {} / {} / delivery: {:?}",
                    request.handoff_task.task_title,
                    receipt.status_error_summary(),
                    receipt.application_delivery
                ));
            }
        }
        ConversationStreamEvent::Failed { .. } => {
            stream_state.saw_failed_event = true;
            if !stream_state.saw_turn_started {
                stream_state.saw_failed_before_turn_started = true;
            }
        }
        _ => {}
    }

    notices
}

fn run_parallel_dispatch_official_completion(
    request: &ParallelDispatchWorkerRequest,
    turn_service: &ParallelModeTurnService,
    planning: &PlanningServices,
    turn_completed: &ParallelDispatchTurnCompleted,
    latest_main_reply: Option<&str>,
) -> ParallelDispatchOfficialCompletionOutcome {
    let mut notices = Vec::new();
    let completion_guard = match turn_service.acquire_completion_action(
        &request.planning_workspace_directory,
        &request.expected_lease,
    ) {
        Ok(guard) => guard,
        Err(error) => {
            return ParallelDispatchOfficialCompletionOutcome::failed(vec![error.to_string()]);
        }
    };
    if let Err(error) = completion_guard.validate() {
        return ParallelDispatchOfficialCompletionOutcome::failed(vec![error.to_string()]);
    }
    if !turn_completed.receipt.is_completed_and_confirmed() {
        turn_service.mark_official_completion_failed_for_lease(
            &request.expected_lease,
            "parallel official completion rejected a non-confirmed terminal receipt",
        );
        return ParallelDispatchOfficialCompletionOutcome::failed(vec![format!(
            "parallel official completion rejected a non-confirmed terminal receipt / task: {}",
            request.handoff_task.task_title
        )]);
    }
    if !turn_service.automation_epoch_is_active(
        &request.planning_workspace_directory,
        request.automation_epoch_id,
    ) {
        turn_service.mark_official_completion_failed_for_lease(
            &request.expected_lease,
            ParallelModeAgentSessionDetailSnapshot::EPOCH_CLOSED_BEFORE_COMPLETION,
        );
        return ParallelDispatchOfficialCompletionOutcome::failed(vec![format!(
            "parallel official completion paused after mode was disabled / task: {}",
            request.handoff_task.task_title
        )]);
    }
    match turn_service.preserve_worker_awaiting_user(
        &request.planning_workspace_directory,
        &request.expected_lease,
    ) {
        Ok(false) => {}
        Ok(true) => {
            return ParallelDispatchOfficialCompletionOutcome::awaiting_user(vec![
                "사용자 답변 또는 전달 확인을 기다리는 작업은 공식 완료하지 않습니다.".into(),
            ]);
        }
        Err(notice) => return ParallelDispatchOfficialCompletionOutcome::failed(vec![notice]),
    }
    event_log::emit_lazy("parallel_official_completion_started", || {
        parallel_official_completion_started_trace_payload(
            request,
            turn_completed,
            latest_main_reply,
        )
    });

    // Commit preparation must not consume a durable refresh order. A blocked filter,
    // empty result, or ref race leaves the slot inspectable without creating an order gap.
    let host_commit = match turn_service.prepare_host_owned_worker_commit(&request.expected_lease) {
        Ok(outcome) => outcome,
        Err(error) => {
            let detail = format!("host-owned parallel worker commit failed: {error}");
            turn_service
                .mark_official_completion_failed_for_lease(&request.expected_lease, &detail);
            event_log::emit_lazy("parallel_worker_host_commit_blocked", || {
                serde_json::json!({
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "detail": &detail,
                })
            });
            return ParallelDispatchOfficialCompletionOutcome::failed(vec![detail]);
        }
    };
    let commit_action = match host_commit.disposition {
        ParallelWorkerCommitDisposition::Created => "created",
        ParallelWorkerCommitDisposition::Existing => "accepted_existing",
    };
    notices.push(format!(
        "host-owned worker commit {commit_action} / commit: {}",
        host_commit.commit_sha
    ));
    event_log::emit_lazy("parallel_worker_host_commit_prepared", || {
        serde_json::json!({
            "worktree": &request.worktree_directory,
            "task_id": &request.handoff_task.task_id,
            "commit_action": commit_action,
            "commit_sha": &host_commit.commit_sha,
        })
    });
    if !turn_service.automation_epoch_is_active(
        &request.planning_workspace_directory,
        request.automation_epoch_id,
    ) {
        turn_service.mark_official_completion_failed_for_lease(
            &request.expected_lease,
            ParallelModeAgentSessionDetailSnapshot::EPOCH_CLOSED_AFTER_HOST_COMMIT,
        );
        notices.push(format!(
            "parallel official completion paused after host commit / task: {}",
            request.handoff_task.task_title
        ));
        return ParallelDispatchOfficialCompletionOutcome::failed(notices);
    }

    let continuation = turn_service.automatic_completion_continuation(
        &request.planning_workspace_directory,
        Some(request.automation_epoch_id),
        None,
    );
    match turn_service.verify_host_commit_for_official_completion(
        &request.planning_workspace_directory,
        &request.expected_lease,
        &host_commit.commit_sha,
        &turn_completed.receipt.turn_id,
        continuation.clone(),
    ) {
        Ok(AutomaticTaskVerificationOutcome::NotApplicable) => {}
        Ok(AutomaticTaskVerificationOutcome::Finished { receipts }) => {
            notices.push(format!(
                "호스트 검증 결과 {}건을 저장했습니다.",
                receipts.len()
            ));
        }
        Ok(AutomaticTaskVerificationOutcome::AwaitingUser { .. }) => {
            return with_verification_commit(continuation.as_ref(), || {
                match turn_service.preserve_worker_awaiting_user(
                    &request.planning_workspace_directory,
                    &request.expected_lease,
                ) {
                    Ok(true) => {
                        notices
                            .push("호스트 검증 실패가 누적되어 사용자 답변을 기다립니다.".into());
                        ParallelDispatchOfficialCompletionOutcome::awaiting_user(notices)
                    }
                    Ok(false) => ParallelDispatchOfficialCompletionOutcome::failed(vec![
                        "호스트 검증 뒤 사용자 대기 상태를 확인하지 못해 작업 공간을 보존합니다."
                            .into(),
                    ]),
                    Err(detail) => ParallelDispatchOfficialCompletionOutcome::failed(vec![detail]),
                }
            })
            .unwrap_or_else(|| ParallelDispatchOfficialCompletionOutcome::failed(Vec::new()));
        }
        Err(detail) => {
            return with_verification_commit(continuation.as_ref(), || {
                // Preserve a human transition only while the completion still owns its
                // epoch. Cancellation wins before either the read or the session write.
                if turn_service
                    .preserve_worker_awaiting_user(
                        &request.planning_workspace_directory,
                        &request.expected_lease,
                    )
                    .unwrap_or(false)
                {
                    notices.push("사용자 답변을 기다리며 작업 공간을 보존합니다.".into());
                    return ParallelDispatchOfficialCompletionOutcome::awaiting_user(notices);
                }
                turn_service
                    .mark_official_completion_failed_for_lease(&request.expected_lease, &detail);
                notices.push(detail);
                ParallelDispatchOfficialCompletionOutcome::failed(notices)
            })
            .unwrap_or_else(|| ParallelDispatchOfficialCompletionOutcome::failed(Vec::new()));
        }
    }

    let latest_main_reply = latest_main_reply
        .filter(|reply| !reply.trim().is_empty())
        .unwrap_or(
            "parallel worker completed terminal was captured, but no final text response was recorded",
        );
    let validation_summary = parallel_dispatch_validation_summary(
        &turn_completed
            .receipt
            .observations
            .changed_planning_file_paths,
    );

    // Reserve and capture under the same epoch used by Host verification. Cancellation
    // either wins before every bounded write, or waits for this accepted capture to finish.
    // Do not recheck is_current or acquire an epoch permit inside this commit guard.
    let capture = with_verification_commit(continuation.as_ref(), || {
        let refresh_order = match turn_service
            .reserve_official_completion_refresh_order_for_lease(&request.expected_lease)
        {
            Ok(Some(order)) => order,
            Ok(None) => {
                return Err(ParallelDispatchOfficialCompletionOutcome::failed(vec![
                    format!(
                        "parallel worker completion skipped official refresh because no running slot lease was found / task: {}",
                        request.handoff_task.task_title
                    ),
                ]));
            }
            Err(error) => {
                turn_service
                    .mark_official_completion_failed_for_lease(&request.expected_lease, &error);
                return Err(ParallelDispatchOfficialCompletionOutcome::failed(vec![
                    format!(
                        "parallel worker completion could not reserve official refresh order / task: {} / {error}",
                        request.handoff_task.task_title
                    ),
                ]));
            }
        };
        let completion_report = match turn_service.begin_official_completion_for_lease(
            &request.expected_lease,
            &turn_completed.receipt.turn_id,
            Some(refresh_order),
            Some(latest_main_reply),
            Some(&validation_summary),
        ) {
            Ok(Some(report)) => report,
            Ok(None) => {
                return Err(ParallelDispatchOfficialCompletionOutcome::failed(vec![
                    format!(
                        "parallel worker completion had no running slot to report / task: {}",
                        request.handoff_task.task_title
                    ),
                ]));
            }
            Err(error) => {
                turn_service
                    .mark_official_completion_failed_for_lease(&request.expected_lease, &error);
                return Err(ParallelDispatchOfficialCompletionOutcome::failed(vec![
                    format!(
                        "parallel worker completion capture failed / task: {} / {error}",
                        request.handoff_task.task_title
                    ),
                ]));
            }
        };
        let refreshing_notice =
            turn_service.mark_official_completion_refreshing_for_lease(&request.expected_lease);
        Ok((refresh_order, completion_report, refreshing_notice))
    });
    let (refresh_order, completion_report, refreshing_notice) = match capture {
        Some(Ok(captured)) => captured,
        Some(Err(outcome)) => return outcome,
        None => {
            notices.push("자동 완료 처리가 중단되어 공식 완료 기록을 만들지 않았습니다.".into());
            return ParallelDispatchOfficialCompletionOutcome::failed(notices);
        }
    };
    if let Some(notice) = refreshing_notice {
        notices.push(notice);
    }

    // 갱신은 오래 걸리므로 epoch 잠금을 쥐지 않는다. 대신 epoch 에 묶인 permit 으로 결과를 적용한다. 갱신 중에
    // epoch 가 닫히면(병렬 모드 끔, 커널 종료) 결과를 planning 큐에 적용하지 않는다.
    let Ok(refresh_permit) = turn_service.automation_epoch_continuation_permit(
        &request.planning_workspace_directory,
        request.automation_epoch_id,
    ) else {
        notices.push(format!(
            "parallel official completion paused before planning refresh / task: {}",
            request.handoff_task.task_title
        ));
        return ParallelDispatchOfficialCompletionOutcome::failed(notices);
    };

    let worker_request = PlanningOfficialCompletionRefreshRequest {
        /*
         * The refresh worker runs against the planning authority root, not the slot worktree.
         * Slot output is already captured in the completion contract; authority mutation must
         * happen in the canonical workspace so parallel workers converge on one ledger.
         */
        workspace_directory: &request.planning_workspace_directory,
        parent_thread_id: None,
        latest_user_message: None,
        latest_main_reply,
        previous_handoff_task: Some(&request.handoff_task),
        contract: &completion_report,
    };

    let worker_outcome = match &refresh_permit {
        Some(permit) => planning
            .worker
            .refresh_queue_from_official_completion_with_permit(worker_request, permit),
        None => planning
            .worker
            .refresh_queue_from_official_completion(worker_request),
    };

    if !turn_service.automation_epoch_is_active(
        &request.planning_workspace_directory,
        request.automation_epoch_id,
    ) {
        notices.push(format!(
            "parallel delivery paused after planning refresh / task: {}",
            request.handoff_task.task_title
        ));
        return ParallelDispatchOfficialCompletionOutcome::failed(notices);
    }

    match turn_service.preserve_worker_awaiting_user(
        &request.planning_workspace_directory,
        &request.expected_lease,
    ) {
        Ok(false) => {}
        Ok(true) => {
            return ParallelDispatchOfficialCompletionOutcome::failed(vec![
                "갱신 중 사용자 답변 대기가 확인되어 작업 공간을 보존했습니다.".into(),
            ]);
        }
        Err(notice) => return ParallelDispatchOfficialCompletionOutcome::failed(vec![notice]),
    }

    let outcome = match worker_outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            let detail = format!("parallel official completion refresh failed: {error}");
            turn_service
                .mark_official_completion_failed_for_lease(&request.expected_lease, &detail);
            event_log::emit_lazy("parallel_official_completion_failed", || {
                serde_json::json!({
                    "planning_workspace": &request.planning_workspace_directory,
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "refresh_order": refresh_order,
                    "detail": &detail,
                })
            });
            return ParallelDispatchOfficialCompletionOutcome::failed(vec![detail]);
        }
    };

    // A repair request or blocked runtime projection means the authority file is not safe for
    // auto-follow even if the worker itself produced a valid completed terminal receipt.
    if outcome.repair_request.is_some() || outcome.runtime_projection.blocks_auto_follow() {
        let detail = outcome
            .runtime_projection
            .preview_detail()
            .unwrap_or("parallel official completion refresh requires planning repair")
            .to_string();
        turn_service.mark_official_completion_failed_for_lease(&request.expected_lease, &detail);
        event_log::emit_lazy("parallel_official_completion_blocked", || {
            serde_json::json!({
                "planning_workspace": &request.planning_workspace_directory,
                "worktree": &request.worktree_directory,
                "task_id": &request.handoff_task.task_id,
                "refresh_order": refresh_order,
                "blocked_reason": detail,
                "worker_summary": outcome.worker_summary,
            })
        });
        notices.push(format!(
            "parallel official completion refresh blocked / task: {} / {detail}",
            request.handoff_task.task_title
        ));
        return ParallelDispatchOfficialCompletionOutcome::failed(notices);
    }

    if !matches!(
        outcome.runtime_projection.workspace_status(),
        PlanningRuntimeWorkspaceStatus::ReadyNoTask | PlanningRuntimeWorkspaceStatus::ReadyWithTask
    ) {
        /*
         * A non-ready projection after refresh means the worker may have changed files but
         * the runtime cannot safely choose a next queue head. Marking official completion
         * failed keeps auto-follow from chaining on top of unavailable planning state.
         */
        let detail = "parallel official completion refresh left planning unavailable";
        turn_service.mark_official_completion_failed_for_lease(&request.expected_lease, detail);
        event_log::emit_lazy("parallel_official_completion_blocked", || {
            serde_json::json!({
                "planning_workspace": &request.planning_workspace_directory,
                "worktree": &request.worktree_directory,
                "task_id": &request.handoff_task.task_id,
                "refresh_order": refresh_order,
                "blocked_reason": detail,
                "worker_summary": outcome.worker_summary,
            })
        });
        notices.push(format!(
            "parallel official completion refresh blocked / task: {} / {detail}",
            request.handoff_task.task_title
        ));
        return ParallelDispatchOfficialCompletionOutcome::failed(notices);
    }

    let authority_refresh_outcome = outcome
        .worker_summary
        .as_deref()
        .map(|summary| format!("official ledger refresh succeeded: {summary}"))
        .unwrap_or_else(|| "official ledger refresh succeeded".to_string());
    let finalize_outcome = turn_service.finalize_official_completion_success_for_epoch_and_lease(
        &request.expected_lease,
        &request.planning_workspace_directory,
        request.automation_epoch_id,
        &authority_refresh_outcome,
    );
    match finalize_outcome {
        ParallelOfficialCompletionFinalizeOutcome::Durable {
            notices: finalize_notices,
            proof,
            ..
        } => {
            notices.extend(finalize_notices);
            event_log::emit_lazy("parallel_official_completion_succeeded", || {
                serde_json::json!({
                    "planning_workspace": &request.planning_workspace_directory,
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "refresh_order": refresh_order,
                    "authority_refresh_outcome": authority_refresh_outcome,
                    "durable_proof": proof.label(),
                    "notice_count": notices.len(),
                })
            });
            ParallelDispatchOfficialCompletionOutcome::succeeded(notices)
        }
        ParallelOfficialCompletionFinalizeOutcome::Failed {
            notices: finalize_notices,
            stage,
        } => {
            notices.extend(finalize_notices);
            if stage == ParallelOfficialCompletionFinalizeFailureStage::CommitReadyPersistence {
                turn_service.mark_official_completion_failed_for_lease(
                    &request.expected_lease,
                    "official completion could not persist the durable commit-ready state",
                );
            }
            notices.push(format!(
                "parallel official completion finalization failed / task: {} / stage: {}",
                request.handoff_task.task_title,
                stage.label()
            ));
            event_log::emit_lazy("parallel_official_completion_failed", || {
                serde_json::json!({
                    "planning_workspace": &request.planning_workspace_directory,
                    "worktree": &request.worktree_directory,
                    "task_id": &request.handoff_task.task_id,
                    "refresh_order": refresh_order,
                    "authority_refresh_outcome": authority_refresh_outcome,
                    "failure_stage": stage.label(),
                    "notice_count": notices.len(),
                })
            });
            ParallelDispatchOfficialCompletionOutcome::failed(notices)
        }
    }
}

fn parallel_official_completion_started_trace_payload(
    request: &ParallelDispatchWorkerRequest,
    turn_completed: &ParallelDispatchTurnCompleted,
    latest_main_reply: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "planning_workspace": &request.planning_workspace_directory,
        "worktree": &request.worktree_directory,
        "task_id": &request.handoff_task.task_id,
        "task_title": &request.handoff_task.task_title,
        "turn_id": &turn_completed.receipt.turn_id,
        "changed_planning_file_paths": &turn_completed.receipt.observations.changed_planning_file_paths,
        "latest_main_reply_chars": latest_main_reply.map(|reply| reply.chars().count()),
    })
}

fn parallel_dispatch_validation_summary(changed_planning_file_paths: &[String]) -> String {
    if changed_planning_file_paths.is_empty() {
        /*
         * Empty change sets are still valid completion evidence. The summary must say that
         * explicitly so downstream official-completion prompts do not infer a missing
         * validation step from the absence of file paths.
         */
        return "parallel worker completed without planning file changes".to_string();
    }

    format!(
        "parallel worker completed with planning file changes: {}",
        changed_planning_file_paths.join(", ")
    )
}

fn parallel_worker_stream_starting_trace_payload(
    request: &ParallelDispatchWorkerRequest,
) -> serde_json::Value {
    serde_json::json!({
        "worktree": &request.worktree_directory,
        "task_id": &request.handoff_task.task_id,
        "task_title": &request.handoff_task.task_title,
        "service_name": &request.service_name,
        "prompt_chars": request.prompt.chars().count(),
        "developer_instructions_chars": request.developer_instructions.chars().count(),
    })
}

fn parallel_worker_thread_started_trace_payload(
    request: &ParallelDispatchWorkerRequest,
) -> serde_json::Value {
    serde_json::json!({
        "planning_workspace": &request.planning_workspace_directory,
        "worktree": &request.worktree_directory,
        "epoch_id": request.automation_epoch_id,
        "task_id": &request.handoff_task.task_id,
        "task_title": &request.handoff_task.task_title,
        "service_name": &request.service_name,
        "prompt_chars": request.prompt.chars().count(),
        "developer_instructions_chars": request.developer_instructions.chars().count(),
    })
}

fn parallel_worker_agent_message_completed_trace_payload(
    request: &ParallelDispatchWorkerRequest,
    item_id: &str,
    phase: &Option<String>,
    text: &str,
) -> serde_json::Value {
    serde_json::json!({
        "event": "agent_message_completed",
        "worktree": &request.worktree_directory,
        "task_id": &request.handoff_task.task_id,
        "item_id": item_id,
        "phase": phase,
        "text_chars": text.chars().count(),
    })
}

#[cfg(test)]
mod tests {
    mod automatic_verification;
    mod continuation;
    mod worker_evidence;

    use super::{
        ParallelDispatchOfficialCompletionOutcome, ParallelDispatchTurnCompleted,
        ParallelDispatchWorkerRequest, ParallelDispatchWorkerRunResult,
        ParallelDispatchWorkerSettlement, ParallelDispatchWorkerStreamState,
        ParallelModeDispatchExecutionContext, dispatch_parallel_queue_pool,
        emit_parallel_worker_stream_event, parallel_dispatch_validation_summary,
        parallel_official_completion_started_trace_payload,
        parallel_runtime_event_for_dispatch_trigger,
        parallel_worker_agent_message_completed_trace_payload,
        parallel_worker_stream_starting_trace_payload,
        parallel_worker_thread_started_trace_payload, run_parallel_dispatch_official_completion,
        run_parallel_dispatch_worker, settle_parallel_dispatch_worker,
        sync_parallel_dispatch_worker_event,
    };
    use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
    use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
    use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
    use crate::application::port::conversation_stream::ConversationStreamEvent;
    use crate::application::port::outbound::github_automation_port::{
        GithubAutomationCapabilities, GithubAutomationPort, GithubAutomationPullRequest,
        GithubRepositoryVisibility,
    };
    use crate::application::port::outbound::parallel_agent_profile_repository_port::ParallelAgentProfileRepositoryPort;
    use crate::application::port::outbound::parallel_agent_worker_port::{
        ParallelAgentWorkerPort, ParallelAgentWorkerStreamRequest,
    };
    use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
    use crate::application::service::parallel_agent_profile::ParallelAgentProfileService;
    use crate::application::service::parallel_mode::turn::ParallelModeTurnService;
    use crate::application::service::parallel_mode::{
        ParallelModeAutomationGuard, ParallelModeOrchestratorLoopEvent, ParallelModeService,
    };
    use crate::application::service::planning::{PlanningServices, PlanningTaskHandoff};
    use crate::domain::parallel_mode::{
        ParallelModeAutomationTrigger, ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot,
        ParallelModeCapabilityState, ParallelModeControlPlaneWorkerEventKind,
        ParallelModeDeliveryTargetSnapshot, ParallelModeRepositoryVisibility,
        ParallelModeRuntimeEvent, ParallelModeSlotLeaseRequest, ParallelModeSlotLeaseSnapshot,
        ParallelModeSlotLeaseState,
    };
    use crate::domain::turn_terminal::{
        ConversationTurnApplicationDelivery, ConversationTurnApplicationDeliveryFailure,
        ConversationTurnError, ConversationTurnTerminalOutcome, ConversationTurnTerminalReceipt,
        ConversationTurnTerminalUncertainty,
    };
    use crate::test_utils::json_payload_contains;
    use anyhow::{Result, anyhow};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct NoopGithubAutomationPort;

    struct FailingParallelAgentProfileRepository;

    impl ParallelAgentProfileRepositoryPort for FailingParallelAgentProfileRepository {
        fn load_profile_config_json(&self, _workspace_dir: &str) -> Result<Option<String>> {
            Err(anyhow!("profile repository rejected an unsafe path"))
        }

        fn save_profile_config_json(&self, _workspace_dir: &str, _body: &str) -> Result<()> {
            Err(anyhow!("profile repository is read-only"))
        }
    }

    impl GithubAutomationPort for NoopGithubAutomationPort {
        fn inspect_capabilities(&self, _repo_root: &str) -> GithubAutomationCapabilities {
            GithubAutomationCapabilities::new(
                ready_capability(ParallelModeCapabilityKey::PushRemote),
                ready_capability(ParallelModeCapabilityKey::GhBinary),
                ready_capability(ParallelModeCapabilityKey::GhAuth),
            )
        }

        fn credential_redacted_push_url_for_remote(
            &self,
            _repo_root: &str,
            _push_remote: &str,
        ) -> Result<String> {
            Ok("https://github.com/RefinedStone/codex-exec-loop.git".to_string())
        }

        fn repository_identity_for_push_url(
            &self,
            _repo_root: &str,
            _push_remote: &str,
            _credential_redacted_push_url: &str,
        ) -> Result<String> {
            Ok("RefinedStone/codex-exec-loop".to_string())
        }

        fn repository_visibility_for_push_url(
            &self,
            _repo_root: &str,
            _push_remote: &str,
            _credential_redacted_push_url: &str,
        ) -> Result<GithubRepositoryVisibility> {
            Ok(GithubRepositoryVisibility::Private)
        }

        fn remote_branch_names_for_prefix_for_delivery_target(
            &self,
            _repo_root: &str,
            _push_remote: &str,
            _credential_redacted_push_url: &str,
            _branch_prefix: &str,
        ) -> Result<Vec<String>> {
            Ok(Vec::new())
        }

        fn fetch_branch_to_tracking_ref_for_delivery_target(
            &self,
            repo_root: &str,
            _push_remote: &str,
            _credential_redacted_push_url: &str,
            _branch_name: &str,
            tracking_ref: &str,
        ) -> Result<String> {
            let head = crate::test_utils::git_command()
                .current_dir(repo_root)
                .args(["rev-parse", "HEAD"])
                .output()?;
            anyhow::ensure!(head.status.success(), "test repository HEAD is unavailable");
            let commit_sha = String::from_utf8(head.stdout)?.trim().to_string();
            let update = crate::test_utils::git_command()
                .current_dir(repo_root)
                .args(["update-ref", tracking_ref, commit_sha.as_str()])
                .output()?;
            anyhow::ensure!(update.status.success(), "test tracking ref update failed");
            Ok(commit_sha)
        }

        fn push_branch(
            &self,
            _repo_root: &str,
            _branch_name: &str,
            _force_with_lease: bool,
        ) -> Result<()> {
            Ok(())
        }

        fn ensure_pull_request(
            &self,
            _repo_root: &str,
            base_branch: &str,
            head_branch: &str,
            _title: &str,
            _body: &str,
        ) -> Result<GithubAutomationPullRequest> {
            Ok(GithubAutomationPullRequest::new(
                1,
                "https://github.example/pr/1",
                "open",
                base_branch,
                head_branch,
                false,
            ))
        }

        fn inspect_pull_request(
            &self,
            _repo_root: &str,
            pr_number: u64,
        ) -> Result<GithubAutomationPullRequest> {
            Ok(GithubAutomationPullRequest::new(
                pr_number,
                "https://github.example/pr/1",
                "open",
                "prerelease",
                "akra-agent/slot-1/task",
                false,
            ))
        }

        fn push_integration_branch(
            &self,
            _repo_root: &str,
            _branch_name: &str,
            _expected_old_commit_sha: &str,
        ) -> Result<()> {
            Ok(())
        }

        fn close_pull_request(&self, _repo_root: &str, _pr_number: u64) -> Result<()> {
            Ok(())
        }
    }

    fn ready_capability(key: ParallelModeCapabilityKey) -> ParallelModeCapabilitySnapshot {
        ParallelModeCapabilitySnapshot::new(key, ParallelModeCapabilityState::Ready, "ready", None)
    }

    fn test_turn_service() -> ParallelModeTurnService {
        ParallelModeTurnService::new(test_parallel_service(Arc::new(
            SqlitePlanningAuthorityAdapter::new(),
        )))
    }

    fn test_parallel_service(
        authority: Arc<SqlitePlanningAuthorityAdapter>,
    ) -> ParallelModeService {
        crate::test_utils::install_test_runtime_roots();
        ParallelModeService::new(
            authority,
            Arc::new(NoopGithubAutomationPort),
            Arc::new(GitParallelModeRuntimeAdapter::new()),
        )
    }

    #[test]
    fn dispatch_profile_loading_propagates_repository_failure() {
        let service = test_parallel_service(Arc::new(SqlitePlanningAuthorityAdapter::new()))
            .with_parallel_agent_profile_service(ParallelAgentProfileService::new(Arc::new(
                FailingParallelAgentProfileRepository,
            )));

        let error = service
            .load_dispatch_agent_profiles("/tmp/profile-repository-failure")
            .expect_err("unsafe profile repository failure must block dispatch");

        assert!(error.contains("profile repository rejected an unsafe path"));
    }

    fn test_planning_services(authority: Arc<SqlitePlanningAuthorityAdapter>) -> PlanningServices {
        PlanningServices::from_ports(
            Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
            authority.clone(),
            authority,
            Arc::new(NoopPlanningWorkerPort),
        )
    }

    struct TempGitWorkspace {
        root: PathBuf,
        workspace: String,
    }

    impl TempGitWorkspace {
        fn new(prefix: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock should be valid")
                .as_nanos();
            let root = std::env::temp_dir().join(format!("{prefix}-{unique}"));
            let repo_root = root.join("repo");
            fs::create_dir_all(&repo_root).expect("temp git repo should be created");
            run_git(&repo_root, &["init", "-q"]);
            run_git(&repo_root, &["config", "user.name", "RefinedStone"]);
            run_git(
                &repo_root,
                &["config", "user.email", "chem.en.9273@gmail.com"],
            );
            fs::write(repo_root.join("README.md"), "seed\n").expect("seed file should write");
            run_git(&repo_root, &["add", "README.md"]);
            run_git(&repo_root, &["commit", "-qm", "init"]);
            run_git(&repo_root, &["branch", "-M", "prerelease"]);
            let remote_root = root.join("origin.git");
            fs::create_dir_all(&remote_root).expect("temp bare remote should be created");
            run_git(&remote_root, &["init", "--bare", "-q"]);
            let remote = remote_root.display().to_string();
            run_git(&repo_root, &["remote", "add", "origin", remote.as_str()]);
            run_git(&repo_root, &["push", "-qu", "origin", "prerelease"]);
            Self {
                root,
                workspace: repo_root.display().to_string(),
            }
        }

        fn path(&self) -> &str {
            self.workspace.as_str()
        }
    }

    impl Drop for TempGitWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn run_git(repo_root: &Path, args: &[&str]) {
        let output = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git command should spawn");
        assert!(
            output.status.success(),
            "git command should succeed: git {:?}\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }

    #[derive(Debug, Clone, Copy)]
    enum WorkerExit {
        Ok,
        Err,
        Panic,
    }

    #[derive(Debug)]
    struct ScriptedParallelAgentWorkerPort {
        events: Mutex<Vec<ConversationStreamEvent>>,
        producer_receipt: ConversationTurnTerminalReceipt,
        exit: WorkerExit,
    }

    impl ScriptedParallelAgentWorkerPort {
        fn new(events: Vec<ConversationStreamEvent>, exit: WorkerExit) -> Self {
            let producer_receipt = events
                .iter()
                .find_map(|event| match event {
                    ConversationStreamEvent::TurnTerminal { receipt } => Some(receipt.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| completed_receipt("turn-scripted", Vec::new()));
            Self {
                events: Mutex::new(events),
                producer_receipt,
                exit,
            }
        }

        fn with_producer_receipt(
            events: Vec<ConversationStreamEvent>,
            exit: WorkerExit,
            producer_receipt: ConversationTurnTerminalReceipt,
        ) -> Self {
            Self {
                events: Mutex::new(events),
                producer_receipt,
                exit,
            }
        }
    }

    impl ParallelAgentWorkerPort for ScriptedParallelAgentWorkerPort {
        fn run_isolated_new_thread_stream(
            &self,
            _request: ParallelAgentWorkerStreamRequest<'_>,
            event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
        ) -> Result<ConversationTurnTerminalReceipt> {
            let events = self
                .events
                .lock()
                .expect("scripted worker events mutex should not be poisoned")
                .clone();
            for event in events {
                event_sender
                    .send(event)
                    .expect("worker reducer should still receive scripted events");
            }
            match self.exit {
                WorkerExit::Ok => Ok(self.producer_receipt.clone()),
                WorkerExit::Err => Err(anyhow!("scripted worker port failed")),
                WorkerExit::Panic => panic!("scripted worker port panicked"),
            }
        }
    }

    fn completed_receipt(
        turn_id: &str,
        changed_planning_file_paths: Vec<String>,
    ) -> ConversationTurnTerminalReceipt {
        ConversationTurnTerminalReceipt::completed(
            "thread-scripted",
            turn_id,
            changed_planning_file_paths,
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed)
    }

    fn scripted_thread_prepared() -> ConversationStreamEvent {
        ConversationStreamEvent::ThreadPrepared {
            thread_id: "thread-scripted".to_string(),
            title: "Scripted worker".to_string(),
            cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
            runtime_envelope: Box::default(),
        }
    }

    fn run_scripted_worker(
        events: Vec<ConversationStreamEvent>,
        exit: WorkerExit,
    ) -> ParallelDispatchWorkerRunResult {
        run_scripted_worker_with_request(worker_request_with_secret_bodies(), events, exit)
    }

    fn run_scripted_worker_with_request(
        request: ParallelDispatchWorkerRequest,
        events: Vec<ConversationStreamEvent>,
        exit: WorkerExit,
    ) -> ParallelDispatchWorkerRunResult {
        let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let turn_service = ParallelModeTurnService::new(test_parallel_service(authority.clone()));
        let planning = test_planning_services(authority);
        run_parallel_dispatch_worker(
            request,
            Arc::new(ScriptedParallelAgentWorkerPort::new(events, exit)),
            turn_service,
            planning,
        )
    }

    fn run_scripted_worker_with_producer_receipt(
        events: Vec<ConversationStreamEvent>,
        producer_receipt: ConversationTurnTerminalReceipt,
    ) -> ParallelDispatchWorkerRunResult {
        let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let turn_service = ParallelModeTurnService::new(test_parallel_service(authority.clone()));
        let planning = test_planning_services(authority);
        run_parallel_dispatch_worker(
            worker_request_with_secret_bodies(),
            Arc::new(ScriptedParallelAgentWorkerPort::with_producer_receipt(
                events,
                WorkerExit::Ok,
                producer_receipt,
            )),
            turn_service,
            planning,
        )
    }

    fn with_test_event_logging<T>(action: impl FnOnce() -> T) -> T {
        use tracing_subscriber::prelude::*;

        let subscriber = tracing_subscriber::registry()
            .with(tracing_subscriber::EnvFilter::new(format!(
                "{}=debug",
                crate::diagnostics::trace_event_log::AKRA_EVENT_TARGET
            )))
            .with(tracing_subscriber::fmt::layer().with_writer(std::io::sink));
        tracing::subscriber::with_default(subscriber, action)
    }

    #[test]
    fn trigger_mapping_covers_public_automation_triggers() {
        assert_eq!(
            parallel_runtime_event_for_dispatch_trigger(
                ParallelModeAutomationTrigger::MainTurnPostEvaluation,
            ),
            ParallelModeRuntimeEvent::AutoFollowQueued
        );
        assert_eq!(
            parallel_runtime_event_for_dispatch_trigger(
                ParallelModeAutomationTrigger::ParallelOfficialCompletion,
            ),
            ParallelModeRuntimeEvent::ParallelCompletionFinalized
        );
        assert_eq!(
            parallel_runtime_event_for_dispatch_trigger(
                ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            ),
            ParallelModeRuntimeEvent::TaskIntakeCommitted
        );
    }

    #[test]
    fn worker_result_constructors_preserve_control_plane_event_kinds() {
        let launch_failed = ParallelDispatchWorkerRunResult::launch_failed(vec!["launch".into()]);
        assert_eq!(
            launch_failed.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::LaunchFailed
        );
        assert_eq!(launch_failed.notices, vec!["launch".to_string()]);

        let stream_failed = ParallelDispatchWorkerRunResult::stream_failed(vec!["stream".into()]);
        assert_eq!(
            stream_failed.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );

        let completed = ParallelDispatchWorkerRunResult::completed(vec!["done".into()]);
        assert_eq!(
            completed.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::Completed
        );
        assert_eq!(completed.notices, vec!["done".to_string()]);
    }

    #[test]
    fn outer_dispatch_worker_panic_emits_one_redacted_stream_failure() {
        let workspace = TempGitWorkspace::new("parallel-outer-worker-panic-settlement");
        let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
        test_planning_services(authority.clone())
            .workspace
            .initialize_simple_workspace(workspace.path())
            .expect("planning authority should initialize");
        run_git(Path::new(workspace.path()), &["add", "."]);
        run_git(
            Path::new(workspace.path()),
            &["commit", "-qm", "initialize planning authority"],
        );
        run_git(
            Path::new(workspace.path()),
            &["push", "-q", "origin", "prerelease"],
        );
        let parallel_service = test_parallel_service(authority);
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(workspace.path())
            .expect("parallel pool should initialize");
        let lease = parallel_service
            .acquire_slot_lease(
                workspace.path(),
                ParallelModeSlotLeaseRequest::from_task_identity("task-a", "Task A"),
            )
            .expect("worker slot should lease");
        let turn_service = ParallelModeTurnService::new(parallel_service.clone());
        let (tx, rx) = mpsc::channel();
        settle_parallel_dispatch_worker(
            ParallelDispatchWorkerSettlement {
                workspace_directory: workspace.path().to_string(),
                automation_epoch_id: 7,
                task_id: "task-a".to_string(),
                task_title: "Task A".to_string(),
                expected_lease: lease.clone(),
                turn_service,
                outer_tx: tx,
            },
            || panic!("SECRET-DISPATCH-PANIC"),
        );

        let event = rx
            .recv_timeout(Duration::from_secs(1))
            .expect("a panicking worker should still emit a terminal event");
        let ParallelModeOrchestratorLoopEvent::WorkerEvent(event) = event else {
            panic!("dispatch worker must emit a worker completion");
        };
        assert_eq!(event.workspace_directory, workspace.path());
        assert_eq!(event.epoch_id, 7);
        assert_eq!(event.task_id, "task-a");
        assert_eq!(
            event.kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            event
                .notices
                .iter()
                .any(|notice| notice.contains("failed unexpectedly"))
        );
        assert!(
            event
                .notices
                .iter()
                .all(|notice| !notice.contains("SECRET-DISPATCH-PANIC"))
        );
        assert!(
            matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)),
            "a worker panic must settle exactly once"
        );

        let supervisor = parallel_service.build_passive_supervisor_snapshot(workspace.path(), None);
        let roster_entry = supervisor
            .roster
            .entries
            .iter()
            .find(|entry| entry.slot_id == lease.slot_id)
            .expect("the exact lease should remain inspectable after panic settlement");
        assert_eq!(roster_entry.state_label, "failed");
        assert!(
            !roster_entry.counts_as_active(),
            "panic settlement must not leave a live-looking worker"
        );
    }

    #[test]
    fn official_completion_outcome_constructors_mark_refresh_success_flag() {
        let failed = ParallelDispatchOfficialCompletionOutcome::failed(vec!["blocked".into()]);
        assert!(!failed.official_completion_refresh_succeeded);
        assert_eq!(failed.notices, vec!["blocked".to_string()]);

        let succeeded = ParallelDispatchOfficialCompletionOutcome::succeeded(vec!["ok".into()]);
        assert!(succeeded.official_completion_refresh_succeeded);
        assert_eq!(succeeded.notices, vec!["ok".to_string()]);
    }

    #[test]
    fn official_completion_input_requires_confirmed_completed_receipt() {
        let interrupted = ConversationTurnTerminalReceipt::new(
            "thread-scripted",
            "turn-interrupted",
            ConversationTurnTerminalOutcome::Interrupted,
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed);
        let unconfirmed = ConversationTurnTerminalReceipt::completed(
            "thread-scripted",
            "turn-unconfirmed",
            Vec::new(),
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Unconfirmed(
            ConversationTurnApplicationDeliveryFailure::Disconnected,
        ));

        assert!(ParallelDispatchTurnCompleted::from_receipt(interrupted).is_none());
        assert!(ParallelDispatchTurnCompleted::from_receipt(unconfirmed).is_none());
        assert!(
            ParallelDispatchTurnCompleted::from_receipt(completed_receipt(
                "turn-completed",
                Vec::new(),
            ))
            .is_some()
        );
    }

    #[test]
    fn blocked_host_commit_does_not_consume_official_refresh_order() {
        let workspace = TempGitWorkspace::new("parallel-host-commit-no-order-gap");
        let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let parallel_service = test_parallel_service(authority.clone());
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(workspace.path())
            .expect("parallel pool should initialize");
        let lease = parallel_service
            .acquire_slot_lease(
                workspace.path(),
                ParallelModeSlotLeaseRequest::from_task_identity(
                    "task-no-order-gap",
                    "Do not consume refresh order",
                ),
            )
            .expect("worker slot should lease");
        parallel_service
            .mark_workspace_slot_running(&lease.worktree_path)
            .expect("worker slot should become running");
        let guard = ParallelModeAutomationGuard::default();
        guard.activate(workspace.path().to_string(), 11);
        let turn_service =
            ParallelModeTurnService::new(parallel_service).with_automation_guard(guard);
        let planning = test_planning_services(authority);
        let mut request = worker_request_with_secret_bodies();
        request.planning_workspace_directory = workspace.path().to_string();
        request.worktree_directory = lease.worktree_path.clone();
        request.automation_epoch_id = 11;
        request.expected_lease = lease.clone();
        request.handoff_task.task_id = lease.task_id.clone();
        request.handoff_task.task_title = lease.task_title.clone();

        let outcome = run_parallel_dispatch_official_completion(
            &request,
            &turn_service,
            &planning,
            &ParallelDispatchTurnCompleted::from_receipt(completed_receipt(
                "turn-no-order-gap",
                Vec::new(),
            ))
            .expect("confirmed completed receipt should build official completion input"),
            Some("completed without file changes"),
        );

        assert!(!outcome.official_completion_refresh_succeeded);
        assert!(
            outcome
                .notices
                .iter()
                .any(|notice| notice.contains("no tree changes")),
            "notices: {:?}",
            outcome.notices
        );
        assert_eq!(
            turn_service
                .reserve_official_completion_refresh_order(&lease.worktree_path)
                .expect("first refresh order should reserve after blocked host commit"),
            Some(1),
            "blocked host commit must not leave a durable refresh-order gap"
        );
    }

    #[test]
    fn scripted_worker_run_classifies_missing_completion_error_and_panic_paths() {
        let missing_completion = run_scripted_worker(Vec::new(), WorkerExit::Ok);
        assert_eq!(
            missing_completion.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::LaunchFailed
        );
        assert!(
            missing_completion
                .notices
                .iter()
                .any(|notice| notice.contains("without a terminal receipt event"))
        );

        let port_error = run_scripted_worker(Vec::new(), WorkerExit::Err);
        assert_eq!(
            port_error.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::LaunchFailed
        );
        assert!(
            port_error
                .notices
                .iter()
                .any(|notice| notice.contains("returned an error"))
        );

        let panic_result = run_scripted_worker(Vec::new(), WorkerExit::Panic);
        assert_eq!(
            panic_result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::LaunchFailed
        );
        assert!(
            panic_result
                .notices
                .iter()
                .any(|notice| notice.contains("panicked"))
        );
    }

    #[test]
    fn scripted_worker_rejects_unconfirmed_receipt_without_terminal_projection() {
        let unconfirmed = ConversationTurnTerminalReceipt::completed(
            "thread-scripted",
            "turn-sink-disconnected",
            Vec::new(),
        )
        .with_application_delivery(ConversationTurnApplicationDelivery::Unconfirmed(
            ConversationTurnApplicationDeliveryFailure::Disconnected,
        ));
        let result = run_scripted_worker_with_producer_receipt(Vec::new(), unconfirmed);

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::LaunchFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("without a terminal receipt event")),
            "notices: {:?}",
            result.notices
        );
    }

    #[test]
    fn scripted_worker_run_keeps_started_failures_as_stream_failures() {
        let result = run_scripted_worker(
            vec![
                scripted_thread_prepared(),
                ConversationStreamEvent::TurnStarted {
                    turn_id: "turn-started".to_string(),
                    runtime_request: Box::default(),
                },
            ],
            WorkerExit::Err,
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("returned an error"))
        );
    }

    #[test]
    fn scripted_worker_rejects_non_completed_or_unconfirmed_terminal_receipts() {
        let failed_error = ConversationTurnError::new("worker failed", None::<&str>, None);
        let receipts = [
            ConversationTurnTerminalReceipt::new(
                "thread-scripted",
                "turn-interrupted",
                ConversationTurnTerminalOutcome::Interrupted,
            )
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
            ConversationTurnTerminalReceipt::new(
                "thread-scripted",
                "turn-failed",
                ConversationTurnTerminalOutcome::Failed {
                    error: failed_error.clone(),
                },
            )
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
            ConversationTurnTerminalReceipt::new(
                "thread-scripted",
                "turn-unknown",
                ConversationTurnTerminalOutcome::Unknown {
                    reason: ConversationTurnTerminalUncertainty::NonRetryErrorGraceExpired,
                    observed_error: Some(failed_error),
                },
            )
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
            ConversationTurnTerminalReceipt::completed(
                "thread-scripted",
                "turn-unconfirmed",
                Vec::new(),
            )
            .with_application_delivery(
                ConversationTurnApplicationDelivery::Unconfirmed(
                    ConversationTurnApplicationDeliveryFailure::DeadlineExceeded,
                ),
            ),
        ];

        for receipt in receipts {
            let result = run_scripted_worker(
                vec![
                    scripted_thread_prepared(),
                    ConversationStreamEvent::TurnStarted {
                        turn_id: receipt.turn_id.clone(),
                        runtime_request: Box::default(),
                    },
                    ConversationStreamEvent::TurnTerminal {
                        receipt: receipt.clone(),
                    },
                ],
                WorkerExit::Ok,
            );

            assert_eq!(
                result.worker_event_kind,
                ParallelModeControlPlaneWorkerEventKind::StreamFailed
            );
            assert!(
                result
                    .notices
                    .iter()
                    .any(|notice| notice.contains("not confirmed completed")),
                "notices: {:?}",
                result.notices
            );
        }
    }

    #[test]
    fn scripted_worker_rejects_mismatched_event_and_producer_receipts() {
        let observed = completed_receipt("turn-observed", Vec::new());
        let result = run_scripted_worker_with_producer_receipt(
            vec![
                scripted_thread_prepared(),
                ConversationStreamEvent::TurnStarted {
                    turn_id: observed.turn_id.clone(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::TurnTerminal { receipt: observed },
            ],
            completed_receipt("turn-returned", Vec::new()),
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("did not match the producer")),
            "notices: {:?}",
            result.notices
        );
    }

    #[test]
    fn scripted_worker_rejects_terminal_receipt_with_mismatched_stream_identity() {
        let receipt = completed_receipt("turn-identity", Vec::new());
        let result = run_scripted_worker(
            vec![
                ConversationStreamEvent::ThreadPrepared {
                    thread_id: "thread-other".to_string(),
                    title: "Prepared slot".to_string(),
                    cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                    runtime_envelope: Box::default(),
                },
                ConversationStreamEvent::TurnStarted {
                    turn_id: "turn-other".to_string(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::TurnTerminal { receipt },
            ],
            WorkerExit::Ok,
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("did not match prepared/started identity")),
            "notices: {:?}",
            result.notices
        );
    }

    #[test]
    fn retrying_event_does_not_stop_before_the_terminal_receipt() {
        let receipt = completed_receipt("turn-after-retry", Vec::new());
        let result = run_scripted_worker(
            vec![
                ConversationStreamEvent::ThreadPrepared {
                    thread_id: receipt.thread_id.clone(),
                    title: "Prepared slot".to_string(),
                    cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                    runtime_envelope: Box::default(),
                },
                ConversationStreamEvent::TurnStarted {
                    turn_id: receipt.turn_id.clone(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::TurnRetrying {
                    thread_id: receipt.thread_id.clone(),
                    turn_id: receipt.turn_id.clone(),
                    error: ConversationTurnError::new(
                        "temporary stream disconnect",
                        None::<&str>,
                        None,
                    ),
                },
                ConversationStreamEvent::TurnTerminal {
                    receipt: receipt.clone(),
                },
            ],
            WorkerExit::Ok,
        );

        assert!(
            result
                .notices
                .iter()
                .all(|notice| !notice.contains("without a terminal receipt")),
            "notices: {:?}",
            result.notices
        );
    }

    #[test]
    fn a_dispatched_worker_starts_no_turn_after_its_epoch_closed() {
        // K3-5 review: a worker spawned before the kernel stopped must not start a slot turn.
        let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let turn_service = ParallelModeTurnService::new(test_parallel_service(authority.clone()))
            .with_automation_guard(
                crate::application::service::parallel_mode::ParallelModeAutomationGuard::default(),
            );
        let result = run_parallel_dispatch_worker(
            worker_request_with_secret_bodies(),
            Arc::new(ScriptedParallelAgentWorkerPort::new(
                vec![scripted_thread_prepared()],
                WorkerExit::Panic,
            )),
            turn_service,
            test_planning_services(authority),
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::LaunchFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("epoch closed before worker launch")),
            "the worker port must not run: {:?}",
            result.notices
        );
    }

    #[test]
    fn a_late_worker_does_not_release_a_slot_that_a_new_epoch_leased_again() {
        // K3-5 review: the worker's lease is gone and a new generation leased the same slot.
        let workspace = TempGitWorkspace::new("parallel-late-worker-lease-fence");
        let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
        test_planning_services(authority.clone())
            .workspace
            .initialize_simple_workspace(workspace.path())
            .expect("planning authority should initialize");
        run_git(Path::new(workspace.path()), &["add", "."]);
        run_git(
            Path::new(workspace.path()),
            &["commit", "-qm", "initialize planning authority"],
        );
        run_git(
            Path::new(workspace.path()),
            &["push", "-q", "origin", "prerelease"],
        );
        let parallel_service = test_parallel_service(authority.clone());
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(workspace.path())
            .expect("parallel pool should initialize");
        let late_lease = parallel_service
            .acquire_slot_lease(
                workspace.path(),
                ParallelModeSlotLeaseRequest::from_task_identity("task-a", "Task A"),
            )
            .expect("the late worker's slot should lease");
        parallel_service
            .release_workspace_slot_lease_after_failed_start_for_lease(&late_lease)
            .expect("the first generation should release")
            .expect("the first generation should exist");
        let current_lease = parallel_service
            .acquire_slot_lease(
                workspace.path(),
                ParallelModeSlotLeaseRequest::from_task_identity("task-b", "Task B"),
            )
            .expect("a new epoch leases the same slot again");
        assert_eq!(late_lease.slot_id, current_lease.slot_id);
        let mut request = worker_request_with_secret_bodies();
        request.planning_workspace_directory = workspace.path().to_string();
        request.worktree_directory = late_lease.worktree_path.clone();
        request.expected_lease = late_lease;
        let turn_service = ParallelModeTurnService::new(parallel_service).with_automation_guard(
            crate::application::service::parallel_mode::ParallelModeAutomationGuard::default(),
        );

        let result = run_parallel_dispatch_worker(
            request,
            Arc::new(ScriptedParallelAgentWorkerPort::new(
                vec![scripted_thread_prepared()],
                WorkerExit::Panic,
            )),
            turn_service,
            test_planning_services(authority),
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::LaunchFailed
        );
        let projection = SqlitePlanningAuthorityAdapter::load_runtime_projections(workspace.path())
            .expect("the runtime projection should load");
        assert_eq!(
            projection.slot_leases.get(&current_lease.slot_id),
            Some(&current_lease),
            "the late worker must not release the new generation"
        );
    }

    #[test]
    fn scripted_worker_run_skips_official_completion_without_running_slot_lease() {
        let result = run_scripted_worker(
            vec![
                ConversationStreamEvent::ThreadPrepared {
                    thread_id: "thread-scripted".to_string(),
                    title: "Prepared slot".to_string(),
                    cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                    runtime_envelope: Box::default(),
                },
                ConversationStreamEvent::TurnStarted {
                    turn_id: "turn-lease-missing".to_string(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::AgentMessageCompleted {
                    item_id: "item-final".to_string(),
                    phase: Some("final_answer".to_string()),
                    text: "done".to_string(),
                },
                ConversationStreamEvent::TurnTerminal {
                    receipt: completed_receipt("turn-lease-missing", Vec::new()),
                },
            ],
            WorkerExit::Ok,
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("host-owned parallel worker commit failed")),
            "notices: {:?}",
            result.notices
        );
    }

    #[test]
    fn scripted_worker_run_reports_no_running_slot_for_git_workspace_without_lease() {
        let workspace = TempGitWorkspace::new("parallel-no-running-slot");
        let mut request = worker_request_with_secret_bodies();
        request.planning_workspace_directory = workspace.path().to_string();
        request.worktree_directory = workspace.path().to_string();
        request.expected_lease.worktree_path = workspace.path().to_string();

        let result = run_scripted_worker_with_request(
            request,
            vec![
                ConversationStreamEvent::ThreadPrepared {
                    thread_id: "thread-scripted".to_string(),
                    title: "Prepared slot".to_string(),
                    cwd: workspace.path().to_string(),
                    runtime_envelope: Box::default(),
                },
                ConversationStreamEvent::TurnStarted {
                    turn_id: "turn-no-lease".to_string(),
                    runtime_request: Box::default(),
                },
                ConversationStreamEvent::TurnTerminal {
                    receipt: completed_receipt("turn-no-lease", Vec::new()),
                },
            ],
            WorkerExit::Ok,
        );

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("host-owned parallel worker commit failed")),
            "notices: {:?}",
            result.notices
        );
    }

    #[test]
    fn scripted_worker_run_traces_stream_event_shapes_when_logging_is_enabled() {
        let result = with_test_event_logging(|| {
            run_scripted_worker(
                vec![
                    ConversationStreamEvent::ThreadPrepared {
                        thread_id: "thread-prepared".to_string(),
                        title: "Prepared slot".to_string(),
                        cwd: "/tmp/workspace/.akra-pool/slot-1".to_string(),
                        runtime_envelope: Box::default(),
                    },
                    ConversationStreamEvent::TurnStarted {
                        turn_id: "turn-started".to_string(),
                        runtime_request: Box::default(),
                    },
                    ConversationStreamEvent::AgentMessageCompleted {
                        item_id: "item-final".to_string(),
                        phase: Some("final_answer".to_string()),
                        text: "final stream reply".to_string(),
                    },
                    ConversationStreamEvent::Failed {
                        message: "stream terminal failure".to_string(),
                    },
                ],
                WorkerExit::Ok,
            )
        });

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );

        emit_parallel_worker_stream_event(
            &worker_request_with_secret_bodies(),
            &ConversationStreamEvent::StatusUpdated {
                text: "status events are intentionally not traced here".to_string(),
            },
        );
    }

    #[test]
    fn dispatch_pool_reports_plan_build_error_before_worker_launch() {
        let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let service = test_parallel_service(authority.clone());
        let planning = test_planning_services(authority);
        let projection = planning
            .runtime
            .load_runtime_projection_or_invalid("/tmp/akra-not-a-git-repository");
        let (event_sender, _event_receiver) = mpsc::channel();

        let outcome = with_test_event_logging(|| {
            dispatch_parallel_queue_pool(
                &service,
                ParallelModeDispatchExecutionContext {
                    workspace_directory: "/tmp/akra-not-a-git-repository",
                    planning_projection: &projection,
                    worker_port: Arc::new(ScriptedParallelAgentWorkerPort::new(
                        Vec::new(),
                        WorkerExit::Ok,
                    )),
                    turn_service: ParallelModeTurnService::new(service.clone()),
                    planning,
                    event_sender,
                    trigger: ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
                    epoch_id: 99,
                },
            )
        });

        let blocked_reason = outcome
            .blocked_reason
            .as_deref()
            .expect("an invalid workspace must block before worker launch");
        assert!(!blocked_reason.is_empty());
        assert!(
            outcome.launched_task_ids.is_empty(),
            "plan-build failure must not launch a worker"
        );
    }

    #[test]
    fn scripted_worker_port_error_after_terminal_blocks_official_completion() {
        let result = with_test_event_logging(|| {
            run_scripted_worker(
                vec![
                    scripted_thread_prepared(),
                    ConversationStreamEvent::TurnStarted {
                        turn_id: "turn-completed-before-port-error".to_string(),
                        runtime_request: Box::default(),
                    },
                    ConversationStreamEvent::AgentMessageCompleted {
                        item_id: "item-final".to_string(),
                        phase: Some("final_answer".to_string()),
                        text: "done before port error".to_string(),
                    },
                    ConversationStreamEvent::TurnTerminal {
                        receipt: completed_receipt(
                            "turn-completed-before-port-error",
                            vec![".akra/planning/result.md".to_string()],
                        ),
                    },
                ],
                WorkerExit::Err,
            )
        });

        assert_eq!(
            result.worker_event_kind,
            ParallelModeControlPlaneWorkerEventKind::StreamFailed
        );
        assert!(
            result
                .notices
                .iter()
                .any(|notice| notice.contains("returned an error")),
            "notices: {:?}",
            result.notices
        );
        assert!(
            result
                .notices
                .iter()
                .all(|notice| !notice.contains("host-owned parallel worker commit failed")),
            "notices: {:?}",
            result.notices
        );
    }

    #[test]
    fn sync_worker_event_updates_reply_completion_and_failure_state() {
        let turn_service = test_turn_service();
        let request = worker_request_with_secret_bodies();
        let mut stream_state = ParallelDispatchWorkerStreamState::default();
        let mut runtime_envelope =
            crate::domain::conversation_runtime_envelope::ConversationRuntimeEnvelope::unobserved();
        runtime_envelope.applied.model =
            crate::domain::conversation_runtime_envelope::ConversationRuntimeObservedValue::Observed(
                "parallel-applied".to_string(),
            );

        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::ThreadPrepared {
                thread_id: "thread-scripted".to_string(),
                title: "Parallel worker".to_string(),
                cwd: request.expected_lease.worktree_path.clone(),
                runtime_envelope: Box::new(runtime_envelope),
            },
            &mut stream_state,
        );
        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::new(
                    crate::domain::conversation_runtime_envelope::ConversationRuntimeConfigurationRequest {
                        model: crate::domain::conversation_runtime_envelope::ConversationRuntimeRequestedValue::Value(
                            "parallel-requested".to_string(),
                        ),
                        ..Default::default()
                    },
                ),
            },
            &mut stream_state,
        );

        assert!(
            sync_parallel_dispatch_worker_event(
                &turn_service,
                &request,
                &ConversationStreamEvent::AgentMessageCompleted {
                    item_id: "blank".to_string(),
                    phase: None,
                    text: "   ".to_string(),
                },
                &mut stream_state,
            )
            .is_empty()
        );
        assert_eq!(stream_state.latest_main_reply, None);

        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::AgentMessageCompleted {
                item_id: "final".to_string(),
                phase: Some("final_answer".to_string()),
                text: "  final reply  ".to_string(),
            },
            &mut stream_state,
        );
        assert_eq!(
            stream_state.latest_main_reply.as_deref(),
            Some("final reply")
        );

        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::TurnTerminal {
                receipt: completed_receipt(
                    "turn-1",
                    vec!["docs/plan/result-output.md".to_string()],
                ),
            },
            &mut stream_state,
        );
        let turn_completed = stream_state
            .turn_completed
            .as_ref()
            .expect("turn completed should be captured");
        assert_eq!(turn_completed.receipt.turn_id, "turn-1");
        let runtime_envelope = stream_state
            .runtime_projection
            .runtime_envelope
            .as_ref()
            .expect("parallel stream state should retain runtime envelope");
        assert_eq!(
            runtime_envelope.applied.model,
            crate::domain::conversation_runtime_envelope::ConversationRuntimeObservedValue::Observed(
                "parallel-applied".to_string()
            )
        );
        assert_eq!(
            runtime_envelope
                .turn_request
                .as_ref()
                .and_then(|request| request.model.as_value())
                .map(String::as_str),
            Some("parallel-requested")
        );
        assert_eq!(
            turn_completed
                .receipt
                .observations
                .changed_planning_file_paths,
            vec!["docs/plan/result-output.md".to_string()]
        );

        let mut failed_before_start = ParallelDispatchWorkerStreamState::default();
        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::Failed {
                message: "startup failed".to_string(),
            },
            &mut failed_before_start,
        );
        assert!(failed_before_start.saw_failed_event);
        assert!(failed_before_start.saw_failed_before_turn_started);

        let mut failed_after_start = ParallelDispatchWorkerStreamState::default();
        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::ThreadPrepared {
                thread_id: "thread-scripted".to_string(),
                title: "Parallel worker".to_string(),
                cwd: request.expected_lease.worktree_path.clone(),
                runtime_envelope: Box::default(),
            },
            &mut failed_after_start,
        );
        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::TurnStarted {
                turn_id: "turn-2".to_string(),
                runtime_request: Box::default(),
            },
            &mut failed_after_start,
        );
        sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::Failed {
                message: "runtime failed".to_string(),
            },
            &mut failed_after_start,
        );
        assert!(failed_after_start.saw_turn_started);
        assert!(failed_after_start.saw_failed_event);
        assert!(!failed_after_start.saw_failed_before_turn_started);
    }

    #[test]
    fn sync_worker_event_rejects_applied_cwd_outside_the_leased_worktree() {
        let turn_service = test_turn_service();
        let request = worker_request_with_secret_bodies();
        let mut stream_state = ParallelDispatchWorkerStreamState::default();

        let notices = sync_parallel_dispatch_worker_event(
            &turn_service,
            &request,
            &ConversationStreamEvent::ThreadPrepared {
                thread_id: "thread-wrong-cwd".to_string(),
                title: "Wrong workspace".to_string(),
                cwd: "/tmp/not-the-leased-worktree".to_string(),
                runtime_envelope: Box::default(),
            },
            &mut stream_state,
        );

        assert!(stream_state.saw_failed_event);
        assert!(stream_state.saw_failed_before_turn_started);
        assert!(stream_state.prepared_thread_id.is_none());
        assert!(stream_state.runtime_projection.runtime_envelope.is_none());
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("applied cwd did not match"))
        );
    }

    #[test]
    fn parallel_worker_stream_starting_trace_payload_keeps_prompt_bodies_out_of_log() {
        let request = worker_request_with_secret_bodies();

        let payload = parallel_worker_stream_starting_trace_payload(&request);
        let fields = payload.as_object().expect("payload should be an object");

        assert_eq!(fields["prompt_chars"], 18);
        assert_eq!(fields["developer_instructions_chars"], 21);
        assert!(!fields.contains_key("prompt"));
        assert!(!fields.contains_key("developer_instructions"));
        assert!(!json_payload_contains(&payload, "SECRET-"));
    }

    #[test]
    fn parallel_worker_thread_started_trace_payload_keeps_prompt_bodies_out_of_log() {
        let request = worker_request_with_secret_bodies();

        let payload = parallel_worker_thread_started_trace_payload(&request);
        let fields = payload.as_object().expect("payload should be an object");

        assert_eq!(fields["planning_workspace"], "/tmp/workspace");
        assert_eq!(fields["epoch_id"], 7);
        assert_eq!(fields["prompt_chars"], 18);
        assert_eq!(fields["developer_instructions_chars"], 21);
        assert!(!fields.contains_key("prompt"));
        assert!(!fields.contains_key("developer_instructions"));
        assert!(!json_payload_contains(&payload, "SECRET-"));
    }

    #[test]
    fn parallel_worker_completed_message_trace_payload_keeps_text_body_out_of_log() {
        let request = worker_request_with_secret_bodies();

        let payload = parallel_worker_agent_message_completed_trace_payload(
            &request,
            "item-1",
            &Some("final_answer".to_string()),
            "assistant SECRET-REPLY body",
        );
        let fields = payload.as_object().expect("payload should be an object");

        assert_eq!(fields["text_chars"], 27);
        assert!(!fields.contains_key("text"));
        assert!(!json_payload_contains(&payload, "SECRET-REPLY"));
    }

    #[test]
    fn official_completion_started_trace_payload_keeps_latest_reply_body_out_of_log() {
        let request = worker_request_with_secret_bodies();
        let turn_completed = ParallelDispatchTurnCompleted::from_receipt(completed_receipt(
            "turn-secret",
            vec!["docs/plan.md".to_string()],
        ))
        .expect("confirmed completed receipt should build official completion input");

        let payload = parallel_official_completion_started_trace_payload(
            &request,
            &turn_completed,
            Some("assistant SECRET-REPLY body"),
        );
        let fields = payload.as_object().expect("payload should be an object");

        assert_eq!(fields["latest_main_reply_chars"], 27);
        assert!(!fields.contains_key("latest_main_reply"));
        assert!(!json_payload_contains(&payload, "SECRET-REPLY"));
    }

    #[test]
    fn validation_summary_distinguishes_empty_and_changed_planning_paths() {
        assert_eq!(
            parallel_dispatch_validation_summary(&[]),
            "parallel worker completed without planning file changes"
        );
        assert_eq!(
            parallel_dispatch_validation_summary(&[
                "docs/plan/result-output.md".to_string(),
                "schema/task-authority.json".to_string(),
            ]),
            "parallel worker completed with planning file changes: docs/plan/result-output.md, schema/task-authority.json"
        );
    }

    #[test]
    fn noop_github_helper_methods_and_failed_git_diagnostics_are_covered() {
        let github = NoopGithubAutomationPort;
        let capabilities = github.inspect_capabilities("/tmp/repo");
        assert!(capabilities.push_ready());
        assert!(capabilities.pull_request_workflow_ready());
        github
            .push_branch("/tmp/repo", "feature/test", false)
            .expect("noop push should succeed");
        let pr = github
            .ensure_pull_request("/tmp/repo", "prerelease", "feature/test", "title", "body")
            .expect("noop PR ensure should succeed");
        assert_eq!(pr.base_branch, "prerelease");
        assert_eq!(
            github
                .inspect_pull_request("/tmp/repo", 12)
                .expect("noop PR inspect should succeed")
                .number,
            12
        );
        github
            .push_integration_branch("/tmp/repo", "prerelease", "a".repeat(40).as_str())
            .expect("noop integration push should succeed");
        github
            .close_pull_request("/tmp/repo", 12)
            .expect("noop PR close should succeed");

        let temp = TempGitWorkspace::new("parallel-run-git-failure");
        let panic = std::panic::catch_unwind(|| {
            run_git(
                Path::new(temp.path()),
                &["definitely-not-a-real-git-subcommand"],
            );
        });
        assert!(panic.is_err());
    }

    fn worker_request_with_secret_bodies() -> ParallelDispatchWorkerRequest {
        ParallelDispatchWorkerRequest {
            engine: Default::default(),
            continuation: None,
            planning_workspace_directory: "/tmp/workspace".to_string(),
            worktree_directory: "/tmp/workspace/.akra-pool/slot-1".to_string(),
            automation_epoch_id: 7,
            prompt: "prompt SECRET-BODY".to_string(),
            developer_instructions: "developer SECRET-BODY".to_string(),
            service_name: "akra-parallel-worker".to_string(),
            handoff_task: PlanningTaskHandoff {
                task_id: "task-a".to_string(),
                task_title: "Check trace retention".to_string(),
                direction_id: "direction-a".to_string(),
                combined_priority: 42,
                updated_at: "2026-05-09T00:00:00Z".to_string(),
                status_label: "ready".to_string(),
            },
            expected_lease: ParallelModeSlotLeaseSnapshot::new(
                "slot-1",
                "task-a",
                "Check trace retention",
                "agent-task-a",
                "akra-agent/slot-1/task-a",
                "/tmp/workspace/.akra-pool/slot-1",
                ParallelModeSlotLeaseState::Leased,
                "2026-05-09T00:00:00Z",
                None,
            )
            .with_delivery_target(ParallelModeDeliveryTargetSnapshot::new(
                "origin",
                "example/repository",
                ParallelModeRepositoryVisibility::Private,
                "prerelease",
                "0".repeat(40),
            )),
        }
    }
}
