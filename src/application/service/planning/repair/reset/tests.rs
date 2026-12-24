use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::{
    NoopPlanningAuthorityPort, PlanningAuthorityDocumentCommit, PlanningAuthorityPort,
};
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit,
    PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_workspace_port::{
    PlanningDraftFileRecord, PlanningWorkspacePort,
};
use crate::application::service::planning::authoring::bootstrap::{
    PlanningBootstrapArtifacts, PlanningBootstrapMode, PlanningBootstrapService,
};
use crate::application::service::planning::authoring::init::PlanningInitService;
use crate::application::service::planning::runtime::validation::PlanningValidationService;
use crate::domain::parallel_mode::{
    ParallelModeDispatchBlockReason, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
    ParallelModeTaskDispatchBlockSnapshot,
};
use crate::domain::planning::{
    DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH, DirectionCatalogDocument, DirectionDefinition,
    DirectionState, OriginSessionKind, PLANNING_DIRECTION_DOCS_DIRECTORY,
    PLANNING_DRAFTS_DIRECTORY, PLANNING_FORMAT_VERSION, PLANNING_PROMPTS_DIRECTORY,
    PLANNING_REJECTED_DIRECTORY, PlanningResetRequest, PlanningResetTarget, PriorityQueueService,
    QueueIdleConfig, QueueIdlePolicy, RESULT_OUTPUT_FILE_PATH, TaskActor, TaskAuthorityDocument,
    TaskDefinition, TaskMutationProvenance, TaskStatus,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn reset_workspace_rejects_missing_active_workspace() {
    let fixture = ResetFixture::new("missing-workspace");

    let error = fixture
        .service
        .reset_workspace(
            fixture.workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Queue, true),
        )
        .expect_err("reset should not bootstrap a missing workspace");

    assert_eq!(
        error.to_string(),
        "planning workspace is unavailable; initialize planning first"
    );
}

#[test]
fn unconfirmed_directions_and_all_resets_change_nothing() {
    let fixture = ResetFixture::new("unconfirmed-reset");
    fixture.write_result_output("# Result Output\n\n- Keep the operator contract.\n");

    for target in [PlanningResetTarget::Directions, PlanningResetTarget::All] {
        let error = fixture
            .service
            .reset_workspace(
                fixture.workspace.path_str(),
                PlanningResetRequest::new(target, false),
            )
            .expect_err("an unconfirmed destructive reset must be refused");
        assert_eq!(
            error.to_string(),
            format!(
                "reset {} needs explicit confirmation; nothing was changed",
                target.label()
            )
        );
    }
    assert_eq!(
        fs::read_to_string(fixture.workspace.path().join(RESULT_OUTPUT_FILE_PATH))
            .expect("result output should stay readable"),
        "# Result Output\n\n- Keep the operator contract.\n"
    );
}

#[test]
fn queue_reset_fails_closed_when_direction_context_is_missing() {
    let fixture = ResetFixture::new("queue-clear-missing-context");
    fixture.write_result_output("# Result Output\n\n- Keep the operator contract.\n");
    let directions = direction_catalog(vec![direction("active-direction", DirectionState::Active)]);
    fixture.seed_task_authority(
        &directions,
        TaskAuthorityDocument {
            version: PLANNING_FORMAT_VERSION,
            tasks: vec![task("live-task", "active-direction", TaskStatus::Ready)],
        },
    );

    let error = fixture
        .service
        .reset_workspace(
            fixture.workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Queue, true),
        )
        .expect_err("queue reset must not clear authority without direction context");

    assert_eq!(
        error.to_string(),
        "planning reset requires complete direction and result-output authority"
    );
    let persisted = fixture
        .repository
        .load_task_authority_snapshot(fixture.workspace.path_str())
        .expect("task authority snapshot should load")
        .expect("task authority must remain present");
    assert_eq!(persisted.task_authority.tasks[0].id, "live-task");
}

#[test]
fn queue_reset_replaces_tasks_with_bootstrap_empty_authority_when_context_is_valid() {
    let fixture = ResetFixture::new("queue-reset-empty-authority");
    let bootstrap = fixture.bootstrap_artifacts();
    fixture.write_result_output(&bootstrap.result_output_markdown);
    fixture.seed_direction_authority(&bootstrap.directions);
    fixture.seed_task_authority(
        &bootstrap.directions,
        TaskAuthorityDocument {
            version: PLANNING_FORMAT_VERSION,
            tasks: vec![task("queued-task", "general-workstream", TaskStatus::Ready)],
        },
    );

    fixture
        .service
        .reset_workspace(
            fixture.workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Queue, true),
        )
        .expect("queue reset should commit the bootstrap empty task authority");

    let snapshot = fixture
        .repository
        .load_task_authority_snapshot(fixture.workspace.path_str())
        .expect("task authority snapshot should load")
        .expect("queue reset should keep a task authority snapshot");
    assert!(snapshot.task_authority.tasks.is_empty());
    assert!(snapshot.queue_projection.next_task.is_none());
}

#[test]
fn directions_reset_is_blocked_by_live_tasks_with_bounded_summary() {
    let fixture = ResetFixture::new("directions-reset-live-tasks");
    let directions = direction_catalog(vec![direction("active-direction", DirectionState::Active)]);
    fixture.write_result_output("# Result Output\n\n- Keep the operator contract.\n");
    fixture.seed_direction_authority(&directions);
    fixture.seed_task_authority(
        &directions,
        TaskAuthorityDocument {
            version: PLANNING_FORMAT_VERSION,
            tasks: vec![
                task("task-a", "active-direction", TaskStatus::Ready),
                task("task-b", "active-direction", TaskStatus::InProgress),
                task("task-c", "active-direction", TaskStatus::Blocked),
                task("task-d", "active-direction", TaskStatus::Proposed),
            ],
        },
    );

    let error = fixture
        .service
        .reset_workspace(
            fixture.workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Directions, true),
        )
        .expect_err("directions reset should reject live task authority");

    assert_eq!(
        error.to_string(),
        "planning directions reset is blocked by live tasks: task-a(ready), task-b(in_progress), task-c(blocked) (+1 more); use reset all to replace the full workspace instead"
    );
}

#[test]
fn directions_reset_rewrites_prompt_side_artifacts_and_empty_direction_authority() {
    let fixture = ResetFixture::new("directions-reset-safe");
    let bootstrap = fixture.bootstrap_artifacts();
    fixture.write_result_output(&bootstrap.result_output_markdown);
    fixture.seed_direction_authority(&direction_catalog(vec![direction(
        "old-direction",
        DirectionState::Active,
    )]));
    fixture.seed_task_authority(
        &bootstrap.directions,
        TaskAuthorityDocument {
            version: PLANNING_FORMAT_VERSION,
            tasks: Vec::new(),
        },
    );
    fixture.create_file(
        Path::new(PLANNING_DIRECTION_DOCS_DIRECTORY).join("old.md"),
        "old direction detail",
    );
    fixture.create_file(
        Path::new(PLANNING_PROMPTS_DIRECTORY).join("old.md"),
        "old prompt",
    );

    let result = fixture
        .service
        .reset_workspace(
            fixture.workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Directions, true),
        )
        .expect("safe directions reset should succeed");

    assert_eq!(result.target, PlanningResetTarget::Directions);
    assert_eq!(
        result.rewritten_paths,
        vec![DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string()]
    );
    assert_eq!(
        result.removed_paths,
        removed_path_strings(RESET_DIRECTIONS_REMOVED_PATHS)
    );
    assert!(
        !fixture
            .workspace
            .path()
            .join(PLANNING_DIRECTION_DOCS_DIRECTORY)
            .exists()
    );
    assert!(
        fixture
            .workspace
            .path()
            .join(DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH)
            .is_file()
    );
    let direction_snapshot = fixture
        .repository
        .load_direction_authority_snapshot(fixture.workspace.path_str())
        .expect("direction authority should load")
        .expect("directions reset should commit direction authority");
    assert_eq!(direction_snapshot.directions, bootstrap.directions);
}

#[test]
fn all_reset_replaces_result_output_and_removes_generated_artifacts() {
    let fixture = ResetFixture::new("all-reset");
    let bootstrap = fixture.bootstrap_artifacts();
    fixture.write_result_output("# Result Output\n\n- Old instructions.\n");
    fixture.seed_direction_authority(&direction_catalog(vec![direction(
        "old-direction",
        DirectionState::Active,
    )]));
    fixture.seed_task_authority(
        &direction_catalog(vec![direction("old-direction", DirectionState::Active)]),
        TaskAuthorityDocument {
            version: PLANNING_FORMAT_VERSION,
            tasks: vec![task("old-task", "old-direction", TaskStatus::Ready)],
        },
    );
    fixture.create_file(
        Path::new(PLANNING_DRAFTS_DIRECTORY)
            .join("stale")
            .join("draft.md"),
        "stale draft",
    );
    fixture.create_file(
        Path::new(PLANNING_REJECTED_DIRECTORY)
            .join("stale")
            .join("rejected.md"),
        "stale rejected file",
    );

    let result = fixture
        .service
        .reset_workspace(
            fixture.workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::All, true),
        )
        .expect("all reset should replace the full planning scaffold");

    assert_eq!(result.target, PlanningResetTarget::All);
    assert_eq!(
        result.rewritten_paths,
        vec![
            RESULT_OUTPUT_FILE_PATH.to_string(),
            DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string()
        ]
    );
    assert_eq!(result.removed_paths, reset_all_removed_path_strings());
    assert_eq!(
        fs::read_to_string(fixture.workspace.path().join(RESULT_OUTPUT_FILE_PATH))
            .expect("result output should be readable"),
        bootstrap.result_output_markdown
    );
    assert!(
        !fixture
            .workspace
            .path()
            .join(PLANNING_DRAFTS_DIRECTORY)
            .exists()
    );
    assert!(
        !fixture
            .workspace
            .path()
            .join(PLANNING_REJECTED_DIRECTORY)
            .exists()
    );
    let task_snapshot = fixture
        .repository
        .load_task_authority_snapshot(fixture.workspace.path_str())
        .expect("task authority should load")
        .expect("all reset should commit empty task authority");
    assert!(task_snapshot.task_authority.tasks.is_empty());
}

#[test]
fn repo_scoped_full_reset_atomically_retires_tasks_and_support_documents() {
    let workspace = TempPlanningWorkspace::new("repo-scoped-atomic-reset");
    workspace.initialize_git();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
        FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(authority.clone()),
    );
    let repository: Arc<dyn PlanningTaskRepositoryPort> = authority.clone();
    let authority_port: Arc<dyn PlanningAuthorityPort> = authority.clone();
    let bootstrap = PlanningBootstrapService::new();
    let validation = PlanningValidationService::new();
    let priority_queue = PriorityQueueService::new();
    PlanningInitService::with_task_repository(
        workspace_port.clone(),
        bootstrap.clone(),
        validation.clone(),
        repository.clone(),
        authority_port.clone(),
        priority_queue.clone(),
    )
    .initialize_simple_workspace(workspace.path_str())
    .expect("repo-scoped planning should initialize");

    let current = authority
        .load_planning_authority_documents(workspace.path_str())
        .expect("initialized authority should load")
        .expect("initialized authority should exist");
    let task_authority = TaskAuthorityDocument {
        version: PLANNING_FORMAT_VERSION,
        tasks: vec![task(
            "task-retired-by-reset",
            "general-workstream",
            TaskStatus::Done,
        )],
    };
    let queue_projection = priority_queue
        .build_projection(&current.directions, &task_authority)
        .expect("seeded task queue should build");
    authority
        .commit_planning_authority_documents(
            workspace.path_str(),
            PlanningAuthorityDocumentCommit {
                observed_planning_revision: Some(current.planning_revision),
                directions: &current.directions,
                task_authority: &task_authority,
                queue_projection: &queue_projection,
                result_output_markdown: Some(&current.result_output_markdown),
                active_document_mutations: &[],
                retired_task_ids: &[],
                authority_mutation_owner_token: None,
            },
        )
        .expect("task authority should commit");
    workspace_port
        .stage_planning_draft_files(
            workspace.path_str(),
            "stale-db-draft",
            &[PlanningDraftFileRecord {
                active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
                body: "stale staged draft".to_string(),
            }],
        )
        .expect("stale repo-scoped draft rows should seed");
    for (path, body) in [
        (
            ".akra/planning/directions/stale.md",
            "stale direction detail",
        ),
        (".akra/planning/prompts/stale.md", "stale prompt"),
        (
            ".akra/planning/drafts/stale/result-output.md",
            "stale draft",
        ),
        (".akra/planning/rejected/stale.md", "stale rejection"),
    ] {
        workspace_port
            .replace_planning_workspace_file(workspace.path_str(), path, Some(body))
            .expect("stale repo-scoped support document should seed");
    }
    let dispatch_block = ParallelModeTaskDispatchBlockSnapshot::new(
        "task-retired-by-reset",
        "2026-07-10T00:00:00Z",
        "2026-07-10T00:01:00Z",
        ParallelModeDispatchBlockReason::StartupFailedUntilTaskChanges,
    );
    authority
        .upsert_runtime_task_dispatch_block(workspace.path_str(), &dispatch_block)
        .expect("terminal runtime residue should seed");

    let result = PlanningResetService::with_task_repository(
        workspace_port.clone(),
        bootstrap.clone(),
        repository,
        authority_port,
        validation,
        priority_queue,
    )
    .reset_workspace(
        workspace.path_str(),
        PlanningResetRequest::new(PlanningResetTarget::All, true),
    )
    .expect("repo-scoped full reset should commit atomically");
    assert_eq!(result.target, PlanningResetTarget::All);
    for path in [
        ".akra/planning/directions/stale.md",
        ".akra/planning/prompts/stale.md",
        ".akra/planning/drafts/stale/result-output.md",
        ".akra/planning/rejected/stale.md",
    ] {
        assert!(
            workspace_port
                .load_optional_planning_file(workspace.path_str(), path)
                .expect("removed support document should inspect")
                .is_none(),
            "{path} should be removed"
        );
    }
    let stale_draft_error = workspace_port
        .load_planning_draft_files(workspace.path_str(), "stale-db-draft")
        .expect_err("full reset must clear repo-scoped staged draft rows");
    assert!(stale_draft_error.to_string().contains("does not exist"));
    let reset_bootstrap = bootstrap.build_artifacts_for_mode(PlanningBootstrapMode::Simple);
    assert_eq!(
        workspace_port
            .load_optional_planning_file(workspace.path_str(), DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH,)
            .expect("queue-idle prompt should load")
            .as_deref(),
        Some(reset_bootstrap.supplemental_files[0].body.as_str())
    );
    let reset_authority = authority
        .load_planning_authority_documents(workspace.path_str())
        .expect("reset authority should load")
        .expect("reset authority should exist");
    assert!(reset_authority.task_authority.tasks.is_empty());
    assert_eq!(
        reset_authority.result_output_markdown,
        reset_bootstrap.result_output_markdown
    );
    assert!(
        authority
            .load_runtime_projections(workspace.path_str())
            .expect("runtime projection should load")
            .task_dispatch_blocks
            .is_empty()
    );
    let late_lease = ParallelModeSlotLeaseSnapshot::new(
        "slot-retired",
        "task-retired-by-reset",
        "Retired task",
        "agent-retired",
        "agent/retired",
        workspace.path_str(),
        ParallelModeSlotLeaseState::Running,
        "2026-07-10T00:02:00Z",
        None,
    );
    let error = authority
        .upsert_runtime_slot_lease(workspace.path_str(), &late_lease)
        .expect_err("retired task must reject late runtime resurrection");
    assert!(error.to_string().contains("retired planning task"));
}

#[test]
fn repo_scoped_directions_reset_rejects_future_task_version_without_changes() {
    let workspace = TempPlanningWorkspace::new("repo-scoped-future-task-reset");
    workspace.initialize_git();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
        FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(authority.clone()),
    );
    let repository: Arc<dyn PlanningTaskRepositoryPort> = authority.clone();
    let authority_port: Arc<dyn PlanningAuthorityPort> = authority.clone();
    let bootstrap = PlanningBootstrapService::new();
    let validation = PlanningValidationService::new();
    let priority_queue = PriorityQueueService::new();
    PlanningInitService::with_task_repository(
        workspace_port.clone(),
        bootstrap.clone(),
        validation.clone(),
        repository.clone(),
        authority_port.clone(),
        priority_queue.clone(),
    )
    .initialize_simple_workspace(workspace.path_str())
    .expect("repo-scoped planning should initialize");
    let initialized = authority
        .load_planning_authority_documents(workspace.path_str())
        .expect("initialized authority should load")
        .expect("initialized authority should exist");
    let mut completed_task = task(
        "task-with-future-format",
        "general-workstream",
        TaskStatus::Done,
    );
    completed_task.acceptance = vec![crate::domain::planning::TaskAcceptanceCriterion {
        id: "preserved-result".to_string(),
        scenario: "The accepted result must remain available.".to_string(),
        channel: crate::domain::planning::TaskAcceptanceChannel::Data,
        essential: true,
        verification_recipe: None,
    }];
    completed_task.acceptance_revision = 7;
    let mut task_authority = TaskAuthorityDocument {
        version: crate::domain::planning::TASK_AUTHORITY_FORMAT_VERSION,
        tasks: vec![completed_task],
    };
    let queue_projection = priority_queue
        .build_projection(&initialized.directions, &task_authority)
        .expect("terminal task queue should build");
    // Simulate a future writer while keeping the task JSON readable to this binary.
    task_authority.version = 3;
    authority
        .commit_task_authority_snapshot(
            workspace.path_str(),
            PlanningTaskAuthorityCommit {
                observed_planning_revision: Some(initialized.planning_revision),
                task_authority: &task_authority,
                queue_projection: &queue_projection,
            },
        )
        .expect("future task authority fixture should persist");
    let preserved_files = [
        (DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH, "Operator queue prompt"),
        (
            ".akra/planning/directions/keep.md",
            "Operator direction details",
        ),
    ];
    for (path, body) in preserved_files {
        workspace_port
            .replace_planning_workspace_file(workspace.path_str(), path, Some(body))
            .expect("operator support document should persist");
    }
    let before = authority
        .load_planning_authority_documents(workspace.path_str())
        .expect("future authority should load for comparison")
        .expect("future authority should exist");

    let error = PlanningResetService::with_task_repository(
        workspace_port.clone(),
        bootstrap,
        repository,
        authority_port,
        validation,
        priority_queue,
    )
    .reset_workspace(
        workspace.path_str(),
        PlanningResetRequest::new(PlanningResetTarget::Directions, true),
    )
    .expect_err("directions reset must reject the original future task version");

    assert_eq!(error.to_string(), "unsupported task authority version 3");
    let after = authority
        .load_planning_authority_documents(workspace.path_str())
        .expect("authority should reload after refusal")
        .expect("authority should remain present");
    assert_eq!(after, before);
    assert_eq!(after.task_authority, task_authority);
    for (path, body) in preserved_files {
        assert_eq!(
            workspace_port
                .load_optional_planning_file(workspace.path_str(), path)
                .expect("operator support document should reload")
                .as_deref(),
            Some(body)
        );
    }
}

#[test]
fn runtime_claim_first_blocks_reset_before_any_authority_mutation() {
    let workspace = TempPlanningWorkspace::new("repo-scoped-runtime-first-reset");
    workspace.initialize_git();
    let authority = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
        FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(authority.clone()),
    );
    let repository: Arc<dyn PlanningTaskRepositoryPort> = authority.clone();
    let authority_port: Arc<dyn PlanningAuthorityPort> = authority.clone();
    let bootstrap = PlanningBootstrapService::new();
    let validation = PlanningValidationService::new();
    let priority_queue = PriorityQueueService::new();
    PlanningInitService::with_task_repository(
        workspace_port.clone(),
        bootstrap.clone(),
        validation.clone(),
        repository.clone(),
        authority_port.clone(),
        priority_queue.clone(),
    )
    .initialize_simple_workspace(workspace.path_str())
    .expect("repo-scoped planning should initialize");
    let baseline = authority
        .load_planning_authority_documents(workspace.path_str())
        .expect("baseline authority should load")
        .expect("baseline authority should exist");

    let claim_persisted = Arc::new(Barrier::new(2));
    let reset_attempted = Arc::new(Barrier::new(2));
    let worker_authority = authority.clone();
    let worker_workspace = workspace.path_text.clone();
    let worker_claim_persisted = claim_persisted.clone();
    let worker_reset_attempted = reset_attempted.clone();
    let worker = std::thread::spawn(move || {
        let refresh_order = worker_authority
            .reserve_next_official_refresh_order(&worker_workspace)
            .expect("refresh order should reserve");
        assert_eq!(
                worker_authority
                    .acquire_official_refresh_claim(
                        &worker_workspace,
                        refresh_order,
                        "runtime-first-owner",
                    )
                    .expect("runtime-first claim should acquire"),
                crate::application::port::outbound::planning_authority_port::PlanningAuthorityOfficialRefreshClaimStatus::Acquired
            );
        worker_claim_persisted.wait();
        worker_reset_attempted.wait();
        worker_authority
            .release_official_refresh_claim(&worker_workspace, refresh_order, "runtime-first-owner")
            .expect("runtime-first claim should release");
    });

    claim_persisted.wait();
    let error = PlanningResetService::with_task_repository(
        workspace_port,
        bootstrap,
        repository,
        authority_port,
        validation,
        priority_queue,
    )
    .reset_workspace(
        workspace.path_str(),
        PlanningResetRequest::new(PlanningResetTarget::All, true),
    )
    .expect_err("active runtime claim must block reset admission");
    reset_attempted.wait();
    worker.join().expect("runtime-first worker should join");
    assert!(error.to_string().contains("official-refresh"), "{error}");
    let after = authority
        .load_planning_authority_documents(workspace.path_str())
        .expect("authority should reload")
        .expect("authority should remain present");
    assert_eq!(after, baseline);
}

fn direction_catalog(directions: Vec<DirectionDefinition>) -> DirectionCatalogDocument {
    DirectionCatalogDocument {
        version: PLANNING_FORMAT_VERSION,
        queue_idle: QueueIdleConfig {
            policy: QueueIdlePolicy::ReviewAndEnqueue,
            prompt_path: DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string(),
        },
        directions,
    }
}

fn direction(id: &str, state: DirectionState) -> DirectionDefinition {
    DirectionDefinition {
        id: id.to_string(),
        title: format!("Direction {id}"),
        summary: format!("Summary for {id}"),
        success_criteria: vec!["done".to_string()],
        scope_hints: Vec::new(),
        detail_doc_path: String::new(),
        state,
    }
}

fn task(id: &str, direction_id: &str, status: TaskStatus) -> TaskDefinition {
    TaskDefinition {
        acceptance: Vec::new(),
        acceptance_revision: 0,
        id: id.to_string(),
        direction_id: direction_id.to_string(),
        direction_relation_note: "relates to the direction".to_string(),
        title: format!("Task {id}"),
        description: "Do the task".to_string(),
        status,
        base_priority: 10,
        dynamic_priority_delta: 0,
        priority_reason: String::new(),
        depends_on: Vec::new(),
        blocked_by: Vec::new(),
        created_by: TaskActor::User,
        last_updated_by: TaskActor::User,
        source_turn_id: None,
        provenance: TaskMutationProvenance::new(OriginSessionKind::System),
        updated_at: "2026-05-12T00:00:00Z".to_string(),
    }
}

struct ResetFixture {
    workspace: TempPlanningWorkspace,
    service: PlanningResetService,
    repository: Arc<dyn PlanningTaskRepositoryPort>,
    workspace_port: Arc<dyn PlanningWorkspacePort>,
    priority_queue: PriorityQueueService,
    bootstrap: PlanningBootstrapService,
}

impl ResetFixture {
    fn new(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new(prefix);
        let workspace_port: Arc<dyn PlanningWorkspacePort> =
            Arc::new(FilesystemPlanningWorkspaceAdapter::new());
        let repository: Arc<dyn PlanningTaskRepositoryPort> =
            Arc::new(NoopPlanningTaskRepositoryPort);
        let bootstrap = PlanningBootstrapService::new();
        let validation = PlanningValidationService::new();
        let priority_queue = PriorityQueueService::new();
        let service = PlanningResetService::with_task_repository(
            workspace_port.clone(),
            bootstrap.clone(),
            repository.clone(),
            Arc::new(NoopPlanningAuthorityPort::default()),
            validation,
            priority_queue.clone(),
        );
        Self {
            workspace,
            service,
            repository,
            workspace_port,
            priority_queue,
            bootstrap,
        }
    }

    fn bootstrap_artifacts(&self) -> PlanningBootstrapArtifacts {
        self.bootstrap
            .build_artifacts_for_mode(PlanningBootstrapMode::Simple)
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

    fn create_file(&self, relative_path: PathBuf, body: &str) {
        let path = self.workspace.path().join(relative_path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("fixture parent directory should be created");
        }
        fs::write(path, body).expect("fixture file should be written");
    }

    fn seed_direction_authority(&self, directions: &DirectionCatalogDocument) {
        self.repository
            .commit_direction_authority_snapshot(
                self.workspace.path_str(),
                PlanningDirectionAuthorityCommit {
                    observed_planning_revision: None,
                    directions,
                    authority_mutation_owner_token: None,
                },
            )
            .expect("direction authority should be seeded");
    }

    fn seed_task_authority(
        &self,
        directions: &DirectionCatalogDocument,
        task_authority: TaskAuthorityDocument,
    ) {
        let queue_projection = self
            .priority_queue
            .build_projection(directions, &task_authority)
            .expect("seed task authority should build a queue projection");
        self.repository
            .commit_task_authority_snapshot(
                self.workspace.path_str(),
                PlanningTaskAuthorityCommit {
                    observed_planning_revision: None,
                    task_authority: &task_authority,
                    queue_projection: &queue_projection,
                },
            )
            .expect("task authority should be seeded");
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

    fn initialize_git(&self) {
        let output = crate::test_utils::git_command()
            .arg("init")
            .arg("--quiet")
            .current_dir(&self.path)
            .output()
            .expect("git init should spawn");
        assert!(
            output.status.success(),
            "git init failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
