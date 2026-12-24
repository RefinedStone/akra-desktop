use super::PlanningAdminTaskMutationRequest;
use crate::domain::planning::{
    OriginSessionKind, TaskActor, TaskDefinition, TaskMutationProvenance, TaskStatus,
};

pub fn acceptance_criterion(scenario: &str) -> crate::domain::planning::TaskAcceptanceCriterion {
    crate::domain::planning::TaskAcceptanceCriterion {
        id: "observable-result".into(),
        scenario: scenario.into(),
        channel: crate::domain::planning::TaskAcceptanceChannel::Command,
        essential: true,
        verification_recipe: None,
    }
}

pub fn acceptance_request(
    id: &str,
    title: &str,
    acceptance: Option<Vec<crate::domain::planning::TaskAcceptanceCriterion>>,
) -> PlanningAdminTaskMutationRequest {
    let mut request: PlanningAdminTaskMutationRequest =
        serde_json::from_value(serde_json::json!({"id": id, "title": title})).unwrap();
    request.acceptance = acceptance;
    request
}

#[allow(clippy::too_many_arguments)]
pub fn task_request(
    id: &str,
    direction_id: &str,
    title: &str,
    description: &str,
    status: &str,
    base_priority: &str,
    dynamic_priority_delta: &str,
    priority_reason: &str,
    depends_on_text: &str,
    blocked_by_text: &str,
) -> PlanningAdminTaskMutationRequest {
    PlanningAdminTaskMutationRequest {
        id: id.to_string(),
        direction_id: direction_id.to_string(),
        title: title.to_string(),
        description: description.to_string(),
        acceptance: None,
        status: status.to_string(),
        base_priority: base_priority.to_string(),
        dynamic_priority_delta: dynamic_priority_delta.to_string(),
        priority_reason: priority_reason.to_string(),
        depends_on_text: depends_on_text.to_string(),
        blocked_by_text: blocked_by_text.to_string(),
        expected_planning_revision: String::new(),
    }
}

pub fn task(
    id: &str,
    direction_id: &str,
    depends_on: Vec<&str>,
    blocked_by: Vec<&str>,
) -> TaskDefinition {
    TaskDefinition {
        id: id.to_string(),
        direction_id: direction_id.to_string(),
        direction_relation_note: "relates to the direction".to_string(),
        title: format!("Task {id}"),
        description: "Do the task".to_string(),
        acceptance: Vec::new(),
        acceptance_revision: 0,
        status: TaskStatus::Ready,
        base_priority: 10,
        dynamic_priority_delta: 0,
        priority_reason: String::new(),
        depends_on: depends_on.into_iter().map(str::to_string).collect(),
        blocked_by: blocked_by.into_iter().map(str::to_string).collect(),
        created_by: TaskActor::User,
        last_updated_by: TaskActor::User,
        source_turn_id: None,
        provenance: TaskMutationProvenance::new(OriginSessionKind::System),
        updated_at: "2026-05-12T00:00:00Z".to_string(),
    }
}
