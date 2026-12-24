use super::test_support::*;
use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::adapter::outbound::github::GithubAutomationAdapter;
use crate::application::port::outbound::github_automation_port::{
    GithubAutomationCapabilities, GithubAutomationPort, GithubAutomationPullRequest,
    GithubRepositoryVisibility,
};
use crate::application::port::outbound::planning_authority_port::NoopPlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit,
    PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::{
    NoopPlanningWorkerPort, PlanningWorkerPort, PlanningWorkerRequest, PlanningWorkerResponse,
    test_planning_worker_runtime_envelope,
};
use crate::application::service::parallel_mode::ParallelModeService;
use crate::application::service::parallel_mode::turn::ParallelModeTurnService;
use crate::application::service::planning::feature::PlanningFeature as PlanningServices;
use crate::application::service::planning::runtime::facade::PlanningTaskHandoff;
use crate::application::service::planning::runtime::prompt::PlanningRuntimeProjection;
use crate::application::service::planning::task_tool::{
    PlanningTaskCreatePayload, PlanningTaskToolCreateRequest, PlanningTaskToolRequest,
    PlanningTaskToolService,
};
use crate::application::service::planning::use_cases::PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON;
use crate::application::service::planning::{
    OFFICIAL_COMPLETION_REFRESH_FAILURE_BLOCK_REASON, PlanningOfficialCompletionRefreshContract,
    PlanningOfficialCompletionRefreshPayload, PlanningRuntimeWorkspaceStatus,
    PlanningWorkerRunOutcome,
};
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeCapabilityKey,
    ParallelModeCapabilitySnapshot, ParallelModeCapabilityState,
    ParallelModeLiveSessionDetailDefaults, ParallelModePostTurnQueueSignal,
    ParallelModeSlotLeaseRequest, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
};
use crate::domain::planning::{
    DirectionCatalogDocument, DirectionDefinition, DirectionState, OriginSessionKind,
    PlanningQueueMutationKind, PriorityQueueService, QueueIdleConfig, QueueIdlePolicy,
    TaskAuthorityDocument, TaskDefinition, TaskStatus,
};
use std::collections::VecDeque;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
mod automatic_verification;

#[test]
fn queue_refresh_skip_keeps_projection_and_preserves_existing_panel_state() {
    with_test_event_logging(|| {
        let mut executor = test_executor();
        executor.planning_worker_panel_state.status = PlanningWorkerStatus::RefreshSucceeded;
        executor.planning_worker_panel_state.last_summary = Some("previous summary".to_string());
        let mut context = test_context(PlanningRuntimeProjection::invalid("planning blocked"));
        context.latest_main_reply = Some("worker reply".to_string());
        let request = test_request(context.clone());

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            outcome.runtime_projection.failure_reason(),
            Some("planning blocked")
        );
        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshSucceeded
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some("previous summary")
        );
    });
}

#[test]
fn service_evaluate_auto_follow_off_still_settles_queue_without_next_prompt() {
    with_test_event_logging(|| {
        let service = test_service();
        let mut context = test_context(ready_projection(Some(queue_task())));
        let workspace = TempPlanningWorkspace::new_git("post-turn-paused");
        let workspace_directory = workspace.path.clone();
        context.planning_workspace_directory = workspace_directory.clone();
        context.continuation_paused = true;
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace_directory;
        request.planning_worker_panel_state.status = PlanningWorkerStatus::RefreshSucceeded;
        request.planning_worker_panel_state.last_summary = Some("previous summary".to_string());

        let execution = service.evaluate(request);

        assert_eq!(
            execution.evaluation.action,
            PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PostTurnContinuationPaused
            }
        );
        assert_eq!(
            execution.evaluation.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyNoTask
        );
        assert!(
            execution
                .evaluation
                .runtime_projection
                .queue_head()
                .is_none()
        );
        assert!(execution.evaluation.runtime_notices.is_empty());
        assert_eq!(
            execution.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshSucceeded
        );
        assert_eq!(
            execution
                .planning_worker_panel_state
                .last_summary
                .as_deref(),
            Some("planning worker disabled")
        );
        let receipt = execution.evaluation.provenance.queue_mutation_receipt;
        assert!(receipt.is_none());
    });
}

#[test]
fn service_evaluate_explicit_stop_skips_queue_settlement() {
    with_test_event_logging(|| {
        let service = test_service();
        let mut context = test_context(ready_projection(Some(queue_task())));
        let workspace = TempPlanningWorkspace::new_git("post-turn-explicit-stop");
        context.planning_workspace_directory = workspace.path.clone();
        context.continuation_paused = true;
        context.planning_settlement_paused = true;
        let mut request = test_request(context);
        request.workspace_directory = workspace.path.clone();
        request.planning_worker_panel_state.status = PlanningWorkerStatus::RefreshSucceeded;
        request.planning_worker_panel_state.last_summary = Some("previous summary".to_string());

        let execution = service.evaluate(request);

        assert_eq!(
            execution.evaluation.action,
            PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PostTurnContinuationPaused
            }
        );
        assert!(
            execution
                .evaluation
                .provenance
                .queue_mutation_receipt
                .is_none()
        );
        assert_eq!(
            execution
                .planning_worker_panel_state
                .last_summary
                .as_deref(),
            Some("previous summary")
        );
    });
}

#[test]
fn service_receipt_detects_tool_only_worker_mutation_with_empty_final_commands() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new_git("post-turn-tool-only-receipt");
        seed_ready_queue_authority(&workspace.path);
        let repository = Arc::new(NoopPlanningTaskRepositoryPort);
        let worker = Arc::new(ToolOnlyMutationWorkerPort {
            repository: repository.clone(),
        });
        let planning = PlanningServices::from_ports(
            Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
            Arc::new(NoopPlanningAuthorityPort::default()),
            repository.clone(),
            worker,
        );
        let service = PostTurnEvaluationService::new(
            planning,
            ParallelModeTurnService::new(ParallelModeService::new(
                Arc::new(SqlitePlanningAuthorityAdapter::new()),
                Arc::new(GithubAutomationAdapter::new()),
                Arc::new(GitParallelModeRuntimeAdapter::new()),
            )),
        );
        let baseline = repository
            .load_task_authority_snapshot(&workspace.path)
            .unwrap()
            .unwrap();
        let mut context = test_context(ready_projection(Some(queue_task())));
        context.planning_workspace_directory = workspace.path.clone();
        context.continuation_paused = true;
        let mut request = test_request(context);
        request.workspace_directory = workspace.path.clone();
        request.execution_snapshot_capture = Some(
            crate::application::service::planning::PlanningTurnExecutionSnapshotCapture::ready(
                workspace.path.clone(),
                crate::application::service::planning::PlanningExecutionSnapshot {
                    result_output_markdown: None,
                    planning_revision: Some(baseline.planning_revision),
                    task_authority: Some(baseline.task_authority),
                },
            ),
        );

        let execution = service.evaluate(request);
        let receipt = execution
            .evaluation
            .provenance
            .queue_mutation_receipt
            .expect("tool-only mutation should produce a receipt");

        assert!(receipt.entries.iter().any(|entry| {
            entry.mutation_kind == PlanningQueueMutationKind::Created
                && entry.task_title == "Tool-only follow-up"
        }));
        assert_eq!(
            execution.evaluation.action,
            PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PostTurnContinuationPaused
            }
        );
    });
}

#[test]
fn service_receipt_folds_current_turn_proposal_promotion_into_created_entry() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new_git("post-turn-tool-promotion-receipt");
        seed_queue_idle_review_authority(&workspace.path);
        let repository = Arc::new(NoopPlanningTaskRepositoryPort);
        let worker = Arc::new(ToolOnlyMutationWorkerPort {
            repository: repository.clone(),
        });
        let planning = PlanningServices::from_ports(
            Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
            Arc::new(NoopPlanningAuthorityPort::default()),
            repository.clone(),
            worker,
        );
        let service = PostTurnEvaluationService::new(
            planning,
            ParallelModeTurnService::new(ParallelModeService::new(
                Arc::new(SqlitePlanningAuthorityAdapter::new()),
                Arc::new(GithubAutomationAdapter::new()),
                Arc::new(GitParallelModeRuntimeAdapter::new()),
            )),
        );
        let baseline = repository
            .load_task_authority_snapshot(&workspace.path)
            .unwrap()
            .unwrap();
        let mut context = test_context(ready_projection(None));
        context.planning_workspace_directory = workspace.path.clone();
        context.continuation_paused = true;
        let mut request = test_request(context);
        request.workspace_directory = workspace.path.clone();
        request.execution_snapshot_capture = Some(
            crate::application::service::planning::PlanningTurnExecutionSnapshotCapture::ready(
                workspace.path.clone(),
                crate::application::service::planning::PlanningExecutionSnapshot {
                    result_output_markdown: None,
                    planning_revision: Some(baseline.planning_revision),
                    task_authority: Some(baseline.task_authority),
                },
            ),
        );

        let execution = service.evaluate(request);
        let receipt = execution
            .evaluation
            .provenance
            .queue_mutation_receipt
            .expect("created proposal and host promotion should produce one receipt");
        let entry = receipt
            .entries
            .iter()
            .find(|entry| entry.task_title == "Tool-only follow-up")
            .expect("tool-created task should remain attributed to the completed turn");

        assert_eq!(entry.mutation_kind, PlanningQueueMutationKind::Created);
        assert_eq!(entry.after_status, TaskStatus::Ready);
        assert!(entry.unchanged_since_mutation);
    });
}

#[test]
fn service_evaluate_enabled_request_runs_refresh_and_surfaces_drained_alert() {
    with_test_event_logging(|| {
        let service = test_service();
        let mut context = test_context(ready_projection(Some(queue_task())));
        let workspace = TempPlanningWorkspace::new_git("post-turn-enabled-refresh");
        let workspace_directory = workspace.path.clone();
        context.planning_workspace_directory = workspace_directory.clone();
        let mut request = test_request(context);
        request.workspace_directory = workspace_directory;

        let execution = service.evaluate(request);

        assert_eq!(
            execution.evaluation.action,
            PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PlanningQueueDrained
            }
        );
        assert_eq!(
            execution.evaluation.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyNoTask
        );
        assert_eq!(execution.evaluation.operator_alerts.len(), 1);
        assert_eq!(
            execution.evaluation.operator_alerts[0].title,
            "All planning tasks complete"
        );
        assert_eq!(
            execution.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshSucceeded
        );
        assert_eq!(
            execution
                .planning_worker_panel_state
                .last_summary
                .as_deref(),
            Some("planning worker disabled")
        );
    });
}

#[test]
fn service_evaluate_with_timeout_returns_completed_execution_before_deadline() {
    let service = test_service();
    let mut context = test_context(ready_projection(Some(queue_task())));
    let workspace = TempPlanningWorkspace::new_git("post-turn-timeout-success");
    let workspace_directory = workspace.path.clone();
    context.planning_workspace_directory = workspace_directory.clone();
    let mut request = test_request(context);
    request.workspace_directory = workspace_directory;

    let execution = service.evaluate_with_timeout(request, Duration::from_secs(5));

    assert_eq!(execution.thread_id, "thread-1");
    assert_eq!(execution.completed_turn_id, "turn-1");
    assert_eq!(
        execution.evaluation.action,
        PostTurnContinuationAction::SkipAutoFollow {
            reason: PostTurnAutoFollowSkipReason::PlanningQueueDrained
        }
    );
    assert_eq!(
        execution.planning_worker_panel_state.status,
        PlanningWorkerStatus::RefreshSucceeded
    );
}

#[test]
fn service_timeout_invalidates_inflight_hidden_worker_generation() {
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (returned_tx, returned_rx) = std::sync::mpsc::channel();
    let worker = Arc::new(BlockingPlanningWorkerPort {
        started_tx,
        release_rx: Mutex::new(release_rx),
        returned_tx,
    });
    let service = test_service_with_worker(worker);
    let mut context = test_context(ready_projection(Some(queue_task())));
    let workspace = TempPlanningWorkspace::new_git("post-turn-timeout-cancel");
    context.planning_workspace_directory = workspace.path.clone();
    let mut request = test_request(context);
    request.workspace_directory = workspace.path.clone();
    let permit = request.continuation_permit.clone();
    let (execution_tx, execution_rx) = std::sync::mpsc::channel();

    let evaluator = std::thread::spawn(move || {
        // Leave enough time for the full parallel suite to schedule the evaluator;
        // this test is about invalidating a worker that has already started.
        let execution = service.evaluate_with_timeout(request, Duration::from_secs(5));
        execution_tx
            .send(execution)
            .expect("timeout execution should be observed");
    });

    started_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("hidden worker should enter before the timeout result is observed");
    let execution = execution_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("timeout execution should return after cancellation settlement");

    assert_eq!(
        execution.evaluation.action,
        PostTurnContinuationAction::SkipAutoFollow {
            reason: PostTurnAutoFollowSkipReason::PostTurnEvaluationTimedOut
        }
    );
    assert!(!permit.is_current());
    release_tx.send(()).expect("hidden worker should release");
    returned_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("hidden worker should return after cancellation");
    evaluator.join().expect("timeout evaluator should join");
}

#[test]
fn service_worker_panic_is_reported_immediately_as_failure_not_timeout() {
    let service = test_service_with_worker(Arc::new(PanickingPlanningWorkerPort));
    let mut context = test_context(ready_projection(Some(queue_task())));
    let workspace = TempPlanningWorkspace::new_git("post-turn-worker-panic");
    context.planning_workspace_directory = workspace.path.clone();
    let mut request = test_request(context);
    request.workspace_directory = workspace.path.clone();
    let permit = request.continuation_permit.clone();

    let execution = service.evaluate_with_timeout(request, Duration::from_secs(5));

    assert_eq!(
        execution.evaluation.action,
        PostTurnContinuationAction::SkipAutoFollow {
            reason: PostTurnAutoFollowSkipReason::PlanningBlocked,
        }
    );
    assert_eq!(
        execution.evaluation.runtime_projection.failure_reason(),
        Some("post-turn evaluation worker panicked")
    );
    assert!(!permit.is_current());
    assert_eq!(
        execution
            .planning_worker_panel_state
            .last_queue_summary
            .as_deref(),
        Some("planning refresh failed")
    );
}

#[test]
fn queue_refresh_worker_failure_records_refresh_failure_panel() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-refresh-worker-failure");
        let mut executor = test_executor_with_worker(Arc::new(FailingPlanningWorkerPort));
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            outcome.runtime_projection.failure_reason(),
            Some(PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON)
        );
        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_operation_label
                .as_deref(),
            Some("refresh")
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some("planning worker refresh failed: worker boom")
        );
    });
}

#[test]
fn superseded_queue_refresh_never_calls_planning_worker_port() {
    let workspace = TempPlanningWorkspace::new("queue-refresh-superseded");
    let worker = Arc::new(CountingPlanningWorkerPort::default());
    let mut executor = test_executor_with_worker(worker.clone());
    let context = test_context(ready_projection(Some(queue_task())));
    let mut request = test_request(context.clone());
    request.workspace_directory = workspace.path.clone();
    let gate = crate::domain::planning::PostTurnContinuationGate::default();
    request.continuation_permit = gate.capture();
    gate.advance();

    let outcome = executor.run_planning_queue_refresh(
        &context,
        &request,
        context.current_runtime_projection.clone(),
    );

    assert_eq!(worker.call_count(), 0);
    assert_eq!(
        outcome.runtime_projection,
        context.current_runtime_projection
    );
}

#[test]
fn queue_idle_derivation_worker_failure_records_idle_specific_panel_copy() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-idle-worker-failure");
        let mut executor = test_executor_with_worker(Arc::new(FailingPlanningWorkerPort));
        let mut context = test_context(ready_projection(None));
        context.previous_handoff_task = None;
        context.latest_main_reply = Some("finished the requested work".to_string());
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            outcome.runtime_projection.failure_reason(),
            Some(PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON)
        );
        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_operation_label
                .as_deref(),
            Some("queue-idle-derive")
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some("planning worker queue-idle derivation failed: worker boom")
        );
    });
}

#[test]
fn queue_refresh_success_records_worker_outcome_and_drained_projection() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-refresh-success");
        let mut executor = test_executor();
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshSucceeded
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_operation_label
                .as_deref(),
            Some("refresh")
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some("planning worker disabled")
        );
        assert_eq!(
            outcome.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyNoTask
        );
    });
}

#[test]
fn queue_refresh_unresolved_repair_blocks_auto_follow_with_refresh_failure_projection() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-refresh-unresolved-repair");
        seed_ready_queue_authority(&workspace.path);
        let mut executor = test_executor_with_worker(Arc::new(StaticPlanningWorkerPort::new(
            invalid_task_command_worker_message(),
        )));
        let current_projection = executor
            .planning_feature
            .runtime
            .load_runtime_projection_or_invalid(&workspace.path);
        let context = test_context(current_projection);
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            outcome.runtime_projection.failure_reason(),
            Some(PLANNING_WORKER_REFRESH_FAILURE_BLOCK_REASON)
        );
        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RepairFailed
        );
        assert!(
            executor
                .planning_worker_panel_state
                .last_summary
                .as_deref()
                .is_some_and(|summary| summary.contains("planning worker repair exhausted")),
            "panel state: {:?}",
            executor.planning_worker_panel_state
        );
    });
}

#[test]
fn queue_refresh_resolved_repair_uses_repaired_projection_for_final_decision() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-refresh-resolved-repair");
        seed_ready_queue_authority(&workspace.path);
        let mut executor = test_executor_with_worker(Arc::new(SequencedPlanningWorkerPort::new([
            invalid_task_command_worker_message(),
            done_task_command_worker_message(),
        ])));
        let current_projection = executor
            .planning_feature
            .runtime
            .load_runtime_projection_or_invalid(&workspace.path);
        let context = test_context(current_projection);
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RepairSucceeded
        );
        assert_eq!(
            outcome.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyNoTask
        );
        assert!(
            outcome
                .runtime_projection
                .auto_follow_pause_reason()
                .is_none()
        );
    });
}

#[test]
fn queue_refresh_repeated_handoff_marks_panel_failed_and_pauses_projection() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-refresh-repeated-handoff");
        seed_ready_queue_authority(&workspace.path);
        let mut executor = test_executor_with_worker(Arc::new(StaticPlanningWorkerPort::new(
            empty_task_commands_worker_message(),
        )));
        let current_projection = executor
            .planning_feature
            .runtime
            .load_runtime_projection_or_invalid(&workspace.path);
        let mut context = test_context(current_projection);
        context.previous_handoff_task = Some(queue_handoff());
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert!(
            executor
                .planning_worker_panel_state
                .last_host_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("previously handed-off task unchanged"))
        );
        assert!(
            outcome
                .runtime_projection
                .auto_follow_pause_reason()
                .is_some_and(|reason| reason.contains("previously handed-off task unchanged"))
        );
    });
}

#[test]
fn queue_idle_derivation_empty_records_host_detail_without_failure() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-idle-derivation-empty");
        seed_queue_idle_review_authority(&workspace.path);
        let mut executor = test_executor();
        let current_projection = executor
            .planning_feature
            .runtime
            .load_runtime_projection_or_invalid(&workspace.path);
        let mut context = test_context(current_projection);
        context.previous_handoff_task = None;
        context.latest_main_reply = Some("the requested work is complete".to_string());
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshSucceeded
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_operation_label
                .as_deref(),
            Some("queue-idle-derive")
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_host_detail
                .as_deref(),
            Some(
                "planning worker derived no justified follow-up task from the latest request and reply"
            )
        );
        assert_eq!(
            outcome.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyNoTask
        );
    });
}

#[test]
fn queue_refresh_promotes_worker_proposal_and_records_host_detail() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("queue-refresh-promotes-proposal");
        seed_ready_queue_authority(&workspace.path);
        let mut executor = test_executor_with_worker(Arc::new(StaticPlanningWorkerPort::new(
            proposed_followup_worker_message(),
        )));
        let current_projection = executor
            .planning_feature
            .runtime
            .load_runtime_projection_or_invalid(&workspace.path);
        let context = test_context(current_projection);
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let outcome = executor.run_planning_queue_refresh(
            &context,
            &request,
            context.current_runtime_projection.clone(),
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshSucceeded
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_host_detail
                .as_deref(),
            Some(
                "host promoted top follow-up proposal into the executable queue: Review follow-up proposal"
            )
        );
        assert!(
            executor
                .planning_worker_panel_state
                .last_queue_summary
                .as_deref()
                .is_some_and(|summary| summary.contains("Review follow-up proposal"))
        );
        assert_eq!(
            outcome.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyWithTask
        );
        assert!(
            outcome
                .runtime_projection
                .queue_summary()
                .is_some_and(|summary| summary.contains("Review follow-up proposal"))
        );
    });
}

#[test]
fn auto_follow_decision_queues_prompt_with_handoff_provenance() {
    with_test_event_logging(|| {
        let executor = test_executor();
        let mut context = test_context(ready_projection(Some(queue_task())));
        context.parallel_mode_enabled = true;
        let workspace = TempPlanningWorkspace::new("auto-follow-queued-handoff");
        seed_ready_queue_authority(&workspace.path);
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();

        let decision = executor.auto_follow_decision_from_projection(
            &context,
            &request,
            &context.current_runtime_projection,
        );

        let PostTurnContinuationAction::QueueAutoPrompt(prompt) = decision.action else {
            panic!("ready queue head should produce queued prompt action");
        };
        assert_eq!(prompt.mode_label, "auto-follow");
        assert!(prompt.prompt.contains("Queue head"));
        assert_eq!(
            decision
                .provenance
                .handoff_task
                .as_ref()
                .map(|task| task.task_id.as_str()),
            Some("task-1")
        );
        assert_eq!(
            decision.provenance.parallel_queue_signal,
            Some(ParallelModePostTurnQueueSignal::AutoFollowQueued)
        );
        assert!(decision.operator_alerts.is_empty());
    });
}

#[test]
fn auto_follow_decision_maps_skip_to_post_turn_action() {
    with_test_event_logging(|| {
        let executor = test_executor();
        let mut context = test_context(ready_projection(Some(queue_task())));
        context.can_queue_next = false;
        let request = test_request(context.clone());

        let decision = executor.auto_follow_decision_from_projection(
            &context,
            &request,
            &context.current_runtime_projection,
        );

        assert_eq!(
            decision.action,
            PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::LimitReached
            }
        );
        assert_eq!(decision.provenance.completed_turn_id, "turn-1");
        assert!(decision.operator_alerts.is_empty());
    });
}

#[test]
fn official_completion_capture_failure_updates_panel_state() {
    with_test_event_logging(|| {
        let mut executor = test_executor();
        // A private, fresh non-Git directory keeps this failure-path test
        // independent of any unrelated `/tmp/workspace` fixture residue.
        let workspace = TempPlanningWorkspace::new("official-capture-panel-failure");
        let mut context = test_context(ready_projection(Some(queue_task())));
        context.planning_workspace_directory = workspace.path.clone();
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();
        request.changed_planning_file_paths = vec![".akra/planning/result.md".into()];
        attach_synthetic_expected_lease(&mut request);

        let capture = executor.begin_official_completion_if_needed(&context, &request);

        assert!(matches!(capture, OfficialCompletionCapture::Failed { .. }));
        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some("parallel completion capture failed: repository inspection failed")
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_queue_summary
                .as_deref(),
            Some("queue head: Queue head")
        );
    });
}

#[test]
fn official_completion_capture_failure_never_falls_back_to_normal_refresh() {
    with_test_event_logging(|| {
        let worker = Arc::new(CountingPlanningWorkerPort::default());
        let service = test_service_with_worker(worker.clone());
        let workspace = TempPlanningWorkspace::new("official-capture-failure");
        let mut context = test_context(ready_projection(Some(queue_task())));
        context.planning_workspace_directory = workspace.path.clone();
        context.parallel_mode_enabled = true;
        let mut request = test_request(context);
        request.workspace_directory = workspace.path.clone();
        attach_synthetic_expected_lease(&mut request);

        let execution = service.evaluate(request);

        assert_eq!(worker.call_count(), 0);
        assert_eq!(
            execution.runtime_projection_workspace_directory,
            workspace.path
        );
        assert_eq!(
            execution.evaluation.action,
            PostTurnContinuationAction::SkipAutoFollow {
                reason: PostTurnAutoFollowSkipReason::PlanningBlocked,
            }
        );
        assert!(
            execution
                .evaluation
                .runtime_projection
                .failure_reason()
                .is_some_and(|detail| detail.contains("parallel completion capture failed"))
        );
        assert!(
            execution
                .evaluation
                .runtime_notices
                .iter()
                .any(|detail| detail.contains("parallel completion capture failed"))
        );
    });
}

#[test]
fn stale_captured_lease_before_completion_begin_does_not_touch_replacement_session() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new_git("official-stale-before-begin");
        let parallel_service = test_parallel_mode_service_for_post_turn();
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(&workspace.path)
            .expect("parallel pool should initialize");
        let lease = parallel_service
            .acquire_slot_lease(
                &workspace.path,
                ParallelModeSlotLeaseRequest::from_task_identity("task-1", "Queue head"),
            )
            .expect("parallel slot should lease");
        parallel_service
            .mark_workspace_slot_running(&lease.worktree_path)
            .expect("parallel slot should become running");
        let replacement = replace_slot_generation(&workspace.path, &lease);
        let mut executor = test_executor_with_parallel_mode_service(parallel_service);
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = lease.worktree_path.clone();
        attach_expected_lease(&mut request, lease);

        let capture = executor.begin_official_completion_if_needed(&context, &request);

        assert!(matches!(
            capture,
            OfficialCompletionCapture::Failed { detail }
                if detail.contains("captured slot lease generation is stale")
        ));
        assert_replacement_generation_unmodified(&workspace.path, &replacement);
    });
}

#[test]
fn stale_captured_lease_before_refresh_does_not_touch_replacement_session() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new_git("official-stale-before-refresh");
        let parallel_service = test_parallel_mode_service_for_post_turn();
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(&workspace.path)
            .expect("parallel pool should initialize");
        let lease = parallel_service
            .acquire_slot_lease(
                &workspace.path,
                ParallelModeSlotLeaseRequest::from_task_identity("task-1", "Queue head"),
            )
            .expect("parallel slot should lease");
        parallel_service
            .mark_workspace_slot_running(&lease.worktree_path)
            .expect("parallel slot should become running");
        let worker = Arc::new(CountingPlanningWorkerPort::default());
        let mut executor =
            test_executor_with_worker_and_parallel_mode_service(worker.clone(), parallel_service);
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = lease.worktree_path.clone();
        attach_expected_lease(&mut request, lease.clone());
        let report = match executor.begin_official_completion_if_needed(&context, &request) {
            OfficialCompletionCapture::Captured(report) => report,
            capture => panic!("current captured lease should begin completion: {capture:?}"),
        };
        let replacement = replace_slot_generation(&workspace.path, &lease);

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &request.workspace_directory,
            &context.current_runtime_projection,
            &report,
        );

        assert_eq!(worker.call_count(), 0);
        assert!(
            outcome
                .runtime_projection
                .auto_follow_pause_reason()
                .is_some_and(|detail| detail.contains("captured slot lease generation is stale"))
        );
        assert_replacement_generation_unmodified(&workspace.path, &replacement);
    });
}

#[test]
fn stale_captured_lease_before_commit_ready_does_not_touch_replacement_session() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new_git("official-stale-before-commit-ready");
        let parallel_service = test_parallel_mode_service_for_post_turn();
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(&workspace.path)
            .expect("parallel pool should initialize");
        let lease = parallel_service
            .acquire_slot_lease(
                &workspace.path,
                ParallelModeSlotLeaseRequest::from_task_identity("task-1", "Queue head"),
            )
            .expect("parallel slot should lease");
        parallel_service
            .mark_workspace_slot_running(&lease.worktree_path)
            .expect("parallel slot should become running");
        let replacement = replacement_slot_generation(&lease);
        let worker = Arc::new(ReuseSlotBeforeCommitReadyWorkerPort::new(
            &workspace.path,
            lease.clone(),
        ));
        let mut executor =
            test_executor_with_worker_and_parallel_mode_service(worker, parallel_service);
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = lease.worktree_path.clone();
        attach_expected_lease(&mut request, lease);
        let report = match executor.begin_official_completion_if_needed(&context, &request) {
            OfficialCompletionCapture::Captured(report) => report,
            capture => panic!("current captured lease should begin completion: {capture:?}"),
        };

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &request.workspace_directory,
            &context.current_runtime_projection,
            &report,
        );

        assert!(
            outcome
                .runtime_projection
                .auto_follow_pause_reason()
                .is_some_and(|detail| {
                    detail.contains("commit_ready_persistence")
                        && detail.contains("captured slot lease generation is stale")
                })
        );
        assert_replacement_generation_unmodified(&workspace.path, &replacement);
    });
}

#[test]
fn official_completion_refresh_blocks_when_planning_workspace_is_unavailable() {
    with_test_event_logging(|| {
        let blocked_workspace = TempPlanningWorkspaceBlocker::new("official-refresh-blocked");
        let mut executor = test_executor();
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        attach_synthetic_expected_lease(&mut request);
        let contract = official_completion_contract();

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &blocked_workspace.path,
            &context.current_runtime_projection,
            &contract,
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        let failure_detail = executor
            .planning_worker_panel_state
            .last_summary
            .as_deref()
            .expect("blocked refresh should record a panel failure detail");
        assert!(failure_detail.starts_with("failed to load planning workspace:"));
        assert!(failure_detail.contains("workspace root"));
        assert!(failure_detail.contains(&blocked_workspace.path));
        assert_eq!(
            outcome.runtime_projection.failure_reason(),
            Some(failure_detail)
        );
        assert_eq!(
            outcome.runtime_projection_workspace_directory,
            blocked_workspace.path
        );
        assert!(outcome.runtime_notices.iter().any(|notice| {
            notice.contains("official completion failure state could not be recorded")
        }));
    });
}

#[test]
fn official_completion_refresh_records_worker_execution_failure() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("official-refresh-worker-failure");
        let mut executor = test_executor_with_worker(Arc::new(FailingPlanningWorkerPort));
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();
        attach_synthetic_expected_lease(&mut request);
        let contract = official_completion_contract();

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &workspace.path,
            &context.current_runtime_projection,
            &contract,
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_operation_label
                .as_deref(),
            Some("official-refresh")
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some("official completion refresh failed: worker boom")
        );
        assert_eq!(
            outcome.runtime_projection.auto_follow_pause_reason(),
            Some("official completion refresh failed: worker boom")
        );
        assert!(outcome.runtime_notices.iter().any(|notice| {
            notice.contains("official completion refreshing state could not be recorded")
        }));
    });
}

#[test]
fn official_completion_refresh_success_finalizes_slot_and_preserves_worker_summary() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new_git("official-refresh-success");
        let parallel_service = test_parallel_mode_service_for_post_turn();
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(&workspace.path)
            .expect("parallel pool should initialize");
        let lease = parallel_service
            .acquire_slot_lease(
                &workspace.path,
                ParallelModeSlotLeaseRequest::from_task_identity("task-1", "Queue head"),
            )
            .expect("parallel slot should lease");
        parallel_service
            .mark_workspace_slot_running(&lease.worktree_path)
            .expect("parallel slot should enter running state");
        let mut executor = test_executor_with_parallel_mode_service(parallel_service.clone());
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = lease.worktree_path.clone();
        attach_expected_lease(&mut request, lease);
        let contract = official_completion_contract();

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &workspace.path,
            &context.current_runtime_projection,
            &contract,
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshSucceeded
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_operation_label
                .as_deref(),
            Some("official-refresh")
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some("planning worker disabled")
        );
        assert_eq!(
            outcome.runtime_projection_workspace_directory,
            workspace.path
        );
        assert_ne!(
            outcome.runtime_projection_workspace_directory,
            request.workspace_directory
        );
        assert_eq!(
            executor
                .planning_worker_panel_state
                .last_notice_detail
                .as_deref(),
            None
        );
        assert_eq!(
            outcome.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyNoTask
        );
        let snapshot = parallel_service.build_passive_supervisor_snapshot(&workspace.path, None);
        assert_eq!(
            snapshot
                .detail
                .session
                .as_ref()
                .map(|detail| detail.state_label.as_str()),
            Some("commit_ready")
        );
        assert!(outcome.runtime_notices.iter().any(|notice| {
            notice.contains("remains commit-ready because no guarded automation epoch")
        }));
    });
}

#[test]
fn official_completion_commit_ready_failure_pauses_auto_follow() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("official-refresh-commit-ready-failure");
        let mut executor = test_executor();
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();
        attach_synthetic_expected_lease(&mut request);
        let contract = official_completion_contract();

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &workspace.path,
            &context.current_runtime_projection,
            &contract,
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert!(
            outcome
                .runtime_projection
                .auto_follow_pause_reason()
                .is_some_and(|reason| reason.contains("commit_ready_persistence"))
        );
        assert!(outcome.runtime_notices.iter().any(|notice| {
            notice.contains("commit-ready state could not be recorded after official refresh")
        }));
    });
}

#[test]
fn official_completion_refresh_unresolved_repair_blocks_slot_finalization() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("official-refresh-unresolved-repair");
        let mut executor = test_executor_with_worker(Arc::new(StaticPlanningWorkerPort::new(
            invalid_task_command_worker_message(),
        )));
        let context = test_context(ready_projection(Some(queue_task())));
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();
        attach_synthetic_expected_lease(&mut request);
        let contract = official_completion_contract();

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &workspace.path,
            &context.current_runtime_projection,
            &contract,
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert_eq!(
            executor.planning_worker_panel_state.last_summary.as_deref(),
            Some(OFFICIAL_COMPLETION_REFRESH_FAILURE_BLOCK_REASON)
        );
        assert_eq!(
            outcome.runtime_projection.auto_follow_pause_reason(),
            Some(OFFICIAL_COMPLETION_REFRESH_FAILURE_BLOCK_REASON)
        );
    });
}

#[test]
fn official_completion_refresh_resolved_repair_uses_repaired_projection() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new_git("official-refresh-resolved-repair");
        let parallel_service = test_parallel_mode_service_for_post_turn();
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(&workspace.path)
            .expect("parallel pool should initialize");
        let lease = parallel_service
            .acquire_slot_lease(
                &workspace.path,
                ParallelModeSlotLeaseRequest::from_task_identity("task-1", "Queue head"),
            )
            .expect("parallel slot should lease");
        parallel_service
            .mark_workspace_slot_running(&lease.worktree_path)
            .expect("parallel slot should enter running state");
        seed_ready_queue_authority(&workspace.path);
        let mut executor = test_executor_with_worker_and_parallel_mode_service(
            Arc::new(SequencedPlanningWorkerPort::new([
                invalid_task_command_worker_message(),
                done_task_command_worker_message(),
            ])),
            parallel_service,
        );
        let current_projection = executor
            .planning_feature
            .runtime
            .load_runtime_projection_or_invalid(&workspace.path);
        let context = test_context(current_projection);
        let mut request = test_request(context.clone());
        request.workspace_directory = lease.worktree_path.clone();
        attach_expected_lease(&mut request, lease);
        let contract = official_completion_contract();

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &workspace.path,
            &context.current_runtime_projection,
            &contract,
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RepairSucceeded
        );
        assert_eq!(
            outcome.runtime_projection.workspace_status(),
            PlanningRuntimeWorkspaceStatus::ReadyNoTask
        );
        assert!(
            outcome
                .runtime_projection
                .auto_follow_pause_reason()
                .is_none()
        );
    });
}

#[test]
fn official_completion_refresh_repeated_queue_head_blocks_slot_finalization() {
    with_test_event_logging(|| {
        let workspace = TempPlanningWorkspace::new("official-refresh-repeated-head");
        seed_ready_queue_authority(&workspace.path);
        let mut executor = test_executor();
        let current_projection = executor
            .planning_feature
            .runtime
            .load_runtime_projection_or_invalid(&workspace.path);
        let mut context = test_context(current_projection);
        context.previous_handoff_task = Some(queue_handoff());
        let mut request = test_request(context.clone());
        request.workspace_directory = workspace.path.clone();
        attach_synthetic_expected_lease(&mut request);
        let contract = official_completion_contract();

        let outcome = executor.run_official_completion_refresh(
            &context,
            &request,
            &workspace.path,
            &context.current_runtime_projection,
            &contract,
        );

        assert_eq!(
            executor.planning_worker_panel_state.status,
            PlanningWorkerStatus::RefreshFailed
        );
        assert!(
            executor
                .planning_worker_panel_state
                .last_summary
                .as_deref()
                .is_some_and(|summary| summary.contains("previously handed-off task unchanged"))
        );
        assert!(
            outcome
                .runtime_projection
                .auto_follow_pause_reason()
                .is_some_and(|reason| reason.contains("previously handed-off task unchanged"))
        );
    });
}

#[test]
fn planning_worker_outcome_preserves_non_success_status_when_blocked() {
    let mut executor = test_executor();
    let outcome = PlanningWorkerRunOutcome {
        runtime_projection: PlanningRuntimeProjection::invalid(
            "accepted task authority is invalid",
        ),
        notices: Vec::new(),
        repair_request: None,
        worker_summary: None,
        worker_response: None,
        rejected_summary: None,
        task_authority_changed: false,
    };

    executor.record_planning_worker_outcome(PlanningWorkerStatus::Idle, &outcome);

    assert_eq!(
        executor.planning_worker_panel_state.status,
        PlanningWorkerStatus::Idle
    );
}

fn test_executor() -> PostTurnEvaluationExecutor {
    test_executor_with_worker(Arc::new(NoopPlanningWorkerPort))
}

#[derive(Debug)]
struct PostTurnTestGithubAutomationPort;

impl GithubAutomationPort for PostTurnTestGithubAutomationPort {
    fn inspect_capabilities(&self, _repo_root: &str) -> GithubAutomationCapabilities {
        let ready = |key| {
            ParallelModeCapabilitySnapshot::new(
                key,
                ParallelModeCapabilityState::Ready,
                "test capability ready",
                None,
            )
        };
        GithubAutomationCapabilities::new(
            ready(ParallelModeCapabilityKey::PushRemote),
            ready(ParallelModeCapabilityKey::GhBinary),
            ready(ParallelModeCapabilityKey::GhAuth),
        )
    }

    fn repository_identity(&self, _repo_root: &str) -> anyhow::Result<String> {
        Ok("RefinedStone/codex-exec-loop".to_string())
    }

    fn repository_visibility(
        &self,
        _repo_root: &str,
    ) -> anyhow::Result<GithubRepositoryVisibility> {
        Ok(GithubRepositoryVisibility::Private)
    }

    fn repository_identity_for_push_url(
        &self,
        repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
    ) -> anyhow::Result<String> {
        self.repository_identity(repo_root)
    }

    fn repository_visibility_for_push_url(
        &self,
        repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
    ) -> anyhow::Result<GithubRepositoryVisibility> {
        self.repository_visibility(repo_root)
    }

    fn credential_redacted_push_url_for_remote(
        &self,
        repo_root: &str,
        push_remote: &str,
    ) -> anyhow::Result<String> {
        let output = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["remote", "get-url", "--push", push_remote])
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "test push remote URL is unavailable"
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_string())
    }

    fn remote_branch_names_for_prefix_for_delivery_target(
        &self,
        repo_root: &str,
        _push_remote: &str,
        credential_redacted_push_url: &str,
        branch_prefix: &str,
    ) -> anyhow::Result<Vec<String>> {
        let remote_pattern = format!("refs/heads/{branch_prefix}*");
        let output = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args([
                "ls-remote",
                "--heads",
                credential_redacted_push_url,
                remote_pattern.as_str(),
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        anyhow::ensure!(output.status.success(), "test remote branch listing failed");
        String::from_utf8(output.stdout)?
            .lines()
            .map(|line| {
                let (_, remote_ref) = line
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| anyhow::anyhow!("test remote branch row is malformed"))?;
                remote_ref
                    .trim()
                    .strip_prefix("refs/heads/")
                    .map(str::to_string)
                    .ok_or_else(|| anyhow::anyhow!("test remote branch ref is malformed"))
            })
            .collect()
    }

    fn fetch_branch_to_tracking_ref_for_delivery_target(
        &self,
        repo_root: &str,
        _push_remote: &str,
        credential_redacted_push_url: &str,
        branch_name: &str,
        tracking_ref: &str,
    ) -> anyhow::Result<String> {
        let refspec = format!("+refs/heads/{branch_name}:{tracking_ref}");
        let status = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["fetch", "--quiet", credential_redacted_push_url, &refspec])
            .status()?;
        anyhow::ensure!(status.success(), "test frozen-target fetch failed");
        let output = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["rev-parse", tracking_ref])
            .output()?;
        anyhow::ensure!(output.status.success(), "test tracking ref is unavailable");
        Ok(String::from_utf8(output.stdout)?.trim().to_string())
    }

    fn push_branch(
        &self,
        _repo_root: &str,
        _branch_name: &str,
        _force_with_lease: bool,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    fn ensure_pull_request(
        &self,
        _repo_root: &str,
        base_branch: &str,
        head_branch: &str,
        _title: &str,
        _body: &str,
    ) -> anyhow::Result<GithubAutomationPullRequest> {
        Ok(GithubAutomationPullRequest::new(
            1,
            "https://example.invalid/pr/1",
            "OPEN",
            base_branch,
            head_branch,
            false,
        ))
    }

    fn inspect_pull_request(
        &self,
        _repo_root: &str,
        pr_number: u64,
    ) -> anyhow::Result<GithubAutomationPullRequest> {
        Ok(GithubAutomationPullRequest::new(
            pr_number,
            "https://example.invalid/pr/1",
            "OPEN",
            "prerelease",
            "akra-agent/test",
            false,
        ))
    }

    fn push_integration_branch(
        &self,
        _repo_root: &str,
        _branch_name: &str,
        _expected_old_commit_sha: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    fn close_pull_request(&self, _repo_root: &str, _pr_number: u64) -> anyhow::Result<()> {
        Ok(())
    }
}

fn test_parallel_mode_service_for_post_turn() -> ParallelModeService {
    ParallelModeService::new(
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        Arc::new(PostTurnTestGithubAutomationPort),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    )
}

fn test_executor_with_parallel_mode_service(
    parallel_mode_service: ParallelModeService,
) -> PostTurnEvaluationExecutor {
    test_executor_with_worker_and_parallel_mode_service(
        Arc::new(NoopPlanningWorkerPort),
        parallel_mode_service,
    )
}

fn test_executor_with_worker_and_parallel_mode_service(
    planning_worker_port: Arc<dyn PlanningWorkerPort>,
    parallel_mode_service: ParallelModeService,
) -> PostTurnEvaluationExecutor {
    PostTurnEvaluationExecutor::new(
        PlanningServices::from_ports(
            Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
            Arc::new(NoopPlanningAuthorityPort::default()),
            Arc::new(NoopPlanningTaskRepositoryPort),
            planning_worker_port,
        ),
        ParallelModeTurnService::new(parallel_mode_service),
        PlanningWorkerPanelState::default(),
    )
}

fn test_service() -> PostTurnEvaluationService {
    test_service_with_worker(Arc::new(NoopPlanningWorkerPort))
}

fn test_service_with_worker(
    planning_worker_port: Arc<dyn PlanningWorkerPort>,
) -> PostTurnEvaluationService {
    PostTurnEvaluationService::new(
        PlanningServices::from_ports(
            Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
            Arc::new(NoopPlanningAuthorityPort::default()),
            Arc::new(NoopPlanningTaskRepositoryPort),
            planning_worker_port,
        ),
        ParallelModeTurnService::new(ParallelModeService::new(
            Arc::new(SqlitePlanningAuthorityAdapter::new()),
            Arc::new(GithubAutomationAdapter::new()),
            Arc::new(GitParallelModeRuntimeAdapter::new()),
        )),
    )
}

fn test_executor_with_worker(
    planning_worker_port: Arc<dyn PlanningWorkerPort>,
) -> PostTurnEvaluationExecutor {
    PostTurnEvaluationExecutor::new(
        PlanningServices::from_ports(
            Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
            Arc::new(NoopPlanningAuthorityPort::default()),
            Arc::new(NoopPlanningTaskRepositoryPort),
            planning_worker_port,
        ),
        ParallelModeTurnService::new(ParallelModeService::new(
            Arc::new(SqlitePlanningAuthorityAdapter::new()),
            Arc::new(GithubAutomationAdapter::new()),
            Arc::new(GitParallelModeRuntimeAdapter::new()),
        )),
        PlanningWorkerPanelState::default(),
    )
}

fn attach_synthetic_expected_lease(request: &mut PostTurnEvaluationRequest) {
    let lease = ParallelModeSlotLeaseSnapshot::new(
        "slot-test",
        "task-1",
        "Queue head",
        "agent-task-1",
        "akra-agent/slot-test/task-1",
        request.workspace_directory.clone(),
        ParallelModeSlotLeaseState::Running,
        "2026-07-12T00:00:00Z",
        Some("2026-07-12T00:00:01Z".to_string()),
    )
    .with_lease_generation("a".repeat(64));
    attach_expected_lease(request, lease);
}

fn attach_expected_lease(
    request: &mut PostTurnEvaluationRequest,
    lease: ParallelModeSlotLeaseSnapshot,
) {
    request.execution_snapshot_capture = Some(
        crate::application::service::planning::PlanningTurnExecutionSnapshotCapture::ready(
            request.workspace_directory.clone(),
            crate::application::service::planning::PlanningExecutionSnapshot::default(),
        )
        .with_parallel_slot_lease(Some(lease)),
    );
}

fn replace_slot_generation(
    workspace_directory: &str,
    expected_lease: &ParallelModeSlotLeaseSnapshot,
) -> ParallelModeSlotLeaseSnapshot {
    let replacement = replacement_slot_generation(expected_lease);
    SqlitePlanningAuthorityAdapter::upsert_runtime_slot_lease(workspace_directory, &replacement)
        .expect("replacement slot generation should persist");
    let mut detail = ParallelModeAgentSessionDetailSnapshot::assigned_for_lease(
        &replacement,
        ParallelModeLiveSessionDetailDefaults {
            validation_summary: "replacement validation pending",
            authority_refresh_outcome: "replacement authority refresh pending",
        },
    );
    detail.state_label = "running".to_string();
    detail.completion_state_label = "in_progress".to_string();
    detail.latest_summary = "replacement session is running".to_string();
    SqlitePlanningAuthorityAdapter::upsert_runtime_session_detail(workspace_directory, &detail)
        .expect("replacement session detail should persist");
    replacement
}

fn replacement_slot_generation(
    expected_lease: &ParallelModeSlotLeaseSnapshot,
) -> ParallelModeSlotLeaseSnapshot {
    let mut replacement = expected_lease.clone();
    replacement.task_id = "replacement-task".to_string();
    replacement.task_title = "Replacement task".to_string();
    replacement.agent_id = "replacement-agent".to_string();
    replacement.state = ParallelModeSlotLeaseState::Running;
    replacement.leased_at = "2026-07-12T01:00:00Z".to_string();
    replacement.running_started_at = Some("2026-07-12T01:00:01Z".to_string());
    replacement.lease_generation = Some("b".repeat(64));
    replacement
}

fn assert_replacement_generation_unmodified(
    workspace_directory: &str,
    replacement: &ParallelModeSlotLeaseSnapshot,
) {
    let projections = SqlitePlanningAuthorityAdapter::load_runtime_projections(workspace_directory)
        .expect("replacement authority projections should load");
    assert_eq!(
        projections.slot_leases.get(&replacement.slot_id),
        Some(replacement)
    );
    let detail = projections
        .session_details
        .iter()
        .find(|detail| detail.session_key == replacement.session_key())
        .expect("replacement session detail should remain present");
    assert_eq!(detail.state_label, "running");
    assert_eq!(detail.completion_state_label, "in_progress");
    assert_eq!(
        detail.authority_refresh_outcome,
        "replacement authority refresh pending"
    );
    assert!(projections.distributor_queue_records.is_empty());
}

fn queue_handoff() -> PlanningTaskHandoff {
    PlanningTaskHandoff {
        task_id: "task-1".to_string(),
        task_title: "Queue head".to_string(),
        direction_id: "general-workstream".to_string(),
        combined_priority: 80,
        updated_at: "2026-05-12T00:00:00Z".to_string(),
        status_label: "ready".to_string(),
    }
}

fn seed_ready_queue_authority(workspace_directory: &str) {
    seed_authority(
        workspace_directory,
        QueueIdleConfig::default(),
        vec![task_definition("task-1", "Queue head", TaskStatus::Ready)],
    );
}

fn seed_queue_idle_review_authority(workspace_directory: &str) {
    let prompt_path = ".akra/planning/prompts/queue-idle-review.md";
    fs::create_dir_all(format!("{workspace_directory}/.akra/planning/prompts"))
        .expect("queue idle prompt directory should be seeded");
    fs::write(
        format!("{workspace_directory}/{prompt_path}"),
        "# Queue Idle Review\nSuggest a justified follow-up task when the queue is empty.\n",
    )
    .expect("queue idle prompt should be seeded");
    seed_authority(
        workspace_directory,
        QueueIdleConfig {
            policy: QueueIdlePolicy::ReviewAndEnqueue,
            prompt_path: prompt_path.to_string(),
        },
        Vec::new(),
    );
}

fn seed_authority(
    workspace_directory: &str,
    queue_idle: QueueIdleConfig,
    tasks: Vec<TaskDefinition>,
) {
    let directions = DirectionCatalogDocument {
        version: 1,
        queue_idle,
        directions: vec![DirectionDefinition {
            id: "general-workstream".to_string(),
            title: "General".to_string(),
            summary: "General workstream".to_string(),
            success_criteria: vec!["Queue head is done".to_string()],
            scope_hints: Vec::new(),
            detail_doc_path: String::new(),
            state: DirectionState::Active,
        }],
    };
    let task_authority = TaskAuthorityDocument { version: 1, tasks };
    let queue_projection = PriorityQueueService::new()
        .build_projection(&directions, &task_authority)
        .expect("seeded authority should build queue projection");
    let repository = NoopPlanningTaskRepositoryPort;
    repository
        .commit_direction_authority_snapshot(
            workspace_directory,
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: None,
                directions: &directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("direction authority should be seeded");
    repository
        .commit_task_authority_snapshot(
            workspace_directory,
            PlanningTaskAuthorityCommit {
                observed_planning_revision: None,
                task_authority: &task_authority,
                queue_projection: &queue_projection,
            },
        )
        .expect("task authority should be seeded");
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

fn official_completion_contract() -> PlanningOfficialCompletionRefreshContract {
    PlanningOfficialCompletionRefreshContract::new(
        "turn-1",
        7,
        PlanningOfficialCompletionRefreshPayload::new(
            "agent-1",
            "task-1",
            "Queue head",
            "agent/task-1",
            "/tmp/slot-worktree",
            "abc123",
            "validation passed",
            "agent finished queue head",
            Some("agent finished queue head".to_string()),
            None,
            "2026-05-12T00:00:00Z",
        ),
    )
}

struct FailingPlanningWorkerPort;
struct PanickingPlanningWorkerPort;

struct ToolOnlyMutationWorkerPort {
    repository: Arc<NoopPlanningTaskRepositoryPort>,
}

impl PlanningWorkerPort for ToolOnlyMutationWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        let mut tool_request = PlanningTaskToolRequest::CreateTask(PlanningTaskToolCreateRequest {
            version: 1,
            apply: true,
            legacy_source_turn_id: Some("spoof-source".to_string()),
            origin_session_kind: Some(OriginSessionKind::Main),
            thread_id: Some("spoof-thread".to_string()),
            turn_id: Some("spoof-turn".to_string()),
            parent_thread_id: Some("spoof-parent-thread".to_string()),
            parent_turn_id: Some("spoof-parent-turn".to_string()),
            input: PlanningTaskCreatePayload {
                direction_id: None,
                direction_relation_note: None,
                title: "Tool-only follow-up".to_string(),
                description: None,
                status: Some(TaskStatus::Proposed),
                base_priority: None,
                dynamic_priority_delta: None,
                priority_reason: None,
                depends_on: Vec::new(),
                blocked_by: Vec::new(),
            },
        });
        tool_request.apply_cli_host_context(
            request.parent_thread_id.clone(),
            request.parent_turn_id.clone(),
        );
        PlanningTaskToolService::new(self.repository.clone(), PriorityQueueService::new())
            .handle_request(&request.workspace_directory, tool_request)?;
        Ok(PlanningWorkerResponse {
            operation: request.operation,
            thread_id: Some("tool-worker-thread".to_string()),
            turn_id: Some("tool-worker-turn".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(empty_task_commands_worker_message().to_string()),
            changed_planning_file_paths: Vec::new(),
        })
    }
}

struct BlockingPlanningWorkerPort {
    started_tx: std::sync::mpsc::Sender<()>,
    release_rx: Mutex<std::sync::mpsc::Receiver<()>>,
    returned_tx: std::sync::mpsc::Sender<()>,
}

impl PlanningWorkerPort for BlockingPlanningWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        self.started_tx
            .send(())
            .map_err(|error| anyhow::anyhow!("failed to report worker start: {error}"))?;
        self.release_rx
            .lock()
            .map_err(|_| anyhow::anyhow!("blocking worker release mutex poisoned"))?
            .recv()
            .map_err(|error| anyhow::anyhow!("failed to await worker release: {error}"))?;
        self.returned_tx
            .send(())
            .map_err(|error| anyhow::anyhow!("failed to report worker return: {error}"))?;
        Ok(PlanningWorkerResponse {
            operation: request.operation,
            thread_id: None,
            turn_id: None,
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some("late worker result".to_string()),
            changed_planning_file_paths: Vec::new(),
        })
    }
}

#[derive(Default)]
struct CountingPlanningWorkerPort {
    calls: Mutex<usize>,
}

impl CountingPlanningWorkerPort {
    fn call_count(&self) -> usize {
        *self
            .calls
            .lock()
            .expect("worker call count should not be poisoned")
    }
}

impl PlanningWorkerPort for CountingPlanningWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        *self
            .calls
            .lock()
            .expect("worker call count should not be poisoned") += 1;
        Ok(PlanningWorkerResponse {
            operation: request.operation,
            thread_id: None,
            turn_id: None,
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some("counted".to_string()),
            changed_planning_file_paths: Vec::new(),
        })
    }
}

impl PlanningWorkerPort for FailingPlanningWorkerPort {
    fn run_planning_session(
        &self,
        _request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        Err(anyhow::anyhow!("worker boom"))
    }
}

struct ReuseSlotBeforeCommitReadyWorkerPort {
    workspace_directory: String,
    expected_lease: ParallelModeSlotLeaseSnapshot,
    calls: Mutex<usize>,
}

impl ReuseSlotBeforeCommitReadyWorkerPort {
    fn new(
        workspace_directory: impl Into<String>,
        expected_lease: ParallelModeSlotLeaseSnapshot,
    ) -> Self {
        Self {
            workspace_directory: workspace_directory.into(),
            expected_lease,
            calls: Mutex::new(0),
        }
    }
}

impl PlanningWorkerPort for ReuseSlotBeforeCommitReadyWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        let mut calls = self.calls.lock().expect("reuse worker mutex should hold");
        if *calls == 0 {
            replace_slot_generation(&self.workspace_directory, &self.expected_lease);
        }
        *calls += 1;
        Ok(PlanningWorkerResponse {
            operation: request.operation,
            thread_id: Some("replacement-worker-thread".to_string()),
            turn_id: Some("replacement-worker-turn".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some("planning worker disabled".to_string()),
            changed_planning_file_paths: Vec::new(),
        })
    }
}

impl PlanningWorkerPort for PanickingPlanningWorkerPort {
    fn run_planning_session(
        &self,
        _request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        panic!("planning worker panic fixture")
    }
}

struct StaticPlanningWorkerPort {
    final_agent_message: &'static str,
}

impl StaticPlanningWorkerPort {
    fn new(final_agent_message: &'static str) -> Self {
        Self {
            final_agent_message,
        }
    }
}

impl PlanningWorkerPort for StaticPlanningWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        Ok(PlanningWorkerResponse {
            operation: request.operation,
            thread_id: Some("worker-thread-1".to_string()),
            turn_id: Some("worker-turn-1".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(self.final_agent_message.to_string()),
            changed_planning_file_paths: Vec::new(),
        })
    }
}

struct SequencedPlanningWorkerPort {
    final_agent_messages: Mutex<VecDeque<&'static str>>,
}

impl SequencedPlanningWorkerPort {
    fn new<const N: usize>(messages: [&'static str; N]) -> Self {
        Self {
            final_agent_messages: Mutex::new(VecDeque::from(messages)),
        }
    }
}

impl PlanningWorkerPort for SequencedPlanningWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> anyhow::Result<PlanningWorkerResponse> {
        let final_agent_message = self
            .final_agent_messages
            .lock()
            .expect("sequenced worker mutex should not be poisoned")
            .pop_front()
            .expect("sequenced worker should have a response for every request");
        Ok(PlanningWorkerResponse {
            operation: request.operation,
            thread_id: Some("worker-thread-1".to_string()),
            turn_id: Some("worker-turn-1".to_string()),
            runtime_envelope: Some(test_planning_worker_runtime_envelope()),
            final_agent_message: Some(final_agent_message.to_string()),
            changed_planning_file_paths: Vec::new(),
        })
    }
}

fn invalid_task_command_worker_message() -> &'static str {
    r#"The worker tried to update planning.

```json
{"planning_task_commands":{"version":1,"commands":[{"create_task":{"title":"Missing op"}}]}}
```"#
}

fn done_task_command_worker_message() -> &'static str {
    r#"The repair worker corrected planning.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"update_task","task_id":"task-1","status":"done","priority_reason":"Completed by official completion repair."}]}}
```"#
}

fn empty_task_commands_worker_message() -> &'static str {
    r#"The worker found no planning changes.

```json
{"planning_task_commands":{"version":1,"commands":[]}}
```"#
}

fn proposed_followup_worker_message() -> &'static str {
    r#"The worker completed the current queue head and proposed a follow-up.

```json
{"planning_task_commands":{"version":1,"commands":[{"op":"update_task","task_id":"task-1","status":"done","priority_reason":"Completed by the latest main reply."},{"op":"create_task","title":"Review follow-up proposal","description":"Review the completed work and decide whether to continue.","direction_id":"general-workstream","direction_relation_note":"follows the general workstream after queue head completion","status":"proposed","base_priority":70,"priority_reason":"Potential follow-up after the completed queue head."}]}}
```"#
}

struct TempPlanningWorkspace {
    path: String,
}

impl TempPlanningWorkspace {
    fn new(prefix: &str) -> Self {
        crate::test_utils::install_test_runtime_roots();
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
        fs::create_dir_all(&path).expect("temp planning workspace should be created");
        Self {
            path: path.display().to_string(),
        }
    }

    fn new_git(prefix: &str) -> Self {
        let workspace = Self::new(prefix);
        run_git(&workspace.path, &["init", "-q"]);
        run_git(&workspace.path, &["config", "user.name", "RefinedStone"]);
        run_git(
            &workspace.path,
            &["config", "user.email", "chem.en.9273@gmail.com"],
        );
        fs::write(format!("{}/README.md", workspace.path), "seed\n")
            .expect("seed file should write");
        run_git(&workspace.path, &["add", "README.md"]);
        run_git(&workspace.path, &["commit", "-qm", "init"]);
        run_git(&workspace.path, &["branch", "akra"]);
        run_git(&workspace.path, &["branch", "prerelease"]);
        let origin = format!("{}/.git/test-origin.git", workspace.path);
        run_git(&workspace.path, &["init", "--bare", "-q", &origin]);
        run_git(&workspace.path, &["remote", "add", "origin", &origin]);
        run_git(
            &workspace.path,
            &["push", "-q", "-u", "origin", "prerelease"],
        );
        workspace
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_git(workspace_dir: &str, args: &[&str]) {
    let output = crate::test_utils::git_command()
        .current_dir(workspace_dir)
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

struct TempPlanningWorkspaceBlocker {
    path: String,
}

impl TempPlanningWorkspaceBlocker {
    fn new(prefix: &str) -> Self {
        crate::test_utils::install_test_runtime_roots();
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
        fs::write(&path, "not a directory")
            .expect("temp planning workspace blocker file should be created");
        Self {
            path: path.display().to_string(),
        }
    }
}

impl Drop for TempPlanningWorkspaceBlocker {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
