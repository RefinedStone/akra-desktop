use std::collections::BTreeSet;
use std::path::{Component, Path};
use std::time::Instant;

use super::context::{PrivateGitContext, text_line};
use super::environment::{MAX_BLOB_BYTES, MAX_PATHS, MAX_TOTAL_BYTES, valid_oid};
use akra_native::trusted_executable::PinnedNativeExecutable;
use akra_verification::verification::TaskVerificationNotRunReason as Reason;

const MAX_DIFF_METADATA_BYTES: usize = 1024 * 1024;
const MAX_PATH_BYTES: usize = 4096;

pub(super) fn commit_tree(
    context: &mut PrivateGitContext,
    binary: &PinnedNativeExecutable,
    commit: &str,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, Reason> {
    let exact = context
        .output(
            binary,
            &["rev-parse", "--verify", &format!("{commit}^{{commit}}")],
            128,
            deadline,
            cancelled,
        )
        .map_err(|error| super::preparation_unavailable("inspect_commit_identity", error))?;
    if text_line(&exact.stdout).map_err(|_| Reason::InvalidInput)? != commit {
        return Err(Reason::InvalidInput);
    }
    let tree = context
        .output(
            binary,
            &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
            128,
            deadline,
            cancelled,
        )
        .map_err(|error| super::preparation_unavailable("inspect_commit_tree", error))?;
    let tree = text_line(&tree.stdout).map_err(|_| Reason::InvalidInput)?;
    if !valid_oid(&tree) || tree.len() != commit.len() {
        return Err(Reason::InvalidInput);
    }
    Ok(tree)
}

pub(super) fn inspect_changed_inputs(
    context: &mut PrivateGitContext,
    binary: &PinnedNativeExecutable,
    base: &str,
    source: &str,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), Reason> {
    let kind = context
        .output(
            binary,
            &["cat-file", "-t", source],
            128,
            deadline,
            cancelled,
        )
        .map_err(|error| super::preparation_unavailable("inspect_source_tree_kind", error))?;
    if text_line(&kind.stdout).map_err(|_| Reason::InvalidInput)? != "tree" {
        return Err(Reason::InvalidInput);
    }
    let diff = context
        .output(
            binary,
            &[
                "diff",
                "--raw",
                "-z",
                "--no-abbrev",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--ignore-submodules=none",
                base,
                source,
                "--",
            ],
            MAX_DIFF_METADATA_BYTES,
            deadline,
            cancelled,
        )
        .map_err(|error| super::preparation_unavailable("inspect_changed_tree_entries", error))?;
    let blobs = parse_changed_blobs(&diff.stdout, source.len())?;
    if blobs.is_empty() {
        return Ok(());
    }
    inspect_blobs(context, binary, &blobs, deadline, cancelled)
}

/// Two commands read all blobs: one process for each blob uses up the deadline after a few
/// hundred files on Windows. All sizes are checked before Git prints any content, and the
/// content capture stops at exactly those sizes.
fn inspect_blobs(
    context: &mut PrivateGitContext,
    binary: &PinnedNativeExecutable,
    blobs: &BTreeSet<String>,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), Reason> {
    let requests = blobs
        .iter()
        .map(|oid| format!("{oid}\n"))
        .collect::<String>();
    let headers = context
        .output_with_input(
            binary,
            &["cat-file", "--batch-check"],
            requests.as_bytes(),
            MAX_DIFF_METADATA_BYTES,
            deadline,
            cancelled,
        )
        .map_err(|error| super::preparation_unavailable("inspect_blob_sizes", error))?;
    let headers = std::str::from_utf8(&headers.stdout).map_err(|_| Reason::InvalidInput)?;
    let mut lines = headers.split_inclusive('\n');
    let mut sizes = Vec::with_capacity(blobs.len());
    let mut total = 0_usize;
    for oid in blobs {
        let header = lines.next().ok_or(Reason::InvalidInput)?;
        let answer = header.strip_prefix(oid).ok_or(Reason::InvalidInput)?;
        if answer == " missing\n" {
            return Err(Reason::Unavailable);
        }
        let size = answer
            .strip_prefix(" blob ")
            .and_then(|size| size.strip_suffix('\n'))
            .and_then(|size| size.parse::<usize>().ok())
            .ok_or(Reason::InvalidInput)?;
        total = total.checked_add(size).ok_or(Reason::InvalidInput)?;
        if size > MAX_BLOB_BYTES || total as u64 > MAX_TOTAL_BYTES {
            return Err(Reason::InvalidInput);
        }
        sizes.push((header, size));
    }
    // Git prints the same header, the content and a line feed for each blob.
    let output = context
        .output_with_input(
            binary,
            &["cat-file", "--batch"],
            requests.as_bytes(),
            headers.len() + total + blobs.len(),
            deadline,
            cancelled,
        )
        .map_err(|error| super::preparation_unavailable("inspect_blob_bytes", error))?;
    let mut rest = output.stdout.as_slice();
    for (header, size) in sizes {
        let (content, after) = rest
            .strip_prefix(header.as_bytes())
            .and_then(|body| body.split_at_checked(size))
            .ok_or(Reason::InvalidInput)?;
        if content.contains(&0) || std::str::from_utf8(content).is_err() {
            return Err(Reason::InvalidInput);
        }
        rest = after.strip_prefix(b"\n").ok_or(Reason::InvalidInput)?;
    }
    if rest.is_empty() {
        Ok(())
    } else {
        Err(Reason::InvalidInput)
    }
}

pub(super) fn parse_changed_blobs(
    bytes: &[u8],
    oid_length: usize,
) -> Result<BTreeSet<String>, Reason> {
    let mut blobs = BTreeSet::new();
    if bytes.is_empty() {
        return Ok(blobs);
    }
    let body = bytes.strip_suffix(&[0]).ok_or(Reason::InvalidInput)?;
    let records = body.split(|byte| *byte == 0).collect::<Vec<_>>();
    if records.len() % 2 != 0 || records.len() / 2 > MAX_PATHS {
        return Err(Reason::InvalidInput);
    }
    for pair in records.chunks_exact(2) {
        let header = std::str::from_utf8(pair[0]).map_err(|_| Reason::InvalidInput)?;
        let fields = header
            .strip_prefix(':')
            .ok_or(Reason::InvalidInput)?
            .split(' ')
            .collect::<Vec<_>>();
        if fields.len() != 5 || !matches!(fields[4], "A" | "D" | "M" | "T") {
            return Err(Reason::InvalidInput);
        }
        let path = std::str::from_utf8(pair[1]).map_err(|_| Reason::InvalidInput)?;
        if path.is_empty()
            || path.len() > MAX_PATH_BYTES
            || path.contains('\\')
            || path.chars().any(char::is_control)
            || Path::new(path).is_absolute()
            || !Path::new(path)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(Reason::InvalidInput);
        }
        for (mode, oid) in [(fields[0], fields[2]), (fields[1], fields[3])] {
            if oid.len() != oid_length || !valid_oid(oid) {
                return Err(Reason::InvalidInput);
            }
            if mode == "000000" {
                if !oid.bytes().all(|byte| byte == b'0') {
                    return Err(Reason::InvalidInput);
                }
            } else if matches!(mode, "100644" | "100755") && !oid.bytes().all(|byte| byte == b'0') {
                blobs.insert(oid.into());
            } else {
                return Err(Reason::InvalidInput);
            }
        }
    }
    Ok(blobs)
}
