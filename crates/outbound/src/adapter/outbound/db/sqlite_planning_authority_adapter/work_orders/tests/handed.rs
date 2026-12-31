use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::PlanningTaskRepositoryPort;
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningWorkOrderRepositoryPort, PlanningWorkPermitBlockReason, PlanningWorkPermitDecision,
    PlanningWorkPermitRepositoryPort, PlanningWorkPermitStage,
};
use crate::domain::handed_work::{
    HANDED_WORK_ORIGIN, HandedWork, HandedWorkFailure, HandedWorkState, HandedWorkTerms,
};
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeDeliveryTargetSnapshot,
    ParallelModePoolResetPolicy, ParallelModePoolResetReport, ParallelModePoolResetRunId,
    ParallelModeRepositoryVisibility, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
};

use super::super::handed;
use super::{
    SqlitePlanningAuthorityAdapter, candidate, connection, register_document, register_next, seed,
    snapshot, task, workspace,
};

fn terms(base_branch: &str) -> HandedWorkTerms {
    HandedWorkTerms {
        base_branch: base_branch.into(),
        seen_projects: vec!["p-other".into()],
        granted_projects: vec!["p-granted".into()],
        start_commit_sha: Some("a".repeat(40)),
    }
}

fn store(workspace: &str, terms: &HandedWorkTerms) {
    PlanningWorkOrderRepositoryPort::store_handed_work_terms(
        &SqlitePlanningAuthorityAdapter::new(),
        workspace,
        "attempt-1",
        terms,
    )
    .unwrap();
}

fn handed_over(name: &str) -> String {
    let workspace = workspace(name);
    seed(&workspace, vec![task("ordinary-task")]);
    store(&workspace, &terms("dev"));
    let before = snapshot(&workspace);
    register_document(
        &workspace,
        "attempt-1",
        HANDED_WORK_ORIGIN,
        "handed-task",
        before.planning_revision,
        &candidate(&before, "handed-task"),
    )
    .unwrap();
    workspace
}

fn load(workspace: &str, task_id: &str) -> Option<HandedWork> {
    PlanningAuthorityPort::handed_work_for_task(
        &SqlitePlanningAuthorityAdapter::new(),
        workspace,
        task_id,
    )
    .unwrap()
}

fn outcome(workspace: &str) -> Option<HandedWorkState> {
    load(workspace, "handed-task").unwrap().outcome
}

fn settle(workspace: &str, task_id: &str, state: &HandedWorkState) {
    let mut connection = connection(workspace);
    let transaction = connection.transaction().unwrap();
    handed::settle(&transaction, task_id, state).unwrap();
    transaction.commit().unwrap();
}

fn permit(workspace: &str, stage: PlanningWorkPermitStage) -> PlanningWorkPermitDecision {
    permit_for(workspace, "handed-task", stage)
}

fn permit_for(
    workspace: &str,
    task_id: &str,
    stage: PlanningWorkPermitStage,
) -> PlanningWorkPermitDecision {
    PlanningWorkPermitRepositoryPort::check_work_order_permit_for_task(
        &SqlitePlanningAuthorityAdapter::new(),
        workspace,
        task_id,
        stage,
        None,
    )
    .unwrap()
}

#[test]
fn terms_can_change_only_until_the_attempt_is_registered() {
    let workspace = workspace("handed-terms");
    seed(&workspace, vec![task("ordinary-task")]);
    store(&workspace, &terms("old"));
    store(&workspace, &terms("dev"));
    let before = snapshot(&workspace);
    register_document(
        &workspace,
        "attempt-1",
        HANDED_WORK_ORIGIN,
        "handed-task",
        before.planning_revision,
        &candidate(&before, "handed-task"),
    )
    .unwrap();
    store(&workspace, &terms("late"));

    assert_eq!(
        load(&workspace, "handed-task"),
        Some(HandedWork {
            terms: terms("dev"),
            outcome: None,
            started: false
        })
    );
    assert_eq!(load(&workspace, "ordinary-task"), None);
}

#[test]
fn the_first_failure_stays_and_an_open_pull_request_wins() {
    let workspace = handed_over("handed-outcome");
    let failed = |reason| HandedWorkState::Failed { reason };
    settle(
        &workspace,
        "handed-task",
        &failed(HandedWorkFailure::StartupFailed),
    );
    settle(
        &workspace,
        "handed-task",
        &failed(HandedWorkFailure::BaseBranchChanged),
    );
    assert_eq!(
        outcome(&workspace),
        Some(failed(HandedWorkFailure::StartupFailed))
    );
    let pull = HandedWorkState::Pull {
        number: 7,
        head_sha: "b".repeat(40),
    };
    settle(&workspace, "handed-task", &pull);
    settle(
        &workspace,
        "handed-task",
        &failed(HandedWorkFailure::StartupFailed),
    );
    assert_eq!(outcome(&workspace), Some(pull));
}

/// 보통 작업과 다른 곳에서 온 일은 들지 않는다.
#[test]
fn only_the_tasks_of_handed_work_are_handed_tasks() {
    let workspace = handed_over("handed-task-ids");
    let before = snapshot(&workspace);
    register_document(
        &workspace,
        "issue-1",
        "issue",
        "issue-task",
        before.planning_revision,
        &candidate(&before, "issue-task"),
    )
    .unwrap();

    let handed = PlanningTaskRepositoryPort::handed_task_ids(
        &SqlitePlanningAuthorityAdapter::new(),
        &workspace,
    );
    assert_eq!(handed.unwrap(), ["handed-task".to_string()].into());
}

#[test]
fn a_failure_is_recorded_only_for_handed_work() {
    let workspace = handed_over("handed-only");
    register_next(&workspace, "order-1", "issue-task");
    let adapter = SqlitePlanningAuthorityAdapter::new();
    for other in ["ordinary-task", "issue-task"] {
        assert!(
            PlanningAuthorityPort::fail_handed_work(
                &adapter,
                &workspace,
                other,
                HandedWorkFailure::StartupFailed
            )
            .is_err()
        );
    }
    assert_eq!(outcome(&workspace), None);
}

#[test]
fn an_attempt_starts_without_a_stored_permit_but_never_runs_or_merges_by_itself_again() {
    let workspace = handed_over("handed-permits");
    for stage in [
        PlanningWorkPermitStage::Dispatch,
        PlanningWorkPermitStage::Push,
        PlanningWorkPermitStage::PullRequest,
    ] {
        assert!(matches!(
            permit(&workspace, stage),
            PlanningWorkPermitDecision::Granted {
                requires_human_review: false
            }
        ));
    }
    assert!(matches!(
        permit(&workspace, PlanningWorkPermitStage::Integrate),
        PlanningWorkPermitDecision::Denied(PlanningWorkPermitBlockReason::Missing)
    ));

    settle(
        &workspace,
        "handed-task",
        &HandedWorkState::Failed {
            reason: HandedWorkFailure::StartupFailed,
        },
    );
    assert!(matches!(
        permit(&workspace, PlanningWorkPermitStage::Dispatch),
        PlanningWorkPermitDecision::Denied(_)
    ));
}

fn failed_run(workspace: &str) {
    let detail: ParallelModeAgentSessionDetailSnapshot = serde_json::from_value(serde_json::json!({
        "session_key": "run-1", "agent_id": "agent", "task_id": "handed-task", "task_title": "t",
        "slot_id": "slot-1", "thread_id": null, "worktree_path": "/w", "branch_name": "b",
        "lease_started_at": "2026-12-29T00:00:00Z", "state_label": "failed",
        "completion_state_label": "failed", "latest_summary": "the run failed",
        "validation_summary": "", "authority_refresh_outcome": "", "distributor_outcome": null,
        "history": [], "updated_at": "2026-12-29T00:00:00Z"
    }))
    .unwrap();
    PlanningAuthorityPort::upsert_runtime_session_detail(
        &SqlitePlanningAuthorityAdapter::new(),
        workspace,
        &detail,
    )
    .unwrap();
}

fn reset_report(workspace: &str, session_keys: &[&str]) {
    let mut report = ParallelModePoolResetReport::new(
        ParallelModePoolResetRunId::new("reset-1"),
        ParallelModePoolResetPolicy::ForceDisposable,
    );
    report.reset_session_keys = session_keys.iter().map(|key| key.to_string()).collect();
    SqlitePlanningAuthorityAdapter::apply_parallel_pool_reset_report(workspace, &report).unwrap();
}

#[test]
fn a_pool_reset_keeps_why_a_run_failed() {
    let run_failed = Some(HandedWorkState::Failed {
        reason: HandedWorkFailure::RunFailed,
    });
    let workspace = handed_over("handed-reset-all");
    failed_run(&workspace);
    SqlitePlanningAuthorityAdapter::clear_parallel_runtime_projections(&workspace, "test").unwrap();
    assert_eq!(outcome(&workspace), run_failed);

    // 일부 slot 만 되돌리면, 지우는 줄의 끝만 적는다.
    let workspace = handed_over("handed-reset-some");
    failed_run(&workspace);
    reset_report(&workspace, &["another-run"]);
    assert_eq!(outcome(&workspace), None);
    reset_report(&workspace, &["run-1"]);
    assert_eq!(outcome(&workspace), run_failed);
}

#[test]
fn a_pool_reset_does_not_end_an_attempt_that_waits() {
    let workspace = handed_over("handed-reset-waiting");
    SqlitePlanningAuthorityAdapter::clear_parallel_runtime_projections(&workspace, "test").unwrap();
    assert_eq!(outcome(&workspace), None);
}

#[test]
fn a_task_that_joins_a_started_attempt_later_does_not_run() {
    let workspace = handed_over("handed-supplemental");
    // PR 검증의 `remediate` 는 같은 work order 에 새 작업을 더한다.
    let connection = connection(&workspace);
    connection
        .execute_batch(
            "INSERT INTO planning_work_order_tasks (task_id, work_order_id, ordinal)
                 VALUES ('ordinary-task', 'attempt-1', 1);
             INSERT INTO planning_work_order_started_tasks
                 (work_order_id, task_id, first_session_key)
                 VALUES ('attempt-1', 'handed-task', 'run-1');",
        )
        .unwrap();

    assert!(matches!(
        permit_for(
            &workspace,
            "ordinary-task",
            PlanningWorkPermitStage::Dispatch
        ),
        PlanningWorkPermitDecision::Denied(_)
    ));
}

#[test]
fn a_slot_that_delivers_to_another_branch_does_not_take_the_attempt() {
    let workspace = handed_over("handed-frozen-base");
    let lease = |branch: &str| {
        let lease = ParallelModeSlotLeaseSnapshot::new(
            "slot-1",
            "handed-task",
            "Task",
            "agent",
            "agent/slot-1",
            "/tmp/synthetic/slot-1",
            ParallelModeSlotLeaseState::Leased,
            "2026-12-29T00:00:00Z",
            None,
        )
        .with_lease_generation("b".repeat(64))
        .with_delivery_target(ParallelModeDeliveryTargetSnapshot::new(
            "origin",
            "synthetic/repository",
            ParallelModeRepositoryVisibility::Private,
            branch,
            "a".repeat(40),
        ));
        SqlitePlanningAuthorityAdapter::upsert_runtime_slot_lease(&workspace, &lease)
    };

    let refused = lease("release").unwrap_err().to_string();
    assert!(refused.contains("handed work was refused"), "{refused}");
    lease("dev").unwrap();
}
