//! The expected OID comes only from an explicit fetch of the frozen push destination.
use super::*;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::adapter::outbound::git::protection::PolicyStore;
use crate::application::port::outbound::git_operator_repository_port::GitOperatorRepositoryPort;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::domain::git_protection::{
    GitLeasePreview, GitProtectedDestination, ProtectedBranchPolicy,
};

pub(crate) struct GitOperatorRepositoryAdapter;

fn automatic(cwd: &str, url: &str) -> Result<Vec<String>> {
    let listing = run_git_network_command_stdout(
        cwd,
        url,
        &["ls-remote", "--symref", FROZEN_GITHUB_REMOTE_NAME, "HEAD"],
    )?;
    let default = listing
        .lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/")?.strip_suffix("\tHEAD"))
        .context("remote default branch cannot be verified")?;
    let integration = GitParallelModeRuntimeAdapter::new()
        .integration_branch_for_workspace(cwd)
        .map_err(anyhow::Error::msg)?;
    let mut names = vec![default.to_owned(), integration];
    names.sort();
    names.dedup();
    Ok(names)
}

fn checked_remote(cwd: &str, remote: &str) -> Result<String> {
    if remote.is_empty()
        || remote.starts_with('-')
        || !remote
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        bail!("invalid remote name");
    }
    let all = run_git_stdout(cwd, &["remote", "get-url", "--push", "--all", remote])?;
    if all.lines().count() != 1 {
        bail!("push destination is ambiguous");
    }
    GithubAutomationAdapter::new().credential_redacted_push_url_for_remote(cwd, remote)
}

impl GitOperatorRepositoryPort for GitOperatorRepositoryAdapter {
    fn read_destination(&self, cwd: &str, remote: &str) -> Result<GitProtectedDestination> {
        let url = checked_remote(cwd, remote)?;
        let automatic = automatic(cwd, &url)?;
        let policy = PolicyStore::open(cwd)?.policy(&url)?;
        Ok(GitProtectedDestination {
            remote: remote.to_owned(),
            url,
            automatic,
            policy,
        })
    }

    fn save_policy(
        &self,
        cwd: &str,
        seen: &GitProtectedDestination,
        next: &ProtectedBranchPolicy,
    ) -> Result<()> {
        if checked_remote(cwd, &seen.remote)? != seen.url
            || automatic(cwd, &seen.url)? != seen.automatic
        {
            bail!("remote or automatic protection changed; review again");
        }
        PolicyStore::open(cwd)?.save(&seen.url, &seen.policy, next)
    }

    fn preview_push(
        &self,
        cwd: &str,
        destination: GitProtectedDestination,
        branch: &str,
    ) -> Result<GitLeasePreview> {
        run_git(cwd, &["check-ref-format", "--branch", branch])?;
        let local_branch = run_git_stdout(cwd, &["symbolic-ref", "--quiet", "HEAD"])?;
        let local_sha = run_git_stdout(cwd, &["rev-parse", "--verify", "HEAD^{commit}"])?;
        let remote_sha = fetch_branch_oid_isolated(cwd, &destination.url, branch)?;
        let mut command = git_subprocess::command([
            "log",
            "-100",
            "--no-show-signature",
            "--format=%h %an <%ae> %s",
            &format!("{local_sha}..{remote_sha}"),
            "--",
        ]);
        command
            .current_dir(cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = subprocess::command_output(&mut command, "git lost commits preview")?;
        if !output.status.success() {
            bail!("cannot inspect commits lost from the destination");
        }
        Ok(GitLeasePreview {
            destination,
            branch: branch.to_owned(),
            local_branch,
            local_sha,
            remote_sha,
            lost: String::from_utf8_lossy(&output.stdout).into_owned(),
        })
    }

    fn execute_push(&self, cwd: &str, preview: &GitLeasePreview) -> Result<()> {
        let url = checked_remote(cwd, &preview.destination.remote)?;
        if url != preview.destination.url
            || run_git_stdout(cwd, &["symbolic-ref", "--quiet", "HEAD"])? != preview.local_branch
            || run_git_stdout(cwd, &["rev-parse", "HEAD^{commit}"])? != preview.local_sha
        {
            bail!("source or destination changed after review");
        }
        let names = automatic(cwd, &url)?;
        PolicyStore::open(cwd)?.guarded(&url, |policy| {
            // 쓰기 직전 같은 잠금 안에서 정책과 검토한 snapshot 을 확인한다.
            policy.check(&preview.branch, &names)?;
            if *policy != preview.destination.policy || names != preview.destination.automatic {
                bail!("policy changed after review");
            }
            let reference = format!("refs/heads/{}", preview.branch);
            let lease = format!("--force-with-lease={reference}:{}", preview.remote_sha);
            let spec = format!("{}:{reference}", preview.local_sha);
            run_git_to_delivery_target(
                cwd,
                &url,
                &[
                    "push",
                    "--no-follow-tags",
                    &lease,
                    FROZEN_GITHUB_REMOTE_NAME,
                    &spec,
                ],
            )
        })
    }
}

pub(super) fn guarded<T>(
    cwd: &str,
    url: &str,
    branch: &str,
    action: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let names = automatic(cwd, url)?;
    PolicyStore::open(cwd)?.guarded(url, |policy| {
        policy.check(branch, &names)?;
        action()
    })
}
