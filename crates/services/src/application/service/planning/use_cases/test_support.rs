use super::*;
use crate::application::port::outbound::planning_authority_port::NoopPlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::PlanningServices;
use crate::domain::planning::PlanningOfficialCompletionRefreshPayload;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct TempPlanningWorkspace {
    pub path: PathBuf,
    pub path_text: String,
}

impl TempPlanningWorkspace {
    pub fn new(prefix: &str) -> Self {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{suffix}"));
        fs::create_dir_all(&path).expect("planning workspace should be created");
        let path_text = path.display().to_string();
        Self { path, path_text }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn path_str(&self) -> &str {
        &self.path_text
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn sample_handoff() -> PlanningTaskHandoff {
    PlanningTaskHandoff {
        task_id: "task-1".to_string(),
        task_title: "Queue head".to_string(),
        direction_id: "direction-1".to_string(),
        combined_priority: 80,
        updated_at: "2026-04-23T00:00:00Z".to_string(),
        status_label: "ready".to_string(),
    }
}

pub fn sample_official_completion_contract() -> PlanningOfficialCompletionRefreshContract {
    PlanningOfficialCompletionRefreshContract::new(
        "turn-official",
        3,
        PlanningOfficialCompletionRefreshPayload::new(
            "agent-1",
            "task-1",
            "Queue head",
            "akra-agent/slot-1/queue-head",
            "/tmp/worktree",
            "abc1234",
            "cargo test",
            "Contract fallback summary",
            Some("Full completion text".to_string()),
            None,
            "2026-05-12T00:00:00Z",
        ),
    )
}

pub fn planning_services(workspace_port: Arc<dyn PlanningWorkspacePort>) -> PlanningServices {
    planning_services_with_repository(workspace_port, Arc::new(NoopPlanningTaskRepositoryPort))
}

pub fn planning_services_with_repository(
    workspace_port: Arc<dyn PlanningWorkspacePort>,
    planning_task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
) -> PlanningServices {
    PlanningServices::from_ports(
        workspace_port,
        Arc::new(NoopPlanningAuthorityPort::default()),
        planning_task_repository_port,
        Arc::new(NoopPlanningWorkerPort),
    )
}
