//! Model-free planning and parallel services shared by kernel tests.

use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemParallelAgentProfileRepositoryAdapter;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::port::outbound::github_automation_port::{
    GithubAutomationCapabilities, GithubAutomationPort, GithubAutomationPullRequest,
    GithubRepositoryVisibility, credential_redacted_canonical_github_push_url,
    parse_github_repository_identity,
};
use crate::application::port::outbound::parallel_agent_worker_port::{
    NoopParallelAgentWorkerPort, ParallelAgentWorkerPort,
};
use crate::application::port::outbound::planning_authority_port::NoopPlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::parallel_agent_profile::ParallelAgentProfileService;
use crate::application::service::parallel_mode::ParallelModeService;
use crate::application::service::parallel_mode::control_plane::ParallelModeControlPlaneComposition;
use crate::application::service::planning::PlanningServices;
use crate::domain::parallel_mode::{
    ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot, ParallelModeCapabilityState,
};
use anyhow::Result;
use std::sync::Arc;

pub(crate) fn test_planning_services(
    planning_workspace_port: Arc<dyn PlanningWorkspacePort>,
) -> PlanningServices {
    test_planning_services_with_task_repository(
        planning_workspace_port,
        Arc::new(NoopPlanningTaskRepositoryPort),
    )
}

pub(crate) fn test_planning_services_with_task_repository(
    planning_workspace_port: Arc<dyn PlanningWorkspacePort>,
    planning_task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
) -> PlanningServices {
    PlanningServices::from_ports(
        planning_workspace_port,
        Arc::new(NoopPlanningAuthorityPort::default()),
        planning_task_repository_port,
        Arc::new(NoopPlanningWorkerPort),
    )
}

#[derive(Debug, Default)]
struct TestGithubAutomationPort;

fn run_test_git(repo_root: &str, args: &[&str]) -> Result<String> {
    let output = crate::test_utils::git_command()
        .args(["-C", repo_root])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()?;
    if !output.status.success() {
        anyhow::bail!(
            "test git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn test_push_url(repo_root: &str, push_remote: &str) -> Result<String> {
    let configured_url = run_test_git(repo_root, &["remote", "get-url", "--push", push_remote])?;
    Ok(credential_redacted_canonical_github_push_url(&configured_url).unwrap_or(configured_url))
}

fn require_test_delivery_target(
    repo_root: &str,
    push_remote: &str,
    credential_redacted_push_url: &str,
) -> Result<()> {
    let configured_url = test_push_url(repo_root, push_remote)?;
    anyhow::ensure!(
        configured_url == credential_redacted_push_url,
        "test frozen push URL does not match the configured push remote"
    );
    Ok(())
}

impl GithubAutomationPort for TestGithubAutomationPort {
    /*
     * Parallel-mode tests often care about pool/distributor behavior, not host GitHub tooling.
     * The fake port reports every capability as ready so readiness failures in those tests must
     * come from the scenario under test rather than from missing local gh/push setup.
     */
    fn inspect_capabilities(&self, _repo_root: &str) -> GithubAutomationCapabilities {
        GithubAutomationCapabilities::new(
            ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::PushRemote,
                ParallelModeCapabilityState::Ready,
                "test push remote ready",
                None,
            ),
            ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::GhBinary,
                ParallelModeCapabilityState::Ready,
                "test gh binary ready",
                None,
            ),
            ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::GhAuth,
                ParallelModeCapabilityState::Ready,
                "test gh auth ready",
                None,
            ),
        )
    }

    fn repository_identity(&self, _repo_root: &str) -> Result<String> {
        Ok("RefinedStone/codex-exec-loop".to_string())
    }

    fn repository_visibility(&self, _repo_root: &str) -> Result<GithubRepositoryVisibility> {
        Ok(GithubRepositoryVisibility::Private)
    }

    fn credential_redacted_push_url_for_remote(
        &self,
        repo_root: &str,
        push_remote: &str,
    ) -> Result<String> {
        test_push_url(repo_root, push_remote)
    }

    fn repository_identity_for_push_url(
        &self,
        repo_root: &str,
        push_remote: &str,
        credential_redacted_push_url: &str,
    ) -> Result<String> {
        require_test_delivery_target(repo_root, push_remote, credential_redacted_push_url)?;
        Ok(
            parse_github_repository_identity(credential_redacted_push_url)
                .unwrap_or_else(|| "RefinedStone/codex-exec-loop".to_string()),
        )
    }

    fn repository_visibility_for_push_url(
        &self,
        repo_root: &str,
        push_remote: &str,
        credential_redacted_push_url: &str,
    ) -> Result<GithubRepositoryVisibility> {
        require_test_delivery_target(repo_root, push_remote, credential_redacted_push_url)?;
        Ok(GithubRepositoryVisibility::Private)
    }

    fn remote_branch_head(
        &self,
        repo_root: &str,
        push_remote: &str,
        branch_name: &str,
    ) -> Result<Option<String>> {
        let push_url = test_push_url(repo_root, push_remote)?;
        self.remote_branch_head_for_delivery_target(repo_root, push_remote, &push_url, branch_name)
    }

    fn remote_branch_head_for_delivery_target(
        &self,
        repo_root: &str,
        push_remote: &str,
        credential_redacted_push_url: &str,
        branch_name: &str,
    ) -> Result<Option<String>> {
        require_test_delivery_target(repo_root, push_remote, credential_redacted_push_url)?;
        let branch_ref = format!("refs/heads/{branch_name}");
        let output = crate::test_utils::git_command()
            .args(["-C", repo_root, "ls-remote", "--heads"])
            .arg(credential_redacted_push_url)
            .arg(&branch_ref)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        if !output.status.success() {
            anyhow::bail!(
                "test remote head inspection failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut heads = stdout.lines().filter_map(|line| {
            let (oid, remote_ref) = line.split_once(char::is_whitespace)?;
            (remote_ref.trim() == branch_ref).then(|| oid.trim().to_string())
        });
        let head = heads.next();
        anyhow::ensure!(
            heads.next().is_none(),
            "test remote returned duplicate branch heads"
        );
        Ok(head)
    }

    fn remote_branch_names_for_prefix_for_delivery_target(
        &self,
        repo_root: &str,
        push_remote: &str,
        credential_redacted_push_url: &str,
        branch_prefix: &str,
    ) -> Result<Vec<String>> {
        require_test_delivery_target(repo_root, push_remote, credential_redacted_push_url)?;
        let remote_pattern = format!("refs/heads/{branch_prefix}*");
        let output = crate::test_utils::git_command()
            .args(["-C", repo_root, "ls-remote", "--heads"])
            .arg(credential_redacted_push_url)
            .arg(&remote_pattern)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        if !output.status.success() {
            anyhow::bail!(
                "test remote branch listing failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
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
        push_remote: &str,
        credential_redacted_push_url: &str,
        branch_name: &str,
        tracking_ref: &str,
    ) -> Result<String> {
        require_test_delivery_target(repo_root, push_remote, credential_redacted_push_url)?;
        let expected_tracking_ref = format!("refs/remotes/{push_remote}/{branch_name}");
        anyhow::ensure!(
            tracking_ref == expected_tracking_ref,
            "test fetch target does not match the requested remote branch"
        );
        let refspec = format!("+refs/heads/{branch_name}:{tracking_ref}");
        run_test_git(
            repo_root,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                credential_redacted_push_url,
                &refspec,
            ],
        )?;
        run_test_git(
            repo_root,
            &["rev-parse", &format!("{tracking_ref}^{{commit}}")],
        )
    }

    // Mutating GitHub operations are no-ops because tests assert service state transitions locally.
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
        /*
         * Preserve caller-provided base/head branches in the fake PR. Distributor tests inspect
         * those fields to verify that slot branches and integration targets were wired correctly.
         */
        Ok(GithubAutomationPullRequest::new(
            1,
            "https://github.com/RefinedStone/codex-exec-loop/pull/1",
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
    ) -> Result<GithubAutomationPullRequest> {
        /*
         * Inspection returns a stable open PR for the requested number. The synthetic branch names
         * match the parallel-mode slot vocabulary so roster/detail projections can be exercised
         * without asking GitHub for real PR metadata.
         */
        Ok(GithubAutomationPullRequest::new(
            pr_number,
            format!("https://github.com/RefinedStone/codex-exec-loop/pull/{pr_number}"),
            "OPEN",
            "akra",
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

pub(crate) fn test_parallel_mode_service() -> ParallelModeService {
    // Default service uses the ready fake GitHub port for tests that are not about GitHub failures.
    test_parallel_mode_service_with_github(Arc::new(TestGithubAutomationPort))
}

pub(crate) fn test_parallel_mode_control_plane_composition(
    planning: PlanningServices,
) -> ParallelModeControlPlaneComposition {
    test_parallel_mode_control_plane_composition_with_worker(
        test_parallel_mode_service(),
        planning,
        Arc::new(NoopParallelAgentWorkerPort),
    )
}

pub(crate) fn test_parallel_mode_control_plane_composition_with_worker(
    parallel_mode_service: ParallelModeService,
    planning: PlanningServices,
    worker_port: Arc<dyn ParallelAgentWorkerPort>,
) -> ParallelModeControlPlaneComposition {
    ParallelModeControlPlaneComposition::new(parallel_mode_service, planning, worker_port)
}

fn test_parallel_mode_service_with_github(
    github_automation: Arc<dyn GithubAutomationPort>,
) -> ParallelModeService {
    crate::test_utils::install_test_runtime_roots();
    /*
     * The service still uses the real SQLite authority and Git runtime adapters. That keeps pool
     * reconciliation and planning-authority interactions close to production while letting tests
     * inject only the external GitHub boundary that would otherwise require network/CLI state.
     */
    ParallelModeService::new(
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        github_automation,
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    )
    .with_parallel_agent_profile_service(workspace_agent_profiles())
}

/// Worker dispatch needs the profile repository, as in production. A workspace without a file has the default profiles.
pub(crate) fn workspace_agent_profiles() -> ParallelAgentProfileService {
    ParallelAgentProfileService::new(Arc::new(
        FilesystemParallelAgentProfileRepositoryAdapter::new(),
    ))
}
