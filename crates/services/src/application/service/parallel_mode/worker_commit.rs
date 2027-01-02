use crate::application::port::outbound::parallel_mode_runtime_port::{
    ParallelWorkerCommitOutcome, ParallelWorkerCommitRequest,
};
use crate::domain::parallel_mode::{ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState};

use super::pool::start_commit::ensure_start_ancestor;
use super::{
    ParallelModeService, acquire_pool_mutation_lock, resolve_workspace_head_sha_with_runtime,
    resolve_workspace_slot_lease_with_runtime,
};

impl ParallelModeService {
    pub fn prepare_workspace_worker_commit(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<ParallelWorkerCommitOutcome, String> {
        let mutation_lock = acquire_pool_mutation_lock(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            &expected_lease.worktree_path,
        )?;
        let resolution = self.resolve_exact_running_worker_lease(expected_lease)?;
        mutation_lock.verify_pool_root(&resolution.context.pool_root)?;
        let source_base = resolution
            .lease
            .frozen_source_base_commit_sha()
            .ok_or_else(|| "parallel worker lease has no frozen source range".to_string())?;
        let expected_head = resolve_workspace_head_sha_with_runtime(
            self.parallel_runtime.as_ref(),
            &resolution.workspace_path,
        )
        .ok_or_else(|| {
            format!(
                "slot `{}` HEAD could not be resolved before host commit",
                resolution.lease.slot_id
            )
        })?;
        // The existing commit adapter validates the full delivered range (including
        // inherited work). Separately fence its exact expected HEAD to the explicit
        // start, so a reset to another descendant of the merge-base cannot pass.
        ensure_start_ancestor(
            self.parallel_runtime.as_ref(),
            &resolution.lease.worktree_path,
            resolution.lease.start_commit_sha.as_deref(),
            &expected_head,
        )?;
        let commit_message = format!("akra: complete {}", resolution.lease.branch_name);
        let outcome =
            self.parallel_runtime
                .prepare_parallel_worker_commit(ParallelWorkerCommitRequest {
                    workspace_directory: &resolution.lease.worktree_path,
                    expected_branch_name: &resolution.lease.branch_name,
                    expected_base_commit_sha: source_base,
                    expected_head_commit_sha: &expected_head,
                    commit_message: &commit_message,
                    commit_timestamp: &resolution.lease.leased_at,
                })?;

        let refreshed = self.resolve_exact_running_worker_lease(expected_lease)?;
        mutation_lock.verify_pool_root(&refreshed.context.pool_root)?;
        let refreshed_head = resolve_workspace_head_sha_with_runtime(
            self.parallel_runtime.as_ref(),
            &refreshed.workspace_path,
        )
        .ok_or_else(|| {
            format!(
                "slot `{}` HEAD could not be resolved after host commit",
                refreshed.lease.slot_id
            )
        })?;
        if refreshed_head != outcome.commit_sha {
            return Err(format!(
                "slot `{}` HEAD changed after host commit; expected `{}`",
                refreshed.lease.slot_id, outcome.commit_sha
            ));
        }
        Ok(outcome)
    }

    fn resolve_exact_running_worker_lease(
        &self,
        expected_lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<super::WorkspaceSlotLeaseResolution, String> {
        let resolution = resolve_workspace_slot_lease_with_runtime(
            self.parallel_runtime.as_ref(),
            self.planning_authority.as_ref(),
            &expected_lease.worktree_path,
        )?
        .ok_or_else(|| {
            format!(
                "slot `{}` no longer has an active worker lease",
                expected_lease.slot_id
            )
        })?;
        if resolution.lease.state != ParallelModeSlotLeaseState::Running {
            return Err(format!(
                "slot `{}` is not Running during host commit",
                expected_lease.slot_id
            ));
        }
        if !resolution.lease.same_generation_as(expected_lease) {
            return Err(format!(
                "slot `{}` lease identity changed before host commit",
                expected_lease.slot_id
            ));
        }
        if self
            .planning_authority
            .worker_task_requires_preservation(
                &resolution.context.repo_root,
                &resolution.lease.task_id,
            )
            .map_err(|_| "waiting worker state could not be checked".to_string())?
        {
            return Err("awaiting-user worker cannot prepare an official completion commit".into());
        }
        Ok(resolution)
    }
}
