use super::*;

pub(super) struct OriginalArtifact {
    pub facts: TaskEvidenceRetirementFacts,
    pub recorded_at: String,
    pub acknowledged: bool,
}

/// Validate against the original worker/host ledger and event, retaining digests of raw JSON.
pub(super) fn for_event(db: &Connection, event_id: &str) -> Result<Option<OriginalArtifact>> {
    let (payload, acknowledged): (String, bool) = db.query_row(
        "SELECT payload_json,acknowledged FROM task_evidence_events
         WHERE event_id=?1 AND length(CAST(payload_json AS BLOB))<=1048576",
        [event_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let event = super::super::queries::require_event(db, event_id)?;
    let (kind, attempt_id, scope, criterion, artifact, recorded_at, receipt_json) = match event {
        TaskEvidenceEvent::Recorded { receipt } => {
            let attempt = &receipt.evidence.attempt;
            let json: String = db.query_row(
                "SELECT receipt_json FROM task_evidence_attempts WHERE attempt_id=?1
                 AND length(CAST(receipt_json AS BLOB))<=1048576",
                [&attempt.attempt_id],
                |row| row.get(0),
            )?;
            (
                TaskEvidenceArtifactKind::Worker,
                attempt.attempt_id.clone(),
                attempt.scope.clone(),
                attempt.criterion_id.clone(),
                receipt.evidence.artifact.clone(),
                receipt.evidence.recorded_at.clone(),
                json,
            )
        }
        TaskEvidenceEvent::VerificationFinished { receipt } => {
            let Some(artifact) = receipt.artifact.clone() else {
                return Ok(None);
            };
            // A never-bound/uncertain host reservation is not a removable sealed artifact.
            if receipt.manifest.is_none() {
                return Err(unavailable());
            }
            let attempt = &receipt.attempt;
            let json: String = db.query_row(
                "SELECT receipt_json FROM task_verification_runs WHERE attempt_id=?1
                 AND phase='finished' AND length(CAST(receipt_json AS BLOB))<=1048576",
                [&attempt.attempt_id],
                |row| row.get(0),
            )?;
            (
                TaskEvidenceArtifactKind::Host,
                attempt.attempt_id.clone(),
                attempt.scope.clone(),
                attempt.criterion_id.clone(),
                artifact,
                receipt.finished_at.clone(),
                json,
            )
        }
        TaskEvidenceEvent::Waived { .. } => return Ok(None),
    };
    let event_revision: u64 = db.query_row(
        "SELECT evidence_revision FROM task_evidence_events WHERE event_id=?1",
        [event_id],
        |row| row.get(0),
    )?;
    let facts = TaskEvidenceRetirementFacts {
        receipt_event_id: event_id.to_owned(),
        scope,
        criterion_id: criterion,
        evidence_revision: event_revision,
        original_receipt_sha256: format!("{:x}", Sha256::digest(receipt_json.as_bytes())),
        original_event_payload_sha256: format!("{:x}", Sha256::digest(payload.as_bytes())),
        key: TaskEvidenceArtifactKey {
            kind,
            attempt_id,
            artifact,
        },
    };
    facts.validate()?;
    parse_time(&recorded_at)?;
    Ok(Some(OriginalArtifact {
        facts,
        recorded_at,
        acknowledged,
    }))
}

pub(super) fn for_key(db: &Connection, key: &TaskEvidenceArtifactKey) -> Result<OriginalArtifact> {
    key.validate()?;
    let sql = match key.kind {
        TaskEvidenceArtifactKind::Worker => {
            "SELECT json_extract(receipt_json,'$.event_id') FROM task_evidence_attempts
             WHERE attempt_id=?1 AND receipt_json IS NOT NULL"
        }
        TaskEvidenceArtifactKind::Host => {
            "SELECT json_extract(receipt_json,'$.event_id') FROM task_verification_runs
             WHERE attempt_id=?1 AND receipt_json IS NOT NULL"
        }
    };
    let event: String = db.query_row(sql, [&key.attempt_id], |row| row.get(0))?;
    let original = for_event(db, &event)?.ok_or_else(unavailable)?;
    if original.facts.key != *key {
        return Err(unavailable());
    }
    Ok(original)
}

pub(super) fn require_exact(
    db: &Connection,
    expected: &TaskEvidenceRetirementFacts,
) -> Result<OriginalArtifact> {
    let original = for_event(db, &expected.receipt_event_id)?.ok_or_else(unavailable)?;
    if original.facts != *expected {
        return Err(unavailable());
    }
    Ok(original)
}

fn selected_attempts(
    db: &Connection,
    facts: &TaskEvidenceRetirementFacts,
    current_scope: Option<&str>,
) -> Result<(Option<String>, Option<String>)> {
    let (current, fallback) = match facts.key.kind {
        TaskEvidenceArtifactKind::Worker => (
            "SELECT attempt_id FROM task_evidence_attempts
             WHERE task_id=?1 AND criterion_id=?2 AND receipt_json IS NOT NULL
               AND ?3 IS NOT NULL AND scope_id=?3
             ORDER BY ordinal DESC,record_revision DESC LIMIT 1",
            "SELECT attempt_id FROM task_evidence_attempts
             WHERE task_id=?1 AND criterion_id=?2 AND receipt_json IS NOT NULL
               AND (?3 IS NULL OR scope_id<>?3)
             ORDER BY record_revision DESC LIMIT 1",
        ),
        TaskEvidenceArtifactKind::Host => (
            "SELECT attempt_id FROM task_verification_runs
             WHERE task_id=?1 AND criterion_id=?2 AND ?3 IS NOT NULL AND scope_id=?3
             ORDER BY rowid DESC LIMIT 1",
            "SELECT attempt_id FROM task_verification_runs
             WHERE task_id=?1 AND criterion_id=?2 AND (?3 IS NULL OR scope_id<>?3)
             ORDER BY rowid DESC LIMIT 1",
        ),
    };
    let query = |sql: &str| -> Result<Option<String>> {
        Ok(db
            .query_row(
                sql,
                params![facts.scope.task_id, facts.criterion_id, current_scope],
                |row| row.get::<_, String>(0),
            )
            .optional()?)
    };
    Ok((query(current)?, query(fallback)?))
}

fn latest_review_protects(db: &Connection, facts: &TaskEvidenceRetirementFacts) -> Result<bool> {
    if !table_exists(db, "task_human_reviews")? {
        return Ok(false);
    }
    // Query this criterion even if currently removed; readding it must not lose its latest review.
    let json: Option<String> = db
        .query_row(
            "SELECT receipt FROM task_human_reviews WHERE task_id=?1 AND criterion_id=?2
         ORDER BY revision DESC LIMIT 1",
            params![facts.scope.task_id, facts.criterion_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(json) = json else { return Ok(false) };
    let review: HumanEvidenceReview = serde_json::from_str(&json)?;
    validate_evidence_token(&review.review_id)?;
    validate_evidence_token(&review.confirmation_sha256)?;
    review.scope.validate()?;
    review.artifact.validate()?;
    if review.scope.task_id != facts.scope.task_id || review.criterion_id != facts.criterion_id {
        return Err(unavailable());
    }
    let reviewed = super::super::queries::require_event(db, &review.evidence_event_id)?;
    let TaskEvidenceEvent::Recorded { receipt } = reviewed else {
        return Err(unavailable());
    };
    if !review.matches(&receipt) {
        return Err(unavailable());
    }
    Ok(review.evidence_event_id == facts.receipt_event_id)
}

pub(super) fn protection(
    db: &Connection,
    original: &OriginalArtifact,
    cutoff: DateTime<FixedOffset>,
) -> Result<Option<TaskEvidenceProtectionReason>> {
    use TaskEvidenceProtectionReason as P;
    let facts = &original.facts;
    if !original.acknowledged {
        return Ok(Some(P::Unacknowledged));
    }
    let task = super::super::current_task(db, &facts.scope.task_id)?;
    if !matches!(task.status, TaskStatus::Done | TaskStatus::Cancelled) {
        return Ok(Some(P::TaskNotTerminal));
    }
    if parse_time(&task.updated_at)? > cutoff || parse_time(&original.recorded_at)? > cutoff {
        return Ok(Some(P::RetentionPending));
    }
    let live: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM runtime_slot_leases WHERE json_extract(content,'$.task_id')=?1)
         OR EXISTS(SELECT 1 FROM runtime_distributor_queue WHERE json_extract(content,'$.task_id')=?1)",
        [&facts.scope.task_id], |row| row.get(0),
    )?;
    if live {
        return Ok(Some(P::ActiveLeaseOrQueue));
    }
    let pending: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_evidence_attempts WHERE task_id=?1 AND receipt_json IS NULL)
         OR EXISTS(SELECT 1 FROM task_verification_runs WHERE task_id=?1 AND phase!='finished')",
        [&facts.scope.task_id], |row| row.get(0),
    )?;
    if pending {
        return Ok(Some(P::IncompleteReservation));
    }
    let scope = super::super::read_scope(db, &facts.scope.task_id)?;
    match &scope {
        Some(scope)
            if scope.acceptance_revision == task.acceptance_revision
                && scope.criteria_sha256 == criteria_sha256(&task.acceptance)? => {}
        None if task.acceptance.is_empty() => {}
        _ => return Err(unavailable()),
    }
    let (current, fallback) = selected_attempts(
        db,
        facts,
        scope.as_ref().map(|scope| scope.scope_id.as_str()),
    )?;
    if current.as_deref() == Some(facts.key.attempt_id.as_str()) {
        return Ok(Some(P::CurrentEvidence));
    }
    if fallback.as_deref() == Some(facts.key.attempt_id.as_str()) {
        return Ok(Some(P::HistoricalFallback));
    }
    if latest_review_protects(db, facts)? {
        return Ok(Some(P::LatestHumanReview));
    }
    Ok(None)
}
