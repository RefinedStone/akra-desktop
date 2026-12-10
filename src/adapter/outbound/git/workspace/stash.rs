use super::*;
use crate::domain::git_graph::is_git_commit_id;
use crate::domain::git_operation::GitStashExpectation;
use sha2::{Digest, Sha256};

pub(super) fn snapshot(repo: &Path) -> Result<GitStashExpectation> {
    let overrides = CommandOverrides::read(repo)?;
    let mut digest = Sha256::new();
    for cached in [true, false] {
        let mut args = vec![
            "diff",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
        ];
        if cached {
            args.push("--cached");
        }
        args.extend(["HEAD", "--"]);
        let mut command = git_subprocess::command(overrides.with(&args));
        command
            .current_dir(repo)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = subprocess::command_output(&mut command, "git stash scope")?;
        if !output.status.success() {
            bail!("could not read the tracked stash scope");
        }
        digest.update(Sha256::digest(&output.stdout));
    }
    Ok(GitStashExpectation {
        tip: tip(repo)?,
        tracked_state: format!("{:x}", digest.finalize()),
    })
}

pub(super) fn save(repo: &Path, receipt: &str) -> Result<()> {
    ignored::tree(repo, "HEAD")?;
    cherry_pick::apply(repo, &["stash", "push", "--message", receipt], receipt)?;
    let remark = read(
        repo,
        &["reflog", "show", "-1", "--format=%gs", "refs/stash", "--"],
    )?;
    if tip(repo)?.is_none() || !remark.trim_end().ends_with(&format!(": {receipt}")) {
        bail!("the saved stash could not be verified");
    }
    Ok(())
}

pub(super) fn restore(repo: &Path, source: &str, receipt: &str) -> Result<()> {
    if tip(repo)?.as_deref() != Some(source) {
        bail!("the selected stash changed");
    }
    let dirs = GitDirs::read(repo)?;
    if let Some(reason) = filter_attribute_refusal(repo, &dirs, Some(source))? {
        bail!(reason);
    }
    ignored::stash_patch(repo, source)?;
    cherry_pick::apply(repo, &["stash", "apply", "--index", source], receipt)
}

fn tip(repo: &Path) -> Result<Option<String>> {
    let output = run(repo, &["rev-parse", "--verify", "--quiet", "refs/stash"])?;
    match output {
        Ok(sha) if is_git_commit_id(sha.trim()) => Ok(Some(sha.trim().to_owned())),
        Ok(_) => bail!("could not resolve the stash commit"),
        Err(error) if error.trim().is_empty() => Ok(None),
        Err(error) => bail!(error),
    }
}
