use super::test_support::*;
use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::{
    NoopPlanningAuthorityPort, PlanningAuthorityPort, PlanningAuthorityRuntimeProjectionSnapshot,
};
use crate::application::service::parallel_mode::pool::allocation_lock::POOL_MUTATION_LOCK_FILE;
use crate::application::service::parallel_mode::pool::lease_store::slot_lease_file_path;
use crate::application::service::parallel_mode::pool::paths::derive_default_pool_root;
use crate::application::service::parallel_mode::session_detail::store::agent_session_detail_record_path;
use crate::diagnostics::trace_event_log::AKRA_EVENT_TARGET;
use crate::domain::parallel_mode::{ParallelModePoolResetPolicy, ParallelModeSlotLeaseState};
use chrono::Utc;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

fn git_runtime()
-> crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter {
    crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new()
}

#[derive(Default)]
struct MirrorRuntime {
    existing_paths: BTreeSet<PathBuf>,
    failing_paths: BTreeSet<PathBuf>,
    removed_paths: Mutex<Vec<PathBuf>>,
}

impl MirrorRuntime {
    fn with_existing(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            existing_paths: paths.into_iter().collect(),
            ..Default::default()
        }
    }

    fn with_failure(path: PathBuf) -> Self {
        Self {
            existing_paths: BTreeSet::from([path.clone()]),
            failing_paths: BTreeSet::from([path]),
            removed_paths: Mutex::new(Vec::new()),
        }
    }

    fn removed_paths(&self) -> Vec<PathBuf> {
        self.removed_paths
            .lock()
            .expect("removed path log should not be poisoned")
            .clone()
    }
}

impl ParallelModeRuntimePort for MirrorRuntime {
    fn detect_git_repo_root(&self, workspace_dir: &str) -> Option<String> {
        Some(workspace_dir.to_string())
    }

    fn command_succeeds(&self, _program: &str, _args: &[&str]) -> bool {
        false
    }

    fn run_command(
        &self,
        _program: &str,
        _args: &[&str],
        _current_dir: Option<&str>,
    ) -> Option<String> {
        None
    }

    fn run_command_with_stdin(
        &self,
        _program: &str,
        _args: &[&str],
        _stdin_body: &str,
    ) -> Option<String> {
        None
    }

    fn find_executable(&self, _program: &str) -> Option<PathBuf> {
        None
    }

    fn gh_auth_status(&self, _repo_root: Option<&str>) -> bool {
        false
    }

    fn current_timestamp(&self) -> String {
        "2026-05-23T00:00:00Z".to_string()
    }

    fn canonicalize_best_effort(&self, path: &Path) -> PathBuf {
        path.to_path_buf()
    }

    fn path_exists(&self, path: &Path) -> bool {
        self.existing_paths.contains(path)
    }

    fn ensure_directory_exists(&self, _path: &Path) -> std::io::Result<()> {
        Ok(())
    }

    fn write_runtime_mirror_atomic(
        &self,
        _pool_root: &Path,
        _relative: &Path,
        _body: &str,
    ) -> std::io::Result<()> {
        Ok(())
    }

    fn read_runtime_mirror_optional(
        &self,
        _pool_root: &Path,
        _relative: &Path,
    ) -> std::io::Result<Option<String>> {
        Ok(None)
    }

    fn read_runtime_mirror_directory(
        &self,
        _pool_root: &Path,
        _relative: &Path,
    ) -> std::io::Result<Vec<(PathBuf, String)>> {
        Ok(Vec::new())
    }

    fn remove_runtime_mirror_file(&self, pool_root: &Path, relative: &Path) -> std::io::Result<()> {
        let path = pool_root.join(relative);
        if self.failing_paths.contains(&path) {
            return Err(std::io::Error::other("remove failed"));
        }
        if !self.existing_paths.contains(&path) {
            return Ok(());
        }
        self.removed_paths
            .lock()
            .expect("removed path log should not be poisoned")
            .push(path);
        Ok(())
    }
}

fn temp_repo_path(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "akra-pool-{prefix}-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ))
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn run_git(repo: &Path, args: &[&str]) {
    let output = crate::test_utils::git_command()
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("git command should launch");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_temp_git_repo(prefix: &str) -> PathBuf {
    let repo = temp_repo_path(prefix);
    fs::create_dir_all(&repo).expect("repo directory should be created");
    let output = crate::test_utils::git_command()
        .arg("init")
        .arg(&repo)
        .output()
        .expect("git init should launch");
    assert!(
        output.status.success(),
        "git init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    run_git(&repo, &["config", "user.email", "akra@example.test"]);
    run_git(&repo, &["config", "user.name", "Akra Test"]);
    fs::write(repo.join("README.md"), "pool test\n").expect("readme should be written");
    run_git(&repo, &["add", "README.md"]);
    run_git(&repo, &["commit", "-m", "Initial commit"]);
    run_git(&repo, &["branch", "-M", POOL_BASELINE_BRANCH]);
    let origin = repo.with_extension("origin.git");
    let origin_path = path_string(&origin);
    run_git(&repo, &["init", "--bare", "-q", origin_path.as_str()]);
    run_git(&repo, &["remote", "add", "origin", origin_path.as_str()]);
    run_git(&repo, &["push", "-q", "-u", "origin", POOL_BASELINE_BRANCH]);
    fs::canonicalize(repo).expect("repo should canonicalize")
}

fn create_detached_pool_slot(repo: &Path, slot_number: usize) -> PathBuf {
    let slot_path = derive_default_pool_root(repo).join(slot_id(slot_number));
    fs::create_dir_all(
        slot_path
            .parent()
            .expect("slot path should have pool parent"),
    )
    .expect("pool parent should be created");
    let slot_path_string = path_string(&slot_path);
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "--detach",
            slot_path_string.as_str(),
            POOL_BASELINE_BRANCH,
        ],
    );
    slot_path
}

fn create_agent_pool_slot(repo: &Path, slot_number: usize, task_slug: &str) -> PathBuf {
    let slot_path = derive_default_pool_root(repo).join(slot_id(slot_number));
    fs::create_dir_all(
        slot_path
            .parent()
            .expect("slot path should have pool parent"),
    )
    .expect("pool parent should be created");
    let branch_name = format!("akra-agent/{}/{task_slug}", slot_id(slot_number));
    let slot_path_string = path_string(&slot_path);
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "-b",
            branch_name.as_str(),
            slot_path_string.as_str(),
            POOL_BASELINE_BRANCH,
        ],
    );
    slot_path
}

fn remove_pool_artifacts(repo: &Path) {
    let pool_root = derive_default_pool_root(repo);
    if let Some(pool_workspace_root) = pool_root.parent().and_then(Path::parent) {
        let _ = fs::remove_dir_all(pool_workspace_root);
    }
    let _ = fs::remove_dir_all(repo.with_extension("origin.git"));
    let _ = fs::remove_dir_all(repo);
}

fn with_akra_event_trace<T>(body: impl FnOnce() -> T) -> T {
    let subscriber = tracing_subscriber::registry()
        .with(EnvFilter::new(format!("{AKRA_EVENT_TARGET}=debug")))
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::sink));
    tracing::subscriber::with_default(subscriber, body)
}

#[test]
fn clear_pool_runtime_mirrors_removes_present_lease_session_and_queue_paths() {
    let pool_root = PathBuf::from("/tmp/pool");
    let mut report = reset_report_for_slots(&["slot-1"]);
    report.reset_session_keys.push("slot-1@lease".to_string());
    report.reset_queue_item_ids.push("queue-1".to_string());
    let lease_path = slot_lease_file_path(&pool_root, "slot-1");
    let session_path = agent_session_detail_record_path(&pool_root, "slot-1@lease");
    let queue_path = pool_root.join(".distributor-queue").join("queue-1.json");
    let runtime = MirrorRuntime::with_existing([
        lease_path.clone(),
        session_path.clone(),
        queue_path.clone(),
    ]);

    clear_pool_runtime_mirrors_for_report(&runtime, &pool_root, &report)
        .expect("present mirrors should be removed");

    assert_eq!(
        runtime.removed_paths(),
        vec![lease_path, session_path, queue_path]
    );
}

#[test]
fn clear_pool_runtime_mirrors_reports_remove_errors_by_projection_kind() {
    let pool_root = PathBuf::from("/tmp/pool");

    let lease_path = slot_lease_file_path(&pool_root, "slot-1");
    let lease_error = clear_pool_runtime_mirrors_for_report(
        &MirrorRuntime::with_failure(lease_path),
        &pool_root,
        &reset_report_for_slots(&["slot-1"]),
    )
    .expect_err("lease mirror failure should be reported");
    assert!(lease_error.contains("failed to remove reset lease mirror"));

    let session_path = agent_session_detail_record_path(&pool_root, "slot-1@lease");
    let mut session_report = reset_report_for_slots(&[]);
    session_report
        .reset_session_keys
        .push("slot-1@lease".to_string());
    let session_error = clear_pool_runtime_mirrors_for_report(
        &MirrorRuntime::with_failure(session_path),
        &pool_root,
        &session_report,
    )
    .expect_err("session mirror failure should be reported");
    assert!(session_error.contains("failed to remove reset session mirror"));

    let queue_path = pool_root.join(".distributor-queue").join("queue-1.json");
    let mut queue_report = reset_report_for_slots(&[]);
    queue_report
        .reset_queue_item_ids
        .push("queue-1".to_string());
    let queue_error = clear_pool_runtime_mirrors_for_report(
        &MirrorRuntime::with_failure(queue_path),
        &pool_root,
        &queue_report,
    )
    .expect_err("queue mirror failure should be reported");
    assert!(queue_error.contains("failed to remove reset distributor mirror"));
}

#[test]
fn inspection_and_reset_entrypoints_surface_blocked_boards_for_non_git_workspaces() {
    let workspace = std::env::temp_dir().join(format!(
        "akra-pool-non-git-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&workspace).expect("non-git workspace should be created");
    let workspace_dir = workspace.to_string_lossy().to_string();
    let planning_authority = NoopPlanningAuthorityPort::default();

    let blocked_pool = inspect_pool_board(&planning_authority, &workspace_dir);
    let inspected = inspect_pool_board_and_context(&planning_authority, &workspace_dir)
        .expect_err("non-git workspace should block inspection");
    let reset_error = reset_pool_for_parallel_enable(
        &planning_authority,
        &git_runtime(),
        &workspace_dir,
        ParallelModePoolResetPolicy::ProtectLive,
    )
    .expect_err("non-git workspace should block reset");

    assert!(blocked_pool.reconcile_status.contains("git repository"));
    assert_eq!(inspected.1, "repository inspection failed");
    assert_eq!(reset_error, "git repository is unavailable");

    let _ = fs::remove_dir_all(workspace);
}

#[test]
fn low_level_context_loaders_report_missing_git_inventory_or_baseline() {
    let workspace = std::env::temp_dir().join(format!(
        "akra-pool-context-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&workspace).expect("workspace should be created");
    let workspace_dir = workspace.to_string_lossy().to_string();
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();

    assert!(load_worktree_records(&runtime, &workspace_dir).is_none());
    assert_eq!(
        load_pool_runtime_context_from_roots(
            &runtime,
            &NoopPlanningAuthorityPort::default(),
            &workspace_dir,
            &workspace
        )
        .expect_err("missing baseline should block context load"),
        "pool baseline is unavailable during inspection"
    );

    let _ = fs::remove_dir_all(workspace);
}

#[test]
fn persistent_mutation_lock_alone_does_not_claim_an_existing_pool() {
    let pool_root = std::env::temp_dir().join(format!(
        "akra-pool-managed-state-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    fs::create_dir_all(&pool_root).expect("pool root should create");
    fs::write(pool_root.join(POOL_MUTATION_LOCK_FILE), "owner\n")
        .expect("persistent mutation lock fixture should write");
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();

    assert!(!pool_root_has_managed_state(&runtime, &pool_root));
    fs::create_dir(pool_root.join(".leases")).expect("managed pool metadata should create");
    assert!(pool_root_has_managed_state(&runtime, &pool_root));

    let _ = fs::remove_dir_all(pool_root);
}

#[test]
fn pool_entrypoints_report_canonical_root_failures() {
    let repo = init_temp_git_repo("canonical-root-failure");
    let workspace = path_string(&repo);
    let planning_authority = NoopPlanningAuthorityPort::default()
        .with_authority_location_error("authority location failed");

    let reset_error = reset_pool_for_parallel_enable(
        &planning_authority,
        &git_runtime(),
        &workspace,
        ParallelModePoolResetPolicy::ProtectLive,
    )
    .expect_err("canonical root failure should block reset");
    assert_eq!(reset_error, "canonical repository root is unavailable");

    let reconcile_error =
        reconcile_pool_board_and_context(&planning_authority, &git_runtime(), &workspace)
            .expect_err("canonical root failure should block reconcile");
    let (pool, detail) = *reconcile_error;
    assert!(
        pool.reconcile_status
            .contains("canonical repository root is unavailable")
    );
    assert_eq!(detail, "canonical root inspection failed");

    let context_error = load_pool_runtime_context(&planning_authority, &workspace)
        .expect_err("canonical root failure should block context load");
    assert_eq!(
        context_error,
        (
            "reconcile failed / canonical repository root is unavailable",
            "canonical root inspection failed"
        )
    );

    let lease_error = resolve_workspace_slot_lease(&planning_authority, &workspace)
        .expect_err("canonical root failure should block lease resolution");
    assert_eq!(lease_error, "canonical root inspection failed");

    remove_pool_artifacts(&repo);
}

#[test]
fn pool_reset_surfaces_authority_projection_write_failures() {
    let clear_repo = init_temp_git_repo("clear-projection-failure");
    let clear_workspace = path_string(&clear_repo);
    let clear_authority = NoopPlanningAuthorityPort::default()
        .with_clear_parallel_runtime_projections_error("clear failed");

    let clear_error = reset_pool_for_parallel_enable(
        &clear_authority,
        &git_runtime(),
        &clear_workspace,
        ParallelModePoolResetPolicy::ForceDisposable,
    )
    .expect_err("projection clear failure should be reported");
    assert!(clear_error.contains("parallel runtime projection clear failed after initial reset"));
    assert!(clear_error.contains("clear failed"));
    remove_pool_artifacts(&clear_repo);

    let task_clear_repo = init_temp_git_repo("task-clear-projection-failure");
    let task_clear_workspace = path_string(&task_clear_repo);
    let mut projection = PlanningAuthorityRuntimeProjectionSnapshot::default();
    projection.distributor_queue_records.push(queue_record(
        "queue-blocked",
        "slot-1",
        "task-blocked",
    ));
    let task_clear_authority = NoopPlanningAuthorityPort::default()
        .with_runtime_projection(projection)
        .with_clear_parallel_runtime_projections_for_tasks_error("task clear failed");

    let task_clear_error = reset_pool_for_parallel_enable(
        &task_clear_authority,
        &git_runtime(),
        &task_clear_workspace,
        ParallelModePoolResetPolicy::ForceDisposable,
    )
    .expect_err("task projection clear failure should be reported");
    assert!(task_clear_error.contains("parallel dispatch block clear failed after initial reset"));
    assert!(task_clear_error.contains("task clear failed"));
    remove_pool_artifacts(&task_clear_repo);

    let apply_repo = init_temp_git_repo("apply-reset-report-failure");
    let apply_workspace = path_string(&apply_repo);
    create_detached_pool_slot(&apply_repo, 1);
    let apply_authority = NoopPlanningAuthorityPort::default()
        .with_apply_parallel_pool_reset_report_error("apply failed");

    let apply_error = reset_pool_for_parallel_enable(
        &apply_authority,
        &git_runtime(),
        &apply_workspace,
        ParallelModePoolResetPolicy::ProtectLive,
    )
    .expect_err("reset report application failure should be reported");
    assert!(apply_error.contains("parallel runtime projection reset report failed"));
    assert!(apply_error.contains("apply failed"));
    remove_pool_artifacts(&apply_repo);
}

#[test]
fn utility_helpers_cover_pool_ids_heads_and_reconcile_action_flags() {
    assert_eq!(slot_id(7), "slot-7");
    assert_eq!(short_sha("abcdef1234567890"), "abcdef1");

    assert!(!PoolReconcileExecution::default().has_actions());
    assert!(
        PoolReconcileExecution {
            created_baseline_branch: true,
            ..Default::default()
        }
        .has_actions()
    );
    assert!(
        PoolReconcileExecution {
            created_pool_root: true,
            ..Default::default()
        }
        .has_actions()
    );
    assert!(
        PoolReconcileExecution {
            provisioned_slots: 1,
            ..Default::default()
        }
        .has_actions()
    );
    assert!(
        PoolReconcileExecution {
            cleaned_slots: 1,
            ..Default::default()
        }
        .has_actions()
    );

    let repo = init_temp_git_repo("utility");
    let head_sha = resolve_workspace_head_sha(&repo).expect("repo head should resolve");

    assert_eq!(head_sha.len(), 40);
    assert!(resolve_workspace_head_sha(&repo.join("missing")).is_none());

    remove_pool_artifacts(&repo);
}

#[test]
fn resolve_workspace_slot_lease_reports_duplicate_detached_and_branch_mismatch_edges() {
    let adapter = SqlitePlanningAuthorityAdapter::new();

    let duplicate_repo = init_temp_git_repo("duplicate-lease");
    let duplicate_workspace = path_string(&duplicate_repo);
    let mut first_lease = lease(
        "slot-1",
        "task-a",
        ParallelModeSlotLeaseState::Leased,
        "2020-01-01T00:00:00Z",
    );
    first_lease.worktree_path = duplicate_workspace.clone();
    first_lease.branch_name = POOL_BASELINE_BRANCH.to_string();
    let mut second_lease = lease(
        "slot-2",
        "task-b",
        ParallelModeSlotLeaseState::Leased,
        "2020-01-01T00:01:00Z",
    );
    second_lease.worktree_path = duplicate_workspace.clone();
    second_lease.branch_name = POOL_BASELINE_BRANCH.to_string();
    adapter
        .upsert_runtime_slot_lease(&duplicate_workspace, &first_lease)
        .expect("first duplicate lease should be stored");
    adapter
        .upsert_runtime_slot_lease(&duplicate_workspace, &second_lease)
        .expect("second duplicate lease should be stored");

    let duplicate_error = resolve_workspace_slot_lease(&adapter, &duplicate_workspace)
        .expect_err("duplicate worktree lease should be rejected");
    assert!(duplicate_error.contains("matched multiple slot leases"));

    let detached_repo = init_temp_git_repo("detached-lease");
    let detached_workspace = path_string(&detached_repo);
    let mut detached_lease = lease(
        "slot-1",
        "task-detached",
        ParallelModeSlotLeaseState::Leased,
        "2020-01-01T00:02:00Z",
    );
    detached_lease.worktree_path = detached_workspace.clone();
    detached_lease.branch_name = POOL_BASELINE_BRANCH.to_string();
    adapter
        .upsert_runtime_slot_lease(&detached_workspace, &detached_lease)
        .expect("detached lease should be stored");
    run_git(&detached_repo, &["checkout", "--detach", "HEAD"]);

    let detached_error = resolve_workspace_slot_lease(&adapter, &detached_workspace)
        .expect_err("detached workspace should not resolve as a lease owner");
    assert!(
        detached_error.contains("does not currently resolve to a branch")
            || detached_error.contains("is on `HEAD` but slot lease expects"),
        "unexpected detached lease error: {detached_error}"
    );

    let mismatch_repo = init_temp_git_repo("branch-mismatch");
    let mismatch_workspace = path_string(&mismatch_repo);
    let mut mismatch_lease = lease(
        "slot-1",
        "task-mismatch",
        ParallelModeSlotLeaseState::Leased,
        "2020-01-01T00:03:00Z",
    );
    mismatch_lease.worktree_path = mismatch_workspace.clone();
    mismatch_lease.branch_name = "akra-agent/slot-1/task-mismatch".to_string();
    adapter
        .upsert_runtime_slot_lease(&mismatch_workspace, &mismatch_lease)
        .expect("mismatch lease should be stored");

    let mismatch_error = resolve_workspace_slot_lease(&adapter, &mismatch_workspace)
        .expect_err("branch mismatch should be rejected");
    assert!(mismatch_error.contains("slot lease expects `akra-agent/slot-1/task-mismatch`"));

    remove_pool_artifacts(&duplicate_repo);
    remove_pool_artifacts(&detached_repo);
    remove_pool_artifacts(&mismatch_repo);
}

#[test]
fn traced_parallel_enable_reset_covers_live_blocker_and_reset_event_payloads() {
    let repo = init_temp_git_repo("traced-reset-events");
    let workspace = path_string(&repo);
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let live_slot_path = create_agent_pool_slot(&repo, 1, "task-live");
    let reset_slot_path = create_detached_pool_slot(&repo, 2);
    let mut running_lease = lease(
        "slot-1",
        "task-live",
        ParallelModeSlotLeaseState::Running,
        "2020-01-01T00:00:00Z",
    );
    running_lease.worktree_path = path_string(&live_slot_path);
    adapter
        .upsert_runtime_slot_lease(&workspace, &running_lease)
        .expect("running lease should be stored");

    let report = with_akra_event_trace(|| {
        reset_pool_for_parallel_enable(
            &adapter,
            &git_runtime(),
            &workspace,
            ParallelModePoolResetPolicy::ProtectLive,
        )
    })
    .expect("protect-live reset should report live blocker and reset idle slot");

    assert_eq!(report.live_blocker_count(), 1);
    assert_eq!(report.succeeded_reset_slot_count(), 1);
    assert!(live_slot_path.join(".git").exists());
    assert!(reset_slot_path.join(".git").exists());

    remove_pool_artifacts(&repo);
}
