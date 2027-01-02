use super::*;

pub const POOL_BASELINE_BRANCH: &str = "prerelease";

pub fn lease(
    slot_id: &str,
    task_id: &str,
    state: ParallelModeSlotLeaseState,
    leased_at: &str,
) -> ParallelModeSlotLeaseSnapshot {
    ParallelModeSlotLeaseSnapshot::new(
        slot_id,
        task_id,
        format!("Task {task_id}"),
        format!("agent-{task_id}"),
        format!("akra-agent/{slot_id}/{task_id}"),
        format!("/tmp/{slot_id}"),
        state,
        leased_at,
        None,
    )
}

pub fn queue_record(
    queue_item_id: &str,
    slot_id: &str,
    task_id: &str,
) -> PlanningAuthorityDistributorQueueRecord {
    PlanningAuthorityDistributorQueueRecord {
        evidence_binding: None,
        evidence_observations: Vec::new(),
        evidence_wait: None,
        link_reference: None,
        queue_item_id: queue_item_id.to_string(),
        queue_order_key: 1,
        session_key: format!("{slot_id}@2026-05-23T00:00:00Z"),
        slot_id: slot_id.to_string(),
        agent_id: format!("agent-{task_id}"),
        task_id: task_id.to_string(),
        task_title: format!("Task {task_id}"),
        delivery_target: None,
        source_branch: POOL_BASELINE_BRANCH.to_string(),
        source_base_commit_sha: "base".to_string(),
        source_commit_sha: "abcdef1234567890".to_string(),
        branch_name: format!("akra-agent/{slot_id}/{task_id}"),
        worktree_path: format!("/tmp/{slot_id}"),
        commit_sha: "abcdef1234567890".to_string(),
        original_commit_sha: None,
        planning_refresh_state: "done".to_string(),
        integration_state: "queued".to_string(),
        integration_base_commit_sha: None,
        integration_commit_sha: None,
        conflict_files: Vec::new(),
        recovery_note: None,
        validation_summary: "validation".to_string(),
        authority_refresh_outcome: "authority".to_string(),
        github_capabilities: None,
        pull_request_number: None,
        pull_request_url: None,
        queue_state: crate::domain::parallel_mode::ParallelModeQueueItemState::Queued,
        integration_note: "queued".to_string(),
        enqueued_at: "2026-05-23T00:00:00Z".to_string(),
        updated_at: "2026-05-23T00:00:00Z".to_string(),
        retry_attempts: 0,
        retry_not_before: None,
    }
}

pub fn reset_report_for_slots(slot_ids: &[&str]) -> ParallelModePoolResetReport {
    let mut report = ParallelModePoolResetReport::new(
        ParallelModePoolResetRunId::new("test-reset"),
        ParallelModePoolResetPolicy::ProtectLive,
    );
    for slot_id in slot_ids {
        report
            .slot_reports
            .push(ParallelModePoolResetSlotReport::new(
                *slot_id,
                ParallelModePoolResetSlotAction::Reset,
                ParallelModePoolResetSlotOutcome::Succeeded,
                "reset",
            ));
    }
    report
}
