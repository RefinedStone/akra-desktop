use super::*;
use crate::domain::git_graph::is_git_commit_id;
use crate::domain::git_operation::cherry_pick::{PickAction, PickPrediction, PickPreview};

pub(super) fn preview(repo: &Path, head: &str, source: &str) -> Result<PickPreview> {
    ensure_supported_source(repo, source)?;
    let prediction = if read(repo, &["merge-base", head, source])?.trim() == source {
        PickPrediction::AlreadyApplied
    } else {
        match cherry_pick::merge_tree(repo, None, head, source)? {
            Ok(_) => PickPrediction::Clean,
            Err(paths) => PickPrediction::Conflict { paths },
        }
    };
    Ok(PickPreview {
        commit: source.to_owned(),
        prediction,
    })
}

pub(super) fn start(repo: &Path, source: &str, receipt: &str) -> Result<()> {
    ensure_supported_source(repo, source)?;
    ignored::tree(repo, source)?;
    cherry_pick::apply(
        repo,
        &[
            "merge",
            "--no-ff",
            "--no-edit",
            "--no-gpg-sign",
            "--no-autostash",
            "--no-overwrite-ignore",
            source,
        ],
        receipt,
    )
}

pub(super) fn finish(repo: &Path, action: PickAction, receipt: &str) -> Result<()> {
    let argument = match action {
        PickAction::Continue => "--continue",
        PickAction::Abort => {
            ignored::tree(repo, "HEAD")?;
            "--abort"
        }
        PickAction::Skip => bail!("a merge cannot skip a parent"),
    };
    cherry_pick::apply(repo, &["merge", argument], receipt)
}

pub(super) fn marker(repo: &Path) -> Result<Option<String>> {
    let dirs = GitDirs::read(repo)?;
    match std::fs::read_to_string(dirs.worktree.join("MERGE_HEAD")) {
        Ok(value) if is_git_commit_id(value.trim()) => Ok(Some(value.trim().to_owned())),
        Ok(_) => bail!("the worktree has an unsupported merge marker"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn completed(repo: &Path, head: &str, source: &str, receipt: &str) -> Result<bool> {
    let parents = read(
        repo,
        &[
            "show",
            "-s",
            "--format=%P",
            "--no-show-signature",
            "HEAD",
            "--",
        ],
    )?;
    let action = read(
        repo,
        &["reflog", "show", "-1", "--format=%gs", "HEAD", "--"],
    )?;
    Ok(parents.trim() == format!("{head} {source}") && action.starts_with(&format!("{receipt}: ")))
}

fn ensure_supported_source(repo: &Path, source: &str) -> Result<()> {
    let dirs = GitDirs::read(repo)?;
    if let Some(reason) = filter_attribute_refusal(repo, &dirs, Some(source))? {
        bail!(reason);
    }
    Ok(())
}
