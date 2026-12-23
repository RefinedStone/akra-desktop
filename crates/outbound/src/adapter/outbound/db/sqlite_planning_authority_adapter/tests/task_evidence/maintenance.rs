use super::*;
use crate::application::port::outbound::task_evidence_artifact_availability_port::TaskEvidenceArtifactAvailabilityPort;
use crate::application::port::outbound::task_evidence_artifact_removal_port::{
    PreparedArtifactRecovery, PreparedArtifactRemoval,
};
use crate::application::port::outbound::task_evidence_maintenance_repository_port::TaskEvidenceMaintenanceRepositoryPort;
use crate::application::port::task_evidence_maintenance_contract::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

const OLD: &str = "2001-01-01T00:00:00Z";

fn git_fixture(label: &str) -> Fixture {
    let workspace = temp_workspace(label);
    let output = crate::test_utils::git_command()
        .args(["-C", &workspace, "init", "-b", "dev"])
        .output()
        .unwrap();
    assert!(output.status.success(), "owned Git fixture must initialize");
    Fixture::with_workspace(workspace, |_| {})
}

fn old_records(f: &Fixture, count: usize, bytes: u64) -> Vec<TaskEvidenceReceipt> {
    let mut receipts = Vec::new();
    for index in 0..count {
        let attempt = f.prepare(&format!("old-{index}"));
        let mut commit = f.record_commit(&attempt);
        commit.at = OLD.into();
        commit.artifact.size_bytes = bytes;
        let receipt = f
            .adapter
            .record_evidence(&f.workspace, &commit)
            .unwrap()
            .value;
        f.adapter
            .acknowledge_event(&f.workspace, &receipt.event_id)
            .unwrap();
        receipts.push(receipt);
    }
    let mut task = f.snapshot().tasks[0].task.clone();
    task.status = TaskStatus::Done;
    task.updated_at = OLD.into();
    f.save(vec![task]);
    authority_connection(&f.workspace)
        .execute(
            "DELETE FROM runtime_slot_leases WHERE slot_id=?1",
            [&f.lease.slot_id],
        )
        .unwrap();
    receipts
}

fn observation(key: TaskEvidenceArtifactKey) -> TaskEvidenceArtifactObservation {
    TaskEvidenceArtifactObservation {
        native: TaskEvidenceNativeStamp {
            platform: if cfg!(windows) {
                TaskEvidenceNativePlatform::Windows
            } else {
                TaskEvidenceNativePlatform::Unix
            },
            parent_key: "fixture:parent:live".into(),
            parent_recovery_key: Some("fixture:parent:generation".into()),
            file_key: format!("file:{}", key.attempt_id),
            file_change_key: "fixture:file:unchanged".into(),
        },
        key,
    }
}

fn plan_from(preview: TaskEvidenceMaintenancePreview) -> TaskEvidenceMaintenancePlan {
    let candidates: Vec<_> = preview
        .candidates
        .iter()
        .map(|candidate| match candidate {
            TaskEvidenceRetirementPreviewCandidate::NewIntent { facts } => {
                TaskEvidenceRetirementCandidate {
                    facts: facts.as_ref().clone(),
                    observation: observation(facts.key.clone()),
                    action: TaskEvidenceRetirementAction::NewIntent,
                }
            }
            TaskEvidenceRetirementPreviewCandidate::ResumeIntent { intent } => {
                intent.resume_candidate().unwrap()
            }
        })
        .collect();
    TaskEvidenceMaintenancePlan {
        schema: TASK_EVIDENCE_MAINTENANCE_SCHEMA,
        binding: preview.binding,
        policy: preview.policy,
        planned_at: preview.planned_at,
        cutoff_at: preview.cutoff_at,
        planning_revision: preview.planning_revision,
        evidence_revision: preview.evidence_revision,
        candidate_bytes: candidates
            .iter()
            .map(|c| c.facts.key.artifact.size_bytes)
            .sum(),
        candidates,
        scanned_events: preview.scanned_events,
        protected_counts: preview.protected_counts,
        truncated: preview.truncated,
        next_cursor: preview.next_cursor,
        plan_sha256: String::new(),
    }
    .seal()
    .unwrap()
}

fn plan(f: &Fixture) -> TaskEvidenceMaintenancePlan {
    plan_from(
        f.adapter
            .preview_candidates(
                &f.workspace,
                &TaskEvidenceMaintenanceQuery::default(),
                &chrono::Utc::now().to_rfc3339(),
            )
            .unwrap(),
    )
}

fn approve(plan: TaskEvidenceMaintenancePlan) -> ApprovedTaskEvidenceMaintenancePlan {
    ApprovedTaskEvidenceMaintenancePlan::confirm(plan, &mut |_| Ok(true))
        .unwrap()
        .unwrap()
}

struct Prepared {
    observed: TaskEvidenceArtifactObservation,
    calls: Arc<AtomicUsize>,
    outcome: ArtifactRemovalObservation,
    first_validation: Mutex<Option<mpsc::Sender<()>>>,
}

impl Prepared {
    fn new(candidate: &TaskEvidenceRetirementCandidate, calls: Arc<AtomicUsize>) -> Self {
        Self {
            observed: candidate.observation.clone(),
            calls,
            outcome: ArtifactRemovalObservation::ObservedRemoval,
            first_validation: Mutex::new(None),
        }
    }
}

impl PreparedArtifactRemoval for Prepared {
    fn observation(&self) -> &TaskEvidenceArtifactObservation {
        &self.observed
    }

    fn revalidate(&self) -> anyhow::Result<()> {
        if let Some(sender) = self.first_validation.lock().unwrap().take() {
            sender.send(()).unwrap();
        }
        Ok(())
    }

    fn remove(self: Box<Self>) -> anyhow::Result<ArtifactRemovalObservation> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.outcome)
    }
}

struct Recovery {
    original: TaskEvidenceArtifactObservation,
    calls: Arc<AtomicUsize>,
}

impl PreparedArtifactRecovery for Recovery {
    fn original(&self) -> &TaskEvidenceArtifactObservation {
        &self.original
    }

    fn observe_absence(self: Box<Self>) -> anyhow::Result<ArtifactRecoveryObservation> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ArtifactRecoveryObservation::ObservedAbsence)
    }
}

fn retire(
    f: &Fixture,
    approved: &ApprovedTaskEvidenceMaintenancePlan,
) -> TaskEvidenceRetirementResult {
    f.adapter
        .retire_prepared(
            approved,
            0,
            None,
            Box::new(Prepared::new(
                &approved.plan().candidates[0],
                Arc::new(AtomicUsize::new(0)),
            )),
            &chrono::Utc::now().to_rfc3339(),
        )
        .unwrap()
}

fn originals(f: &Fixture) -> Vec<(String, String)> {
    let db = authority_connection(&f.workspace);
    let mut statement = db
        .prepare(
            "SELECT event_id,payload_json FROM task_evidence_events ORDER BY evidence_revision",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

#[test]
fn artifact_retirement_refunds_only_bytes_once_and_keeps_receipts_outbox_and_ordinals() {
    let f = git_fixture("artifact-retire-once");
    let receipts = old_records(&f, 3, 16);
    let before = f.counters();
    let original = originals(&f);
    let approved = approve(plan(&f));
    assert_eq!(approved.plan().candidates.len(), 2);
    let result = retire(&f, &approved);
    assert_eq!(result.state, TaskEvidenceRetirementState::Retired);
    assert_eq!(result.refunded_bytes, 16);
    assert_eq!(f.counters(), (before.0, before.1, before.2 - 16, before.3));
    assert_eq!(originals(&f), original);
    for receipt in receipts {
        assert_eq!(
            f.adapter
                .load_attempt(&f.workspace, &receipt.evidence.attempt.attempt_id)
                .unwrap()
                .unwrap()
                .receipt,
            Some(receipt),
        );
    }
    let replayed = f.adapter.replay_result(&approved, 0).unwrap().unwrap();
    assert_eq!(replayed.state, TaskEvidenceRetirementState::AlreadyRetired);
    assert_eq!(replayed.refunded_bytes, 0);
    assert_eq!(f.counters().2, before.2 - 16);
    let history = f
        .adapter
        .history(&f.workspace, &TaskEvidenceRetirementHistoryQuery::default())
        .unwrap();
    assert_eq!(
        history
            .entries
            .iter()
            .filter(|e| e.event == TaskEvidenceRetirementHistoryEvent::RefundCommitted)
            .count(),
        1
    );
}

#[test]
fn artifact_retirement_read_only_preview_and_protected_empty_pages_do_not_create_schema() {
    let f = git_fixture("artifact-retire-readonly-pages");
    let receipts = old_records(&f, 2, 16);
    let db = authority_connection(&f.workspace);
    db.execute(
        "UPDATE task_evidence_events SET acknowledged=0 WHERE event_id=?1",
        [&receipts[0].event_id],
    )
    .unwrap();
    let count =
        || {
            db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name LIKE 'task_evidence_artifact_retire%'",
        [], |row| row.get::<_, u64>(0),
    ).unwrap()
        };
    assert_eq!(count(), 0);
    let now = chrono::Utc::now().to_rfc3339();
    let first = f
        .adapter
        .preview_candidates(
            &f.workspace,
            &TaskEvidenceMaintenanceQuery {
                cursor: None,
                limit: 1,
            },
            &now,
        )
        .unwrap();
    assert!(first.candidates.is_empty() && first.truncated);
    let cursor = first.next_cursor.clone().unwrap();
    let first_plan = plan_from(first);
    let parsed = TaskEvidenceMaintenancePlan::from_json(&first_plan.to_json().unwrap()).unwrap();
    assert_eq!(parsed.next_cursor, Some(cursor.clone()));
    let second = f
        .adapter
        .preview_candidates(
            &f.workspace,
            &TaskEvidenceMaintenanceQuery {
                cursor: Some(cursor),
                limit: 1,
            },
            &now,
        )
        .unwrap();
    assert!(second.candidates.is_empty());
    assert!(!second.truncated);
    assert!(
        f.adapter
            .history(&f.workspace, &TaskEvidenceRetirementHistoryQuery::default())
            .unwrap()
            .entries
            .is_empty()
    );
    assert_eq!(count(), 0);
}

#[test]
fn artifact_retirement_rechecks_ack_without_evidence_revision_change_and_never_removes() {
    let f = git_fixture("artifact-retire-ack-race");
    old_records(&f, 2, 16);
    let approved = approve(plan(&f));
    let revision = f.counters().0;
    authority_connection(&f.workspace)
        .execute(
            "UPDATE task_evidence_events SET acknowledged=0 WHERE event_id=?1",
            [&approved.plan().candidates[0].facts.receipt_event_id],
        )
        .unwrap();
    assert_eq!(f.counters().0, revision);
    let calls = Arc::new(AtomicUsize::new(0));
    let result = f
        .adapter
        .retire_prepared(
            &approved,
            0,
            None,
            Box::new(Prepared::new(&approved.plan().candidates[0], calls.clone())),
            &chrono::Utc::now().to_rfc3339(),
        )
        .unwrap();
    assert_eq!(result.state, TaskEvidenceRetirementState::Rejected);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.counters().2, 32);
}

#[test]
fn artifact_retirement_unknown_keeps_quarantine_and_resumes_original_intent_with_new_plan_hash() {
    let f = git_fixture("artifact-retire-resume-present");
    old_records(&f, 2, 16);
    let approved = approve(plan(&f));
    let original_plan_hash = approved.plan().plan_sha256.clone();
    let mut prepared = Prepared::new(
        &approved.plan().candidates[0],
        Arc::new(AtomicUsize::new(0)),
    );
    prepared.outcome =
        ArtifactRemovalObservation::Unknown(ArtifactRemovalUnknownReason::DeletePending);
    let first = f
        .adapter
        .retire_prepared(
            &approved,
            0,
            None,
            Box::new(prepared),
            &chrono::Utc::now().to_rfc3339(),
        )
        .unwrap();
    assert_eq!(first.state, TaskEvidenceRetirementState::PendingUnknown);
    assert_eq!(f.counters().2, 32);
    let mut reads = 0;
    assert!(
        f.adapter
            .with_available_artifact(
                &f.workspace,
                &approved.plan().candidates[0].facts.key,
                &mut || {
                    reads += 1;
                    Ok(())
                },
            )
            .is_err()
    );
    assert_eq!(reads, 0);
    let duplicate_new = f.adapter.replay_result(&approved, 0).unwrap().unwrap();
    assert_eq!(
        duplicate_new.state,
        TaskEvidenceRetirementState::PendingUnknown
    );
    assert_eq!(duplicate_new.retirement_id, first.retirement_id);
    let intent = f
        .adapter
        .load_intent(&f.workspace, first.retirement_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    let resumed = approve(plan(&f));
    assert_ne!(resumed.plan().plan_sha256, original_plan_hash);
    assert_eq!(intent.approved_plan_sha256, original_plan_hash);
    let result = f
        .adapter
        .retire_prepared(
            &resumed,
            0,
            Some(&intent),
            Box::new(Prepared::new(
                &resumed.plan().candidates[0],
                Arc::new(AtomicUsize::new(0)),
            )),
            &chrono::Utc::now().to_rfc3339(),
        )
        .unwrap();
    assert_eq!(result.state, TaskEvidenceRetirementState::Retired);
    assert_eq!(result.retirement_id, first.retirement_id);
    assert_eq!(
        f.adapter
            .load_intent(&f.workspace, first.retirement_id.as_deref().unwrap())
            .unwrap()
            .unwrap(),
        intent
    );
    assert_eq!(f.counters().2, 16);
}

#[test]
fn artifact_retirement_observed_remove_then_refund_failure_recovers_once_from_durable_intent() {
    let f = git_fixture("artifact-retire-refund-recovery");
    old_records(&f, 2, 16);
    let approved = approve(plan(&f));
    let db = authority_connection(&f.workspace);
    // Fault injection: the final conditional quota subtraction cannot succeed after native remove.
    db.execute("UPDATE task_evidence_state SET artifact_bytes=0", [])
        .unwrap();
    let result = retire(&f, &approved);
    assert_eq!(result.state, TaskEvidenceRetirementState::PendingUnknown);
    assert_eq!(
        result.reason,
        Some(TaskEvidenceRetirementReason::RefundConflict)
    );
    let intent = f
        .adapter
        .load_intent(&f.workspace, result.retirement_id.as_deref().unwrap())
        .unwrap()
        .unwrap();
    db.execute("UPDATE task_evidence_state SET artifact_bytes=32", [])
        .unwrap();
    let resumed = approve(plan(&f));
    let calls = Arc::new(AtomicUsize::new(0));
    let recovered = f
        .adapter
        .recover_prepared(
            &resumed,
            0,
            &intent,
            Box::new(Recovery {
                original: intent.observation.clone(),
                calls: calls.clone(),
            }),
            &chrono::Utc::now().to_rfc3339(),
        )
        .unwrap();
    assert_eq!(recovered.state, TaskEvidenceRetirementState::Retired);
    assert_eq!(
        recovered.observation,
        TaskEvidenceRetirementObservation::ObservedAbsence
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.counters().2, 16);
    let replay = f.adapter.replay_result(&resumed, 0).unwrap().unwrap();
    assert_eq!(replay.state, TaskEvidenceRetirementState::AlreadyRetired);
    assert_eq!(replay.refunded_bytes, 0);
}

#[test]
fn artifact_retirement_reader_holds_shared_lock_through_callback_before_intent_commit_and_remove() {
    let f = git_fixture("artifact-retire-reader-race");
    old_records(&f, 2, 16);
    let approved = approve(plan(&f));
    let candidate = approved.plan().candidates[0].clone();
    let (read_entered_tx, read_entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let workspace = f.workspace.clone();
    let key = candidate.facts.key.clone();
    let reader = std::thread::spawn(move || {
        SqlitePlanningAuthorityAdapter::new().with_available_artifact(&workspace, &key, &mut || {
            read_entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(())
        })
    });
    read_entered_rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    let (validated_tx, validated_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut prepared = Prepared::new(&candidate, calls.clone());
    prepared.first_validation = Mutex::new(Some(validated_tx));
    let writer = std::thread::spawn(move || {
        let result = SqlitePlanningAuthorityAdapter::new().retire_prepared(
            &approved,
            0,
            None,
            Box::new(prepared),
            &chrono::Utc::now().to_rfc3339(),
        );
        done_tx.send(()).unwrap();
        result
    });
    validated_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(done_rx.recv_timeout(Duration::from_millis(100)).is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    release_tx.send(()).unwrap();
    reader.join().unwrap().unwrap();
    assert_eq!(
        writer.join().unwrap().unwrap().state,
        TaskEvidenceRetirementState::Retired
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn artifact_retirement_two_connections_compete_for_one_refund_and_native_operation() {
    let f = git_fixture("artifact-retire-two-writers");
    old_records(&f, 2, 16);
    let plan = plan(&f);
    let calls = Arc::new(AtomicUsize::new(0));
    let (start1, ready1) = mpsc::channel();
    let (start2, ready2) = mpsc::channel();
    let run =
        |ready: mpsc::Receiver<()>, plan: TaskEvidenceMaintenancePlan, calls: Arc<AtomicUsize>| {
            std::thread::spawn(move || {
                ready.recv_timeout(Duration::from_secs(10)).unwrap();
                let approved = approve(plan);
                let prepared = Prepared::new(&approved.plan().candidates[0], calls);
                SqlitePlanningAuthorityAdapter::new().retire_prepared(
                    &approved,
                    0,
                    None,
                    Box::new(prepared),
                    &chrono::Utc::now().to_rfc3339(),
                )
            })
        };
    let a = run(ready1, plan.clone(), calls.clone());
    let b = run(ready2, plan, calls.clone());
    start1.send(()).unwrap();
    start2.send(()).unwrap();
    let results = [a.join().unwrap().unwrap(), b.join().unwrap().unwrap()];
    assert_eq!(results.iter().map(|r| r.refunded_bytes).sum::<u64>(), 16);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.counters().2, 16);
}

#[test]
fn artifact_retirement_restores_eight_mib_capacity_without_reusing_the_64_attempt_ordinal() {
    let f = git_fixture("artifact-retire-quota-ordinal");
    old_records(&f, 64, MAX_TASK_EVIDENCE_ARTIFACT_BYTES);
    assert_eq!(f.counters().2, MAX_TASK_EVIDENCE_TOTAL_BYTES);
    let approved = approve(plan(&f));
    assert_eq!(approved.plan().candidates.len(), 63);
    let retired = retire(&f, &approved);
    assert_eq!(retired.refunded_bytes, MAX_TASK_EVIDENCE_ARTIFACT_BYTES);
    let mut original_task = f.snapshot().tasks[0].task.clone();
    original_task.status = TaskStatus::Ready;
    original_task.updated_at = NOW.into();
    let mut next_task = original_task.clone();
    next_task.id = "next-artifact-task".into();
    f.save(vec![original_task, next_task.clone()]);
    f.adapter
        .upsert_runtime_slot_lease(&f.workspace, &f.lease)
        .unwrap();
    assert_eq!(
        reason(
            f.adapter
                .prepare_attempt(&f.workspace, &f.prepare_commit("ordinal-65"))
                .unwrap_err()
        ),
        TaskEvidenceError::Limit
    );
    let mut next_lease = f.lease.clone();
    next_lease.task_id = next_task.id.clone();
    next_lease.slot_id = "new-slot".into();
    next_lease.lease_generation = Some("7".repeat(64));
    f.adapter
        .upsert_runtime_slot_lease(&f.workspace, &next_lease)
        .unwrap();
    let current = f
        .snapshot()
        .tasks
        .into_iter()
        .find(|t| t.task.id == next_task.id)
        .unwrap();
    let next = TaskEvidencePrepareCommit {
        request_id: "capacity-restored".into(),
        scope: current.scope,
        criterion_id: "criterion one".into(),
        lease: next_lease,
        prepared_tree: TaskEvidenceTree {
            head_commit_sha: "b".repeat(40),
            tree_sha: "c".repeat(40),
            worktree_clean: false,
        },
        at: NOW.into(),
    };
    assert!(
        f.adapter
            .prepare_attempt(&f.workspace, &next)
            .unwrap()
            .changed
    );
    assert_eq!(
        f.counters().2 + f.counters().3,
        MAX_TASK_EVIDENCE_TOTAL_BYTES
    );
}

#[test]
fn artifact_retirement_rejects_partial_journal_schema_and_wal_without_native_callbacks() {
    let f = git_fixture("artifact-retire-malformed-schema");
    old_records(&f, 2, 16);
    let db = authority_connection(&f.workspace);
    db.execute_batch("CREATE TABLE task_evidence_artifact_retirements(unverified TEXT) STRICT")
        .unwrap();
    assert!(
        f.adapter
            .preview_candidates(
                &f.workspace,
                &TaskEvidenceMaintenanceQuery::default(),
                &chrono::Utc::now().to_rfc3339(),
            )
            .is_err()
    );
    let f = git_fixture("artifact-retire-wal");
    old_records(&f, 2, 16);
    let db = authority_connection(&f.workspace);
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    drop(db);
    assert!(f.adapter.binding(&f.workspace).is_err());
}

#[test]
fn artifact_retirement_rejects_a_quota_trigger_before_native_or_original_event_changes() {
    let f = git_fixture("artifact-retire-quota-trigger");
    old_records(&f, 2, 16);
    let approved = approve(plan(&f));
    let original = originals(&f);
    let before = f.counters();
    let db = authority_connection(&f.workspace);
    db.execute_batch(
        "CREATE TRIGGER unexpected_quota_write AFTER UPDATE OF artifact_bytes ON task_evidence_state
         BEGIN UPDATE task_evidence_events SET acknowledged=0; END",
    ).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    assert!(
        f.adapter
            .retire_prepared(
                &approved,
                0,
                None,
                Box::new(Prepared::new(&approved.plan().candidates[0], calls.clone())),
                &chrono::Utc::now().to_rfc3339(),
            )
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.counters(), before);
    assert_eq!(originals(&f), original);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM task_evidence_events WHERE acknowledged=0",
            [],
            |row| row.get::<_, u64>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn artifact_retirement_real_service_native_delete_history_and_new_reservation_share_the_database() {
    use akra_verification::ports::task_evidence_artifact_port::SealedEvidence;
    // Fixture setup owns a private creation parent for the real pool lock. Production
    // still checks that parent and creates its pool only after confirmation.
    struct OwnedParent(std::path::PathBuf);
    impl Drop for OwnedParent {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let parent = OwnedParent(temp_workspace("artifact-retire-native-service-parent").into());
    crate::private_directory::ensure_private_directory(&parent.0).unwrap();
    let workspace = parent.0.join("repo");
    std::fs::create_dir(&workspace).unwrap();
    let workspace = workspace.display().to_string();
    let output = crate::test_utils::git_command()
        .args(["-C", &workspace, "init", "-b", "dev"])
        .output()
        .unwrap();
    assert!(output.status.success(), "owned Git fixture must initialize");
    let f = Fixture::with_workspace(workspace, |_| {});
    let artifacts = crate::composition::task_evidence::artifacts();
    let mut receipts = Vec::new();
    for index in 0..2 {
        let attempt = f.prepare(&format!("native-{index}"));
        let incoming = artifacts.prepare_artifact(&f.workspace, &attempt).unwrap();
        let bytes = format!("owned artifact {index}");
        std::fs::write(incoming, bytes.as_bytes()).unwrap();
        let artifact = artifacts
            .observe_and_seal(&f.workspace, &attempt, &attempt.prepared_tree)
            .unwrap();
        let mut commit = f.record_commit(&attempt);
        commit.artifact = artifact;
        commit.at = OLD.into();
        let receipt = f
            .adapter
            .record_evidence(&f.workspace, &commit)
            .unwrap()
            .value;
        f.adapter
            .acknowledge_event(&f.workspace, &receipt.event_id)
            .unwrap();
        receipts.push(receipt);
    }
    let mut task = f.snapshot().tasks[0].task.clone();
    task.status = TaskStatus::Done;
    task.updated_at = OLD.into();
    f.save(vec![task]);
    authority_connection(&f.workspace)
        .execute(
            "DELETE FROM runtime_slot_leases WHERE slot_id=?1",
            [&f.lease.slot_id],
        )
        .unwrap();
    let maintenance = crate::composition::task_evidence::maintenance(&f.workspace);
    let plan = maintenance
        .preview(&TaskEvidenceMaintenanceQuery::default())
        .unwrap();
    assert_eq!(plan.candidates.len(), 1);
    let first = &receipts[0].evidence;
    assert_eq!(
        plan.candidates[0].facts.key.attempt_id,
        first.attempt.attempt_id
    );
    let sealed = std::path::Path::new(&plan.binding.runtime_dir)
        .join("evidence")
        .join("sealed")
        .join(&first.attempt.attempt_id)
        .join("artifact");
    let original = originals(&f);
    let before = f.counters();
    assert_eq!(
        artifacts
            .preview_bytes(
                &f.workspace,
                SealedEvidence::Worker(&first.attempt, &first.artifact)
            )
            .unwrap(),
        b"owned artifact 0"
    );
    let pool = crate::application::service::parallel_mode::parallel_pool_root(
        std::path::Path::new(&plan.binding.canonical_repo_root),
    );
    assert!(!pool.exists());
    let mut decisions = 0;
    assert!(
        maintenance
            .apply(plan.clone(), &mut |_| {
                decisions += 1;
                assert!(sealed.is_file());
                assert!(!pool.exists());
                Ok(false)
            })
            .unwrap()
            .is_none()
    );
    assert_eq!(decisions, 1);
    assert!(!pool.exists());
    assert!(sealed.is_file());
    assert_eq!(f.counters(), before);
    assert!(
        maintenance
            .history(&TaskEvidenceRetirementHistoryQuery::default())
            .unwrap()
            .entries
            .is_empty()
    );
    let report = maintenance
        .apply(plan.clone(), &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert_eq!(
        report.results.len(),
        1,
        "maintenance interrupted before a candidate result: {:?}",
        report.interrupted,
    );
    assert_eq!(
        report.results[0].state,
        TaskEvidenceRetirementState::Retired
    );
    assert_eq!(
        report.results[0].observation,
        TaskEvidenceRetirementObservation::ObservedRemoval
    );
    assert_eq!(report.confirmed_refunded_bytes, first.artifact.size_bytes);
    assert!(!sealed.exists());
    assert_eq!(
        f.counters(),
        (
            before.0,
            before.1,
            before.2 - first.artifact.size_bytes,
            before.3
        )
    );
    assert_eq!(originals(&f), original);
    assert!(
        artifacts
            .preview_bytes(
                &f.workspace,
                SealedEvidence::Worker(&first.attempt, &first.artifact)
            )
            .is_err()
    );
    let latest = &receipts[1].evidence;
    assert_eq!(
        artifacts
            .preview_bytes(
                &f.workspace,
                SealedEvidence::Worker(&latest.attempt, &latest.artifact)
            )
            .unwrap(),
        b"owned artifact 1"
    );
    let history = maintenance
        .history(&TaskEvidenceRetirementHistoryQuery::default())
        .unwrap();
    assert_eq!(
        history
            .entries
            .iter()
            .filter(|entry| entry.event == TaskEvidenceRetirementHistoryEvent::RefundCommitted)
            .count(),
        1
    );
    // Replaying the same approved facts succeeds before a native prepare of the absent file.
    let replay = maintenance.apply(plan, &mut |_| Ok(true)).unwrap().unwrap();
    assert_eq!(
        replay.results[0].state,
        TaskEvidenceRetirementState::AlreadyRetired
    );
    assert_eq!(replay.confirmed_refunded_bytes, 0);
    assert_eq!(
        replay.results[0].retirement_id,
        report.results[0].retirement_id
    );
    let mut task = f.snapshot().tasks[0].task.clone();
    task.status = TaskStatus::Ready;
    task.updated_at = NOW.into();
    f.save(vec![task]);
    f.adapter
        .upsert_runtime_slot_lease(&f.workspace, &f.lease)
        .unwrap();
    let next = f.prepare("native-after-retirement");
    assert_eq!(next.attempt, 3);
    assert_eq!(f.counters().2, before.2 - first.artifact.size_bytes);
    assert_eq!(f.counters().3, MAX_TASK_EVIDENCE_ARTIFACT_BYTES);
}

#[cfg(unix)]
#[test]
fn artifact_retirement_read_only_store_and_sidecar_fifo_fail_without_waiting_for_a_writer() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    for sidecar in [false, true] {
        let f = git_fixture(if sidecar {
            "artifact-retire-fifo-sidecar"
        } else {
            "artifact-retire-fifo-store"
        });
        let binding = f.adapter.binding(&f.workspace).unwrap();
        let path = std::path::PathBuf::from(if sidecar {
            format!("{}-journal", binding.authority_store_path)
        } else {
            binding.authority_store_path.clone()
        });
        let backup = path.with_extension("owned-fixture-backup");
        if path.exists() {
            std::fs::rename(&path, &backup).unwrap();
        }
        let fifo = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: the NUL-terminated owned fixture path remains live for this call.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let (sender, receiver) = mpsc::channel();
        let workspace = f.workspace.clone();
        let worker = std::thread::spawn(move || {
            sender
                .send(
                    SqlitePlanningAuthorityAdapter::new()
                        .binding(&workspace)
                        .is_err(),
                )
                .unwrap();
        });
        let first = receiver.recv_timeout(Duration::from_secs(10));
        // Drain a regressed blocking open before failing the assertion, so no owned thread leaks.
        let rescue = if first.is_err() {
            Some(
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&path)
                    .unwrap(),
            )
        } else {
            None
        };
        if first.is_err() {
            receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        worker.join().unwrap();
        drop(rescue);
        std::fs::remove_file(&path).unwrap();
        if backup.exists() {
            std::fs::rename(&backup, &path).unwrap();
        }
        assert_eq!(
            first,
            Ok(true),
            "an owned FIFO must be rejected without a peer writer"
        );
    }
}

#[test]
fn artifact_retirement_absence_without_a_durable_intent_never_refunds_or_calls_recovery() {
    let f = git_fixture("artifact-retire-no-intent");
    old_records(&f, 2, 16);
    let mut plan = plan(&f);
    let candidate = &plan.candidates[0];
    let intent = TaskEvidenceRetirementIntent {
        schema: TASK_EVIDENCE_MAINTENANCE_SCHEMA,
        retirement_id: "8".repeat(64),
        binding: plan.binding.clone(),
        policy_sha256: plan.policy.policy_sha256.clone(),
        approved_plan_sha256: plan.plan_sha256.clone(),
        facts: candidate.facts.clone(),
        observation: candidate.observation.clone(),
        intent_at: chrono::Utc::now().to_rfc3339(),
        intent_sha256: String::new(),
    }
    .seal()
    .unwrap();
    plan.candidates[0] = intent.resume_candidate().unwrap();
    let approved = approve(plan.seal().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let before = f.counters();
    assert!(
        f.adapter
            .recover_prepared(
                &approved,
                0,
                &intent,
                Box::new(Recovery {
                    original: intent.observation.clone(),
                    calls: calls.clone()
                }),
                &chrono::Utc::now().to_rfc3339(),
            )
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.counters(), before);
    assert!(
        f.adapter
            .history(&f.workspace, &TaskEvidenceRetirementHistoryQuery::default())
            .unwrap()
            .entries
            .is_empty()
    );
}

#[test]
fn artifact_retirement_preserves_the_existing_pressure_retired_entry_and_only_refunds_its_bytes() {
    let f = git_fixture("artifact-retire-existing-entry-refund");
    let receipts = old_records(&f, 2, 16);
    let old_task = f.snapshot().tasks[0].task.clone();
    let mut next_task = old_task.clone();
    next_task.id = "new-active-task".into();
    next_task.status = TaskStatus::Ready;
    next_task.updated_at = NOW.into();
    f.save(vec![old_task, next_task.clone()]);
    let mut lease = f.lease.clone();
    lease.task_id = next_task.id.clone();
    lease.slot_id = "pressure-slot".into();
    lease.lease_generation = Some("9".repeat(64));
    f.adapter
        .upsert_runtime_slot_lease(&f.workspace, &lease)
        .unwrap();
    let scope = f
        .snapshot()
        .tasks
        .into_iter()
        .find(|task| task.task.id == next_task.id)
        .unwrap()
        .scope;
    let db = authority_connection(&f.workspace);
    // Simulate quota pressure, then use the original reservation path to produce its real audit.
    db.execute(
        "UPDATE task_evidence_state SET entry_count=?1",
        [MAX_TASK_EVIDENCE_RECEIPTS],
    )
    .unwrap();
    f.adapter
        .prepare_attempt(
            &f.workspace,
            &TaskEvidencePrepareCommit {
                request_id: "entry-pressure".into(),
                scope,
                criterion_id: "criterion one".into(),
                lease,
                prepared_tree: TaskEvidenceTree {
                    head_commit_sha: "b".repeat(40),
                    tree_sha: "c".repeat(40),
                    worktree_clean: false,
                },
                at: NOW.into(),
            },
        )
        .unwrap();
    let retired_entry: (String, String, String, u64) = db.query_row(
        "SELECT attempt_id,receipt_event_id,retired_at,reserved_bytes FROM task_evidence_retired_charges WHERE receipt_event_id=?1",
        [&receipts[0].event_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).unwrap();
    let before = f.counters();
    let approved = approve(plan(&f));
    assert_eq!(
        approved.plan().candidates[0].facts.receipt_event_id,
        receipts[0].event_id
    );
    assert_eq!(retire(&f, &approved).refunded_bytes, 16);
    assert_eq!(f.counters(), (before.0, before.1, before.2 - 16, before.3));
    let after: (String, String, String, u64) = db.query_row(
        "SELECT attempt_id,receipt_event_id,retired_at,reserved_bytes FROM task_evidence_retired_charges WHERE receipt_event_id=?1",
        [&receipts[0].event_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).unwrap();
    assert_eq!(after, retired_entry);
    assert_eq!(
        f.adapter
            .replay_result(&approved, 0)
            .unwrap()
            .unwrap()
            .refunded_bytes,
        0
    );
}

#[test]
fn artifact_retirement_plain_missing_store_read_creates_no_marker_directory_or_callback() {
    let workspace = temp_workspace("artifact-read-plain-missing");
    let root = std::path::Path::new(&workspace);
    let before = std::fs::metadata(root).unwrap();
    let location =
        SqlitePlanningAuthorityAdapter::resolve_existing_task_evidence_read_location(&workspace)
            .unwrap();
    assert_eq!(location.repository_identity, location.workspace_root);
    let project = std::path::Path::new(&location.runtime_dir)
        .parent()
        .unwrap();
    assert!(!project.exists());
    assert!(!root.join(".git").exists());
    let key = TaskEvidenceArtifactKey {
        kind: TaskEvidenceArtifactKind::Worker,
        attempt_id: "a".repeat(64),
        artifact: TaskEvidenceArtifact {
            sha256: "b".repeat(64),
            size_bytes: 16,
        },
    };
    let mut callbacks = 0;
    assert!(
        SqlitePlanningAuthorityAdapter::new()
            .with_available_artifact(&workspace, &key, &mut || {
                callbacks += 1;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(callbacks, 0);
    assert!(!project.exists());
    assert!(!std::path::Path::new(&location.authority_store_path).exists());
    assert!(!root.join(".git").exists());
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    let after = std::fs::metadata(root).unwrap();
    assert_eq!(
        before.permissions().readonly(),
        after.permissions().readonly()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(before.permissions().mode(), after.permissions().mode());
    }
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn artifact_retirement_plain_reader_does_not_enable_maintenance_or_fall_back_from_broken_git() {
    let f = Fixture::new("artifact-read-plain-existing");
    let receipts = old_records(&f, 2, 16);
    let evidence = &receipts[0].evidence;
    let key = TaskEvidenceArtifactKey {
        kind: TaskEvidenceArtifactKind::Worker,
        attempt_id: evidence.attempt.attempt_id.clone(),
        artifact: evidence.artifact.clone(),
    };
    let mut callbacks = 0;
    f.adapter
        .with_available_artifact(&f.workspace, &key, &mut || {
            callbacks += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(callbacks, 1);
    assert!(f.adapter.binding(&f.workspace).is_err());
    let git_entry = std::path::Path::new(&f.workspace).join(".git");
    let malformed = b"gitdir: owned-missing-metadata\n";
    std::fs::write(&git_entry, malformed).unwrap();
    assert!(
        SqlitePlanningAuthorityAdapter::resolve_existing_task_evidence_read_location(&f.workspace)
            .is_err()
    );
    assert!(
        f.adapter
            .with_available_artifact(&f.workspace, &key, &mut || {
                callbacks += 1;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(callbacks, 1);
    assert_eq!(std::fs::read(&git_entry).unwrap(), malformed);
}
