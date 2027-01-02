use crate::adapter::outbound::filesystem::git_operation_journal::GitOperationJournalAdapter;
use crate::adapter::outbound::github::automation::protected_push::GitOperatorRepositoryAdapter;
use crate::adapter::outbound::github::automation::*;
use crate::application::port::inbound::git_operator_port::{GitOperatorPort, GitProtectionChange};
use crate::application::port::outbound::github_automation_port::GithubAutomationPort;
use crate::application::service::git_operator::GitOperatorService;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

struct GitFixture {
    repo: PathBuf,
    remote: PathBuf,
}

impl GitFixture {
    fn new(label: &str) -> Self {
        let root = unique_temp_dir(label);
        let remote = root.join("origin.git");
        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("repo directory should be created");

        git_in(&root, &["init", "--bare", "origin.git"]);
        git(&repo, &["init"]);
        git(&repo, &["config", "user.name", "RefinedStone"]);
        git(&repo, &["config", "user.email", "chem.en.9273@gmail.com"]);
        fs::write(repo.join("README.md"), "initial\n").expect("fixture file should be written");
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-m", "Initial commit"]);
        git(&repo, &["branch", "-M", "main"]);
        git(&repo, &["remote", "add", "origin", path_str(&remote)]);

        Self { repo, remote }
    }
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after unix epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "codex-exec-loop-{label}-{}-{now}",
        std::process::id()
    ));
    fs::create_dir_all(&path).expect("temporary directory should be created");
    path
}

fn git(repo: &Path, args: &[&str]) {
    git_in(repo, args);
}

fn git_stdout(repo: &Path, args: &[&str]) -> String {
    let output = crate::test_utils::git_command()
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run git {}: {error}", args.join(" ")));
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn git_in(repo: &Path, args: &[&str]) {
    let output = crate::test_utils::git_command()
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run git {}: {error}", args.join(" ")));
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("test path should be valid UTF-8")
}

#[test]
fn reviewed_rule_and_exact_lease_bind_the_disposable_destination() {
    let _local_push = crate::adapter::outbound::github::automation::LocalPushTestGuard::allow();
    let f = GitFixture::new("protected-lease-g5");
    let cwd = path_str(&f.repo);
    let git_operator = GitOperatorService::new(
        Arc::new(GitOperatorRepositoryAdapter),
        Arc::new(GitOperationJournalAdapter::new(|_| {
            anyhow::bail!("direct pushes do not read a group journal")
        })),
    );
    git(&f.repo, &["push", "origin", "main"]);
    git(&f.remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    let base = git_stdout(&f.repo, &["rev-parse", "HEAD"]);
    git(&f.repo, &["switch", "-c", "topic"]);
    fs::write(f.repo.join("other"), "remote").unwrap();
    git(&f.repo, &["add", "other"]);
    git(&f.repo, &["commit", "-m", "remote work"]);
    git(&f.repo, &["push", "origin", "topic"]);
    let remote_tip = git_stdout(&f.remote, &["rev-parse", "refs/heads/topic"]);
    git(&f.repo, &["switch", "main"]);
    fs::write(f.repo.join("local"), "local").unwrap();
    git(&f.repo, &["add", "local"]);
    git(&f.repo, &["commit", "-m", "local work"]);
    let local_tip = git_stdout(&f.repo, &["rev-parse", "HEAD"]);
    assert!(git_operator.plan(cwd, "origin", "topic").is_err());
    let seen = git_operator.destination(cwd, "origin").unwrap();
    git_operator
        .edit(cwd, &seen, GitProtectionChange::Review)
        .unwrap();
    assert!(git_operator.plan(cwd, "origin", "main").is_err());
    let plan = git_operator.plan(cwd, "origin", "topic").unwrap();
    assert_eq!(plan.remote_sha, remote_tip);
    assert!(plan.lost.contains("remote work"));
    // Changing the integration branch after review must protect the new target on both paths.
    git(
        &f.repo,
        &["config", "akra.parallelIntegrationBranch", "topic"],
    );
    assert!(
        git_operator
            .plan(cwd, "origin", "topic")
            .unwrap_err()
            .to_string()
            .contains("automatically protected")
    );
    assert!(
        git_operator
            .execute(cwd, &plan)
            .unwrap_err()
            .to_string()
            .contains("automatically protected")
    );
    git(
        &f.repo,
        &["config", "akra.parallelIntegrationBranch", "invalid branch"],
    );
    assert!(
        git_operator
            .plan(cwd, "origin", "topic")
            .unwrap_err()
            .to_string()
            .contains("fallback is disabled")
    );
    assert_eq!(git_stdout(&f.remote, &["rev-parse", "topic"]), remote_tip);
    git(
        &f.repo,
        &["config", "--unset", "akra.parallelIntegrationBranch"],
    );
    let seen = git_operator.destination(cwd, "origin").unwrap();
    git_operator
        .edit(cwd, &seen, GitProtectionChange::Add("top*".into()))
        .unwrap();
    assert!(git_operator.execute(cwd, &plan).is_err());
    let adapter = GithubAutomationAdapter::new();
    let url = path_str(&f.remote);
    assert!(
        adapter
            .delete_branch_if_unchanged_for_delivery_target(
                cwd,
                "origin",
                url,
                "topic",
                &remote_tip
            )
            .is_err()
    );
    assert_eq!(git_stdout(&f.remote, &["rev-parse", "topic"]), remote_tip);
    let seen = git_operator.destination(cwd, "origin").unwrap();
    git_operator
        .edit(cwd, &seen, GitProtectionChange::Remove("top*".into()))
        .unwrap();
    let plan = git_operator.plan(cwd, "origin", "topic").unwrap();
    git(
        &f.remote,
        &["update-ref", "refs/heads/topic", &base, &remote_tip],
    );
    // A tracking fetch after review is not the reviewed lease, even if it updates the local observation.
    git(&f.repo, &["fetch", "origin"]);
    assert!(git_operator.execute(cwd, &plan).is_err());
    assert_eq!(git_stdout(&f.remote, &["rev-parse", "topic"]), base);
    git(
        &f.remote,
        &["update-ref", "refs/heads/topic", &remote_tip, &base],
    );
    let plan = git_operator.plan(cwd, "origin", "topic").unwrap();
    git_operator.execute(cwd, &plan).unwrap();
    assert_eq!(git_stdout(&f.remote, &["rev-parse", "topic"]), local_tip);
    assert_eq!(git_stdout(&f.remote, &["rev-parse", "main"]), base);
}
