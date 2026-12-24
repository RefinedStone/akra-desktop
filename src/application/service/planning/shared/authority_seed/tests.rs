use super::PlanningAuthoritySeedService;
use crate::adapter::outbound::filesystem::planning_workspace::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningDirectionAuthorityCommit,
    PlanningDirectionAuthoritySnapshot, PlanningTaskAuthorityCommit,
    PlanningTaskAuthorityCommitResult, PlanningTaskAuthoritySnapshot, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::PlanningValidationService;
use crate::domain::planning::{
    DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH, PriorityQueueService, RESULT_OUTPUT_FILE_PATH,
};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/*
 * Tests use the real filesystem workspace adapter and the noop authority
 * repository.  That combination exercises file preservation and repository
 * snapshot commits without needing a full app-server runtime.
 */
fn unique_workspace_dir(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("akra-planning-seed-{label}-{nanos}"));
    std::fs::create_dir_all(&path).expect("planning seed workspace should be created");
    path.display().to_string()
}
fn seed_service(workspace_port: Arc<dyn PlanningWorkspacePort>) -> PlanningAuthoritySeedService {
    seed_service_with_repository(workspace_port, Arc::new(NoopPlanningTaskRepositoryPort))
}
fn seed_service_with_repository(
    workspace_port: Arc<dyn PlanningWorkspacePort>,
    repository_port: Arc<dyn PlanningTaskRepositoryPort>,
) -> PlanningAuthoritySeedService {
    PlanningAuthoritySeedService::new(
        workspace_port,
        repository_port,
        PlanningValidationService::new(),
        PriorityQueueService::new(),
    )
}
#[test]
fn seeds_default_workspace_files_and_empty_task_authority() {
    // Empty workspaces should receive all three planning layers and become
    // immediately readable by runtime services.
    let workspace_dir = unique_workspace_dir("empty");
    let workspace_port = Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    let service = seed_service(workspace_port.clone());
    let outcome = service
        .ensure_default_authority(&workspace_dir)
        .expect("default seed should succeed");

    assert!(outcome.workspace_files_seeded);
    assert!(outcome.direction_authority_seeded);
    assert!(outcome.task_authority_seeded);
    let workspace = workspace_port
        .load_planning_workspace_files(&workspace_dir)
        .expect("seeded workspace should load");
    assert!(workspace.result_output_markdown.is_some());
    let directions = NoopPlanningTaskRepositoryPort
        .load_direction_authority_snapshot(&workspace_dir)
        .expect("seeded directions should load")
        .expect("seeded directions should exist")
        .directions;
    assert_eq!(directions.directions[0].id, "general-workstream");
    assert!(
        workspace_port
            .load_optional_planning_file(&workspace_dir, DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH)
            .expect("seeded prompt should load")
            .is_some()
    );
    assert!(
        workspace_port
            .load_optional_planning_file(&workspace_dir, RESULT_OUTPUT_FILE_PATH)
            .expect("seeded result output should load")
            .is_some()
    );
}
#[test]
fn preserves_existing_operator_files_while_seeding_missing_authority() {
    // Seeding may fill missing authorities in a partially initialized
    // workspace, but it must not rewrite operator-authored markdown.
    let workspace_dir = unique_workspace_dir("partial");
    let workspace_port = Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    workspace_port
        .replace_planning_workspace_file(
            &workspace_dir,
            RESULT_OUTPUT_FILE_PATH,
            Some("# Custom Result\n\n- Preserve this operator-authored instruction."),
        )
        .expect("custom result should write");
    let service = seed_service(workspace_port.clone());
    let outcome = service
        .ensure_default_authority(&workspace_dir)
        .expect("default seed should succeed");

    assert!(outcome.workspace_files_seeded);
    assert!(outcome.direction_authority_seeded);
    assert!(outcome.task_authority_seeded);
    let workspace = workspace_port
        .load_planning_workspace_files(&workspace_dir)
        .expect("seeded workspace should load");
    assert_eq!(
        workspace.result_output_markdown.as_deref(),
        Some("# Custom Result\n\n- Preserve this operator-authored instruction.")
    );
    let directions = NoopPlanningTaskRepositoryPort
        .load_direction_authority_snapshot(&workspace_dir)
        .expect("seeded directions should load")
        .expect("seeded directions should exist")
        .directions;
    assert_eq!(directions.directions[0].id, "general-workstream");
}
#[test]
fn commit_conflicts_are_reported_as_not_seeded() {
    // Startup may race another authority seeder.  Repository conflict values
    // are idempotent "someone else wrote first" outcomes, not hard errors.
    let workspace_dir = unique_workspace_dir("commit-conflict");
    let workspace_port = Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    let repository = Arc::new(ConflictPlanningTaskRepositoryPort);
    let service = seed_service_with_repository(workspace_port, repository.clone());
    let outcome = service
        .ensure_default_authority(&workspace_dir)
        .expect("conflicting seed should remain idempotent");

    assert!(outcome.workspace_files_seeded);
    assert!(!outcome.direction_authority_seeded);
    assert!(!outcome.task_authority_seeded);
    repository
        .clear_direction_authority_snapshot(&workspace_dir)
        .expect("direction clear should be a harmless no-op");
    repository
        .clear_task_authority_snapshot(&workspace_dir)
        .expect("task clear should be a harmless no-op");
}
struct ConflictPlanningTaskRepositoryPort;
impl PlanningTaskRepositoryPort for ConflictPlanningTaskRepositoryPort {
    fn load_direction_authority_snapshot(
        &self,
        _workspace_dir: &str,
    ) -> anyhow::Result<Option<PlanningDirectionAuthoritySnapshot>> {
        Ok(None)
    }
    fn commit_direction_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningDirectionAuthorityCommit<'_>,
    ) -> anyhow::Result<PlanningTaskAuthorityCommitResult> {
        Ok(conflict_commit_result())
    }
    fn clear_direction_authority_snapshot(&self, _workspace_dir: &str) -> anyhow::Result<()> {
        Ok(())
    }
    fn load_task_authority_snapshot(
        &self,
        _workspace_dir: &str,
    ) -> anyhow::Result<Option<PlanningTaskAuthoritySnapshot>> {
        Ok(None)
    }
    fn commit_task_authority_snapshot(
        &self,
        _workspace_dir: &str,
        _commit: PlanningTaskAuthorityCommit<'_>,
    ) -> anyhow::Result<PlanningTaskAuthorityCommitResult> {
        Ok(conflict_commit_result())
    }
    fn clear_task_authority_snapshot(&self, _workspace_dir: &str) -> anyhow::Result<()> {
        Ok(())
    }
}
fn conflict_commit_result() -> PlanningTaskAuthorityCommitResult {
    PlanningTaskAuthorityCommitResult::Conflict {
        observed_planning_revision: 0,
        current_planning_revision: 1,
    }
}
