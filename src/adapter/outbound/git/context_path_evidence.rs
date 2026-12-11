use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use crate::adapter::outbound::github::resource_version::confirmed_pull_range;
use crate::application::port::outbound::context_path_evidence_port::{
    ContextPathEvidencePort, ContextWorktree,
};
use crate::application::port::outbound::github_automation_port::parse_github_repository_identity;
use crate::domain::work_context::path_observation::{
    ContextGitReference, ObservedFileChange, complete_oid,
};

pub(crate) struct GitContextPathEvidence {
    pub credential_directory: PathBuf,
}

impl ContextPathEvidencePort for GitContextPathEvidence {
    fn worktree(&self, cwd: &str) -> Result<ContextWorktree> {
        let cwd = Path::new(cwd);
        ensure!(
            cwd.is_absolute() && cwd.is_dir(),
            "context requires a local working directory"
        );
        let output = git(cwd, &["rev-parse", "--show-toplevel", "--show-prefix"])?;
        let mut lines = std::str::from_utf8(&output)?.lines();
        let root = PathBuf::from(lines.next().context("worktree root is unavailable")?);
        let prefix = lines
            .next()
            .context("worktree prefix is unavailable")?
            .to_owned();
        ensure!(
            root.is_absolute() && lines.next().is_none(),
            "invalid worktree location"
        );
        Ok(ContextWorktree { root, prefix })
    }

    fn validate_path(&self, root: &Path, path: &str) -> Result<()> {
        crate::adapter::outbound::db::planning_repository_identity::validate_relative_path(
            &std::fs::canonicalize(root)?,
            path,
        )
    }

    fn revision_changes(
        &self,
        root: &Path,
        revision: &ContextGitReference,
    ) -> Result<(String, Vec<ObservedFileChange>)> {
        ensure!(
            github_origin(root)?
                .is_some_and(|name| name.eq_ignore_ascii_case(revision.repository())),
            "the revision does not belong to the worktree origin"
        );
        match revision {
            ContextGitReference::Commit { sha, .. } => {
                verify_commit(root, sha)?;
                if git(root, &["merge-base", "--is-ancestor", sha, "HEAD"]).is_err() {
                    let refs = git(
                        root,
                        &[
                            "for-each-ref",
                            "--contains",
                            sha,
                            "--count=1",
                            "--format=%(refname)",
                            "refs/remotes/origin/",
                        ],
                    )?;
                    ensure!(
                        !refs.is_empty(),
                        "commit is not reachable from this checkout or origin"
                    );
                }
                let ancestry = git(root, &["rev-list", "--parents", "-n", "1", sha, "--"])?;
                ensure!(
                    std::str::from_utf8(&ancestry)?.split_whitespace().count() <= 2,
                    "a merge commit needs a confirmed pull request range"
                );
                let changes = git(
                    root,
                    &[
                        "diff-tree",
                        "--root",
                        "--no-commit-id",
                        "-r",
                        "--name-status",
                        "-z",
                        "--find-renames",
                        "--no-ext-diff",
                        "--no-textconv",
                        sha,
                        "--",
                    ],
                )?;
                Ok((sha.clone(), parse_changes(&changes)?))
            }
            ContextGitReference::PullRequest { repository, number } => {
                let (base, head) =
                    confirmed_pull_range(&self.credential_directory, repository, *number)?;
                verify_commit(root, &base)?;
                verify_commit(root, &head)?;
                let merge_bases = git(root, &["merge-base", "--all", &base, &head])?;
                let merge_base = std::str::from_utf8(&merge_bases)?.trim();
                verify_commit(root, merge_base)?;
                let changes = git(
                    root,
                    &[
                        "diff",
                        "--name-status",
                        "-z",
                        "--find-renames",
                        "--no-ext-diff",
                        "--no-textconv",
                        merge_base,
                        &head,
                        "--",
                    ],
                )?;
                Ok((format!("{base}..{head}"), parse_changes(&changes)?))
            }
        }
    }
}

fn verify_commit(root: &Path, oid: &str) -> Result<()> {
    ensure!(
        complete_oid(oid),
        "context requires a complete commit object ID"
    );
    let object = git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{oid}^{{commit}}"),
        ],
    )?;
    ensure!(
        std::str::from_utf8(&object)?.trim() == oid,
        "the referenced commit is unavailable in this worktree"
    );
    Ok(())
}

pub(crate) fn github_origin(root: &Path) -> Result<Option<String>> {
    let origin = git(root, &["config", "--local", "--get", "remote.origin.url"])?;
    Ok(parse_github_repository_identity(
        std::str::from_utf8(&origin)?.trim(),
    ))
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut command = crate::git_subprocess::command(std::iter::empty::<&str>());
    command
        .args(["--no-replace-objects", "-c", "protocol.allow=never"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args(args)
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = crate::subprocess::wait_with_output_timeout_and_limits(
        crate::subprocess::spawn(&mut command)?,
        "git context path evidence",
        Duration::from_secs(5),
        128 * 1024,
        8 * 1024,
    )?;
    ensure!(
        output.status.success(),
        "Git could not verify context path evidence"
    );
    Ok(output.stdout)
}

fn parse_changes(bytes: &[u8]) -> Result<Vec<ObservedFileChange>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let text = std::str::from_utf8(bytes)?
        .strip_suffix('\0')
        .context("Git returned incomplete context paths")?;
    let mut fields = text.split('\0');
    let mut changes = Vec::new();
    while let Some(status) = fields.next() {
        ensure!(
            changes.len() < 128,
            "the revision exceeds the context file limit"
        );
        let path = fields
            .next()
            .filter(|path| !path.is_empty())
            .context("Git omitted a context path")?;
        let (move_to, removed) = if status
            .strip_prefix('R')
            .is_some_and(|score| !score.is_empty() && score.bytes().all(|b| b.is_ascii_digit()))
        {
            (
                Some(
                    fields
                        .next()
                        .filter(|path| !path.is_empty())
                        .context("Git omitted a rename destination")?
                        .to_owned(),
                ),
                false,
            )
        } else {
            match status {
                "A" | "M" | "T" => (None, false),
                "D" => (None, true),
                _ => bail!("Git returned an unsupported context path change"),
            }
        };
        changes.push(ObservedFileChange {
            path: path.to_owned(),
            move_to,
            removed,
        });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_paths_use_the_local_commit_and_preserve_rename_evidence() {
        let root = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-context-commit-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::create_dir_all(root.join("src")).unwrap();
        git(&root, &["init", "--quiet"]).unwrap();
        git(
            &root,
            &[
                "config",
                "remote.origin.url",
                "https://github.com/acme/repo.git",
            ],
        )
        .unwrap();
        let commit = |message| {
            git(&root, &["add", "--all"]).unwrap();
            git(
                &root,
                &[
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "-c",
                    "commit.gpgSign=false",
                    "commit",
                    "--quiet",
                    "-m",
                    message,
                ],
            )
            .unwrap();
            String::from_utf8(git(&root, &["rev-parse", "HEAD"]).unwrap())
                .unwrap()
                .trim()
                .to_owned()
        };
        std::fs::write(root.join("src/old.rs"), "unchanged content\n").unwrap();
        commit("base");
        std::fs::rename(root.join("src/old.rs"), root.join("src/new.rs")).unwrap();
        let sha = commit("rename");
        let provider = GitContextPathEvidence {
            credential_directory: root.clone(),
        };
        assert_eq!(
            provider
                .worktree(root.join("src").to_str().unwrap())
                .unwrap()
                .prefix,
            "src/"
        );
        let reference = ContextGitReference::Commit {
            repository: "acme/repo".into(),
            sha: sha.clone(),
        };
        let (version, changes) = provider.revision_changes(&root, &reference).unwrap();
        assert_eq!(version, sha);
        assert_eq!(
            changes,
            [ObservedFileChange {
                path: "src/old.rs".into(),
                move_to: Some("src/new.rs".into()),
                removed: false,
            }]
        );
        assert!(
            provider
                .revision_changes(
                    &root,
                    &ContextGitReference::Commit {
                        repository: "other/repo".into(),
                        sha,
                    }
                )
                .is_err()
        );
        assert!(parse_changes(b"R100\0src/old.rs\0").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
