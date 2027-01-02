use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::NoopPlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::NoopPlanningTaskRepositoryPort;
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::PlanningServices;
use crate::application::service::planning::admin::facade::PlanningAdminFacadeService;
use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn overview_seeds_default_authority_when_workspace_has_no_explicit_files() {
    let fixture = TestAdminFixture::new("admin-overview-empty");

    let overview = fixture
        .facade
        .load_overview()
        .expect("empty workspace should seed and render an overview");

    assert_eq!(overview.workspace_dir, fixture.workspace.path);
    assert_eq!(overview.doctor.planning_state, "ready_without_task");
    assert_eq!(
        overview.doctor.health.as_deref(),
        Some("planning workspace is healthy")
    );
    assert!(overview.directions.is_some());
    assert!(overview.runtime.workspace_present);
    assert_eq!(overview.runtime.preview_status_label, "ready");
    assert!(overview.runtime.queue_head.is_none());
}

#[test]
fn overview_projects_seeded_workspace_directions_doctor_and_runtime() {
    let fixture = TestAdminFixture::new("admin-overview-seeded");
    fixture
        .facade
        .ensure_default_authority()
        .expect("default authority should seed active planning files");

    let overview = fixture
        .facade
        .load_overview()
        .expect("seeded workspace should render an overview");

    assert_eq!(overview.doctor.planning_state, "ready_without_task");
    assert_eq!(
        overview.doctor.health.as_deref(),
        Some("planning workspace is healthy")
    );
    assert!(overview.runtime.workspace_present);
    assert_eq!(overview.runtime.preview_status_label, "ready");
    assert!(overview.runtime.queue_head.is_none());
    let directions = overview
        .directions
        .expect("seeded workspace should expose direction summary");
    assert_eq!(directions.queue_idle_policy, "review_and_enqueue");
    assert_eq!(directions.queue_idle_prompt_status, "ready");
    assert!(
        directions
            .directions
            .iter()
            .any(|direction| direction.id == "general-workstream")
    );
}

struct TestAdminFixture {
    workspace: TempPlanningWorkspace,
    facade: PlanningAdminFacadeService,
}

impl TestAdminFixture {
    fn new(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new(prefix);
        let workspace_port: Arc<dyn PlanningWorkspacePort> =
            Arc::new(FilesystemPlanningWorkspaceAdapter::new());
        let authority_port = Arc::new(NoopPlanningAuthorityPort::default());
        let task_repository_port = Arc::new(NoopPlanningTaskRepositoryPort);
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
            task_repository_port,
        );
        Self { workspace, facade }
    }
}

struct TempPlanningWorkspace {
    path: String,
}

impl TempPlanningWorkspace {
    fn new(prefix: &str) -> Self {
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
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
