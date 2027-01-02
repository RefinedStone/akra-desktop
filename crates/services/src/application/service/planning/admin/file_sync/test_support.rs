use crate::application::port::outbound::planning_authority_port::PlanningAuthorityDistributorQueueRecord;
use crate::domain::parallel_mode::{
    ParallelModeQueueItemState, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn slot_lease(
    slot_id: &str,
    task_id: &str,
    state: ParallelModeSlotLeaseState,
) -> ParallelModeSlotLeaseSnapshot {
    ParallelModeSlotLeaseSnapshot::new(
        slot_id,
        task_id,
        format!("Task {task_id}"),
        "agent-1",
        format!("akra-agent/{slot_id}/{task_id}"),
        "/tmp/worktree",
        state,
        "2026-05-12T00:00:00+00:00",
        Some("2026-05-12T00:01:00+00:00".to_string()),
    )
}

pub fn queue_record(
    queue_item_id: &str,
    task_id: &str,
    queue_state: ParallelModeQueueItemState,
) -> PlanningAuthorityDistributorQueueRecord {
    PlanningAuthorityDistributorQueueRecord {
        evidence_binding: None,
        evidence_observations: Vec::new(),
        evidence_wait: None,
        link_reference: None,
        queue_item_id: queue_item_id.to_string(),
        queue_order_key: 1,
        session_key: "slot-1@2026-05-12T00:00:00+00:00".to_string(),
        slot_id: "slot-1".to_string(),
        agent_id: "agent-1".to_string(),
        task_id: task_id.to_string(),
        task_title: format!("Task {task_id}"),
        delivery_target: None,
        source_branch: "prerelease".to_string(),
        source_base_commit_sha: "base".to_string(),
        source_commit_sha: "source".to_string(),
        branch_name: format!("akra-agent/slot-1/{task_id}"),
        worktree_path: "/tmp/worktree".to_string(),
        commit_sha: "commit".to_string(),
        original_commit_sha: None,
        planning_refresh_state: "complete".to_string(),
        integration_state: "queued".to_string(),
        integration_base_commit_sha: None,
        integration_commit_sha: None,
        conflict_files: Vec::new(),
        recovery_note: None,
        validation_summary: "validation unavailable".to_string(),
        authority_refresh_outcome: "not refreshed".to_string(),
        github_capabilities: None,
        pull_request_number: None,
        pull_request_url: None,
        queue_state,
        integration_note: "queued".to_string(),
        enqueued_at: "2026-05-12T00:00:00+00:00".to_string(),
        updated_at: "2026-05-12T00:00:00+00:00".to_string(),
        retry_attempts: 0,
        retry_not_before: None,
    }
}

pub struct TempPlanningWorkspace {
    pub path: String,
}

impl TempPlanningWorkspace {
    pub fn new(prefix: &str) -> Self {
        let path = unique_temp_path(prefix);
        fs::create_dir_all(&path).expect("temp planning workspace should be created");
        Self {
            path: path.display().to_string(),
        }
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn unique_temp_path(prefix: &str) -> std::path::PathBuf {
    crate::test_utils::install_test_runtime_roots();
    let unique_suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be valid")
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"))
}
