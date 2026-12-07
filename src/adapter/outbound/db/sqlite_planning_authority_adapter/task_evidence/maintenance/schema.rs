use super::*;

const RETIREMENTS: &str = "CREATE TABLE task_evidence_artifact_retirements (
    retirement_id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('worker','host')),
    attempt_id TEXT NOT NULL,
    receipt_event_id TEXT NOT NULL UNIQUE,
    intent_sha256 TEXT NOT NULL,
    intent_json TEXT NOT NULL CHECK(length(CAST(intent_json AS BLOB)) <= 65536),
    artifact_bytes INTEGER NOT NULL CHECK(artifact_bytes > 0 AND artifact_bytes <= 8388608),
    terminal_observation TEXT CHECK(terminal_observation IN ('observed_removal','observed_absence')),
    retired_at TEXT,
    refunded_bytes INTEGER NOT NULL DEFAULT 0,
    UNIQUE(kind,attempt_id),
    CHECK((terminal_observation IS NULL AND retired_at IS NULL AND refunded_bytes=0)
        OR (terminal_observation IS NOT NULL AND retired_at IS NOT NULL AND refunded_bytes=artifact_bytes))
) STRICT";
const HISTORY: &str = "CREATE TABLE task_evidence_artifact_retirement_history (
    sequence INTEGER PRIMARY KEY,
    retirement_id TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    event TEXT NOT NULL CHECK(event IN ('intent_committed','revalidation_rejected','removal_unknown',
        'recovery_unknown','observed_removal','observed_absence','refund_committed')),
    reason TEXT,
    refunded_bytes INTEGER NOT NULL CHECK(refunded_bytes >= 0),
    FOREIGN KEY(retirement_id) REFERENCES task_evidence_artifact_retirements(retirement_id)
) STRICT";
const OBJECTS: [(&str, &str); 2] = [
    ("task_evidence_artifact_retirements", RETIREMENTS),
    ("task_evidence_artifact_retirement_history", HISTORY),
];

pub(super) struct StoredRetirement {
    pub intent: TaskEvidenceRetirementIntent,
    pub terminal: Option<TaskEvidenceRetirementObservation>,
    pub history_sequence: u64,
}

fn normalized(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// No object means a valid legacy store. Any partial or modified feature is unavailable.
pub(super) fn validate(db: &Connection) -> Result<bool> {
    let count: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name IN
         ('task_evidence_artifact_retirements','task_evidence_artifact_retirement_history')",
        [],
        |row| row.get(0),
    )?;
    if count == 0 {
        return Ok(false);
    }
    if count != 2 {
        return Err(unavailable());
    }
    for (name, expected) in OBJECTS {
        let actual: String = db.query_row(
            "SELECT sql FROM sqlite_master WHERE name=?1 AND type='table'",
            [name],
            |row| row.get(0),
        )?;
        if normalized(&actual) != normalized(expected) {
            return Err(unavailable());
        }
    }
    let extra: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE tbl_name IN
         ('task_evidence_artifact_retirements','task_evidence_artifact_retirement_history')
         AND type!='table' AND NOT(type='index' AND name LIKE 'sqlite_autoindex_%' AND sql IS NULL)",
        [],
        |row| row.get(0),
    )?;
    if extra != 0 {
        return Err(unavailable());
    }
    Ok(true)
}

pub(super) fn ensure(tx: &Transaction<'_>) -> Result<()> {
    if !validate(tx)? {
        for (_, sql) in OBJECTS {
            tx.execute_batch(sql)?;
        }
        validate(tx)?;
    }
    Ok(())
}

pub(super) fn label<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_value(value)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(unavailable)
}

pub(super) fn read_by_key(
    db: &Connection,
    key: &TaskEvidenceArtifactKey,
) -> Result<Option<StoredRetirement>> {
    if !validate(db)? {
        return Ok(None);
    }
    let id: Option<String> = db
        .query_row(
            "SELECT retirement_id FROM task_evidence_artifact_retirements
             WHERE kind=?1 AND attempt_id=?2",
            params![label(&key.kind)?, key.attempt_id],
            |row| row.get(0),
        )
        .optional()?;
    id.map(|id| read_by_id(db, &id)?.ok_or_else(unavailable))
        .transpose()
}

type RetirementRow = (
    String,
    String,
    String,
    String,
    String,
    u64,
    Option<String>,
    Option<String>,
    u64,
);

pub(super) fn read_by_id(db: &Connection, id: &str) -> Result<Option<StoredRetirement>> {
    validate_evidence_token(id)?;
    if !validate(db)? {
        return Ok(None);
    }
    let row: Option<RetirementRow> = db
        .query_row(
            "SELECT kind,attempt_id,receipt_event_id,intent_sha256,intent_json,
             artifact_bytes,terminal_observation,retired_at,refunded_bytes
             FROM task_evidence_artifact_retirements WHERE retirement_id=?1
               AND length(CAST(intent_json AS BLOB))<=65536",
            [id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                ))
            },
        )
        .optional()?;
    let Some((kind, attempt, event, fingerprint, json, bytes, observation, retired_at, refunded)) =
        row
    else {
        return Ok(None);
    };
    let intent: TaskEvidenceRetirementIntent = serde_json::from_str(&json)?;
    intent.validate()?;
    if intent.retirement_id != id
        || kind != label(&intent.facts.key.kind)?
        || attempt != intent.facts.key.attempt_id
        || event != intent.facts.receipt_event_id
        || fingerprint != intent.intent_sha256
        || bytes != intent.facts.key.artifact.size_bytes
    {
        return Err(unavailable());
    }
    let terminal = match (observation.as_deref(), retired_at.as_deref()) {
        (None, None) if refunded == 0 => None,
        (Some("observed_removal"), Some(at)) if refunded == bytes => {
            parse_time(at)?;
            Some(TaskEvidenceRetirementObservation::ObservedRemoval)
        }
        (Some("observed_absence"), Some(at)) if refunded == bytes => {
            parse_time(at)?;
            Some(TaskEvidenceRetirementObservation::ObservedAbsence)
        }
        _ => return Err(unavailable()),
    };
    let history_sequence: u64 = db.query_row(
        "SELECT coalesce(max(sequence),0) FROM task_evidence_artifact_retirement_history
         WHERE retirement_id=?1",
        [id],
        |row| row.get(0),
    )?;
    if history_sequence == 0 {
        return Err(unavailable());
    }
    let (refund_count, refund_sum): (u64, u64) = db.query_row(
        "SELECT count(*),coalesce(sum(refunded_bytes),0)
         FROM task_evidence_artifact_retirement_history
         WHERE retirement_id=?1 AND event='refund_committed'",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if (terminal.is_some() && (refund_count != 1 || refund_sum != bytes))
        || (terminal.is_none() && (refund_count != 0 || refund_sum != 0))
    {
        return Err(unavailable());
    }
    Ok(Some(StoredRetirement {
        intent,
        terminal,
        history_sequence,
    }))
}

pub(super) fn append_history(
    tx: &Transaction<'_>,
    intent: &TaskEvidenceRetirementIntent,
    at: &str,
    event: TaskEvidenceRetirementHistoryEvent,
    reason: Option<TaskEvidenceRetirementReason>,
    refunded_bytes: u64,
) -> Result<u64> {
    parse_time(at)?;
    tx.execute(
        "INSERT INTO task_evidence_artifact_retirement_history
         (retirement_id,observed_at,event,reason,refunded_bytes) VALUES(?1,?2,?3,?4,?5)",
        params![
            intent.retirement_id,
            at,
            label(&event)?,
            reason.as_ref().map(label).transpose()?,
            refunded_bytes as i64,
        ],
    )?;
    u64::try_from(tx.last_insert_rowid())
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(unavailable)
}

pub(super) fn insert_intent(
    tx: &Transaction<'_>,
    intent: &TaskEvidenceRetirementIntent,
) -> Result<u64> {
    intent.validate()?;
    let json = serde_json::to_string(intent)?;
    if json.len() > 65536 {
        return Err(unavailable());
    }
    tx.execute(
        "INSERT INTO task_evidence_artifact_retirements
         (retirement_id,kind,attempt_id,receipt_event_id,intent_sha256,intent_json,artifact_bytes)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            intent.retirement_id,
            label(&intent.facts.key.kind)?,
            intent.facts.key.attempt_id,
            intent.facts.receipt_event_id,
            intent.intent_sha256,
            json,
            intent.facts.key.artifact.size_bytes as i64,
        ],
    )?;
    append_history(
        tx,
        intent,
        &intent.intent_at,
        TaskEvidenceRetirementHistoryEvent::IntentCommitted,
        None,
        0,
    )
}

pub(super) fn terminal_result(row: &StoredRetirement) -> Option<TaskEvidenceRetirementResult> {
    row.terminal
        .map(|observation| TaskEvidenceRetirementResult {
            retirement_id: Some(row.intent.retirement_id.clone()),
            receipt_event_id: row.intent.facts.receipt_event_id.clone(),
            key: row.intent.facts.key.clone(),
            state: TaskEvidenceRetirementState::AlreadyRetired,
            reason: None,
            refunded_bytes: 0,
            observation,
            history_sequence: Some(row.history_sequence),
        })
}

pub(super) fn refund(
    tx: &Transaction<'_>,
    intent: &TaskEvidenceRetirementIntent,
    at: &str,
    observation: TaskEvidenceRetirementObservation,
) -> Result<TaskEvidenceRetirementResult> {
    let (label, event) = match observation {
        TaskEvidenceRetirementObservation::ObservedRemoval => (
            "observed_removal",
            TaskEvidenceRetirementHistoryEvent::ObservedRemoval,
        ),
        TaskEvidenceRetirementObservation::ObservedAbsence => (
            "observed_absence",
            TaskEvidenceRetirementHistoryEvent::ObservedAbsence,
        ),
        _ => return Err(unavailable()),
    };
    let bytes = intent.facts.key.artifact.size_bytes;
    if tx.execute(
        "UPDATE task_evidence_artifact_retirements
         SET terminal_observation=?1,retired_at=?2,refunded_bytes=?3
         WHERE retirement_id=?4 AND intent_sha256=?5 AND intent_json=?6
           AND terminal_observation IS NULL AND refunded_bytes=0",
        params![
            label,
            at,
            bytes as i64,
            intent.retirement_id,
            intent.intent_sha256,
            serde_json::to_string(intent)?
        ],
    )? != 1
    {
        return Err(unavailable());
    }
    if tx.execute(
        "UPDATE task_evidence_state SET artifact_bytes=artifact_bytes-?1
         WHERE singleton=1 AND artifact_bytes>=?1",
        [bytes as i64],
    )? != 1
    {
        return Err(unavailable());
    }
    append_history(tx, intent, at, event, None, 0)?;
    let sequence = append_history(
        tx,
        intent,
        at,
        TaskEvidenceRetirementHistoryEvent::RefundCommitted,
        None,
        bytes,
    )?;
    Ok(TaskEvidenceRetirementResult {
        retirement_id: Some(intent.retirement_id.clone()),
        receipt_event_id: intent.facts.receipt_event_id.clone(),
        key: intent.facts.key.clone(),
        state: TaskEvidenceRetirementState::Retired,
        reason: None,
        refunded_bytes: bytes,
        observation,
        history_sequence: Some(sequence),
    })
}
