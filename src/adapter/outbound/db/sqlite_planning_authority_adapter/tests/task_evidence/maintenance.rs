use crate::adapter::outbound::db::sqlite_planning_authority_adapter::test_support::task_evidence::maintenance::*;
use crate::application::port::task_evidence_maintenance_contract::*;
use crate::adapter::outbound::db::sqlite_planning_authority_adapter::test_support::{*, task_evidence::*};
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::task_evidence_repository_port::TaskEvidenceRepositoryPort;
use crate::domain::planning::TaskStatus;
use crate::domain::planning::evidence::MAX_TASK_EVIDENCE_ARTIFACT_BYTES;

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
