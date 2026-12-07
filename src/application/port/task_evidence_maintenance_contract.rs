//! Host-observed, operator-confirmed retirement of old sealed evidence artifacts.
//! These are application contracts, not changes to the original receipt/outbox schema.
//! Serialized plans and observations are data; only a native prepared handle can remove bytes.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration, FixedOffset};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::domain::planning::PlanningAuthorityLocation;
use crate::domain::planning::evidence::{
    MAX_TASK_EVIDENCE_PAGE, MAX_TASK_EVIDENCE_REVISION, TaskEvidenceArtifact, TaskEvidenceScope,
    validate_evidence_identifier, validate_evidence_request_id, validate_evidence_token,
};

pub const TASK_EVIDENCE_MAINTENANCE_SCHEMA: u32 = 1;
pub const MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES: usize = 4 * 1024 * 1024;
pub const TASK_EVIDENCE_RETENTION_DAYS: u32 = 30;
const POLICY_ID: &str = "task-evidence-terminal-artifacts-v1";
const POLICY_BYTES: &[u8] =
    b"{\"schema\":1,\"policy_id\":\"task-evidence-terminal-artifacts-v1\",\"terminal_retention_days\":30}";
const PLAN_DOMAIN: &[u8] = b"task-evidence-maintenance-plan-v1\0";
const INTENT_DOMAIN: &[u8] = b"task-evidence-retirement-intent-v1\0";

fn invalid() -> anyhow::Error {
    anyhow!("task evidence maintenance input is invalid")
}

fn digest(domain: &[u8], bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(domain);
    hash.update(bytes);
    format!("{:x}", hash.finalize())
}

fn bounded_text(value: &str, maximum: usize) -> Result<()> {
    if value.is_empty()
        || value.len() > maximum
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    Ok(())
}

fn time(value: &str) -> Result<DateTime<FixedOffset>> {
    bounded_text(value, 64)?;
    DateTime::parse_from_rfc3339(value).map_err(|_| invalid())
}

fn revision(planning: i64, evidence: u64) -> Result<()> {
    if planning < 0 || evidence > MAX_TASK_EVIDENCE_REVISION {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceArtifactKind {
    Worker,
    Host,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceArtifactKey {
    pub kind: TaskEvidenceArtifactKind,
    pub attempt_id: String,
    pub artifact: TaskEvidenceArtifact,
}

impl TaskEvidenceArtifactKey {
    pub fn validate(&self) -> Result<()> {
        validate_evidence_token(&self.attempt_id)?;
        self.artifact.validate()?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceNativePlatform {
    Windows,
    Unix,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceNativeStamp {
    pub platform: TaskEvidenceNativePlatform,
    /// Stable live parent identity; never child-dependent parent size/mtime/ctime.
    pub parent_key: String,
    /// Proven restart identity (Windows creation or supported Unix birth/generation).
    /// None never authorizes an absence-based refund after restart.
    pub parent_recovery_key: Option<String>,
    pub file_key: String,
    /// Change observation of the held file, distinct from stable parent identity.
    pub file_change_key: String,
}

impl TaskEvidenceNativeStamp {
    pub fn validate(&self) -> Result<()> {
        for value in [
            Some(&self.parent_key),
            self.parent_recovery_key.as_ref(),
            Some(&self.file_key),
            Some(&self.file_change_key),
        ]
        .into_iter()
        .flatten()
        {
            if value.is_empty()
                || value.len() > 256
                || !value.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'.' | b'_' | b'-')
                })
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceArtifactObservation {
    pub key: TaskEvidenceArtifactKey,
    pub native: TaskEvidenceNativeStamp,
}

impl TaskEvidenceArtifactObservation {
    pub fn validate(&self) -> Result<()> {
        self.key.validate()?;
        self.native.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceMaintenanceBinding {
    pub canonical_workspace: String,
    pub canonical_repo_root: String,
    pub repository_identity: String,
    pub authority_store_path: String,
    pub runtime_dir: String,
}

impl TaskEvidenceMaintenanceBinding {
    pub fn validate(&self) -> Result<()> {
        for value in [
            &self.canonical_workspace,
            &self.canonical_repo_root,
            &self.authority_store_path,
            &self.runtime_dir,
        ] {
            bounded_text(value, 4096)?;
            if !Path::new(value).is_absolute() {
                return Err(invalid());
            }
        }
        let incarnation = self
            .repository_identity
            .strip_prefix("akra-repository-incarnation-v1:")
            .ok_or_else(invalid)?;
        validate_evidence_token(incarnation)?;
        Ok(())
    }

    /// Deterministic identity for pagination and intent data, not filesystem authority.
    pub fn sha256(&self) -> Result<String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        Ok(digest(b"task-evidence-maintenance-binding-v1\0", &bytes))
    }

    pub fn from_location(location: &PlanningAuthorityLocation) -> Result<Self> {
        let binding = Self {
            canonical_workspace: location.workspace_root.clone(),
            canonical_repo_root: location.canonical_repo_root.clone(),
            repository_identity: location.repository_identity.clone(),
            authority_store_path: location.authority_store_path.clone(),
            runtime_dir: location.runtime_dir.clone(),
        };
        binding.validate()?;
        Ok(binding)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceRetentionPolicy {
    pub schema: u32,
    pub policy_id: String,
    pub terminal_retention_days: u32,
    pub policy_sha256: String,
}

impl TaskEvidenceRetentionPolicy {
    pub fn current() -> Self {
        Self {
            schema: TASK_EVIDENCE_MAINTENANCE_SCHEMA,
            policy_id: POLICY_ID.to_owned(),
            terminal_retention_days: TASK_EVIDENCE_RETENTION_DAYS,
            policy_sha256: digest(b"task-evidence-retention-policy-v1\0", POLICY_BYTES),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self != &Self::current() {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn cutoff_at(&self, planned_at: &str) -> Result<String> {
        self.validate()?;
        let cutoff = time(planned_at)?
            .checked_sub_signed(Duration::days(i64::from(self.terminal_retention_days)))
            .ok_or_else(invalid)?;
        Ok(cutoff.to_rfc3339())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceRetirementFacts {
    pub receipt_event_id: String,
    pub scope: TaskEvidenceScope,
    pub criterion_id: String,
    pub evidence_revision: u64,
    /// Digests of exact original stored UTF-8 JSON bytes, before parsing or reserialization.
    pub original_receipt_sha256: String,
    pub original_event_payload_sha256: String,
    pub key: TaskEvidenceArtifactKey,
}

impl TaskEvidenceRetirementFacts {
    pub fn validate(&self) -> Result<()> {
        validate_evidence_request_id(&self.receipt_event_id)?;
        self.scope.validate()?;
        validate_evidence_identifier(&self.criterion_id)?;
        if self.scope.acceptance_revision == 0
            || self.evidence_revision == 0
            || self.evidence_revision > MAX_TASK_EVIDENCE_REVISION
        {
            return Err(invalid());
        }
        validate_evidence_token(&self.original_receipt_sha256)?;
        validate_evidence_token(&self.original_event_payload_sha256)?;
        self.key.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TaskEvidenceRetirementAction {
    NewIntent,
    ResumeIntent {
        retirement_id: String,
        intent_sha256: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceRetirementCandidate {
    pub facts: TaskEvidenceRetirementFacts,
    pub observation: TaskEvidenceArtifactObservation,
    pub action: TaskEvidenceRetirementAction,
}

impl TaskEvidenceRetirementCandidate {
    pub fn validate(&self) -> Result<()> {
        self.facts.validate()?;
        self.observation.validate()?;
        if self.facts.key != self.observation.key {
            return Err(invalid());
        }
        if let TaskEvidenceRetirementAction::ResumeIntent {
            retirement_id,
            intent_sha256,
        } = &self.action
        {
            validate_evidence_token(retirement_id)?;
            validate_evidence_token(intent_sha256)?;
        }
        Ok(())
    }
}

/// Immutable, persisted intent data. This is never a native deletion capability.
/// Terminal state is stored separately so retries do not replace the original approval hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceRetirementIntent {
    pub schema: u32,
    pub retirement_id: String,
    pub binding: TaskEvidenceMaintenanceBinding,
    pub policy_sha256: String,
    pub approved_plan_sha256: String,
    pub facts: TaskEvidenceRetirementFacts,
    pub observation: TaskEvidenceArtifactObservation,
    pub intent_at: String,
    pub intent_sha256: String,
}

impl TaskEvidenceRetirementIntent {
    fn validate_fields(&self) -> Result<()> {
        if self.schema != TASK_EVIDENCE_MAINTENANCE_SCHEMA
            || self.policy_sha256 != TaskEvidenceRetentionPolicy::current().policy_sha256
        {
            return Err(invalid());
        }
        validate_evidence_token(&self.retirement_id)?;
        validate_evidence_token(&self.approved_plan_sha256)?;
        self.binding.validate()?;
        self.facts.validate()?;
        self.observation.validate()?;
        time(&self.intent_at)?;
        if self.facts.key != self.observation.key {
            return Err(invalid());
        }
        Ok(())
    }

    fn computed_sha256(&self) -> Result<String> {
        let mut unsigned = self.clone();
        unsigned.intent_sha256.clear();
        let bytes = serde_json::to_vec(&unsigned).map_err(|_| invalid())?;
        if bytes.len() > MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES {
            return Err(invalid());
        }
        Ok(digest(INTENT_DOMAIN, &bytes))
    }

    pub fn seal(mut self) -> Result<Self> {
        self.validate_fields()?;
        self.intent_sha256 = self.computed_sha256()?;
        Ok(self)
    }

    pub fn validate(&self) -> Result<()> {
        self.validate_fields()?;
        validate_evidence_token(&self.intent_sha256)?;
        if self.intent_sha256 != self.computed_sha256()? {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn matches_candidate(&self, candidate: &TaskEvidenceRetirementCandidate) -> bool {
        matches!(
            &candidate.action,
            TaskEvidenceRetirementAction::ResumeIntent { retirement_id, intent_sha256 }
                if retirement_id == &self.retirement_id && intent_sha256 == &self.intent_sha256
        ) && candidate.facts == self.facts
            && candidate.observation == self.observation
    }

    pub fn resume_candidate(&self) -> Result<TaskEvidenceRetirementCandidate> {
        self.validate()?;
        Ok(TaskEvidenceRetirementCandidate {
            facts: self.facts.clone(),
            observation: self.observation.clone(),
            action: TaskEvidenceRetirementAction::ResumeIntent {
                retirement_id: self.retirement_id.clone(),
                intent_sha256: self.intent_sha256.clone(),
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskEvidenceRetirementPreviewCandidate {
    NewIntent {
        facts: Box<TaskEvidenceRetirementFacts>,
    },
    /// Uses the original verified observation. Do not read a quarantined artifact through the
    /// ordinary availability callback; prepare/removal/recovery are separate approved paths.
    ResumeIntent {
        intent: Box<TaskEvidenceRetirementIntent>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceProtectionReason {
    CurrentEvidence,
    HistoricalFallback,
    LatestHumanReview,
    Unacknowledged,
    TaskNotTerminal,
    RetentionPending,
    ActiveLeaseOrQueue,
    IncompleteReservation,
    UncertainCapture,
    NoArtifact,
    InvalidOrUnavailable,
    AlreadyRetired,
    ObservationUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceProtectionCount {
    pub reason: TaskEvidenceProtectionReason,
    pub records: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceMaintenanceCursor {
    pub binding_sha256: String,
    pub planning_revision: i64,
    pub evidence_revision: u64,
    pub planned_at: String,
    /// Last scanned event, including protected events. This advances a candidate-empty page.
    pub after_evidence_revision: u64,
}

impl TaskEvidenceMaintenanceCursor {
    pub fn validate(&self) -> Result<()> {
        validate_evidence_token(&self.binding_sha256)?;
        revision(self.planning_revision, self.evidence_revision)?;
        time(&self.planned_at)?;
        if self.after_evidence_revision == 0
            || self.after_evidence_revision > self.evidence_revision
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEvidenceMaintenanceQuery {
    pub cursor: Option<TaskEvidenceMaintenanceCursor>,
    pub limit: usize,
}

impl Default for TaskEvidenceMaintenanceQuery {
    fn default() -> Self {
        Self {
            cursor: None,
            limit: MAX_TASK_EVIDENCE_PAGE,
        }
    }
}

impl TaskEvidenceMaintenanceQuery {
    pub fn validate(&self) -> Result<()> {
        if !(1..=MAX_TASK_EVIDENCE_PAGE).contains(&self.limit) {
            return Err(invalid());
        }
        if let Some(cursor) = &self.cursor {
            cursor.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEvidenceMaintenancePreview {
    pub binding: TaskEvidenceMaintenanceBinding,
    pub policy: TaskEvidenceRetentionPolicy,
    pub planned_at: String,
    pub cutoff_at: String,
    pub planning_revision: i64,
    pub evidence_revision: u64,
    pub candidates: Vec<TaskEvidenceRetirementPreviewCandidate>,
    pub scanned_events: usize,
    pub protected_counts: Vec<TaskEvidenceProtectionCount>,
    pub truncated: bool,
    pub next_cursor: Option<TaskEvidenceMaintenanceCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceMaintenancePlan {
    pub schema: u32,
    pub binding: TaskEvidenceMaintenanceBinding,
    pub policy: TaskEvidenceRetentionPolicy,
    pub planned_at: String,
    pub cutoff_at: String,
    pub planning_revision: i64,
    pub evidence_revision: u64,
    /// Strict ascending (event revision, event id, kind, attempt id); no duplicate artifact/event.
    pub candidates: Vec<TaskEvidenceRetirementCandidate>,
    pub candidate_bytes: u64,
    pub scanned_events: usize,
    pub protected_counts: Vec<TaskEvidenceProtectionCount>,
    pub truncated: bool,
    pub next_cursor: Option<TaskEvidenceMaintenanceCursor>,
    pub plan_sha256: String,
}

impl TaskEvidenceMaintenancePlan {
    fn validate_fields(&self) -> Result<()> {
        if self.schema != TASK_EVIDENCE_MAINTENANCE_SCHEMA
            || self.candidates.len() > MAX_TASK_EVIDENCE_PAGE
            || self.scanned_events > MAX_TASK_EVIDENCE_PAGE
            || self.candidates.len() > self.scanned_events
            || self.protected_counts.len() > MAX_TASK_EVIDENCE_PAGE
        {
            return Err(invalid());
        }
        self.binding.validate()?;
        self.policy.validate()?;
        revision(self.planning_revision, self.evidence_revision)?;
        if time(&self.cutoff_at)? != time(&self.policy.cutoff_at(&self.planned_at)?)? {
            return Err(invalid());
        }
        let mut keys = BTreeSet::new();
        let mut events = BTreeSet::new();
        let mut bytes = 0_u64;
        let mut previous = None;
        for candidate in &self.candidates {
            candidate.validate()?;
            let facts = &candidate.facts;
            let order = (
                facts.evidence_revision,
                facts.receipt_event_id.as_str(),
                facts.key.kind,
                facts.key.attempt_id.as_str(),
            );
            if facts.evidence_revision > self.evidence_revision
                || previous.is_some_and(|last| last >= order)
                || !keys.insert((facts.key.kind, facts.key.attempt_id.as_str()))
                || !events.insert(facts.receipt_event_id.as_str())
            {
                return Err(invalid());
            }
            previous = Some(order);
            bytes = bytes
                .checked_add(facts.key.artifact.size_bytes)
                .ok_or_else(invalid)?;
        }
        if bytes != self.candidate_bytes {
            return Err(invalid());
        }
        let mut reasons = BTreeSet::new();
        let mut protected = 0_usize;
        for count in &self.protected_counts {
            if count.records == 0 || !reasons.insert(count.reason) {
                return Err(invalid());
            }
            protected = protected
                .checked_add(count.records as usize)
                .ok_or_else(invalid)?;
        }
        // Each scanned event is either a candidate or one first blocking reason.
        if protected.checked_add(self.candidates.len()) != Some(self.scanned_events) {
            return Err(invalid());
        }
        if self.truncated != self.next_cursor.is_some() {
            return Err(invalid());
        }
        if let Some(cursor) = &self.next_cursor {
            cursor.validate()?;
            if self.scanned_events == 0
                || cursor.binding_sha256 != self.binding.sha256()?
                || cursor.planning_revision != self.planning_revision
                || cursor.evidence_revision != self.evidence_revision
                || cursor.planned_at != self.planned_at
                || self
                    .candidates
                    .iter()
                    .any(|c| c.facts.evidence_revision > cursor.after_evidence_revision)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn computed_sha256(&self) -> Result<String> {
        // Field order follows this struct. The digest field is the empty string in hashed bytes.
        let mut unsigned = self.clone();
        unsigned.plan_sha256.clear();
        let bytes = serde_json::to_vec(&unsigned).map_err(|_| invalid())?;
        if bytes.len() > MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES {
            return Err(invalid());
        }
        Ok(digest(PLAN_DOMAIN, &bytes))
    }

    pub fn seal(mut self) -> Result<Self> {
        self.validate_fields()?;
        self.plan_sha256 = self.computed_sha256()?;
        Ok(self)
    }

    pub fn validate(&self) -> Result<()> {
        self.validate_fields()?;
        validate_evidence_token(&self.plan_sha256)?;
        if self.plan_sha256 != self.computed_sha256()? {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES {
            return Err(invalid());
        }
        let plan: Self = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        plan.validate()?;
        Ok(plan)
    }

    pub fn to_json(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        if bytes.len() > MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

/// In-process approval only. No public fields, Clone, serialization or unchecked conversion.
/// C validates the current read-only binding before confirm, then acquires the pool permit.
pub struct ApprovedTaskEvidenceMaintenancePlan {
    plan: TaskEvidenceMaintenancePlan,
}

impl ApprovedTaskEvidenceMaintenancePlan {
    pub fn confirm(
        plan: TaskEvidenceMaintenancePlan,
        confirm: &mut dyn FnMut(&TaskEvidenceMaintenancePlan) -> Result<bool>,
    ) -> Result<Option<Self>> {
        plan.validate()?;
        if confirm(&plan)? {
            Ok(Some(Self { plan }))
        } else {
            Ok(None)
        }
    }

    pub fn plan(&self) -> &TaskEvidenceMaintenancePlan {
        &self.plan
    }

    pub fn candidate(&self, index: usize) -> Result<&TaskEvidenceRetirementCandidate> {
        self.plan.candidates.get(index).ok_or_else(invalid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactRemovalUnknownReason {
    NativeUnavailable,
    ParentChanged,
    FileChanged,
    ContentChanged,
    DeletePending,
    AbsenceUnconfirmed,
    RecoveryIdentityUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactRemovalObservation {
    ObservedRemoval,
    Unknown(ArtifactRemovalUnknownReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactRecoveryObservation {
    ObservedAbsence,
    Present,
    Unknown(ArtifactRemovalUnknownReason),
}

/// Fixed public reason codes only. Never copy an OS/SQLite/JSON error string or native path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceRetirementReason {
    InvalidPlan,
    BindingChanged,
    ReceiptChanged,
    Protected,
    AvailabilityUnavailable,
    ObservationUnavailable,
    PreparationUnavailable,
    NativeIdentityChanged,
    IntentUnavailable,
    IntentMismatch,
    NativeRemovalUnknown,
    RecoveryUnavailable,
    ArtifactPresent,
    StoreUnavailable,
    CommitUnknown,
    RefundConflict,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceRetirementState {
    Retired,
    PendingUnknown,
    Rejected,
    AlreadyRetired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceRetirementObservation {
    NotAttempted,
    ObservedRemoval,
    ObservedAbsence,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceRetirementResult {
    /// None is valid before an intent exists. A commit-unknown attempt keeps its proposed ID.
    pub retirement_id: Option<String>,
    pub receipt_event_id: String,
    pub key: TaskEvidenceArtifactKey,
    pub state: TaskEvidenceRetirementState,
    pub reason: Option<TaskEvidenceRetirementReason>,
    /// Only bytes confirmed refunded by this invocation, not a prior terminal transaction.
    pub refunded_bytes: u64,
    pub observation: TaskEvidenceRetirementObservation,
    pub history_sequence: Option<u64>,
}

impl TaskEvidenceRetirementResult {
    /// New candidate failure is rejected before mutation. Resume failure keeps its earlier
    /// durable intent pending; it must not be presented as a rollback of that intent.
    pub fn unavailable_before_native(
        candidate: &TaskEvidenceRetirementCandidate,
        reason: TaskEvidenceRetirementReason,
    ) -> Self {
        let (retirement_id, state, observation) = match &candidate.action {
            TaskEvidenceRetirementAction::NewIntent => (
                None,
                TaskEvidenceRetirementState::Rejected,
                TaskEvidenceRetirementObservation::NotAttempted,
            ),
            TaskEvidenceRetirementAction::ResumeIntent { retirement_id, .. } => (
                Some(retirement_id.clone()),
                TaskEvidenceRetirementState::PendingUnknown,
                TaskEvidenceRetirementObservation::Unknown,
            ),
        };
        Self {
            retirement_id,
            receipt_event_id: candidate.facts.receipt_event_id.clone(),
            key: candidate.facts.key.clone(),
            state,
            reason: Some(reason),
            refunded_bytes: 0,
            observation,
            history_sequence: None,
        }
    }

    /// Use once intent persistence or native removal may have begun. Error paths never infer
    /// absence, refund, rollback or "zero deletes" from an unavailable acknowledgement.
    pub fn pending_unknown(
        candidate: &TaskEvidenceRetirementCandidate,
        retirement_id: Option<String>,
        reason: TaskEvidenceRetirementReason,
    ) -> Self {
        Self {
            retirement_id,
            receipt_event_id: candidate.facts.receipt_event_id.clone(),
            key: candidate.facts.key.clone(),
            state: TaskEvidenceRetirementState::PendingUnknown,
            reason: Some(reason),
            refunded_bytes: 0,
            observation: TaskEvidenceRetirementObservation::Unknown,
            history_sequence: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceMaintenanceBatchReport {
    pub plan_sha256: String,
    pub results: Vec<TaskEvidenceRetirementResult>,
    pub confirmed_refunded_bytes: u64,
    pub interrupted: Option<TaskEvidenceRetirementReason>,
}

impl TaskEvidenceMaintenanceBatchReport {
    pub fn new(
        plan: &TaskEvidenceMaintenancePlan,
        results: Vec<TaskEvidenceRetirementResult>,
        interrupted: Option<TaskEvidenceRetirementReason>,
    ) -> Result<Self> {
        plan.validate()?;
        if results.len() > plan.candidates.len() {
            return Err(invalid());
        }
        let mut confirmed_refunded_bytes = 0_u64;
        for (result, candidate) in results.iter().zip(&plan.candidates) {
            if result.receipt_event_id != candidate.facts.receipt_event_id
                || result.key != candidate.facts.key
            {
                return Err(invalid());
            }
            if let Some(id) = &result.retirement_id {
                validate_evidence_token(id)?;
            }
            if result
                .history_sequence
                .is_some_and(|value| value == 0 || value > i64::MAX as u64)
            {
                return Err(invalid());
            }
            let terminal = matches!(
                result.state,
                TaskEvidenceRetirementState::Retired | TaskEvidenceRetirementState::AlreadyRetired
            );
            let observed = matches!(
                result.observation,
                TaskEvidenceRetirementObservation::ObservedRemoval
                    | TaskEvidenceRetirementObservation::ObservedAbsence
            );
            if terminal
                && (!observed
                    || result.retirement_id.is_none()
                    || result.history_sequence.is_none()
                    || result.reason.is_some())
            {
                return Err(invalid());
            }
            match result.state {
                TaskEvidenceRetirementState::Retired
                    if result.refunded_bytes != result.key.artifact.size_bytes =>
                {
                    return Err(invalid());
                }
                TaskEvidenceRetirementState::Rejected
                    if result.retirement_id.is_some()
                        || result.observation
                            != TaskEvidenceRetirementObservation::NotAttempted
                        || result.reason.is_none() =>
                {
                    return Err(invalid());
                }
                TaskEvidenceRetirementState::PendingUnknown
                    if result.observation != TaskEvidenceRetirementObservation::Unknown
                        || result.reason.is_none() =>
                {
                    return Err(invalid());
                }
                _ => {}
            }
            if result.state != TaskEvidenceRetirementState::Retired && result.refunded_bytes != 0 {
                return Err(invalid());
            }
            confirmed_refunded_bytes = confirmed_refunded_bytes
                .checked_add(result.refunded_bytes)
                .ok_or_else(invalid)?;
        }
        Ok(Self {
            plan_sha256: plan.plan_sha256.clone(),
            results,
            confirmed_refunded_bytes,
            interrupted,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEvidenceRetirementHistoryQuery {
    pub after_sequence: Option<u64>,
    pub limit: usize,
}

impl Default for TaskEvidenceRetirementHistoryQuery {
    fn default() -> Self {
        Self {
            after_sequence: None,
            limit: MAX_TASK_EVIDENCE_PAGE,
        }
    }
}

impl TaskEvidenceRetirementHistoryQuery {
    pub fn validate(&self) -> Result<()> {
        if !(1..=MAX_TASK_EVIDENCE_PAGE).contains(&self.limit)
            || self
                .after_sequence
                .is_some_and(|value| value == 0 || value > i64::MAX as u64)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvidenceRetirementHistoryEvent {
    IntentCommitted,
    RevalidationRejected,
    RemovalUnknown,
    RecoveryUnknown,
    ObservedRemoval,
    ObservedAbsence,
    RefundCommitted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceRetirementHistoryEntry {
    pub sequence: u64,
    pub retirement_id: String,
    pub receipt_event_id: String,
    pub key: TaskEvidenceArtifactKey,
    pub at: String,
    pub event: TaskEvidenceRetirementHistoryEvent,
    pub reason: Option<TaskEvidenceRetirementReason>,
    pub refunded_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEvidenceRetirementHistoryPage {
    pub binding: TaskEvidenceMaintenanceBinding,
    pub entries: Vec<TaskEvidenceRetirementHistoryEntry>,
    pub truncated: bool,
    pub next_sequence: Option<u64>,
}
