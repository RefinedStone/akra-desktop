use super::*;
use crate::domain::git_graph::is_git_commit_id;
use crate::domain::git_operation::cherry_pick::{PickPrediction, PickPreview};
use std::collections::HashSet;

pub(super) fn preview(
    repository: &Path,
    head: &str,
    commits: &[String],
) -> Result<Vec<PickPreview>> {
    let mut range = vec!["rev-list", "--topo-order", "--reverse"];
    range.extend(commits.iter().map(String::as_str));
    range.push("--");
    let selected: HashSet<_> = commits.iter().map(String::as_str).collect();
    let order = read(repository, &range)?;
    let previews = preview_in_order(
        repository,
        head,
        order.lines().filter(|id| selected.contains(id)),
    )?;
    if previews.len() != selected.len() {
        bail!("one or more selected objects are not commits");
    }
    Ok(previews)
}

pub(super) fn preview_in_order<'a>(
    repository: &Path,
    head: &str,
    order: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<PickPreview>> {
    let dirs = GitDirs::read(repository)?;
    let mut tree = Some(
        read(repository, &["rev-parse", &format!("{head}^{{tree}}")])?
            .trim()
            .to_owned(),
    );
    let mut previews = Vec::new();
    for commit in order {
        let parents = read(
            repository,
            &[
                "show",
                "-s",
                "--no-show-signature",
                "--format=%P",
                commit,
                "--",
            ],
        )?;
        let parents: Vec<_> = parents.split_whitespace().collect();
        if parents.len() > 1 {
            bail!("merge commit {commit} cannot be cherry-picked");
        }
        if let Some(reason) = filter_attribute_refusal(repository, &dirs, Some(commit))? {
            bail!(reason);
        }
        let mut args = vec!["cherry", head, commit];
        args.extend(parents.iter().copied());
        let cherries = read(repository, &args)?;
        let equivalent = !cherries.lines().any(|line| line == format!("+ {commit}"));
        let prediction = if equivalent {
            PickPrediction::AlreadyApplied
        } else if let Some(current) = tree.as_deref() {
            let base = match parents.first() {
                Some(parent) => (*parent).to_owned(),
                None => preview_commit(repository, read(repository, &["mktree"])?.trim())?,
            };
            let ours = preview_commit(repository, current)?;
            let merged = merge_tree(repository, Some(&base), &ours, commit)?;
            match merged {
                Ok(next) if next == current => PickPrediction::AlreadyApplied,
                Ok(next) => {
                    tree = Some(next);
                    PickPrediction::Clean
                }
                Err(paths) => {
                    tree = None;
                    PickPrediction::Conflict { paths }
                }
            }
        } else {
            PickPrediction::AfterConflict
        };
        previews.push(PickPreview {
            commit: commit.to_owned(),
            prediction,
        });
    }
    Ok(previews)
}

/// Git 2.43 merge-tree 는 tree id 대신 commit id 를 받는다. 참조하지 않는 commit 객체만 만들며
/// HEAD, index, 작업 트리와 사용자의 신원은 바꾸지 않는다. 같은 tree 는 같은 preview 객체가 된다.
fn preview_commit(repository: &Path, tree: &str) -> Result<String> {
    let mut command = git_subprocess::command([
        "-c",
        "commit.gpgSign=false",
        "commit-tree",
        tree,
        "-m",
        "Akra cherry-pick preview",
    ]);
    for role in ["AUTHOR", "COMMITTER"] {
        command
            .env(format!("GIT_{role}_NAME"), "Akra Preview")
            .env(format!("GIT_{role}_EMAIL"), "preview@akra.invalid")
            .env(format!("GIT_{role}_DATE"), "2000-01-01T00:00:00+0000");
    }
    let commit = output_of(repository, command)?.map_err(anyhow::Error::msg)?;
    let commit = commit.trim();
    if !is_git_commit_id(commit) {
        bail!("git commit-tree did not return a preview commit");
    }
    Ok(commit.to_owned())
}

pub(super) fn merge_tree(
    repo: &Path,
    base: Option<&str>,
    ours: &str,
    theirs: &str,
) -> Result<Result<String, Vec<String>>> {
    let explicit_base = base.map(|base| format!("--merge-base={base}"));
    let mut args = vec![
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        "-z",
    ];
    args.extend(explicit_base.as_deref());
    args.extend([ours, theirs]);
    let mut command = git_subprocess::command(args);
    command
        .current_dir(repo)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = subprocess::command_output(&mut command, "git merge-tree preview")?;
    let value = String::from_utf8_lossy(&output.stdout);
    let mut fields = value.split('\0');
    let tree = fields.next().unwrap_or("").trim();
    match output.status.code() {
        Some(0) if is_git_commit_id(tree) => Ok(Ok(tree.to_owned())),
        Some(1) if is_git_commit_id(tree) => Ok(Err(fields
            .take_while(|p| !p.is_empty())
            .map(str::to_owned)
            .collect())),
        _ => bail!(
            "git merge-tree preview failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

pub(super) fn apply(repo: &Path, args: &[&str], receipt: &str) -> Result<()> {
    if let Some(reason) = configuration_refusal(repo) {
        bail!(reason);
    }
    let overrides = CommandOverrides::read_for_commit(repo)?;
    let mut argv = vec![
        "-c",
        "commit.gpgSign=false",
        "-c",
        "rerere.enabled=false",
        "-c",
        "gc.auto=0",
    ];
    argv.extend(args);
    let mut command = git_subprocess::command(overrides.with(&argv));
    command
        .env("GIT_REFLOG_ACTION", receipt)
        .env("GIT_EDITOR", "true");
    output_of(repo, command)?
        .map(|_| ())
        .map_err(anyhow::Error::msg)
}

pub(super) fn reset(repo: &Path, commit: &str, receipt: &str) -> Result<()> {
    if let Some(reason) = configuration_refusal(repo) {
        bail!(reason);
    }
    if let Some(reason) = filter_attribute_refusal(repo, &GitDirs::read(repo)?, Some(commit))? {
        bail!(reason);
    }
    ignored::tree(repo, commit)?;
    let overrides = CommandOverrides::read(repo)?;
    let mut command = git_subprocess::command(overrides.with(&[
        "-c",
        "core.logAllRefUpdates=true",
        "reset",
        "--keep",
        commit,
    ]));
    command.env("GIT_REFLOG_ACTION", receipt);
    output_of(repo, command)?
        .map(|_| ())
        .map_err(anyhow::Error::msg)
}

pub(super) fn reset_receipt(repo: &Path, receipt: &str) -> Result<GitResetReceipt> {
    let entries = read(
        repo,
        &[
            "reflog",
            "show",
            "--fixed-strings",
            &format!("--grep-reflog={receipt}"),
            "--format=%gd%x09%gs",
            "HEAD",
            "--",
        ],
    )?;
    let prefix = format!("{receipt}: ");
    for (selector, action) in entries.lines().filter_map(|line| line.split_once('\t')) {
        if action == receipt || action.starts_with(&prefix) {
            return Ok(if selector == "HEAD@{0}" {
                GitResetReceipt::Latest
            } else {
                GitResetReceipt::Stale
            });
        }
    }
    Ok(GitResetReceipt::Absent)
}
