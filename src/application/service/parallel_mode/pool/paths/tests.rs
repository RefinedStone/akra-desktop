use super::{resolve_git_dir, worktree_paths_match};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_repo(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after epoch")
        .as_nanos();

    std::env::temp_dir().join(format!(
        "akra-pool-paths-{label}-{}-{nanos}",
        std::process::id()
    ))
}

fn run_git(repo: &Path, args: &[&str]) {
    let status = crate::test_utils::git_command()
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .status()
        .expect("git command should run");

    assert!(status.success(), "git command failed: {args:?}");
}

#[test]
fn resolve_git_dir_absolutizes_relative_git_dir_output() {
    let repo = unique_repo("relative-git-dir");
    fs::create_dir_all(&repo).expect("repo directory should be created");
    run_git(&repo, &["init", "-q"]);

    assert_eq!(
        resolve_git_dir(&repo).expect("git directory should resolve"),
        repo.join(".git")
    );

    fs::remove_dir_all(&repo).expect("repo directory should be removed");
}

#[test]
fn resolve_git_dir_returns_none_outside_git_repository() {
    let workspace = unique_repo("not-a-repo");
    fs::create_dir_all(&workspace).expect("workspace directory should be created");

    assert_eq!(resolve_git_dir(&workspace), None);

    fs::remove_dir_all(&workspace).expect("workspace directory should be removed");
}

#[cfg(windows)]
#[test]
fn worktree_path_matching_accepts_canonical_platform_aliases() {
    let workspace = unique_repo("canonical-alias");
    fs::create_dir_all(&workspace).expect("workspace directory should be created");
    let canonical = fs::canonicalize(&workspace).expect("workspace should canonicalize");

    assert!(worktree_paths_match(&workspace, &canonical));

    fs::remove_dir_all(&workspace).expect("workspace directory should be removed");
}

#[test]
fn worktree_path_matching_rejects_missing_identity_even_when_spelling_matches() {
    let workspace = unique_repo("missing-identity");

    assert!(!worktree_paths_match(&workspace, &workspace));
}

#[cfg(windows)]
#[test]
fn worktree_path_matching_rejects_windows_junction_ancestor_aliases() {
    let workspace = unique_repo("junction-ancestor");
    let target_parent = workspace.join("target-parent");
    let junction_parent = workspace.join("junction-parent");
    let target = target_parent.join("slot-1");
    fs::create_dir_all(&target).expect("target worktree directory should be created");
    let status = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction_parent)
        .arg(&target_parent)
        .status()
        .expect("junction command should run");
    assert!(status.success(), "junction should be created");

    assert!(!worktree_paths_match(
        &junction_parent.join("slot-1"),
        &target,
    ));

    fs::remove_dir(&junction_parent).expect("junction should be removed without traversal");
    fs::remove_dir_all(&workspace).expect("workspace directory should be removed");
}

#[cfg(unix)]
#[test]
fn worktree_path_matching_rejects_symlink_aliases() {
    use std::os::unix::fs::symlink;

    let workspace = unique_repo("symlink-alias");
    let target = workspace.join("target");
    let alias = workspace.join("alias");
    fs::create_dir_all(&target).expect("target directory should be created");
    symlink(&target, &alias).expect("symlink alias should be created");

    assert!(!worktree_paths_match(&target, &alias));

    fs::remove_dir_all(&workspace).expect("workspace directory should be removed");
}

#[cfg(unix)]
#[test]
fn worktree_path_matching_rejects_symlink_ancestor_aliases() {
    use std::os::unix::fs::symlink;

    let workspace = unique_repo("symlink-ancestor");
    let target_parent = workspace.join("target-parent");
    let alias_parent = workspace.join("alias-parent");
    let target = target_parent.join("slot-1");
    fs::create_dir_all(&target).expect("target worktree directory should be created");
    symlink(&target_parent, &alias_parent).expect("symlink ancestor should be created");

    assert!(!worktree_paths_match(&alias_parent.join("slot-1"), &target,));

    fs::remove_dir_all(&workspace).expect("workspace directory should be removed");
}
