use super::*;
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit,
    PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::{
    PlanningWorkerRequest, PlanningWorkerResponse,
};
use crate::application::port::outbound::planning_workspace_port::{
    PlanningDraftFileRecord, PlanningDraftLoadRecord, PlanningDraftStageRecord,
    PlanningWorkspaceLoadRecord, PlanningWorkspacePort,
};
use crate::application::service::planning::repair::reconciliation::PlanningReconciliationService;
use crate::application::service::planning::runtime::policy::PlanningRuntimePolicyService;
use crate::application::service::planning::runtime::prompt::PlanningPromptService;
use crate::application::service::planning::runtime::validation::PlanningValidationService;
use crate::application::service::turn_prompt_assembly_service::TurnPromptAssemblyService;
use crate::domain::planning::{
    DirectionCatalogDocument, DirectionDefinition, DirectionState, PLANNING_FORMAT_VERSION,
    PlanningOfficialCompletionRefreshPayload, PriorityQueueProjection, QueueIdleConfig,
    TaskAuthorityDocument,
};
use anyhow::{Result, anyhow};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub static NEXT_WORKSPACE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub struct RecordingPlanningWorkerPort {
    pub response: Mutex<Option<PlanningWorkerResponse>>,
    pub requests: Mutex<Vec<PlanningWorkerRequest>>,
    pub after_run: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl RecordingPlanningWorkerPort {
    pub fn new(response: PlanningWorkerResponse) -> Self {
        Self {
            response: Mutex::new(Some(response)),
            requests: Mutex::new(Vec::new()),
            after_run: None,
        }
    }

    pub fn new_with_after_run(
        response: PlanningWorkerResponse,
        after_run: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            response: Mutex::new(Some(response)),
            requests: Mutex::new(Vec::new()),
            after_run: Some(after_run),
        }
    }

    pub fn requests(&self) -> Vec<PlanningWorkerRequest> {
        self.requests
            .lock()
            .expect("recorded worker requests should not be poisoned")
            .clone()
    }
}

impl PlanningWorkerPort for RecordingPlanningWorkerPort {
    fn run_planning_session(
        &self,
        request: PlanningWorkerRequest,
    ) -> Result<PlanningWorkerResponse> {
        self.requests
            .lock()
            .expect("recorded worker requests should not be poisoned")
            .push(request);
        let response = self
            .response
            .lock()
            .expect("worker response should not be poisoned")
            .clone()
            .ok_or_else(|| anyhow!("test worker response was not configured"))?;
        if let Some(after_run) = self.after_run.as_ref() {
            after_run();
        }
        Ok(response)
    }
}

#[derive(Default)]
pub struct RecordingPlanningWorkspacePort {
    pub record: Mutex<PlanningWorkspaceLoadRecord>,
    pub commits: Mutex<Vec<PlanningWorkspaceLoadRecord>>,
    pub optional_files: Mutex<BTreeMap<String, String>>,
    pub post_snapshot_candidate: Mutex<Option<PlanningWorkspaceLoadRecord>>,
    pub before_cas_record: Mutex<Option<PlanningWorkspaceLoadRecord>>,
    pub load_count: AtomicU64,
}

impl RecordingPlanningWorkspacePort {
    pub fn new(result_output_markdown: &str) -> Self {
        Self {
            record: Mutex::new(PlanningWorkspaceLoadRecord {
                result_output_markdown: Some(result_output_markdown.to_string()),
            }),
            commits: Mutex::new(Vec::new()),
            optional_files: Mutex::new(BTreeMap::new()),
            post_snapshot_candidate: Mutex::new(None),
            before_cas_record: Mutex::new(None),
            load_count: AtomicU64::new(0),
        }
    }

    pub fn new_with_worker_candidate(result_output_markdown: &str, worker_candidate: &str) -> Self {
        let port = Self::new(result_output_markdown);
        *port
            .post_snapshot_candidate
            .lock()
            .expect("worker candidate should not be poisoned") =
            Some(PlanningWorkspaceLoadRecord {
                result_output_markdown: Some(worker_candidate.to_string()),
            });
        port
    }

    pub fn commits(&self) -> Vec<PlanningWorkspaceLoadRecord> {
        self.commits
            .lock()
            .expect("recorded workspace commits should not be poisoned")
            .clone()
    }

    pub fn current_record(&self) -> PlanningWorkspaceLoadRecord {
        self.record
            .lock()
            .expect("workspace record should not be poisoned")
            .clone()
    }

    pub fn mutate_before_next_cas(&self, record: PlanningWorkspaceLoadRecord) {
        *self
            .before_cas_record
            .lock()
            .expect("workspace CAS mutation should not be poisoned") = Some(record);
    }
}

impl PlanningWorkspacePort for RecordingPlanningWorkspacePort {
    fn stage_planning_draft_files(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
        _files: &[PlanningDraftFileRecord],
    ) -> Result<PlanningDraftStageRecord> {
        Err(anyhow!(
            "stage_planning_draft_files should not be used by orchestration tests"
        ))
    }

    fn load_planning_draft_files(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
    ) -> Result<PlanningDraftLoadRecord> {
        Err(anyhow!(
            "load_planning_draft_files should not be used by orchestration tests"
        ))
    }

    fn replace_planning_draft_file(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
        _active_path: &str,
        _body: &str,
    ) -> Result<String> {
        Err(anyhow!(
            "replace_planning_draft_file should not be used by orchestration tests"
        ))
    }

    fn load_planning_workspace_files(
        &self,
        _workspace_dir: &str,
    ) -> Result<PlanningWorkspaceLoadRecord> {
        if self.load_count.fetch_add(1, Ordering::SeqCst) > 0
            && let Some(candidate) = self
                .post_snapshot_candidate
                .lock()
                .expect("worker candidate should not be poisoned")
                .take()
        {
            *self
                .record
                .lock()
                .expect("workspace record should not be poisoned") = candidate;
        }
        Ok(self
            .record
            .lock()
            .expect("workspace record should not be poisoned")
            .clone())
    }

    fn load_planning_workspace_candidate_files(
        &self,
        _workspace_dir: &str,
    ) -> Result<PlanningWorkspaceLoadRecord> {
        Err(anyhow!(
            "load_planning_workspace_candidate_files should not be used by orchestration tests"
        ))
    }

    fn commit_planning_workspace_files(
        &self,
        _workspace_dir: &str,
        record: &PlanningWorkspaceLoadRecord,
    ) -> Result<()> {
        *self
            .record
            .lock()
            .expect("workspace record should not be poisoned") = record.clone();
        self.commits
            .lock()
            .expect("recorded workspace commits should not be poisoned")
            .push(record.clone());
        Ok(())
    }

    fn compare_and_swap_planning_workspace_files(
        &self,
        _workspace_dir: &str,
        observed: &PlanningWorkspaceLoadRecord,
        replacement: &PlanningWorkspaceLoadRecord,
    ) -> Result<bool> {
        let mut current = self
            .record
            .lock()
            .expect("workspace record should not be poisoned");
        if let Some(concurrent) = self
            .before_cas_record
            .lock()
            .expect("workspace CAS mutation should not be poisoned")
            .take()
        {
            *current = concurrent;
        }
        if *current != *observed {
            return Ok(false);
        }
        *current = replacement.clone();
        self.commits
            .lock()
            .expect("recorded workspace commits should not be poisoned")
            .push(replacement.clone());
        Ok(true)
    }

    fn compare_and_swap_planning_workspace_files_at_revision(
        &self,
        workspace_dir: &str,
        expected_planning_revision: Option<i64>,
        observed: &PlanningWorkspaceLoadRecord,
        replacement: &PlanningWorkspaceLoadRecord,
    ) -> Result<bool> {
        // This fixture applies all authority mutation hooks synchronously.
        let current = NoopPlanningTaskRepositoryPort
            .load_task_authority_snapshot(workspace_dir)?
            .map(|snapshot| snapshot.planning_revision);
        if current != expected_planning_revision {
            return Ok(false);
        }
        self.compare_and_swap_planning_workspace_files(workspace_dir, observed, replacement)
    }

    fn load_optional_planning_file(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .optional_files
            .lock()
            .expect("optional planning file map should not be poisoned")
            .get(relative_path)
            .cloned())
    }

    fn load_optional_planning_candidate_file(
        &self,
        _workspace_dir: &str,
        _relative_path: &str,
    ) -> Result<Option<String>> {
        Err(anyhow!(
            "load_optional_planning_candidate_file should not be used by orchestration tests"
        ))
    }

    fn replace_planning_workspace_file(
        &self,
        _workspace_dir: &str,
        _relative_path: &str,
        _body: Option<&str>,
    ) -> Result<()> {
        Err(anyhow!(
            "replace_planning_workspace_file should not be used by orchestration tests"
        ))
    }

    fn remove_planning_workspace_entry(
        &self,
        _workspace_dir: &str,
        _relative_path: &str,
    ) -> Result<()> {
        Err(anyhow!(
            "remove_planning_workspace_entry should not be used by orchestration tests"
        ))
    }

    fn archive_rejected_planning_file(
        &self,
        _workspace_dir: &str,
        _archive_name: &str,
        _active_path: &str,
        _body: &str,
    ) -> Result<String> {
        Err(anyhow!(
            "archive_rejected_planning_file should not be used by orchestration tests"
        ))
    }
}

pub fn orchestration_service_with_authority(
    worker: Arc<dyn PlanningWorkerPort>,
    workspace_port: Arc<dyn PlanningWorkspacePort>,
    repo: Arc<NoopPlanningTaskRepositoryPort>,
    planning_authority: Arc<dyn PlanningAuthorityPort>,
) -> PlanningWorkerOrchestrationService {
    let validation = PlanningValidationService::new();
    let priority_queue = crate::domain::planning::PriorityQueueService::new();
    let prompt = PlanningPromptService::with_task_repository(
        workspace_port.clone(),
        validation.clone(),
        priority_queue.clone(),
        repo.clone(),
    );
    let reconciliation = PlanningReconciliationService::with_task_repository(
        workspace_port,
        validation,
        priority_queue,
        repo.clone(),
    );
    let runtime_facade = PlanningRuntimeFacadeService::new(
        prompt,
        reconciliation,
        PlanningRuntimePolicyService::new(),
        TurnPromptAssemblyService::new(),
    );
    PlanningWorkerOrchestrationService::new(worker, runtime_facade, planning_authority, repo)
}

pub fn workspace(label: &str) -> String {
    crate::test_utils::install_test_runtime_roots();
    format!(
        "/tmp/akra-planning-worker-orchestration-{label}-{}-{}",
        std::process::id(),
        NEXT_WORKSPACE_ID.fetch_add(1, Ordering::Relaxed)
    )
}

pub fn seed_authority(repo: &NoopPlanningTaskRepositoryPort, workspace: &str) {
    repo.clear_direction_authority_snapshot(workspace)
        .expect("direction snapshot should clear");
    repo.clear_task_authority_snapshot(workspace)
        .expect("task snapshot should clear");
    repo.commit_direction_authority_snapshot(
        workspace,
        PlanningDirectionAuthorityCommit {
            observed_planning_revision: None,
            directions: &directions(),
            authority_mutation_owner_token: None,
        },
    )
    .expect("direction snapshot should commit");
    repo.commit_task_authority_snapshot(
        workspace,
        PlanningTaskAuthorityCommit {
            observed_planning_revision: None,
            task_authority: &TaskAuthorityDocument {
                version: PLANNING_FORMAT_VERSION,
                tasks: Vec::new(),
            },
            queue_projection: &PriorityQueueProjection {
                next_task: None,
                active_tasks: Vec::new(),
                proposed_tasks: Vec::new(),
                skipped_tasks: Vec::new(),
            },
        },
    )
    .expect("task snapshot should commit");
}

pub fn directions() -> DirectionCatalogDocument {
    DirectionCatalogDocument {
        version: PLANNING_FORMAT_VERSION,
        queue_idle: QueueIdleConfig::default(),
        directions: vec![DirectionDefinition {
            id: "general-workstream".to_string(),
            title: "General".to_string(),
            summary: "Handle general planning work.".to_string(),
            success_criteria: vec!["done".to_string()],
            scope_hints: Vec::new(),
            detail_doc_path: String::new(),
            state: DirectionState::Active,
        }],
    }
}

pub fn official_completion_contract_with_order(
    refresh_order: u64,
) -> PlanningOfficialCompletionRefreshContract {
    PlanningOfficialCompletionRefreshContract::new(
        "parent-turn-delivery",
        refresh_order,
        PlanningOfficialCompletionRefreshPayload::new(
            "agent-1",
            "task-1",
            "Implement queued behavior",
            "akra-agent/slot-1/task-1",
            "/tmp/parallel-worktree",
            "abc123",
            "validated",
            "completed",
            Some("completed".to_string()),
            None,
            "2026-04-29T00:00:00Z",
        ),
    )
}
