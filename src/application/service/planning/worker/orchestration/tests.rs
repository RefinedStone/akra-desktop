use super::test_support::*;
use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityOfficialRefreshClaimStatus, PlanningAuthorityPort,
};
use crate::application::port::outbound::planning_task_repository_port::NoopPlanningTaskRepositoryPort;
use crate::application::port::outbound::planning_worker_port::{
    PlanningWorkerOperation, PlanningWorkerResponse, test_planning_worker_runtime_envelope,
};
use crate::domain::planning::PostTurnContinuationGate;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[test]
fn official_completion_refresh_reports_already_completed_claim_before_worker_run() {
    let workspace = workspace("official-completion-already-completed");
    let repo = Arc::new(NoopPlanningTaskRepositoryPort);
    seed_authority(repo.as_ref(), &workspace);
    let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
        "# Result Output\n- Summarize completed work.",
    ));
    let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
        operation: PlanningWorkerOperation::RefreshQueue,
        thread_id: Some("worker-thread-completed".to_string()),
        turn_id: Some("worker-turn-completed".to_string()),
        runtime_envelope: Some(test_planning_worker_runtime_envelope()),
        final_agent_message: Some("should not run".to_string()),
        changed_planning_file_paths: Vec::new(),
    }));
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let refresh_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("refresh order should reserve");
    assert_eq!(
        authority
            .acquire_official_refresh_claim(&workspace, refresh_order, "completed-owner")
            .expect("refresh claim should acquire"),
        PlanningAuthorityOfficialRefreshClaimStatus::Acquired
    );
    authority
        .release_official_refresh_claim(&workspace, refresh_order, "completed-owner")
        .expect("refresh claim should release");
    let service =
        orchestration_service_with_authority(worker.clone(), workspace_port, repo, authority);
    let contract = official_completion_contract_with_order(refresh_order);

    let error = service
        .refresh_queue_from_official_completion(PlanningOfficialCompletionRefreshRequest {
            workspace_directory: &workspace,
            parent_thread_id: Some("parent-thread-completed"),
            latest_user_message: None,
            latest_main_reply: "done",
            previous_handoff_task: None,
            contract: &contract,
        })
        .expect_err("completed order should fail before worker execution");

    assert!(error.to_string().contains("already completed"));
    assert!(worker.requests().is_empty());
}

#[test]
fn official_refresh_permit_waits_for_earlier_claim_then_cancels_on_drop() {
    let workspace = workspace("official-completion-waiting");
    let repo = Arc::new(NoopPlanningTaskRepositoryPort);
    let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
        "# Result Output\n- Summarize completed work.",
    ));
    let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
        operation: PlanningWorkerOperation::RefreshQueue,
        thread_id: None,
        turn_id: None,
        runtime_envelope: Some(test_planning_worker_runtime_envelope()),
        final_agent_message: None,
        changed_planning_file_paths: Vec::new(),
    }));
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let first_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("first order should reserve");
    let second_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("second order should reserve");
    assert_eq!(
        authority
            .acquire_official_refresh_claim(&workspace, first_order, "first-owner")
            .expect("first claim should acquire"),
        PlanningAuthorityOfficialRefreshClaimStatus::Acquired
    );
    let release_authority = authority.clone();
    let release_workspace = workspace.clone();
    let release_handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        release_authority
            .release_official_refresh_claim(&release_workspace, first_order, "first-owner")
            .expect("first claim should release from waiter thread");
    });
    let service =
        orchestration_service_with_authority(worker, workspace_port, repo, authority.clone());

    let permit = service
        .acquire_official_refresh_permit(&workspace, second_order, None)
        .expect("second order should acquire after first order releases");
    release_handle
        .join()
        .expect("release helper thread should complete");
    drop(permit);

    assert_eq!(
        authority
            .acquire_official_refresh_claim(&workspace, second_order, "second-owner")
            .expect("second order should be reusable after unfinished permit drop"),
        PlanningAuthorityOfficialRefreshClaimStatus::Acquired
    );
    authority
        .cancel_official_refresh_claim(&workspace, second_order, "second-owner")
        .expect("replacement claim should cancel");
}

#[test]
fn a_failed_official_refresh_lets_the_next_order_continue() {
    next_order_continues_after_a_failure("official-completion-failed-head", Some(&[]));
}

#[test]
fn a_refresh_that_cannot_read_handed_work_lets_the_next_order_continue() {
    next_order_continues_after_a_failure("official-completion-handed-unknown", None);
}

fn next_order_continues_after_a_failure(label: &str, handed_task_ids: Option<&[&str]>) {
    let workspace = workspace(label);
    let repo = Arc::new(NoopPlanningTaskRepositoryPort);
    seed_authority(repo.as_ref(), &workspace);
    repo.set_handed_task_ids(&workspace, handed_task_ids);
    let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
        "# Result Output\n- Summarize completed work.",
    ));
    let worker = Arc::new(RecordingPlanningWorkerPort {
        response: std::sync::Mutex::new(None),
        requests: Default::default(),
        after_run: None,
    });
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let failed_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("first order should reserve");
    let next_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("second order should reserve");
    let service =
        orchestration_service_with_authority(worker, workspace_port, repo, authority.clone());
    let contract = official_completion_contract_with_order(failed_order);

    service
        .refresh_queue_from_official_completion(PlanningOfficialCompletionRefreshRequest {
            workspace_directory: &workspace,
            parent_thread_id: None,
            latest_user_message: None,
            latest_main_reply: "done",
            previous_handoff_task: None,
            contract: &contract,
        })
        .expect_err("the refresh worker should fail");

    assert_eq!(
        authority
            .acquire_official_refresh_claim(&workspace, next_order, "next-owner")
            .expect("next order should be readable"),
        PlanningAuthorityOfficialRefreshClaimStatus::Acquired
    );
}

#[test]
fn official_refresh_permit_wait_stops_when_post_turn_continuation_is_superseded() {
    let workspace = workspace("official-completion-cancelled-wait");
    let repo = Arc::new(NoopPlanningTaskRepositoryPort);
    let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
        "# Result Output\n- Summarize completed work.",
    ));
    let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
        operation: PlanningWorkerOperation::RefreshQueue,
        thread_id: None,
        turn_id: None,
        runtime_envelope: Some(test_planning_worker_runtime_envelope()),
        final_agent_message: None,
        changed_planning_file_paths: Vec::new(),
    }));
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let first_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("first order should reserve");
    let second_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("second order should reserve");
    assert_eq!(
        authority
            .acquire_official_refresh_claim(&workspace, first_order, "first-owner")
            .expect("first claim should acquire"),
        PlanningAuthorityOfficialRefreshClaimStatus::Acquired
    );
    let service =
        orchestration_service_with_authority(worker, workspace_port, repo, authority.clone());
    let gate = PostTurnContinuationGate::default();
    let continuation_permit = gate.capture();
    let cancel_handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        gate.advance();
    });

    let started_at = std::time::Instant::now();
    let error = match service.acquire_official_refresh_permit(
        &workspace,
        second_order,
        Some(&continuation_permit),
    ) {
        Ok(_) => panic!("superseded waiter must stop without acquiring a later order"),
        Err(error) => error,
    };
    cancel_handle
        .join()
        .expect("cancellation helper should complete");
    authority
        .release_official_refresh_claim(&workspace, first_order, "first-owner")
        .expect("first claim should release");

    assert!(error.to_string().contains("superseded while waiting"));
    assert!(started_at.elapsed() < Duration::from_secs(1));
}

#[test]
fn superseded_official_refresh_reacquires_same_order_then_completes() {
    let workspace = workspace("official-completion-superseded-retry");
    let repo = Arc::new(NoopPlanningTaskRepositoryPort);
    seed_authority(repo.as_ref(), &workspace);
    let workspace_port = Arc::new(RecordingPlanningWorkspacePort::new(
        "# Result Output\n- Summarize completed work.",
    ));
    let worker = Arc::new(RecordingPlanningWorkerPort::new(PlanningWorkerResponse {
        operation: PlanningWorkerOperation::RefreshQueue,
        thread_id: Some("worker-thread-retry".to_string()),
        turn_id: Some("worker-turn-retry".to_string()),
        runtime_envelope: Some(test_planning_worker_runtime_envelope()),
        final_agent_message: Some("official refresh applied".to_string()),
        changed_planning_file_paths: Vec::new(),
    }));
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let refresh_order = authority
        .reserve_next_official_refresh_order(&workspace)
        .expect("refresh order should reserve");
    let mut service = orchestration_service_with_authority(
        worker.clone(),
        workspace_port,
        repo,
        authority.clone(),
    );
    let gate = PostTurnContinuationGate::default();
    let superseded_once = Arc::new(AtomicBool::new(false));
    let hook_gate = gate.clone();
    let hook_superseded_once = superseded_once.clone();
    service.before_result_application = Some(Arc::new(move || {
        if !hook_superseded_once.swap(true, Ordering::SeqCst) {
            hook_gate.advance();
        }
    }));
    let contract = official_completion_contract_with_order(refresh_order);

    let first_error = service
        .refresh_queue_from_official_completion_with_permit(
            PlanningOfficialCompletionRefreshRequest {
                workspace_directory: &workspace,
                parent_thread_id: Some("parent-thread-retry"),
                latest_user_message: None,
                latest_main_reply: "done",
                previous_handoff_task: None,
                contract: &contract,
            },
            &gate.capture(),
        )
        .expect_err("superseded result must cancel without consuming its order");
    assert!(
        first_error
            .to_string()
            .contains("before worker result application")
    );

    let outcome = service
        .refresh_queue_from_official_completion_with_permit(
            PlanningOfficialCompletionRefreshRequest {
                workspace_directory: &workspace,
                parent_thread_id: Some("parent-thread-retry"),
                latest_user_message: None,
                latest_main_reply: "done",
                previous_handoff_task: None,
                contract: &contract,
            },
            &gate.capture(),
        )
        .expect("same order should be reacquired and completed by the current generation");

    assert_eq!(
        outcome.worker_summary.as_deref(),
        Some("official refresh applied")
    );
    assert_eq!(worker.requests().len(), 2);
    assert_eq!(
        authority
            .acquire_official_refresh_claim(&workspace, refresh_order, "after-success-owner")
            .expect("completed order should inspect"),
        PlanningAuthorityOfficialRefreshClaimStatus::AlreadyCompleted
    );
}

#[cfg(any(target_os = "linux", target_vendor = "apple", windows))]
#[test]
fn official_refresh_owner_token_captures_process_start_identity() {
    let pid = std::process::id();
    let identity = crate::process_liveness::process_start_identity(pid)
        .expect("current process identity probe should succeed")
        .expect("supported OS should expose process start identity");

    let token = authority_claim_owner_token(
        &SqlitePlanningAuthorityAdapter::new(),
        "official-refresh",
        17,
    )
    .expect("official refresh owner token should include a birth identity");

    assert!(token.starts_with(&format!("official-refresh-{pid}-17-")));
    assert!(token.ends_with(&format!("-process-start:{identity}")));
}
