use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::{
    NoopPlanningAuthorityPort, PlanningAuthorityPort,
};
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningDirectionAuthorityCommit, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::PlanningServices;
use crate::application::service::planning::admin::facade::PlanningAdminFacadeService;
use crate::domain::planning::{DirectionDefinition, DirectionState, RESULT_OUTPUT_FILE_PATH};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn load_and_commit_operator_documents_round_trips_seeded_authority() {
    let fixture = TestAdminFixture::new("admin-documents-round-trip");
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded operator documents should load");
    documents.result_output_markdown = "# Result Output\n\nUpdated admin copy.".to_string();
    documents
        .directions
        .directions
        .retain(|direction| direction.id != DEFAULT_DIRECTION_ID);

    fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect("valid operator documents should commit");

    let reloaded = fixture
        .facade
        .load_operator_planning_documents()
        .expect("committed operator documents should reload");
    assert_eq!(
        reloaded.result_output_markdown,
        "# Result Output\n\nUpdated admin copy."
    );
    assert!(
        reloaded
            .directions
            .directions
            .iter()
            .any(|direction| direction.id == DEFAULT_DIRECTION_ID)
    );
}

#[test]
fn git_backed_operator_document_reload_prefers_authority_backed_result_output() {
    let fixture = TestAdminFixture::new_git("admin-documents-git-backed-reload");
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded git-backed operator documents should load");
    documents.result_output_markdown = "# Result Output\n\nAccepted admin copy.".to_string();
    fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect("git-backed operator documents should commit");

    let stale_path = PathBuf::from(fixture.facade.workspace_dir()).join(RESULT_OUTPUT_FILE_PATH);
    if let Some(parent) = stale_path.parent() {
        fs::create_dir_all(parent).expect("stale workspace parent should create");
    }
    fs::write(&stale_path, "# Result Output\n\nStale filesystem copy.")
        .expect("stale workspace result output should write");

    let reloaded = fixture
        .facade
        .load_operator_planning_documents()
        .expect("git-backed operator documents should reload from authority store");
    assert_eq!(
        reloaded.result_output_markdown,
        "# Result Output\n\nAccepted admin copy."
    );
}

#[test]
fn operator_document_commit_surfaces_authority_commit_failure_without_mutation() {
    let workspace_port: Arc<dyn PlanningWorkspacePort> =
        Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let authority_port: Arc<dyn PlanningAuthorityPort> =
        Arc::new(NoopPlanningAuthorityPort::default());
    let fixture = TestAdminFixture::new_with_ports(
        "admin-documents-authority-commit-failure",
        workspace_port,
        authority_port,
        sqlite,
    );
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded operator documents should load");
    let original_documents = documents.clone();
    documents.result_output_markdown =
        "# Result Output\n\nAuthority commit should fail before mutation.".to_string();
    documents.directions.directions[0].title = "Changed direction title".to_string();

    let error = fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect_err("authority commit failure should abort the commit");
    assert!(
        error
            .to_string()
            .contains("planning authority document commits are unsupported")
    );

    let reloaded = fixture
        .facade
        .load_operator_planning_documents()
        .expect("documents should reload after authority failure");
    assert_eq!(reloaded.directions, original_documents.directions);
    assert_eq!(reloaded.task_authority, original_documents.task_authority);
    assert_eq!(
        reloaded.result_output_markdown,
        original_documents.result_output_markdown
    );
}

#[test]
fn invalid_operator_documents_fail_before_overwriting_result_output() {
    let fixture = TestAdminFixture::new("admin-documents-invalid");
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded operator documents should load");
    let original_result_output = documents.result_output_markdown.clone();
    documents.result_output_markdown = "no heading".to_string();

    let error = fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect_err("invalid result output should fail validation");

    assert!(
        error
            .to_string()
            .contains("planning mutation failed validation")
    );
    let reloaded = fixture
        .facade
        .load_operator_planning_documents()
        .expect("documents should still load after failed commit");
    assert_eq!(reloaded.result_output_markdown, original_result_output);
}

#[test]
fn operator_document_commit_rejects_stale_direction_revision() {
    let fixture = TestAdminFixture::new("admin-documents-direction-conflict");
    let mut stale_documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded operator documents should load");
    let original_result_output = stale_documents.result_output_markdown.clone();
    let stale_revision = stale_documents
        .observed_planning_revision
        .expect("loaded documents should carry a planning revision");
    stale_documents.result_output_markdown =
        "# Result Output\n\nStale edit should not commit.".to_string();
    let mut concurrent_directions = stale_documents.directions.clone();
    concurrent_directions
        .directions
        .push(direction("concurrent-direction", DirectionState::Active));
    fixture
        .task_repository_port
        .commit_direction_authority_snapshot(
            fixture.facade.workspace_dir(),
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: None,
                directions: &concurrent_directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("concurrent direction edit should commit first");

    let error = fixture
        .facade
        .commit_operator_planning_documents(stale_documents)
        .expect_err("stale direction revision should be rejected");

    assert_eq!(
        error.to_string(),
        format!(
            "planning db changed while editing (observed revision {stale_revision}, current revision {}); reload and retry",
            stale_revision + 1
        )
    );
    let reloaded = fixture
        .facade
        .load_operator_planning_documents()
        .expect("documents should reload after stale conflict");
    assert_eq!(reloaded.result_output_markdown, original_result_output);
    assert!(
        reloaded
            .directions
            .directions
            .iter()
            .any(|direction| direction.id == "concurrent-direction")
    );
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

struct TestAdminFixture {
    _workspace: TempPlanningWorkspace,
    facade: PlanningAdminFacadeService,
    task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
}

impl TestAdminFixture {
    fn new(prefix: &str) -> Self {
        let workspace_port: Arc<dyn PlanningWorkspacePort> =
            Arc::new(FilesystemPlanningWorkspaceAdapter::new());
        Self::new_with_workspace_port(prefix, workspace_port)
    }

    fn new_git(prefix: &str) -> Self {
        let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
            FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
        );
        Self::from_workspace(
            TempPlanningWorkspace::new_git(prefix),
            workspace_port,
            sqlite.clone(),
            sqlite,
        )
    }

    fn new_with_workspace_port(
        prefix: &str,
        workspace_port: Arc<dyn PlanningWorkspacePort>,
    ) -> Self {
        let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
        Self::from_workspace(
            TempPlanningWorkspace::new(prefix),
            workspace_port,
            sqlite.clone(),
            sqlite,
        )
    }

    fn new_with_ports(
        prefix: &str,
        workspace_port: Arc<dyn PlanningWorkspacePort>,
        authority_port: Arc<dyn PlanningAuthorityPort>,
        task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
    ) -> Self {
        Self::from_workspace(
            TempPlanningWorkspace::new(prefix),
            workspace_port,
            authority_port,
            task_repository_port,
        )
    }

    fn from_workspace(
        workspace: TempPlanningWorkspace,
        workspace_port: Arc<dyn PlanningWorkspacePort>,
        authority_port: Arc<dyn PlanningAuthorityPort>,
        task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
    ) -> Self {
        let planning = PlanningServices::from_ports(
            workspace_port.clone(),
            authority_port.clone(),
            task_repository_port.clone(),
            Arc::new(NoopPlanningWorkerPort),
        );
        let facade = PlanningAdminFacadeService::from_planning_with_authority(
            workspace.path.clone(),
            planning,
            workspace_port,
            authority_port,
            task_repository_port.clone(),
        );
        Self {
            _workspace: workspace,
            facade,
            task_repository_port,
        }
    }
}
struct TempPlanningWorkspace {
    path: String,
}

impl TempPlanningWorkspace {
    fn new(prefix: &str) -> Self {
        crate::test_utils::install_test_runtime_roots();
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
        fs::create_dir_all(&path).expect("temp planning workspace should be created");
        Self {
            path: path.display().to_string(),
        }
    }

    fn new_git(prefix: &str) -> Self {
        let workspace = Self::new(prefix);
        let status = crate::test_utils::git_command()
            .args(["init", workspace.path.as_str()])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");
        workspace
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
