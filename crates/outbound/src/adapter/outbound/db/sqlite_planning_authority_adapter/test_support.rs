//! 계획 권한 저장소의 시험 workspace 와 최소 문서이다.
pub mod task_evidence;
use super::SqlitePlanningAuthorityAdapter;
use super::open_authority_connection;
use crate::application::port::outbound::github_automation_port::GithubRepositoryVisibility;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityDistributorDeliveryTarget, PlanningAuthorityDistributorQueueRecord,
};
use crate::domain::parallel_mode::{
    ParallelModeQueueItemState, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
};
use crate::domain::planning::{
    DirectionCatalogDocument, DirectionDefinition, DirectionState, OriginSessionKind,
    PriorityQueueProjection, QueueIdleConfig, QueueIdlePolicy, TaskActor, TaskDefinition,
    TaskMutationProvenance, TaskStatus,
};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn temp_workspace(prefix: &str) -> String {
    static WORKSPACE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    /*
     * macOS temp_dir는 물리 경로의 symlink다. SQLITE_OPEN_NOFOLLOW 연결을 위해
     * fixture 루트도 물리 경로로 정규화한다.
     */
    let physical_temp = crate::test_utils::platform_safe_temp_dir();
    let path = physical_temp.join(format!(
        "codex-exec-loop-db-{prefix}-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be valid")
            .as_nanos(),
        WORKSPACE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    // SQLite adapter가 workspace 아래에 database 파일을 열 수 있도록 directory를 먼저 만든다.
    // 실패는 테스트 환경 문제이므로 expect로 즉시 드러낸다.
    std::fs::create_dir_all(&path).expect("workspace should create");
    path.display().to_string()
}

pub fn authority_connection(workspace_dir: &str) -> rusqlite::Connection {
    let location =
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(workspace_dir)
            .expect("authority location should resolve");
    open_authority_connection(&location).expect("authority db should open")
}

pub fn slot_lease_for_task(
    slot_id: &str,
    task_id: &str,
    state: ParallelModeSlotLeaseState,
) -> ParallelModeSlotLeaseSnapshot {
    ParallelModeSlotLeaseSnapshot::new(
        slot_id,
        task_id,
        "Task One",
        "agent-1",
        format!("akra-agent/{slot_id}/{task_id}"),
        "/tmp/worktree",
        state,
        "2026-05-04T10:00:00+00:00",
        Some("2026-05-04T10:05:00+00:00".to_string()),
    )
}

pub fn queue_record_for_task(
    queue_item_id: &str,
    session_key: &str,
    task_id: &str,
) -> PlanningAuthorityDistributorQueueRecord {
    PlanningAuthorityDistributorQueueRecord {
        link_reference: None,
        queue_item_id: queue_item_id.to_string(),
        queue_order_key: 1,
        session_key: session_key.to_string(),
        slot_id: "slot-1".to_string(),
        agent_id: "agent-1".to_string(),
        task_id: task_id.to_string(),
        task_title: "Task One".to_string(),
        delivery_target: Some(PlanningAuthorityDistributorDeliveryTarget::new(
            "origin",
            "acme/widgets",
            GithubRepositoryVisibility::Private,
            "prerelease",
        )),
        source_branch: "prerelease".to_string(),
        source_base_commit_sha: "base".to_string(),
        source_commit_sha: "source".to_string(),
        evidence_binding: None,
        evidence_observations: Vec::new(),
        evidence_wait: None,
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
        queue_state: ParallelModeQueueItemState::Queued,
        integration_note: "queued".to_string(),
        enqueued_at: "2026-05-04T10:00:00+00:00".to_string(),
        updated_at: "2026-05-04T10:00:00+00:00".to_string(),
        retry_attempts: 0,
        retry_not_before: None,
    }
}

pub fn empty_test_queue_projection() -> PriorityQueueProjection {
    PriorityQueueProjection {
        next_task: None,
        active_tasks: Vec::new(),
        proposed_tasks: Vec::new(),
        skipped_tasks: Vec::new(),
    }
}

pub fn test_direction_catalog(direction_ids: &[&str]) -> DirectionCatalogDocument {
    DirectionCatalogDocument {
        version: 1,
        queue_idle: QueueIdleConfig {
            policy: QueueIdlePolicy::Stop,
            prompt_path: String::new(),
        },
        directions: direction_ids
            .iter()
            .map(|direction_id| DirectionDefinition {
                id: (*direction_id).to_string(),
                title: format!("Direction {direction_id}"),
                summary: "test direction".to_string(),
                success_criteria: vec!["done".to_string()],
                scope_hints: Vec::new(),
                detail_doc_path: String::new(),
                state: DirectionState::Active,
            })
            .collect(),
    }
}

pub fn authority_task(task_id: &str, direction_id: &str) -> TaskDefinition {
    TaskDefinition {
        acceptance: Vec::new(),
        acceptance_revision: 0,
        id: task_id.to_string(),
        direction_id: direction_id.to_string(),
        direction_relation_note: "test direction relation".to_string(),
        title: format!("Task {task_id}"),
        description: "authority fence test task".to_string(),
        status: TaskStatus::Ready,
        base_priority: 50,
        dynamic_priority_delta: 0,
        priority_reason: String::new(),
        depends_on: Vec::new(),
        blocked_by: Vec::new(),
        created_by: TaskActor::User,
        last_updated_by: TaskActor::User,
        source_turn_id: None,
        provenance: TaskMutationProvenance::new(OriginSessionKind::System),
        updated_at: "2026-05-07T09:00:00Z".to_string(),
    }
}
