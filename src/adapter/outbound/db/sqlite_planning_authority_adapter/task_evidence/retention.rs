//! Pressure-only retirement of evidence quota. No artifact
//! path is opened or deleted, and no receipt, attempt or event is rewritten.
use super::*;

/// Called within the same IMMEDIATE transaction that will reserve the new
/// entry. Rollback restores both the old charge and its audit marker.
pub(super) fn refund(tx: &Transaction<'_>, needs_bytes: bool) -> Result<bool> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_evidence_retired_charges (
        attempt_id TEXT PRIMARY KEY NOT NULL,
        receipt_event_id TEXT NOT NULL UNIQUE,
        retired_at TEXT NOT NULL,
        reserved_bytes INTEGER NOT NULL CHECK(reserved_bytes >= 0)
    ) STRICT",
    )?;
    // Only durable, acknowledged facts from inactive terminal tasks are eligible.
    // Byte pressure must specifically select a never-bound host run. Every other
    // terminal outcome keeps all of its previously charged artifact bytes.
    let candidate: Option<String> = tx.query_row(
        "SELECT e.event_id FROM task_evidence_events e
         JOIN planning_tasks t ON t.task_id=coalesce(
             json_extract(e.payload_json,'$.receipt.attempt.scope.task_id'),
             json_extract(e.payload_json,'$.receipt.evidence.attempt.scope.task_id'),
             json_extract(e.payload_json,'$.receipt.waiver.scope.task_id'))
         WHERE e.acknowledged=1 AND json_extract(t.content_json,'$.status') IN ('done','cancelled')
           AND julianday(json_extract(t.content_json,'$.updated_at')) <= julianday('now','-30 days')
           AND julianday(coalesce(json_extract(e.payload_json,'$.receipt.finished_at'),
                     json_extract(e.payload_json,'$.receipt.evidence.recorded_at'),
                     json_extract(e.payload_json,'$.receipt.waiver.recorded_at'))) <= julianday('now','-30 days')
           AND (?1=0 OR (json_extract(e.payload_json,'$.kind')='verification_finished'
             AND json_extract(e.payload_json,'$.receipt.result.kind')='interrupted'
             AND json_extract(e.payload_json,'$.receipt.manifest') IS NULL
             AND json_extract(e.payload_json,'$.receipt.artifact') IS NULL))
           AND NOT EXISTS (SELECT 1 FROM runtime_slot_leases l WHERE json_extract(l.content,'$.task_id')=t.task_id)
           AND NOT EXISTS (SELECT 1 FROM runtime_distributor_queue q WHERE json_extract(q.content,'$.task_id')=t.task_id)
           AND NOT EXISTS (SELECT 1 FROM task_evidence_retired_charges a WHERE a.receipt_event_id=e.event_id)
         ORDER BY e.evidence_revision LIMIT 1", [needs_bytes], |row| row.get(0)
    ).optional()?;
    let Some(event_id) = candidate else {
        return Ok(false);
    };
    let event = super::queries::require_event(tx, &event_id)?;
    let (id, reserved) = match &event {
        TaskEvidenceEvent::VerificationFinished { receipt } => {
            let before_bind = receipt.manifest.is_none()
                && receipt.artifact.is_none()
                && matches!(
                    receipt.result,
                    crate::domain::planning::verification::TaskVerificationResult::Interrupted {}
                );
            (
                &receipt.attempt.attempt_id,
                if before_bind {
                    MAX_TASK_EVIDENCE_ARTIFACT_BYTES
                } else {
                    0
                },
            )
        }
        TaskEvidenceEvent::Recorded { receipt } => (&receipt.evidence.attempt.attempt_id, 0),
        // Waivers have no attempt. Their namespaced event ID cannot collide with an attempt token.
        TaskEvidenceEvent::Waived { .. } => (&event_id, 0),
    };
    if needs_bytes && reserved == 0 {
        return Err(TaskEvidenceError::Unavailable.into());
    }
    tx.execute(
        "INSERT INTO task_evidence_retired_charges VALUES (?1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'),?3)",
        params![id, event_id, reserved],
    )?;
    if tx.execute(
        "UPDATE task_evidence_state SET entry_count=entry_count-1, reserved_bytes=reserved_bytes-?1
         WHERE singleton=1 AND entry_count>=1 AND reserved_bytes>=?1",
        [reserved],
    )? != 1
    {
        return Err(TaskEvidenceError::Unavailable.into());
    }
    Ok(true)
}
