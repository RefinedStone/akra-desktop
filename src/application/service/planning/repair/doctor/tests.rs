use super::*;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::service::planning::runtime::prompt::PlanningPromptService;
use crate::application::service::planning::runtime::validation::PlanningValidationService;
use crate::domain::planning::PriorityQueueService;
use std::sync::Arc;

// temp workspace helper는 runtime bootstrap-through-inspection 동작을 검증하려고 일부러 빈 상태로 시작한다.
fn create_temp_workspace(label: &str) -> String {
    let unique = format!(
        "{}-{}",
        label,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos()
    );
    let path = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&path).expect("temp workspace directory should be created");
    path.to_string_lossy().into_owned()
}

fn create_temp_file(label: &str) -> String {
    let path = create_temp_workspace(label);
    std::fs::remove_dir_all(&path).expect("temp directory should be replaced with file");
    std::fs::write(&path, "not a directory").expect("temp file should be created");
    path
}

// 실제 service stack을 만들어 filesystem loading과 runtime validation을 함께 검증한다.
fn doctor_service() -> PlanningDoctorService {
    let workspace_port = Arc::new(FilesystemPlanningWorkspaceAdapter::new());
    let validation_service = PlanningValidationService::new();
    let prompt_service = PlanningPromptService::new(
        workspace_port,
        validation_service,
        PriorityQueueService::new(),
    );
    PlanningDoctorService::new(prompt_service)
}

#[test]
/*
 * 초기화되지 않은 workspace를 inspect하면 runtime prompt service가 기본 DB authority를 seed한다.
 * 그래서 doctor는 raw Uninitialized status 대신 ready task가 없는 healthy workspace로 보고한다.
 */
fn inspect_workspace_seeds_default_authority_for_uninitialized_workspace() {
    let workspace_dir = create_temp_workspace("planning-doctor-absent");
    let report = doctor_service().inspect_workspace(&workspace_dir);

    assert_eq!(
        report.planning_state(),
        PlanningDoctorState::ReadyWithoutTask
    );
    assert_eq!(report.health(), Some("planning workspace is healthy"));
    assert_eq!(report.exit_code(), 0);
    std::fs::remove_dir_all(workspace_dir).expect("temp workspace should be removed");
}

#[test]
fn inspect_workspace_reports_loader_errors_as_invalid_report() {
    let workspace_file = create_temp_file("planning-doctor-loader-error");
    let report = doctor_service().inspect_workspace(&workspace_file);

    assert_eq!(report.planning_state(), PlanningDoctorState::Invalid);
    assert_eq!(report.health(), None);
    assert_eq!(report.exit_code(), 1);
    assert!(
        report
            .issue()
            .is_some_and(|issue| issue.starts_with("failed to load planning workspace:"))
    );
    std::fs::remove_file(workspace_file).expect("temp workspace file should be removed");
}
