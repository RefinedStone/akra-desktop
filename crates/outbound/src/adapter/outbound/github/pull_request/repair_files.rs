//! Exact, GET-only GitHub proof for an authorized JSON repair. The PR files
//! endpoint cannot prove object modes, complete trees, or final blob bytes.
use super::{GithubPullRequestAdapter, Reading, is_repository_full_name};
use crate::application::port::outbound::github_pr_validation_port::GithubPrValidationError;
use crate::application::port::outbound::github_pull_request_port::{
    GithubRepairFileAttestation, GithubRepairFileRequest,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use sha1_checked::{CollisionResult, Digest, Sha1};
use std::collections::BTreeMap;

const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_BASE64_BYTES: usize = 128 * 1024;
const MAX_TREE_BYTES: usize = 1024 * 1024;
const MAX_TREE_ENTRIES: usize = 4096;
const MAX_PATH_DEPTH: usize = 12;
const REGULAR: &str = "100644";

fn refused() -> GithubPrValidationError {
    // Do not include remote response bodies or blob contents in error text.
    GithubPrValidationError::integrity_failed("exact repair file attestation failed")
}

fn require(test: bool) -> Reading<()> {
    if test { Ok(()) } else { Err(refused()) }
}

fn oid(value: &str) -> Option<[u8; 20]> {
    if value.len() != 40 {
        return None;
    }
    let nibble = |b| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut result = [0; 20];
    for (i, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        result[i] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(result)
}

// Git object IDs are mandated by the existing repository format. Use
// collision detection compatible with Git rather than ordinary SHA-1.
// The default library state enables detection; even its mitigated hash
// must NOT substitute for a verified immutable object identity.
fn object_id(kind: &str, content: &[u8]) -> Reading<String> {
    let mut checked = Sha1::new();
    checked.update(format!("{kind} {}\0", content.len()).as_bytes());
    checked.update(content);
    checked_oid(checked.try_finalize())
}

fn checked_oid(result: CollisionResult) -> Reading<String> {
    let CollisionResult::Ok(bytes) = result else {
        return Err(refused());
    };
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn valid_path(path: &str) -> bool {
    path.len() <= 180
        && path.ends_with(".json")
        && path.split('/').count() <= MAX_PATH_DEPTH
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
}

#[derive(Deserialize)]
struct Repository {
    node_id: String,
    full_name: String,
}

fn repository(
    adapter: &GithubPullRequestAdapter,
    prefix: &str,
    request: &GithubRepairFileRequest,
) -> Reading<()> {
    let found: Repository = adapter.get(prefix)?;
    require(
        found.node_id == request.repository_id
            && found.full_name.eq_ignore_ascii_case(&request.repository),
    )
}

#[derive(Deserialize)]
struct TreeRef {
    sha: String,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
    tree: TreeRef,
}

fn commit_tree(adapter: &GithubPullRequestAdapter, prefix: &str, commit: &str) -> Reading<String> {
    require(oid(commit).is_some())?;
    let object: Commit = adapter.get(&format!("{prefix}/git/commits/{commit}"))?;
    require(object.sha == commit && oid(&object.tree.sha).is_some())?;
    Ok(object.tree.sha)
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Entry {
    path: String,
    mode: String,
    #[serde(rename = "type")]
    kind: String,
    sha: String,
    size: Option<usize>,
}

impl Entry {
    fn git_mode(&self) -> Option<&str> {
        match (self.mode.as_str(), self.kind.as_str()) {
            ("040000", "tree") => Some("40000"),
            ("100644" | "100755" | "120000", "blob") | ("160000", "commit") => Some(&self.mode),
            _ => None,
        }
    }

    fn directory(&self) -> bool {
        self.mode == "040000" && self.kind == "tree"
    }

    fn regular(&self) -> bool {
        self.mode == REGULAR
            && self.kind == "blob"
            && self.size.is_some_and(|size| size <= MAX_FILE_BYTES)
    }

    fn valid(&self) -> bool {
        !self.path.is_empty()
            && self.path.len() <= 1024
            && !self.path.contains('/')
            && !self.path.chars().any(char::is_control)
            && !matches!(self.path.as_str(), "." | "..")
            && self.git_mode().is_some()
            && oid(&self.sha).is_some()
    }
}

#[derive(Deserialize)]
struct Tree {
    sha: String,
    truncated: bool,
    tree: Vec<Entry>,
}

/// The nonrecursive REST listing must be complete even if a provider's
/// truncated flag is accidentally wrong. Verify canonical Git tree order
/// and mode/object records, including every unchanged sibling.
fn tree_id(entries: &[Entry]) -> Reading<String> {
    require(entries.len() <= MAX_TREE_ENTRIES && entries.iter().all(Entry::valid))?;
    let mut sorted: Vec<_> = entries.iter().collect();
    fn key(entry: &Entry) -> impl Iterator<Item = u8> + '_ {
        entry
            .path
            .as_bytes()
            .iter()
            .copied()
            .chain(std::iter::once(if entry.directory() { b'/' } else { 0 }))
    }
    sorted.sort_unstable_by(|a, b| key(a).cmp(key(b)));
    let mut raw = Vec::new();
    for entry in sorted {
        raw.extend_from_slice(entry.git_mode().ok_or_else(refused)?.as_bytes());
        raw.push(b' ');
        raw.extend_from_slice(entry.path.as_bytes());
        raw.push(0);
        raw.extend_from_slice(&oid(&entry.sha).ok_or_else(refused)?);
        require(raw.len() <= MAX_TREE_BYTES)?;
    }
    object_id("tree", &raw)
}

fn tree(
    adapter: &GithubPullRequestAdapter,
    prefix: &str,
    expected: &str,
) -> Reading<BTreeMap<String, Entry>> {
    require(oid(expected).is_some())?;
    // Never ask for a recursive tree, a branch name, or an arbitrary path.
    let found: Tree = adapter.get(&format!("{prefix}/git/trees/{expected}"))?;
    require(found.sha == expected && !found.truncated && tree_id(&found.tree)? == expected)?;
    let count = found.tree.len();
    let entries: BTreeMap<_, _> = found
        .tree
        .into_iter()
        .map(|entry| (entry.path.clone(), entry))
        .collect();
    require(entries.len() == count)?;
    Ok(entries)
}

fn file_pair(
    adapter: &GithubPullRequestAdapter,
    prefix: &str,
    request: &GithubRepairFileRequest,
) -> Reading<(Entry, Entry)> {
    let mut base = commit_tree(adapter, prefix, request.base.as_str())?;
    let mut head = commit_tree(adapter, prefix, request.head.as_str())?;
    let mut components = request.path.split('/').peekable();
    while let Some(name) = components.next() {
        let mut left = tree(adapter, prefix, &base)?;
        let mut right = tree(adapter, prefix, &head)?;
        let old = left.remove(name).ok_or_else(refused)?;
        let new = right.remove(name).ok_or_else(refused)?;
        // HEAD must actually contain the current base's unrelated identities.
        // A PR behind an unrelated base change is not safe to merge blindly.
        require(left == right)?;
        if components.peek().is_none() {
            require(old.regular() && new.regular() && old.sha != new.sha)?;
            return Ok((old, new));
        }
        require(old.directory() && new.directory())?;
        base = old.sha;
        head = new.sha;
    }
    Err(refused())
}

#[derive(Deserialize)]
struct Blob {
    sha: String,
    size: usize,
    encoding: String,
    content: String,
}

fn text(adapter: &GithubPullRequestAdapter, prefix: &str, entry: &Entry) -> Reading<String> {
    require(entry.regular())?;
    let blob: Blob = adapter.get(&format!("{prefix}/git/blobs/{}", entry.sha))?;
    require(
        blob.sha == entry.sha
            && Some(blob.size) == entry.size
            && blob.size <= MAX_FILE_BYTES
            && blob.encoding == "base64"
            && blob.content.len() <= MAX_BASE64_BYTES,
    )?;
    // The REST API wraps standard base64 in newlines. Nothing else is
    // normalized, particularly not CR/LF or trailing bytes of the blob.
    let encoded: String = blob
        .content
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect();
    let bytes = STANDARD.decode(&encoded).map_err(|_| refused())?;
    require(
        bytes.len() == blob.size
            && STANDARD.encode(&bytes) == encoded
            && object_id("blob", &bytes)? == entry.sha,
    )?;
    let value = String::from_utf8(bytes).map_err(|_| refused())?;
    require(
        !value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t')),
    )?;
    Ok(value)
}

pub(super) fn attest(
    adapter: &GithubPullRequestAdapter,
    request: &GithubRepairFileRequest,
) -> Reading<GithubRepairFileAttestation> {
    require(
        is_repository_full_name(&request.repository)
            && !request.repository_id.is_empty()
            && request.repository_id.len() <= 256
            && !request.repository_id.chars().any(char::is_control)
            && valid_path(&request.path)
            && request.base != request.head
            && oid(request.base.as_str()).is_some()
            && oid(request.head.as_str()).is_some(),
    )?;
    let prefix = format!("/repos/{}", request.repository);
    repository(adapter, &prefix, request)?;
    let (base, head) = file_pair(adapter, &prefix, request)?;
    let base_text = text(adapter, &prefix, &base)?;
    let head_text = text(adapter, &prefix, &head)?;
    // The name can be reused for another repository while reading.
    repository(adapter, &prefix, request)?;
    Ok(GithubRepairFileAttestation {
        request: request.clone(),
        mode: REGULAR.into(),
        base_blob: base.sha,
        head_blob: head.sha,
        base_text,
        head_text,
    })
}

#[cfg(test)]
mod tests;
