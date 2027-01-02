use std::path::Path;

use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityPort, PlanningAuthorityRuntimeProjectionSnapshot,
};
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningWorkPermitDecision, PlanningWorkPermitStage,
};
use crate::diagnostics::event_log;
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeDispatchBlockReason,
    ParallelModePoolSlotCleanupDecision, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
    stable_short_hash,
};
use chrono::{DateTime, TimeDelta, Utc};
use std::ffi::OsString;

use super::super::git_sequence::{GitCommandStep, GitCommandStepReport, run_git_sequence};
use super::super::readiness::{command_succeeds_with_runtime, run_command_with_runtime};
use super::super::session_detail::record_official_completion_failed_session_detail;
use super::super::{
    branch_exists, current_timestamp, record_cleaned_session_detail,
    record_failed_start_dispatch_block, record_failed_start_session_detail,
};
use super::{
    AKRA_AGENT_BRANCH_PREFIX, DEFAULT_POOL_SIZE, GitWorktreeRecord, PoolMutationLock,
    SlotGitStatus, current_branch_name, derive_default_pool_root, git_command_directory,
    git_worktree_destination, inspect_slot_git_status_with_runtime, load_worktree_records,
    orphaned_slot_lease_mirror_matches_identity_or_missing,
    remove_orphaned_slot_lease_mirror_if_matches, remove_slot_lease, slot_id,
    slot_lease_mirror_matches_or_missing, worktree_paths_match_with_runtime,
};

const STALE_LEASED_SLOT_RELEASE_AFTER_SECS: i64 = 120;

pub enum PoolSlotCleanupLeaseAuthority<'a> {
    CleanupPending(&'a ParallelModeSlotLeaseSnapshot),
    UnstartedWorkOrder(&'a ParallelModeSlotLeaseSnapshot),
    /// 맡긴 일의 커밋이 원격의 PR 에 있다. 아직 합쳐지지 않았으므로 로컬 브랜치를 남긴다.
    DeliveredPullRequest(&'a ParallelModeSlotLeaseSnapshot),
    NoLease,
    StaleStartup {
        lease: &'a ParallelModeSlotLeaseSnapshot,
        dispatch_blocked_at: &'a str,
    },
}

impl PoolSlotCleanupLeaseAuthority<'_> {
    fn explicit_unstarted_lease(&self) -> Option<&ParallelModeSlotLeaseSnapshot> {
        match self {
            Self::UnstartedWorkOrder(lease) | Self::StaleStartup { lease, .. }
                if lease.start_commit_sha.is_some() =>
            {
                Some(lease)
            }
            _ => None,
        }
    }

    fn expected_lease(&self) -> Option<&ParallelModeSlotLeaseSnapshot> {
        match self {
            Self::CleanupPending(lease)
            | Self::UnstartedWorkOrder(lease)
            | Self::DeliveredPullRequest(lease)
            | Self::StaleStartup { lease, .. } => Some(lease),
            Self::NoLease => None,
        }
    }

    fn allows_projection(
        &self,
        projection: &crate::application::port::outbound::planning_authority_port::PlanningAuthorityRuntimeProjectionSnapshot,
        slot_id: &str,
    ) -> bool {
        let expected = self.expected_lease();
        if projection.slot_leases.get(slot_id) != expected {
            return false;
        }
        match self {
            Self::CleanupPending(lease) => {
                lease.state == ParallelModeSlotLeaseState::CleanupPending
            }
            Self::UnstartedWorkOrder(lease) => lease.state == ParallelModeSlotLeaseState::Leased,
            Self::DeliveredPullRequest(lease) => lease.state == ParallelModeSlotLeaseState::Running,
            Self::NoLease => true,
            Self::StaleStartup {
                lease,
                dispatch_blocked_at,
            } => {
                lease.state == ParallelModeSlotLeaseState::Leased
                    && projection.task_dispatch_blocks.iter().any(|block| {
                        block.task_id == lease.task_id
                            && block.blocked_at == *dispatch_blocked_at
                            && block.reason
                                == ParallelModeDispatchBlockReason::StartupFailedUntilTaskChanges
                    })
            }
        }
    }
}

pub struct PoolSlotCleanupIdentity<'a> {
    pub repo_root: &'a str,
    canonical_repo_root: &'a Path,
    pool_root: &'a Path,
    pub slot_id: &'a str,
    slot_path: &'a Path,
    branch_name: &'a str,
}

impl<'a> PoolSlotCleanupIdentity<'a> {
    pub fn new(
        repo_root: &'a str,
        canonical_repo_root: &'a Path,
        pool_root: &'a Path,
        slot_id: &'a str,
        slot_path: &'a Path,
        branch_name: &'a str,
    ) -> Self {
        Self {
            repo_root,
            canonical_repo_root,
            pool_root,
            slot_id,
            slot_path,
            branch_name,
        }
    }

    pub fn validate(&self, runtime: &dyn ParallelModeRuntimePort) -> Result<(), String> {
        self.validate_worktree_registration(runtime, true)
    }

    fn validate_detached(&self, runtime: &dyn ParallelModeRuntimePort) -> Result<(), String> {
        self.validate_worktree_registration(runtime, false)
    }

    fn validate_worktree_registration(
        &self,
        runtime: &dyn ParallelModeRuntimePort,
        branch_must_be_checked_out: bool,
    ) -> Result<(), String> {
        if !(1..=DEFAULT_POOL_SIZE).any(|number| slot_id(number) == self.slot_id) {
            return Err(format!("invalid pool slot id `{}`", self.slot_id));
        }
        let expected_prefix = format!("{AKRA_AGENT_BRANCH_PREFIX}/{}/", self.slot_id);
        if !self.branch_name.starts_with(&expected_prefix) {
            return Err(format!(
                "branch `{}` is not owned by pool slot `{}`",
                self.branch_name, self.slot_id
            ));
        }

        let expected_pool_root = derive_default_pool_root(self.canonical_repo_root);
        if self.pool_root != expected_pool_root {
            return Err(format!(
                "pool root `{}` is not the generated root `{}` for this repository",
                self.pool_root.display(),
                expected_pool_root.display()
            ));
        }
        let expected_slot_path = expected_pool_root.join(self.slot_id);
        if self.slot_path != expected_slot_path {
            return Err(format!(
                "slot `{}` path `{}` is not the generated pool path `{}`",
                self.slot_id,
                self.slot_path.display(),
                expected_slot_path.display()
            ));
        }
        let managed_sibling_root = expected_pool_root
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| "generated pool root has no managed sibling root".to_string())?;
        let managed_hash_root = expected_pool_root
            .parent()
            .ok_or_else(|| "generated pool root has no managed hash root".to_string())?;
        for managed_path in [
            managed_sibling_root,
            managed_hash_root,
            expected_pool_root.as_path(),
            expected_slot_path.as_path(),
        ] {
            let is_link = runtime.path_is_symlink(managed_path).map_err(|error| {
                format!(
                    "managed pool path `{}` could not be inspected: {error}",
                    managed_path.display()
                )
            })?;
            if is_link {
                return Err(format!(
                    "managed pool path `{}` must not be a symlink or reparse point",
                    managed_path.display()
                ));
            }
        }
        let canonical_expected =
            runtime
                .canonicalize_path(&expected_slot_path)
                .map_err(|error| {
                    format!(
                        "generated pool path `{}` could not be canonicalized: {error}",
                        expected_slot_path.display()
                    )
                })?;
        let canonical_slot = runtime.canonicalize_path(self.slot_path).map_err(|error| {
            format!(
                "slot cleanup path `{}` could not be canonicalized: {error}",
                self.slot_path.display()
            )
        })?;
        if canonical_slot != canonical_expected {
            return Err(format!(
                "slot `{}` cleanup path does not resolve to its generated pool path",
                self.slot_id
            ));
        }

        let worktree_records =
            super::inventory::load(runtime, self.repo_root).map_err(|error| {
                format!("git worktree inventory could not be loaded for cleanup: {error}")
            })?;
        let registered = worktree_records.iter().any(|record| {
            runtime.canonicalize_path(&record.path).ok().as_ref() == Some(&canonical_slot)
                && if branch_must_be_checked_out {
                    record.branch_name.as_deref() == Some(self.branch_name) && !record.detached
                } else {
                    record.detached
                }
        });
        if !registered {
            return Err(format!(
                "slot `{}` is not a registered agent worktree on branch `{}`",
                self.slot_id, self.branch_name
            ));
        }
        Ok(())
    }
}

pub(super) struct ReconciledPoolCleanupContext<'a> {
    repo_root: &'a str,
    canonical_repo_root: &'a Path,
    pool_root: &'a Path,
    worktree_records: &'a [GitWorktreeRecord],
    slot_leases: &'a std::collections::BTreeMap<String, ParallelModeSlotLeaseSnapshot>,
    integration_target_oid: &'a str,
}

impl<'a> ReconciledPoolCleanupContext<'a> {
    pub(super) fn new(
        repo_root: &'a str,
        canonical_repo_root: &'a Path,
        pool_root: &'a Path,
        worktree_records: &'a [GitWorktreeRecord],
        slot_leases: &'a std::collections::BTreeMap<String, ParallelModeSlotLeaseSnapshot>,
        integration_target_oid: &'a str,
    ) -> Self {
        Self {
            repo_root,
            canonical_repo_root,
            pool_root,
            worktree_records,
            slot_leases,
            integration_target_oid,
        }
    }
}

pub(super) fn recover_interrupted_completion_slots(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    context: &ReconciledPoolCleanupContext<'_>,
    projection: &PlanningAuthorityRuntimeProjectionSnapshot,
    mutation_lock: &PoolMutationLock,
) -> usize {
    let mut recovered = 0;
    for slot in 1..=DEFAULT_POOL_SIZE {
        let slot_id = slot_id(slot);
        let Some(lease) = context.slot_leases.get(&slot_id) else {
            continue;
        };
        let session_key = lease.session_key();
        // An epoch-closed failure is written only after the worker's confirmed terminal receipt. A
        // running session qualifies only when its owner process and its children are proven gone.
        // A waiting session qualifies only when its work was cancelled: its turn has ended and no answer
        // can come. Other failed or running sessions may still have a writer or need their original path.
        let detail = projection.session_details.iter().find(|detail| {
            detail.session_key == session_key
                && detail.task_id == lease.task_id
                && detail.slot_id == lease.slot_id
                && detail.agent_id == lease.agent_id
                && detail.branch_name == lease.branch_name
                && detail.worktree_path == lease.worktree_path
                && detail.lease_started_at == lease.leased_at
        });
        let interrupted = detail
            .is_some_and(ParallelModeAgentSessionDetailSnapshot::official_completion_interrupted);
        let cancelled = detail.is_some_and(|detail| {
            waits_for_cancelled_work(planning_authority, context.repo_root, detail)
        });
        if lease.slot_id != slot_id
            || lease.state != ParallelModeSlotLeaseState::Running
            || !lease
                .branch_name
                .starts_with(&format!("{AKRA_AGENT_BRANCH_PREFIX}/{slot_id}/"))
            || projection.invalid_slot_leases.contains(&slot_id)
            || !(interrupted
                || cancelled
                || detail.is_some_and(|detail| running_turn_lost_its_owner(runtime, lease, detail)))
            || projection.distributor_queue_records.iter().any(|record| {
                record.session_key == session_key
                    || (record.task_id == lease.task_id && record.queue_state.is_active())
            })
            || !planning_authority
                .work_order_cleanup_allowed_for_task(context.repo_root, &lease.task_id)
                .unwrap_or(false)
            || planning_authority
                .worker_task_requires_preservation(context.repo_root, &lease.task_id)
                .unwrap_or(true)
        {
            continue;
        }

        let recorded = if interrupted {
            Ok(())
        } else {
            record_official_completion_failed_session_detail(
                planning_authority,
                runtime,
                context.repo_root,
                context.pool_root,
                lease,
                if cancelled {
                    ParallelModeAgentSessionDetailSnapshot::WORK_CANCELLED_WHILE_WAITING
                } else {
                    ParallelModeAgentSessionDetailSnapshot::OWNER_EXITED_DURING_TURN
                },
            )
            .map(|_| ())
        };
        match recorded
            .and_then(|()| archive_interrupted_slot(runtime, context, lease, mutation_lock))
        {
            Ok(archive) => {
                if remove_slot_lease(
                    planning_authority,
                    runtime,
                    context.repo_root,
                    context.pool_root,
                    lease,
                ) {
                    recovered += 1;
                    event_log::emit_lazy(
                        "parallel_interrupted_completion_slot_recovered",
                        || serde_json::json!({"slot_id": slot_id, "task_id": lease.task_id, "archive": archive}),
                    );
                }
            }
            Err(detail) => {
                event_log::emit_lazy(
                    "parallel_interrupted_completion_slot_preserved",
                    || serde_json::json!({"slot_id": slot_id, "task_id": lease.task_id, "detail": detail}),
                );
            }
        }
    }
    recovered
}

fn waits_for_cancelled_work(
    planning_authority: &dyn PlanningAuthorityPort,
    repo_root: &str,
    detail: &ParallelModeAgentSessionDetailSnapshot,
) -> bool {
    detail.completion_state_label == "awaiting_user"
        && planning_authority
            .work_order_control_for_task(repo_root, &detail.task_id)
            .is_ok_and(|control| control.is_some_and(|control| control.cancelled))
}

fn running_turn_lost_its_owner(
    runtime: &dyn ParallelModeRuntimePort,
    lease: &ParallelModeSlotLeaseSnapshot,
    detail: &ParallelModeAgentSessionDetailSnapshot,
) -> bool {
    detail.state_label == "running"
        && detail.completion_state_label == "in_progress"
        && lease.owner_process.as_ref().is_some_and(|owner| {
            runtime.process_owner_and_children_have_exited(owner.process_id, &owner.start_identity)
        })
}

fn archive_interrupted_slot(
    runtime: &dyn ParallelModeRuntimePort,
    context: &ReconciledPoolCleanupContext<'_>,
    lease: &ParallelModeSlotLeaseSnapshot,
    mutation_lock: &PoolMutationLock,
) -> Result<std::path::PathBuf, String> {
    mutation_lock.verify_pool_root(context.pool_root)?;
    if !slot_lease_mirror_matches_or_missing(runtime, context.pool_root, lease) {
        return Err("the interrupted slot lease mirror has changed".into());
    }
    let slot_path = context.pool_root.join(&lease.slot_id);
    // The stable name allows a retry after Git moved the worktree but before SQLite removed the lease.
    let key = stable_short_hash(&lease.session_key());
    let archive = context
        .pool_root
        .join(format!(".interrupted-{}-{key}", lease.slot_id));
    let git_repo = git_command_directory(context.canonical_repo_root)?;
    runtime.ensure_git_execution_safe(Path::new(&git_repo))?;
    let archived_worktree = |records: &[GitWorktreeRecord]| {
        records.iter().any(|record| {
            record.branch_name.as_deref() == Some(lease.branch_name.as_str())
                && worktree_paths_match_with_runtime(runtime, &record.path, &archive)
        }) && current_branch_name(runtime, &archive).as_deref() == Some(lease.branch_name.as_str())
    };
    if runtime
        .path_exists_checked(&archive)
        .map_err(|error| error.to_string())?
    {
        return if !runtime
            .path_exists_checked(&slot_path)
            .map_err(|error| error.to_string())?
            && archived_worktree(context.worktree_records)
        {
            Ok(archive)
        } else {
            Err("interrupted slot archive path is already occupied".into())
        };
    }
    if !worktree_paths_match_with_runtime(runtime, &slot_path, Path::new(&lease.worktree_path))
        || !context.worktree_records.iter().any(|record| {
            record.branch_name.as_deref() == Some(lease.branch_name.as_str())
                && worktree_paths_match_with_runtime(runtime, &record.path, &slot_path)
        })
        || current_branch_name(runtime, &slot_path).as_deref() != Some(lease.branch_name.as_str())
    {
        return Err("the interrupted worktree does not match its lease".into());
    }
    runtime.ensure_git_execution_safe(&slot_path)?;
    let from = git_worktree_destination(context.canonical_repo_root, &slot_path)?;
    let to = git_worktree_destination(context.canonical_repo_root, &archive)?;
    let from = from
        .to_str()
        .ok_or("the interrupted worktree path is not valid Unicode")?;
    let to = to
        .to_str()
        .ok_or("the interrupted archive path is not valid Unicode")?;
    mutation_lock.verify_pool_root(context.pool_root)?;
    // Preserve the registered branch and its entire working tree, including the index and ignored files.
    let moved = run_git_sequence(
        runtime,
        "preserve interrupted slot worktree",
        vec![GitCommandStep::new(
            "move interrupted worktree",
            ["-C", git_repo.as_str(), "worktree", "move", "--", from, to],
        )],
    );
    if let Some(detail) = moved.failure_summary() {
        return Err(detail);
    }
    if runtime
        .path_exists_checked(&slot_path)
        .map_err(|error| error.to_string())?
        || !load_worktree_records(runtime, &git_repo)
            .is_some_and(|records| archived_worktree(&records))
    {
        return Err("the archived worktree could not be verified".into());
    }
    Ok(archive)
}

/*
reusable slot cleanup은 reconcile 과정에서 "이제 pool baseline으로 되돌려도 되는" slot을
찾아 자동으로 정리하는 후처리 경로다. 대상은 slot 번호별 worktree inventory를 기준으로
찾고, agent branch prefix, lease state, worktree clean 여부, branch가 baseline에
통합되었다는 증거를 모두 만족해야 한다.

이 함수가 보수적인 이유는 slot worktree가 사용자의 미완성 변경이나 아직 통합되지 않은
agent branch를 품을 수 있기 때문이다. lease가 Leased/Running이면 건드리지 않고, 통합
증거가 없으면 cleanup하지 않으며, 실제 cleanup도 `cleanup_slot`의 단계별 성공 여부를 보고
count를 올린다.
*/
pub(super) fn cleanup_reusable_slots(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    context: &ReconciledPoolCleanupContext<'_>,
    mutation_lock: &PoolMutationLock,
) -> usize {
    let mut cleaned_slots = 0;

    for slot_number in 1..=DEFAULT_POOL_SIZE {
        let slot_id = slot_id(slot_number);
        let slot_path = context.pool_root.join(&slot_id);
        let Some(worktree_record) = context
            .worktree_records
            .iter()
            .find(|record| worktree_paths_match_with_runtime(runtime, &record.path, &slot_path))
        else {
            // git worktree inventory에 없으면 cleanup보다 provisioning/inspection 경로가 먼저 다룬다.
            continue;
        };
        let Some(branch_name) = worktree_record.branch_name.as_deref() else {
            // detached slot은 agent branch가 아니므로 reusable baseline reset 경로의 책임이다.
            continue;
        };
        let expected_agent_prefix = format!("{AKRA_AGENT_BRANCH_PREFIX}/{slot_id}/");
        if !branch_name.starts_with(&expected_agent_prefix) {
            // 다른 slot의 agent branch나 사용자 branch를 현재 slot cleanup이 지우지 않게 prefix를 엄격히 맞춘다.
            continue;
        }
        let slot_lease = context.slot_leases.get(&slot_id);
        let lease_state = slot_lease.map(|lease| lease.state);
        // lease가 없을 때만 worktree cleanliness가 cleanup 근거가 된다. lease가 있으면 lease state가 우선이다.
        let worktree_clean = lease_state.is_none()
            && inspect_slot_git_status_with_runtime(runtime, &slot_path)
                .is_ok_and(SlotGitStatus::is_clean_baseline);
        // branch integration은 active lease가 아닌 경우에만 확인하며, cleanup pending은 명시적 승인 신호다.
        let branch_integrated = !matches!(
            lease_state,
            Some(ParallelModeSlotLeaseState::Leased | ParallelModeSlotLeaseState::Running)
        ) && (matches!(
            lease_state,
            Some(ParallelModeSlotLeaseState::CleanupPending)
        ) || worktree_clean)
            && branch_patch_is_integrated(
                runtime,
                context.repo_root,
                branch_name,
                context.integration_target_oid,
            );
        // domain decision object가 lease/git/integration 조합의 최종 cleanup 가능 여부를 단일 규칙으로 판정한다.
        let cleanup_ready = ParallelModePoolSlotCleanupDecision::new(
            lease_state,
            worktree_clean,
            branch_integrated,
        )
        .is_cleanup_ready();
        if !cleanup_ready {
            continue;
        }
        let authority = slot_lease.map_or(
            PoolSlotCleanupLeaseAuthority::NoLease,
            PoolSlotCleanupLeaseAuthority::CleanupPending,
        );
        if cleanup_slot_to_ref_locked(
            planning_authority,
            runtime,
            &PoolSlotCleanupIdentity::new(
                context.repo_root,
                context.canonical_repo_root,
                context.pool_root,
                &slot_id,
                &slot_path,
                branch_name,
            ),
            context.integration_target_oid,
            authority,
            mutation_lock,
        )
        .is_ok()
        {
            cleaned_slots += 1;
        }
    }

    cleaned_slots
}

pub(super) fn cleanup_stale_leased_startup_slots(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    context: &ReconciledPoolCleanupContext<'_>,
    session_details: &[ParallelModeAgentSessionDetailSnapshot],
    mutation_lock: &PoolMutationLock,
) -> usize {
    let mut cleaned_slots = 0;

    for lease in context.slot_leases.values() {
        if !stale_leased_startup_slot_can_be_released(runtime, lease, session_details) {
            continue;
        }
        // Takeover owns even an exited startup lease. Do not invent a startup failure for it.
        if !planning_authority
            .work_order_cleanup_allowed_for_task(context.repo_root, &lease.task_id)
            .unwrap_or(false)
        {
            continue;
        }
        let control_stopped = match planning_authority
            .work_order_control_for_task(context.repo_root, &lease.task_id)
        {
            Ok(None) => false,
            Ok(Some(_)) => match planning_authority.check_work_order_permit_for_task(
                context.repo_root,
                &lease.task_id,
                PlanningWorkPermitStage::Dispatch,
                lease
                    .delivery_target
                    .as_ref()
                    .map(|target| target.integration_base_commit_sha.as_str()),
            ) {
                Ok(PlanningWorkPermitDecision::Denied(_)) => true,
                Ok(PlanningWorkPermitDecision::Granted { .. }) => false,
                Ok(
                    PlanningWorkPermitDecision::Legacy | PlanningWorkPermitDecision::GrantedAuto,
                )
                | Err(_) => continue,
            },
            Err(_) => continue,
        };
        let slot_path = context.pool_root.join(&lease.slot_id);
        let Some(worktree_record) = context
            .worktree_records
            .iter()
            .find(|record| worktree_paths_match_with_runtime(runtime, &record.path, &slot_path))
        else {
            continue;
        };
        if worktree_record.branch_name.as_deref() != Some(lease.branch_name.as_str()) {
            continue;
        }
        let Ok(slot_status) = inspect_slot_git_status_with_runtime(runtime, &slot_path) else {
            continue;
        };
        if !slot_status.is_clean_baseline() {
            continue;
        }
        let failed_at = if control_stopped {
            None
        } else {
            let failed_at = current_timestamp();
            if record_failed_start_dispatch_block(
                planning_authority,
                context.repo_root,
                lease,
                &failed_at,
            )
            .is_err()
            {
                continue;
            }
            Some(failed_at)
        };
        let authority = match failed_at.as_deref() {
            Some(dispatch_blocked_at) => PoolSlotCleanupLeaseAuthority::StaleStartup {
                lease,
                dispatch_blocked_at,
            },
            None => PoolSlotCleanupLeaseAuthority::UnstartedWorkOrder(lease),
        };
        if cleanup_slot_to_ref_locked(
            planning_authority,
            runtime,
            &PoolSlotCleanupIdentity::new(
                context.repo_root,
                context.canonical_repo_root,
                context.pool_root,
                &lease.slot_id,
                &slot_path,
                &lease.branch_name,
            ),
            context.integration_target_oid,
            authority,
            mutation_lock,
        )
        .is_ok()
        {
            if let Some(failed_at) = failed_at {
                let _ = record_failed_start_session_detail(
                    planning_authority,
                    runtime,
                    context.repo_root,
                    context.pool_root,
                    lease,
                    &failed_at,
                );
            }
            cleaned_slots += 1;
        }
    }

    cleaned_slots
}

/*
clean baseline split-brain cleanup handles the state where the source-of-truth
lease still says Leased/Running/CleanupPending, but git has already returned
the slot worktree to the pool baseline. This can happen if cleanup deletes or
detaches the branch and then fails before removing the authority lease, or if a
late worker event observes a recycled worktree. A clean baseline with a missing
active agent branch has no remaining worktree result to preserve, and a
CleanupPending branch that is already integrated is safe to close. Other active
branch drift is intentionally left blocked for operator recovery.
*/
pub(super) fn cleanup_clean_baseline_split_brain_leases(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    context: &ReconciledPoolCleanupContext<'_>,
    mutation_lock: &PoolMutationLock,
) -> usize {
    let mut cleaned_slots = 0;

    for lease in context.slot_leases.values() {
        if lease.state != ParallelModeSlotLeaseState::CleanupPending
            || !planning_authority
                .work_order_cleanup_allowed_for_task(context.repo_root, &lease.task_id)
                .unwrap_or(false)
        {
            continue;
        }
        let slot_path = context.pool_root.join(&lease.slot_id);
        let Some(worktree_record) = context
            .worktree_records
            .iter()
            .find(|record| worktree_paths_match_with_runtime(runtime, &record.path, &slot_path))
        else {
            continue;
        };
        if !worktree_is_clean_reusable_baseline(
            runtime,
            worktree_record,
            context.integration_target_oid,
            &slot_path,
        ) {
            continue;
        }
        let branch_still_exists = branch_exists(runtime, context.repo_root, &lease.branch_name);
        if branch_still_exists {
            let identity = PoolSlotCleanupIdentity::new(
                context.repo_root,
                context.canonical_repo_root,
                context.pool_root,
                &lease.slot_id,
                &slot_path,
                &lease.branch_name,
            );
            let Some(source_oid) =
                resolve_commit_oid(runtime, context.repo_root, &lease.branch_name)
            else {
                continue;
            };
            if identity.validate_detached(runtime).is_err()
                || !branch_patch_is_integrated(
                    runtime,
                    context.repo_root,
                    &source_oid,
                    context.integration_target_oid,
                )
                || !projection_still_allows_cleanup(
                    planning_authority,
                    &identity,
                    &PoolSlotCleanupLeaseAuthority::CleanupPending(lease),
                )
                || !delete_cleaned_slot_branch_if_unchanged(
                    runtime,
                    context.repo_root,
                    &lease.branch_name,
                    &source_oid,
                )
                || resolve_workspace_commit_oid(runtime, &slot_path).as_deref()
                    != Some(context.integration_target_oid)
                || !inspect_slot_git_status_with_runtime(runtime, &slot_path)
                    .is_ok_and(SlotGitStatus::is_clean_baseline)
            {
                continue;
            }
        }
        if mutation_lock.verify_pool_root(context.pool_root).is_err()
            || !planning_authority
                .work_order_cleanup_allowed_for_task(context.repo_root, &lease.task_id)
                .unwrap_or(false)
            || !remove_slot_lease(
                planning_authority,
                runtime,
                context.repo_root,
                context.pool_root,
                lease,
            )
        {
            continue;
        }
        let _ = record_cleaned_session_detail(
            planning_authority,
            runtime,
            context.repo_root,
            context.pool_root,
            lease,
        );
        cleaned_slots += 1;
    }

    cleaned_slots
}

fn worktree_is_clean_reusable_baseline(
    runtime: &dyn ParallelModeRuntimePort,
    worktree_record: &GitWorktreeRecord,
    baseline_head: &str,
    slot_path: &Path,
) -> bool {
    inspect_slot_git_status_with_runtime(runtime, slot_path)
        .is_ok_and(SlotGitStatus::is_clean_baseline)
        && worktree_record.head_sha == baseline_head
}

fn stale_leased_startup_slot_can_be_released(
    runtime: &dyn ParallelModeRuntimePort,
    lease: &ParallelModeSlotLeaseSnapshot,
    session_details: &[ParallelModeAgentSessionDetailSnapshot],
) -> bool {
    if lease.state != ParallelModeSlotLeaseState::Leased {
        return false;
    }
    // A recorded owner decides alone: wall-clock age cannot prove a starting worker is gone,
    // and a crash after ThreadPrepared must not pin the slot forever.
    if let Some(owner) = &lease.owner_process {
        return !runtime.process_owner_is_alive(owner.process_id, &owner.start_identity);
    }
    if !leased_at_is_stale(&lease.leased_at) {
        return false;
    }

    let Some(detail) = session_details
        .iter()
        .find(|detail| detail.session_key == lease.session_key())
    else {
        return false;
    };

    detail.thread_id.is_none()
        && detail.state_label == "assigned"
        && detail.completion_state_label == "in_progress"
}

fn leased_at_is_stale(leased_at: &str) -> bool {
    let Ok(timestamp) = DateTime::parse_from_rfc3339(leased_at) else {
        return false;
    };
    Utc::now().signed_duration_since(timestamp.with_timezone(&Utc))
        >= TimeDelta::seconds(STALE_LEASED_SLOT_RELEASE_AFTER_SECS)
}

/*
cleanup readiness의 핵심 git 질문은 "agent branch의 변경이 pool baseline에 이미
포함되었는가"다. `merge-base --is-ancestor`는 branch tip이 base branch의 조상인지
확인하므로, true이면 branch를 지워도 baseline이 그 변경을 잃지 않는다는 뜻이다.
*/
pub(in crate::application::service::parallel_mode) fn branch_is_integrated_into(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
    branch_name: &str,
    base_branch: &str,
) -> bool {
    command_succeeds_with_runtime(
        runtime,
        "git",
        [
            "-C",
            repo_root,
            "merge-base",
            "--is-ancestor",
            branch_name,
            base_branch,
        ],
    )
}

pub(in crate::application::service::parallel_mode) fn cleanup_slot_to_ref_locked(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    identity: &PoolSlotCleanupIdentity<'_>,
    baseline_ref: &str,
    authority: PoolSlotCleanupLeaseAuthority<'_>,
    mutation_lock: &PoolMutationLock,
) -> Result<(), String> {
    cleanup_slot_to_ref_with_hooks_locked(
        planning_authority,
        runtime,
        identity,
        baseline_ref,
        authority,
        mutation_lock,
        (|| {}, || {}),
    )
}

pub fn cleanup_slot_to_ref_with_hooks_locked<BeforeDetach, AfterDetach>(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    identity: &PoolSlotCleanupIdentity<'_>,
    baseline_ref: &str,
    authority: PoolSlotCleanupLeaseAuthority<'_>,
    mutation_lock: &PoolMutationLock,
    hooks: (BeforeDetach, AfterDetach),
) -> Result<(), String>
where
    BeforeDetach: FnOnce(),
    AfterDetach: FnOnce(),
{
    let (before_detach, after_detach) = hooks;
    if mutation_lock.verify_pool_root(identity.pool_root).is_err()
        || identity.validate(runtime).is_err()
    {
        return Err("the slot no longer matches its cleanup identity".into());
    }
    if runtime
        .ensure_git_execution_safe(identity.slot_path)
        .is_err()
    {
        return Err("the slot Git configuration is not safe for execution".into());
    }
    if !mirror_still_allows_cleanup(runtime, identity, &authority) {
        return Err("the slot lease mirror has changed".into());
    }
    let Some(source_oid) = resolve_commit_oid(runtime, identity.repo_root, identity.branch_name)
    else {
        return Err("the slot branch could not be resolved".into());
    };
    let Some(baseline_oid) = resolve_commit_oid(runtime, identity.repo_root, baseline_ref) else {
        return Err("the integration target commit could not be resolved".into());
    };
    let Ok(initial_status) = inspect_slot_git_status_with_runtime(runtime, identity.slot_path)
    else {
        return Err("the slot Git status is not available".into());
    };
    // Unstarted explicit leases own only a fresh branch at a remote-proven SHA.
    // Never purge even ignored output or discard a further commit in this path.
    let explicit_unstarted = authority.explicit_unstarted_lease();
    let keeps_branch = matches!(
        authority,
        PoolSlotCleanupLeaseAuthority::DeliveredPullRequest(_)
    );
    let discardable = match explicit_unstarted {
        Some(lease) => {
            lease.state == ParallelModeSlotLeaseState::Leased
                && lease.running_started_at.is_none()
                && lease.lease_generation.is_some()
                && lease.start_commit_sha.as_deref() == Some(source_oid.as_str())
                && initial_status.is_clean_baseline()
        }
        None => {
            keeps_branch
                || branch_patch_is_integrated(
                    runtime,
                    identity.repo_root,
                    &source_oid,
                    &baseline_oid,
                )
        }
    };
    if !initial_status.is_clean_for_frozen_delivery()
        || current_branch_name(runtime, identity.slot_path).as_deref() != Some(identity.branch_name)
        || resolve_workspace_commit_oid(runtime, identity.slot_path).as_deref()
            != Some(source_oid.as_str())
        || !discardable
    {
        return Err("the slot is not at its clean, integrated source commit".into());
    }
    if !projection_still_allows_cleanup(planning_authority, identity, &authority) {
        return Err("the slot lease no longer allows cleanup".into());
    }

    let ignored_purge_requires_lease = initial_status.has_ignored_output();
    if ignored_purge_requires_lease
        && !projection_has_matching_delivery_lease(planning_authority, identity, &authority)
    {
        return Err("ignored output needs a matching delivery lease".into());
    }
    if explicit_unstarted.is_none() {
        clean_ignored_worker_output(runtime, identity.slot_path)?;
    }
    if !inspect_slot_git_status_with_runtime(runtime, identity.slot_path)
        .is_ok_and(SlotGitStatus::is_clean_baseline)
        || current_branch_name(runtime, identity.slot_path).as_deref() != Some(identity.branch_name)
        || resolve_workspace_commit_oid(runtime, identity.slot_path).as_deref()
            != Some(source_oid.as_str())
        || resolve_commit_oid(runtime, identity.repo_root, identity.branch_name).as_deref()
            != Some(source_oid.as_str())
        || !projection_still_allows_cleanup(planning_authority, identity, &authority)
        || !mirror_still_allows_cleanup(runtime, identity, &authority)
        || (ignored_purge_requires_lease
            && !projection_has_matching_delivery_lease(planning_authority, identity, &authority))
    {
        return Err(
            "the slot changed, or ignored output is left, after the ignored output purge".into(),
        );
    }

    before_detach();
    if !inspect_slot_git_status_with_runtime(runtime, identity.slot_path)
        .is_ok_and(SlotGitStatus::is_clean_baseline)
        || current_branch_name(runtime, identity.slot_path).as_deref() != Some(identity.branch_name)
        || resolve_workspace_commit_oid(runtime, identity.slot_path).as_deref()
            != Some(source_oid.as_str())
        || resolve_commit_oid(runtime, identity.repo_root, identity.branch_name).as_deref()
            != Some(source_oid.as_str())
        || !projection_still_allows_cleanup(planning_authority, identity, &authority)
        || !mirror_still_allows_cleanup(runtime, identity, &authority)
        || (ignored_purge_requires_lease
            && !projection_has_matching_delivery_lease(planning_authority, identity, &authority))
    {
        return Err("the slot changed before its checkout was detached".into());
    }

    // The source tree is now clean and still CAS-bound. A concurrent late writer after
    // the ignored-output purge makes the following checks fail and remains inspectable.
    if mutation_lock.verify_pool_root(identity.pool_root).is_err()
        || runtime
            .ensure_git_execution_safe(identity.slot_path)
            .is_err()
    {
        return Err("the slot lost its pool lock or its safe Git configuration".into());
    }
    let slot_path = identity.slot_path.display().to_string();
    if !command_succeeds_with_runtime(
        runtime,
        "git",
        [
            "-C",
            slot_path.as_str(),
            "checkout",
            "--detach",
            baseline_oid.as_str(),
        ],
    ) {
        return Err("the slot could not be detached at the integration target".into());
    }
    after_detach();
    if current_branch_name(runtime, identity.slot_path).as_deref() != Some("HEAD")
        || resolve_workspace_commit_oid(runtime, identity.slot_path).as_deref()
            != Some(baseline_oid.as_str())
        || !inspect_slot_git_status_with_runtime(runtime, identity.slot_path)
            .is_ok_and(SlotGitStatus::is_clean_baseline)
        || resolve_commit_oid(runtime, identity.repo_root, identity.branch_name).as_deref()
            != Some(source_oid.as_str())
        || !projection_still_allows_cleanup(planning_authority, identity, &authority)
        || !mirror_still_allows_cleanup(runtime, identity, &authority)
    {
        return Err("the slot changed after its checkout was detached".into());
    }
    if !keeps_branch
        && !delete_cleaned_slot_branch_if_unchanged(
            runtime,
            identity.repo_root,
            identity.branch_name,
            &source_oid,
        )
    {
        return Err("the slot branch could not be deleted".into());
    }
    if current_branch_name(runtime, identity.slot_path).as_deref() != Some("HEAD")
        || resolve_workspace_commit_oid(runtime, identity.slot_path).as_deref()
            != Some(baseline_oid.as_str())
        || !inspect_slot_git_status_with_runtime(runtime, identity.slot_path)
            .is_ok_and(SlotGitStatus::is_clean_baseline)
    {
        return Err(
            "the slot is not at a clean integration target after its branch was deleted".into(),
        );
    }
    if let Some(expected_lease) = authority.expected_lease() {
        if !remove_slot_lease(
            planning_authority,
            runtime,
            identity.repo_root,
            identity.pool_root,
            expected_lease,
        ) {
            return Err("the slot lease could not be removed".into());
        }
    } else {
        if !projection_still_allows_cleanup(planning_authority, identity, &authority)
            || !remove_orphaned_slot_lease_mirror_if_matches(
                runtime,
                identity.pool_root,
                identity.slot_id,
                identity.branch_name,
                identity.slot_path,
            )
        {
            return Err("the orphaned slot lease mirror could not be removed".into());
        }
    }

    // 마지막 git status 재검증은 metadata 제거 성공과 실제 worktree 재사용 가능 상태를 함께 확인한다.
    if !inspect_slot_git_status_with_runtime(runtime, identity.slot_path)
        .is_ok_and(SlotGitStatus::is_clean_baseline)
    {
        return Err("the slot is not clean after its lease was removed".into());
    }
    Ok(())
}

fn resolve_commit_oid(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
    reference: &str,
) -> Option<String> {
    run_command_with_runtime(
        runtime,
        "git",
        [
            "-C",
            repo_root,
            "rev-parse",
            &format!("{reference}^{{commit}}"),
        ],
        None,
    )
}

fn resolve_workspace_commit_oid(
    runtime: &dyn ParallelModeRuntimePort,
    slot_path: &Path,
) -> Option<String> {
    let slot_path = slot_path.display().to_string();
    resolve_commit_oid(runtime, &slot_path, "HEAD")
}

fn projection_still_allows_cleanup(
    planning_authority: &dyn PlanningAuthorityPort,
    identity: &PoolSlotCleanupIdentity<'_>,
    authority: &PoolSlotCleanupLeaseAuthority<'_>,
) -> bool {
    let Ok(projection) = planning_authority.load_runtime_projections(identity.repo_root) else {
        return false;
    };
    !planning_authority
        .worker_worktree_requires_preservation(
            identity.repo_root,
            &identity.slot_path.display().to_string(),
        )
        .unwrap_or(true)
        && authority.allows_projection(&projection, identity.slot_id)
        && authority.expected_lease().is_none_or(|lease| {
            planning_authority
                .work_order_cleanup_allowed_for_task(identity.repo_root, &lease.task_id)
                .unwrap_or(false)
        })
        && authority.expected_lease().is_none_or(|lease| {
            lease.slot_id == identity.slot_id
                && lease.branch_name == identity.branch_name
                && lease.worktree_path == identity.slot_path.display().to_string()
        })
}

fn mirror_still_allows_cleanup(
    runtime: &dyn ParallelModeRuntimePort,
    identity: &PoolSlotCleanupIdentity<'_>,
    authority: &PoolSlotCleanupLeaseAuthority<'_>,
) -> bool {
    match authority.expected_lease() {
        Some(expected) => {
            slot_lease_mirror_matches_or_missing(runtime, identity.pool_root, expected)
        }
        None => orphaned_slot_lease_mirror_matches_identity_or_missing(
            runtime,
            identity.pool_root,
            identity.slot_id,
            identity.branch_name,
            identity.slot_path,
        ),
    }
}

fn projection_has_matching_delivery_lease(
    planning_authority: &dyn PlanningAuthorityPort,
    identity: &PoolSlotCleanupIdentity<'_>,
    authority: &PoolSlotCleanupLeaseAuthority<'_>,
) -> bool {
    let Ok(projection) = planning_authority.load_runtime_projections(identity.repo_root) else {
        return false;
    };
    authority.allows_projection(&projection, identity.slot_id)
        && authority.expected_lease().is_some_and(|lease| {
            lease.slot_id == identity.slot_id
                && lease.branch_name == identity.branch_name
                && lease.worktree_path == identity.slot_path.display().to_string()
                && lease.delivery_target.is_some()
        })
}

fn clean_ignored_worker_output(
    runtime: &dyn ParallelModeRuntimePort,
    slot_path: &Path,
) -> Result<(), String> {
    purge_ignored_output(runtime, slot_path, "-fdX")?;
    // A single `-f` keeps nested clones (SwiftPM, FetchContent). They would hold the slot and the
    // delivery queue without an end, but only a clone that can be fetched again may be deleted.
    if check_nested_repositories(runtime, slot_path, "")? {
        purge_ignored_output(runtime, slot_path, "-ffdX")?;
    }
    Ok(())
}

fn purge_ignored_output(
    runtime: &dyn ParallelModeRuntimePort,
    slot_path: &Path,
    clean_flags: &str,
) -> Result<(), String> {
    let slot_path = slot_path.display().to_string();
    // The host ignores the user's `core.longpaths`, so the command sets it.
    run_git_sequence(
        runtime,
        "purge ignored worker output",
        vec![GitCommandStep::new(
            "ignored output purge",
            [
                "-C",
                slot_path.as_str(),
                "-c",
                "core.longpaths=true",
                "clean",
                clean_flags,
                "--",
            ],
        )],
    )
    .failure_summary()
    .map_or(Ok(()), Err)
}

/// Returns whether the ignored output of `slot_path/folder` holds nested repositories. `Err` names
/// the first one, at any depth, that is not proven to be saved. `folder` is empty or ends with `/`.
fn check_nested_repositories(
    runtime: &dyn ParallelModeRuntimePort,
    slot_path: &Path,
    folder: &str,
) -> Result<bool, String> {
    // Git prints a nested repository as one entry that ends with `/`, and never looks inside it.
    let ignored = git_text(
        runtime,
        &slot_path.join(folder),
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ],
    )
    .ok_or_else(|| format!("the ignored output of `./{folder}` could not be listed"))?;
    let mut found = false;
    for entry in ignored.split('\0').filter(|entry| entry.ends_with('/')) {
        found = true;
        let nested = format!("{folder}{entry}");
        if !nested_repository_is_saved(runtime, &slot_path.join(&nested)) {
            return Err(format!(
                "the ignored folder `{nested}` is a Git repository that holds unsaved work, or Akra could not prove that all of it is saved; push or copy its changes, commits and stashes, then delete the folder"
            ));
        }
        check_nested_repositories(runtime, slot_path, &nested)?;
    }
    Ok(found)
}

/// Saved means that a new clone can restore it. Every check that cannot run counts as not saved.
fn nested_repository_is_saved(runtime: &dyn ParallelModeRuntimePort, repository: &Path) -> bool {
    // The worker wrote this Git configuration, so audit it before any other command reads it.
    if runtime.ensure_git_execution_safe(repository).is_err() {
        return false;
    }
    let git = |args: &[&str]| git_text(runtime, repository, args);
    let is_empty = |args: &[&str]| git(args).is_some_and(|output| output.trim().is_empty());
    // Git uses the slot repository when the nested `.git` is not valid. The prefix is then not empty.
    if !is_empty(&["rev-parse", "--show-prefix"]) {
        return false;
    }
    // shortcut: submodules have their own refs and configuration, and no guard for them exists here.
    // They count as not saved. Audit each one when such clones hold slots in practice.
    let has_submodule_data = git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "modules",
    ])
    .is_none_or(|modules| runtime.path_exists(Path::new(modules.trim())))
        || git(&["ls-files", "--stage", "-z"]).is_none_or(|index| {
            index
                .split('\0')
                .filter(|entry| entry.starts_with("160000 "))
                .filter_map(|entry| entry.split_once('\t'))
                .any(|(_, path)| runtime.path_exists(&repository.join(path).join(".git")))
        });
    !has_submodule_data
        // The host ignores the system Git configuration. Without this setting, each file of a clone
        // that Git for Windows wrote with CRLF can look changed.
        && is_empty(&[
            "-c",
            "core.autocrlf=input",
            "status",
            "--porcelain",
            "--untracked-files=all",
        ])
        // `--all` has the branches, the stash and the HEAD of each linked worktree.
        && is_empty(&[
            "rev-list",
            "-n",
            "1",
            "--all",
            "--not",
            "--remotes",
            "--tags",
        ])
}

fn git_text(
    runtime: &dyn ParallelModeRuntimePort,
    repository: &Path,
    args: &[&str],
) -> Option<String> {
    let mut command = vec![
        OsString::from("-C"),
        repository.into(),
        "-c".into(),
        "core.longpaths=true".into(),
    ];
    command.extend(args.iter().map(OsString::from));
    let output = runtime.run_git_command(&command, None).ok()?;
    if !output.succeeded() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

pub(in crate::application::service::parallel_mode) fn branch_patch_is_integrated(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
    branch_name: &str,
    baseline_ref: &str,
) -> bool {
    // Exact ancestry is the strongest proof and remains valid for a branch whose
    // history legitimately contains merge commits. Patch-equivalence is only a
    // fallback for rebased/squashed delivery.
    if branch_is_integrated_into(runtime, repo_root, branch_name, baseline_ref) {
        return true;
    }

    // `git cherry` deliberately omits merge commits. A merge can carry conflict
    // resolution or other tree changes that are absent from both parents, so an
    // all-`-` cherry result cannot prove such a range is preserved. Treat command
    // failure and every non-empty merge result as unsafe.
    let range = format!("{baseline_ref}..{branch_name}");
    let merge_args = [
        "-C",
        repo_root,
        "rev-list",
        "--min-parents=2",
        "--max-count=1",
        &range,
    ]
    .into_iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
    let Ok(merge_output) = runtime.run_git_command(&merge_args, None) else {
        return false;
    };
    if !merge_output.succeeded() || !merge_output.stdout.is_empty() {
        return false;
    }

    let cherry_args = ["-C", repo_root, "cherry", baseline_ref, branch_name]
        .into_iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    let Ok(output) = runtime.run_git_command(&cherry_args, None) else {
        return false;
    };
    output.succeeded()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .all(|line| line.trim_start().starts_with('-'))
}

pub fn delete_cleaned_slot_branch_if_unchanged(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
    branch_name: &str,
    expected_source_oid: &str,
) -> bool {
    let branch_ref = format!("refs/heads/{branch_name}");
    command_succeeds_with_runtime(
        runtime,
        "git",
        [
            "-C",
            repo_root,
            "update-ref",
            "-d",
            branch_ref.as_str(),
            expected_source_oid,
        ],
    )
}

/*
pool slot을 baseline으로 되돌리는 git sequence다. late write를 덮어쓰는 reset/clean 없이
baseline을 detached checkout하고, 이어지는 검증에서 exact OID와 clean 상태를 확인한다.
branch를 직접 checkout하지 않고 detached baseline으로 두는 이유는 idle slot이 특정 작업
branch를 소유하지 않는 중립 상태여야 다음 lease가 새 agent branch를 안전하게 만들 수 있기
때문이다.
*/
pub fn reset_slot_worktree_to_ref(
    runtime: &dyn ParallelModeRuntimePort,
    slot_path: &Path,
    baseline_ref: &str,
) -> super::super::git_sequence::GitCommandSequenceReport {
    // git sequence API는 argv 조각을 문자열로 받으므로 Path 변환은 sequence 조립 직전에만 수행한다.
    let slot_path_string = slot_path.display().to_string();
    if let Err(error) = runtime.ensure_git_execution_safe(slot_path) {
        return super::super::git_sequence::GitCommandSequenceReport {
            label: "reset slot worktree to pool baseline".to_string(),
            steps: vec![GitCommandStepReport {
                label: "audit repository Git execution configuration".to_string(),
                args: vec!["git config --name-only".to_string()],
                exit_code: None,
                stdout: String::new(),
                stderr: error.to_string(),
            }],
        };
    }
    let baseline_oid = resolve_commit_oid(runtime, &slot_path_string, baseline_ref);
    let mut report = run_git_sequence(
        runtime,
        "reset slot worktree to pool baseline",
        vec![GitCommandStep::new(
            "checkout pool baseline detached without overwriting late writes",
            [
                "-C",
                slot_path_string.as_str(),
                "checkout",
                "--detach",
                baseline_ref,
            ],
        )],
    );
    let verified = baseline_oid.as_deref().is_some_and(|baseline_oid| {
        report.succeeded()
            && current_branch_name(runtime, slot_path).as_deref() == Some("HEAD")
            && resolve_workspace_commit_oid(runtime, slot_path).as_deref() == Some(baseline_oid)
            && inspect_slot_git_status_with_runtime(runtime, slot_path)
                .is_ok_and(SlotGitStatus::is_clean_baseline)
    });
    if !verified && report.succeeded() {
        report.steps.push(GitCommandStepReport {
            label: "verify detached pool baseline without late writes".to_string(),
            args: vec!["status/head verification".to_string()],
            exit_code: Some(1),
            stdout: String::new(),
            stderr: "slot did not remain clean at the exact baseline OID".to_string(),
        });
    }
    report
}
