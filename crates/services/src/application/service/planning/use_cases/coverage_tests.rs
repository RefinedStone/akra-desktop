use super::*;
use crate::domain::planning::{PriorityQueueTask, TaskStatus};

#[test]
fn official_completion_failure_projection_and_repeat_detail_cover_empty_and_changed_edges() {
    let projection = PlanningRuntimeProjection::ready(
        "prompt".to_string(),
        "queue summary".to_string(),
        Some(sample_queue_head()),
    );
    let failure = official_completion_failure_projection(&projection, "   ");
    assert_eq!(
        failure.auto_follow_pause_reason(),
        Some(OFFICIAL_COMPLETION_REFRESH_FAILURE_BLOCK_REASON)
    );

    let previous = projection_with_signature(Some(7));
    let current = projection_with_signature(Some(7));
    let mut different_id = sample_handoff();
    different_id.task_id = "other-task".to_string();
    let detail = |handoff| {
        let (before, after) = (previous.queue_head(), current.queue_head());
        repeated_queue_head_detail(Some(handoff), &previous, &current, before, after)
    };
    assert!(detail(&different_id).is_none());

    let mut changed_title = sample_handoff();
    changed_title.task_title = "Changed title".to_string();
    assert!(detail(&changed_title).is_none());
}

fn sample_queue_head() -> PriorityQueueTask {
    PriorityQueueTask {
        rank: 1,
        task_id: "task-1".to_string(),
        direction_id: "direction-1".to_string(),
        direction_title: "Direction".to_string(),
        task_title: "Queue head".to_string(),
        status: TaskStatus::Ready,
        combined_priority: 80,
        updated_at: "2026-04-23T00:00:00Z".to_string(),
        rank_reasons: vec!["ready".to_string()],
    }
}

fn sample_handoff() -> PlanningTaskHandoff {
    PlanningTaskHandoff {
        task_id: "task-1".to_string(),
        task_title: "Queue head".to_string(),
        direction_id: "direction-1".to_string(),
        combined_priority: 80,
        updated_at: "2026-04-23T00:00:00Z".to_string(),
        status_label: "ready".to_string(),
    }
}

fn projection_with_signature(signature: Option<u64>) -> PlanningRuntimeProjection {
    PlanningRuntimeProjection::ready(
        "prompt".to_string(),
        "queue summary".to_string(),
        Some(sample_queue_head()),
    )
    .with_test_signatures(None, signature)
}
