use serde::{Deserialize, Serialize};

use super::{ExternalResourceRef, https_url_parts, https_urls};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedFileChange {
    pub path: String,
    pub move_to: Option<String>,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContextGitReference {
    Commit { repository: String, sha: String },
    PullRequest { repository: String, number: u64 },
}

impl ContextGitReference {
    pub fn repository(&self) -> &str {
        match self {
            Self::Commit { repository, .. } | Self::PullRequest { repository, .. } => repository,
        }
    }
}

pub fn git_references(text: &str) -> impl Iterator<Item = ContextGitReference> + '_ {
    https_urls(text).into_iter().filter_map(|url| {
        let rest = url.strip_prefix("https://github.com/")?;
        let parts = https_url_parts(url)?;
        let mut segments = parts.path.strip_prefix('/')?.split('/');
        let owner = segments.next()?;
        let repo = segments.next()?;
        let label = segments.next()?;
        let value = segments.next()?;
        // Keep the input origin exact and the GitHub path components inert.
        if rest.contains('\\') || !repository_name(owner, false) || !repository_name(repo, true) {
            return None;
        }
        let repository = format!("{owner}/{repo}").to_ascii_lowercase();
        match label {
            "commit" if complete_oid(value) => Some(ContextGitReference::Commit {
                repository,
                sha: value.to_ascii_lowercase(),
            }),
            "pull" => Some(ContextGitReference::PullRequest {
                repository,
                number: value.parse::<u64>().ok().filter(|number| *number > 0)?,
            }),
            _ => None,
        }
    })
}

fn repository_name(value: &str, allow_dot: bool) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && !matches!(value, "." | "..")
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || b"-_".contains(&byte) || (allow_dot && byte == b'.')
        })
}

pub fn complete_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathAssociation {
    pub resource: ExternalResourceRef,
    pub scope_id: String,
    pub evidence: PathAssociationEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathAssociationEvidence {
    pub kind: String,
    pub key: String,
    pub scope_path: String,
    pub file_path: String,
    pub previous_path: Option<String>,
    pub source: PathEvidenceSource,
    pub observed_version: String,
    pub document_version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathEvidenceSource {
    FileChange,
    Commit,
    PullRequest,
}

impl PathEvidenceSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FileChange => "file_change",
            Self::Commit => "commit",
            Self::PullRequest => "pull_request",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathObservationSkip {
    TurnEvidenceUnavailable,
    WorkingDirectoryChanged,
    NoDocument,
    AmbiguousDocuments,
    InvalidPath,
    RemovedPath,
    UnverifiedRevision,
    EvidenceLimit,
    NoFileEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathObservationReport {
    pub thread_id: String,
    pub turn_id: String,
    pub links: Vec<PathAssociationEvidence>,
    pub skipped: Vec<PathObservationSkip>,
}
