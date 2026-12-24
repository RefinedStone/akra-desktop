use std::time::Duration;

use crate::application::port::outbound::planning_task_repository_port::{
    PlanningTaskAuthorityMutationKind, PlanningTaskAuthorityMutationRecord,
};
use crate::application::service::parallel_mode::{
    ParallelModeOfficialCompletionReport, turn::ParallelModeTurnService,
};
use crate::application::service::planning::{
    PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON, PlanningPostTurnAutoFollowDecision,
    PlanningPostTurnAutoFollowRequest, PlanningPostTurnAutoFollowSkipReason,
    PlanningPostTurnQueueRefreshFinalizationEvent, PlanningPostTurnQueueRefreshFinalizationRequest,
    PlanningPostTurnQueueRefreshPreparation, PlanningPostTurnQueueRefreshPreparationRequest,
    PlanningPostTurnReconciliationRequest, PlanningQueueAuthoritySnapshot,
    PlanningRuntimeProjection, PlanningServices, PlanningTaskHandoff,
};
use crate::application::service::post_turn_decision::{
    PostTurnAutoFollowStopReason, PostTurnDecision as ApplicationPostTurnDecision,
    decide_parallel_official_completion_post_turn,
};
use crate::diagnostics::event_log;
use crate::domain::operator_alert::OperatorAlert;
use crate::domain::parallel_mode::ParallelModePostTurnQueueSignal;
use crate::domain::planning::{
    OriginSessionKind, PlanningQueueMutationKind, PlanningQueueMutationReceipt,
    PlanningQueueMutationReceiptEntry, PlanningWorkerPanelState as DomainPlanningWorkerPanelState,
    PlanningWorkerStatus as DomainPlanningWorkerStatus,
    PostTurnAutoFollowSkipReason as DomainPostTurnAutoFollowSkipReason,
    PostTurnContext as DomainPostTurnContext,
    PostTurnContinuationAction as DomainPostTurnContinuationAction,
    PostTurnExecution as DomainPostTurnExecution, PostTurnOutcome as DomainPostTurnOutcome,
    PostTurnPlanningRepairState as DomainPostTurnPlanningRepairState,
    PostTurnProvenance as DomainPostTurnProvenance,
    PostTurnQueuedPrompt as DomainPostTurnQueuedPrompt, PostTurnRequest as DomainPostTurnRequest,
    TaskDefinition, TurnSnapshotCaptureState,
};
use serde_json::json;

use crate::panic_observation::catch_redacted_worker_unwind;

pub const POST_TURN_EVALUATION_TIMEOUT: Duration = Duration::from_secs(600);
const POST_TURN_CANCELLATION_SETTLEMENT_TIMEOUT: Duration = Duration::from_secs(2);
#[path = "post_turn_evaluation/logging.rs"]
pub mod logging;
#[path = "post_turn_evaluation/official_completion.rs"]
mod official_completion;
#[path = "post_turn_evaluation/planning_worker_panel.rs"]
mod planning_worker_panel;
#[path = "post_turn_evaluation/repair.rs"]
pub mod repair;
use self::planning_worker_panel::planning_worker_queue_summary;
use logging::{
    PostTurnWorkerLogContext, planning_worker_refresh_skipped_detail, post_turn_action_decision,
    post_turn_action_log_detail, post_turn_event_detail,
};

// Post-turn evaluation is the handoff between a completed Codex turn and the
// planning/parallel-mode continuation that may schedule the next prompt. The
// executor owns a cloned service set so production can run it off the UI thread
// while tests run the same sequence synchronously.
#[derive(Clone)]
pub struct PostTurnEvaluationService {
    planning_feature: PlanningServices,
    parallel_mode_turn_service: ParallelModeTurnService,
}

impl PostTurnEvaluationService {
    pub fn new(
        planning_feature: PlanningServices,
        parallel_mode_turn_service: ParallelModeTurnService,
    ) -> Self {
        Self {
            planning_feature,
            parallel_mode_turn_service,
        }
    }

    pub fn evaluate(&self, request: PostTurnEvaluationRequest) -> PostTurnEvaluationExecution {
        let executor = PostTurnEvaluationExecutor::new(
            self.planning_feature.clone(),
            self.parallel_mode_turn_service.clone(),
            request.planning_worker_panel_state.clone(),
        );
        executor.run(&request.context, &request)
    }

    pub fn evaluate_with_timeout(
        &self,
        request: PostTurnEvaluationRequest,
        timeout: Duration,
    ) -> PostTurnEvaluationExecution {
        let (execution_tx, execution_rx) = std::sync::mpsc::channel();
        let timeout_context = request.context.clone();
        let timeout_request = request.clone();
        let service = self.clone();
        let evaluator = std::thread::spawn(move || {
            let execution = catch_redacted_worker_unwind(|| service.evaluate(request))
                .map_err(|_| "post-turn evaluation worker panicked".to_string());
            let _ = execution_tx.send(execution);
        });
        match execution_rx.recv_timeout(timeout) {
            Ok(Ok(execution)) => {
                let _ = evaluator.join();
                execution
            }
            Ok(Err(message)) => {
                timeout_request.continuation_permit.invalidate_if_current();
                let _ = evaluator.join();
                post_turn_evaluation_failure_execution(&timeout_context, &timeout_request, message)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                timeout_request.continuation_permit.invalidate_if_current();
                settle_post_turn_evaluator(evaluator, POST_TURN_CANCELLATION_SETTLEMENT_TIMEOUT);
                post_turn_evaluation_timeout_execution(&timeout_context, &timeout_request, timeout)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                timeout_request.continuation_permit.invalidate_if_current();
                let _ = evaluator.join();
                post_turn_evaluation_failure_execution(
                    &timeout_context,
                    &timeout_request,
                    "post-turn evaluation worker disconnected before returning a result"
                        .to_string(),
                )
            }
        }
    }
}

fn settle_post_turn_evaluator(worker: std::thread::JoinHandle<()>, timeout: Duration) {
    let deadline = std::time::Instant::now() + timeout;
    while !worker.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    if worker.is_finished() {
        let _ = worker.join();
    }
}

// Post-turn evaluation is the handoff between a completed Codex turn and the
// planning/parallel-mode continuation that may schedule the next prompt.
pub type PostTurnEvaluationRequest = DomainPostTurnRequest;
pub type PostTurnEvaluationContext = DomainPostTurnContext;
pub type PlanningWorkerStatus = DomainPlanningWorkerStatus;
pub type PlanningWorkerPanelState = DomainPlanningWorkerPanelState;
pub type PostTurnEvaluationOutcome = DomainPostTurnOutcome;
pub type PostTurnPlanningRepairState = DomainPostTurnPlanningRepairState;
pub type PostTurnEvaluationProvenance = DomainPostTurnProvenance;
pub type PostTurnQueuedPrompt = DomainPostTurnQueuedPrompt;
pub type PostTurnContinuationAction = DomainPostTurnContinuationAction;
pub type PostTurnAutoFollowSkipReason = DomainPostTurnAutoFollowSkipReason;

fn post_turn_log_context<'a>(
    context: &'a PostTurnEvaluationContext,
    request: &'a PostTurnEvaluationRequest,
) -> PostTurnWorkerLogContext<'a> {
    PostTurnWorkerLogContext::new(
        context.thread_id.as_str(),
        request.completed_turn_id.as_str(),
        request.workspace_directory.as_str(),
    )
}

fn previous_handoff_task(context: &PostTurnEvaluationContext) -> Option<&PlanningTaskHandoff> {
    context.previous_handoff_task.as_ref()
}

#[derive(Debug, Clone)]
struct HiddenPlanningRepairOutcome {
    runtime_projection: PlanningRuntimeProjection,
    resolved: bool,
}
#[derive(Debug, Clone)]
pub struct PlanningQueueRefreshOutcome {
    pub runtime_projection: PlanningRuntimeProjection,
}

fn queue_receipt_baseline(
    planning_feature: &PlanningServices,
    request: &PostTurnEvaluationRequest,
) -> Option<PlanningQueueAuthoritySnapshot> {
    let captured = request
        .execution_snapshot_capture
        .as_ref()
        .filter(|capture| capture.workspace_directory == request.workspace_directory)
        .and_then(|capture| match &capture.state {
            TurnSnapshotCaptureState::Ready(snapshot) => snapshot
                .planning_revision
                .zip(snapshot.task_authority.clone())
                .map(
                    |(planning_revision, task_authority)| PlanningQueueAuthoritySnapshot {
                        planning_revision,
                        tasks: task_authority.tasks,
                    },
                ),
            TurnSnapshotCaptureState::CaptureFailed(_) => None,
        });
    captured.or_else(|| {
        planning_feature
            .queue
            .load_authority_snapshot(&request.workspace_directory)
            .ok()
    })
}

fn build_queue_mutation_receipt(
    completed_thread_id: &str,
    completed_turn_id: &str,
    before_planning_revision: i64,
    mut mutations: Vec<PlanningTaskAuthorityMutationRecord>,
    after: PlanningQueueAuthoritySnapshot,
) -> PlanningQueueMutationReceipt {
    let mut entries = Vec::new();
    let mut entry_indexes = std::collections::BTreeMap::new();
    let mut expected_tasks = std::collections::BTreeMap::<String, TaskDefinition>::new();
    let mut attributed_task_ids = std::collections::BTreeSet::new();
    let mut contaminated_task_ids = std::collections::BTreeSet::new();
    mutations.sort_by_key(|mutation| mutation.planning_revision);
    for mutation in mutations {
        if mutation.planning_revision <= before_planning_revision {
            continue;
        }
        if !task_mutation_belongs_to_turn(&mutation, completed_thread_id, completed_turn_id) {
            if attributed_task_ids.contains(&mutation.task_id) {
                contaminated_task_ids.insert(mutation.task_id);
            }
            continue;
        }
        attributed_task_ids.insert(mutation.task_id.clone());
        let (Some(after_status), Some(after_updated_at), Some(after_task)) = (
            mutation.after_status,
            mutation.after_updated_at,
            mutation.after_task,
        ) else {
            contaminated_task_ids.insert(mutation.task_id);
            continue;
        };
        expected_tasks.insert(mutation.task_id.clone(), after_task);
        if let Some(index) = entry_indexes.get(&mutation.task_id).copied() {
            let entry: &mut PlanningQueueMutationReceiptEntry = &mut entries[index];
            entry.task_title = mutation.task_title;
            entry.after_status = after_status;
            entry.after_updated_at = after_updated_at;
        } else {
            entry_indexes.insert(mutation.task_id.clone(), entries.len());
            entries.push(PlanningQueueMutationReceiptEntry {
                task_id: mutation.task_id,
                task_title: mutation.task_title,
                mutation_kind: match mutation.mutation_kind {
                    PlanningTaskAuthorityMutationKind::Created => {
                        PlanningQueueMutationKind::Created
                    }
                    PlanningTaskAuthorityMutationKind::Updated => {
                        PlanningQueueMutationKind::Updated
                    }
                    PlanningTaskAuthorityMutationKind::Removed => unreachable!(),
                },
                before_status: mutation.before_status,
                after_status,
                after_updated_at,
                unchanged_since_mutation: false,
            });
        }
    }
    for entry in &mut entries {
        entry.unchanged_since_mutation = !contaminated_task_ids.contains(&entry.task_id)
            && expected_tasks.get(&entry.task_id).is_some_and(|expected| {
                after
                    .tasks
                    .iter()
                    .any(|task| task.id == entry.task_id && task == expected)
            });
    }
    PlanningQueueMutationReceipt {
        completed_turn_id: completed_turn_id.to_string(),
        planning_revision: after.planning_revision,
        entries,
    }
}

fn task_mutation_belongs_to_turn(
    mutation: &PlanningTaskAuthorityMutationRecord,
    completed_thread_id: &str,
    completed_turn_id: &str,
) -> bool {
    let completed_thread_id = completed_thread_id.trim();
    let completed_turn_id = completed_turn_id.trim();
    if completed_thread_id.is_empty() || completed_turn_id.is_empty() {
        return false;
    }
    match mutation.provenance.origin_session_kind {
        Some(OriginSessionKind::Main) => {
            provenance_id_matches(
                mutation.provenance.thread_id.as_deref(),
                completed_thread_id,
            ) && provenance_id_matches(mutation.provenance.turn_id.as_deref(), completed_turn_id)
        }
        Some(OriginSessionKind::Planner) => {
            provenance_id_matches(
                mutation.provenance.parent_thread_id.as_deref(),
                completed_thread_id,
            ) && provenance_id_matches(
                mutation.provenance.parent_turn_id.as_deref(),
                completed_turn_id,
            )
        }
        Some(
            OriginSessionKind::ManualIntake
            | OriginSessionKind::Parallel
            | OriginSessionKind::System,
        ) => false,
        None => false,
    }
}

fn provenance_id_matches(actual: Option<&str>, expected: &str) -> bool {
    actual.is_some_and(|actual| actual.trim() == expected)
}
#[derive(Debug, Clone)]
pub struct OfficialCompletionRefreshOutcome {
    pub runtime_projection_workspace_directory: String,
    pub runtime_projection: PlanningRuntimeProjection,
    pub runtime_notices: Vec<String>,
}

impl OfficialCompletionRefreshOutcome {
    fn for_turn_workspace(
        request: &PostTurnEvaluationRequest,
        runtime_projection: PlanningRuntimeProjection,
        runtime_notices: Vec<String>,
    ) -> Self {
        Self {
            runtime_projection_workspace_directory: request.workspace_directory.clone(),
            runtime_projection,
            runtime_notices,
        }
    }

    fn for_planning_workspace(
        planning_workspace_directory: &str,
        runtime_projection: PlanningRuntimeProjection,
        runtime_notices: Vec<String>,
    ) -> Self {
        Self {
            runtime_projection_workspace_directory: planning_workspace_directory.to_string(),
            runtime_projection,
            runtime_notices,
        }
    }
}
#[derive(Debug)]
pub enum OfficialCompletionCapture {
    NotApplicable,
    Cancelled,
    Captured(Box<ParallelModeOfficialCompletionReport>),
    Failed { detail: String },
    AwaitingUser { detail: String },
}
#[derive(Debug, Clone)]
pub struct PostTurnDecision {
    pub action: PostTurnContinuationAction,
    pub provenance: PostTurnEvaluationProvenance,
    pub operator_alerts: Vec<OperatorAlert>,
}
impl PostTurnDecision {
    fn from_action(completed_turn_id: String, action: PostTurnContinuationAction) -> Self {
        let operator_alerts = operator_alerts_for_action(&action);
        Self {
            action,
            provenance: PostTurnEvaluationProvenance::new(completed_turn_id),
            operator_alerts,
        }
    }

    fn from_action_with_provenance(
        action: PostTurnContinuationAction,
        provenance: PostTurnEvaluationProvenance,
    ) -> Self {
        let operator_alerts = operator_alerts_for_action(&action);
        Self {
            action,
            provenance,
            operator_alerts,
        }
    }

    fn from_application_decision(
        completed_turn_id: String,
        decision: ApplicationPostTurnDecision,
    ) -> Self {
        Self {
            action: PostTurnContinuationAction::SkipAutoFollow {
                reason: auto_follow_skip_reason_from_post_turn(decision.auto_follow_stop_reason),
            },
            provenance: PostTurnEvaluationProvenance::new(completed_turn_id)
                .with_parallel_queue_signal(decision.parallel_queue_signal),
            operator_alerts: decision.operator_alerts,
        }
    }
}
pub type PostTurnEvaluationExecution = DomainPostTurnExecution;
#[derive(Clone)]
pub struct PostTurnEvaluationExecutor {
    pub planning_feature: PlanningServices,
    pub parallel_mode_turn_service: ParallelModeTurnService,
    pub planning_worker_panel_state: PlanningWorkerPanelState,
}
impl PostTurnEvaluationExecutor {
    pub fn new(
        planning_feature: PlanningServices,
        parallel_mode_turn_service: ParallelModeTurnService,
        planning_worker_panel_state: PlanningWorkerPanelState,
    ) -> Self {
        Self {
            planning_feature,
            parallel_mode_turn_service,
            planning_worker_panel_state,
        }
    }

    // The execution order is deliberate: protect planning files first, repair
    // only when continuation can act on the result, finish official parallel
    // completions before planning queue refreshes, then derive the action
    // from the final runtime projection.
    #[tracing::instrument(level = "trace", skip(self, context, request))]
    pub fn run(
        mut self,
        context: &PostTurnEvaluationContext,
        request: &PostTurnEvaluationRequest,
    ) -> PostTurnEvaluationExecution {
        let planning_workspace_directory = context.planning_workspace_directory.as_str();
        let mut receipt_baseline = (!context.planning_settlement_paused
            && request.continuation_permit.is_current())
        .then(|| queue_receipt_baseline(&self.planning_feature, request))
        .flatten();
        event_log::emit_lazy("post_turn_evaluation_started", || {
            post_turn_event_detail(
                post_turn_log_context(context, request),
                "post_turn",
                "started",
                Some("evaluate"),
                Some(&context.current_runtime_projection),
                [
                    (
                        "planning_workspace_directory",
                        json!(planning_workspace_directory),
                    ),
                    (
                        "changed_planning_file_count",
                        json!(request.changed_planning_file_paths.len()),
                    ),
                    (
                        "post_turn_continuation_paused",
                        json!(context.continuation_paused),
                    ),
                ],
            )
        });
        let reconciliation_outcome = self.planning_feature.runtime.reconcile_post_turn(
            PlanningPostTurnReconciliationRequest {
                workspace_directory: &request.workspace_directory,
                completed_turn_id: &request.completed_turn_id,
                changed_planning_file_paths: &request.changed_planning_file_paths,
                execution_snapshot_capture: request.execution_snapshot_capture.as_ref(),
                current_runtime_projection: &context.current_runtime_projection,
            },
        );
        let reconciliation_result = reconciliation_outcome.reconciliation_result;
        let mut runtime_notices = reconciliation_result.notices.clone();
        let mut runtime_projection = reconciliation_outcome.runtime_projection;
        let mut runtime_projection_workspace_directory = request.workspace_directory.clone();
        let planning_settlement_enabled =
            !context.planning_settlement_paused && request.continuation_permit.is_current();
        if receipt_baseline.is_none() && planning_settlement_enabled {
            receipt_baseline = self
                .planning_feature
                .queue
                .load_authority_snapshot(&request.workspace_directory)
                .ok();
        }
        // Host verification may wait for durable completion. Only its later
        // capture commit holds the continuation mutex, so Pause can cancel work.
        let official_completion_capture =
            self.begin_official_completion_if_needed(context, request);
        let official_completion_capture_blocked = matches!(
            official_completion_capture,
            OfficialCompletionCapture::Cancelled
                | OfficialCompletionCapture::Failed { .. }
                | OfficialCompletionCapture::AwaitingUser { .. }
        );
        let official_completion_report = match &official_completion_capture {
            OfficialCompletionCapture::Captured(report) => Some(report.as_ref()),
            OfficialCompletionCapture::NotApplicable
            | OfficialCompletionCapture::Cancelled
            | OfficialCompletionCapture::Failed { .. }
            | OfficialCompletionCapture::AwaitingUser { .. } => None,
        };
        if let OfficialCompletionCapture::Failed { detail } = &official_completion_capture {
            runtime_notices.push(detail.clone());
            runtime_projection = PlanningRuntimeProjection::invalid(detail.clone());
        } else if let OfficialCompletionCapture::AwaitingUser { detail } =
            &official_completion_capture
        {
            runtime_notices.push(detail.clone());
            runtime_projection = runtime_projection.with_auto_follow_pause_reason(detail);
        }
        if request.continuation_permit.is_current()
            && !official_completion_capture_blocked
            && (planning_settlement_enabled || official_completion_report.is_some())
            && let Some(repair_request) = reconciliation_result.repair_request.as_ref()
        {
            let repair_outcome = self.run_hidden_planning_repairs(
                context.thread_id.as_str(),
                &request.workspace_directory,
                &request.completed_turn_id,
                repair_request,
                previous_handoff_task(context),
                &request.continuation_permit,
            );
            runtime_projection = repair_outcome.runtime_projection;
        }
        let handled_parallel_completion =
            if let Some(completion_report) = official_completion_report {
                let official_completion_outcome = self.run_official_completion_refresh(
                    context,
                    request,
                    planning_workspace_directory,
                    &runtime_projection,
                    completion_report,
                );
                runtime_notices.extend(official_completion_outcome.runtime_notices);
                runtime_projection = official_completion_outcome.runtime_projection;
                runtime_projection_workspace_directory =
                    official_completion_outcome.runtime_projection_workspace_directory;
                true
            } else {
                false
            };
        if !handled_parallel_completion
            && !official_completion_capture_blocked
            && planning_settlement_enabled
            && request.continuation_permit.is_current()
        {
            let refresh_outcome =
                self.run_planning_queue_refresh(context, request, runtime_projection.clone());
            runtime_projection = refresh_outcome.runtime_projection;
        }
        let mut post_turn_decision = if !request.continuation_permit.is_current()
            || matches!(
                official_completion_capture,
                OfficialCompletionCapture::Cancelled
            ) {
            PostTurnDecision::from_action(
                request.completed_turn_id.clone(),
                PostTurnContinuationAction::SkipAutoFollow {
                    reason: PostTurnAutoFollowSkipReason::PostTurnContinuationPaused,
                },
            )
        } else if official_completion_capture_blocked {
            PostTurnDecision::from_action(
                request.completed_turn_id.clone(),
                PostTurnContinuationAction::SkipAutoFollow {
                    reason: PostTurnAutoFollowSkipReason::PlanningBlocked,
                },
            )
        } else if handled_parallel_completion {
            PostTurnDecision::from_application_decision(
                request.completed_turn_id.clone(),
                decide_parallel_official_completion_post_turn(&runtime_projection),
            )
        } else {
            self.auto_follow_decision_from_projection(context, request, &runtime_projection)
        };
        if request.continuation_permit.is_current()
            && let Some(receipt_baseline) = receipt_baseline
            && let Ok(receipt_final) = self
                .planning_feature
                .queue
                .load_authority_snapshot(&request.workspace_directory)
            && let Ok(receipt_mutations) = self.planning_feature.queue.load_authority_mutations(
                &request.workspace_directory,
                receipt_baseline.planning_revision,
                receipt_final.planning_revision,
            )
        {
            let receipt = build_queue_mutation_receipt(
                &context.thread_id,
                &request.completed_turn_id,
                receipt_baseline.planning_revision,
                receipt_mutations,
                receipt_final,
            );
            if !receipt.entries.is_empty() {
                post_turn_decision.provenance.queue_mutation_receipt = Some(receipt);
            }
        }
        event_log::emit_lazy("post_turn_evaluation_completed", || {
            post_turn_event_detail(
                post_turn_log_context(context, request),
                "post_turn",
                "completed",
                Some(post_turn_action_decision(&post_turn_decision.action)),
                Some(&runtime_projection),
                [
                    (
                        "handled_parallel_completion",
                        json!(handled_parallel_completion),
                    ),
                    ("runtime_notices_count", json!(runtime_notices.len())),
                    (
                        "operator_alerts_count",
                        json!(post_turn_decision.operator_alerts.len()),
                    ),
                    (
                        "parallel_queue_signal",
                        json!(
                            post_turn_decision
                                .provenance
                                .parallel_queue_signal
                                .map(|signal| format!("{signal:?}"))
                        ),
                    ),
                    (
                        "action",
                        post_turn_action_log_detail(
                            &post_turn_decision.action,
                            &post_turn_decision.provenance,
                        ),
                    ),
                ],
            )
        });

        PostTurnEvaluationExecution {
            thread_id: context.thread_id.clone(),
            completed_turn_id: request.completed_turn_id.clone(),
            runtime_projection_workspace_directory,
            evaluation: PostTurnEvaluationOutcome {
                provenance: post_turn_decision.provenance,
                runtime_projection,
                planning_repair_state: None,
                runtime_notices,
                action: post_turn_decision.action,
                operator_alerts: post_turn_decision.operator_alerts,
            },
            planning_worker_panel_state: self.planning_worker_panel_state,
        }
    }
    // Planning queue refresh is the normal auto-follow path after a main-session
    // reply. It skips non-ready workspaces, honors queue-idle policy, records
    // worker panel state, and promotes justified proposals into the executable
    // queue when no actionable head exists yet.
    #[tracing::instrument(level = "trace", skip(self, context, request, current_projection))]
    pub fn run_planning_queue_refresh(
        &mut self,
        context: &PostTurnEvaluationContext,
        request: &PostTurnEvaluationRequest,
        current_projection: PlanningRuntimeProjection,
    ) -> PlanningQueueRefreshOutcome {
        let preparation = self
            .planning_feature
            .worker
            .prepare_post_turn_queue_refresh(PlanningPostTurnQueueRefreshPreparationRequest {
                workspace_directory: &request.workspace_directory,
                parent_thread_id: Some(context.thread_id.as_str())
                    .filter(|thread_id| !thread_id.trim().is_empty()),
                completed_turn_id: &request.completed_turn_id,
                latest_user_message: context.latest_user_message.as_deref(),
                latest_main_reply: context.latest_main_reply.as_deref(),
                previous_handoff_task: previous_handoff_task(context),
                current_runtime_projection: &current_projection,
            });
        let prepared = match preparation {
            PlanningPostTurnQueueRefreshPreparation::Skipped(skipped) => {
                event_log::emit_lazy("planning_worker_refresh_skipped", || {
                    planning_worker_refresh_skipped_detail(
                        post_turn_log_context(context, request),
                        skipped.reason.log_label(),
                        &skipped.runtime_projection,
                    )
                });
                return PlanningQueueRefreshOutcome {
                    runtime_projection: skipped.runtime_projection,
                };
            }
            PlanningPostTurnQueueRefreshPreparation::Ready(prepared) => prepared,
        };
        if !request.continuation_permit.is_current() {
            return PlanningQueueRefreshOutcome {
                runtime_projection: current_projection,
            };
        }
        event_log::emit_lazy("planning_worker_refresh_started", || {
            post_turn_event_detail(
                post_turn_log_context(context, request),
                "refresh",
                "started",
                Some("run_worker"),
                Some(&current_projection),
                [
                    ("mode", json!(prepared.mode_label())),
                    (
                        "latest_main_reply_chars",
                        json!(prepared.latest_main_reply_char_count()),
                    ),
                    (
                        "has_latest_user_message",
                        json!(prepared.has_latest_user_message()),
                    ),
                    (
                        "has_previous_handoff",
                        json!(prepared.has_previous_handoff()),
                    ),
                    (
                        "worker_prompt_chars",
                        json!(prepared.worker_prompt().chars().count()),
                    ),
                ],
            )
        });
        self.record_planning_worker_running(
            PlanningWorkerStatus::RefreshRunning,
            prepared.panel_operation_label(),
            prepared.worker_prompt().to_string(),
        );
        let worker_outcome = self
            .planning_feature
            .worker
            .refresh_prepared_queue_from_reply_with_permit(
                prepared.as_ref(),
                &request.continuation_permit,
            );
        let outcome = match worker_outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                let detail = if prepared.is_queue_idle_derivation() {
                    format!("planning worker queue-idle derivation failed: {error}")
                } else {
                    format!("planning worker refresh failed: {error}")
                };
                let invalid_projection = PlanningRuntimeProjection::invalid(
                    PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON,
                );
                event_log::emit_lazy("planning_worker_refresh_failed", || {
                    post_turn_event_detail(
                        post_turn_log_context(context, request),
                        "refresh",
                        "worker_failed",
                        Some("block_auto_follow"),
                        Some(&invalid_projection),
                        [
                            ("mode", json!(prepared.mode_label())),
                            ("error", json!(error.to_string())),
                            (
                                "invalid_reason",
                                json!(PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON),
                            ),
                        ],
                    )
                });
                self.record_planning_worker_failure(
                    PlanningWorkerStatus::RefreshFailed,
                    &detail,
                    &invalid_projection,
                );
                return PlanningQueueRefreshOutcome {
                    runtime_projection: invalid_projection,
                };
            }
        };

        self.record_planning_worker_outcome(PlanningWorkerStatus::RefreshSucceeded, &outcome);
        event_log::emit_lazy("planning_worker_refresh_succeeded", || {
            post_turn_event_detail(
                post_turn_log_context(context, request),
                "refresh",
                "worker_succeeded",
                Some("apply_outcome"),
                Some(&outcome.runtime_projection),
                [
                    ("mode", json!(prepared.mode_label())),
                    ("repair_requested", json!(outcome.repair_request.is_some())),
                    (
                        "task_authority_changed",
                        json!(outcome.task_authority_changed),
                    ),
                    ("notices_count", json!(outcome.notices.len())),
                    (
                        "has_worker_summary",
                        json!(outcome.worker_summary.is_some()),
                    ),
                    (
                        "has_rejected_summary",
                        json!(outcome.rejected_summary.is_some()),
                    ),
                ],
            )
        });
        let mut runtime_projection = outcome.runtime_projection.clone();
        if let Some(repair_request) = outcome.repair_request.as_ref() {
            let repair_outcome = self.run_hidden_planning_repairs(
                context.thread_id.as_str(),
                &request.workspace_directory,
                &request.completed_turn_id,
                repair_request,
                previous_handoff_task(context),
                &request.continuation_permit,
            );
            runtime_projection = if repair_outcome.resolved {
                repair_outcome.runtime_projection
            } else {
                event_log::emit_lazy("planning_worker_refresh_repair_unresolved", || {
                    post_turn_event_detail(
                        post_turn_log_context(context, request),
                        "repair",
                        "unresolved_after_refresh",
                        Some("block_auto_follow"),
                        Some(&repair_outcome.runtime_projection),
                        [
                            (
                                "repair_failure_summary",
                                json!(repair_request.failure_summary.as_str()),
                            ),
                            (
                                "invalid_reason",
                                json!(PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON),
                            ),
                        ],
                    )
                });
                PlanningRuntimeProjection::invalid(PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON)
            };
        }
        let Some(finalization) = self
            .planning_feature
            .worker
            .finalize_post_turn_queue_refresh_with_permit(
                PlanningPostTurnQueueRefreshFinalizationRequest {
                    workspace_directory: &request.workspace_directory,
                    parent_thread_id: Some(context.thread_id.as_str())
                        .filter(|thread_id| !thread_id.trim().is_empty()),
                    completed_turn_id: &request.completed_turn_id,
                    previous_handoff_task: previous_handoff_task(context),
                    previous_runtime_projection: &context.current_runtime_projection,
                    refreshed_runtime_projection: &runtime_projection,
                    queue_idle_derivation: prepared.is_queue_idle_derivation(),
                },
                &request.continuation_permit,
            )
        else {
            return PlanningQueueRefreshOutcome {
                runtime_projection: current_projection,
            };
        };
        runtime_projection = finalization.runtime_projection;
        for event in finalization.events {
            match event {
                PlanningPostTurnQueueRefreshFinalizationEvent::ProposalPromotionCompleted {
                    outcome: promotion_outcome,
                } => {
                    event_log::emit_lazy("planning_worker_proposal_promotion_completed", || {
                        post_turn_event_detail(
                            post_turn_log_context(context, request),
                            "proposal_promotion",
                            "completed",
                            promotion_outcome
                                .promoted_task_title
                                .as_ref()
                                .map(|_| "promoted")
                                .or(Some("no_promotable_proposal")),
                            Some(&promotion_outcome.runtime_projection),
                            [(
                                "promoted_task_title",
                                json!(promotion_outcome.promoted_task_title.as_deref()),
                            )],
                        )
                    });
                    self.planning_worker_panel_state.last_queue_summary =
                        planning_worker_queue_summary(&promotion_outcome.runtime_projection);
                    self.planning_worker_panel_state.last_host_detail =
                        promotion_outcome.promoted_task_title.map(|title| {
                            format!(
                                "host promoted top follow-up proposal into the executable queue: {title}"
                            )
                        });
                }
                PlanningPostTurnQueueRefreshFinalizationEvent::ProposalPromotionFailed {
                    detail,
                    runtime_projection: invalid_projection,
                } => {
                    event_log::emit_lazy("planning_worker_proposal_promotion_failed", || {
                        post_turn_event_detail(
                            post_turn_log_context(context, request),
                            "proposal_promotion",
                            "failed",
                            Some("block_auto_follow"),
                            Some(&invalid_projection),
                            [
                                ("error", json!(detail.as_str())),
                                (
                                    "invalid_reason",
                                    json!(PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON),
                                ),
                            ],
                        )
                    });
                    self.record_planning_worker_failure(
                        PlanningWorkerStatus::RefreshFailed,
                        &detail,
                        &invalid_projection,
                    );
                    return PlanningQueueRefreshOutcome {
                        runtime_projection: invalid_projection,
                    };
                }
                PlanningPostTurnQueueRefreshFinalizationEvent::QueueIdleDerivationEmpty {
                    detail,
                } => {
                    self.planning_worker_panel_state.last_host_detail = Some(detail);
                }
                PlanningPostTurnQueueRefreshFinalizationEvent::RepeatedQueueHead {
                    detail,
                    runtime_projection: guard_projection,
                } => {
                    self.planning_worker_panel_state.status = PlanningWorkerStatus::RefreshFailed;
                    self.planning_worker_panel_state.last_host_detail = Some(detail.clone());
                    event_log::emit_lazy(
                        "planning_worker_refresh_paused_repeated_queue_head",
                        || {
                            post_turn_event_detail(
                                post_turn_log_context(context, request),
                                "refresh",
                                "repeated_queue_head_guard",
                                Some("pause_auto_follow"),
                                Some(&guard_projection),
                                [("pause_reason", json!(detail.as_str()))],
                            )
                        },
                    );
                }
            }
        }

        PlanningQueueRefreshOutcome { runtime_projection }
    }

    // The final action is always derived from the latest runtime projection. Explicit
    // pause states and queue-idle stop policy win before the conversation model
    // is allowed to enqueue another prompt.
    #[tracing::instrument(level = "trace", skip(self, context, request, runtime_projection))]
    pub fn auto_follow_decision_from_projection(
        &self,
        context: &PostTurnEvaluationContext,
        request: &PostTurnEvaluationRequest,
        runtime_projection: &PlanningRuntimeProjection,
    ) -> PostTurnDecision {
        match self.planning_feature.runtime.decide_post_turn_auto_follow(
            PlanningPostTurnAutoFollowRequest {
                continuation_paused: context.continuation_paused,
                can_queue_next: context.can_queue_next,
                latest_agent_message: context.latest_main_reply.as_deref(),
                stop_keyword: context.stop_keyword.as_str(),
                stop_keyword_matched: context.stop_keyword_matched,
                no_file_changes_stop_matched: context.no_file_changes_stop_matched,
                runtime_projection,
            },
        ) {
            PlanningPostTurnAutoFollowDecision::QueuePrompt(queued_prompt) => {
                event_log::emit_lazy("auto_follow_decision", || {
                    post_turn_event_detail(
                        post_turn_log_context(context, request),
                        "auto_follow",
                        "decision",
                        Some("queue"),
                        Some(runtime_projection),
                        [
                            ("mode_label", json!(context.mode_label.as_str())),
                            ("prompt_chars", json!(queued_prompt.prompt.chars().count())),
                            (
                                "transcript_text_chars",
                                json!(queued_prompt.transcript_text.chars().count()),
                            ),
                            (
                                "handoff_task_id",
                                json!(
                                    queued_prompt
                                        .handoff_task
                                        .as_ref()
                                        .map(|task| task.task_id.as_str())
                                ),
                            ),
                        ],
                    )
                });
                PostTurnDecision::from_action_with_provenance(
                    PostTurnContinuationAction::QueueAutoPrompt(Box::new(PostTurnQueuedPrompt {
                        prompt: queued_prompt.prompt,
                        mode_label: context.mode_label.clone(),
                        transcript_text: queued_prompt.transcript_text,
                    })),
                    PostTurnEvaluationProvenance::new(request.completed_turn_id.clone())
                        .with_handoff_task(queued_prompt.handoff_task)
                        .with_parallel_queue_signal(
                            context
                                .parallel_mode_enabled
                                .then_some(ParallelModePostTurnQueueSignal::AutoFollowQueued),
                        ),
                )
            }
            PlanningPostTurnAutoFollowDecision::Skip(reason) => {
                let reason = auto_follow_skip_reason_from_planning(reason);
                event_log::emit_lazy("auto_follow_decision", || {
                    post_turn_event_detail(
                        post_turn_log_context(context, request),
                        "auto_follow",
                        "decision",
                        Some("skip"),
                        Some(runtime_projection),
                        [("reason", json!(format!("{:?}", reason)))],
                    )
                });
                PostTurnDecision::from_action(
                    request.completed_turn_id.clone(),
                    PostTurnContinuationAction::SkipAutoFollow { reason },
                )
            }
        }
    }
}

fn auto_follow_skip_reason_from_post_turn(
    reason: PostTurnAutoFollowStopReason,
) -> PostTurnAutoFollowSkipReason {
    match reason {
        PostTurnAutoFollowStopReason::PlanningQueueDrained => {
            PostTurnAutoFollowSkipReason::PlanningQueueDrained
        }
        PostTurnAutoFollowStopReason::ParallelSessionCompleted => {
            PostTurnAutoFollowSkipReason::ParallelSessionCompleted
        }
    }
}

fn auto_follow_skip_reason_from_planning(
    reason: PlanningPostTurnAutoFollowSkipReason,
) -> PostTurnAutoFollowSkipReason {
    match reason {
        PlanningPostTurnAutoFollowSkipReason::PostTurnContinuationPaused => {
            PostTurnAutoFollowSkipReason::PostTurnContinuationPaused
        }
        PlanningPostTurnAutoFollowSkipReason::PlanningQueueDrained => {
            PostTurnAutoFollowSkipReason::PlanningQueueDrained
        }
        PlanningPostTurnAutoFollowSkipReason::PlanningQueueIdlePolicyStop => {
            PostTurnAutoFollowSkipReason::PlanningQueueIdlePolicyStop
        }
        PlanningPostTurnAutoFollowSkipReason::LimitReached => {
            PostTurnAutoFollowSkipReason::LimitReached
        }
        PlanningPostTurnAutoFollowSkipReason::NoAgentReply => {
            PostTurnAutoFollowSkipReason::NoAgentReply
        }
        PlanningPostTurnAutoFollowSkipReason::StopKeywordMatched => {
            PostTurnAutoFollowSkipReason::StopKeywordMatched
        }
        PlanningPostTurnAutoFollowSkipReason::NoFileChanges => {
            PostTurnAutoFollowSkipReason::NoFileChanges
        }
        PlanningPostTurnAutoFollowSkipReason::PlanningBlocked => {
            PostTurnAutoFollowSkipReason::PlanningBlocked
        }
        PlanningPostTurnAutoFollowSkipReason::PlanningQueueHeadRequired => {
            PostTurnAutoFollowSkipReason::PlanningQueueHeadRequired
        }
        PlanningPostTurnAutoFollowSkipReason::PlanningRepeatedQueueHead => {
            PostTurnAutoFollowSkipReason::PlanningRepeatedQueueHead
        }
    }
}

fn operator_alerts_for_action(action: &PostTurnContinuationAction) -> Vec<OperatorAlert> {
    match action {
        PostTurnContinuationAction::SkipAutoFollow {
            reason: PostTurnAutoFollowSkipReason::PlanningQueueDrained,
        } => vec![OperatorAlert::planning_queue_drained()],
        PostTurnContinuationAction::QueueAutoPrompt(_)
        | PostTurnContinuationAction::SkipAutoFollow { .. } => Vec::new(),
    }
}

// Timeout fallback reports a failed refresh while returning control to the main
// session. The shared generation is invalidated first, so a background worker
// that finishes later cannot apply hidden planning results or enqueue a prompt.
fn post_turn_evaluation_timeout_execution(
    context: &PostTurnEvaluationContext,
    request: &PostTurnEvaluationRequest,
    timeout: Duration,
) -> PostTurnEvaluationExecution {
    let message = format!(
        "post-turn planning worker evaluation timed out after {} seconds",
        timeout.as_secs()
    );
    PostTurnEvaluationExecution {
        thread_id: context.thread_id.clone(),
        completed_turn_id: request.completed_turn_id.clone(),
        runtime_projection_workspace_directory: request.workspace_directory.clone(),
        evaluation: PostTurnEvaluationOutcome {
            provenance: PostTurnEvaluationProvenance::new(request.completed_turn_id.clone()),
            runtime_projection: PlanningRuntimeProjection::invalid(message.clone()),
            planning_repair_state: None,
            runtime_notices: vec![message.clone()],
            action: PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PostTurnEvaluationTimedOut,
            },
            operator_alerts: Vec::new(),
        },
        planning_worker_panel_state: PlanningWorkerPanelState {
            status: PlanningWorkerStatus::RefreshFailed,
            last_operation_label: Some("post-turn".to_string()),
            last_summary: Some(message),
            last_rejected_summary: None,
            last_queue_summary: Some("planning refresh timed out".to_string()),
            last_notice_detail: None,
            last_prompt: None,
            last_response: None,
            last_host_detail: Some(
                "host recovered the main-session from a stalled post-turn planning worker evaluation"
                    .to_string(),
            ),
        },
    }
}

pub fn post_turn_evaluation_failure_execution(
    context: &PostTurnEvaluationContext,
    request: &PostTurnEvaluationRequest,
    message: String,
) -> PostTurnEvaluationExecution {
    PostTurnEvaluationExecution {
        thread_id: context.thread_id.clone(),
        completed_turn_id: request.completed_turn_id.clone(),
        runtime_projection_workspace_directory: request.workspace_directory.clone(),
        evaluation: PostTurnEvaluationOutcome {
            provenance: PostTurnEvaluationProvenance::new(request.completed_turn_id.clone()),
            runtime_projection: PlanningRuntimeProjection::invalid(message.clone()),
            planning_repair_state: None,
            runtime_notices: vec![message.clone()],
            action: PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PlanningBlocked,
            },
            operator_alerts: Vec::new(),
        },
        planning_worker_panel_state: PlanningWorkerPanelState {
            status: PlanningWorkerStatus::RefreshFailed,
            last_operation_label: Some("post-turn".to_string()),
            last_summary: Some(message),
            last_rejected_summary: None,
            last_queue_summary: Some("planning refresh failed".to_string()),
            last_notice_detail: None,
            last_prompt: None,
            last_response: None,
            last_host_detail: Some(
                "host blocked continuation because the post-turn evaluator terminated unexpectedly"
                    .to_string(),
            ),
        },
    }
}
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    use crate::application::port::outbound::planning_task_repository_port::{
        PlanningTaskAuthorityMutationAudit, task_authority_mutation_records,
    };

    use crate::domain::planning::{
        OriginSessionKind, PriorityQueueProjection, PriorityQueueSkippedTask,
        TaskAuthorityDocument, TaskDefinition, TaskMutationProvenance, TaskStatus,
    };

    #[test]
    fn post_turn_evaluator_boundary_uses_context_not_conversation_model() {
        let source = include_str!("post_turn_evaluation.rs");
        let official_completion_source =
            include_str!("post_turn_evaluation/official_completion.rs");
        let legacy_run_signature =
            ["fn run(\n        mut self,\n        conversation: &ConversationViewModel"].concat();
        let legacy_refresh_signature = [
            "fn run_planning_queue_refresh(\n        &mut self,\n        conversation: &ConversationViewModel",
        ]
        .concat();
        let legacy_fallback_name = ["fallback", "_conversation"].concat();

        assert!(source.contains("struct PostTurnEvaluationContext"));
        assert!(!source.contains(&legacy_run_signature));
        assert!(!source.contains(&legacy_refresh_signature));
        assert!(!source.contains(&legacy_fallback_name));
        assert!(!official_completion_source.contains("conversation: &ConversationViewModel"));
    }

    #[test]
    fn queue_receipt_diff_reports_completed_and_new_tasks_from_authority() {
        let current = task_definition("current", "Current work", TaskStatus::Ready);
        let mut completed = current.clone();
        completed.status = TaskStatus::Done;
        completed.updated_at = "2026-07-15T01:00:00Z".to_string();
        completed.provenance = TaskMutationProvenance::new(OriginSessionKind::Main)
            .with_thread_turn(Some("thread-1".to_string()), Some("turn-1".to_string()));
        let mut created = task_definition("follow-up", "Follow-up work", TaskStatus::Proposed);
        created.provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
            .with_parent(Some("thread-1".to_string()), Some("turn-1".to_string()));
        let mut foreign = task_definition("foreign", "Unrelated work", TaskStatus::Ready);
        foreign.provenance = TaskMutationProvenance::new(OriginSessionKind::System)
            .with_thread_turn(None, Some("turn-1".to_string()));
        let mutation = |task: &TaskDefinition,
                        mutation_kind: PlanningTaskAuthorityMutationKind,
                        before_status| PlanningTaskAuthorityMutationRecord {
            planning_revision: 5,
            task_id: task.id.clone(),
            task_title: task.title.clone(),
            mutation_kind,
            before_status,
            before_updated_at: before_status.map(|_| "2026-07-15T00:00:00Z".to_string()),
            after_status: Some(task.status),
            after_updated_at: Some(task.updated_at.clone()),
            after_task: Some(task.clone()),
            legacy_source_turn_id: None,
            provenance: task.provenance.clone(),
        };
        let mutations = vec![
            mutation(
                &completed,
                PlanningTaskAuthorityMutationKind::Updated,
                Some(TaskStatus::Ready),
            ),
            mutation(&created, PlanningTaskAuthorityMutationKind::Created, None),
            mutation(&foreign, PlanningTaskAuthorityMutationKind::Created, None),
        ];

        let receipt = build_queue_mutation_receipt(
            "thread-1",
            "turn-1",
            4,
            mutations,
            PlanningQueueAuthoritySnapshot {
                planning_revision: 5,
                tasks: vec![completed, created, foreign],
            },
        );

        assert_eq!(receipt.planning_revision, 5);
        assert_eq!(receipt.entries.len(), 2);
        assert_eq!(
            receipt.entries[0].mutation_kind,
            PlanningQueueMutationKind::Updated
        );
        assert_eq!(receipt.entries[0].before_status, Some(TaskStatus::Ready));
        assert_eq!(receipt.entries[0].after_status, TaskStatus::Done);
        assert_eq!(
            receipt.entries[1].mutation_kind,
            PlanningQueueMutationKind::Created
        );
        assert_eq!(receipt.entries[1].after_status, TaskStatus::Proposed);
        assert_eq!(receipt.cancellable_created_entries().count(), 1);
    }

    #[test]
    fn queue_receipt_journal_preserves_creation_ownership_across_concurrent_writes() {
        let current_provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
            .with_parent(Some("thread-1".to_string()), Some("turn-1".to_string()));
        let foreign_provenance = TaskMutationProvenance::new(OriginSessionKind::System)
            .with_thread_turn(None, Some("turn-1".to_string()));
        let record = |revision,
                      task_id: &str,
                      kind,
                      before_status,
                      after_updated_at: &str,
                      provenance: TaskMutationProvenance| {
            let mut after_task = task_definition(task_id, task_id, TaskStatus::Ready);
            after_task.updated_at = after_updated_at.to_string();
            after_task.provenance = provenance.clone();
            PlanningTaskAuthorityMutationRecord {
                planning_revision: revision,
                task_id: task_id.to_string(),
                task_title: task_id.to_string(),
                mutation_kind: kind,
                before_status,
                before_updated_at: before_status.map(|_| "before".to_string()),
                after_status: Some(TaskStatus::Ready),
                after_updated_at: Some(after_updated_at.to_string()),
                after_task: Some(after_task),
                legacy_source_turn_id: None,
                provenance,
            }
        };
        let mutations = vec![
            record(
                11,
                "external-created",
                PlanningTaskAuthorityMutationKind::Updated,
                Some(TaskStatus::Proposed),
                "current-update",
                current_provenance.clone(),
            ),
            record(
                12,
                "current-then-foreign",
                PlanningTaskAuthorityMutationKind::Created,
                None,
                "current-create",
                current_provenance.clone(),
            ),
            record(
                12,
                "current-foreign-current",
                PlanningTaskAuthorityMutationKind::Created,
                None,
                "same-second",
                current_provenance.clone(),
            ),
            record(
                13,
                "current-foreign-current",
                PlanningTaskAuthorityMutationKind::Updated,
                Some(TaskStatus::Ready),
                "same-second",
                foreign_provenance.clone(),
            ),
            record(
                14,
                "current-foreign-current",
                PlanningTaskAuthorityMutationKind::Updated,
                Some(TaskStatus::Ready),
                "same-second",
                current_provenance.clone(),
            ),
            record(
                12,
                "current-unchanged",
                PlanningTaskAuthorityMutationKind::Created,
                None,
                "current-stable",
                current_provenance.clone(),
            ),
            record(
                15,
                "foreign-unrelated",
                PlanningTaskAuthorityMutationKind::Created,
                None,
                "foreign-unrelated",
                foreign_provenance,
            ),
        ];
        let final_task = |id: &str, updated_at: &str| {
            let mut task = task_definition(id, id, TaskStatus::Ready);
            task.updated_at = updated_at.to_string();
            task
        };
        let mut externally_rewritten = final_task("current-then-foreign", "current-create");
        externally_rewritten.title = "Foreign title rewrite".to_string();
        externally_rewritten.provenance = current_provenance.clone();
        let mut external_created = final_task("external-created", "current-update");
        external_created.provenance = current_provenance.clone();
        let mut current_unchanged = final_task("current-unchanged", "current-stable");
        current_unchanged.provenance = current_provenance;
        let mut contaminated = final_task("current-foreign-current", "same-second");
        contaminated.provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
            .with_parent(Some("thread-1".to_string()), Some("turn-1".to_string()));

        let receipt = build_queue_mutation_receipt(
            "thread-1",
            "turn-1",
            10,
            mutations,
            PlanningQueueAuthoritySnapshot {
                planning_revision: 15,
                tasks: vec![
                    external_created,
                    externally_rewritten,
                    current_unchanged,
                    contaminated,
                    final_task("foreign-unrelated", "foreign-unrelated"),
                ],
            },
        );

        assert_eq!(receipt.entries.len(), 4);
        let external = receipt
            .entries
            .iter()
            .find(|entry| entry.task_id == "external-created")
            .unwrap();
        assert_eq!(external.mutation_kind, PlanningQueueMutationKind::Updated);
        let changed = receipt
            .entries
            .iter()
            .find(|entry| entry.task_id == "current-then-foreign")
            .unwrap();
        assert_eq!(changed.mutation_kind, PlanningQueueMutationKind::Created);
        assert!(!changed.unchanged_since_mutation);
        assert!(!changed.is_created_and_cancellable());
        let stable = receipt
            .entries
            .iter()
            .find(|entry| entry.task_id == "current-unchanged")
            .unwrap();
        assert!(stable.unchanged_since_mutation);
        assert!(stable.is_created_and_cancellable());
        let contaminated = receipt
            .entries
            .iter()
            .find(|entry| entry.task_id == "current-foreign-current")
            .unwrap();
        assert!(!contaminated.unchanged_since_mutation);
        assert!(!contaminated.is_created_and_cancellable());
    }

    #[test]
    fn queue_receipt_requires_origin_specific_thread_and_turn_pairs() {
        let mut task = task_definition("task-1", "Task 1", TaskStatus::Ready);
        task.provenance = TaskMutationProvenance::new(OriginSessionKind::Main)
            .with_thread_turn(Some("other-thread".to_string()), Some("turn-1".to_string()))
            .with_parent(Some("thread-1".to_string()), Some("turn-1".to_string()));
        let mut mutation = PlanningTaskAuthorityMutationRecord {
            planning_revision: 1,
            task_id: task.id.clone(),
            task_title: task.title.clone(),
            mutation_kind: PlanningTaskAuthorityMutationKind::Created,
            before_status: None,
            before_updated_at: None,
            after_status: Some(task.status),
            after_updated_at: Some(task.updated_at.clone()),
            after_task: Some(task.clone()),
            legacy_source_turn_id: None,
            provenance: task.provenance.clone(),
        };

        assert!(!task_mutation_belongs_to_turn(
            &mutation, "thread-1", "turn-1"
        ));

        mutation.provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
            .with_thread_turn(
                Some("worker-thread".to_string()),
                Some("turn-1".to_string()),
            )
            .with_parent(Some("other-thread".to_string()), Some("turn-1".to_string()));
        assert!(!task_mutation_belongs_to_turn(
            &mutation, "thread-1", "turn-1"
        ));

        mutation.provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
            .with_parent(Some("thread-1".to_string()), Some("turn-1".to_string()));
        assert!(task_mutation_belongs_to_turn(
            &mutation, "thread-1", "turn-1"
        ));
    }

    #[test]
    fn queue_receipt_rejects_plain_rewrite_absorbed_by_later_current_promotion() {
        let current_provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
            .with_parent(Some("thread-1".to_string()), Some("turn-1".to_string()));
        let mut proposed = task_definition("task-1", "Current title", TaskStatus::Proposed);
        proposed.provenance = current_provenance.clone();
        proposed.updated_at = "created".to_string();
        let proposed_authority = TaskAuthorityDocument {
            version: 1,
            tasks: vec![proposed.clone()],
        };
        let task_id = proposed.id.clone();
        let current_audit = PlanningTaskAuthorityMutationAudit {
            task_ids: std::slice::from_ref(&task_id),
            legacy_source_turn_id: None,
            provenance: &current_provenance,
        };
        let mut mutations =
            task_authority_mutation_records(None, &proposed_authority, 11, Some(current_audit));

        let mut externally_rewritten = proposed;
        externally_rewritten.title = "Admin title contribution".to_string();
        let rewritten_authority = TaskAuthorityDocument {
            version: 1,
            tasks: vec![externally_rewritten.clone()],
        };
        mutations.extend(task_authority_mutation_records(
            Some(&proposed_authority),
            &rewritten_authority,
            12,
            None,
        ));

        let mut promoted = externally_rewritten;
        promoted.status = TaskStatus::Ready;
        promoted.updated_at = "promoted".to_string();
        let promoted_authority = TaskAuthorityDocument {
            version: 1,
            tasks: vec![promoted.clone()],
        };
        mutations.extend(task_authority_mutation_records(
            Some(&rewritten_authority),
            &promoted_authority,
            13,
            Some(current_audit),
        ));

        let receipt = build_queue_mutation_receipt(
            "thread-1",
            "turn-1",
            10,
            mutations,
            PlanningQueueAuthoritySnapshot {
                planning_revision: 13,
                tasks: vec![promoted],
            },
        );

        assert_eq!(receipt.entries.len(), 1);
        assert_eq!(
            receipt.entries[0].mutation_kind,
            PlanningQueueMutationKind::Created
        );
        assert!(!receipt.entries[0].unchanged_since_mutation);
        assert!(!receipt.created_batch_is_cancellable());
    }

    #[test]
    fn parallel_completion_reports_drained_queue_when_official_refresh_finishes_all_work() {
        let runtime_projection = PlanningRuntimeProjection::ready_with_queue_projection(
            "Planning Context".to_string(),
            "queue idle: no executable planning task".to_string(),
            None,
            None,
            PriorityQueueProjection {
                next_task: None,
                active_tasks: Vec::new(),
                proposed_tasks: Vec::new(),
                skipped_tasks: vec![PriorityQueueSkippedTask {
                    task_id: "done-task".to_string(),
                    task_title: "Finished parallel task".to_string(),
                    direction_id: "general-workstream".to_string(),
                    status: TaskStatus::Done,
                    reason: "status done is not executable".to_string(),
                }],
            },
        );

        let decision = PostTurnDecision::from_application_decision(
            "turn-1".to_string(),
            decide_parallel_official_completion_post_turn(&runtime_projection),
        );
        let PostTurnContinuationAction::SkipAutoFollow { reason } = decision.action else {
            panic!("parallel completion should skip auto-follow");
        };

        assert_eq!(reason, PostTurnAutoFollowSkipReason::PlanningQueueDrained);
        assert_eq!(decision.provenance.completed_turn_id, "turn-1");
        assert_eq!(decision.provenance.parallel_queue_signal, None);
        assert_eq!(decision.operator_alerts.len(), 1);
        assert_eq!(
            decision.operator_alerts[0].title,
            "All planning tasks complete"
        );
    }

    #[test]
    fn parallel_completion_keeps_supervisor_handoff_when_queue_still_has_work() {
        let runtime_projection = PlanningRuntimeProjection::invalid("planning still blocked");

        let decision = PostTurnDecision::from_application_decision(
            "turn-1".to_string(),
            decide_parallel_official_completion_post_turn(&runtime_projection),
        );
        let PostTurnContinuationAction::SkipAutoFollow { reason } = decision.action else {
            panic!("parallel completion should skip auto-follow");
        };

        assert_eq!(
            reason,
            PostTurnAutoFollowSkipReason::ParallelSessionCompleted
        );
        assert_eq!(
            decision.provenance.parallel_queue_signal,
            Some(ParallelModePostTurnQueueSignal::ParallelCompletionFinalized)
        );
        assert!(decision.operator_alerts.is_empty());
    }

    #[test]
    fn timeout_execution_returns_blocked_action_and_failed_panel_state() {
        let context = test_context(ready_projection(Some(queue_task())));
        let request = test_request(context.clone());

        let execution =
            post_turn_evaluation_timeout_execution(&context, &request, Duration::from_secs(7));

        assert_eq!(execution.thread_id, "thread-1");
        assert_eq!(execution.completed_turn_id, "turn-1");
        assert_eq!(
            execution.evaluation.action,
            PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PostTurnEvaluationTimedOut
            }
        );
        assert_eq!(
            execution.evaluation.runtime_projection.failure_reason(),
            Some("post-turn planning worker evaluation timed out after 7 seconds")
        );
        assert_eq!(
            execution.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert_eq!(
            execution
                .planning_worker_panel_state
                .last_queue_summary
                .as_deref(),
            Some("planning refresh timed out")
        );
    }

    #[test]
    fn operator_alerts_only_surface_planning_queue_drained_skip() {
        assert_eq!(
            operator_alerts_for_action(&PostTurnContinuationAction::QueueAutoPrompt(Box::new(
                PostTurnQueuedPrompt {
                    prompt: "continue".to_string(),
                    mode_label: "auto".to_string(),
                    transcript_text: "queued".to_string(),
                },
            ))),
            Vec::<OperatorAlert>::new()
        );
        assert_eq!(
            operator_alerts_for_action(&PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::NoAgentReply,
            }),
            Vec::<OperatorAlert>::new()
        );

        let alerts = operator_alerts_for_action(&PostTurnContinuationAction::SkipAutoFollow {
            reason: PostTurnAutoFollowSkipReason::PlanningQueueDrained,
        });

        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].title, "All planning tasks complete");
    }

    #[test]
    fn planning_skip_reason_mapping_covers_all_post_turn_action_variants() {
        let cases = [
            (
                PlanningPostTurnAutoFollowSkipReason::PostTurnContinuationPaused,
                PostTurnAutoFollowSkipReason::PostTurnContinuationPaused,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::PlanningQueueDrained,
                PostTurnAutoFollowSkipReason::PlanningQueueDrained,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::PlanningQueueIdlePolicyStop,
                PostTurnAutoFollowSkipReason::PlanningQueueIdlePolicyStop,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::LimitReached,
                PostTurnAutoFollowSkipReason::LimitReached,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::NoAgentReply,
                PostTurnAutoFollowSkipReason::NoAgentReply,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::StopKeywordMatched,
                PostTurnAutoFollowSkipReason::StopKeywordMatched,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::NoFileChanges,
                PostTurnAutoFollowSkipReason::NoFileChanges,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::PlanningBlocked,
                PostTurnAutoFollowSkipReason::PlanningBlocked,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::PlanningQueueHeadRequired,
                PostTurnAutoFollowSkipReason::PlanningQueueHeadRequired,
            ),
            (
                PlanningPostTurnAutoFollowSkipReason::PlanningRepeatedQueueHead,
                PostTurnAutoFollowSkipReason::PlanningRepeatedQueueHead,
            ),
        ];

        for (planning_reason, post_turn_reason) in cases {
            assert_eq!(
                auto_follow_skip_reason_from_planning(planning_reason),
                post_turn_reason
            );
        }
        assert_eq!(
            auto_follow_skip_reason_from_post_turn(
                PostTurnAutoFollowStopReason::PlanningQueueDrained,
            ),
            PostTurnAutoFollowSkipReason::PlanningQueueDrained
        );
        assert_eq!(
            auto_follow_skip_reason_from_post_turn(
                PostTurnAutoFollowStopReason::ParallelSessionCompleted,
            ),
            PostTurnAutoFollowSkipReason::ParallelSessionCompleted
        );
    }
}
