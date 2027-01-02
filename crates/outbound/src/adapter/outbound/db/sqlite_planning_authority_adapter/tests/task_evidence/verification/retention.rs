use super::*;

#[test]
fn pressure_reuses_one_expired_pending_interruption_charge_without_altering_its_receipt() {
    let f = HostFixture::new("unused-verification-charge");
    let claim = f.claim("interrupted-before-bind");
    let original = f
        .base
        .adapter
        .recover_incomplete_host_verifications(
            &f.base.workspace,
            &"9".repeat(64),
            "2001-01-01T00:00:00Z",
        )
        .unwrap()
        .remove(0);
    f.base
        .adapter
        .acknowledge_event(&f.base.workspace, &original.event_id)
        .unwrap();
    let mut retired = f.base.snapshot().tasks[0].task.clone();
    let mut active = retired.clone();
    active.id = "new-task".into();
    retired.status = TaskStatus::Done;
    retired.updated_at = "2001-01-01T00:00:00Z".into();
    f.base.save(vec![retired.clone(), active.clone()]);
    let db = authority_connection(&f.base.workspace);
    db.execute(
        "UPDATE task_evidence_state SET reserved_bytes=?1",
        [MAX_TASK_EVIDENCE_TOTAL_BYTES],
    )
    .unwrap();
    let old_lease = f.base.lease.clone();
    let mut new_lease = old_lease.clone();
    new_lease.task_id = active.id.clone();
    new_lease.slot_id = "slot-new".into();
    new_lease.lease_generation = Some("7".repeat(64));
    f.base
        .adapter
        .upsert_runtime_slot_lease(&f.base.workspace, &new_lease)
        .unwrap();
    let current = f
        .base
        .snapshot()
        .tasks
        .into_iter()
        .find(|task| task.task.id == active.id)
        .unwrap();
    let request = TaskEvidencePrepareCommit {
        request_id: "new-report".into(),
        scope: current.scope,
        criterion_id: "criterion one".into(),
        lease: new_lease,
        prepared_tree: manifest().source,
        at: NOW.into(),
    };
    assert_eq!(
        reason(
            f.base
                .adapter
                .prepare_attempt(&f.base.workspace, &request)
                .unwrap_err()
        ),
        TaskEvidenceError::Limit
    );
    db.execute(
        "DELETE FROM runtime_slot_leases WHERE slot_id=?1",
        [&old_lease.slot_id],
    )
    .unwrap();
    assert!(
        f.base
            .adapter
            .prepare_attempt(&f.base.workspace, &request)
            .unwrap()
            .changed
    );
    assert_eq!(
        f.base
            .adapter
            .load_host_verification(&f.base.workspace, &claim.stored.attempt.attempt_id)
            .unwrap()
            .unwrap()
            .receipt,
        Some(original.clone())
    );
    let count: u64 = db.query_row(
        "SELECT COUNT(*) FROM task_evidence_retired_charges WHERE receipt_event_id=?1 AND reserved_bytes=?2",
        rusqlite::params![original.event_id, MAX_TASK_EVIDENCE_ARTIFACT_BYTES], |r| r.get(0),
    ).unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        reason(
            f.base
                .adapter
                .prepare_attempt(
                    &f.base.workspace,
                    &TaskEvidencePrepareCommit {
                        request_id: "cannot-reuse-again".into(),
                        ..request
                    }
                )
                .unwrap_err()
        ),
        TaskEvidenceError::Limit
    );
}

#[test]
fn entry_pressure_reuses_acknowledged_records_and_waivers_without_releasing_sealed_bytes() {
    const OLD: &str = "2001-01-01T00:00:00Z";
    let f = Fixture::new("retained-task-receipts");
    let attempt = f.prepare("reported");
    let record = TaskEvidenceRecordCommit {
        at: OLD.into(),
        ..f.record_commit(&attempt)
    };
    let original = f
        .adapter
        .record_evidence(&f.workspace, &record)
        .unwrap()
        .value;
    let waiver = TaskCriterionWaiverCommit {
        request_id: "old-waiver".into(),
        scope: attempt.scope.clone(),
        criterion_id: "criterion two".into(),
        reason: "Accepted exception".into(),
        confirmation_ref: "native-confirmation".into(),
        at: OLD.into(),
    };
    let waived = f
        .adapter
        .waive_criterion(&f.workspace, &waiver)
        .unwrap()
        .value;
    let mut retired = f.snapshot().tasks[0].task.clone();
    let mut active = retired.clone();
    active.id = "active".into();
    retired.status = TaskStatus::Cancelled;
    retired.updated_at = OLD.into();
    f.save(vec![retired.clone(), active.clone()]);
    let db = authority_connection(&f.workspace);
    db.execute(
        "DELETE FROM runtime_slot_leases WHERE slot_id=?1",
        [&f.lease.slot_id],
    )
    .unwrap();
    let current = f
        .snapshot()
        .tasks
        .into_iter()
        .find(|row| row.task.id == active.id)
        .unwrap();
    let mut lease = f.lease.clone();
    lease.task_id = active.id;
    f.adapter
        .upsert_runtime_slot_lease(&f.workspace, &lease)
        .unwrap();
    let mut new_report = TaskEvidencePrepareCommit {
        request_id: "new-one".into(),
        scope: current.scope,
        criterion_id: "criterion one".into(),
        lease,
        prepared_tree: attempt.prepared_tree.clone(),
        at: NOW.into(),
    };
    let prepare =
        |request: &TaskEvidencePrepareCommit| f.adapter.prepare_attempt(&f.workspace, request);
    db.execute(
        "UPDATE task_evidence_state SET entry_count=?1",
        [MAX_TASK_EVIDENCE_RECEIPTS],
    )
    .unwrap();
    assert_eq!(
        reason(prepare(&new_report).unwrap_err()),
        TaskEvidenceError::Limit
    );
    for id in [&original.event_id, &waived.event_id] {
        f.adapter.acknowledge_event(&f.workspace, id).unwrap();
    }
    let bytes = f.counters().2;
    db.execute(
        "UPDATE task_evidence_state SET reserved_bytes=?1",
        [MAX_TASK_EVIDENCE_TOTAL_BYTES - bytes],
    )
    .unwrap();
    assert_eq!(
        reason(prepare(&new_report).unwrap_err()),
        TaskEvidenceError::Limit
    );
    db.execute("UPDATE task_evidence_state SET reserved_bytes=0", [])
        .unwrap();
    assert!(prepare(&new_report).unwrap().changed);
    new_report.request_id = "new-two".into();
    assert!(prepare(&new_report).unwrap().changed);
    new_report.request_id = "new-three".into();
    assert_eq!(
        reason(prepare(&new_report).unwrap_err()),
        TaskEvidenceError::Limit
    );
    assert_eq!(f.counters().2, bytes);
    assert_eq!(
        f.adapter
            .record_evidence(&f.workspace, &record)
            .unwrap()
            .value,
        original
    );
    assert_eq!(
        f.adapter
            .waive_criterion(&f.workspace, &waiver)
            .unwrap()
            .value,
        waived
    );
    let count: u64 = db
        .query_row(
            "SELECT count(*) FROM task_evidence_retired_charges
        WHERE receipt_event_id IN (?1,?2) AND reserved_bytes=0",
            [&original.event_id, &waived.event_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
}
