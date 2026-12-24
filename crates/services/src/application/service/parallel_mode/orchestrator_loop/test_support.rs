use super::ParallelDispatchWorkerRequest;
use crate::application::port::outbound::github_automation_port::{
    GithubAutomationCapabilities, GithubAutomationPort, GithubAutomationPullRequest,
    GithubRepositoryVisibility,
};
use crate::application::service::planning::PlanningTaskHandoff;
use crate::domain::parallel_mode::{
    ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot, ParallelModeCapabilityState,
    ParallelModeDeliveryTargetSnapshot, ParallelModeRepositoryVisibility,
    ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
};
use crate::domain::turn_terminal::{
    ConversationTurnApplicationDelivery, ConversationTurnTerminalReceipt,
};
use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct NoopGithubAutomationPort;

impl GithubAutomationPort for NoopGithubAutomationPort {
    fn inspect_capabilities(&self, _repo_root: &str) -> GithubAutomationCapabilities {
        GithubAutomationCapabilities::new(
            ready_capability(ParallelModeCapabilityKey::PushRemote),
            ready_capability(ParallelModeCapabilityKey::GhBinary),
            ready_capability(ParallelModeCapabilityKey::GhAuth),
        )
    }

    fn credential_redacted_push_url_for_remote(
        &self,
        _repo_root: &str,
        _push_remote: &str,
    ) -> Result<String> {
        Ok("https://github.com/RefinedStone/codex-exec-loop.git".to_string())
    }

    fn repository_identity_for_push_url(
        &self,
        _repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
    ) -> Result<String> {
        Ok("RefinedStone/codex-exec-loop".to_string())
    }

    fn repository_visibility_for_push_url(
        &self,
        _repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
    ) -> Result<GithubRepositoryVisibility> {
        Ok(GithubRepositoryVisibility::Private)
    }

    fn remote_branch_names_for_prefix_for_delivery_target(
        &self,
        _repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
        _branch_prefix: &str,
    ) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn fetch_branch_to_tracking_ref_for_delivery_target(
        &self,
        repo_root: &str,
        _push_remote: &str,
        _credential_redacted_push_url: &str,
        _branch_name: &str,
        tracking_ref: &str,
    ) -> Result<String> {
        let head = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["rev-parse", "HEAD"])
            .output()?;
        anyhow::ensure!(head.status.success(), "test repository HEAD is unavailable");
        let commit_sha = String::from_utf8(head.stdout)?.trim().to_string();
        let update = crate::test_utils::git_command()
            .current_dir(repo_root)
            .args(["update-ref", tracking_ref, commit_sha.as_str()])
            .output()?;
        anyhow::ensure!(update.status.success(), "test tracking ref update failed");
        Ok(commit_sha)
    }

    fn push_branch(
        &self,
        _repo_root: &str,
        _branch_name: &str,
        _force_with_lease: bool,
    ) -> Result<()> {
        Ok(())
    }

    fn ensure_pull_request(
        &self,
        _repo_root: &str,
        base_branch: &str,
        head_branch: &str,
        _title: &str,
        _body: &str,
    ) -> Result<GithubAutomationPullRequest> {
        Ok(GithubAutomationPullRequest::new(
            1,
            "https://github.example/pr/1",
            "open",
            base_branch,
            head_branch,
            false,
        ))
    }

    fn inspect_pull_request(
        &self,
        _repo_root: &str,
        pr_number: u64,
    ) -> Result<GithubAutomationPullRequest> {
        Ok(GithubAutomationPullRequest::new(
            pr_number,
            "https://github.example/pr/1",
            "open",
            "prerelease",
            "akra-agent/slot-1/task",
            false,
        ))
    }

    fn push_integration_branch(
        &self,
        _repo_root: &str,
        _branch_name: &str,
        _expected_old_commit_sha: &str,
    ) -> Result<()> {
        Ok(())
    }

    fn close_pull_request(&self, _repo_root: &str, _pr_number: u64) -> Result<()> {
        Ok(())
    }
}

pub fn ready_capability(key: ParallelModeCapabilityKey) -> ParallelModeCapabilitySnapshot {
    ParallelModeCapabilitySnapshot::new(key, ParallelModeCapabilityState::Ready, "ready", None)
}

pub struct TempGitWorkspace {
    pub root: PathBuf,
    pub workspace: String,
}

impl TempGitWorkspace {
    pub fn new(prefix: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("{prefix}-{unique}"));
        let repo_root = root.join("repo");
        fs::create_dir_all(&repo_root).expect("temp git repo should be created");
        run_git(&repo_root, &["init", "-q"]);
        run_git(&repo_root, &["config", "user.name", "RefinedStone"]);
        run_git(
            &repo_root,
            &["config", "user.email", "chem.en.9273@gmail.com"],
        );
        fs::write(repo_root.join("README.md"), "seed\n").expect("seed file should write");
        run_git(&repo_root, &["add", "README.md"]);
        run_git(&repo_root, &["commit", "-qm", "init"]);
        run_git(&repo_root, &["branch", "-M", "prerelease"]);
        let remote_root = root.join("origin.git");
        fs::create_dir_all(&remote_root).expect("temp bare remote should be created");
        run_git(&remote_root, &["init", "--bare", "-q"]);
        let remote = remote_root.display().to_string();
        run_git(&repo_root, &["remote", "add", "origin", remote.as_str()]);
        run_git(&repo_root, &["push", "-qu", "origin", "prerelease"]);
        Self {
            root,
            workspace: repo_root.display().to_string(),
        }
    }

    pub fn path(&self) -> &str {
        self.workspace.as_str()
    }
}

impl Drop for TempGitWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn run_git(repo_root: &Path, args: &[&str]) {
    let output = crate::test_utils::git_command()
        .current_dir(repo_root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git command should spawn");
    assert!(
        output.status.success(),
        "git command should succeed: git {:?}\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

pub fn completed_receipt(
    turn_id: &str,
    changed_planning_file_paths: Vec<String>,
) -> ConversationTurnTerminalReceipt {
    ConversationTurnTerminalReceipt::completed(
        "thread-scripted",
        turn_id,
        changed_planning_file_paths,
    )
    .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed)
}

pub fn worker_request_with_secret_bodies() -> ParallelDispatchWorkerRequest {
    ParallelDispatchWorkerRequest {
        engine: Default::default(),
        continuation: None,
        planning_workspace_directory: "/tmp/workspace".to_string(),
        worktree_directory: "/tmp/workspace/.akra-pool/slot-1".to_string(),
        automation_epoch_id: 7,
        prompt: "prompt SECRET-BODY".to_string(),
        developer_instructions: "developer SECRET-BODY".to_string(),
        service_name: "akra-parallel-worker".to_string(),
        handoff_task: PlanningTaskHandoff {
            task_id: "task-a".to_string(),
            task_title: "Check trace retention".to_string(),
            direction_id: "direction-a".to_string(),
            combined_priority: 42,
            updated_at: "2026-05-09T00:00:00Z".to_string(),
            status_label: "ready".to_string(),
        },
        expected_lease: ParallelModeSlotLeaseSnapshot::new(
            "slot-1",
            "task-a",
            "Check trace retention",
            "agent-task-a",
            "akra-agent/slot-1/task-a",
            "/tmp/workspace/.akra-pool/slot-1",
            ParallelModeSlotLeaseState::Leased,
            "2026-05-09T00:00:00Z",
            None,
        )
        .with_delivery_target(ParallelModeDeliveryTargetSnapshot::new(
            "origin",
            "example/repository",
            ParallelModeRepositoryVisibility::Private,
            "prerelease",
            "0".repeat(40),
        )),
    }
}
