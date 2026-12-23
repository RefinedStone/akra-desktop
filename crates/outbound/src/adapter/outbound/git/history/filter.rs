use super::*;
use crate::domain::git_graph::{
    GitGraphRow,
    filter::{BranchScope, GraphFilter},
    is_git_commit_id,
};
use std::ops::Range;
use std::time::{Duration, Instant};

mod membership;

fn tips(filter: &GraphFilter, refs: &GitHistoryRefs) -> Result<Vec<String>> {
    let mut tips = Vec::new();
    match &filter.branch {
        BranchScope::All => {
            tips.extend(
                ["--branches", "--remotes", "--tags", BACKUP_GLOB, STASH_GLOB].map(String::from),
            );
            tips.extend(refs.head.clone());
        }
        BranchScope::Local => tips.push("--branches".into()),
        BranchScope::Thread => tips.extend(refs.head.clone()),
        BranchScope::Branch { name } => {
            let target = refs
                .refs
                .iter()
                .find(|r| match r.kind {
                    GitGraphRefKind::LocalBranch => {
                        name.strip_prefix("refs/heads/") == Some(r.name.as_str())
                    }
                    GitGraphRefKind::RemoteBranch => {
                        name.strip_prefix("refs/remotes/") == Some(r.name.as_str())
                    }
                    GitGraphRefKind::Tag | GitGraphRefKind::Backup | GitGraphRefKind::Stash => {
                        false
                    }
                })
                .context("branch filter is not in this repository")?;
            tips.push(target.target.clone());
        }
    }
    tips.sort();
    tips.dedup();
    Ok(tips)
}

fn query(
    cwd: &str,
    filter: &GraphFilter,
    revisions: &[String],
    page: Range<usize>,
    format: &str,
) -> Result<String> {
    if revisions.is_empty() {
        return Ok(String::new());
    }
    let mut args = log_args(filter, format);
    args.extend([
        "--date-order".into(),
        format!("--skip={}", page.start),
        format!("--max-count={}", page.len()),
    ]);
    args.extend(revisions.iter().cloned());
    args.push("--".into());
    if !filter.path.is_empty() {
        args.push(format!(":(top,literal){}", filter.path));
    }
    required(
        git_output(
            Path::new(cwd),
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        )?,
        "git log (filter)",
    )
}

fn log_args(filter: &GraphFilter, format: &str) -> Vec<String> {
    let mut args = vec![
        "log".to_owned(),
        "-z".into(),
        format.into(),
        "--no-show-signature".into(),
        "--no-color".into(),
        "--encoding=UTF-8".into(),
        "--fixed-strings".into(),
        "--regexp-ignore-case".into(),
    ];
    if !filter.author.is_empty() {
        args.push(format!("--author={}", filter.author));
    }
    if !filter.message.is_empty() {
        args.push(format!("--grep={}", filter.message));
    }
    args
}

fn metadata_matches(
    cwd: &str,
    filter: &GraphFilter,
    ids: &[&str],
    timeout: Duration,
) -> Result<HashSet<String>> {
    let mut input = String::new();
    for id in ids {
        if !is_git_commit_id(id) {
            bail!("git log returned an invalid commit id");
        }
        input.push_str(id);
        input.push('\n');
    }
    let mut args = log_args(filter, "--format=%H");
    args.extend(["--no-walk=unsorted".into(), "--stdin".into(), "--".into()]);
    let mut command = git_subprocess::command(args);
    command.current_dir(cwd);
    let output = subprocess::command_output_with_input_and_timeout(
        &mut command,
        "git log (page metadata filter)",
        input.as_bytes(),
        timeout,
    )?;
    if !output.status.success() {
        bail!(
            "git log (page metadata filter) failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or("")
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect())
}

pub(super) fn page(
    cwd: &str,
    filter: &GraphFilter,
    refs: &GitHistoryRefs,
    bounds: Range<usize>,
) -> Result<Vec<GitGraphCommit>> {
    let started = Instant::now();
    let timeout = subprocess::configured_subprocess_timeout();
    let mut commits = query(cwd, filter, &tips(filter, refs)?, bounds, LOG_FORMAT)?
        .split('\0')
        .filter(|r| !r.is_empty())
        .map(parse_commit_record)
        .collect::<Result<Vec<_>>>()?;
    if filter.path.is_empty() && filter.author.is_empty() && filter.message.is_empty() {
        return Ok(commits);
    }
    // A hidden parent will never consume its waiting lane. Keep only direct edges
    // whose targets occur in the filtered walk, including later pages. Never rewrite
    // the actual parent metadata or infer an edge across a hidden ancestor.
    let mut parents = commits
        .iter()
        .flat_map(|commit| commit.parents.iter().map(String::as_str))
        .collect::<Vec<_>>();
    parents.sort_unstable();
    parents.dedup();
    let matches = matching_ids(
        cwd,
        filter,
        refs,
        &parents,
        timeout.saturating_sub(started.elapsed()),
    )?;
    for commit in &mut commits {
        commit.graph_parents = Some(
            commit
                .parents
                .iter()
                .filter(|id| matches.contains(*id))
                .cloned()
                .collect(),
        );
    }
    Ok(commits)
}

pub(super) fn matches(
    cwd: &str,
    filter: &GraphFilter,
    refs: &GitHistoryRefs,
    rows: &[GitGraphRow],
) -> Result<HashSet<String>> {
    matching_ids(
        cwd,
        filter,
        refs,
        &rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        subprocess::configured_subprocess_timeout(),
    )
}

fn matching_ids(
    cwd: &str,
    filter: &GraphFilter,
    refs: &GitHistoryRefs,
    ids: &[&str],
    timeout: Duration,
) -> Result<HashSet<String>> {
    if timeout.is_zero() {
        bail!("git graph filter exceeded its query deadline");
    }
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let started = Instant::now();
    // Displayed commits and their parents are already reachable in All scope.
    // Without path simplification, their metadata needs no ancestry walk.
    let matches = if filter.branch == BranchScope::All && filter.path.is_empty() {
        metadata_matches(cwd, filter, ids, timeout)?
    } else {
        membership::matches(cwd, filter, refs, ids, timeout)?
    };
    if started.elapsed() >= timeout {
        bail!("git graph filter exceeded its query deadline");
    }
    Ok(matches)
}
