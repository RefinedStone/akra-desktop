//! Explicit artifact retirement. Legacy automatic entry/reservation retention is unchanged.
use super::*;
use anyhow::anyhow;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use rusqlite::OpenFlags;

use crate::application::port::outbound::task_evidence_artifact_availability_port::TaskEvidenceArtifactAvailabilityPort;
use crate::application::port::outbound::task_evidence_artifact_removal_port::{
    PreparedArtifactRecovery, PreparedArtifactRemoval,
};
use crate::application::port::outbound::task_evidence_maintenance_repository_port::TaskEvidenceMaintenanceRepositoryPort;
use crate::application::port::task_evidence_maintenance_contract::*;
use crate::domain::planning::PlanningAuthorityLocation;

use super::super as authority;

mod facts;
mod read;
mod schema;
mod write;

fn unavailable() -> anyhow::Error {
    anyhow!("task evidence maintenance is unavailable")
}

fn parse_time(value: &str) -> Result<DateTime<FixedOffset>> {
    if value.len() > 64 || value.chars().any(char::is_control) {
        return Err(unavailable());
    }
    DateTime::parse_from_rfc3339(value).map_err(|_| unavailable())
}

fn effective_cutoff(frozen: &str) -> Result<DateTime<FixedOffset>> {
    let actual = Utc::now()
        .checked_sub_signed(Duration::days(i64::from(TASK_EVIDENCE_RETENTION_DAYS)))
        .ok_or_else(unavailable)?
        .fixed_offset();
    Ok(parse_time(frozen)?.min(actual))
}

fn resolve_existing(
    workspace: &str,
) -> Result<(PlanningAuthorityLocation, TaskEvidenceMaintenanceBinding)> {
    let location =
        SqlitePlanningAuthorityAdapter::resolve_existing_repository_kernel_location(workspace)?
            .ok_or_else(unavailable)?;
    let binding = TaskEvidenceMaintenanceBinding::from_location(&location)?;
    Ok((location, binding))
}

fn recheck_binding(expected: &TaskEvidenceMaintenanceBinding) -> Result<PlanningAuthorityLocation> {
    let (location, current) = resolve_existing(&expected.canonical_workspace)?;
    if current != *expected {
        return Err(unavailable());
    }
    Ok(location)
}

fn validate_binding_in_store(
    db: &Connection,
    binding: &TaskEvidenceMaintenanceBinding,
) -> Result<()> {
    let identity = authority::read_metadata_string_connection(db, "repository_identity")?;
    if identity.as_deref() != Some(binding.repository_identity.as_str()) {
        return Err(unavailable());
    }
    Ok(())
}

fn validate_source_schema(db: &Connection) -> Result<()> {
    // This is the only pre-existing table mutated by retirement. An extra trigger could turn
    // its quota subtraction into receipt/outbox writes despite unchanged CREATE TABLE SQL.
    let triggers: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='trigger' AND tbl_name='task_evidence_state'",
        [], |row| row.get(0),
    )?;
    if triggers != 0 {
        return Err(unavailable());
    }
    super::schema::validate_schema(db)?;
    super::verification::validate_existing(db)?;
    schema::validate(db)?;
    Ok(())
}

fn open_read(
    workspace: &str,
) -> Result<(
    PlanningAuthorityLocation,
    TaskEvidenceMaintenanceBinding,
    authority::read_only::ReadOnlyStore,
)> {
    let (location, binding) = resolve_existing(workspace)?;
    let store = authority::read_only::open(&location)?.ok_or_else(unavailable)?;
    validate_binding_in_store(&store.connection, &binding)?;
    Ok((location, binding, store))
}

struct ExistingWriter {
    // Drop SQLite before releasing the existing readonly file/directory anchors.
    connection: Connection,
    anchor: authority::read_only::ReadOnlyStore,
    location: PlanningAuthorityLocation,
}

impl ExistingWriter {
    fn open(binding: &TaskEvidenceMaintenanceBinding) -> Result<Self> {
        let location = recheck_binding(binding)?;
        let anchor = authority::read_only::open(&location)?.ok_or_else(unavailable)?;
        validate_binding_in_store(&anchor.connection, binding)?;
        let connection = Connection::open_with_flags(
            &location.authority_store_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(authority::AUTHORITY_STORE_BUSY_TIMEOUT)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let mode: String = connection.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("delete") {
            return Err(unavailable());
        }
        connection.pragma_update(None, "synchronous", "EXTRA")?;
        let synchronous: i64 =
            connection.pragma_query_value(None, "synchronous", |row| row.get(0))?;
        if synchronous != 3 {
            return Err(unavailable());
        }
        anchor.verify(&location)?;
        validate_source_schema(&connection)?;
        validate_binding_in_store(&connection, binding)?;
        Ok(Self {
            connection,
            anchor,
            location,
        })
    }

    fn verify(&self, binding: &TaskEvidenceMaintenanceBinding) -> Result<()> {
        recheck_binding(binding)?;
        self.anchor.verify(&self.location)
    }
}

impl SqlitePlanningAuthorityAdapter {
    /// Ordinary sealed reads retain the existing non-Git authority namespace. A broken Git
    /// directory or missing incarnation is an error, never an invitation to read a plain store.
    /// This only locates existing state; it does not create a marker, directory or database.
    pub(crate) fn resolve_existing_task_evidence_read_location(
        workspace: &str,
    ) -> Result<PlanningAuthorityLocation> {
        (|| match Self::resolve_existing_repository_kernel_location(workspace)? {
            Some(location) => Ok(location),
            None => Self::resolve_authority_location_for_read(workspace)?.ok_or_else(unavailable),
        })()
        .map_err(|_| unavailable())
    }
}

impl TaskEvidenceArtifactAvailabilityPort for SqlitePlanningAuthorityAdapter {
    fn with_available_artifact(
        &self,
        workspace: &str,
        key: &TaskEvidenceArtifactKey,
        read_callback: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        (|| {
            key.validate()?;
            let location = Self::resolve_existing_task_evidence_read_location(workspace)?;
            let store = authority::read_only::open(&location)?.ok_or_else(unavailable)?;
            let tx = store.connection.unchecked_transaction()?;
            validate_source_schema(&tx)?;
            authority::validate_authority_store_schema(&tx, &location)?;
            let original = facts::for_key(&tx, key)?;
            if original.facts.key != *key || schema::read_by_key(&tx, key)?.is_some() {
                return Err(unavailable());
            }
            store.verify(&location)?;
            // The SELECTs above already acquired SHARED. T1 COMMIT cannot complete until this
            // bounded callback and read transaction end; native deletion is strictly after T1.
            read_callback()?;
            store.verify(&location)?;
            if Self::resolve_existing_task_evidence_read_location(workspace)? != location {
                return Err(unavailable());
            }
            tx.commit()?;
            Ok(())
        })()
        .map_err(|_| unavailable())
    }
}

impl TaskEvidenceMaintenanceRepositoryPort for SqlitePlanningAuthorityAdapter {
    fn binding(&self, workspace: &str) -> Result<TaskEvidenceMaintenanceBinding> {
        open_read(workspace)
            .map(|(_, binding, _)| binding)
            .map_err(|_| unavailable())
    }

    fn preview_candidates(
        &self,
        workspace: &str,
        query: &TaskEvidenceMaintenanceQuery,
        planned_at: &str,
    ) -> Result<TaskEvidenceMaintenancePreview> {
        read::preview(workspace, query, planned_at).map_err(|_| unavailable())
    }

    fn load_intent(
        &self,
        workspace: &str,
        retirement_id: &str,
    ) -> Result<Option<TaskEvidenceRetirementIntent>> {
        read::load_intent(workspace, retirement_id).map_err(|_| unavailable())
    }

    fn replay_result(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        candidate_index: usize,
    ) -> Result<Option<TaskEvidenceRetirementResult>> {
        read::replay(approved, candidate_index).map_err(|_| unavailable())
    }

    fn retire_prepared(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        candidate_index: usize,
        resume_intent: Option<&TaskEvidenceRetirementIntent>,
        prepared: Box<dyn PreparedArtifactRemoval>,
        at: &str,
    ) -> Result<TaskEvidenceRetirementResult> {
        write::retire(approved, candidate_index, resume_intent, prepared, at)
            .map_err(|_| unavailable())
    }

    fn recover_prepared(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        candidate_index: usize,
        intent: &TaskEvidenceRetirementIntent,
        prepared: Box<dyn PreparedArtifactRecovery>,
        at: &str,
    ) -> Result<TaskEvidenceRetirementResult> {
        write::recover(approved, candidate_index, intent, prepared, at).map_err(|_| unavailable())
    }

    fn history(
        &self,
        workspace: &str,
        query: &TaskEvidenceRetirementHistoryQuery,
    ) -> Result<TaskEvidenceRetirementHistoryPage> {
        read::history(workspace, query).map_err(|_| unavailable())
    }
}
