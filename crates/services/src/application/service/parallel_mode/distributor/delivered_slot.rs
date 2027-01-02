//! 맡긴 일은 PR 을 열면 kernel 의 몫이 끝난다 (plan 65 C5, #4450). 시도 하나는 한 번만 돌고, 고치는 일은 새 slot 의 새
//! 시도이고, `integrate` 허가도 없다. 그래서 PR 이 장부에 적힌 뒤에는 slot 을 다시 쓰는 곳이 없다. 여기서 돌려준다.
use super::*;
use crate::diagnostics::event_log;

/// 배달은 멈췄고 PR 은 적혀 있다. 통합 커밋이 있으면 통합하던 줄이므로 기존 복구가 맡는다.
pub(super) fn is_delivered_handed_work(
    authority: &dyn PlanningAuthorityPort,
    repo_root: &str,
    record: &ParallelModeDistributorQueueRecord,
) -> bool {
    record.queue_state == ParallelModeQueueItemState::Blocked
        && record.pull_request_number.is_some()
        && record.integration_commit_sha.is_none()
        && authority
            .handed_work_for_task(repo_root, &record.task_id)
            .is_ok_and(|work| work.is_some())
}

impl ParallelModeDistributorService {
    /// 돌려주었으면 `true` 이다. 배달한 커밋이 그 PR 의 head 인지 읽지 못하면 slot 을 그대로 둔다.
    pub(super) fn return_delivered_handed_slot(
        &self,
        context: &PoolRuntimeContext,
        lease: Option<&ParallelModeSlotLeaseSnapshot>,
        record: &mut ParallelModeDistributorQueueRecord,
        integration_target_oid: &str,
    ) -> Result<bool, String> {
        let authority = self.planning_authority.as_ref();
        let runtime = self.parallel_runtime.as_ref();
        // URL 은 저장소와 번호를 함께 말한다. PR 의 head 는 원격 브랜치가 지워진 뒤에도 남는다.
        if !is_delivered_handed_work(authority, &context.repo_root, record)
            || !self
                .inspect_recorded_pull_request(&context.repo_root, record)
                .is_some_and(|pull| {
                    Some(&pull.url) == record.pull_request_url.as_ref()
                        && pull.head_commit_sha == Some(record.effective_source_commit_sha())
                })
        {
            return Ok(false);
        }
        if let Some(lease) = lease {
            let lock = acquire_pool_mutation_lock(authority, runtime, &context.repo_root)?;
            // PR 을 읽는 사이에 다른 처리자가 이 slot 을 돌려주고 새 일에 주었을 수 있다. 그러면 Git 을 부르지 않는다.
            if !authority
                .load_runtime_projections(&context.repo_root)
                .is_ok_and(|now| {
                    now.slot_leases
                        .get(&lease.slot_id)
                        .is_some_and(|current| current.same_generation_as(lease))
                })
            {
                return Ok(false);
            }
            let slot = lease.worktree_path.as_str();
            // 앞의 시도가 lease 를 지우기 전에 끊기면 작업 폴더만 돌아가 있다. 브랜치로 되돌리고 처음부터 다시 한다.
            if current_branch_name(runtime, Path::new(slot)).as_deref() == Some("HEAD")
                && branch_is_integrated_into(runtime, slot, "HEAD", integration_target_oid)
                && runtime.ensure_git_execution_safe(Path::new(slot)).is_ok()
            {
                let checkout = ["-C", slot, "checkout", "-q", &lease.branch_name];
                command_succeeds_with_runtime(runtime, "git", checkout);
            }
            if let Err(cause) = cleanup_slot_to_ref_locked(
                authority,
                runtime,
                &PoolSlotCleanupIdentity::new(
                    &context.repo_root,
                    &context.canonical_repo_root,
                    &context.pool_root,
                    &lease.slot_id,
                    Path::new(slot),
                    &lease.branch_name,
                ),
                integration_target_oid,
                PoolSlotCleanupLeaseAuthority::DeliveredPullRequest(lease),
                &lock,
            ) {
                // 저장하지 않은 변경이 남은 slot 이다. 다음 확인에서 다시 본다.
                event_log::emit_lazy(
                    "parallel_delivered_slot_preserved",
                    || serde_json::json!({"slot_id": lease.slot_id, "task_id": lease.task_id, "detail": cause}),
                );
                return Ok(false);
            }
        }
        record.queue_state = ParallelModeQueueItemState::Done;
        record.integration_note = format!(
            "delivered as pull request #{}, which this kernel does not merge; the slot returned to idle",
            record.pull_request_number.unwrap_or_default()
        );
        record.recovery_note = Some(record.integration_note.clone());
        record.updated_at = current_timestamp();
        write_distributor_queue_record(
            authority,
            runtime,
            &context.repo_root,
            &context.pool_root,
            record,
        )?;
        Ok(true)
    }
}
