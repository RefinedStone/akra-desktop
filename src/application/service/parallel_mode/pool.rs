use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use chrono::Utc;

use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityDistributorQueueRecord, PlanningAuthorityPort,
    PlanningAuthorityRuntimeEventRecord, PlanningAuthorityRuntimeProjectionSnapshot,
};
use crate::diagnostics::event_log;
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeDispatchCommandSnapshot,
    ParallelModePoolBoardSnapshot, ParallelModePoolResetPolicy, ParallelModePoolResetReport,
    ParallelModePoolResetRunId, ParallelModePoolResetSlotAction, ParallelModePoolResetSlotOutcome,
    ParallelModePoolResetSlotReport, ParallelModePoolSlotCleanupDecision,
    ParallelModePoolSlotSnapshot, ParallelModeReadinessSnapshot, ParallelModeSlotLeaseSnapshot,
    ParallelModeSlotLeaseState, ParallelModeTaskDispatchBlockSnapshot,
};

use super::current_branch_name;
#[cfg(test)]
use super::readiness::detect_git_repo_root;
use super::readiness::{detect_git_repo_root_with_runtime, run_command_with_runtime};
#[cfg(test)]
use super::remote_tracking_branch_ref;
use super::{
    AKRA_AGENT_BRANCH_PREFIX, DEFAULT_POOL_SIZE, FreshPoolIntegrationTargetProof,
    NON_MERGED_SLOT_BRANCH_WITHOUT_LEASE_DETAIL, NON_MERGED_SLOT_BRANCH_WITHOUT_LEASE_NEXT_ACTION,
    ensure_directory_exists, pool_baseline_branch_for_repo,
    try_parallel_mode_integration_branch_for_repo_with_runtime, try_push_remote_name_with_runtime,
};
#[cfg(test)]
use super::{try_parallel_mode_integration_branch_for_repo, try_push_remote_name};

/*
pool 모듈은 병렬 실행의 filesystem-facing 경계다. public surface는 supervisor,
completion, orchestration이 쓰는 얇은 함수로 제한하고, worktree inventory, slot cleanup,
lease mirror, board projection은 하위 모듈로 나눠 git 조작과 화면 projection이 섞이지 않게 한다.
*/
mod allocation_lock;
mod board;
mod cleanup;
mod inventory;
mod lease_store;
mod normalization_recovery;
mod paths;
mod reconcile;
mod slot_inspection;

use self::allocation_lock::POOL_MUTATION_LOCK_FILE;
pub(super) use self::allocation_lock::{
    PoolMutationLock, acquire_pool_mutation_lock, try_acquire_pool_mutation_lock_at,
};
use self::board::{
    build_blocked_pool_board, build_pool_board_from_context,
    build_pool_slots as build_pool_slots_from_context, build_unavailable_pool_board,
};
pub(super) use self::cleanup::PoolSlotCleanupLeaseAuthority;
#[cfg(test)]
pub(super) use self::cleanup::cleanup_slot_to_ref_with_hooks;
pub(super) use self::cleanup::{
    PoolSlotCleanupIdentity, branch_is_integrated_into, branch_patch_is_integrated,
    cleanup_slot_to_ref_locked, delete_cleaned_slot_branch_if_unchanged,
    reset_slot_worktree_to_ref,
};
use self::cleanup::{
    ReconciledPoolCleanupContext, cleanup_clean_baseline_split_brain_leases,
    cleanup_reusable_slots, cleanup_stale_leased_startup_slots,
    recover_interrupted_completion_slots,
};
#[cfg(test)]
pub(super) use self::lease_store::slot_lease_file_path;
#[cfg(not(test))]
use self::lease_store::slot_lease_file_path;
pub(super) use self::lease_store::{
    orphaned_slot_lease_mirror_matches_identity_or_missing,
    remove_orphaned_slot_lease_mirror_if_matches, remove_slot_lease,
    rollback_slot_lease_write_failure, slot_lease_mirror_matches_or_missing, transition_slot_lease,
    write_slot_lease,
};
use self::normalization_recovery::{
    NormalizationRecoveryRequest, has_empty_linked_worktree_index,
    has_normalization_replacement_artifact_for_slot, has_target_equivalent_lf_normalization_drift,
    normalization_recovery_artifact_paths, normalization_replacement_artifacts_for_slot,
    quarantine_empty_index_and_replace_slot, quarantine_normalization_drift_and_replace_slot,
};
#[cfg(test)]
pub(super) use self::normalization_recovery::{
    install_after_normalization_quarantine_move_hook, install_before_normalization_quarantine_hook,
    normalization_quarantine_path,
};
#[cfg(all(test, unix))]
pub(super) use self::normalization_recovery::{
    install_before_normalization_atomic_rename_hook,
    install_before_normalization_staging_provision_hook,
};
#[cfg(test)]
pub(super) use self::paths::inspect_slot_git_status;
use self::paths::{
    annotate_worktree_label, parse_worktree_records, resolve_pool_baseline_head_with_runtime,
    worktree_paths_match_with_runtime,
};
pub(super) use self::paths::{
    derive_default_pool_root, derive_integration_worktree_path,
    inspect_slot_git_status_with_runtime,
};
#[cfg(test)]
use self::paths::{resolve_branch_head, worktree_paths_match};
use self::reconcile::{
    ReusableDetachedBaselineResetContext, provision_missing_slots,
    reset_reusable_detached_baseline_slots,
};
pub(super) use self::reconcile::{git_command_directory, git_worktree_destination};
pub(super) use self::slot_inspection::pool_operator_recovery_notice;
use self::slot_inspection::summarize_pool_reconcile_status;
use super::session_detail::agent_session_detail_record_path;

const POOL_RESET_RETRY_DELAY: Duration = Duration::from_millis(50);

pub(super) fn pool_root_has_managed_state(
    runtime: &dyn ParallelModeRuntimePort,
    pool_root: &Path,
) -> bool {
    if !runtime.path_exists(pool_root) {
        return false;
    }
    let entries = match runtime.read_directory_paths(pool_root) {
        Ok(entries) => entries,
        Err(_) => return true,
    };
    for entry in entries {
        if entry
            .file_name()
            .is_none_or(|name| name != POOL_MUTATION_LOCK_FILE)
        {
            return true;
        }
    }
    false
}

/*
Git worktree inventory는 git porcelain 출력에서 얻은 최소 read model이다. 이 타입은
slot path와 branch/head 상태만 담고, lease나 planning authority 상태와의 join은
`PoolRuntimeContext` 이후 단계에서 수행한다.
*/
#[derive(Debug, Clone, PartialEq, Eq)]
struct GitWorktreeRecord {
    path: PathBuf,
    head_sha: String,
    branch_name: Option<String>,
    detached: bool,
}

/*
SlotGitStatus는 자동 cleanup/reset 여부를 결정하는 safety gate다. Idle baseline과 dedicated
integration worktree는 모든 untracked/ignored 상태를 차단하고, frozen source delivery만 worker가
만든 top-level ignored build output을 허용한다. 그 output은 source commit에 들어가지 않으며,
성공적으로 통합된 slot의 guarded cleanup에서만 제거된다.
*/
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct SlotGitStatus {
    has_staged: bool,
    has_unstaged: bool,
    has_untracked: bool,
    has_ignored: bool,
    pub(super) has_pending_operation: bool,
}
impl SlotGitStatus {
    pub(super) fn is_clean_baseline(self) -> bool {
        !self.has_staged
            && !self.has_unstaged
            && !self.has_untracked
            && !self.has_ignored
            && !self.has_pending_operation
    }
    pub(super) fn is_clean_for_frozen_delivery(self) -> bool {
        !self.has_staged && !self.has_unstaged && !self.has_untracked && !self.has_pending_operation
    }
    pub(super) fn has_only_unstaged_changes(self) -> bool {
        !self.has_staged
            && self.has_unstaged
            && !self.has_untracked
            && !self.has_ignored
            && !self.has_pending_operation
    }
    pub(super) fn has_pending_operation(self) -> bool {
        self.has_pending_operation
    }
    pub(super) fn has_ignored_output(self) -> bool {
        self.has_ignored
    }
    pub(super) fn detail_label(self) -> String {
        let mut details = Vec::new();
        if self.has_staged {
            details.push("staged changes");
        }
        if self.has_unstaged {
            details.push("unstaged changes");
        }
        if self.has_untracked {
            details.push("untracked files");
        }
        if self.has_ignored {
            details.push("ignored files");
        }
        if self.has_pending_operation {
            details.push("git operation/lock metadata");
        }
        if details.is_empty() {
            "clean".to_string()
        } else {
            details.join(", ")
        }
    }
}

/*
reconcile execution은 이번 tick이 실제로 filesystem을 바꿨는지 요약한다. board summary는
이 값을 통해 "단순 inspection"과 "slot 생성/정리까지 수행한 reconcile"을 구분한다.
*/
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PoolReconcileExecution {
    created_baseline_branch: bool,
    created_pool_root: bool,
    provisioned_slots: usize,
    cleaned_slots: usize,
}
impl PoolReconcileExecution {
    fn has_actions(self) -> bool {
        self.created_baseline_branch
            || self.created_pool_root
            || self.provisioned_slots > 0
            || self.cleaned_slots > 0
    }
}

/*
PoolRuntimeContext는 pool 화면, distributor snapshot, slot lifecycle이 공유하는 단일
runtime projection이다. git worktree inventory와 planning authority projection을 한 번에
묶어 하위 projection 함수들이 각자 store와 git을 다시 읽지 않게 한다.
*/
#[derive(Debug, Clone)]
pub(super) struct PoolRuntimeContext {
    pub(super) repo_root: String,
    pub(super) canonical_repo_root: PathBuf,
    pub(super) pool_root: PathBuf,
    pub(super) baseline_head: String,
    integration_target_proof_is_fresh: bool,
    worktree_records: Vec<GitWorktreeRecord>,
    pub(super) slot_leases: BTreeMap<String, ParallelModeSlotLeaseSnapshot>,
    invalid_slot_leases: BTreeSet<String>,
    pub(super) session_details: Vec<ParallelModeAgentSessionDetailSnapshot>,
    pub(super) task_dispatch_blocks: Vec<ParallelModeTaskDispatchBlockSnapshot>,
    pub(super) distributor_queue_records: Vec<PlanningAuthorityDistributorQueueRecord>,
    pub(super) dispatch_commands: Vec<ParallelModeDispatchCommandSnapshot>,
    pub(super) runtime_events: Vec<PlanningAuthorityRuntimeEventRecord>,
}
pub(super) type PoolBoardWithContextResult = Result<
    (PoolRuntimeContext, ParallelModePoolBoardSnapshot),
    Box<(ParallelModePoolBoardSnapshot, String)>,
>;

/*
workspace slot lease resolution은 현재 process가 실행 중인 workspace를 lease 관점으로 되찾는
경로다. startup/turn cleanup은 이 결과로 "내 workspace가 실제 slot worktree인가"와
"branch가 lease와 일치하는가"를 함께 확인한다.
*/
#[derive(Debug, Clone)]
pub(super) struct WorkspaceSlotLeaseResolution {
    pub(super) context: PoolRuntimeContext,
    pub(super) lease: ParallelModeSlotLeaseSnapshot,
    pub(super) workspace_path: PathBuf,
}

/*
build_pool_board는 read-only board entrypoint다. readiness가 아직 없거나 막혀 있으면
filesystem reconcile을 실행하지 않고 unavailable board를 반환해 TUI refresh가 slot 상태를
바꾸지 않게 한다.
*/
pub(super) fn build_pool_board_with_runtime(
    runtime: &dyn ParallelModeRuntimePort,
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
    readiness_snapshot: Option<&ParallelModeReadinessSnapshot>,
) -> ParallelModePoolBoardSnapshot {
    match readiness_snapshot {
        Some(snapshot) if snapshot.allows_parallel_mode() => {
            inspect_pool_board_with_runtime(runtime, planning_authority, workspace_dir)
        }
        Some(snapshot) => build_unavailable_pool_board(
            planning_authority,
            workspace_dir,
            format!(
                "reconcile blocked / readiness: {}",
                snapshot.readiness_label()
            ),
            "not leased",
            "reconcile blocked by readiness gate",
            "supervisor gate",
        ),
        None => build_unavailable_pool_board(
            planning_authority,
            workspace_dir,
            "reconcile pending / run readiness first",
            "not inspected",
            "readiness has not been checked",
            "n/a",
        ),
    }
}

#[cfg(test)]
pub(super) fn build_pool_board(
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

/*
reconcile_pool_board는 사용자가 parallel mode를 켜거나 명시적으로 refresh할 때 호출되는
mutating path다. baseline branch 확보, pool root 생성, missing slot provision, reusable slot
cleanup을 수행한 뒤 같은 board projection으로 돌아온다.
*/
#[cfg(test)]
pub(super) fn reconcile_pool_board(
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

#[cfg(test)]
fn test_fixture_pool_target_from_tracking_ref(
    workspace_dir: &str,
) -> Result<FreshPoolIntegrationTargetProof, String> {
    let repo_root = detect_git_repo_root(workspace_dir)
        .ok_or_else(|| "git repository is unavailable".to_string())?;
    let push_remote = try_push_remote_name(&repo_root)?;
    let integration_branch = try_parallel_mode_integration_branch_for_repo(&repo_root)?;
    let remote_ref = remote_tracking_branch_ref(&push_remote, &integration_branch);
    let commit_sha = resolve_branch_head(&repo_root, &remote_ref)
        .ok_or_else(|| "test fixture pool integration target is unavailable".to_string())?;
    Ok(FreshPoolIntegrationTargetProof {
        repo_root,
        push_remote,
        integration_branch,
        credential_redacted_push_url: "https://github.com/akra/test-fixture.git".to_string(),
        commit_sha,
    })
}

#[cfg(test)]
pub(super) fn reset_pool_for_parallel_enable(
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

#[cfg(test)]
pub(super) fn reset_pool_for_parallel_enable_with_target(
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

pub(super) fn reset_pool_for_parallel_enable_with_target_locked(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    policy: ParallelModePoolResetPolicy,
    target: &FreshPoolIntegrationTargetProof,
    mutation_lock: &PoolMutationLock,
) -> Result<ParallelModePoolResetReport, String> {
    let Some(repo_root) = detect_git_repo_root_with_runtime(runtime, workspace_dir) else {
        return Err("git repository is unavailable".to_string());
    };
    let current_push_remote = try_push_remote_name_with_runtime(runtime, &repo_root)?;
    let current_integration_branch =
        try_parallel_mode_integration_branch_for_repo_with_runtime(runtime, &repo_root)?;
    if target.repo_root != repo_root
        || target.push_remote != current_push_remote
        || target.integration_branch != current_integration_branch
        || target.credential_redacted_push_url.trim().is_empty()
        || target.commit_sha.trim().is_empty()
    {
        return Err(
            "fresh pool integration target does not match the current repository configuration"
                .to_string(),
        );
    }
    let Some(canonical_repo_root) = detect_canonical_repo_root(planning_authority, workspace_dir)
    else {
        return Err("canonical repository root is unavailable".to_string());
    };
    let pool_root = derive_default_pool_root(&canonical_repo_root);
    mutation_lock.verify_pool_root(&pool_root)?;
    ensure_directory_exists(runtime, &pool_root)
        .map_err(|error| format!("pool root could not be created: {error}"))?;
    let normalization_recovery_artifacts =
        normalization_recovery_artifact_paths(runtime, &pool_root)?;
    let integration_target_oid = target.commit_sha.clone();
    let mut context = load_pool_runtime_context_from_roots(
        runtime,
        planning_authority,
        &repo_root,
        &canonical_repo_root,
    )
    .map_err(|detail| detail.to_string())?;
    context.baseline_head = integration_target_oid.clone();
    context.integration_target_proof_is_fresh = true;
    let cleanup_context = ReconciledPoolCleanupContext::new(
        &repo_root,
        &canonical_repo_root,
        &pool_root,
        &context.worktree_records,
        &context.slot_leases,
        &context.baseline_head,
    );
    let pre_reset_cleaned_slots = cleanup_stale_leased_startup_slots(
        planning_authority,
        runtime,
        &cleanup_context,
        &context.session_details,
        mutation_lock,
    ) + cleanup_clean_baseline_split_brain_leases(
        planning_authority,
        runtime,
        &cleanup_context,
        mutation_lock,
    );
    if pre_reset_cleaned_slots > 0 {
        context = load_pool_runtime_context_from_roots(
            runtime,
            planning_authority,
            &repo_root,
            &canonical_repo_root,
        )
        .map_err(|detail| detail.to_string())?;
        context.baseline_head = integration_target_oid.clone();
        context.integration_target_proof_is_fresh = true;
    }
    let reusable_cleaned_slots = cleanup_reusable_slots(
        planning_authority,
        runtime,
        &ReconciledPoolCleanupContext::new(
            &repo_root,
            &canonical_repo_root,
            &pool_root,
            &context.worktree_records,
            &context.slot_leases,
            &context.baseline_head,
        ),
        mutation_lock,
    );
    if reusable_cleaned_slots > 0 {
        context = load_pool_runtime_context_from_roots(
            runtime,
            planning_authority,
            &repo_root,
            &canonical_repo_root,
        )
        .map_err(|detail| detail.to_string())?;
        context.baseline_head = integration_target_oid.clone();
        context.integration_target_proof_is_fresh = true;
    }

    let mut report = ParallelModePoolResetReport::new(
        ParallelModePoolResetRunId::new(format!("{}:{}", repo_root, Utc::now().to_rfc3339())),
        policy,
    );
    let initial_reset_dispatch_block_task_ids =
        if policy == ParallelModePoolResetPolicy::ForceDisposable {
            disposable_runtime_task_ids(&context)
        } else {
            Vec::new()
        };
    for slot_number in 1..=DEFAULT_POOL_SIZE {
        let slot_id = slot_id(slot_number);
        let slot_path = pool_root.join(&slot_id);
        if let Some(lease) = context.slot_leases.get(&slot_id) {
            let reason = format!("live {} lease is protected", lease.state.label());
            report
                .slot_reports
                .push(ParallelModePoolResetSlotReport::new(
                    &slot_id,
                    ParallelModePoolResetSlotAction::PreserveLive,
                    ParallelModePoolResetSlotOutcome::Blocked,
                    reason.clone(),
                ));
            event_log::emit_lazy("parallel_pool_slot_reset_preserved_live", || {
                serde_json::json!({
                    "workspace": workspace_dir,
                    "repo_root": repo_root,
                    "pool_root": pool_root,
                    "run_id": report.run_id.as_str(),
                    "policy": report.policy,
                    "slot_id": slot_id,
                    "slot_path": slot_path,
                    "lease_state": lease.state.label(),
                    "reason": reason,
                })
            });
            continue;
        }
        if context.invalid_slot_leases.contains(&slot_id) {
            report
                .slot_reports
                .push(ParallelModePoolResetSlotReport::new(
                    &slot_id,
                    ParallelModePoolResetSlotAction::PreserveLive,
                    ParallelModePoolResetSlotOutcome::Blocked,
                    "invalid slot lease metadata is protected",
                ));
            continue;
        }
        let Some(_worktree_record) = context
            .worktree_records
            .iter()
            .find(|record| worktree_paths_match_with_runtime(runtime, &record.path, &slot_path))
        else {
            if policy == ParallelModePoolResetPolicy::ForceDisposable {
                collect_reset_projection_keys(&mut report, &context, &slot_id);
                report
                    .slot_reports
                    .push(ParallelModePoolResetSlotReport::new(
                        slot_id,
                        ParallelModePoolResetSlotAction::Reset,
                        ParallelModePoolResetSlotOutcome::Succeeded,
                        "slot worktree is missing; stale runtime projection will be cleared",
                    ));
            } else {
                report
                    .slot_reports
                    .push(ParallelModePoolResetSlotReport::new(
                        slot_id,
                        ParallelModePoolResetSlotAction::SkipMissing,
                        ParallelModePoolResetSlotOutcome::Skipped,
                        "slot worktree is not registered",
                    ));
            }
            continue;
        };
    }

    if report.has_live_blockers() {
        event_log::emit_lazy("parallel_pool_reset_blocked", || {
            serde_json::json!({
                "workspace": workspace_dir,
                "repo_root": repo_root,
                "pool_root": pool_root,
                "run_id": report.run_id.as_str(),
                "policy": report.policy,
                "live_blockers": report.live_blocker_count(),
            })
        });
    }

    let normalization_recovery_is_unowned = context.slot_leases.is_empty()
        && context.invalid_slot_leases.is_empty()
        && context.session_details.is_empty()
        && context.distributor_queue_records.is_empty();

    for slot_number in 1..=DEFAULT_POOL_SIZE {
        let slot_id = slot_id(slot_number);
        let slot_path = pool_root.join(&slot_id);
        let Some(worktree_record) = context
            .worktree_records
            .iter()
            .find(|record| worktree_paths_match_with_runtime(runtime, &record.path, &slot_path))
        else {
            continue;
        };
        if context.slot_leases.contains_key(&slot_id)
            || context.invalid_slot_leases.contains(&slot_id)
        {
            continue;
        }

        let Ok(slot_status) = inspect_slot_git_status_with_runtime(runtime, &slot_path) else {
            report
                .slot_reports
                .push(ParallelModePoolResetSlotReport::new(
                    &slot_id,
                    ParallelModePoolResetSlotAction::PreserveLive,
                    ParallelModePoolResetSlotOutcome::Blocked,
                    "slot git status could not be verified; reset was not attempted",
                ));
            continue;
        };
        let baseline_branch = pool_baseline_branch_for_repo(runtime, &repo_root);
        let reset_is_proven_safe = if worktree_record.detached {
            worktree_record.head_sha == context.baseline_head
                || branch_is_integrated_into(
                    runtime,
                    &repo_root,
                    &worktree_record.head_sha,
                    &integration_target_oid,
                )
        } else if worktree_record.branch_name.as_deref() == Some(baseline_branch.as_str()) {
            worktree_record.head_sha == integration_target_oid
        } else {
            context.slot_leases.get(&slot_id).is_some_and(|lease| {
                lease.state != ParallelModeSlotLeaseState::Running
                    && lease.branch_name == worktree_record.branch_name.clone().unwrap_or_default()
                    && branch_is_integrated_into(
                        runtime,
                        &repo_root,
                        &lease.branch_name,
                        &integration_target_oid,
                    )
            })
        };
        if !reset_is_proven_safe {
            report
                .slot_reports
                .push(ParallelModePoolResetSlotReport::new(
                    &slot_id,
                    ParallelModePoolResetSlotAction::PreserveLive,
                    ParallelModePoolResetSlotOutcome::Blocked,
                    "slot is not a proven cleanup-ready baseline; reset was not attempted",
                ));
            continue;
        }
        let has_normalization_drift = !slot_status.is_clean_baseline()
            && worktree_record.detached
            && normalization_recovery_is_unowned
            && !has_normalization_replacement_artifact_for_slot(
                &normalization_recovery_artifacts,
                &slot_id,
            )
            && has_target_equivalent_lf_normalization_drift(
                runtime,
                &slot_path,
                slot_status,
                &integration_target_oid,
            );
        if !slot_status.is_clean_baseline() && !has_normalization_drift {
            report
                .slot_reports
                .push(ParallelModePoolResetSlotReport::new(
                    &slot_id,
                    ParallelModePoolResetSlotAction::PreserveLive,
                    ParallelModePoolResetSlotOutcome::Blocked,
                    "slot changes are not target-equivalent LF normalization drift; reset was not attempted",
                ));
            continue;
        }

        event_log::emit_lazy("parallel_pool_slot_reset_started", || {
            serde_json::json!({
                "workspace": workspace_dir,
                "repo_root": repo_root,
                "pool_root": pool_root,
                "slot_id": slot_id,
                "slot_path": slot_path,
                "baseline_branch": pool_baseline_branch_for_repo(runtime, &repo_root),
            })
        });
        mutation_lock.verify_pool_root(&pool_root)?;
        let (reset_report, normalization_quarantine) = if has_normalization_drift {
            let recheck_unowned_authority =
                || ensure_normalization_recovery_authority_is_empty(planning_authority, &repo_root);
            let outcome = quarantine_normalization_drift_and_replace_slot(
                runtime,
                NormalizationRecoveryRequest {
                    repo_root: &repo_root,
                    pool_root: &pool_root,
                    slot_id: &slot_id,
                    slot_path: &slot_path,
                    source_oid: &worktree_record.head_sha,
                    target_ref: &integration_target_oid,
                },
                mutation_lock,
                &recheck_unowned_authority,
            );
            (
                outcome.report,
                outcome
                    .quarantine_path
                    .map(|path| path.display().to_string()),
            )
        } else {
            (
                reset_slot_worktree_to_ref_with_retry(runtime, &slot_path, &integration_target_oid),
                None,
            )
        };
        if reset_report.succeeded() {
            collect_reset_projection_keys(&mut report, &context, &slot_id);
            let success_reason = normalization_quarantine.as_ref().map_or_else(
                || "slot worktree reset to baseline".to_string(),
                |quarantine| {
                    format!(
                        "slot worktree replaced at baseline; legacy normalization drift preserved at `{quarantine}`"
                    )
                },
            );
            report
                .slot_reports
                .push(ParallelModePoolResetSlotReport::new(
                    &slot_id,
                    ParallelModePoolResetSlotAction::Reset,
                    ParallelModePoolResetSlotOutcome::Succeeded,
                    success_reason,
                ));
            event_log::emit_lazy("parallel_pool_slot_reset_completed", || {
                serde_json::json!({
                    "workspace": workspace_dir,
                    "repo_root": repo_root,
                    "pool_root": pool_root,
                    "slot_id": slot_id,
                    "slot_path": slot_path,
                    "baseline_branch": pool_baseline_branch_for_repo(runtime, &repo_root),
                    "normalization_quarantine": normalization_quarantine,
                    "succeeded": true,
                })
            });
            continue;
        }

        let failure_summary = reset_report
            .failure_summary()
            .unwrap_or_else(|| "slot reset failed".to_string());
        report
            .slot_reports
            .push(ParallelModePoolResetSlotReport::new(
                &slot_id,
                ParallelModePoolResetSlotAction::Reset,
                ParallelModePoolResetSlotOutcome::Failed,
                failure_summary.clone(),
            ));
        event_log::emit_lazy("parallel_pool_slot_reset_failed", || {
            serde_json::json!({
                "workspace": workspace_dir,
                "repo_root": repo_root,
                "pool_root": pool_root,
                "slot_id": slot_id,
                "slot_path": slot_path,
                "baseline_branch": pool_baseline_branch_for_repo(runtime, &repo_root),
                "normalization_quarantine": normalization_quarantine,
                "succeeded": false,
                "failure": failure_summary,
            })
        });
    }

    if report.succeeded_reset_slot_count() > 0 {
        if policy == ParallelModePoolResetPolicy::ForceDisposable
            && !report.has_reset_failures()
            && !report.has_live_blockers()
        {
            planning_authority
                .clear_parallel_runtime_projections(
                    &repo_root,
                    "force-disposable initial pool reset completed",
                )
                .map_err(|error| {
                    format!("parallel runtime projection clear failed after initial reset: {error}")
                })?;
            if !initial_reset_dispatch_block_task_ids.is_empty() {
                planning_authority
                    .clear_parallel_runtime_projections_for_tasks(
                        &repo_root,
                        &initial_reset_dispatch_block_task_ids,
                        "force-disposable initial pool reset cleared dispatch blocks",
                    )
                    .map_err(|error| {
                        format!("parallel dispatch block clear failed after initial reset: {error}")
                    })?;
            }
        } else {
            planning_authority
                .apply_parallel_pool_reset_report(&repo_root, &report)
                .map_err(|error| {
                    format!("parallel runtime projection reset report failed: {error}")
                })?;
        }
        clear_pool_runtime_mirrors_for_report(runtime, &pool_root, &report)?;
    }

    Ok(report)
}

fn disposable_runtime_task_ids(context: &PoolRuntimeContext) -> Vec<String> {
    let mut task_ids = BTreeSet::new();
    task_ids.extend(
        context
            .slot_leases
            .values()
            .map(|lease| lease.task_id.trim().to_string())
            .filter(|task_id| !task_id.is_empty()),
    );
    task_ids.extend(
        context
            .session_details
            .iter()
            .map(|detail| detail.task_id.trim().to_string())
            .filter(|task_id| !task_id.is_empty()),
    );
    task_ids.extend(
        context
            .distributor_queue_records
            .iter()
            .map(|record| record.task_id.trim().to_string())
            .filter(|task_id| !task_id.is_empty()),
    );
    task_ids.into_iter().collect()
}

fn reset_slot_worktree_to_ref_with_retry(
    runtime: &dyn ParallelModeRuntimePort,
    slot_path: &Path,
    integration_target_oid: &str,
) -> super::git_sequence::GitCommandSequenceReport {
    let first_report = reset_slot_worktree_to_ref(runtime, slot_path, integration_target_oid);
    if first_report.succeeded() {
        return first_report;
    }

    thread::sleep(POOL_RESET_RETRY_DELAY);
    reset_slot_worktree_to_ref(runtime, slot_path, integration_target_oid)
}

fn collect_reset_projection_keys(
    report: &mut ParallelModePoolResetReport,
    context: &PoolRuntimeContext,
    slot_id: &str,
) {
    for detail in &context.session_details {
        if detail.slot_id == slot_id && !report.reset_session_keys.contains(&detail.session_key) {
            report.reset_session_keys.push(detail.session_key.clone());
        }
    }
    for queue_record in &context.distributor_queue_records {
        if queue_record.slot_id == slot_id
            && !report
                .reset_queue_item_ids
                .contains(&queue_record.queue_item_id)
        {
            report
                .reset_queue_item_ids
                .push(queue_record.queue_item_id.clone());
        }
    }
    for command in &context.dispatch_commands {
        if !command.is_terminal()
            && !report
                .reset_dispatch_command_ids
                .contains(&command.command_id)
        {
            report
                .reset_dispatch_command_ids
                .push(command.command_id.clone());
        }
    }
}

fn clear_pool_runtime_mirrors_for_report(
    runtime: &dyn ParallelModeRuntimePort,
    pool_root: &Path,
    report: &ParallelModePoolResetReport,
) -> Result<(), String> {
    for slot_id in report.succeeded_reset_slot_ids() {
        let path = slot_lease_file_path(pool_root, &slot_id);
        let relative = path
            .strip_prefix(pool_root)
            .expect("lease mirror path is rooted beneath the pool");
        runtime
            .remove_runtime_mirror_file(pool_root, relative)
            .map_err(|error| {
                format!(
                    "failed to remove reset lease mirror `{}`: {error}",
                    path.display()
                )
            })?;
    }
    for session_key in &report.reset_session_keys {
        let path = agent_session_detail_record_path(pool_root, session_key);
        let relative = path
            .strip_prefix(pool_root)
            .expect("session mirror path is rooted beneath the pool");
        runtime
            .remove_runtime_mirror_file(pool_root, relative)
            .map_err(|error| {
                format!(
                    "failed to remove reset session mirror `{}`: {error}",
                    path.display()
                )
            })?;
    }
    let queue_root = pool_root.join(".distributor-queue");
    for queue_item_id in &report.reset_queue_item_ids {
        let path = queue_root.join(format!("{queue_item_id}.json"));
        let relative = path
            .strip_prefix(pool_root)
            .expect("distributor mirror path is rooted beneath the pool");
        runtime
            .remove_runtime_mirror_file(pool_root, relative)
            .map_err(|error| {
                format!(
                    "failed to remove reset distributor mirror `{}`: {error}",
                    path.display()
                )
            })?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn reconcile_pool_board_and_context(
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

pub(super) fn reconcile_pool_board_and_context_with_target(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    target: &FreshPoolIntegrationTargetProof,
) -> PoolBoardWithContextResult {
    let mutation_lock = acquire_pool_mutation_lock(planning_authority, runtime, workspace_dir)
        .map_err(|detail| {
            let reconcile_status = if detail == "canonical root inspection failed" {
                "reconcile failed / canonical repository root is unavailable"
            } else if detail.contains("pool root could not be created") {
                "reconcile failed / pool root could not be created"
            } else {
                "reconcile blocked / pool mutation lock is unavailable"
            };
            let board_detail = if detail.contains("pool root could not be created") {
                "pool root creation failed"
            } else {
                detail.as_str()
            };
            Box::new((
                build_blocked_pool_board(
                    planning_authority,
                    workspace_dir,
                    reconcile_status,
                    board_detail,
                ),
                detail,
            ))
        })?;
    reconcile_pool_board_and_context_with_target_locked(
        planning_authority,
        runtime,
        workspace_dir,
        target,
        &mutation_lock,
    )
}

pub(super) fn reconcile_pool_board_and_context_with_target_locked(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    target: &FreshPoolIntegrationTargetProof,
    mutation_lock: &PoolMutationLock,
) -> PoolBoardWithContextResult {
    let Some(repo_root) = detect_git_repo_root_with_runtime(runtime, workspace_dir) else {
        return Err(Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile failed / git repository is unavailable",
                "repository inspection failed",
            ),
            "repository inspection failed".to_string(),
        )));
    };
    let current_push_remote =
        try_push_remote_name_with_runtime(runtime, &repo_root).map_err(|detail| {
            Box::new((
                build_blocked_pool_board(
                    planning_authority,
                    workspace_dir,
                    "reconcile blocked / invalid push remote configuration",
                    &detail,
                ),
                detail,
            ))
        })?;
    let current_integration_branch = try_parallel_mode_integration_branch_for_repo_with_runtime(
        runtime, &repo_root,
    )
    .map_err(|detail| {
        Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile blocked / invalid integration branch configuration",
                &detail,
            ),
            detail,
        ))
    })?;
    if target.repo_root != repo_root
        || target.push_remote != current_push_remote
        || target.integration_branch != current_integration_branch
        || target.credential_redacted_push_url.trim().is_empty()
        || target.commit_sha.trim().is_empty()
    {
        let detail =
            "fresh pool integration target does not match the current repository configuration"
                .to_string();
        return Err(Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile blocked / integration target proof drifted",
                &detail,
            ),
            detail,
        )));
    }
    let Some(canonical_repo_root) = detect_canonical_repo_root(planning_authority, workspace_dir)
    else {
        return Err(Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile failed / canonical repository root is unavailable",
                "canonical root inspection failed",
            ),
            "canonical root inspection failed".to_string(),
        )));
    };
    let pool_root = derive_default_pool_root(&canonical_repo_root);
    mutation_lock
        .verify_pool_root(&pool_root)
        .map_err(|detail| {
            Box::new((
                build_blocked_pool_board(
                    planning_authority,
                    workspace_dir,
                    "reconcile blocked / pool mutation permit scope changed",
                    &detail,
                ),
                detail,
            ))
        })?;
    let pool_root_existed = runtime.path_exists(&pool_root);
    /*
    pool root는 canonical repo sibling 아래에 둔다. 사용자가 slot worktree 안에서
    reconcile을 호출해도 pool 위치가 slot 기준으로 흔들리지 않아야 모든 lane이 같은
    slot inventory를 공유한다.
    */
    if ensure_directory_exists(runtime, &pool_root).is_err() {
        return Err(Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile failed / pool root could not be created",
                "pool root creation failed",
            ),
            "pool root creation failed".to_string(),
        )));
    }
    let normalization_recovery_artifacts =
        normalization_recovery_artifact_paths(runtime, &pool_root).map_err(|detail| {
            Box::new((
                build_blocked_pool_board(
                    planning_authority,
                    workspace_dir,
                    "reconcile blocked / normalization recovery artifacts could not be inspected",
                    &detail,
                ),
                detail,
            ))
        })?;
    let created_pool_root = !pool_root_existed;
    let mut runtime_projection = load_runtime_projection_snapshot(planning_authority, &repo_root)
        .map_err(|detail| {
        Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile blocked / authority runtime projection is invalid",
                detail,
            ),
            detail.to_string(),
        ))
    })?;
    /*
    pool baseline은 표준 remote branch가 있으면 그 ref에서 갱신한다. fresh repository처럼
    local/remote 표준 branch가 모두 없으면 reconcile이 현재 workspace HEAD를 표준 branch로
    seed하고 push한 뒤 slot 출발점을 확정한다.
    */
    let baseline_head = target.commit_sha.clone();
    let created_baseline_branch = false;
    let Some(mut worktree_records) = load_worktree_records(runtime, &repo_root) else {
        return Err(Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile failed / git worktree inventory could not be loaded",
                "worktree list inspection failed",
            ),
            "worktree list inspection failed".to_string(),
        )));
    };
    let (stale_startup_cleaned_slots, split_brain_cleaned_slots, interrupted_slots) = {
        let cleanup_context = ReconciledPoolCleanupContext::new(
            &repo_root,
            &canonical_repo_root,
            &pool_root,
            &worktree_records,
            &runtime_projection.slot_leases,
            &baseline_head,
        );
        (
            cleanup_stale_leased_startup_slots(
                planning_authority,
                runtime,
                &cleanup_context,
                &runtime_projection.session_details,
                mutation_lock,
            ),
            cleanup_clean_baseline_split_brain_leases(
                planning_authority,
                runtime,
                &cleanup_context,
                mutation_lock,
            ),
            recover_interrupted_completion_slots(
                planning_authority,
                runtime,
                &cleanup_context,
                &runtime_projection,
                mutation_lock,
            ),
        )
    };
    if stale_startup_cleaned_slots + split_brain_cleaned_slots + interrupted_slots > 0 {
        runtime_projection = load_runtime_projection_snapshot(planning_authority, &repo_root)
            .map_err(|detail| {
                Box::new((
                    build_blocked_pool_board(
                        planning_authority,
                        workspace_dir,
                        "reconcile blocked / authority runtime projection is invalid",
                        detail,
                    ),
                    detail.to_string(),
                ))
            })?;
        if let Some(refreshed_records) = load_worktree_records(runtime, &repo_root) {
            worktree_records = refreshed_records;
        }
    }
    /*
    detached baseline slot은 이미 lease가 없고 clean하면 재사용 가능한 slot이다. reset 후
    worktree inventory를 다시 읽어 provision 단계가 stale head/branch 정보를 보지 않게 한다.
    */
    let normalization_recovery_is_unowned = runtime_projection.slot_leases.is_empty()
        && runtime_projection.invalid_slot_leases.is_empty()
        && runtime_projection.session_details.is_empty()
        && runtime_projection.distributor_queue_records.is_empty();
    let reset_reusable_baseline_slots = reset_reusable_detached_baseline_slots(
        ReusableDetachedBaselineResetContext {
            repo_root: &repo_root,
            pool_root: &pool_root,
            worktree_records: &worktree_records,
            slot_leases: &runtime_projection.slot_leases,
            invalid_slot_leases: &runtime_projection.invalid_slot_leases,
            normalization_recovery_is_unowned,
            normalization_recovery_artifacts: &normalization_recovery_artifacts,
            baseline_ref: &baseline_head,
        },
        planning_authority,
        runtime,
        mutation_lock,
    );
    for quarantine_path in &reset_reusable_baseline_slots.normalization_quarantines {
        event_log::emit_lazy("parallel_pool_normalization_recovery_preserved", || {
            serde_json::json!({
                "workspace": workspace_dir,
                "repo_root": repo_root,
                "pool_root": pool_root,
                "quarantine_path": quarantine_path,
            })
        });
    }
    if reset_reusable_baseline_slots.reset_slots > 0 {
        event_log::emit_lazy("parallel_pool_baseline_slots_refreshed", || {
            serde_json::json!({
                "workspace": workspace_dir,
                "repo_root": repo_root,
                "pool_root": pool_root,
                "reset_slots": reset_reusable_baseline_slots.reset_slots,
            })
        });
    }
    /*
    reset count 자체는 board summary에 직접 드러내지 않는다. reset된 slot은 곧 idle
    baseline으로 다시 관측되며, 사용자가 알아야 하는 action count는 아래 cleanup pass가
    반환하는 "실제로 slot을 돌려놓은 수"에 더 가깝다.
    */
    if let Some(refreshed_records) = load_worktree_records(runtime, &repo_root) {
        worktree_records = refreshed_records;
    }
    let provisioned_slots = provision_missing_slots(
        runtime,
        &repo_root,
        &canonical_repo_root,
        &pool_root,
        &worktree_records,
        &runtime_projection.slot_leases,
        &baseline_head,
        mutation_lock,
    )
    .map_err(|detail| {
        let reconcile_status =
            if detail.starts_with("pool provisioning blocked: normalization recovery") {
                "reconcile blocked / incomplete normalization recovery is preserved"
            } else if detail.starts_with("pool provisioning blocked:") {
                "reconcile blocked / repository Git execution configuration is unsafe"
            } else {
                "reconcile failed / slot worktree provisioning failed"
            };
        Box::new((
            build_blocked_pool_board(planning_authority, workspace_dir, reconcile_status, &detail),
            detail,
        ))
    })?;
    /*
    provision 직후 worktree list를 다시 읽는다. 새 slot worktree가 생긴 뒤의 inventory로
    cleanup과 board projection을 돌려야 missing slot이 같은 reconcile tick 안에서
    계속 missing으로 보이는 일이 없다.
    */
    let Some(reloaded_worktree_records) = load_worktree_records(runtime, &repo_root) else {
        return Err(Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile failed / git worktree inventory could not be reloaded",
                "worktree list reload failed",
            ),
            "worktree list reload failed".to_string(),
        )));
    };
    let cleaned_slots = stale_startup_cleaned_slots
        + split_brain_cleaned_slots
        + interrupted_slots
        + cleanup_reusable_slots(
            planning_authority,
            runtime,
            &ReconciledPoolCleanupContext::new(
                &repo_root,
                &canonical_repo_root,
                &pool_root,
                &reloaded_worktree_records,
                &runtime_projection.slot_leases,
                &baseline_head,
            ),
            mutation_lock,
        );
    /*
    cleanup은 planning authority의 lease/session mirror를 바꿀 수 있으므로 context는
    cleanup 이후에 다시 로드한다. 이전 projection을 재사용하면 반환된 slot이 roster나
    detail에 남는 stale supervisor 상태가 된다.
    */
    let Ok(mut context) = load_pool_runtime_context_from_roots(
        runtime,
        planning_authority,
        &repo_root,
        &canonical_repo_root,
    ) else {
        return Err(Box::new((
            build_blocked_pool_board(
                planning_authority,
                workspace_dir,
                "reconcile failed / pool runtime state could not be loaded",
                "pool runtime load failed",
            ),
            "pool runtime load failed".to_string(),
        )));
    };
    // Keep the successful fetch result as the tick-scoped baseline. Reloading the
    // tracking ref here would let a concurrent fetch silently replace the proof.
    context.baseline_head = baseline_head;
    context.integration_target_proof_is_fresh = true;
    let normalization_recovery_artifacts =
        normalization_recovery_artifact_paths(runtime, &context.pool_root).map_err(|detail| {
            Box::new((
                build_blocked_pool_board(
                    planning_authority,
                    workspace_dir,
                    "reconcile blocked / normalization recovery artifacts could not be inspected",
                    &detail,
                ),
                detail,
            ))
        })?;
    let pool = build_pool_board_from_context(
        runtime,
        &context,
        summarize_pool_reconcile_status(
            &build_pool_slots(runtime, &context),
            &context.pool_root,
            &target.integration_branch,
            Some(PoolReconcileExecution {
                created_baseline_branch,
                created_pool_root,
                provisioned_slots,
                cleaned_slots,
            }),
            &normalization_recovery_artifacts,
        ),
    );
    Ok((context, pool))
}

fn inspect_pool_board_with_runtime(
    runtime: &dyn ParallelModeRuntimePort,
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> ParallelModePoolBoardSnapshot {
    match inspect_pool_board_and_context_with_runtime(runtime, planning_authority, workspace_dir) {
        Ok((_, pool)) => pool,
        Err(error) => {
            let (pool, _) = *error;
            pool
        }
    }
}

#[cfg(test)]
fn inspect_pool_board(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> ParallelModePoolBoardSnapshot {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    inspect_pool_board_with_runtime(&runtime, planning_authority, workspace_dir)
}

/*
inspect_pool_board_and_context는 filesystem을 고치지 않는 projection path다. 실패해도
사용자에게 보여 줄 blocked board를 함께 반환해 caller가 error string만으로 UI 상태를
재구성하지 않게 한다.
*/
pub(super) fn inspect_pool_board_and_context_with_runtime(
    runtime: &dyn ParallelModeRuntimePort,
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> PoolBoardWithContextResult {
    match load_pool_runtime_context_with_runtime(runtime, planning_authority, workspace_dir) {
        Ok(context) => {
            let normalization_recovery_artifacts =
                normalization_recovery_artifact_paths(runtime, &context.pool_root).map_err(|detail| {
                    Box::new((
                        build_blocked_pool_board(
                            planning_authority,
                            workspace_dir,
                            "inspection blocked / normalization recovery artifacts could not be inspected",
                            &detail,
                        ),
                        detail,
                    ))
                })?;
            let pool = build_pool_board_from_context(
                runtime,
                &context,
                summarize_pool_reconcile_status(
                    &build_pool_slots(runtime, &context),
                    &context.pool_root,
                    &pool_baseline_branch_for_repo(runtime, &context.repo_root),
                    None,
                    &normalization_recovery_artifacts,
                ),
            );
            Ok((context, pool))
        }
        Err((reconcile_status, detail)) => Err(Box::new((
            build_blocked_pool_board(planning_authority, workspace_dir, reconcile_status, detail),
            detail.to_string(),
        ))),
    }
}

#[cfg(test)]
pub(super) fn inspect_pool_board_and_context(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> PoolBoardWithContextResult {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    inspect_pool_board_and_context_with_runtime(&runtime, planning_authority, workspace_dir)
}

pub(super) fn build_pool_slots(
    runtime: &dyn ParallelModeRuntimePort,
    context: &PoolRuntimeContext,
) -> Vec<ParallelModePoolSlotSnapshot> {
    build_pool_slots_from_context(runtime, context)
}

/*
runtime context loading은 inspection과 reconciliation이 공유하는 read phase다. git root,
canonical authority root, pool baseline head, worktree list, authority projections를 같은
순서로 읽어 board/distributor/cleanup이 서로 다른 기준 시점을 쓰는 일을 줄인다.
*/
pub(super) fn load_pool_runtime_context_with_runtime(
    runtime: &dyn ParallelModeRuntimePort,
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<PoolRuntimeContext, (&'static str, &'static str)> {
    let Some(repo_root) = detect_git_repo_root_with_runtime(runtime, workspace_dir) else {
        return Err((
            "reconcile failed / git repository is unavailable",
            "repository inspection failed",
        ));
    };
    let Some(canonical_repo_root) = detect_canonical_repo_root(planning_authority, workspace_dir)
    else {
        return Err((
            "reconcile failed / canonical repository root is unavailable",
            "canonical root inspection failed",
        ));
    };

    load_pool_runtime_context_from_roots(
        runtime,
        planning_authority,
        &repo_root,
        &canonical_repo_root,
    )
    .map_err(|detail| {
        (
            "reconcile failed / pool runtime state could not be loaded",
            detail,
        )
    })
}

/*
workspace lease resolution은 path match만으로 끝내지 않고 현재 checked-out branch까지 검증한다.
slot worktree path가 맞더라도 사용자가 수동 checkout을 바꾼 상태면 turn cleanup이 잘못된
branch를 reset할 수 있기 때문이다.
*/
pub(super) fn resolve_workspace_slot_lease_with_runtime(
    runtime: &dyn ParallelModeRuntimePort,
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<Option<WorkspaceSlotLeaseResolution>, String> {
    let Some(repo_root) = detect_git_repo_root_with_runtime(runtime, workspace_dir) else {
        return Err("repository inspection failed".to_string());
    };
    let Some(canonical_repo_root) = detect_canonical_repo_root(planning_authority, workspace_dir)
    else {
        return Err("canonical root inspection failed".to_string());
    };
    let workspace_path = runtime.canonicalize_best_effort(Path::new(&repo_root));
    runtime.ensure_git_execution_safe(&workspace_path)?;
    let runtime_projection = load_runtime_projection_snapshot(
        planning_authority,
        canonical_repo_root.to_str().unwrap_or(repo_root.as_str()),
    )
    .map_err(str::to_string)?;
    let matching_lease_count = runtime_projection
        .slot_leases
        .values()
        .filter(|lease| {
            worktree_paths_match_with_runtime(
                runtime,
                &workspace_path,
                Path::new(&lease.worktree_path),
            )
        })
        .count();
    if matching_lease_count == 0 {
        return Ok(None);
    }
    if matching_lease_count > 1 {
        return Err(format!(
            "workspace `{}` matched multiple slot leases",
            workspace_path.display()
        ));
    }

    let context = load_pool_runtime_context_from_roots(
        runtime,
        planning_authority,
        &repo_root,
        &canonical_repo_root,
    )
    .map_err(str::to_string)?;
    let Some(current_branch) = current_branch_name(runtime, &workspace_path) else {
        return Err(format!(
            "workspace `{}` does not currently resolve to a branch",
            workspace_path.display()
        ));
    };
    let mut matching_leases = context
        .slot_leases
        .values()
        .filter(|lease| {
            worktree_paths_match_with_runtime(
                runtime,
                &workspace_path,
                Path::new(&lease.worktree_path),
            )
        })
        .cloned()
        .collect::<Vec<_>>();
    /*
    Path matching uses best-effort canonicalization because callers may be inside
    nested directories of a slot worktree. Branch matching below is the stricter
    guard that prevents a reused path with the wrong checkout from being treated
    as the lease owner.
    */
    if matching_leases.is_empty() {
        return Ok(None);
    }
    if matching_leases.len() > 1 {
        return Err(format!(
            "workspace `{}` matched multiple slot leases",
            workspace_path.display()
        ));
    }
    let lease = matching_leases
        .pop()
        .expect("matching lease count should be one");
    if lease.branch_name != current_branch {
        return Err(format!(
            "workspace `{}` is on `{}` but slot lease expects `{}`",
            workspace_path.display(),
            current_branch,
            lease.branch_name
        ));
    }
    let expected_slot_path = context.pool_root.join(&lease.slot_id);
    if !worktree_paths_match_with_runtime(runtime, &workspace_path, &expected_slot_path) {
        return Err(format!(
            "workspace `{}` is not the generated path for pool slot `{}`",
            workspace_path.display(),
            lease.slot_id
        ));
    }
    PoolSlotCleanupIdentity::new(
        &repo_root,
        &context.canonical_repo_root,
        &context.pool_root,
        &lease.slot_id,
        Path::new(&lease.worktree_path),
        &lease.branch_name,
    )
    .validate(runtime)?;
    Ok(Some(WorkspaceSlotLeaseResolution {
        context,
        lease,
        workspace_path,
    }))
}

fn load_pool_runtime_context_from_roots(
    runtime: &dyn ParallelModeRuntimePort,
    planning_authority: &dyn PlanningAuthorityPort,
    repo_root: &str,
    canonical_repo_root: &Path,
) -> Result<PoolRuntimeContext, &'static str> {
    let Some(baseline_head) = resolve_pool_baseline_head_with_runtime(runtime, repo_root) else {
        return Err("pool baseline is unavailable during inspection");
    };
    let Some(worktree_records) = load_worktree_records(runtime, repo_root) else {
        return Err("worktree list inspection failed");
    };
    let pool_root = derive_default_pool_root(canonical_repo_root);
    let runtime_projections = load_runtime_projection_snapshot(
        planning_authority,
        canonical_repo_root.to_str().unwrap_or(repo_root),
    )?;

    /*
    Context stores the raw authority projections instead of immediately reducing
    them to board rows. Distributor, supervisor detail, and pool rendering each
    need a different join shape over the same leases, sessions, and queue records.
    */
    Ok(PoolRuntimeContext {
        repo_root: repo_root.to_string(),
        canonical_repo_root: canonical_repo_root.to_path_buf(),
        pool_root,
        baseline_head,
        integration_target_proof_is_fresh: false,
        worktree_records,
        slot_leases: runtime_projections.slot_leases,
        invalid_slot_leases: runtime_projections.invalid_slot_leases,
        session_details: runtime_projections.session_details,
        task_dispatch_blocks: runtime_projections.task_dispatch_blocks,
        distributor_queue_records: runtime_projections.distributor_queue_records,
        dispatch_commands: runtime_projections.dispatch_commands,
        runtime_events: runtime_projections.runtime_events,
    })
}

/*
authority projection load 실패는 empty projection으로 접지 않는다. 손상되거나 형식이 잘못된
lease를 "lease 없음"으로 오인하면 같은 slot을 재할당할 수 있으므로 inspection과 mutation 모두
blocked 상태로 남겨 operator가 authority row를 복구하게 한다. generation이 없는 legacy row만
명시적으로 호환한다.
*/
fn load_runtime_projection_snapshot(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<PlanningAuthorityRuntimeProjectionSnapshot, &'static str> {
    let projection = planning_authority
        .load_runtime_projections(workspace_dir)
        .map_err(|_| "authority runtime projection could not be loaded")?;
    if projection
        .slot_leases
        .values()
        .any(|lease| !lease.has_valid_lease_generation())
    {
        return Err("authority runtime projection contains an invalid slot lease generation");
    }
    Ok(projection)
}

pub(super) fn ensure_normalization_recovery_authority_is_empty(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<(), String> {
    let projection = load_runtime_projection_snapshot(planning_authority, workspace_dir)
        .map_err(str::to_string)?;
    if projection.slot_leases.is_empty()
        && projection.invalid_slot_leases.is_empty()
        && projection.session_details.is_empty()
        && projection.distributor_queue_records.is_empty()
    {
        Ok(())
    } else {
        Err("normalization recovery stopped because runtime ownership appeared".to_string())
    }
}

fn load_worktree_records(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
) -> Option<Vec<GitWorktreeRecord>> {
    /*
    `git worktree list --porcelain` is the inventory source for both reconcile
    and inspection. Keeping it as an Option lets callers choose their own blocked
    board copy instead of leaking command failures through a generic error.
    */
    let worktree_output = run_command_with_runtime(
        runtime,
        "git",
        ["-C", repo_root, "worktree", "list", "--porcelain"],
        None,
    )?;
    Some(parse_worktree_records(&worktree_output))
}

pub(super) fn detect_canonical_repo_root(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Option<PathBuf> {
    planning_authority
        .resolve_authority_location(workspace_dir)
        .ok()
        .map(|location| PathBuf::from(location.canonical_repo_root))
}

pub(super) fn slot_id(slot_number: usize) -> String {
    format!("slot-{slot_number}")
}

pub(super) fn short_sha(commit_sha: &str) -> String {
    commit_sha.chars().take(7).collect::<String>()
}

pub(super) fn resolve_workspace_head_sha_with_runtime(
    runtime: &dyn ParallelModeRuntimePort,
    workspace_path: &Path,
) -> Option<String> {
    let workspace = workspace_path.display().to_string();
    run_command_with_runtime(
        runtime,
        "git",
        ["-C", workspace.as_str(), "rev-parse", "HEAD"],
        None,
    )
}

#[cfg(test)]
pub(super) fn load_pool_runtime_context(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<PoolRuntimeContext, (&'static str, &'static str)> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    load_pool_runtime_context_with_runtime(&runtime, planning_authority, workspace_dir)
}

#[cfg(test)]
pub(super) fn resolve_workspace_slot_lease(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
) -> Result<Option<WorkspaceSlotLeaseResolution>, String> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    resolve_workspace_slot_lease_with_runtime(&runtime, planning_authority, workspace_dir)
}

#[cfg(test)]
pub(super) fn resolve_workspace_head_sha(workspace_path: &Path) -> Option<String> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    resolve_workspace_head_sha_with_runtime(&runtime, workspace_path)
}

#[cfg(test)]
#[path = "pool/coverage_tests.rs"]
mod tests;
