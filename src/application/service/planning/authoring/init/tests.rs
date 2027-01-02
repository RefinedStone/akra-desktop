use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::{
    NoopPlanningAuthorityPort, PlanningAuthorityPort,
};
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit,
    PlanningTaskAuthorityCommitResult, PlanningTaskAuthoritySnapshot, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::RESULT_OUTPUT_FILE_PATH;
use crate::application::service::planning::authoring::bootstrap::{
    PlanningBootstrapMode, PlanningBootstrapService,
};
use crate::application::service::planning::runtime::validation::PlanningValidationService;
use crate::domain::planning::{
    DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH, DirectionCatalogDocument, OriginSessionKind,
    PriorityQueueService, QueueIdlePolicy, TASK_AUTHORITY_FORMAT_VERSION, TaskAcceptanceChannel,
    TaskAcceptanceCriterion, TaskActor, TaskAuthorityDocument, TaskDefinition,
    TaskMutationProvenance, TaskStatus,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn direct_simple_initialization_creates_workspace_files_and_authority() {
    let fixture = InitFixture::new("planning-init-direct-simple");

    let result = fixture
        .service
        .initialize_simple_workspace(fixture.workspace.path_str())
        .expect("simple initialization should succeed");

    assert_eq!(result.mode, PlanningBootstrapMode::Simple);
    assert_eq!(result.created_file_count, 2);
    assert_eq!(
        result.created_paths,
        vec![
            RESULT_OUTPUT_FILE_PATH.to_string(),
            DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string()
        ]
    );
    assert!(
        fixture
            .service
            .has_planning_workspace(fixture.workspace.path_str())
            .expect("workspace check should succeed")
    );
    assert!(
        fixture
            .service
            .has_planning_candidate_workspace(fixture.workspace.path_str())
            .expect("candidate workspace check should succeed")
    );
    assert!(
        fixture
            .workspace
            .path()
            .join(RESULT_OUTPUT_FILE_PATH)
            .is_file()
    );
    assert!(
        fixture
            .workspace
            .path()
            .join(DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH)
            .is_file()
    );
    let directions = fixture.direction_snapshot();
    assert_eq!(directions.directions[0].id, "general-workstream");
    assert_eq!(
        directions.queue_idle.policy,
        QueueIdlePolicy::ReviewAndEnqueue
    );
    let task_snapshot = fixture.task_snapshot();
    assert!(task_snapshot.task_authority.tasks.is_empty());
    assert!(task_snapshot.queue_projection.next_task.is_none());
}

#[test]
fn direct_initialization_rejects_existing_workspace_before_authority_seed() {
    let fixture = InitFixture::new("planning-init-existing");
    fixture.write_result_output("# Result Output\n\n- Existing contract.\n");

    let error = fixture
        .service
        .initialize_simple_workspace(fixture.workspace.path_str())
        .expect_err("existing workspace should block direct init");

    assert_eq!(
        error.to_string(),
        "planning workspace already exists; reset or reuse the existing workspace instead"
    );
    assert!(
        fixture
            .repository
            .load_direction_authority_snapshot(fixture.workspace.path_str())
            .expect("direction snapshot should load")
            .is_none()
    );
    assert!(
        fixture
            .repository
            .load_task_authority_snapshot(fixture.workspace.path_str())
            .expect("task snapshot should load")
            .is_none()
    );
}

#[test]
fn staged_simple_draft_promotion_preserves_simple_bootstrap_authority() {
    let fixture = InitFixture::new("planning-init-simple-promotion");

    let stage_result = fixture
        .service
        .stage_simple_mode_draft(fixture.workspace.path_str())
        .expect("simple draft should stage");
    assert!(stage_result.is_valid());
    assert_eq!(
        stage_result.status_text(),
        format!(
            "planning init staged / mode: simple / draft: {} / files: 2 / validation: ok",
            stage_result.draft_name
        )
    );

    let promote_result = fixture
        .service
        .promote_staged_draft(fixture.workspace.path_str(), &stage_result.draft_name)
        .expect("simple staged draft should promote");

    assert_eq!(promote_result.promoted_file_count, 2);
    assert!(promote_result.validation_report.is_valid());
    let directions = fixture.direction_snapshot();
    assert_eq!(directions.directions[0].id, "general-workstream");
    assert_eq!(
        directions.queue_idle.policy,
        QueueIdlePolicy::ReviewAndEnqueue
    );
    assert_eq!(
        directions.queue_idle.prompt_path,
        DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH
    );
    assert!(
        fixture
            .workspace
            .path()
            .join(DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH)
            .is_file()
    );
}

#[test]
fn manual_editor_session_exposes_only_result_output_and_save_revalidates_draft() {
    let fixture = InitFixture::new("planning-init-editor-save");
    let session = fixture
        .service
        .stage_manual_editor_session(fixture.workspace.path_str())
        .expect("manual editor session should stage");

    assert_eq!(session.source_planning_revision, None);
    assert_eq!(session.editable_files.len(), 1);
    assert_eq!(
        session.editable_files[0].active_path,
        RESULT_OUTPUT_FILE_PATH
    );
    let invalid_file = PlanningDraftEditorFile {
        active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
        staged_path: session.editable_files[0].staged_path.clone(),
        body: "not a heading".to_string(),
    };

    let save_result = fixture
        .service
        .save_draft_editor_files(
            fixture.workspace.path_str(),
            &session.draft_name,
            &[invalid_file],
        )
        .expect("draft save should return validation state");

    assert_eq!(save_result.draft_name, session.draft_name);
    assert!(!save_result.validation_report.is_valid());
    assert!(
        !fixture
            .workspace
            .path()
            .join(RESULT_OUTPUT_FILE_PATH)
            .exists()
    );
}

#[test]
fn invalid_manual_editor_promotion_returns_zero_without_active_write() {
    let fixture = InitFixture::new("planning-init-invalid-promotion");
    let session = fixture
        .service
        .stage_manual_editor_session(fixture.workspace.path_str())
        .expect("manual editor session should stage");
    let invalid_file = PlanningDraftEditorFile {
        active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
        staged_path: session.editable_files[0].staged_path.clone(),
        body: String::new(),
    };

    fixture
        .service
        .save_draft_editor_files(
            fixture.workspace.path_str(),
            &session.draft_name,
            &[invalid_file],
        )
        .expect("edited draft should save");
    let promote_result = fixture
        .service
        .promote_staged_draft(fixture.workspace.path_str(), &session.draft_name)
        .expect("invalid draft promotion should return validation result");

    assert_eq!(promote_result.promoted_file_count, 0);
    assert_eq!(promote_result.committed_planning_revision, None);
    assert!(!promote_result.validation_report.is_valid());
    assert!(
        !fixture
            .workspace
            .path()
            .join(RESULT_OUTPUT_FILE_PATH)
            .exists()
    );
}

#[test]
fn valid_manual_editor_promotion_writes_result_output_and_detail_authority() {
    let fixture = InitFixture::new("planning-init-valid-promotion");
    let session = fixture
        .service
        .stage_manual_editor_session(fixture.workspace.path_str())
        .expect("manual editor session should stage");
    let edited_body = "# Result Output\n\n- Use the manually edited prompt.\n";
    let edited_file = PlanningDraftEditorFile {
        active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
        staged_path: session.editable_files[0].staged_path.clone(),
        body: edited_body.to_string(),
    };

    fixture
        .service
        .save_draft_editor_files(
            fixture.workspace.path_str(),
            &session.draft_name,
            &[edited_file],
        )
        .expect("edited draft should save");
    let promote_result = fixture
        .service
        .promote_staged_draft(fixture.workspace.path_str(), &session.draft_name)
        .expect("valid draft promotion should commit active state");

    assert_eq!(promote_result.promoted_file_count, 1);
    assert!(promote_result.validation_report.is_valid());
    assert_eq!(
        promote_result.committed_planning_revision,
        Some(fixture.task_snapshot().planning_revision)
    );
    assert_eq!(
        fs::read_to_string(fixture.workspace.path().join(RESULT_OUTPUT_FILE_PATH))
            .expect("active result output should be readable"),
        edited_body
    );
    let directions = fixture.direction_snapshot();
    assert_eq!(directions.directions[0].id, "example-direction");
    assert_eq!(directions.queue_idle.policy, QueueIdlePolicy::Stop);
    assert!(fixture.task_snapshot().task_authority.tasks.is_empty());
}

#[test]
fn revision_bound_editor_promotion_rejects_stale_authority_before_active_write() {
    let fixture = InitFixture::new_sqlite("planning-init-stale-editor-promotion");
    fixture
        .service
        .initialize_simple_workspace(fixture.workspace.path_str())
        .expect("simple initialization should succeed");
    let source_planning_revision = fixture.task_snapshot().planning_revision;
    let stage = fixture
        .service
        .stage_simple_mode_draft(fixture.workspace.path_str())
        .expect("simple draft should stage");
    let session = fixture
        .service
        .load_manual_editor_session(fixture.workspace.path_str(), &stage.draft_name)
        .expect("simple editor session should load");
    let original_result_output = fixture
        .workspace_port
        .load_optional_planning_file(fixture.workspace.path_str(), RESULT_OUTPUT_FILE_PATH)
        .expect("active result output should be readable");
    let mut changed_directions = fixture.direction_snapshot();
    changed_directions.directions[0].success_criteria.clear();
    let committed_planning_revision = match fixture
        .repository
        .commit_direction_authority_snapshot(
            fixture.workspace.path_str(),
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: Some(source_planning_revision),
                directions: &changed_directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("concurrent direction mutation should commit")
    {
        PlanningTaskAuthorityCommitResult::Committed {
            planning_revision, ..
        } => planning_revision,
        PlanningTaskAuthorityCommitResult::Conflict { .. } => {
            panic!("concurrent direction mutation should not conflict")
        }
    };
    let edited_file = PlanningDraftEditorFile {
        active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
        staged_path: session.editable_files[0].staged_path.clone(),
        body: "# Result Output\n\n- Must not overwrite newer authority.\n".to_string(),
    };

    let error = fixture
        .service
        .promote_draft_editor_files_at_revision(
            fixture.workspace.path_str(),
            &session.draft_name,
            &[edited_file],
            source_planning_revision,
        )
        .expect_err("stale editor promotion should be rejected");

    assert_eq!(
        error.to_string(),
        format!(
            "planning authority changed from revision {source_planning_revision} to {committed_planning_revision}; reload and retry"
        )
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(fixture.workspace.path_str(), RESULT_OUTPUT_FILE_PATH)
            .expect("active result output should remain readable"),
        original_result_output
    );
    assert!(
        fixture.direction_snapshot().directions[0]
            .success_criteria
            .is_empty()
    );
}

#[test]
fn revision_bound_editor_promotion_requires_atomic_workspace_authority() {
    let fixture = InitFixture::new("planning-init-direct-revision-closed");
    fixture
        .service
        .initialize_simple_workspace(fixture.workspace.path_str())
        .expect("simple initialization should succeed");
    let source_planning_revision = fixture.task_snapshot().planning_revision;
    let stage = fixture
        .service
        .stage_simple_mode_draft(fixture.workspace.path_str())
        .expect("simple draft should stage");
    let session = fixture
        .service
        .load_manual_editor_session(fixture.workspace.path_str(), &stage.draft_name)
        .expect("simple editor session should load");
    let original_result_output =
        fs::read_to_string(fixture.workspace.path().join(RESULT_OUTPUT_FILE_PATH))
            .expect("active result output should be readable");
    let edited_file = PlanningDraftEditorFile {
        active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
        staged_path: session.editable_files[0].staged_path.clone(),
        body: "# Result Output\n\n- Must require transactional authority.\n".to_string(),
    };

    let error = fixture
        .service
        .promote_draft_editor_files_at_revision(
            fixture.workspace.path_str(),
            &session.draft_name,
            &[edited_file],
            source_planning_revision,
        )
        .expect_err("direct filesystem promotion should fail closed");

    assert!(error.to_string().contains("atomic workspace authority"));
    assert_eq!(
        fs::read_to_string(fixture.workspace.path().join(RESULT_OUTPUT_FILE_PATH))
            .expect("active result output should remain readable"),
        original_result_output
    );
    assert_eq!(
        fixture.task_snapshot().planning_revision,
        source_planning_revision
    );
}

#[test]
fn git_workspace_revision_bound_promotion_preserves_task_authority() {
    let fixture = InitFixture::new_sqlite("planning-init-git-sqlite-promotion");
    fixture
        .service
        .initialize_simple_workspace(fixture.workspace.path_str())
        .expect("simple initialization should succeed through SQLite");
    let (task_authority, source_planning_revision) = fixture.seed_task_with_acceptance();
    let stage = fixture
        .service
        .stage_simple_mode_draft(fixture.workspace.path_str())
        .expect("simple draft should stage through SQLite");
    let session = fixture
        .service
        .load_manual_editor_session(fixture.workspace.path_str(), &stage.draft_name)
        .expect("simple editor session should load");
    let edited_body = "# Result Output\n\n- Committed transactionally.\n";
    let edited_file = PlanningDraftEditorFile {
        active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
        staged_path: session.editable_files[0].staged_path.clone(),
        body: edited_body.to_string(),
    };

    let first = fixture
        .service
        .promote_draft_editor_files_at_revision(
            fixture.workspace.path_str(),
            &session.draft_name,
            std::slice::from_ref(&edited_file),
            source_planning_revision,
        )
        .expect("revision-bound promotion should commit");
    let first_revision = first
        .committed_planning_revision
        .expect("promotion should return the committed revision");

    assert_eq!(first.promoted_file_count, 1);
    assert!(first_revision > source_planning_revision);
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(fixture.workspace.path_str(), RESULT_OUTPUT_FILE_PATH,)
            .expect("authority result output should load")
            .as_deref(),
        Some(edited_body)
    );
    assert!(
        fixture
            .workspace_port
            .load_optional_planning_file(
                fixture.workspace.path_str(),
                DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH,
            )
            .expect("hidden prompt should load")
            .is_some()
    );
    assert!(
        !fixture
            .workspace
            .path()
            .join(RESULT_OUTPUT_FILE_PATH)
            .exists()
    );

    let second_body = "# Result Output\n\n- Committed again.\n";
    let second = fixture
        .service
        .promote_draft_editor_files_at_revision(
            fixture.workspace.path_str(),
            &session.draft_name,
            &[PlanningDraftEditorFile {
                body: second_body.to_string(),
                ..edited_file
            }],
            first_revision,
        )
        .expect("returned revision should support a second promotion");
    assert!(
        second
            .committed_planning_revision
            .expect("second promotion should return a revision")
            > first_revision
    );
    let preserved = fixture.task_snapshot();
    assert_eq!(preserved.task_authority, task_authority);
    assert_eq!(
        preserved
            .queue_projection
            .next_task
            .as_ref()
            .map(|task| task.task_id.as_str()),
        Some("task-preserved")
    );
}

#[test]
fn git_workspace_staged_promotion_preserves_task_acceptance_without_source_revision() {
    let fixture = InitFixture::new_sqlite("planning-init-staged-preserves-acceptance");
    fixture
        .service
        .initialize_simple_workspace(fixture.workspace.path_str())
        .expect("simple initialization should succeed through SQLite");
    let (task_authority, source_planning_revision) = fixture.seed_task_with_acceptance();
    let stage = fixture
        .service
        .stage_simple_mode_draft(fixture.workspace.path_str())
        .expect("simple draft should stage through SQLite");
    let edited_body =
        "# Result Output\n\n- Preserve completion criteria during staged promotion.\n";
    fixture
        .workspace_port
        .replace_planning_draft_file(
            fixture.workspace.path_str(),
            &stage.draft_name,
            RESULT_OUTPUT_FILE_PATH,
            edited_body,
        )
        .expect("staged result output should change without updating active authority");
    assert_eq!(
        fixture.task_snapshot().planning_revision,
        source_planning_revision
    );

    let promoted = fixture
        .service
        .promote_staged_draft(fixture.workspace.path_str(), &stage.draft_name)
        .expect("staged promotion without a source revision should succeed");

    assert!(promoted.validation_report.is_valid());
    assert_eq!(promoted.promoted_file_count, 2);
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(fixture.workspace.path_str(), RESULT_OUTPUT_FILE_PATH)
            .expect("promoted result output should load")
            .as_deref(),
        Some(edited_body)
    );
    let preserved = fixture.task_snapshot();
    assert_eq!(preserved.task_authority, task_authority);
    assert!(preserved.planning_revision > source_planning_revision);
    assert_eq!(
        promoted.committed_planning_revision,
        Some(preserved.planning_revision)
    );
    assert_eq!(
        preserved
            .queue_projection
            .next_task
            .as_ref()
            .map(|task| task.task_id.as_str()),
        Some("task-preserved")
    );
}

#[test]
fn git_workspace_editor_promotion_preserves_task_acceptance_without_source_revision() {
    let fixture = InitFixture::new_sqlite("planning-init-editor-preserves-acceptance");
    fixture
        .service
        .initialize_simple_workspace(fixture.workspace.path_str())
        .expect("simple initialization should succeed through SQLite");
    let (task_authority, source_planning_revision) = fixture.seed_task_with_acceptance();
    let stage = fixture
        .service
        .stage_simple_mode_draft(fixture.workspace.path_str())
        .expect("simple draft should stage through SQLite");
    let session = fixture
        .service
        .load_manual_editor_session(fixture.workspace.path_str(), &stage.draft_name)
        .expect("simple editor session should load");
    assert_eq!(session.source_planning_revision, None);
    let edited_body = "# Result Output\n\n- Preserve the user completion criteria.\n";
    let edited_file = PlanningDraftEditorFile {
        active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
        staged_path: session.editable_files[0].staged_path.clone(),
        body: edited_body.to_string(),
    };

    fixture
        .service
        .save_draft_editor_files(
            fixture.workspace.path_str(),
            &session.draft_name,
            &[edited_file],
        )
        .expect("edited draft should save");
    let promoted = fixture
        .service
        .promote_staged_draft(fixture.workspace.path_str(), &session.draft_name)
        .expect("editor promotion without a source revision should succeed");

    assert!(promoted.validation_report.is_valid());
    assert_eq!(promoted.promoted_file_count, 2);
    let preserved = fixture.task_snapshot();
    assert_eq!(preserved.task_authority, task_authority);
    assert!(preserved.planning_revision > source_planning_revision);
    assert_eq!(
        promoted.committed_planning_revision,
        Some(preserved.planning_revision)
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(fixture.workspace.path_str(), RESULT_OUTPUT_FILE_PATH)
            .expect("authority result output should load")
            .as_deref(),
        Some(edited_body)
    );
    assert_eq!(
        preserved
            .queue_projection
            .next_task
            .as_ref()
            .map(|task| task.task_id.as_str()),
        Some("task-preserved")
    );
}

struct InitFixture {
    workspace: TempPlanningWorkspace,
    repository: Arc<dyn PlanningTaskRepositoryPort>,
    workspace_port: Arc<dyn PlanningWorkspacePort>,
    service: PlanningInitService,
}

impl InitFixture {
    fn new(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new(prefix);
        let workspace_port: Arc<dyn PlanningWorkspacePort> =
            Arc::new(FilesystemPlanningWorkspaceAdapter::new());
        let repository: Arc<dyn PlanningTaskRepositoryPort> =
            Arc::new(NoopPlanningTaskRepositoryPort);
        let service = PlanningInitService::with_task_repository(
            workspace_port.clone(),
            PlanningBootstrapService::new(),
            PlanningValidationService::new(),
            repository.clone(),
            Arc::new(NoopPlanningAuthorityPort::default()),
            PriorityQueueService::new(),
        );
        Self {
            workspace,
            repository,
            workspace_port,
            service,
        }
    }

    fn new_sqlite(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new(prefix);
        let output = crate::test_utils::git_command()
            .args(["init", "-q", workspace.path_str()])
            .output()
            .expect("git fixture initialization should run");
        assert!(output.status.success());
        let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
            FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
        );
        let repository: Arc<dyn PlanningTaskRepositoryPort> = sqlite.clone();
        let authority: Arc<dyn PlanningAuthorityPort> = sqlite;
        let service = PlanningInitService::with_task_repository(
            workspace_port.clone(),
            PlanningBootstrapService::new(),
            PlanningValidationService::new(),
            repository.clone(),
            authority,
            PriorityQueueService::new(),
        );
        Self {
            workspace,
            repository,
            workspace_port,
            service,
        }
    }

    fn seed_task_with_acceptance(&self) -> (TaskAuthorityDocument, i64) {
        let initial_revision = self.task_snapshot().planning_revision;
        let task_authority = TaskAuthorityDocument {
            version: TASK_AUTHORITY_FORMAT_VERSION,
            tasks: vec![TaskDefinition {
                id: "task-preserved".to_string(),
                direction_id: "general-workstream".to_string(),
                direction_relation_note: "keeps the general workstream moving".to_string(),
                title: "Preserve this task".to_string(),
                description: "This task must survive a narrow editor promotion.".to_string(),
                status: TaskStatus::Ready,
                base_priority: 10,
                dynamic_priority_delta: 0,
                priority_reason: String::new(),
                depends_on: Vec::new(),
                blocked_by: Vec::new(),
                acceptance: vec![TaskAcceptanceCriterion {
                    id: "task-retained".to_string(),
                    scenario: "The original task stays available after promotion.".to_string(),
                    channel: TaskAcceptanceChannel::Data,
                    essential: true,
                    verification_recipe: None,
                }],
                acceptance_revision: 7,
                created_by: TaskActor::User,
                last_updated_by: TaskActor::User,
                source_turn_id: None,
                provenance: TaskMutationProvenance::new(OriginSessionKind::System),
                updated_at: "2026-07-21T00:00:00Z".to_string(),
            }],
        };
        let queue_projection = PriorityQueueService::new()
            .build_projection(&self.direction_snapshot(), &task_authority)
            .expect("task queue should build");
        let source_planning_revision = match self
            .repository
            .commit_task_authority_snapshot(
                self.workspace.path_str(),
                PlanningTaskAuthorityCommit {
                    observed_planning_revision: Some(initial_revision),
                    task_authority: &task_authority,
                    queue_projection: &queue_projection,
                },
            )
            .expect("task authority should commit")
        {
            PlanningTaskAuthorityCommitResult::Committed {
                planning_revision, ..
            } => planning_revision,
            PlanningTaskAuthorityCommitResult::Conflict { .. } => {
                panic!("task authority seed should not conflict")
            }
        };
        (task_authority, source_planning_revision)
    }

    fn write_result_output(&self, body: &str) {
        self.workspace_port
            .replace_planning_workspace_file(
                self.workspace.path_str(),
                RESULT_OUTPUT_FILE_PATH,
                Some(body),
            )
            .expect("result output should be written");
    }

    fn direction_snapshot(&self) -> DirectionCatalogDocument {
        self.repository
            .load_direction_authority_snapshot(self.workspace.path_str())
            .expect("direction snapshot should load")
            .expect("direction snapshot should exist")
            .directions
    }

    fn task_snapshot(&self) -> PlanningTaskAuthoritySnapshot {
        self.repository
            .load_task_authority_snapshot(self.workspace.path_str())
            .expect("task snapshot should load")
            .expect("task snapshot should exist")
    }
}

struct TempPlanningWorkspace {
    path: PathBuf,
    path_text: String,
}

impl TempPlanningWorkspace {
    fn new(prefix: &str) -> Self {
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
        fs::create_dir_all(&path).expect("temp planning workspace should be created");
        let path_text = path.display().to_string();
        Self { path, path_text }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn path_str(&self) -> &str {
        &self.path_text
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
