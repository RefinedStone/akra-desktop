use super::{PlanningTaskIntakeRequest, PlanningTaskIntakeService};
use crate::adapter::outbound::filesystem::planning_workspace::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_task_repository_port::NoopPlanningTaskRepositoryPort;
use crate::application::service::planning::runtime::validation::PlanningValidationService;
use crate::domain::planning::{PriorityQueueService, TaskMutationProvenance};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

// stable turn metadata를 가진 minimal intake request fixture다.
pub(super) fn request(prompt: &str) -> PlanningTaskIntakeRequest {
    PlanningTaskIntakeRequest {
        workspace_directory: "/tmp/workspace".to_string(),
        raw_prompt: prompt.to_string(),
        legacy_source_turn_id: Some("turn-1".to_string()),
        provenance: TaskMutationProvenance::default(),
        requested_direction_id: None,
        observed_planning_revision: None,
    }
}

fn intake_service() -> PlanningTaskIntakeService {
    PlanningTaskIntakeService::new(
        Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
        Arc::new(NoopPlanningTaskRepositoryPort),
        PlanningValidationService::new(),
        PriorityQueueService::new(),
    )
}

struct TempIntakeWorkspace {
    path: PathBuf,
    path_text: String,
}

impl TempIntakeWorkspace {
    fn new(prefix: &str) -> Self {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{suffix}"));
        fs::create_dir_all(&path).expect("temp intake workspace should be created");
        let path_text = path.display().to_string();
        Self { path, path_text }
    }

    fn path_str(&self) -> &str {
        &self.path_text
    }
}

impl Drop for TempIntakeWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn prepare_task_intake_rejects_blank_prompt_before_loading_workspace() {
    let error = intake_service()
        .prepare_task_intake(request(" \n\t "))
        .expect_err("blank prompt should reject before context loading");

    assert_eq!(
        error.to_string(),
        "Type a task prompt before previewing runtime intake."
    );
}

#[test]
fn prepare_and_commit_task_intake_round_trip_through_mutation_preview() {
    let workspace = TempIntakeWorkspace::new("planning-intake-round-trip");
    let service = intake_service();
    let mut intake_request = request("Ship the planning intake coverage slice");
    intake_request.workspace_directory = workspace.path_str().to_string();

    let proposal = service
        .prepare_task_intake(intake_request)
        .expect("task intake proposal should prepare");
    let commit = service
        .commit_task_intake(&proposal)
        .expect("task intake proposal should commit");

    assert_eq!(commit.committed_task_id, proposal.draft.task.id);
    assert!(commit.task_authority_committed);
    assert!(commit.committed_planning_revision > proposal.observed_planning_revision);
    assert!(commit.queue_head.is_some());
    assert!(
        proposal
            .preview_lines
            .iter()
            .any(|line| line.contains("Ship the planning intake coverage slice"))
    );
}
