use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const MAX_MATCHES: usize = 200_000;
const MAX_CACHE_ENTRIES: usize = 8;
const MAX_CACHE_MATCHES: usize = MAX_MATCHES;
type CacheKey = [u8; 32];

#[derive(Default)]
struct MatchCache {
    entries: VecDeque<(CacheKey, Arc<HashSet<String>>)>,
    #[cfg(test)]
    walks: usize,
}

impl MatchCache {
    fn get(&mut self, key: &CacheKey) -> Option<Arc<HashSet<String>>> {
        let index = self.entries.iter().position(|(stored, _)| stored == key)?;
        let entry = self.entries.remove(index)?;
        let matches = Arc::clone(&entry.1);
        self.entries.push_back(entry);
        Some(matches)
    }

    fn insert(&mut self, key: CacheKey, matches: Arc<HashSet<String>>) {
        self.entries.retain(|(stored, _)| *stored != key);
        while self.entries.len() >= MAX_CACHE_ENTRIES
            || self.entries.iter().map(|(_, ids)| ids.len()).sum::<usize>() + matches.len()
                > MAX_CACHE_MATCHES
        {
            if self.entries.pop_front().is_none() {
                return;
            }
        }
        self.entries.push_back((key, matches));
    }
}

// Optional process-local acceleration only; a restart does not change cursor semantics.
// No subprocess runs while the cache lock is held. Concurrent misses may duplicate a
// bounded read, but never block unrelated repositories behind another Git process.
static CACHE: LazyLock<Mutex<MatchCache>> = LazyLock::new(Mutex::default);

struct Budget {
    started: Instant,
    timeout: Duration,
}

impl Budget {
    fn remaining(&self) -> Result<Duration> {
        let remaining = self.timeout.saturating_sub(self.started.elapsed());
        if remaining.is_zero() {
            bail!("git graph filter exceeded its query deadline");
        }
        Ok(remaining)
    }
}

fn output(
    cwd: &str,
    args: &[String],
    input: &[u8],
    limit: usize,
    label: &str,
    budget: &Budget,
) -> Result<Vec<u8>> {
    let mut command = git_subprocess::command(args);
    command.current_dir(cwd);
    let output = subprocess::command_output_with_input_timeout_and_limits(
        &mut command,
        label,
        input,
        budget.remaining()?,
        limit,
        64 * 1024,
    )?;
    if !output.status.success() {
        // Settings can contain credentials. Do not include their output in errors.
        bail!("{label} failed");
    }
    budget.remaining()?;
    Ok(output.stdout)
}

fn cache_context(cwd: &str, filter: &GraphFilter, budget: &Budget) -> Result<Option<CacheKey>> {
    let location = output(
        cwd,
        &[
            "rev-parse",
            "--git-common-dir",
            "--is-shallow-repository",
            "--is-bare-repository",
        ]
        .map(String::from),
        &[],
        64 * 1024,
        "git graph history context",
        budget,
    )?;
    let Ok(location) = std::str::from_utf8(&location) else {
        return Ok(None);
    };
    let lines = location.lines().collect::<Vec<_>>();
    if lines.len() != 3 || lines[1] != "false" {
        return Ok(None);
    }
    let common = Path::new(cwd).join(lines[0]);
    // Shallow boundaries and legacy grafts can change ancestry without moving refs.
    // Replacement refs are already disabled by the shared Git command boundary.
    match std::fs::metadata(common.join("info/grafts")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Ok(None),
    }
    let settings = output(
        cwd,
        &["config", "--null", "--list", "--includes"].map(String::from),
        &[],
        1024 * 1024,
        "git graph settings snapshot",
        budget,
    )?;
    if !filter.author.is_empty() {
        // Git matches --author against mailmapped headers. The map can come from
        // mutable worktree files or another configured source without a ref move.
        // Keep those uncommon queries bounded but do not cache their membership.
        let external_mailmap = settings.split(|byte| *byte == 0).any(|setting| {
            let key = setting
                .split(|byte| *byte == b'\n')
                .next()
                .unwrap_or_default();
            key.eq_ignore_ascii_case(b"mailmap.file") || key.eq_ignore_ascii_case(b"mailmap.blob")
        });
        if lines[2] != "false" || external_mailmap {
            return Ok(None);
        }
        let top = output(
            cwd,
            &["rev-parse", "--show-toplevel"].map(String::from),
            &[],
            64 * 1024,
            "git graph worktree context",
            budget,
        )?;
        let Ok(top) = std::str::from_utf8(&top) else {
            return Ok(None);
        };
        match std::fs::metadata(Path::new(top.trim_end_matches(['\r', '\n'])).join(".mailmap")) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Ok(None),
        }
    }
    let mut digest = Sha256::new();
    digest.update(common.as_os_str().as_encoded_bytes());
    digest.update([0]);
    digest.update(settings);
    Ok(Some(digest.finalize().into()))
}

fn snapshot_tips(filter: &GraphFilter, refs: &GitHistoryRefs) -> Result<Vec<String>> {
    let mut revisions = match filter.branch {
        BranchScope::All => refs
            .refs
            .iter()
            .map(|reference| reference.target.clone())
            .chain(refs.head.clone())
            .collect(),
        BranchScope::Local => refs
            .refs
            .iter()
            .filter(|reference| reference.kind == GitGraphRefKind::LocalBranch)
            .map(|reference| reference.target.clone())
            .collect(),
        _ => tips(filter, refs)?,
    };
    if revisions.iter().any(|id| !is_git_commit_id(id)) {
        bail!("git graph refs contain an invalid commit id");
    }
    revisions.sort();
    revisions.dedup();
    Ok(revisions)
}

fn cache_key(
    cwd: &str,
    filter: &GraphFilter,
    revisions: &[String],
    context: CacheKey,
) -> Result<CacheKey> {
    let mut digest = Sha256::new();
    digest.update(cwd.as_bytes());
    digest.update([0]);
    digest.update(serde_json::to_vec(filter)?);
    digest.update(context);
    for revision in revisions {
        digest.update([0]);
        digest.update(revision.as_bytes());
    }
    Ok(digest.finalize().into())
}

pub(super) fn matches(
    cwd: &str,
    filter: &GraphFilter,
    refs: &GitHistoryRefs,
    rows: &[GitGraphRow],
) -> Result<HashSet<String>> {
    matches_with_cache(
        cwd,
        filter,
        refs,
        rows,
        &CACHE,
        MAX_MATCHES,
        subprocess::configured_subprocess_timeout(),
    )
}

fn matches_with_cache(
    cwd: &str,
    filter: &GraphFilter,
    refs: &GitHistoryRefs,
    rows: &[GitGraphRow],
    cache: &Mutex<MatchCache>,
    max_matches: usize,
    timeout: Duration,
) -> Result<HashSet<String>> {
    let budget = Budget {
        started: Instant::now(),
        timeout,
    };
    budget.remaining()?;
    let revisions = snapshot_tips(filter, refs)?;
    if revisions.is_empty() {
        return Ok(HashSet::new());
    }
    let context = cache_context(cwd, filter, &budget)?;
    let key = context
        .map(|context| cache_key(cwd, filter, &revisions, context))
        .transpose()?;
    let cached = key.and_then(|key| cache.lock().ok()?.get(&key));
    let matches = if let Some(cached) = cached {
        cached
    } else {
        #[cfg(test)]
        {
            cache.lock().unwrap().walks += 1;
        }
        // Preserve the complete hide-mode walk. A page-local revision exclusion or
        // no-walk would change reachability and path-limited merge simplification.
        let mut args = log_args(filter, "--format=%H");
        args.extend([
            "--date-order".into(),
            format!("--max-count={}", max_matches.saturating_add(1)),
            "--stdin".into(),
            "--".into(),
        ]);
        if !filter.path.is_empty() {
            args.push(format!(":(top,literal){}", filter.path));
        }
        let input = revisions.join("\n") + "\n";
        let bytes = output(
            cwd,
            &args,
            input.as_bytes(),
            max_matches.saturating_add(1).saturating_mul(65),
            "git log (complete graph filter)",
            &budget,
        )?;
        let ids = std::str::from_utf8(&bytes)?
            .split('\0')
            .filter(|id| !id.is_empty())
            .map(|id| {
                if !is_git_commit_id(id) {
                    bail!("git log returned an invalid commit id");
                }
                Ok(id.to_owned())
            })
            .collect::<Result<HashSet<_>>>()?;
        if ids.len() > max_matches {
            bail!("git graph filter exceeds {max_matches} matching commits; narrow the filter");
        }
        if cache_context(cwd, filter, &budget)? != context {
            bail!("git graph history settings changed while filtering");
        }
        budget.remaining()?;
        let matches = Arc::new(ids);
        if let Some(key) = key
            && let Ok(mut cache) = cache.lock()
        {
            cache.insert(key, Arc::clone(&matches));
        }
        matches
    };
    if matches.len() > max_matches {
        bail!("git graph filter exceeds {max_matches} matching commits; narrow the filter");
    }
    let found = rows
        .iter()
        .filter(|row| matches.contains(&row.id))
        .map(|row| row.id.clone())
        .collect();
    budget.remaining()?;
    Ok(found)
}

#[cfg(test)]
mod tests;
