use anyhow::Result;

use crate::domain::work_context::path_observation::{ContextGitReference, ObservedFileChange};

#[derive(Debug, PartialEq, Eq)]
pub struct ContextWorktree {
    pub root: std::path::PathBuf,
    pub prefix: String,
}

/// Read the metadata needed to resolve paths in a local worktree.
pub trait ContextPathEvidencePort: Send + Sync {
    fn worktree(&self, cwd: &str) -> Result<ContextWorktree>;
    fn validate_path(&self, root: &std::path::Path, path: &str) -> Result<()>;

    fn revision_changes(
        &self,
        root: &std::path::Path,
        revision: &ContextGitReference,
    ) -> Result<(String, Vec<ObservedFileChange>)>;
}
