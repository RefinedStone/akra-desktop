//! Mapping from the evidence contract to policy-free owned native capabilities.
use std::path::Path;
use std::sync::Arc;

use akra_native::private_file_removal::{
    PreparedPrivateFileRecovery, PreparedPrivateFileRemoval, PrivateFileObservation,
    PrivateFilePlatform, PrivateFileRecoveryObservation, PrivateFileRemovalObservation,
    RemovalUnknownReason, observe_private_file,
};
use anyhow::{Result, bail};

use crate::application::port::outbound::task_evidence_artifact_removal_port::{
    PreparedArtifactRecovery, PreparedArtifactRemoval, TaskEvidenceArtifactRemovalPort,
};
use crate::application::port::task_evidence_maintenance_contract::{
    ArtifactRecoveryObservation, ArtifactRemovalObservation, ArtifactRemovalUnknownReason,
    TaskEvidenceArtifactKey, TaskEvidenceArtifactKind, TaskEvidenceArtifactObservation,
    TaskEvidenceMaintenanceBinding, TaskEvidenceNativePlatform, TaskEvidenceNativeStamp,
};
use crate::domain::planning::evidence::MAX_TASK_EVIDENCE_ARTIFACT_BYTES;
use crate::private_sqlite::PinnedPrivateDirectory;

use super::{ARTIFACT_FILE, validate_host_id};

type ExistingBinding = dyn Fn(&str) -> Result<TaskEvidenceMaintenanceBinding> + Send + Sync;

pub struct FilesystemTaskEvidenceArtifactRemovalAdapter {
    existing_binding: Arc<ExistingBinding>,
}

impl FilesystemTaskEvidenceArtifactRemovalAdapter {
    pub fn new(existing_binding: Arc<ExistingBinding>) -> Self {
        Self { existing_binding }
    }

    fn directory(
        &self,
        existing: &TaskEvidenceMaintenanceBinding,
        key: &TaskEvidenceArtifactKey,
    ) -> Result<PinnedPrivateDirectory> {
        existing.validate()?;
        key.validate()?;
        validate_host_id(&key.attempt_id)?;
        let current = (self.existing_binding)(&existing.canonical_workspace)?;
        current.validate()?;
        if &current != existing {
            bail!("task evidence maintenance binding changed");
        }
        let sealed = PinnedPrivateDirectory::open(Path::new(&existing.runtime_dir), false)?
            .child("evidence", false)?
            .child("sealed", false)?;
        let parent = match key.kind {
            TaskEvidenceArtifactKind::Worker => sealed,
            TaskEvidenceArtifactKind::Host => sealed.child("verification", false)?,
        };
        parent.child(&key.attempt_id, false)
    }
}

impl TaskEvidenceArtifactRemovalPort for FilesystemTaskEvidenceArtifactRemovalAdapter {
    fn observe(
        &self,
        existing: &TaskEvidenceMaintenanceBinding,
        key: &TaskEvidenceArtifactKey,
    ) -> Result<TaskEvidenceArtifactObservation> {
        let directory = self.directory(existing, key)?;
        let native =
            observe_private_file(&directory, ARTIFACT_FILE, MAX_TASK_EVIDENCE_ARTIFACT_BYTES)?;
        if native.sha256 != key.artifact.sha256 || native.size_bytes != key.artifact.size_bytes {
            bail!("task evidence maintenance bytes differ from the receipt");
        }
        let observation = TaskEvidenceArtifactObservation {
            key: key.clone(),
            native: to_stamp(&native),
        };
        observation.validate()?;
        Ok(observation)
    }

    fn prepare(
        &self,
        existing: &TaskEvidenceMaintenanceBinding,
        expected: &TaskEvidenceArtifactObservation,
    ) -> Result<Box<dyn PreparedArtifactRemoval>> {
        expected.validate()?;
        let directory = self.directory(existing, &expected.key)?;
        let native = PreparedPrivateFileRemoval::prepare(
            directory,
            ARTIFACT_FILE,
            &to_native(expected),
            MAX_TASK_EVIDENCE_ARTIFACT_BYTES,
        )?;
        Ok(Box::new(PreparedRemoval {
            native,
            observation: expected.clone(),
        }))
    }

    fn prepare_recovery(
        &self,
        existing: &TaskEvidenceMaintenanceBinding,
        original: &TaskEvidenceArtifactObservation,
    ) -> Result<Box<dyn PreparedArtifactRecovery>> {
        original.validate()?;
        let directory = self.directory(existing, &original.key)?;
        let native =
            PreparedPrivateFileRecovery::prepare(directory, ARTIFACT_FILE, &to_native(original))?;
        Ok(Box::new(PreparedRecovery {
            native,
            original: original.clone(),
        }))
    }
}

struct PreparedRemoval {
    native: PreparedPrivateFileRemoval,
    observation: TaskEvidenceArtifactObservation,
}

impl PreparedArtifactRemoval for PreparedRemoval {
    fn observation(&self) -> &TaskEvidenceArtifactObservation {
        &self.observation
    }

    fn revalidate(&self) -> Result<()> {
        self.native.revalidate()
    }

    fn remove(self: Box<Self>) -> Result<ArtifactRemovalObservation> {
        Ok(match self.native.remove() {
            PrivateFileRemovalObservation::ObservedRemoval => {
                ArtifactRemovalObservation::ObservedRemoval
            }
            PrivateFileRemovalObservation::Unknown(reason) => {
                ArtifactRemovalObservation::Unknown(unknown(reason))
            }
        })
    }
}

struct PreparedRecovery {
    native: PreparedPrivateFileRecovery,
    original: TaskEvidenceArtifactObservation,
}

impl PreparedArtifactRecovery for PreparedRecovery {
    fn original(&self) -> &TaskEvidenceArtifactObservation {
        &self.original
    }

    fn observe_absence(self: Box<Self>) -> Result<ArtifactRecoveryObservation> {
        Ok(match self.native.observe_absence() {
            PrivateFileRecoveryObservation::ObservedAbsence => {
                ArtifactRecoveryObservation::ObservedAbsence
            }
            PrivateFileRecoveryObservation::Present => ArtifactRecoveryObservation::Present,
            PrivateFileRecoveryObservation::Unknown(reason) => {
                ArtifactRecoveryObservation::Unknown(unknown(reason))
            }
        })
    }
}

fn to_stamp(native: &PrivateFileObservation) -> TaskEvidenceNativeStamp {
    TaskEvidenceNativeStamp {
        platform: match native.platform {
            PrivateFilePlatform::Windows => TaskEvidenceNativePlatform::Windows,
            PrivateFilePlatform::Unix => TaskEvidenceNativePlatform::Unix,
        },
        parent_key: native.parent_key.clone(),
        parent_recovery_key: native.parent_recovery_key.clone(),
        file_key: native.file_key.clone(),
        file_change_key: native.file_change_key.clone(),
    }
}

fn to_native(observation: &TaskEvidenceArtifactObservation) -> PrivateFileObservation {
    PrivateFileObservation {
        platform: match observation.native.platform {
            TaskEvidenceNativePlatform::Windows => PrivateFilePlatform::Windows,
            TaskEvidenceNativePlatform::Unix => PrivateFilePlatform::Unix,
        },
        parent_key: observation.native.parent_key.clone(),
        parent_recovery_key: observation.native.parent_recovery_key.clone(),
        file_key: observation.native.file_key.clone(),
        file_change_key: observation.native.file_change_key.clone(),
        size_bytes: observation.key.artifact.size_bytes,
        sha256: observation.key.artifact.sha256.clone(),
    }
}

fn unknown(reason: RemovalUnknownReason) -> ArtifactRemovalUnknownReason {
    match reason {
        RemovalUnknownReason::NativeUnavailable => ArtifactRemovalUnknownReason::NativeUnavailable,
        RemovalUnknownReason::ParentChanged => ArtifactRemovalUnknownReason::ParentChanged,
        RemovalUnknownReason::FileChanged => ArtifactRemovalUnknownReason::FileChanged,
        RemovalUnknownReason::ContentChanged => ArtifactRemovalUnknownReason::ContentChanged,
        RemovalUnknownReason::DeletePending => ArtifactRemovalUnknownReason::DeletePending,
        RemovalUnknownReason::AbsenceUnconfirmed => {
            ArtifactRemovalUnknownReason::AbsenceUnconfirmed
        }
        RemovalUnknownReason::RecoveryIdentityUnavailable => {
            ArtifactRemovalUnknownReason::RecoveryIdentityUnavailable
        }
    }
}
