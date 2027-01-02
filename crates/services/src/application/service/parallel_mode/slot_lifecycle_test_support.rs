//! 시험이 배송을 거치지 않고 슬롯의 상태를 옮긴다. 제품은 `distributor/delivery.rs` 와 `pool/cleanup.rs` 에서 슬롯을 정리한다.

use super::*;
use crate::domain::parallel_mode::{ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState};

impl ParallelModeService {
    /*
    CleanupPending은 "agent 작업은 끝났고 branch가 baseline에 통합되었지만, 아직 slot
    worktree를 idle baseline으로 되돌리지 않았다"는 중간 상태다. 이 함수는 Running 상태에서만
    진입하게 하고, branch가 `POOL_BASELINE_BRANCH`에 통합되었는지 확인한 뒤 lease와 session
    detail을 함께 갱신한다.

    이 확인 없이 cleanup pending으로 넘기면 distributor가 아직 통합하지 않은 변경을 slot
    cleanup이 삭제할 수 있다. 그래서 branch ancestry 검사는 데이터 보존을 위한 핵심 안전
    장치다.
    */
    pub fn mark_slot_cleanup_pending(
        &self,
        workspace_dir: &str,
        slot_id: &str,
        agent_id: &str,
    ) -> Result<ParallelModeSlotLeaseSnapshot, String> {
        let mutation_lock = acquire_pool_mutation_lock(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            workspace_dir,
        )?;
        self.mark_slot_cleanup_pending_locked(workspace_dir, slot_id, agent_id, &mutation_lock)
    }

    fn mark_slot_cleanup_pending_locked(
        &self,
        workspace_dir: &str,
        slot_id: &str,
        agent_id: &str,
        mutation_lock: &super::PoolMutationLock,
    ) -> Result<ParallelModeSlotLeaseSnapshot, String> {
        let context = load_pool_runtime_context_with_runtime(
            self.parallel_runtime.as_ref(),
            self.planning_authority.as_ref(),
            workspace_dir,
        )
        .map_err(|(_, detail)| detail.to_string())?;
        mutation_lock.verify_pool_root(&context.pool_root)?;
        let mut lease = context
            .slot_leases
            .get(slot_id)
            .cloned()
            .ok_or_else(|| format!("slot `{slot_id}` does not have an active lease"))?;

        if self
            .planning_authority
            .worker_task_requires_preservation(&context.repo_root, &lease.task_id)
            .map_err(|_| "waiting worker state could not be checked".to_string())?
        {
            return Err(
                "awaiting-user or uncertain continuation workspace must be preserved".into(),
            );
        }

        // cleanup 요청도 agent 소유권을 확인한다. 다른 agent가 slot_id만 알고 cleanup을
        // 요청하면 아직 실행 중인 작업을 회수할 수 있기 때문이다.
        if lease.agent_id != agent_id {
            return Err(format!(
                "slot `{slot_id}` is leased by `{}` instead of `{agent_id}`",
                lease.agent_id
            ));
        }

        // Leased 상태는 아직 TurnStarted가 오지 않은 시작 전 구간이다. 여기서 cleanup pending
        // 으로 넘기면 failed-start release 경로가 branch를 안전하게 제거할 기회를 잃는다.
        if lease.state == ParallelModeSlotLeaseState::Leased {
            return Err(format!(
                "slot `{slot_id}` has not entered running state yet",
            ));
        }

        // 이미 cleanup pending이면 idempotent 성공으로 처리해 supervisor 재시도와 사용자
        // refresh가 같은 상태를 반복 요청해도 오류로 번지지 않게 한다.
        if lease.state == ParallelModeSlotLeaseState::CleanupPending {
            return Ok(lease);
        }

        if current_branch_name(
            self.parallel_runtime.as_ref(),
            Path::new(&lease.worktree_path),
        )
        .as_deref()
            != Some(lease.branch_name.as_str())
        {
            return Err(format!(
                "slot `{slot_id}` is no longer checked out to `{}`",
                lease.branch_name
            ));
        }

        // cleanup은 slot worktree를 baseline으로 되돌리는 파괴적 작업을 준비한다. branch가
        // baseline에 통합됐다는 증거가 없으면 여기서 멈춰 변경 손실을 막는다.
        let integration_target_oid = self
            .fetch_fresh_pool_integration_target(&context.repo_root)?
            .commit_sha;
        if !branch_is_integrated_into(
            self.parallel_runtime.as_ref(),
            &context.repo_root,
            &lease.branch_name,
            &integration_target_oid,
        ) {
            return Err(format!(
                "slot `{slot_id}` branch `{}` is not integrated into `{}` yet",
                lease.branch_name,
                pool_baseline_branch_for_repo(self.parallel_runtime.as_ref(), &context.repo_root)
            ));
        }

        let previous_lease = lease.clone();
        lease.state = ParallelModeSlotLeaseState::CleanupPending;
        transition_slot_lease(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            &context.repo_root,
            &context.pool_root,
            &previous_lease,
            &lease,
        )?;

        // detail 갱신은 supervisor board의 설명을 맞추기 위한 projection이다. lease 전이
        // 성공을 기준으로 cleanup worker가 다음 단계를 진행할 수 있다.
        let _ = record_cleanup_pending_session_detail(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            &context.repo_root,
            &context.pool_root,
            &lease,
        );
        Ok(lease)
    }

    /*
    이 함수는 distributor나 후속 정리 경로가 "지금 cleanup pending으로 넘겨도 되는가"를
    workspace 기준으로 확인하는 안전 래퍼이다. 이미 CleanupPending이면 그대로 Some을 반환하고,
    Running이면서 branch가 baseline에 통합된 경우에만 `mark_slot_cleanup_pending`으로 전이한다.
    아직 통합되지 않았으면 None을 반환해 slot을 Running으로 유지한다.
    */
    // 통합이 끝난 slot을 cleanup 가능한 상태로 전이할지 workspace 기준으로 판단한다.
    pub fn mark_workspace_slot_cleanup_pending_if_ready(
        &self,
        // cleanup pending 후보가 되는 slot workspace이다.
        workspace_dir: &str,
    ) -> Result<Option<ParallelModeSlotLeaseSnapshot>, String> {
        let mutation_lock = acquire_pool_mutation_lock(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            workspace_dir,
        )?;
        /*
        cleanup pending은 "agent branch의 산출물이 baseline으로 통합되었고 이제 slot을
        idle baseline으로 되돌릴 수 있다"는 lease 상태이다. 이 함수는 workspace만 아는 호출자를
        위해 lease resolution, state guard, branch merge 여부 확인을 한 번에 수행한다.
        */
        // workspace가 slot lease로 해석되지 않으면 cleanup lifecycle 대상이 아니므로 None이다.
        let Some(resolution) = resolve_workspace_slot_lease_with_runtime(
            self.parallel_runtime.as_ref(),
            self.planning_authority.as_ref(),
            workspace_dir,
        )?
        else {
            return Ok(None);
        };
        if self
            .planning_authority
            .worker_task_requires_preservation(
                &resolution.context.repo_root,
                &resolution.lease.task_id,
            )
            .map_err(|_| "waiting worker state could not be checked".to_string())?
        {
            return Ok(None);
        }
        // 이미 CleanupPending이면 이 함수는 멱등적으로 현재 lease snapshot을 그대로 돌려준다.
        if resolution.lease.state == ParallelModeSlotLeaseState::CleanupPending {
            return Ok(Some(resolution.lease));
        }
        // Running이 아닌 다른 상태는 cleanup pending으로 바로 갈 수 없는 lifecycle 상태이다.
        if resolution.lease.state != ParallelModeSlotLeaseState::Running {
            return Ok(None);
        }
        // agent branch가 baseline에 통합되기 전에는 worktree를 정리하면 산출물을 잃을 수 있다.
        let integration_target_oid = self
            .fetch_fresh_pool_integration_target(&resolution.context.repo_root)?
            .commit_sha;
        if !branch_is_integrated_into(
            self.parallel_runtime.as_ref(),
            &resolution.context.repo_root,
            &resolution.lease.branch_name,
            &integration_target_oid,
        ) {
            return Ok(None);
        }

        /*
        branch merge 여부를 확인한 뒤에는 slot lifecycle의 canonical 전이 함수를
        호출한다. completion.rs가 lease 파일을 직접 수정하지 않고 `mark_slot_cleanup_pending`을
        재사용하는 이유는 session history, pool board projection, lease mirror 갱신 규칙이
        slot lifecycle 모듈에 모여 있기 때문이다.
        */
        self.mark_slot_cleanup_pending_locked(
            workspace_dir,
            &resolution.lease.slot_id,
            &resolution.lease.agent_id,
            &mutation_lock,
        )
        // lifecycle helper의 성공 snapshot을 Option으로 감싸 workspace 기반 facade 계약에 맞춘다.
        .map(Some)
    }

    /*
    cleanup pending 상태의 slot을 실제 idle pool로 반환하는 workspace 기반 경로이다.
    distributor delivery가 integration과 push까지 마친 뒤 호출하거나, recovery가 이미 통합된 branch를
    발견했을 때 사용한다. cleanup 성공 후 cleaned session detail을 남겨 completion feed와
    supervisor detail이 "slot returned to idle"까지 보여 줄 수 있게 한다.
    */
    // CleanupPending slot을 실제로 idle baseline 상태로 되돌린다.
    pub fn cleanup_workspace_slot_if_pending(
        &self,
        // cleanup을 시도할 slot workspace이다.
        workspace_dir: &str,
    ) -> Result<Option<ParallelModeSlotLeaseSnapshot>, String> {
        let mutation_lock = acquire_pool_mutation_lock(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            workspace_dir,
        )?;
        /*
        실제 cleanup은 destructive에 가까운 작업이다. slot worktree를 baseline으로
        reset하고 lease를 idle로 되돌리는 단계이므로, 이 함수는 반드시 CleanupPending 상태에서만
        움직인다. Running 상태를 여기서 cleanup하면 아직 통합되지 않은 agent 작업을 잃을 수
        있다.
        */
        // cleanup은 authority projection에 등록된 slot에서만 수행한다.
        let Some(resolution) = resolve_workspace_slot_lease_with_runtime(
            self.parallel_runtime.as_ref(),
            self.planning_authority.as_ref(),
            workspace_dir,
        )?
        else {
            return Ok(None);
        };
        mutation_lock.verify_pool_root(&resolution.context.pool_root)?;
        if self
            .planning_authority
            .worker_task_requires_preservation(
                &resolution.context.repo_root,
                &resolution.lease.task_id,
            )
            .map_err(|_| "waiting worker state could not be checked".to_string())?
        {
            return Ok(None);
        }
        // CleanupPending이 아니면 slot 정리를 실행하지 않는다.
        // 이 guard가 Running 작업의 worktree reset을 막는 마지막 방어선이다.
        if resolution.lease.state != ParallelModeSlotLeaseState::CleanupPending {
            return Ok(None);
        }
        self.parallel_runtime
            .ensure_git_execution_safe(&resolution.workspace_path)
            .map_err(|error| format!("slot cleanup blocked: {error}"))?;

        /*
        `cleanup_slot`은 git worktree와 authority-backed lease 상태를 함께 정리하는
        낮은 수준의 pool 작업이다. 여기서 false를 오류로 승격하는 이유는 cleanup 실패가
        queue delivery 성공 후 slot 재사용을 막는 운영 문제이기 때문이다. 성공하지 못했는데
        Some을 반환하면 supervisor가 slot을 재사용 가능하다고 오해할 수 있다.
        */
        // pool helper가 false를 돌려주면 baseline reset 또는 lease 정리가 실패한 것이다.
        // caller가 slot을 재사용하지 않도록 오류로 승격한다.
        let integration_target_oid = self
            .fetch_fresh_pool_integration_target(&resolution.context.repo_root)?
            .commit_sha;
        if let Err(cause) = cleanup_slot_to_ref_locked(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            &PoolSlotCleanupIdentity::new(
                &resolution.context.repo_root,
                &resolution.context.canonical_repo_root,
                &resolution.context.pool_root,
                &resolution.lease.slot_id,
                &resolution.workspace_path,
                &resolution.lease.branch_name,
            ),
            &integration_target_oid,
            PoolSlotCleanupLeaseAuthority::CleanupPending(&resolution.lease),
            &mutation_lock,
        ) {
            return Err(format!(
                "slot `{}` could not be reset to `{}` after successful completion: {cause}",
                resolution.lease.slot_id,
                pool_baseline_branch_for_repo(
                    self.parallel_runtime.as_ref(),
                    &resolution.context.repo_root,
                )
            ));
        }
        // cleanup 성공 후 session detail에도 cleaned 이벤트를 남긴다.
        // 이 기록은 관찰용이므로 실패해도 이미 완료된 slot reset을 되돌리지 않는다.
        let _ = record_cleaned_session_detail(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            &resolution.context.repo_root,
            &resolution.context.pool_root,
            &resolution.lease,
        );
        /*
        cleaned detail 기록은 best-effort이다. slot cleanup 자체가 성공했다면 pool은
        이미 idle로 돌아갔으므로, history 기록 실패 때문에 운영 동작을 실패로 되돌리지 않는다.
        대신 성공한 lease snapshot을 반환해 caller가 cleanup 완료를 기준으로 다음 queue item을
        진행할 수 있게 한다.
        */

        // cleanup이 끝난 slot lease snapshot을 반환해 caller가 완료 notice나 다음 queue tick을 만들 수 있게 한다.
        Ok(Some(resolution.lease))
    }

    /*
    refresh order 예약은 official completion worker가 시작되기 전에 순번을 고정하는 경로다. slot
    workspace가 Running lease에 연결되어 있을 때만 예약하며, 일반 workspace나 아직 실행되지 않은
    lease에서는 None을 반환한다. 이렇게 해야 여러 hidden worker가 거의 동시에 시작되어도 planning
    ledger refresh 순서가 뒤섞이지 않는다.
    */
    pub fn reserve_workspace_official_completion_refresh_order(
        &self,
        workspace_dir: &str,
    ) -> Result<Option<u64>, String> {
        let mutation_lock = acquire_pool_mutation_lock(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            workspace_dir,
        )?;
        let Some(resolution) = resolve_workspace_slot_lease_with_runtime(
            self.parallel_runtime.as_ref(),
            self.planning_authority.as_ref(),
            workspace_dir,
        )?
        else {
            return Ok(None);
        };
        mutation_lock.verify_pool_root(&resolution.context.pool_root)?;
        if resolution.lease.state != ParallelModeSlotLeaseState::Running {
            return Ok(None);
        }

        self.planning_authority
            .reserve_next_official_refresh_order(&resolution.lease.worktree_path)
            .map(Some)
            .map_err(|error| error.to_string())
    }
}
