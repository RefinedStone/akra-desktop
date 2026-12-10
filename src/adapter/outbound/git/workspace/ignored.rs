use super::*;
use std::collections::BTreeSet;

pub(super) fn tree(repo: &Path, tree: &str) -> Result<()> {
    let incoming = tree_paths(repo, tree)?;
    ensure_preserved(repo, &incoming)
}

pub(super) fn commit_patch(repo: &Path, commit: &str) -> Result<()> {
    let incoming = patch_paths(repo, &[commit])?;
    ensure_preserved(repo, &incoming)
}

pub(super) fn stash_patch(repo: &Path, stash: &str) -> Result<()> {
    let base = format!("{stash}^1");
    let index = format!("{stash}^2");
    let mut incoming = patch_paths(repo, &[&base, stash])?;
    incoming.push_str(&patch_paths(repo, &[&base, &index])?);
    let untracked = format!("{stash}^3");
    match run(repo, &["rev-parse", "--quiet", "--verify", &untracked])? {
        Ok(_) => incoming.push_str(&tree_paths(repo, &untracked)?),
        Err(error) if error.trim().is_empty() => {}
        Err(error) => bail!(error),
    }
    ensure_preserved(repo, &incoming)
}

fn tree_paths(repo: &Path, tree: &str) -> Result<String> {
    read(
        repo,
        &[
            "ls-tree",
            "--full-tree",
            "-r",
            "--name-only",
            "-z",
            tree,
            "--",
        ],
    )
}

fn patch_paths(repo: &Path, revisions: &[&str]) -> Result<String> {
    let mut args = vec![
        "diff-tree",
        "--root",
        "--no-commit-id",
        "--no-relative",
        "--no-renames",
        "--diff-filter=AMT",
        "-r",
        "--name-only",
        "-z",
    ];
    args.extend_from_slice(revisions);
    args.push("--");
    read(repo, &args)
}

fn ensure_preserved(repo: &Path, incoming: &str) -> Result<()> {
    if incoming.is_empty() {
        return Ok(());
    }
    let untracked = read(
        repo,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--full-name",
            "-z",
            "--",
            ":/",
        ],
    )?;
    if untracked.is_empty() {
        return Ok(());
    }
    let ignore_case = cfg!(windows)
        || run(repo, &["config", "--type=bool", "--get", "core.ignoreCase"])?
            .is_ok_and(|value| value.trim() == "true");
    let ignored = path_list(&untracked, ignore_case).collect::<BTreeSet<_>>();
    if path_list(incoming, ignore_case).any(|path| collides(&ignored, &path)) {
        bail!("an ignored file would be overwritten");
    }
    Ok(())
}

fn path_list(paths: &str, ignore_case: bool) -> impl Iterator<Item = String> {
    paths
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(move |path| {
            if ignore_case {
                path.to_lowercase()
            } else {
                path.to_owned()
            }
        })
}

fn collides(ignored: &BTreeSet<String>, incoming: &str) -> bool {
    let prefix = format!("{incoming}/");
    ignored.contains(incoming)
        || ignored
            .range(prefix.clone()..)
            .next()
            .is_some_and(|path| path.starts_with(&prefix))
        || incoming
            .match_indices('/')
            .any(|(end, _)| ignored.contains(&incoming[..end]))
}
