//! A sealed artifact read holds the authority's rollback-journal read transaction until
//! the bounded file read and native identity/hash validation have completed.
use anyhow::Result;

use crate::application::port::task_evidence_maintenance_contract::TaskEvidenceArtifactKey;

pub trait TaskEvidenceArtifactAvailabilityPort: Send + Sync {
    /// Invoke read exactly once on success, and zero times for pending/retired/unknown/invalid
    /// evidence. Keep the existing authority anchor and SHARED read lock until read returns.
    ///
    /// The callback completes all file opens and bounded reads; it does not return a deferred
    /// reader or reenter a maintenance write. A callback failure never permits returning cached
    /// bytes. DELETE journal mode is required; BEGIN IMMEDIATE alone does not exclude readers.
    fn with_available_artifact(
        &self,
        _workspace: &str,
        _key: &TaskEvidenceArtifactKey,
        _read: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        anyhow::bail!("task evidence artifact availability is unavailable")
    }
}

/// Construction without an explicitly injected authority reader remains closed.
#[derive(Debug, Default)]
pub struct UnavailableTaskEvidenceArtifactAvailability;

impl TaskEvidenceArtifactAvailabilityPort for UnavailableTaskEvidenceArtifactAvailability {}
