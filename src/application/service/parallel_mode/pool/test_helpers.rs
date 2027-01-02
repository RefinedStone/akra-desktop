use super::*;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::service::parallel_mode::pool::allocation_lock::acquire_pool_mutation_lock;
use crate::application::service::parallel_mode::pool::board::build_blocked_pool_board;
use crate::application::service::parallel_mode::pool::paths::resolve_branch_head;
use crate::application::service::parallel_mode::readiness::detect_git_repo_root;
use crate::application::service::parallel_mode::{
    FreshPoolIntegrationTargetProof, remote_tracking_branch_ref,
    try_parallel_mode_integration_branch_for_repo, try_push_remote_name,
};
use crate::domain::parallel_mode::{
    ParallelModePoolBoardSnapshot, ParallelModePoolResetPolicy, ParallelModePoolResetReport,
    ParallelModeReadinessSnapshot,
};
use std::path::Path;

pub(crate) fn build_pool_board(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
    readiness_snapshot: Option<&ParallelModeReadinessSnapshot>,
) -> ParallelModePoolBoardSnapshot {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    build_pool_board_with_runtime(
        &runtime,
        planning_authority,
        workspace_dir,
        readiness_snapshot,
    )
}

pub(crate) fn reconcile_pool_board(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
) -> ParallelModePoolBoardSnapshot {
    match reconcile_pool_board_and_context(planning_authority, runtime, workspace_dir) {
        Ok((_, pool)) => pool,
        Err(error) => {
            let (pool, _) = *error;
            pool
        }
    }
}

pub(crate) fn test_fixture_pool_target_from_tracking_ref(
    workspace_dir: &str,
) -> Result<FreshPoolIntegrationTargetProof, String> {
    let repo_root = detect_git_repo_root(workspace_dir)
        .ok_or_else(|| "git repository is unavailable".to_string())?;
    let push_remote = try_push_remote_name(&repo_root)?;
    let integration_branch = try_parallel_mode_integration_branch_for_repo(&repo_root)?;
    let remote_ref = remote_tracking_branch_ref(&push_remote, &integration_branch);
    let commit_sha = resolve_branch_head(&repo_root, &remote_ref)
        .ok_or_else(|| "test fixture pool integration target is unavailable".to_string())?;
    Ok(FreshPoolIntegrationTargetProof::for_test_fixture(
        repo_root,
        push_remote,
        integration_branch,
        commit_sha,
    ))
}

pub(crate) fn reset_pool_for_parallel_enable(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    policy: ParallelModePoolResetPolicy,
) -> Result<ParallelModePoolResetReport, String> {
    let target = test_fixture_pool_target_from_tracking_ref(workspace_dir)?;
    reset_pool_for_parallel_enable_with_target(
        planning_authority,
        runtime,
        workspace_dir,
        policy,
        &target,
    )
}

pub(crate) fn reset_pool_for_parallel_enable_with_target(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    policy: ParallelModePoolResetPolicy,
    target: &FreshPoolIntegrationTargetProof,
) -> Result<ParallelModePoolResetReport, String> {
    let mutation_lock = acquire_pool_mutation_lock(planning_authority, runtime, workspace_dir)
        .map_err(|detail| {
            if detail == "canonical root inspection failed" {
                "canonical repository root is unavailable".to_string()
            } else {
                detail
            }
        })?;
    reset_pool_for_parallel_enable_with_target_locked(
        planning_authority,
        runtime,
        workspace_dir,
        policy,
        target,
        &mutation_lock,
    )
}

pub(crate) fn reconcile_pool_board_and_context(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
) -> PoolBoardWithContextResult {
    let target = test_fixture_pool_target_from_tracking_ref(workspace_dir).map_err(|detail| {
        Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "test reconcile blocked / verified fixture target is unavailable",
                &detail,
            ),
            detail,
        ))
    })?;
    reconcile_pool_board_and_context_with_target(
        planning_authority,
        runtime,
        workspace_dir,
        &target,
    )
}

pub(crate) fn inspect_pool_board(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> ParallelModePoolBoardSnapshot {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    inspect_pool_board_with_runtime(&runtime, planning_authority, workspace_dir)
}

pub(crate) fn inspect_pool_board_and_context(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> PoolBoardWithContextResult {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    inspect_pool_board_and_context_with_runtime(&runtime, planning_authority, workspace_dir)
}

pub(crate) fn load_pool_runtime_context(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<PoolRuntimeContext, (&'static str, &'static str)> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    load_pool_runtime_context_with_runtime(&runtime, planning_authority, workspace_dir)
}

pub(crate) fn resolve_workspace_slot_lease(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<Option<WorkspaceSlotLeaseResolution>, String> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    resolve_workspace_slot_lease_with_runtime(&runtime, planning_authority, workspace_dir)
}

pub(crate) fn resolve_workspace_head_sha(workspace_path: &Path) -> Option<String> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    resolve_workspace_head_sha_with_runtime(&runtime, workspace_path)
}
