use super::*;
use crate::domain::planning::{PriorityQueueTask, TaskActor, TaskDefinition, TaskStatus};

pub fn test_context(
    current_runtime_projection: PlanningRuntimeProjection,
) -> PostTurnEvaluationContext {
    PostTurnEvaluationContext {
        thread_id: "thread-1".to_string(),
        planning_workspace_directory: "/tmp/workspace".to_string(),
        latest_user_message: Some("user request".to_string()),
        latest_main_reply: Some("assistant reply".to_string()),
        previous_handoff_task: None,
        current_runtime_projection,
        parallel_mode_enabled: false,
        parallel_automation_epoch_id: Some(1),
        planning_settlement_paused: false,
        continuation_paused: false,
        can_queue_next: true,
        stop_keyword: "stop".to_string(),
        stop_keyword_matched: false,
        no_file_changes_stop_matched: false,
        mode_label: "auto-follow".to_string(),
    }
}

pub fn test_request(context: PostTurnEvaluationContext) -> PostTurnEvaluationRequest {
    let continuation_gate = crate::domain::planning::PostTurnContinuationGate::default();
    PostTurnEvaluationRequest {
        context,
        workspace_directory: "/tmp/workspace".to_string(),
        completed_turn_id: "turn-1".to_string(),
        changed_planning_file_paths: Vec::new(),
        execution_snapshot_capture: None,
        planning_worker_panel_state: PlanningWorkerPanelState::default(),
        continuation_permit: continuation_gate.capture(),
    }
}

pub fn ready_projection(queue_head: Option<PriorityQueueTask>) -> PlanningRuntimeProjection {
    PlanningRuntimeProjection::ready(
        "Planning Context".to_string(),
        "queue summary".to_string(),
        queue_head,
    )
}

pub fn queue_task() -> PriorityQueueTask {
    PriorityQueueTask {
        rank: 1,
        task_id: "task-1".to_string(),
        direction_id: "general-workstream".to_string(),
        direction_title: "General".to_string(),
        task_title: "Queue head".to_string(),
        status: TaskStatus::Ready,
        combined_priority: 80,
        updated_at: "2026-05-12T00:00:00Z".to_string(),
        rank_reasons: vec!["ready".to_string()],
    }
}

pub fn task_definition(id: &str, title: &str, status: TaskStatus) -> TaskDefinition {
    TaskDefinition {
        acceptance: Vec::new(),
        acceptance_revision: 0,
        id: id.to_string(),
        direction_id: "general-workstream".to_string(),
        direction_relation_note: "fits the general workstream".to_string(),
        title: title.to_string(),
        description: format!("Continue {title}"),
        status,
        base_priority: 80,
        dynamic_priority_delta: 0,
        priority_reason: String::new(),
        depends_on: Vec::new(),
        blocked_by: Vec::new(),
        created_by: TaskActor::User,
        last_updated_by: TaskActor::User,
        source_turn_id: None,
        provenance: Default::default(),
        updated_at: "2026-05-12T00:00:00Z".to_string(),
    }
}
