use super::*;
use std::collections::BTreeMap;

fn revisions(db: &Connection) -> Result<(i64, u64)> {
    let planning = read_metadata_i64_connection(db, "planning_revision")?.unwrap_or(0);
    let evidence: u64 = db.query_row(
        "SELECT revision FROM task_evidence_state WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    if planning < 0 || evidence > MAX_TASK_EVIDENCE_REVISION {
        return Err(unavailable());
    }
    Ok((planning, evidence))
}

pub(super) fn preview(
    workspace: &str,
    query: &TaskEvidenceMaintenanceQuery,
    planned_at: &str,
) -> Result<TaskEvidenceMaintenancePreview> {
    query.validate()?;
    parse_time(planned_at)?;
    let (location, binding, store) = open_read(workspace)?;
    let policy = TaskEvidenceRetentionPolicy::current();
    let cutoff_at = policy.cutoff_at(planned_at)?;
    let cutoff = effective_cutoff(&cutoff_at)?;
    let tx = store.connection.unchecked_transaction()?;
    validate_source_schema(&tx)?;
    validate_binding_in_store(&tx, &binding)?;
    let (planning_revision, evidence_revision) = revisions(&tx)?;
    let after = if let Some(cursor) = &query.cursor {
        if cursor.binding_sha256 != binding.sha256()?
            || cursor.planning_revision != planning_revision
            || cursor.evidence_revision != evidence_revision
            || cursor.planned_at != planned_at
        {
            return Err(unavailable());
        }
        cursor.after_evidence_revision
    } else {
        0
    };
    let mut events = {
        let mut statement = tx.prepare(
            "SELECT event_id,evidence_revision FROM task_evidence_events
             WHERE evidence_revision>?1 ORDER BY evidence_revision,event_id LIMIT ?2",
        )?;
        statement
            .query_map(params![after as i64, query.limit as i64 + 1], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let truncated = events.len() > query.limit;
    events.truncate(query.limit);
    let scanned_events = events.len();
    let mut protected = BTreeMap::<TaskEvidenceProtectionReason, u32>::new();
    let mut candidates = Vec::new();
    for (id, _) in &events {
        let selected = (|| -> Result<std::result::Result<TaskEvidenceRetirementPreviewCandidate, TaskEvidenceProtectionReason>> {
            let Some(original) = facts::for_event(&tx, id)? else {
                return Ok(Err(TaskEvidenceProtectionReason::NoArtifact));
            };
            let existing = schema::read_by_key(&tx, &original.facts.key)?;
            if let Some(row) = &existing {
                if row.intent.binding != binding || row.intent.facts != original.facts {
                    return Err(unavailable());
                }
                if row.terminal.is_some() {
                    return Ok(Err(TaskEvidenceProtectionReason::AlreadyRetired));
                }
            }
            if let Some(reason) = facts::protection(&tx, &original, cutoff)? {
                return Ok(Err(reason));
            }
            Ok(Ok(match existing {
                Some(row) => TaskEvidenceRetirementPreviewCandidate::ResumeIntent {
                    intent: Box::new(row.intent),
                },
                None => TaskEvidenceRetirementPreviewCandidate::NewIntent {
                    facts: Box::new(original.facts),
                },
            }))
        })();
        match selected {
            Ok(Ok(candidate)) => candidates.push(candidate),
            Ok(Err(reason)) => *protected.entry(reason).or_default() += 1,
            Err(_) => {
                *protected
                    .entry(TaskEvidenceProtectionReason::InvalidOrUnavailable)
                    .or_default() += 1
            }
        }
    }
    let next_cursor = if truncated {
        Some(TaskEvidenceMaintenanceCursor {
            binding_sha256: binding.sha256()?,
            planning_revision,
            evidence_revision,
            planned_at: planned_at.to_owned(),
            after_evidence_revision: events.last().ok_or_else(unavailable)?.1,
        })
    } else {
        None
    };
    store.verify(&location)?;
    recheck_binding(&binding)?;
    tx.commit()?;
    Ok(TaskEvidenceMaintenancePreview {
        binding,
        policy,
        planned_at: planned_at.to_owned(),
        cutoff_at,
        planning_revision,
        evidence_revision,
        candidates,
        scanned_events,
        protected_counts: protected
            .into_iter()
            .map(|(reason, records)| TaskEvidenceProtectionCount { reason, records })
            .collect(),
        truncated,
        next_cursor,
    })
}

pub(super) fn load_intent(
    workspace: &str,
    retirement_id: &str,
) -> Result<Option<TaskEvidenceRetirementIntent>> {
    validate_evidence_token(retirement_id)?;
    let (location, binding, store) = open_read(workspace)?;
    let tx = store.connection.unchecked_transaction()?;
    validate_source_schema(&tx)?;
    let value = schema::read_by_id(&tx, retirement_id)?;
    if let Some(row) = &value {
        if row.intent.binding != binding {
            return Err(unavailable());
        }
        facts::require_exact(&tx, &row.intent.facts)?;
    }
    store.verify(&location)?;
    recheck_binding(&binding)?;
    tx.commit()?;
    Ok(value.map(|row| row.intent))
}

pub(super) fn classify_replay(
    db: &Connection,
    binding: &TaskEvidenceMaintenanceBinding,
    candidate: &TaskEvidenceRetirementCandidate,
) -> Result<Option<TaskEvidenceRetirementResult>> {
    facts::require_exact(db, &candidate.facts)?;
    let row = schema::read_by_key(db, &candidate.facts.key)?;
    let Some(row) = row else {
        return if matches!(candidate.action, TaskEvidenceRetirementAction::NewIntent) {
            Ok(None)
        } else {
            Err(unavailable())
        };
    };
    if row.intent.binding != *binding
        || row.intent.facts != candidate.facts
        || row.intent.observation != candidate.observation
        || (matches!(
            candidate.action,
            TaskEvidenceRetirementAction::ResumeIntent { .. }
        ) && !row.intent.matches_candidate(candidate))
    {
        return Err(unavailable());
    }
    if let Some(result) = schema::terminal_result(&row) {
        return Ok(Some(result));
    }
    if matches!(candidate.action, TaskEvidenceRetirementAction::NewIntent) {
        return Ok(Some(TaskEvidenceRetirementResult::pending_unknown(
            candidate,
            Some(row.intent.retirement_id),
            TaskEvidenceRetirementReason::IntentMismatch,
        )));
    }
    Ok(None)
}

pub(super) fn replay(
    approved: &ApprovedTaskEvidenceMaintenancePlan,
    candidate_index: usize,
) -> Result<Option<TaskEvidenceRetirementResult>> {
    let plan = approved.plan();
    plan.validate()?;
    let candidate = approved.candidate(candidate_index)?;
    let (location, binding, store) = open_read(&plan.binding.canonical_workspace)?;
    if binding != plan.binding {
        return Err(unavailable());
    }
    let tx = store.connection.unchecked_transaction()?;
    validate_source_schema(&tx)?;
    validate_binding_in_store(&tx, &binding)?;
    let result = classify_replay(&tx, &binding, candidate)?;
    store.verify(&location)?;
    recheck_binding(&binding)?;
    tx.commit()?;
    Ok(result)
}

pub(super) fn history(
    workspace: &str,
    query: &TaskEvidenceRetirementHistoryQuery,
) -> Result<TaskEvidenceRetirementHistoryPage> {
    query.validate()?;
    let (location, binding, store) = open_read(workspace)?;
    let tx = store.connection.unchecked_transaction()?;
    if !schema::validate(&tx)? {
        tx.commit()?;
        return Ok(TaskEvidenceRetirementHistoryPage {
            binding,
            entries: Vec::new(),
            truncated: false,
            next_sequence: None,
        });
    }
    let mut rows = {
        let mut statement = tx.prepare(
            "SELECT sequence,retirement_id,observed_at,event,reason,refunded_bytes
             FROM task_evidence_artifact_retirement_history WHERE sequence>?1
             ORDER BY sequence LIMIT ?2",
        )?;
        statement
            .query_map(
                params![
                    query.after_sequence.unwrap_or(0) as i64,
                    query.limit as i64 + 1
                ],
                |row| {
                    Ok((
                        row.get::<_, u64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, u64>(5)?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let truncated = rows.len() > query.limit;
    rows.truncate(query.limit);
    let mut entries = Vec::new();
    for (sequence, id, at, event, reason, refunded_bytes) in rows {
        let stored = schema::read_by_id(&tx, &id)?.ok_or_else(unavailable)?;
        if stored.intent.binding != binding || sequence == 0 {
            return Err(unavailable());
        }
        parse_time(&at)?;
        let event: TaskEvidenceRetirementHistoryEvent =
            serde_json::from_value(serde_json::Value::String(event))?;
        let reason = reason
            .map(|reason| serde_json::from_value(serde_json::Value::String(reason)))
            .transpose()?;
        if (event == TaskEvidenceRetirementHistoryEvent::RefundCommitted
            && (refunded_bytes != stored.intent.facts.key.artifact.size_bytes
                || stored.terminal.is_none()))
            || (event != TaskEvidenceRetirementHistoryEvent::RefundCommitted && refunded_bytes != 0)
        {
            return Err(unavailable());
        }
        entries.push(TaskEvidenceRetirementHistoryEntry {
            sequence,
            retirement_id: id,
            receipt_event_id: stored.intent.facts.receipt_event_id,
            key: stored.intent.facts.key,
            at,
            event,
            reason,
            refunded_bytes,
        });
    }
    let next_sequence = truncated
        .then(|| entries.last().map(|entry| entry.sequence))
        .flatten();
    store.verify(&location)?;
    recheck_binding(&binding)?;
    tx.commit()?;
    Ok(TaskEvidenceRetirementHistoryPage {
        binding,
        entries,
        truncated,
        next_sequence,
    })
}
