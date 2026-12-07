use super::*;

enum PreparedOperation {
    Remove(Box<dyn PreparedArtifactRemoval>),
    Recover(Box<dyn PreparedArtifactRecovery>),
}

fn pending(
    candidate: &TaskEvidenceRetirementCandidate,
    intent: &TaskEvidenceRetirementIntent,
    reason: TaskEvidenceRetirementReason,
) -> TaskEvidenceRetirementResult {
    TaskEvidenceRetirementResult::pending_unknown(
        candidate,
        Some(intent.retirement_id.clone()),
        reason,
    )
}

fn context(
    db: &Connection,
    plan: &TaskEvidenceMaintenancePlan,
    anchor: &authority::read_only::ReadOnlyStore,
    location: &PlanningAuthorityLocation,
) -> Result<()> {
    plan.validate()?;
    recheck_binding(&plan.binding)?;
    anchor.verify(location)?;
    validate_binding_in_store(db, &plan.binding)?;
    validate_source_schema(db)?;
    let planning = read_metadata_i64_connection(db, "planning_revision")?.unwrap_or(0);
    let evidence: u64 = db.query_row(
        "SELECT revision FROM task_evidence_state WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    if planning != plan.planning_revision || evidence != plan.evidence_revision {
        return Err(unavailable());
    }
    Ok(())
}

fn eligible(
    db: &Connection,
    plan: &TaskEvidenceMaintenancePlan,
    candidate: &TaskEvidenceRetirementCandidate,
) -> Result<bool> {
    let original = facts::require_exact(db, &candidate.facts)?;
    Ok(facts::protection(db, &original, effective_cutoff(&plan.cutoff_at)?)?.is_none())
}

fn validate_requested_intent(
    plan: &TaskEvidenceMaintenancePlan,
    candidate: &TaskEvidenceRetirementCandidate,
    intent: &TaskEvidenceRetirementIntent,
) -> Result<()> {
    intent.validate()?;
    if intent.binding != plan.binding || !intent.matches_candidate(candidate) {
        return Err(unavailable());
    }
    // The old intent's approved_plan_sha256 remains immutable. A new confirmation legitimately
    // has a different plan hash, timestamp and action=ResumeIntent.
    Ok(())
}

pub(super) fn retire(
    approved: &ApprovedTaskEvidenceMaintenancePlan,
    candidate_index: usize,
    resume: Option<&TaskEvidenceRetirementIntent>,
    prepared: Box<dyn PreparedArtifactRemoval>,
    at: &str,
) -> Result<TaskEvidenceRetirementResult> {
    let plan = approved.plan();
    plan.validate()?;
    parse_time(at)?;
    let candidate = approved.candidate(candidate_index)?;
    match (&candidate.action, resume) {
        (TaskEvidenceRetirementAction::NewIntent, None) => {}
        (TaskEvidenceRetirementAction::ResumeIntent { .. }, Some(intent)) => {
            validate_requested_intent(plan, candidate, intent)?;
        }
        _ => return Err(unavailable()),
    }
    if prepared.observation() != &candidate.observation {
        return Ok(TaskEvidenceRetirementResult::unavailable_before_native(
            candidate,
            TaskEvidenceRetirementReason::NativeIdentityChanged,
        ));
    }
    if let Some(replayed) = read::replay(approved, candidate_index)? {
        return Ok(replayed);
    }
    let writer = ExistingWriter::open(&plan.binding)?;
    writer.verify(&plan.binding)?;
    let ExistingWriter {
        mut connection,
        anchor,
        location,
    } = writer;

    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    context(&tx, plan, &anchor, &location)?;
    schema::ensure(&tx)?;
    if let Some(replayed) = read::classify_replay(&tx, &plan.binding, candidate)? {
        return Ok(replayed);
    }
    if !eligible(&tx, plan, candidate)? {
        return Ok(TaskEvidenceRetirementResult::unavailable_before_native(
            candidate,
            TaskEvidenceRetirementReason::Protected,
        ));
    }
    if prepared.revalidate().is_err() {
        return Ok(TaskEvidenceRetirementResult::unavailable_before_native(
            candidate,
            TaskEvidenceRetirementReason::NativeIdentityChanged,
        ));
    }
    let intent = match resume {
        Some(expected) => {
            let stored =
                schema::read_by_id(&tx, &expected.retirement_id)?.ok_or_else(unavailable)?;
            if stored.intent != *expected {
                return Err(unavailable());
            }
            stored.intent
        }
        None => {
            let intent = TaskEvidenceRetirementIntent {
                schema: TASK_EVIDENCE_MAINTENANCE_SCHEMA,
                retirement_id: super::super::random_token()?,
                binding: plan.binding.clone(),
                policy_sha256: plan.policy.policy_sha256.clone(),
                approved_plan_sha256: plan.plan_sha256.clone(),
                facts: candidate.facts.clone(),
                observation: candidate.observation.clone(),
                intent_at: at.to_owned(),
                intent_sha256: String::new(),
            }
            .seal()?;
            schema::insert_intent(&tx, &intent)?;
            intent
        }
    };
    // This commit waits for pre-existing SHARED availability callbacks. remove has not run.
    if tx.commit().is_err() {
        return Ok(pending(
            candidate,
            &intent,
            TaskEvidenceRetirementReason::CommitUnknown,
        ));
    }
    Ok(finish(
        &mut connection,
        RetirementFlow {
            anchor: &anchor,
            location: &location,
            plan,
            candidate,
            intent: &intent,
            at,
        },
        PreparedOperation::Remove(prepared),
    ))
}

pub(super) fn recover(
    approved: &ApprovedTaskEvidenceMaintenancePlan,
    candidate_index: usize,
    intent: &TaskEvidenceRetirementIntent,
    prepared: Box<dyn PreparedArtifactRecovery>,
    at: &str,
) -> Result<TaskEvidenceRetirementResult> {
    let plan = approved.plan();
    plan.validate()?;
    parse_time(at)?;
    let candidate = approved.candidate(candidate_index)?;
    validate_requested_intent(plan, candidate, intent)?;
    if prepared.original() != &intent.observation {
        return Ok(pending(
            candidate,
            intent,
            TaskEvidenceRetirementReason::NativeIdentityChanged,
        ));
    }
    if let Some(replayed) = read::replay(approved, candidate_index)? {
        return Ok(replayed);
    }
    // There is no new intent and no schema installation in recovery.
    let writer = match ExistingWriter::open(&plan.binding) {
        Ok(writer) => writer,
        Err(_) => {
            return Ok(pending(
                candidate,
                intent,
                TaskEvidenceRetirementReason::StoreUnavailable,
            ));
        }
    };
    let ExistingWriter {
        mut connection,
        anchor,
        location,
    } = writer;
    Ok(finish(
        &mut connection,
        RetirementFlow {
            anchor: &anchor,
            location: &location,
            plan,
            candidate,
            intent,
            at,
        },
        PreparedOperation::Recover(prepared),
    ))
}

struct RetirementFlow<'a> {
    anchor: &'a authority::read_only::ReadOnlyStore,
    location: &'a PlanningAuthorityLocation,
    plan: &'a TaskEvidenceMaintenancePlan,
    candidate: &'a TaskEvidenceRetirementCandidate,
    intent: &'a TaskEvidenceRetirementIntent,
    at: &'a str,
}

fn finish(
    connection: &mut Connection,
    flow: RetirementFlow<'_>,
    operation: PreparedOperation,
) -> TaskEvidenceRetirementResult {
    let RetirementFlow {
        anchor,
        location,
        plan,
        candidate,
        intent,
        at,
    } = flow;
    let mut error_reason = TaskEvidenceRetirementReason::StoreUnavailable;
    let result = (|| -> Result<TaskEvidenceRetirementResult> {
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        context(&tx, plan, anchor, location)?;
        let stored = schema::read_by_id(&tx, &intent.retirement_id)?.ok_or_else(unavailable)?;
        if stored.intent != *intent {
            return Err(unavailable());
        }
        if let Some(replayed) = schema::terminal_result(&stored) {
            return Ok(replayed);
        }
        if !eligible(&tx, plan, candidate)? {
            let mut result = pending(candidate, intent, TaskEvidenceRetirementReason::Protected);
            result.history_sequence = Some(schema::append_history(
                &tx,
                intent,
                at,
                TaskEvidenceRetirementHistoryEvent::RevalidationRejected,
                result.reason,
                0,
            )?);
            error_reason = TaskEvidenceRetirementReason::CommitUnknown;
            tx.commit()?;
            return Ok(result);
        }
        error_reason = TaskEvidenceRetirementReason::NativeRemovalUnknown;
        let observed = match operation {
            PreparedOperation::Remove(prepared) => {
                if prepared.observation() != &intent.observation || prepared.revalidate().is_err() {
                    None
                } else {
                    match prepared.remove() {
                        Ok(ArtifactRemovalObservation::ObservedRemoval) => {
                            Some(TaskEvidenceRetirementObservation::ObservedRemoval)
                        }
                        Ok(ArtifactRemovalObservation::Unknown(_)) | Err(_) => None,
                    }
                }
            }
            PreparedOperation::Recover(prepared) => {
                error_reason = TaskEvidenceRetirementReason::RecoveryUnavailable;
                if prepared.original() != &intent.observation
                    || intent.observation.native.parent_recovery_key.is_none()
                {
                    None
                } else {
                    match prepared.observe_absence() {
                        Ok(ArtifactRecoveryObservation::ObservedAbsence) => {
                            Some(TaskEvidenceRetirementObservation::ObservedAbsence)
                        }
                        Ok(ArtifactRecoveryObservation::Present) => {
                            error_reason = TaskEvidenceRetirementReason::ArtifactPresent;
                            None
                        }
                        Ok(ArtifactRecoveryObservation::Unknown(_)) | Err(_) => None,
                    }
                }
            }
        };
        if let Some(observation) = observed {
            // A native deletion cannot be rolled back. Any later error leaves the durable intent
            // pending and must not turn into Rejected or a claimed zero-delete result.
            error_reason = TaskEvidenceRetirementReason::BindingChanged;
            recheck_binding(&plan.binding)?;
            anchor.verify(location)?;
            error_reason = TaskEvidenceRetirementReason::RefundConflict;
            let result = schema::refund(&tx, intent, at, observation)?;
            error_reason = TaskEvidenceRetirementReason::CommitUnknown;
            tx.commit()?;
            Ok(result)
        } else {
            let mut result = pending(candidate, intent, error_reason);
            let event = if matches!(
                error_reason,
                TaskEvidenceRetirementReason::RecoveryUnavailable
                    | TaskEvidenceRetirementReason::ArtifactPresent
            ) {
                TaskEvidenceRetirementHistoryEvent::RecoveryUnknown
            } else {
                TaskEvidenceRetirementHistoryEvent::RemovalUnknown
            };
            result.history_sequence = Some(schema::append_history(
                &tx,
                intent,
                at,
                event,
                result.reason,
                0,
            )?);
            error_reason = TaskEvidenceRetirementReason::CommitUnknown;
            tx.commit()?;
            Ok(result)
        }
    })();
    result.unwrap_or_else(|_| pending(candidate, intent, error_reason))
}
