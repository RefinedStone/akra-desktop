//! Fixed-path, bounded capture of worker output. The sealed copy is host write-once;
//! it is not a claim that a separate process with the same OS account cannot modify it.
//! Every later use reopens and hashes the sealed bytes through the same private boundary.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use sha2::{Digest, Sha256};

use crate::application::port::outbound::task_evidence_artifact_availability_port::{
    TaskEvidenceArtifactAvailabilityPort, UnavailableTaskEvidenceArtifactAvailability,
};
use crate::application::port::outbound::task_evidence_artifact_port::TaskEvidenceArtifactPort;
use crate::application::port::task_evidence_maintenance_contract::{
    TaskEvidenceArtifactKey, TaskEvidenceArtifactKind,
};
use crate::domain::planning::evidence::{
    MAX_TASK_EVIDENCE_ARTIFACT_BYTES, TaskEvidenceArtifact, TaskEvidenceAttempt, TaskEvidenceError,
    TaskEvidenceTree,
};
use crate::private_sqlite::PinnedPrivateDirectory;

pub(crate) mod files;
mod removal;
pub use removal::FilesystemTaskEvidenceArtifactRemovalAdapter;
#[cfg(test)]
mod tests;

const ARTIFACT_FILE: &str = "artifact";
type RuntimeDirectory = dyn Fn(&str) -> Result<PathBuf> + Send + Sync;

pub struct FilesystemTaskEvidenceArtifactAdapter {
    runtime_directory: Arc<RuntimeDirectory>,
    read_runtime_directory: Option<Arc<RuntimeDirectory>>,
    availability: Arc<dyn TaskEvidenceArtifactAvailabilityPort>,
}

impl FilesystemTaskEvidenceArtifactAdapter {
    pub fn new(runtime_directory: Arc<RuntimeDirectory>) -> Self {
        Self {
            runtime_directory,
            read_runtime_directory: None,
            availability: Arc::new(UnavailableTaskEvidenceArtifactAvailability),
        }
    }

    pub fn with_availability(
        mut self,
        availability: Arc<dyn TaskEvidenceArtifactAvailabilityPort>,
    ) -> Self {
        self.availability = availability;
        self
    }

    /// The reader resolver only locates an existing runtime. It never initializes
    /// or repairs it while the authority's read transaction retains its anchors.
    pub fn with_read_runtime_directory(mut self, runtime_directory: Arc<RuntimeDirectory>) -> Self {
        self.read_runtime_directory = Some(runtime_directory);
        self
    }

    fn read_directory(
        &self,
        workspace: &str,
        key: &TaskEvidenceArtifactKey,
    ) -> Result<PinnedPrivateDirectory> {
        key.validate()?;
        validate_host_id(&key.attempt_id)?;
        let resolver = self
            .read_runtime_directory
            .as_ref()
            .ok_or_else(|| anyhow!("task evidence read-only runtime is unavailable"))?;
        let runtime = resolver(workspace)?;
        let sealed = PinnedPrivateDirectory::open(&runtime, false)?
            .child("evidence", false)?
            .child("sealed", false)?;
        let parent = match key.kind {
            TaskEvidenceArtifactKind::Worker => sealed,
            TaskEvidenceArtifactKind::Host => sealed.child("verification", false)?,
        };
        parent.child(&key.attempt_id, false)
    }

    fn with_available<R>(
        &self,
        workspace: &str,
        key: &TaskEvidenceArtifactKey,
        read: impl FnOnce() -> Result<R>,
    ) -> Result<R> {
        key.validate()?;
        let mut callback = Some(read);
        let mut result = None;
        let mut calls = 0;
        self.availability
            .with_available_artifact(workspace, key, &mut || {
                calls += 1;
                let read = callback
                    .take()
                    .ok_or_else(|| anyhow!("task evidence read callback was repeated"))?;
                result = Some(read()?);
                Ok(())
            })?;
        if calls != 1 {
            bail!("task evidence availability did not complete one read");
        }
        result.ok_or_else(|| anyhow!("task evidence availability did not complete the read"))
    }

    fn evidence_root(&self, workspace: &str, create: bool) -> Result<PinnedPrivateDirectory> {
        let runtime = (self.runtime_directory)(workspace)?;
        PinnedPrivateDirectory::open(&runtime, false)?.child("evidence", create)
    }

    fn incoming(
        &self,
        workspace: &str,
        lease_generation: &str,
        create: bool,
    ) -> Result<PinnedPrivateDirectory> {
        validate_host_id(lease_generation)?;
        self.evidence_root(workspace, create)?
            .child("incoming", create)?
            .child(lease_generation, create)
    }

    fn capture(
        &self,
        workspace: &str,
        attempt: &TaskEvidenceAttempt,
        observed_tree: &TaskEvidenceTree,
        after_copy: impl FnOnce(),
    ) -> Result<TaskEvidenceArtifact> {
        attempt.validate()?;
        observed_tree.validate()?;
        if observed_tree != &attempt.prepared_tree {
            bail!("task evidence tree changed since preparation");
        }
        // Resolve before pinning: the Windows runtime initializer can request DELETE
        // access, which conflicts with the ancestor pins retained below.
        let evidence = self.evidence_root(workspace, false)?;
        let incoming = evidence
            .child("incoming", false)?
            .child(&attempt.lease_generation, false)?
            .child(&attempt.attempt_id, false)?;
        let mut source = files::StableFile::open(&incoming, ARTIFACT_FILE)?;
        let bytes = source.read_bounded(&incoming, MAX_TASK_EVIDENCE_ARTIFACT_BYTES)?;
        let artifact = artifact_for_bytes(&bytes)?;
        let sealed = evidence
            .child("sealed", true)?
            .child(&attempt.attempt_id, true)?;

        match files::StableFile::open(&sealed, ARTIFACT_FILE) {
            Ok(mut existing) => {
                let existing_bytes =
                    existing.read_bounded(&sealed, MAX_TASK_EVIDENCE_ARTIFACT_BYTES)?;
                if artifact_for_bytes(&existing_bytes)? != artifact {
                    bail!("sealed task evidence bytes do not match the incoming retry");
                }
                after_copy();
                let repeated = source.read_bounded(&incoming, MAX_TASK_EVIDENCE_ARTIFACT_BYTES)?;
                if artifact_for_bytes(&repeated)? != artifact {
                    bail!("task evidence artifact changed during retry verification");
                }
                existing.verify(&sealed)?;
                incoming.verify()?;
                return Ok(artifact);
            }
            Err(error) if is_not_found(&error) => {}
            Err(error) => return Err(error),
        }

        // One fixed scratch name per reserved attempt also bounds crash leftovers.
        // The application holds the pool mutation permit through capture and commit.
        let mut temporary = files::TemporaryFile::create(&sealed, "capture")?;
        temporary.write_all(&bytes)?;
        after_copy();
        // A second read plus full handle identity (ctime/Windows ChangeTime included)
        // detects replacement and same-size/mtime-restored changes during capture.
        let repeated = source.read_bounded(&incoming, MAX_TASK_EVIDENCE_ARTIFACT_BYTES)?;
        if artifact_for_bytes(&repeated)? != artifact {
            bail!("task evidence artifact changed during capture");
        }
        incoming.verify()?;
        sealed.verify()?;
        temporary.publish_noreplace(ARTIFACT_FILE)?;
        source.verify(&incoming)?;
        verify_artifact(&sealed, &artifact)?;
        incoming.verify()?;
        Ok(artifact)
    }
}

impl TaskEvidenceArtifactPort for FilesystemTaskEvidenceArtifactAdapter {
    fn preview_bytes(
        &self,
        workspace: &str,
        receipt: akra_verification::ports::task_evidence_artifact_port::SealedEvidence<'_>,
    ) -> Result<Vec<u8>> {
        use akra_verification::ports::task_evidence_artifact_port::{
            MAX_PREVIEW_BYTES, SealedEvidence,
        };
        let key = match receipt {
            SealedEvidence::Worker(attempt, artifact) => {
                attempt.validate()?;
                TaskEvidenceArtifactKey {
                    kind: TaskEvidenceArtifactKind::Worker,
                    attempt_id: attempt.attempt_id.clone(),
                    artifact: artifact.clone(),
                }
            }
            SealedEvidence::Host(id, artifact) => TaskEvidenceArtifactKey {
                kind: TaskEvidenceArtifactKind::Host,
                attempt_id: id.to_owned(),
                artifact: artifact.clone(),
            },
        };
        self.with_available(workspace, &key, || {
            let directory = self.read_directory(workspace, &key)?;
            let bytes = files::StableFile::open(&directory, ARTIFACT_FILE)?
                .read_bounded(&directory, MAX_PREVIEW_BYTES)?;
            if artifact_for_bytes(&bytes)? != key.artifact {
                return Err(TaskEvidenceError::Stale.into());
            }
            Ok(bytes)
        })
    }
    fn prepare_lease_incoming_root(
        &self,
        workspace: &str,
        lease_generation: &str,
    ) -> Result<PathBuf> {
        let incoming = self.incoming(workspace, lease_generation, true)?;
        incoming.verify()?;
        Ok(incoming.path().to_path_buf())
    }

    fn prepare_artifact(&self, workspace: &str, attempt: &TaskEvidenceAttempt) -> Result<PathBuf> {
        attempt.validate()?;
        let directory = self
            .incoming(workspace, &attempt.lease_generation, true)?
            .child(&attempt.attempt_id, true)?;
        files::create_empty_if_missing(&directory, ARTIFACT_FILE)?;
        directory.sync()?;
        directory.file_path(ARTIFACT_FILE)
    }

    fn observe_and_seal(
        &self,
        workspace: &str,
        attempt: &TaskEvidenceAttempt,
        observed_tree: &TaskEvidenceTree,
    ) -> Result<TaskEvidenceArtifact> {
        self.capture(workspace, attempt, observed_tree, || {})
    }

    fn verify_sealed(
        &self,
        workspace: &str,
        attempt: &TaskEvidenceAttempt,
        artifact: &TaskEvidenceArtifact,
    ) -> Result<()> {
        attempt.validate()?;
        let key = TaskEvidenceArtifactKey {
            kind: TaskEvidenceArtifactKind::Worker,
            attempt_id: attempt.attempt_id.clone(),
            artifact: artifact.clone(),
        };
        self.with_available(workspace, &key, || {
            let directory = self.read_directory(workspace, &key)?;
            verify_artifact(&directory, artifact)
        })
        .map_err(missing_artifact)
    }

    fn seal_host_capture(
        &self,
        workspace: &str,
        attempt_id: &str,
        bytes: &[u8],
    ) -> Result<TaskEvidenceArtifact> {
        validate_host_id(attempt_id)?;
        let artifact = artifact_for_bytes(bytes)?;
        // Resolve once, before retaining any pins. Never touch a worker incoming file.
        let directory = self
            .evidence_root(workspace, true)?
            .child("sealed", true)?
            .child("verification", true)?
            .child(attempt_id, true)?;
        match files::StableFile::open(&directory, ARTIFACT_FILE) {
            Ok(mut existing) => {
                let previous =
                    existing.read_bounded(&directory, MAX_TASK_EVIDENCE_ARTIFACT_BYTES)?;
                if artifact_for_bytes(&previous)? != artifact {
                    bail!("host capture retry differs from the immutable artifact");
                }
                return Ok(artifact);
            }
            Err(error) if is_not_found(&error) => {}
            Err(error) => return Err(error),
        }
        let mut temporary = files::TemporaryFile::create(&directory, "capture")?;
        temporary.write_all(bytes)?;
        temporary.publish_noreplace(ARTIFACT_FILE)?;
        verify_artifact(&directory, &artifact)?;
        Ok(artifact)
    }

    fn verify_host_capture(
        &self,
        workspace: &str,
        attempt_id: &str,
        artifact: &TaskEvidenceArtifact,
    ) -> Result<()> {
        let key = TaskEvidenceArtifactKey {
            kind: TaskEvidenceArtifactKind::Host,
            attempt_id: attempt_id.to_owned(),
            artifact: artifact.clone(),
        };
        self.with_available(workspace, &key, || {
            let directory = self.read_directory(workspace, &key)?;
            verify_artifact(&directory, artifact)
        })
        .map_err(missing_artifact)
    }
}

fn artifact_for_bytes(bytes: &[u8]) -> Result<TaskEvidenceArtifact> {
    if bytes.is_empty() {
        return Err(TaskEvidenceError::ArtifactMissing.into());
    }
    if bytes.len() as u64 > MAX_TASK_EVIDENCE_ARTIFACT_BYTES {
        return Err(TaskEvidenceError::Limit.into());
    }
    let artifact = TaskEvidenceArtifact {
        sha256: format!("{:x}", Sha256::digest(bytes)),
        size_bytes: u64::try_from(bytes.len()).map_err(|_| anyhow!("artifact size overflow"))?,
    };
    artifact.validate()?;
    Ok(artifact)
}

fn verify_artifact(
    directory: &PinnedPrivateDirectory,
    expected: &TaskEvidenceArtifact,
) -> Result<()> {
    let bytes = files::StableFile::open(directory, ARTIFACT_FILE)?
        .read_bounded(directory, MAX_TASK_EVIDENCE_ARTIFACT_BYTES)?;
    if artifact_for_bytes(&bytes)? != *expected {
        bail!("sealed task evidence bytes do not match the immutable receipt");
    }
    directory.verify()
}

fn validate_host_id(value: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        bail!("task evidence requires a host-generated 64-character lowercase hex identifier");
    }
    Ok(())
}

fn is_not_found(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

fn missing_artifact(error: anyhow::Error) -> anyhow::Error {
    if is_not_found(&error) {
        TaskEvidenceError::ArtifactMissing.into()
    } else {
        error
    }
}

/// Only isolated filesystem/transport fixtures without an authority store use this.
/// Service fixtures inject their actual SQLite availability reader instead.
#[cfg(test)]
pub(crate) struct FilesystemOnlyAvailability;

#[cfg(test)]
impl TaskEvidenceArtifactAvailabilityPort for FilesystemOnlyAvailability {
    fn with_available_artifact(
        &self,
        _workspace: &str,
        _key: &TaskEvidenceArtifactKey,
        read: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        read()
    }
}
