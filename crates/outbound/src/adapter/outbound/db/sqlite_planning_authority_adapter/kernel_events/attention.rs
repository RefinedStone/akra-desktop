use super::super::{SqlitePlanningAuthorityAdapter, store};
use crate::adapter::outbound::db::sqlite_issue_automation_store as issue_store;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityDistributorQueueRecord;
use crate::domain::kernel_event::RecordedKernelEvent;
use crate::domain::planning::{
    DirectionCatalogDocument, PlanningAuthorityLocation, RESULT_OUTPUT_FILE_PATH,
    TaskAuthorityDocument,
};
use anyhow::{Result, ensure};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Default)]
pub struct StoredAttentionSources {
    pub turns: Vec<RecordedKernelEvent>,
    pub waits: Vec<PlanningAuthorityDistributorQueueRecord>,
}

/// The plan that a kernel left. The caller validates it in the same way as a running kernel.
pub struct StoredPlanning {
    pub directions: DirectionCatalogDocument,
    pub tasks: TaskAuthorityDocument,
    pub result_output: String,
    pub documents: BTreeMap<String, String>,
}

impl SqlitePlanningAuthorityAdapter {
    pub fn attention_sources(workspace: &str) -> Result<StoredAttentionSources> {
        let Some(location) = Self::resolve_authority_location_for_read(workspace)? else {
            return Ok(StoredAttentionSources::default());
        };
        let Some(mut store) = super::issue_timeline::read_only::open(&location)? else {
            return Ok(StoredAttentionSources::default());
        };
        let tx = store.connection.transaction()?;
        let sources = StoredAttentionSources::read(&tx)?;
        tx.commit()?;
        Ok(sources)
    }

    /// True when the stores hold work that only a running kernel can judge: an unfinished planning task, a PR validation
    /// record, or an open issue decision. If not, `attention_sources` is the complete list of a stopped kernel.
    pub fn attention_needs_running_kernel(location: &PlanningAuthorityLocation) -> Result<bool> {
        if let Some(store) = super::issue_timeline::read_only::open(location)?
            && (has_rows(
                &store.connection,
                "planning_tasks",
                "status NOT IN ('done','cancelled')",
            )? || has_rows(&store.connection, "runtime_pr_validation_records", "1")?)
        {
            return Ok(true);
        }
        match super::issue_timeline::read_only::open_sibling(
            location,
            issue_store::DATABASE_NAME,
            issue_store::validate_existing_schema,
        )? {
            Some(store) => has_rows(&store.connection, "issue_decision_requests", "state='open'"),
            None => Ok(false),
        }
    }

    /// `None` means that this repository has no plan.
    pub fn stored_planning(location: &PlanningAuthorityLocation) -> Result<Option<StoredPlanning>> {
        // On Unix a folder outside Git keeps this file in the folder. Its directions and tasks are in the store.
        let folder = Path::new(&location.canonical_repo_root);
        let file = if cfg!(windows) || folder.join(".git").try_exists()? {
            None
        } else {
            crate::secure_fs::read_optional_file(folder, Path::new(RESULT_OUTPUT_FILE_PATH))?
        };
        let Some(mut store) = super::issue_timeline::read_only::open(location)? else {
            ensure!(file.is_none(), "the stored plan has no store");
            return Ok(None);
        };
        let tx = store.connection.transaction()?;
        let planning = StoredPlanning::read(&tx, file)?;
        tx.commit()?;
        Ok(planning)
    }
}

/// An older store can lack the table. `condition` is a constant of this file.
fn has_rows(db: &Connection, table: &str, condition: &str) -> Result<bool> {
    Ok(has_table(db, table)?
        && db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {condition})"),
            [],
            |row| row.get(0),
        )?)
}

fn has_table(db: &Connection, table: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |row| row.get(0),
    )
}

impl StoredPlanning {
    fn read(db: &Connection, file: Option<String>) -> Result<Option<Self>> {
        let documents = store::load_active_documents(db)?;
        let stored = documents.get(RESULT_OUTPUT_FILE_PATH).cloned();
        let Some(result_output) = file.or(stored) else {
            return Ok(None);
        };
        let (Some(directions), Some(tasks)) = (
            store::load_direction_catalog_from_connection(db)?,
            store::load_task_authority_from_connection(db)?,
        ) else {
            // The kernel stopped before it wrote the default plan. A kernel that starts writes the rest.
            ensure!(!result_output.trim().is_empty(), "the stored plan is blank");
            return Ok(None);
        };
        Ok(Some(Self {
            directions,
            tasks,
            result_output,
            documents,
        }))
    }
}

impl StoredAttentionSources {
    fn read(db: &Connection) -> Result<Self> {
        let mut sources = Self::default();
        if has_table(db, "kernel_events")? {
            // Keep starts so a stored retry can supersede an older live terminal receipt.
            // A later client turn on the same thread also supersedes an older kernel failure (#2818).
            let mut query = db.prepare("WITH latest AS (SELECT max(sequence) AS sequence FROM kernel_events
                WHERE kind IN ('turn_started','turn_ended','observed_turn_ended') GROUP BY thread_id)
                SELECT e.sequence,e.recorded_at,e.payload_json FROM latest JOIN kernel_events e USING(sequence)
                ORDER BY e.sequence")?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                sources.turns.push(RecordedKernelEvent {
                    sequence: row.get(0)?,
                    recorded_at: row.get(1)?,
                    event: serde_json::from_str(&row.get::<_, String>(2)?)?,
                });
            }
        }
        if has_table(db, "runtime_distributor_queue")? {
            let mut query = db.prepare(
                "SELECT content FROM runtime_distributor_queue WHERE queue_state='blocked'
                AND json_extract(content,'$.evidence_wait') IS NOT NULL ORDER BY queue_item_id",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                sources
                    .waits
                    .push(serde_json::from_str(&row.get::<_, String>(0)?)?);
            }
        }
        Ok(sources)
    }
}
