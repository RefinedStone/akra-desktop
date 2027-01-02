//! An exact, unique tree move may carry a watch's read address forward.
//! A rename score by itself is not proof: duplicate blobs, changed modes,
//! copies, missing ancestors and incomplete tree/diff outputs are refused.
use super::*;

#[derive(Debug, PartialEq, Eq)]
struct BlobLocation {
    path: String,
    mode: String,
}

// The evidence is local committed Git objects only, never worktree bytes.
pub(super) fn locate(workspace: &str, previous: &str, path: &str) -> Result<Option<LocatedFile>> {
    if !shareable(path) {
        return Ok(None);
    }
    let before = Source::at(workspace, previous)?;
    ensure!(before.commit == previous, "watch source is not pinned");
    let after = Source::at(workspace, "origin/dev")?;
    ensure!(
        before.workspace == after.workspace,
        "watch workspace changed"
    );
    // Non-fast-forward history is not evidence of continuity.
    git(
        &after.workspace,
        &["merge-base", "--is-ancestor", &before.commit, &after.commit],
        128,
    )?;
    let file = match read_path(&after.workspace, &after.commit, path, MAX_FILE_BYTES) {
        Ok(Entry::File { text, .. }) => Some(LocatedFile {
            path: path.to_owned(),
            file: PinnedFile {
                commit: after.commit.clone(),
                text,
            },
        }),
        Ok(Entry::Absent { .. }) => exact_move(&before, &after, path)?,
        // Unreadable does not mean absent (e.g. a symlink or secret).
        _ => None,
    };
    ensure!(
        Source::at(workspace, "origin/dev")?.commit == after.commit,
        "watch branch changed during lookup"
    );
    Ok(file)
}

fn exact_move(before: &Source, after: &Source, path: &str) -> Result<Option<LocatedFile>> {
    let Some(moved) = exact_move_pair(before, after, path)? else {
        return Ok(None);
    };
    // The end trees alone cannot distinguish a move from a deletion and a later
    // independent addition with the same bytes. Require one actual transition on
    // the development branch's first-parent history affecting either address.
    let Some((parent, commit)) = single_transition(before, after, path, &moved.path)? else {
        return Ok(None);
    };
    if parent != before.commit || commit != after.commit {
        let from = Source {
            workspace: before.workspace.clone(),
            commit: parent,
        };
        let to = Source {
            workspace: after.workspace.clone(),
            commit,
        };
        let Some(transition) = exact_move_pair(&from, &to, path)? else {
            return Ok(None);
        };
        if transition.path != moved.path || transition.file.text != moved.file.text {
            return Ok(None);
        }
    }
    Ok(Some(moved))
}

/// Bound the ancestry search and refuse a rewritten or partially available chain.
/// The two paths must have changed in precisely one first-parent commit.
fn single_transition(
    before: &Source,
    after: &Source,
    old: &str,
    new: &str,
) -> Result<Option<(String, String)>> {
    let range = format!("{}..{}", before.commit, after.commit);
    let chain = git(
        &after.workspace,
        &[
            "rev-list",
            "--first-parent",
            "--parents",
            "--max-count=257",
            &range,
        ],
        MAX_LISTING_BYTES,
    )?;
    bounded_transition(&before.commit, &after.commit, &chain, || {
        git(
            &after.workspace,
            &[
                "rev-list",
                "--first-parent",
                "--full-history",
                "--max-count=2",
                &range,
                "--",
                old,
                new,
            ],
            256,
        )
        .map_err(Into::into)
    })
}

/// Validate the complete bounded chain before a path-filtered query: the
/// latter's output limit does not bound the number of commits it may examine.
fn bounded_transition(
    before: &str,
    after: &str,
    chain: &[u8],
    changed: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<Option<(String, String)>> {
    const MAX_HISTORY: usize = 256;
    let chain = std::str::from_utf8(chain)?.lines().collect::<Vec<_>>();
    if chain.len() > MAX_HISTORY {
        return Ok(None);
    }
    let mut expected = after;
    let mut transitions = Vec::with_capacity(chain.len());
    for line in chain {
        let ids: Vec<_> = line.split(' ').collect();
        if ids.len() < 2
            || ids[0] != expected
            || !ids
                .iter()
                .all(|id| is_git_commit_id(id) && id.len() == before.len())
        {
            return Ok(None);
        }
        transitions.push((ids[1], ids[0], ids.len() == 2));
        expected = ids[1];
    }
    if expected != before {
        return Ok(None);
    }

    let changed = changed()?;
    let changed = std::str::from_utf8(&changed)?.lines().collect::<Vec<_>>();
    if changed.len() != 1 || !is_git_commit_id(changed[0]) {
        return Ok(None);
    }
    // A merge's first-parent diff can conceal deletion and later creation
    // in its topic history. Until proven across those histories, only an
    // actual single-parent change establishes an identical source move.
    Ok(transitions
        .into_iter()
        .find(|(_, commit, linear)| *linear && *commit == changed[0])
        .map(|(parent, commit, _)| (parent.to_owned(), commit.to_owned())))
}

fn exact_move_pair(before: &Source, after: &Source, path: &str) -> Result<Option<LocatedFile>> {
    let Ok(Entry::File { blob_sha, text, .. }) =
        read_path(&before.workspace, &before.commit, path, MAX_FILE_BYTES)
    else {
        return Ok(None);
    };
    let Some(old) = unique_blob(before, &blob_sha)? else {
        return Ok(None);
    };
    let Some(new) = unique_blob(after, &blob_sha)? else {
        return Ok(None);
    };
    // The exact object must have one source and one destination, same regular mode,
    // and the destination must be a newly added, shareable path.
    if old.path != path
        || old.mode != new.mode
        || !matches!(old.mode.as_str(), "100644" | "100755")
        || new.path == path
        || !shareable(&new.path)
        || !matches!(
            read_path(&before.workspace, &before.commit, &new.path, MAX_FILE_BYTES),
            Ok(Entry::Absent { .. })
        )
    {
        return Ok(None);
    }
    let renamed = git(
        &after.workspace,
        &[
            "diff",
            "--name-status",
            "-z",
            "--find-renames=100%",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--diff-filter=R",
            "-l1000",
            &before.commit,
            &after.commit,
            "--",
        ],
        MAX_LISTING_BYTES,
    )?;
    if !exact_rename(&renamed, path, &new.path)? {
        return Ok(None);
    }
    let Ok(Entry::File {
        blob_sha: actual,
        text: moved,
        ..
    }) = read_path(&after.workspace, &after.commit, &new.path, MAX_FILE_BYTES)
    else {
        return Ok(None);
    };
    if actual != blob_sha || moved != text {
        return Ok(None);
    }
    Ok(Some(LocatedFile {
        path: new.path,
        file: PinnedFile {
            commit: after.commit.clone(),
            text: moved,
        },
    }))
}

fn unique_blob(source: &Source, oid: &str) -> Result<Option<BlobLocation>> {
    let tree = git(
        &source.workspace,
        &["ls-tree", "-r", "-z", "--full-tree", &source.commit],
        MAX_LISTING_BYTES,
    )?;
    let rows = nul_fields(&tree)?;
    let mut found = None;
    for row in rows {
        let (header, path) = row
            .split_once('\t')
            .ok_or_else(|| anyhow::anyhow!("invalid tree row"))?;
        let fields: Vec<_> = header.split(' ').collect();
        ensure!(
            fields.len() == 3
                && is_git_commit_id(fields[2])
                && fields[2].len() == source.commit.len()
                && !path.is_empty(),
            "incomplete tree evidence"
        );
        if fields[2] == oid {
            if found.is_some() || fields[1] != "blob" {
                return Ok(None);
            }
            found = Some(BlobLocation {
                path: path.into(),
                mode: fields[0].into(),
            });
        }
    }
    Ok(found)
}

fn nul_fields(bytes: &[u8]) -> Result<Vec<&str>> {
    if bytes.is_empty() {
        return Ok(vec![]);
    }
    let text = std::str::from_utf8(bytes)?
        .strip_suffix('\0')
        .ok_or_else(|| anyhow::anyhow!("truncated Git evidence"))?;
    Ok(text.split('\0').collect())
}

fn exact_rename(bytes: &[u8], old: &str, new: &str) -> Result<bool> {
    let fields = nul_fields(bytes)?;
    let mut rows = fields.chunks_exact(3);
    let mut matches = 0;
    for row in &mut rows {
        ensure!(
            row[0].starts_with('R') && !row[1].is_empty() && !row[2].is_empty(),
            "incomplete rename evidence"
        );
        if row[0] == "R100" && row[1] == old && row[2] == new {
            matches += 1;
        }
    }
    ensure!(rows.remainder().is_empty(), "incomplete rename evidence");
    Ok(matches == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncated_or_non_exact_rename_is_not_proof() {
        assert!(exact_rename(b"R100\0old.json\0new.json\0", "old.json", "new.json").unwrap());
        assert!(!exact_rename(b"R099\0old.json\0new.json\0", "old.json", "new.json").unwrap());
        assert!(
            !exact_rename(
                b"R100\0old.json\0new.json\0R100\0old.json\0new.json\0",
                "old.json",
                "new.json"
            )
            .unwrap()
        );
        assert!(exact_rename(b"R100\0old.json\0", "old.json", "new.json").is_err());
    }

    #[test]
    fn history_bound_is_checked_before_the_path_query() {
        fn oid(i: usize) -> String {
            format!("{i:040x}")
        }
        fn chain(size: usize) -> String {
            (1..=size)
                .rev()
                .map(|i| format!("{} {}\n", oid(i), oid(i - 1)))
                .collect()
        }
        let calls = std::cell::Cell::new(0);
        let exactly = bounded_transition(&oid(0), &oid(256), chain(256).as_bytes(), || {
            calls.set(calls.get() + 1);
            Ok(format!("{}\n", oid(1)).into_bytes())
        })
        .unwrap();
        assert_eq!(exactly, Some((oid(0), oid(1))));
        let over = bounded_transition(&oid(0), &oid(257), chain(257).as_bytes(), || {
            calls.set(calls.get() + 1);
            panic!("unsafe path query beyond the bound")
        })
        .unwrap();
        assert_eq!(over, None);
        assert_eq!(calls.get(), 1);
        assert!(
            bounded_transition(&oid(0), &oid(3), chain(2).as_bytes(), || {
                panic!("incomplete chain must not reach path query")
            })
            .unwrap()
            .is_none()
        );
    }
}
