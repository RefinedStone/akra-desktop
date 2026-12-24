use super::test_support::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::PlanningTaskRepositoryPort;
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::{
    PlanningDraftFileRecord, PlanningDraftLoadRecord, PlanningDraftStageRecord,
    PlanningFileSyncCandidateRecord, PlanningWorkspaceLoadRecord, PlanningWorkspacePort,
};
use crate::application::service::planning::PlanningServices;
use crate::application::service::planning::admin::facade::PlanningAdminFacadeService;
use crate::domain::parallel_mode::{ParallelModeQueueItemState, ParallelModeSlotLeaseState};
use crate::domain::planning::RESULT_OUTPUT_FILE_PATH;
use anyhow::{Result, anyhow};
#[cfg(not(windows))]
use std::fs;
#[cfg(not(windows))]
use std::path::Path;
use std::sync::{Arc, Mutex};

#[cfg(not(windows))]
#[test]
fn export_and_apply_round_trip_result_output_through_workspace_file() {
    let fixture = TestAdminFixture::new("admin-file-sync-round-trip");
    let accepted_body = "# Result Output\n\nAccepted admin copy.".to_string();
    let edited_body = "# Result Output\n\nEdited from exported workspace file.".to_string();
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded documents should load");
    documents.result_output_markdown = accepted_body.clone();
    fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect("accepted result output should commit");

    let exported = fixture
        .facade
        .export_active_files_for_edit()
        .expect("active support files should export");
    let exported_path = Path::new(&fixture.workspace.path).join(RESULT_OUTPUT_FILE_PATH);

    assert_eq!(
        exported.notice,
        "exported 1 planning support files for editing"
    );
    assert_eq!(exported.paths, vec![RESULT_OUTPUT_FILE_PATH.to_string()]);
    assert_eq!(
        fs::read_to_string(&exported_path).expect("exported file should be readable"),
        accepted_body
    );

    fs::write(&exported_path, &edited_body).expect("operator edit should write");
    let applied = fixture
        .facade
        .apply_exported_files()
        .expect("exported support file should apply");
    let reloaded = fixture
        .facade
        .load_operator_planning_documents()
        .expect("documents should reload after apply");

    assert_eq!(applied.notice, "applied 1 exported planning paths");
    assert_eq!(applied.paths, vec![RESULT_OUTPUT_FILE_PATH.to_string()]);
    assert_eq!(reloaded.result_output_markdown, edited_body);
}

#[cfg(not(windows))]
#[test]
fn git_backed_file_sync_uses_candidate_file_without_mutating_active_db_on_export() {
    let workspace = TempPlanningWorkspace::new("admin-file-sync-git-backed");
    let output = crate::test_utils::git_command()
        .args(["init", "-q", &workspace.path])
        .output()
        .expect("git init should run");
    assert!(output.status.success(), "git init should succeed");
    let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
        FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
    );
    let facade = build_facade_with_sqlite(workspace.path.clone(), workspace_port, sqlite);
    let accepted_body = "# Result Output\n\nAccepted DB body.";
    let edited_body = "# Result Output\n\nEdited candidate body.";
    let mut documents = facade
        .load_operator_planning_documents()
        .expect("documents should load");
    documents.result_output_markdown = accepted_body.to_string();
    facade
        .commit_operator_planning_documents(documents)
        .expect("accepted DB body should commit");

    facade
        .export_active_files_for_edit()
        .expect("git-backed candidate should export");
    assert_eq!(
        facade
            .load_operator_planning_documents()
            .expect("active DB body should reload")
            .result_output_markdown,
        accepted_body,
        "export must not write through to active_documents"
    );
    let candidate = Path::new(&workspace.path).join(RESULT_OUTPUT_FILE_PATH);
    assert_eq!(fs::read_to_string(&candidate).unwrap(), accepted_body);
    let manifest =
        Path::new(&workspace.path).join(".akra/planning/.akra-file-sync-result-output.json");
    assert!(
        !manifest.exists(),
        "git-backed export baseline must stay in the repo-scoped DB"
    );
    let status = crate::test_utils::git_command()
        .args([
            "-C",
            &workspace.path,
            "status",
            "--porcelain",
            "--untracked-files=all",
        ])
        .output()
        .expect("git status should run");
    assert!(status.status.success());
    assert!(
        !String::from_utf8_lossy(&status.stdout).contains(".akra-file-sync-result-output.json")
    );

    fs::write(&candidate, edited_body).expect("candidate edit should write");
    facade
        .apply_exported_files()
        .expect("candidate should apply to DB authority");
    assert_eq!(
        facade
            .load_operator_planning_documents()
            .expect("applied DB body should reload")
            .result_output_markdown,
        edited_body
    );
}

#[cfg(not(windows))]
#[test]
fn linked_worktree_export_does_not_rebase_another_worktree_stale_candidate() {
    let fixture = TempPlanningWorkspace::new("admin-file-sync-linked-worktrees");
    let primary = Path::new(&fixture.path).join("primary");
    let linked = Path::new(&fixture.path).join("linked");
    fs::create_dir_all(&primary).expect("primary checkout should create");
    let git = |args: &[&str]| {
        let output = crate::test_utils::git_command()
            .current_dir(&primary)
            .args(args)
            .output()
            .expect("git command should run");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-b", "prerelease", "-q"]);
    git(&["config", "user.name", "Akra Test"]);
    git(&["config", "user.email", "akra-test@example.com"]);
    fs::write(primary.join("README.md"), "seed\n").expect("seed should write");
    git(&["add", "README.md"]);
    git(&["commit", "-q", "-m", "seed"]);
    git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feature/linked",
        linked.to_string_lossy().as_ref(),
        "prerelease",
    ]);

    let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let facade_for = |path: &Path| {
        let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
            FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
        );
        build_facade_with_sqlite(
            path.to_string_lossy().to_string(),
            workspace_port,
            sqlite.clone(),
        )
    };
    let facade_a = facade_for(&primary);
    let facade_b = facade_for(&linked);

    let mut documents = facade_a
        .load_operator_planning_documents()
        .expect("initial documents should load");
    documents.result_output_markdown = "# Result Output\n\nRevision one.".to_string();
    facade_a
        .commit_operator_planning_documents(documents)
        .expect("initial revision should commit");
    facade_a
        .export_active_files_for_edit()
        .expect("first worktree should export revision one");

    let mut newer = facade_b
        .load_operator_planning_documents()
        .expect("same authority should load from linked worktree");
    newer.result_output_markdown = "# Result Output\n\nRevision two.".to_string();
    facade_b
        .commit_operator_planning_documents(newer)
        .expect("newer authority should commit");
    facade_b
        .export_active_files_for_edit()
        .expect("linked worktree should export revision two");

    fs::write(
        primary.join(RESULT_OUTPUT_FILE_PATH),
        "# Result Output\n\nStale edit from worktree A.",
    )
    .expect("older candidate should edit");
    let error = facade_a
        .apply_exported_files()
        .expect_err("A's old export must not adopt B's newer baseline");
    assert!(
        format!("{error:#}").contains("planning db changed while editing"),
        "stale apply must reject the old revision: {error:#}"
    );
    assert_eq!(
        facade_b
            .load_operator_planning_documents()
            .expect("newest authority must remain")
            .result_output_markdown,
        "# Result Output\n\nRevision two."
    );
    assert_eq!(
        fs::read_to_string(linked.join(RESULT_OUTPUT_FILE_PATH))
            .expect("B candidate should remain separate"),
        "# Result Output\n\nRevision two."
    );
}

#[cfg(not(windows))]
#[test]
fn stale_export_cannot_overwrite_newer_planning_authority() {
    let fixture = TestAdminFixture::new("admin-file-sync-stale-export");
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("documents should load");
    documents.result_output_markdown = "# Result Output\n\nExport baseline.".to_string();
    fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect("baseline should commit");
    fixture
        .facade
        .export_active_files_for_edit()
        .expect("baseline should export");

    let mut newer = fixture
        .facade
        .load_operator_planning_documents()
        .expect("newer documents should load");
    newer.result_output_markdown = "# Result Output\n\nNewer accepted body.".to_string();
    fixture
        .facade
        .commit_operator_planning_documents(newer)
        .expect("newer authority should commit");
    fs::write(
        Path::new(&fixture.workspace.path).join(RESULT_OUTPUT_FILE_PATH),
        "# Result Output\n\nStale operator edit.",
    )
    .expect("stale candidate edit should write");

    let error = fixture
        .facade
        .apply_exported_files()
        .expect_err("stale export must lose the revision CAS");
    assert!(
        error
            .to_string()
            .contains("planning db changed while editing")
    );
    assert_eq!(
        fixture
            .facade
            .load_operator_planning_documents()
            .expect("newer authority should remain")
            .result_output_markdown,
        "# Result Output\n\nNewer accepted body."
    );
}

#[test]
fn export_and_apply_round_trip_result_output_through_workspace_port() {
    let workspace = TempPlanningWorkspace::new("admin-file-sync-port-round-trip");
    let workspace_port = Arc::new(PortBackedResultOutputWorkspacePort::new(
        "# Result Output\n\nSeeded workspace copy.",
    ));
    let (facade, _) = build_facade(workspace.path.clone(), workspace_port.clone());
    let accepted_body = "# Result Output\n\nAccepted admin copy.".to_string();
    let edited_body = "# Result Output\n\nEdited through workspace port.".to_string();

    let mut documents = facade
        .load_operator_planning_documents()
        .expect("seeded documents should load");
    documents.result_output_markdown = accepted_body.clone();
    facade
        .commit_operator_planning_documents(documents)
        .expect("accepted result output should commit through workspace port");
    let replace_count_before_export = workspace_port.replace_call_count();

    let exported = facade
        .export_active_files_for_edit()
        .expect("active support files should export through workspace port");
    assert_eq!(
        exported.notice,
        "exported 1 planning support files for editing"
    );
    assert_eq!(exported.paths, vec![RESULT_OUTPUT_FILE_PATH.to_string()]);
    assert_eq!(
        workspace_port.current_candidate_result_output().as_deref(),
        Some(accepted_body.as_str())
    );
    assert_eq!(
        workspace_port.replace_call_count(),
        replace_count_before_export + 1,
        "export should materialize the active file through the workspace port"
    );

    workspace_port.set_result_output(&edited_body);
    let applied = facade
        .apply_exported_files()
        .expect("workspace-port export should apply back into authority");
    let reloaded = facade
        .load_operator_planning_documents()
        .expect("documents should reload after workspace-port apply");

    assert_eq!(applied.notice, "applied 1 exported planning paths");
    assert_eq!(applied.paths, vec![RESULT_OUTPUT_FILE_PATH.to_string()]);
    assert_eq!(reloaded.result_output_markdown, edited_body);
}

#[test]
fn apply_exported_files_rejects_missing_workspace_file() {
    let workspace = TempPlanningWorkspace::new("admin-file-sync-missing-export");
    let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(MissingResultOutputWorkspacePort);
    let (facade, _) = build_facade(workspace.path.clone(), workspace_port);

    let error = facade
        .apply_exported_files()
        .expect_err("missing exported file should fail");

    assert_eq!(
        error.to_string(),
        format!("missing exported file: {RESULT_OUTPUT_FILE_PATH}")
    );
}

#[test]
fn export_is_blocked_by_active_slot_lease() {
    let fixture = TestAdminFixture::new("admin-file-sync-slot-busy");
    fixture
        .authority_port
        .upsert_runtime_slot_lease(
            &fixture.workspace.path,
            &slot_lease("slot-1", "task-busy", ParallelModeSlotLeaseState::Running),
        )
        .expect("busy slot lease should persist");

    let error = fixture
        .facade
        .export_active_files_for_edit()
        .expect_err("active lease should block export");

    assert_eq!(
        error.to_string(),
        "export planning support files is blocked while parallel work is active: slot slot-1 is running for task task-busy"
    );
}

#[test]
fn apply_is_blocked_by_active_distributor_queue_record() {
    let fixture = TestAdminFixture::new("admin-file-sync-queue-busy");
    fixture
        .authority_port
        .upsert_runtime_distributor_queue_record(
            &fixture.workspace.path,
            &queue_record(
                "queue-1",
                "task-queued",
                ParallelModeQueueItemState::MergePending,
            ),
        )
        .expect("active distributor record should persist");

    let error = fixture
        .facade
        .apply_exported_files()
        .expect_err("active distributor queue should block apply");

    assert_eq!(
        error.to_string(),
        "apply exported planning support files is blocked while parallel work is active: distributor item queue-1 is merge pending for task task-queued"
    );
}

#[test]
fn file_sync_guard_blocks_late_runtime_lease_and_queue_projection() {
    let fixture = TestAdminFixture::new("admin-file-sync-guard-first");
    fixture
        .authority_port
        .acquire_admin_authority_mutation_guard(
            &fixture.workspace.path,
            "file-sync-owner",
            "export planning support files",
        )
        .expect("idle runtime should admit file sync guard");

    let lease_error = fixture
        .authority_port
        .upsert_runtime_slot_lease(
            &fixture.workspace.path,
            &slot_lease("slot-late", "task-late", ParallelModeSlotLeaseState::Leased),
        )
        .expect_err("late lease must lose to file sync guard");
    assert!(
        lease_error
            .to_string()
            .contains("admin authority mutation guard")
    );
    let queue_error = fixture
        .authority_port
        .upsert_runtime_distributor_queue_record(
            &fixture.workspace.path,
            &queue_record(
                "queue-late",
                "task-late",
                ParallelModeQueueItemState::Queued,
            ),
        )
        .expect_err("late queue projection must lose to file sync guard");
    assert!(
        queue_error
            .to_string()
            .contains("admin authority mutation guard")
    );

    fixture
        .authority_port
        .release_admin_authority_mutation_guard(&fixture.workspace.path, "file-sync-owner")
        .expect("file sync guard should release");
    fixture
        .authority_port
        .upsert_runtime_slot_lease(
            &fixture.workspace.path,
            &slot_lease("slot-late", "task-late", ParallelModeSlotLeaseState::Leased),
        )
        .expect("runtime projection should resume after release");
}

fn build_facade(
    workspace_dir: String,
    workspace_port: Arc<dyn PlanningWorkspacePort>,
) -> (PlanningAdminFacadeService, Arc<dyn PlanningAuthorityPort>) {
    let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let facade = build_facade_with_sqlite(workspace_dir, workspace_port, sqlite.clone());
    let authority_port: Arc<dyn PlanningAuthorityPort> = sqlite;
    (facade, authority_port)
}

fn build_facade_with_sqlite(
    workspace_dir: String,
    workspace_port: Arc<dyn PlanningWorkspacePort>,
    sqlite: Arc<SqlitePlanningAuthorityAdapter>,
) -> PlanningAdminFacadeService {
    let authority_port: Arc<dyn PlanningAuthorityPort> = sqlite.clone();
    let task_repository_port: Arc<dyn PlanningTaskRepositoryPort> = sqlite;
    let planning = PlanningServices::from_ports(
        workspace_port.clone(),
        authority_port.clone(),
        task_repository_port.clone(),
        Arc::new(NoopPlanningWorkerPort),
    );
    PlanningAdminFacadeService::from_planning_with_authority(
        workspace_dir,
        planning,
        workspace_port,
        authority_port,
        task_repository_port,
    )
}

struct TestAdminFixture {
    workspace: TempPlanningWorkspace,
    facade: PlanningAdminFacadeService,
    authority_port: Arc<dyn PlanningAuthorityPort>,
}

impl TestAdminFixture {
    fn new(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new(prefix);
        let workspace_port: Arc<dyn PlanningWorkspacePort> =
            Arc::new(FilesystemPlanningWorkspaceAdapter::new());
        let (facade, authority_port) = build_facade(workspace.path.clone(), workspace_port);
        Self {
            workspace,
            facade,
            authority_port,
        }
    }
}

struct PortBackedResultOutputWorkspacePort {
    accepted_result_output_markdown: Mutex<Option<String>>,
    candidate_result_output_markdown: Mutex<Option<String>>,
    candidate_planning_revision: Mutex<Option<i64>>,
    replace_calls: Mutex<usize>,
}

impl PortBackedResultOutputWorkspacePort {
    fn new(initial_body: &str) -> Self {
        Self {
            accepted_result_output_markdown: Mutex::new(Some(initial_body.to_string())),
            candidate_result_output_markdown: Mutex::new(None),
            candidate_planning_revision: Mutex::new(None),
            replace_calls: Mutex::new(0),
        }
    }

    fn current_result_output(&self) -> Option<String> {
        self.accepted_result_output_markdown
            .lock()
            .expect("workspace port state should not be poisoned")
            .clone()
    }

    fn current_candidate_result_output(&self) -> Option<String> {
        self.candidate_result_output_markdown
            .lock()
            .expect("workspace port candidate state should not be poisoned")
            .clone()
    }

    fn replace_call_count(&self) -> usize {
        *self
            .replace_calls
            .lock()
            .expect("workspace port state should not be poisoned")
    }

    fn set_result_output(&self, body: &str) {
        *self
            .candidate_result_output_markdown
            .lock()
            .expect("workspace port candidate state should not be poisoned") =
            Some(body.to_string());
    }
}

impl PlanningWorkspacePort for PortBackedResultOutputWorkspacePort {
    fn export_planning_file_sync_candidate(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
        body: &str,
        observed_planning_revision: Option<i64>,
    ) -> Result<String> {
        if relative_path != RESULT_OUTPUT_FILE_PATH {
            return Err(anyhow!("unexpected file-sync path"));
        }
        *self
            .candidate_result_output_markdown
            .lock()
            .expect("workspace port candidate state should not be poisoned") =
            Some(body.to_string());
        *self
            .candidate_planning_revision
            .lock()
            .expect("workspace port candidate revision should not be poisoned") =
            observed_planning_revision;
        *self
            .replace_calls
            .lock()
            .expect("workspace port state should not be poisoned") += 1;
        Ok(relative_path.to_string())
    }

    fn load_planning_file_sync_candidate(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
    ) -> Result<Option<PlanningFileSyncCandidateRecord>> {
        if relative_path != RESULT_OUTPUT_FILE_PATH {
            return Err(anyhow!("unexpected file-sync path"));
        }
        Ok(self
            .current_candidate_result_output()
            .map(|body| PlanningFileSyncCandidateRecord {
                body,
                observed_planning_revision: *self
                    .candidate_planning_revision
                    .lock()
                    .expect("workspace port candidate revision should not be poisoned"),
            }))
    }

    fn stage_planning_draft_files(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
        _files: &[PlanningDraftFileRecord],
    ) -> Result<PlanningDraftStageRecord> {
        Err(anyhow::anyhow!(
            "stage_planning_draft_files should not be called"
        ))
    }

    fn load_planning_draft_files(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
    ) -> Result<PlanningDraftLoadRecord> {
        Err(anyhow::anyhow!(
            "load_planning_draft_files should not be called"
        ))
    }

    fn replace_planning_draft_file(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
        _active_path: &str,
        _body: &str,
    ) -> Result<String> {
        Err(anyhow::anyhow!(
            "replace_planning_draft_file should not be called"
        ))
    }

    fn load_planning_workspace_files(
        &self,
        _workspace_dir: &str,
    ) -> Result<PlanningWorkspaceLoadRecord> {
        Ok(PlanningWorkspaceLoadRecord {
            result_output_markdown: self.current_result_output(),
        })
    }

    fn load_planning_workspace_candidate_files(
        &self,
        _workspace_dir: &str,
    ) -> Result<PlanningWorkspaceLoadRecord> {
        Err(anyhow::anyhow!(
            "load_planning_workspace_candidate_files should not be called"
        ))
    }

    fn commit_planning_workspace_files(
        &self,
        _workspace_dir: &str,
        record: &PlanningWorkspaceLoadRecord,
    ) -> Result<()> {
        *self
            .accepted_result_output_markdown
            .lock()
            .expect("workspace port state should not be poisoned") =
            record.result_output_markdown.clone();
        Ok(())
    }

    fn load_optional_planning_file(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
    ) -> Result<Option<String>> {
        if relative_path == RESULT_OUTPUT_FILE_PATH {
            return Ok(self.current_result_output());
        }
        Ok(Some("# Supplemental Prompt\n\nExisting.".to_string()))
    }

    fn load_optional_planning_candidate_file(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
    ) -> Result<Option<String>> {
        if relative_path == RESULT_OUTPUT_FILE_PATH {
            return Ok(self.current_candidate_result_output());
        }
        Ok(Some("# Supplemental Prompt\n\nExisting.".to_string()))
    }

    fn replace_planning_workspace_file(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
        body: Option<&str>,
    ) -> Result<()> {
        if relative_path == RESULT_OUTPUT_FILE_PATH {
            *self
                .candidate_result_output_markdown
                .lock()
                .expect("workspace port candidate state should not be poisoned") =
                body.map(str::to_string);
            *self
                .replace_calls
                .lock()
                .expect("workspace port state should not be poisoned") += 1;
            return Ok(());
        }
        Err(anyhow::anyhow!(
            "replace_planning_workspace_file should only be called for result-output"
        ))
    }

    fn remove_planning_workspace_entry(
        &self,
        _workspace_dir: &str,
        _relative_path: &str,
    ) -> Result<()> {
        Err(anyhow::anyhow!(
            "remove_planning_workspace_entry should not be called"
        ))
    }

    fn archive_rejected_planning_file(
        &self,
        _workspace_dir: &str,
        _archive_name: &str,
        _active_path: &str,
        _body: &str,
    ) -> Result<String> {
        Err(anyhow::anyhow!(
            "archive_rejected_planning_file should not be called"
        ))
    }
}

struct MissingResultOutputWorkspacePort;

impl PlanningWorkspacePort for MissingResultOutputWorkspacePort {
    fn load_planning_file_sync_candidate(
        &self,
        _workspace_dir: &str,
        _relative_path: &str,
    ) -> Result<Option<PlanningFileSyncCandidateRecord>> {
        Ok(None)
    }

    fn stage_planning_draft_files(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
        _files: &[PlanningDraftFileRecord],
    ) -> Result<PlanningDraftStageRecord> {
        Err(anyhow::anyhow!(
            "stage_planning_draft_files should not be called"
        ))
    }

    fn load_planning_draft_files(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
    ) -> Result<PlanningDraftLoadRecord> {
        Err(anyhow::anyhow!(
            "load_planning_draft_files should not be called"
        ))
    }

    fn replace_planning_draft_file(
        &self,
        _workspace_dir: &str,
        _draft_name: &str,
        _active_path: &str,
        _body: &str,
    ) -> Result<String> {
        Err(anyhow::anyhow!(
            "replace_planning_draft_file should not be called"
        ))
    }

    fn load_planning_workspace_files(
        &self,
        _workspace_dir: &str,
    ) -> Result<PlanningWorkspaceLoadRecord> {
        Ok(PlanningWorkspaceLoadRecord {
            result_output_markdown: Some("# Result Output\n\nExisting authority body.".to_string()),
        })
    }

    fn load_planning_workspace_candidate_files(
        &self,
        _workspace_dir: &str,
    ) -> Result<PlanningWorkspaceLoadRecord> {
        Err(anyhow::anyhow!(
            "load_planning_workspace_candidate_files should not be called"
        ))
    }

    fn commit_planning_workspace_files(
        &self,
        _workspace_dir: &str,
        _record: &PlanningWorkspaceLoadRecord,
    ) -> Result<()> {
        Ok(())
    }

    fn load_optional_planning_file(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
    ) -> Result<Option<String>> {
        if relative_path == RESULT_OUTPUT_FILE_PATH {
            return Ok(None);
        }
        Ok(Some("# Supplemental Prompt\n\nExisting.".to_string()))
    }

    fn load_optional_planning_candidate_file(
        &self,
        _workspace_dir: &str,
        relative_path: &str,
    ) -> Result<Option<String>> {
        if relative_path == RESULT_OUTPUT_FILE_PATH {
            return Ok(None);
        }
        Ok(Some("# Supplemental Prompt\n\nExisting.".to_string()))
    }

    fn replace_planning_workspace_file(
        &self,
        _workspace_dir: &str,
        _relative_path: &str,
        _body: Option<&str>,
    ) -> Result<()> {
        Ok(())
    }

    fn remove_planning_workspace_entry(
        &self,
        _workspace_dir: &str,
        _relative_path: &str,
    ) -> Result<()> {
        Err(anyhow::anyhow!(
            "remove_planning_workspace_entry should not be called"
        ))
    }

    fn archive_rejected_planning_file(
        &self,
        _workspace_dir: &str,
        _archive_name: &str,
        _active_path: &str,
        _body: &str,
    ) -> Result<String> {
        Err(anyhow::anyhow!(
            "archive_rejected_planning_file should not be called"
        ))
    }
}
