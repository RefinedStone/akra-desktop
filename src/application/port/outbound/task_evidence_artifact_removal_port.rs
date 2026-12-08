//! Native preparation owns the exact private parent/file handles. Serialized observations
//! and plans cannot construct a removal capability. No concrete filesystem type is exposed here.
use anyhow::Result;

use crate::application::port::task_evidence_maintenance_contract::{
    ArtifactRecoveryObservation, ArtifactRemovalObservation, TaskEvidenceArtifactKey,
    TaskEvidenceArtifactObservation, TaskEvidenceMaintenanceBinding,
};

pub trait PreparedArtifactRemoval: Send {
    fn observation(&self) -> &TaskEvidenceArtifactObservation;

    /// Recheck held parent, named entry, held file, bounded size/hash and change stamp.
    fn revalidate(&self) -> Result<()>;

    /// Consumes the non-Clone, non-Deserialize capability. The implementation repeats final
    /// native identity/content checks immediately before removal. ObservedRemoval includes
    /// same-parent observed absence, not SQLite commit, power-loss durability or freed blocks.
    fn remove(self: Box<Self>) -> Result<ArtifactRemovalObservation>;
}

pub trait PreparedArtifactRecovery: Send {
    fn original(&self) -> &TaskEvidenceArtifactObservation;

    /// Read-only observation using the exact durable parent identity from a verified intent.
    /// Missing restart identity is Unknown, not ObservedAbsence.
    fn observe_absence(self: Box<Self>) -> Result<ArtifactRecoveryObservation>;
}

pub trait TaskEvidenceArtifactRemovalPort: Send + Sync {
    /// Existing paths only: no directory/marker/store creation or repair.
    ///
    /// This fresh observation reads bytes. C MUST invoke it inside the availability callback
    /// for this exact workspace/key. Pending resume uses the journal observation instead.
    fn observe(
        &self,
        existing: &TaskEvidenceMaintenanceBinding,
        key: &TaskEvidenceArtifactKey,
    ) -> Result<TaskEvidenceArtifactObservation>;

    /// Called only after confirmation and pool permit acquisition. Own the exact parent/file,
    /// recheck expected stamp and bytes, and do not enter the DB availability reader.
    fn prepare(
        &self,
        existing: &TaskEvidenceMaintenanceBinding,
        expected: &TaskEvidenceArtifactObservation,
    ) -> Result<Box<dyn PreparedArtifactRemoval>>;

    /// Separate read-only recovery capability; requires original journal observation.
    /// No availability-reader reentry while the DB's final IMMEDIATE is held.
    fn prepare_recovery(
        &self,
        existing: &TaskEvidenceMaintenanceBinding,
        original: &TaskEvidenceArtifactObservation,
    ) -> Result<Box<dyn PreparedArtifactRecovery>>;
}
