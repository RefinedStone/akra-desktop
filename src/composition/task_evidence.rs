//! Stored evidence composition. Constructing this graph never starts a model or scheduler.
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::adapter::inbound::kernel_protocol::{PlanningState, TaskEvidenceState};
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::{
    FilesystemTaskEvidenceArtifactAdapter, FilesystemTaskEvidenceArtifactRemovalAdapter,
};
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::port::inbound::task_evidence_maintenance_port::TaskEvidenceMaintenancePort;
use crate::application::port::inbound::task_evidence_query_port::{
    TaskEvidencePlanningSnapshot, TaskEvidenceQueryPort, TaskEvidenceSnapshotQuery,
};
use crate::application::port::outbound::task_evidence_artifact_port::TaskEvidenceArtifactPort;
use crate::application::port::task_evidence_maintenance_contract::TaskEvidenceMaintenanceBinding;
use crate::application::service::task_evidence::TaskEvidenceService;
use crate::application::service::task_evidence_maintenance::TaskEvidenceMaintenanceService;
use crate::domain::planning::evidence::TaskEvidenceError;

fn existing_binding(workspace: &str) -> Result<TaskEvidenceMaintenanceBinding> {
    let location =
        SqlitePlanningAuthorityAdapter::resolve_existing_repository_kernel_location(workspace)?
            .context("an existing repository authority is required for evidence maintenance")?;
    TaskEvidenceMaintenanceBinding::from_location(&location)
}

fn existing_runtime(workspace: &str) -> Result<PathBuf> {
    SqlitePlanningAuthorityAdapter::resolve_existing_task_evidence_read_location(workspace)
        .map(|location| PathBuf::from(location.runtime_dir))
}

pub(crate) fn artifacts() -> Arc<dyn TaskEvidenceArtifactPort> {
    Arc::new(
        FilesystemTaskEvidenceArtifactAdapter::new(Arc::new(|workspace| {
            SqlitePlanningAuthorityAdapter::prepare_private_runtime_directory(workspace)
                .map(|location| PathBuf::from(location.runtime_dir))
        }))
        .with_read_runtime_directory(Arc::new(existing_runtime))
        .with_availability(Arc::new(SqlitePlanningAuthorityAdapter::new())),
    )
}

/// Construction is inert. Preview/history and pre-confirmation checks use existing paths only.
pub(crate) fn maintenance(workspace: &str) -> Arc<dyn TaskEvidenceMaintenancePort> {
    let store = Arc::new(SqlitePlanningAuthorityAdapter::new());
    Arc::new(TaskEvidenceMaintenanceService::new(
        workspace.to_owned(),
        store.clone(),
        store,
        Arc::new(FilesystemTaskEvidenceArtifactRemovalAdapter::new(Arc::new(
            existing_binding,
        ))),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    ))
}

pub(crate) fn build(workspace: &str) -> Arc<TaskEvidenceService> {
    let store = Arc::new(SqlitePlanningAuthorityAdapter::new());
    Arc::new(
        TaskEvidenceService::new(
            workspace.to_owned(),
            store.clone(),
            artifacts(),
            Arc::new(GitParallelModeRuntimeAdapter::new()),
            store,
        )
        .with_verification_runner(Arc::new(
            crate::adapter::outbound::git::task_verification::GitTaskVerificationRunnerAdapter::new(
            ),
        )),
    )
}

pub(crate) fn query(
    workspace: &str,
    query: &TaskEvidenceSnapshotQuery,
) -> Result<TaskEvidenceState> {
    build(workspace).planning_snapshot(query).map(Into::into)
}

pub(crate) fn enrich_planning(workspace: &str, planning: PlanningState) -> PlanningState {
    let snapshot = build(workspace).planning_snapshot(&TaskEvidenceSnapshotQuery::default());
    let snapshot = match snapshot {
        Ok(value) if value.planning_revision == planning.revision => value,
        Ok(_) => TaskEvidencePlanningSnapshot::unavailable(TaskEvidenceError::Stale),
        Err(_) => TaskEvidencePlanningSnapshot::unavailable(TaskEvidenceError::Unavailable),
    };
    planning.with_task_evidence(snapshot.into())
}
