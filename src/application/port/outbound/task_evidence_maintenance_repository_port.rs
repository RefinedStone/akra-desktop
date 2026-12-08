//! The DB owns intent-before-remove ordering and the once-only artifact-byte refund.
//! C retains the pool mutation permit across each call. No receipt/outbox/ordinal is rewritten.
use anyhow::Result;

use super::task_evidence_artifact_removal_port::{
    PreparedArtifactRecovery, PreparedArtifactRemoval,
};
use crate::application::port::task_evidence_maintenance_contract::{
    ApprovedTaskEvidenceMaintenancePlan, TaskEvidenceMaintenanceBinding,
    TaskEvidenceMaintenancePreview, TaskEvidenceMaintenanceQuery,
    TaskEvidenceRetirementHistoryPage, TaskEvidenceRetirementHistoryQuery,
    TaskEvidenceRetirementIntent, TaskEvidenceRetirementResult,
};

pub trait TaskEvidenceMaintenanceRepositoryPort: Send + Sync {
    /// Resolve the existing incarnation/primary checkout/store without initializing any of them.
    /// C calls before confirmation and again after acquiring the pool mutation permit.
    fn binding(&self, workspace: &str) -> Result<TaskEvidenceMaintenanceBinding>;

    /// Read-only frozen DB facts. Scan at most query.limit events, including protected rows;
    /// next_cursor advances past the last scanned revision even when candidates is empty.
    /// A cursor must match binding, both revisions and planned_at before pages can be combined.
    /// ACK/lease/queue/selection are rechecked later even when these revisions have not changed.
    fn preview_candidates(
        &self,
        workspace: &str,
        query: &TaskEvidenceMaintenanceQuery,
        planned_at: &str,
    ) -> Result<TaskEvidenceMaintenancePreview>;

    /// Read and validate immutable intent bytes. Includes terminal intents for idempotent replay;
    /// terminal state is rechecked inside retire/recover and yields AlreadyRetired/refund zero.
    fn load_intent(
        &self,
        workspace: &str,
        retirement_id: &str,
    ) -> Result<Option<TaskEvidenceRetirementIntent>>;

    /// Read-only idempotence check before any native preparation. Validate the same existing
    /// binding, original facts and native stamp against any stored intent. A terminal intent
    /// returns AlreadyRetired/refund zero. NewIntent with an existing pending intent returns
    /// PendingUnknown carrying that ID (the operator must preview a ResumeIntent).
    /// Missing NewIntent or exact pending ResumeIntent returns None.
    /// No schema, marker, lockfile or directory is created by this check.
    fn replay_result(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        candidate_index: usize,
    ) -> Result<Option<TaskEvidenceRetirementResult>>;

    /// NewIntent requires resume_intent=None. ResumeIntent requires the exact immutable
    /// ID/digest/facts/observation, and may use a newly confirmed plan with a different plan hash.
    /// This allows the still-present original file to resume via its exact prepared handle.
    ///
    /// New intent: anchored existing READ_WRITE connection, journal_mode DELETE and local
    /// synchronous EXTRA/readback 3. First IMMEDIATE revalidates binding, original JSON hashes,
    /// ACK, terminal/cutoff, current+fallback+latest review, lease/queue/reservation and handle;
    /// intent COMMIT must succeed before the second IMMEDIATE can call remove.
    /// Resume keeps the original immutable intent and approved_plan_sha256.
    ///
    /// Second IMMEDIATE revalidates all facts and the prepared handle, then consumes remove.
    /// ObservedRemoval alone may CAS terminal + artifact_bytes subtraction + audit in one commit.
    /// entry_count/reserved_bytes/retired_charges/64 ordinals remain untouched.
    ///
    /// Errors before the flow starts may be Err. Once intent persistence/removal may have begun,
    /// return PendingUnknown with the intent ID and fixed reason whenever possible; never claim
    /// rollback of native removal. Persisted intent remains available for explicit recovery.
    fn retire_prepared(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        candidate_index: usize,
        resume_intent: Option<&TaskEvidenceRetirementIntent>,
        prepared: Box<dyn PreparedArtifactRemoval>,
        at: &str,
    ) -> Result<TaskEvidenceRetirementResult>;

    /// Requires ResumeIntent plus the exact persisted immutable intent. NotFound without this
    /// intent never authorizes a refund. Revalidate current eligibility under IMMEDIATE.
    /// ObservedAbsence with durable parent identity uses the same once-only terminal/refund CAS.
    /// Present/Unknown keep quarantine and refund zero. AlreadyRetired invokes no native callback.
    /// A post-removal/commit uncertainty returns PendingUnknown, not a misleading plain Err.
    fn recover_prepared(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        candidate_index: usize,
        intent: &TaskEvidenceRetirementIntent,
        prepared: Box<dyn PreparedArtifactRecovery>,
        at: &str,
    ) -> Result<TaskEvidenceRetirementResult>;

    /// Existing reader only; absent additive maintenance schema is empty legacy history.
    /// Partial/malformed schema is unavailable, never silently recreated by a read.
    fn history(
        &self,
        workspace: &str,
        query: &TaskEvidenceRetirementHistoryQuery,
    ) -> Result<TaskEvidenceRetirementHistoryPage>;
}
