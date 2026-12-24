use super::{
    ParallelModeTurnService, ParallelOfficialCompletionDurableProof,
    ParallelOfficialCompletionFinalizeFailureStage, ParallelOfficialCompletionFinalizeOutcome,
};
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::port::conversation_stream::ConversationStreamEvent;
use crate::application::port::outbound::github_automation_port::{
    GithubAutomationCapabilities, GithubAutomationPort, GithubAutomationPullRequest,
    GithubRepositoryVisibility,
};
use crate::application::service::parallel_mode::ParallelModeService;
use crate::application::service::parallel_mode::automation_guard::ParallelModeAutomationGuard;
use crate::application::service::parallel_mode::pool::lease_store::write_slot_lease;
use crate::application::service::parallel_mode::pool::paths::derive_default_pool_root;
use crate::application::service::parallel_mode::session_detail::store::agent_session_detail_record_path;
use crate::domain::parallel_mode::{
    ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot, ParallelModeCapabilityState,
    ParallelModeSlotLeaseRequest,
};
use crate::domain::turn_terminal::{
    ConversationTurnApplicationDelivery, ConversationTurnApplicationDeliveryFailure,
    ConversationTurnError, ConversationTurnTerminalOutcome, ConversationTurnTerminalReceipt,
    ConversationTurnTerminalUncertainty,
};
use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
struct TempGitWorkspace {
    root: String,
    origin_root: String,
}
impl TempGitWorkspace {
    fn new(prefix: &str) -> Self {
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
        fs::create_dir_all(&root).expect("temp git workspace should be created");
        run_git(&root, &["init"]);
        run_git(&root, &["config", "user.name", "RefinedStone"]);
        run_git(&root, &["config", "user.email", "chem.en.9273@gmail.com"]);
        fs::write(root.join("README.md"), "temp repo\n")
            .expect("temp git workspace seed file should write");
        run_git(&root, &["add", "README.md"]);
        run_git(&root, &["commit", "-m", "Initial commit"]);
        run_git(&root, &["branch", "akra"]);
        run_git(&root, &["branch", "prerelease"]);
        let origin = root.with_extension("origin.git");
        let origin_path = origin
            .to_str()
            .expect("temp origin path should be valid utf-8");
        run_git(&root, &["init", "--bare", "-q", origin_path]);
        run_git(&root, &["remote", "add", "origin", origin_path]);
        run_git(&root, &["push", "-q", "-u", "origin", "prerelease"]);

        Self {
            root: root.display().to_string(),
            origin_root: origin.display().to_string(),
        }
    }
}
impl Drop for TempGitWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(&self.origin_root);
    }
}
fn create_temp_directory(prefix: &str) -> String {
    let unique_suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be valid")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
    fs::create_dir_all(&root).expect("temp directory should be created");
    root.display().to_string()
}
fn run_git(repo_root: &std::path::Path, args: &[&str]) {
    let status = crate::test_utils::git_command()
        .current_dir(repo_root)
        .args(args)
        .status()
        .expect("git command should launch");
    assert!(
        status.success(),
        "git command failed: git {}",
        args.join(" ")
    );
}
#[derive(Debug)]
struct LocalGithubAutomationPort;
impl GithubAutomationPort for LocalGithubAutomationPort {
    fn inspect_capabilities(&self, _repo_root: &str) -> GithubAutomationCapabilities {
        let ready = |key| {
            ParallelModeCapabilitySnapshot::new(
                key,
                ParallelModeCapabilityState::Ready,
                "test capability ready",
                None,
            )
        };
        GithubAutomationCapabilities::new(
            ready(ParallelModeCapabilityKey::PushRemote),
            ready(ParallelModeCapabilityKey::GhBinary),
            ready(ParallelModeCapabilityKey::GhAuth),
        )
    }
    fn repository_identity(&self, _repo_root: &str) -> anyhow::Result<String> {
        Ok("RefinedStone/codex-exec-loop".to_string())
    }
    fn repository_visibility(
        &self,
        _repo_root: &str,
    ) -> anyhow::Result<GithubRepositoryVisibility> {
        Ok(GithubRepositoryVisibility::Private)
    }
    fn repository_identity_for_push_url(
        &self,
        repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
    ) -> anyhow::Result<String> {
        self.repository_identity(repo_root)
    }
    fn repository_visibility_for_push_url(
        &self,
        repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
    ) -> anyhow::Result<GithubRepositoryVisibility> {
        self.repository_visibility(repo_root)
    }
    fn credential_redacted_push_url_for_remote(
        &self,
        repo_root: &str,
        push_remote: &str,
    ) -> anyhow::Result<String> {
        let output = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["remote", "get-url", "--push", push_remote])
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "test push remote URL is unavailable"
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_string())
    }
    fn remote_branch_names_for_prefix_for_delivery_target(
        &self,
        repo_root: &str,
        _push_remote: &str,
        credential_redacted_push_url: &str,
        branch_prefix: &str,
    ) -> anyhow::Result<Vec<String>> {
        let remote_pattern = format!("refs/heads/{branch_prefix}*");
        let output = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args([
                "ls-remote",
                "--heads",
                credential_redacted_push_url,
                remote_pattern.as_str(),
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "test remote branch listing failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let stdout = String::from_utf8(output.stdout)?;
        stdout
            .lines()
            .map(|line| {
                let (_, remote_ref) = line
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| anyhow::anyhow!("test remote branch row is malformed"))?;
                remote_ref
                    .trim()
                    .strip_prefix("refs/heads/")
                    .map(str::to_string)
                    .ok_or_else(|| anyhow::anyhow!("test remote branch ref is malformed"))
            })
            .collect()
    }
    fn fetch_branch_to_tracking_ref_for_delivery_target(
        &self,
        repo_root: &str,
        _push_remote: &str,
        credential_redacted_push_url: &str,
        branch_name: &str,
        tracking_ref: &str,
    ) -> anyhow::Result<String> {
        let refspec = format!("+refs/heads/{branch_name}:{tracking_ref}");
        let status = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["fetch", "--quiet", credential_redacted_push_url, &refspec])
            .status()?;
        anyhow::ensure!(status.success(), "test frozen-target fetch failed");
        let output = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["rev-parse", tracking_ref])
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "test tracking ref could not be resolved"
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_string())
    }
    fn push_branch(
        &self,
        _repo_root: &str,
        _branch_name: &str,
        _force_with_lease: bool,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn ensure_pull_request(
        &self,
        _repo_root: &str,
        base_branch: &str,
        head_branch: &str,
        _title: &str,
        _body: &str,
    ) -> anyhow::Result<GithubAutomationPullRequest> {
        Ok(GithubAutomationPullRequest::new(
            1,
            "https://example.invalid/pr/1",
            "OPEN",
            base_branch,
            head_branch,
            false,
        ))
    }
    fn inspect_pull_request(
        &self,
        _repo_root: &str,
        pr_number: u64,
    ) -> anyhow::Result<GithubAutomationPullRequest> {
        Ok(GithubAutomationPullRequest::new(
            pr_number,
            "https://example.invalid/pr/1",
            "OPEN",
            "prerelease",
            "akra-agent/test",
            false,
        ))
    }
    fn push_integration_branch(
        &self,
        _repo_root: &str,
        _branch_name: &str,
        _expected_old_commit_sha: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn close_pull_request(&self, _repo_root: &str, _pr_number: u64) -> anyhow::Result<()> {
        Ok(())
    }
}
fn test_parallel_mode_service() -> ParallelModeService {
    crate::test_utils::install_test_runtime_roots();
    ParallelModeService::new(
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        Arc::new(LocalGithubAutomationPort),
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    )
}
#[test]
fn guarded_turn_service_tracks_active_epoch_and_cancellation() {
    let guard = ParallelModeAutomationGuard::default();
    let service = ParallelModeTurnService::new(test_parallel_mode_service())
        .with_automation_guard(guard.clone());

    assert!(!service.automation_epoch_is_active("/workspace", 7));
    guard.activate("/workspace", 7);
    assert!(service.automation_epoch_is_active("/workspace", 7));
    guard.cancel("/workspace");
    assert!(!service.automation_epoch_is_active("/workspace", 7));
}
#[test]
fn closed_epoch_still_persists_successful_official_refresh_as_commit_ready() {
    let workspace = TempGitWorkspace::new("parallel-closed-epoch-commit-ready");
    let parallel_service = test_parallel_mode_service();
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(&workspace.root)
        .expect("pool should initialize");
    let lease = parallel_service
        .acquire_slot_lease(
            &workspace.root,
            ParallelModeSlotLeaseRequest::from_task_identity(
                "task-closed-epoch",
                "Preserve completed result",
            ),
        )
        .expect("slot should lease");
    parallel_service
        .mark_workspace_slot_running(&lease.worktree_path)
        .expect("slot should become running");
    parallel_service
        .mark_workspace_official_completion_refreshing(&lease.worktree_path)
        .expect("official refresh state should persist");

    let guard = ParallelModeAutomationGuard::default();
    guard.activate(workspace.root.clone(), 7);
    let turn_service =
        ParallelModeTurnService::new(parallel_service.clone()).with_automation_guard(guard.clone());
    guard.cancel(&workspace.root);

    let outcome = turn_service.finalize_official_completion_success_for_epoch(
        &lease.worktree_path,
        &workspace.root,
        7,
        "official ledger refresh succeeded",
    );
    let notices = match outcome {
        ParallelOfficialCompletionFinalizeOutcome::Durable { notices, proof, .. } => {
            assert_eq!(
                proof,
                ParallelOfficialCompletionDurableProof::CommitReadyAwaitingAutomation
            );
            notices
        }
        ParallelOfficialCompletionFinalizeOutcome::Failed { notices, stage } => {
            panic!(
                "closed epoch should preserve durable commit-ready state, not fail at {stage:?}: {notices:?}"
            )
        }
    };

    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("durably marked commit-ready"))
    );
    let snapshot = parallel_service.build_passive_supervisor_snapshot(&workspace.root, None);
    let detail = snapshot
        .detail
        .session
        .as_ref()
        .expect("commit-ready session detail should remain durable");
    assert_eq!(detail.state_label, "commit_ready");
    assert_eq!(snapshot.distributor.queue_depth(), 0);
}

#[test]
fn commit_ready_authority_proof_survives_runtime_mirror_failure() {
    let workspace = TempGitWorkspace::new("parallel-commit-ready-mirror-failure");
    let parallel_service = test_parallel_mode_service();
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(&workspace.root)
        .expect("pool should initialize");
    let lease = parallel_service
        .acquire_slot_lease(
            &workspace.root,
            ParallelModeSlotLeaseRequest::from_task_identity(
                "task-mirror-failure",
                "Preserve authority proof",
            ),
        )
        .expect("slot should lease");
    parallel_service
        .mark_workspace_slot_running(&lease.worktree_path)
        .expect("slot should become running");
    parallel_service
        .mark_workspace_official_completion_refreshing(&lease.worktree_path)
        .expect("official refresh state should persist");

    let repo_root = fs::canonicalize(&workspace.root).expect("repo root should canonicalize");
    let detail_path = agent_session_detail_record_path(
        &derive_default_pool_root(&repo_root),
        &lease.session_key(),
    );
    fs::remove_file(&detail_path).expect("existing session mirror should be removable");
    fs::create_dir(&detail_path).expect("directory collision should fail mirror replacement");

    let guard = ParallelModeAutomationGuard::default();
    guard.activate(workspace.root.clone(), 8);
    let turn_service =
        ParallelModeTurnService::new(parallel_service.clone()).with_automation_guard(guard.clone());
    guard.cancel(&workspace.root);
    let outcome = turn_service.finalize_official_completion_success_for_epoch(
        &lease.worktree_path,
        &workspace.root,
        8,
        "official ledger refresh succeeded",
    );

    let notices = match outcome {
        ParallelOfficialCompletionFinalizeOutcome::Durable { notices, proof, .. } => {
            assert_eq!(
                proof,
                ParallelOfficialCompletionDurableProof::CommitReadyAwaitingAutomation
            );
            notices
        }
        ParallelOfficialCompletionFinalizeOutcome::Failed { notices, stage } => {
            panic!("authority proof must survive mirror failure at {stage:?}: {notices:?}")
        }
    };
    assert!(notices.iter().any(|notice| {
            notice.contains(
                "commit-ready authority proof was persisted, but its runtime mirror could not be updated",
            )
        }));
    let snapshot = parallel_service.build_passive_supervisor_snapshot(&workspace.root, None);
    assert_eq!(
        snapshot
            .detail
            .session
            .as_ref()
            .map(|detail| detail.state_label.as_str()),
        Some("commit_ready")
    );
}

#[test]
fn post_turn_delivery_rejects_a_reused_slot_generation() {
    let workspace = TempGitWorkspace::new("parallel-post-turn-generation-race");
    let parallel_service = test_parallel_mode_service();
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(&workspace.root)
        .expect("pool should initialize");
    let acquired_lease = parallel_service
        .acquire_slot_lease(
            &workspace.root,
            ParallelModeSlotLeaseRequest::from_task_identity(
                "task-old-generation",
                "Old post-turn continuation",
            ),
        )
        .expect("old slot generation should lease");
    let old_lease = parallel_service
        .mark_workspace_slot_running(&acquired_lease.worktree_path)
        .expect("old slot generation should become running")
        .expect("old slot generation should still match");
    parallel_service
        .mark_workspace_official_completion_refreshing(&old_lease.worktree_path)
        .expect("old official refresh state should persist");

    let guard = ParallelModeAutomationGuard::default();
    guard.activate(workspace.root.clone(), 11);
    let turn_service =
        ParallelModeTurnService::new(parallel_service.clone()).with_automation_guard(guard);
    let expected_old_lease = match turn_service
        .mark_official_completion_success_for_post_turn_for_lease(
            &old_lease,
            "old official ledger refresh succeeded",
        ) {
        ParallelOfficialCompletionFinalizeOutcome::Durable {
            proof,
            expected_lease,
            ..
        } => {
            assert_eq!(
                proof,
                ParallelOfficialCompletionDurableProof::CommitReadyRecord
            );
            assert!(expected_lease.same_generation_as(&old_lease));
            expected_lease
        }
        ParallelOfficialCompletionFinalizeOutcome::Failed { notices, stage } => {
            panic!("old commit-ready proof should persist at {stage:?}: {notices:?}")
        }
    };

    let authority = SqlitePlanningAuthorityAdapter::new();
    let repo_root = fs::canonicalize(&workspace.root).expect("repo root should canonicalize");
    let pool_root = derive_default_pool_root(&repo_root);
    let mut replacement = (*expected_old_lease).clone();
    replacement.task_id = "task-replacement-generation".to_string();
    replacement.task_title = "Replacement post-turn continuation".to_string();
    replacement.agent_id = "agent-replacement-generation".to_string();
    replacement.lease_generation = Some("f".repeat(64));
    replacement.leased_at = "2026-07-12T00:00:00Z".to_string();
    replacement.running_started_at = Some("2026-07-12T00:00:01Z".to_string());
    write_slot_lease(
        &authority,
        &GitParallelModeRuntimeAdapter::new(),
        &workspace.root,
        &pool_root,
        &replacement,
    )
    .expect("replacement slot generation should persist");
    assert!(!replacement.same_generation_as(&expected_old_lease));
    parallel_service
        .mark_workspace_official_completion_refreshing(&replacement.worktree_path)
        .expect("replacement official refresh state should persist")
        .expect("replacement running lease should resolve for official refresh");
    parallel_service
        .mark_workspace_commit_ready(
            &replacement.worktree_path,
            "replacement official ledger refresh succeeded",
        )
        .expect("replacement commit-ready state should persist")
        .expect("replacement running lease should match");

    let continuation_gate = crate::domain::planning::PostTurnContinuationGate::default();
    let outcome = turn_service.run_official_completion_delivery_tick_for_post_turn(
        &expected_old_lease,
        &workspace.root,
        11,
        &continuation_gate.capture(),
    );
    match outcome {
        ParallelOfficialCompletionFinalizeOutcome::Failed { notices, stage } => {
            assert_eq!(
                stage,
                ParallelOfficialCompletionFinalizeFailureStage::DistributorEnqueue
            );
            assert!(notices.iter().any(|notice| {
                notice.contains("current running lease or commit-ready session no longer matched")
            }));
        }
        ParallelOfficialCompletionFinalizeOutcome::Durable { notices, proof, .. } => {
            panic!("stale post-turn continuation must not produce {proof:?}: {notices:?}")
        }
    }
    let projections = SqlitePlanningAuthorityAdapter::load_runtime_projections(&workspace.root)
        .expect("authority projections should remain readable");
    assert!(projections.distributor_queue_records.is_empty());
    let replacement_detail = projections
        .session_details
        .iter()
        .find(|detail| detail.session_key == replacement.session_key())
        .expect("replacement session detail should remain present");
    assert_eq!(replacement_detail.state_label, "commit_ready");
}
#[test]
fn stream_lifecycle_releases_unstarted_slot_after_terminal_failure() {
    let workspace = TempGitWorkspace::new("parallel-stream-lifecycle-release");
    let parallel_service = test_parallel_mode_service();
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(&workspace.root)
        .expect("pool should initialize for stream lifecycle test");
    let lease = parallel_service
        .acquire_slot_lease(
            &workspace.root,
            ParallelModeSlotLeaseRequest::from_task_identity(
                "task-stream-lifecycle",
                "Stream lifecycle release",
            ),
        )
        .expect("slot lease should be acquired");
    let turn_service = ParallelModeTurnService::new(parallel_service.clone());
    let mut lifecycle = turn_service.stream_lifecycle(lease.worktree_path);

    let event_outcome = lifecycle.observe_event(&ConversationStreamEvent::Failed {
        message: "startup failed".to_string(),
    });
    assert!(event_outcome.should_stop_stream_forwarding);
    assert!(!event_outcome.invalidate_supervisor_snapshot);
    assert!(event_outcome.runtime_notice.is_none());

    let completion = lifecycle.finalize_after_stream_completion(true);
    assert!(completion.invalidate_supervisor_snapshot);
    assert!(
        completion
            .runtime_notice
            .as_deref()
            .is_some_and(|notice| { notice.contains("slot lease released after startup failure") })
    );
    let supervisor = parallel_service.build_supervisor_snapshot(&workspace.root, true, None);
    assert_eq!(supervisor.pool.leased_slots, 0);
}
#[test]
fn stream_lifecycle_stops_on_any_terminal_but_only_accepts_confirmed_completion() {
    let service = ParallelModeTurnService::new(test_parallel_mode_service());
    let confirmed =
        ConversationTurnTerminalReceipt::completed("thread-1", "turn-completed", Vec::new())
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed);
    let interrupted = ConversationTurnTerminalReceipt::new(
        "thread-1",
        "turn-interrupted",
        ConversationTurnTerminalOutcome::Interrupted,
    )
    .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed);
    let unconfirmed =
        ConversationTurnTerminalReceipt::completed("thread-1", "turn-unconfirmed", Vec::new())
            .with_application_delivery(ConversationTurnApplicationDelivery::Unconfirmed(
                ConversationTurnApplicationDeliveryFailure::Full,
            ));

    let mut successful_lifecycle = service.stream_lifecycle("/tmp/no-slot-success");
    let successful = successful_lifecycle
        .observe_event(&ConversationStreamEvent::TurnTerminal { receipt: confirmed });
    assert!(successful.should_stop_stream_forwarding);
    assert!(!successful_lifecycle.saw_failed_event);

    for (workspace, receipt) in [
        ("/tmp/no-slot-interrupted", interrupted),
        ("/tmp/no-slot-unconfirmed", unconfirmed),
    ] {
        let mut lifecycle = service.stream_lifecycle(workspace);
        let outcome = lifecycle.observe_event(&ConversationStreamEvent::TurnTerminal { receipt });
        assert!(outcome.should_stop_stream_forwarding);
        assert!(lifecycle.saw_failed_event);
        assert!(lifecycle.saw_failed_before_turn_started);
    }
}

#[test]
fn running_leases_persist_failed_detail_for_every_non_success_terminal_receipt() {
    let receipts = [
        (
            "interrupted",
            ConversationTurnTerminalReceipt::new(
                "thread-interrupted",
                "turn-interrupted",
                ConversationTurnTerminalOutcome::Interrupted,
            )
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
            "interrupted",
        ),
        (
            "failed",
            ConversationTurnTerminalReceipt::new(
                "thread-failed",
                "turn-failed",
                ConversationTurnTerminalOutcome::Failed {
                    error: ConversationTurnError::new("worker failed", None::<&str>, None),
                },
            )
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
            "failed: worker failed",
        ),
        (
            "unknown",
            ConversationTurnTerminalReceipt::new(
                "thread-unknown",
                "turn-unknown",
                ConversationTurnTerminalOutcome::Unknown {
                    reason: ConversationTurnTerminalUncertainty::protocol_inconsistency(
                        "terminal proof was inconsistent",
                    ),
                    observed_error: None,
                },
            )
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
            "unknown: terminal proof was inconsistent",
        ),
        (
            "unconfirmed",
            ConversationTurnTerminalReceipt::completed(
                "thread-unconfirmed",
                "turn-unconfirmed",
                Vec::new(),
            )
            .with_application_delivery(
                ConversationTurnApplicationDelivery::Unconfirmed(
                    ConversationTurnApplicationDeliveryFailure::DeadlineExceeded,
                ),
            ),
            "application delivery unconfirmed",
        ),
    ];

    for (label, receipt, expected_failure_detail) in receipts {
        let workspace = TempGitWorkspace::new(&format!("parallel-running-terminal-{label}"));
        let parallel_service = test_parallel_mode_service();
        parallel_service
            .reset_pool_on_parallel_initial_setup_report(&workspace.root)
            .expect("pool should initialize for terminal failure case");
        let lease = parallel_service
            .acquire_slot_lease(
                &workspace.root,
                ParallelModeSlotLeaseRequest::from_task_identity(
                    format!("task-terminal-{label}"),
                    format!("Terminal {label}"),
                ),
            )
            .expect("slot lease should be acquired");
        let turn_service = ParallelModeTurnService::new(parallel_service.clone());
        let mut lifecycle = turn_service.stream_lifecycle_for_lease(lease.clone());

        let thread_prepared = lifecycle.observe_event(&ConversationStreamEvent::ThreadPrepared {
            thread_id: receipt.thread_id.clone(),
            title: format!("Terminal {label}"),
            cwd: lease.worktree_path.clone(),
            runtime_envelope: Box::default(),
        });
        assert!(thread_prepared.invalidate_supervisor_snapshot);
        let turn_started = lifecycle.observe_event(&ConversationStreamEvent::TurnStarted {
            turn_id: receipt.turn_id.clone(),
            runtime_request: Box::default(),
        });
        assert!(turn_started.invalidate_supervisor_snapshot);
        assert!(lifecycle.saw_turn_started);

        let terminal = lifecycle.observe_event(&ConversationStreamEvent::TurnTerminal { receipt });
        assert!(terminal.should_stop_stream_forwarding);
        assert!(terminal.invalidate_supervisor_snapshot);
        assert!(terminal.runtime_notice.as_deref().is_some_and(|notice| {
            notice.contains("running slot recorded failed after non-success terminal")
                && notice.contains(expected_failure_detail)
        }));
        let completion = lifecycle.finalize_after_stream_completion(false);
        assert!(completion.runtime_notice.is_none());
        assert!(!completion.invalidate_supervisor_snapshot);

        let supervisor = parallel_service.build_passive_supervisor_snapshot(&workspace.root, None);
        let detail = supervisor
            .detail
            .session
            .as_ref()
            .expect("failed session detail should remain visible");
        assert_eq!(detail.session_key, lease.session_key());
        assert_eq!(detail.state_label, "failed");
        assert_eq!(detail.completion_state_label, "failed");
        assert!(
            detail
                .authority_refresh_outcome
                .contains(expected_failure_detail)
        );
        let roster_entry = supervisor
            .roster
            .entries
            .iter()
            .find(|entry| entry.slot_id == lease.slot_id)
            .expect("failed running lease should remain in the roster");
        assert_eq!(roster_entry.state_label, "failed");
    }
}

#[test]
fn producer_return_failure_after_turn_started_persists_generic_failed_detail() {
    let workspace = TempGitWorkspace::new("parallel-running-producer-return-failure");
    let parallel_service = test_parallel_mode_service();
    parallel_service
        .reset_pool_on_parallel_initial_setup_report(&workspace.root)
        .expect("pool should initialize for producer return failure");
    let lease = parallel_service
        .acquire_slot_lease(
            &workspace.root,
            ParallelModeSlotLeaseRequest::from_task_identity(
                "task-producer-return-failure",
                "Producer return failure",
            ),
        )
        .expect("slot lease should be acquired");
    let turn_service = ParallelModeTurnService::new(parallel_service.clone());
    let mut lifecycle = turn_service.stream_lifecycle_for_lease(lease.clone());
    lifecycle.observe_event(&ConversationStreamEvent::TurnStarted {
        turn_id: "turn-producer-return-failure".to_string(),
        runtime_request: Box::default(),
    });

    let completion = lifecycle.finalize_after_stream_completion(true);
    assert!(completion.invalidate_supervisor_snapshot);
    assert!(completion.runtime_notice.as_deref().is_some_and(|notice| {
            notice.contains("running slot recorded failed after non-success terminal")
                && notice.contains(
                    "conversation stream ended without a confirmed successful terminal after TurnStarted",
                )
        }));

    let supervisor = parallel_service.build_passive_supervisor_snapshot(&workspace.root, None);
    let detail = supervisor
        .detail
        .session
        .as_ref()
        .expect("producer return failure detail should persist");
    assert_eq!(detail.session_key, lease.session_key());
    assert_eq!(detail.state_label, "failed");
    assert_eq!(detail.completion_state_label, "failed");
    assert!(detail.authority_refresh_outcome.contains(
        "conversation stream ended without a confirmed successful terminal after TurnStarted"
    ));
}
#[test]
fn stream_lifecycle_keeps_retrying_event_nonterminal() {
    let service = ParallelModeTurnService::new(test_parallel_mode_service());
    let mut lifecycle = service.stream_lifecycle("/tmp/no-slot-retry");

    let outcome = lifecycle.observe_event(&ConversationStreamEvent::TurnRetrying {
        thread_id: "thread-1".to_string(),
        turn_id: "turn-1".to_string(),
        error: ConversationTurnError::new("retrying", None::<&str>, None),
    });

    assert!(!outcome.should_stop_stream_forwarding);
    assert!(!lifecycle.saw_failed_event);
}
#[test]
fn turn_started_without_slot_lease_keeps_snapshot_steady() {
    let workspace = TempGitWorkspace::new("parallel-turn-no-lease");
    let service = ParallelModeTurnService::new(test_parallel_mode_service());
    let outcome = service.sync_stream_event(
        &workspace.root,
        &ConversationStreamEvent::TurnStarted {
            turn_id: "turn-1".to_string(),
            runtime_request: Box::default(),
        },
    );

    assert!(!outcome.invalidate_supervisor_snapshot);
    assert!(outcome.turn_started_observed);
    assert!(outcome.runtime_notice.is_none());
}
#[test]
fn thread_prepared_without_slot_lease_keeps_snapshot_steady() {
    let workspace = TempGitWorkspace::new("parallel-thread-prepared-no-lease");
    let service = ParallelModeTurnService::new(test_parallel_mode_service());
    let outcome = service.sync_stream_event(
        &workspace.root,
        &ConversationStreamEvent::ThreadPrepared {
            thread_id: "thread-1".to_string(),
            title: "Temp".to_string(),
            cwd: workspace.root.clone(),
            runtime_envelope: Box::default(),
        },
    );

    assert!(!outcome.invalidate_supervisor_snapshot);
    assert!(!outcome.turn_started_observed);
    assert!(outcome.runtime_notice.is_none());
}
#[test]
fn official_completion_refreshing_failure_becomes_runtime_notice() {
    let workspace = create_temp_directory("parallel-turn-refresh-failure");
    let service = ParallelModeTurnService::new(test_parallel_mode_service());
    let notice = service.mark_official_completion_refreshing(&workspace);

    assert!(notice.as_deref().is_some_and(|value| {
        value.contains("official completion refreshing state could not be recorded")
    }));
    let _ = fs::remove_dir_all(workspace);
}
#[test]
fn official_completion_finalize_surfaces_commit_ready_transition_failure() {
    let workspace = create_temp_directory("parallel-turn-commit-ready-failure");
    let service = ParallelModeTurnService::new(test_parallel_mode_service());
    let outcome = service
        .finalize_official_completion_success(&workspace, "official ledger refresh succeeded");
    let notices = match outcome {
        ParallelOfficialCompletionFinalizeOutcome::Failed { notices, stage } => {
            assert_eq!(
                stage,
                ParallelOfficialCompletionFinalizeFailureStage::CommitReadyPersistence
            );
            notices
        }
        ParallelOfficialCompletionFinalizeOutcome::Durable { notices, proof, .. } => {
            panic!("invalid workspace must not produce durable proof {proof:?}: {notices:?}")
        }
    };

    assert!(notices.iter().any(|notice| {
        notice.contains("commit-ready state could not be recorded after official refresh")
    }));
    assert!(
        notices
            .iter()
            .all(|notice| !notice.contains("distributor enqueue")),
        "enqueue must not run without durable commit-ready proof: {notices:?}"
    );
    let _ = fs::remove_dir_all(workspace);
}
