use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningWorkOrderRepositoryPort, PlanningWorkPermitBlockReason, PlanningWorkPermitDecision,
    PlanningWorkPermitRepositoryPort, PlanningWorkPermitStage,
};
use crate::domain::handed_work::{
    HANDED_WORK_ORIGIN, HandedWork, HandedWorkFailure, HandedWorkState, HandedWorkTerms,
};

use super::super::handed;
use super::{
    SqlitePlanningAuthorityAdapter, candidate, connection, register_document, register_next, seed,
    snapshot, task, workspace,
};

fn terms(base_branch: &str) -> HandedWorkTerms {
    HandedWorkTerms {
        base_branch: base_branch.into(),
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
    PlanningWorkPermitRepositoryPort::check_work_order_permit_for_task(
        &SqlitePlanningAuthorityAdapter::new(),
        workspace,
        "handed-task",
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
