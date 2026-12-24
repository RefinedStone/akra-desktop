use super::super::super::test_support::task_evidence::delivery::*;
use super::*;
use crate::application::port::outbound::task_delivery_evidence_repository_port::*;
use crate::domain::parallel_mode::ParallelModeQueueItemState;
use crate::domain::planning::delivery_evidence::*;

mod auto_delivery;
mod fences;
mod proof;

#[test]
fn observe_audit_is_stage_deduplicated_without_mutating_evidence_or_delivery_authority() {
    let f = DeliveryFixture::new("delivery-evidence-observe");
    f.claim();
    let before = f.base.counters();
    let first = f
        .commit(f.observation(TaskEvidenceDeliveryMode::Observe), f.effect())
        .unwrap();
    assert!(first.effect_allowed && first.changed);
    assert_eq!(
        first.updated_queue.queue_state,
        ParallelModeQueueItemState::Queued
    );
    assert_eq!(first.updated_queue.evidence_wait, None);
    assert_eq!(f.base.counters(), before);
    let mut same = f.observation(TaskEvidenceDeliveryMode::Observe);
    same.observed_at = "2026-11-23T13:00:00Z".into();
    let repeated = f.commit(same, f.effect()).unwrap();
    assert!(!repeated.changed);
    assert_eq!(repeated.observation, first.observation);
    assert_eq!(f.audit_count(), 1);
    let mut pr = f.observation(TaskEvidenceDeliveryMode::Observe);
    pr.stage = TaskEvidenceDeliveryStage::PullRequest;
    f.commit(pr, f.effect()).unwrap();
    assert_eq!(f.audit_count(), 2);
    assert_eq!(f.queue().evidence_observations.len(), 2);
    assert_eq!(f.base.counters(), before);
}

#[test]
fn enforce_wait_rechecks_only_its_typed_stage_and_never_returns_effect_authority() {
    let f = DeliveryFixture::new("delivery-evidence-rearm");
    f.claim();
    let blocked = f
        .commit(f.observation(TaskEvidenceDeliveryMode::Enforce), f.effect())
        .unwrap();
    assert!(!blocked.effect_allowed);
    assert_eq!(
        blocked.updated_queue.queue_state,
        ParallelModeQueueItemState::Blocked
    );
    assert_eq!(
        blocked.updated_queue.evidence_wait,
        Some(TaskEvidenceDeliveryStage::Push)
    );
    let success = f.waive_all();
    assert!(
        f.commit(success.clone(), TaskDeliveryEvidenceOperation::Recheck)
            .is_err(),
        "an active distributor owns the row"
    );
    f.release();
    let ready = f
        .commit(success, TaskDeliveryEvidenceOperation::Recheck)
        .unwrap();
    assert!(!ready.effect_allowed);
    assert_eq!(
        ready.updated_queue.queue_state,
        ParallelModeQueueItemState::Queued
    );
    assert_eq!(ready.updated_queue.evidence_wait, None);
    f.claim();
    let passed = f.waive_all();
    assert!(f.commit(passed, f.effect()).unwrap().effect_allowed);
}

#[test]
fn ordinary_queue_updates_preserve_audits_and_cannot_rearm_an_operator_block() {
    let f = DeliveryFixture::new("delivery-evidence-operator-block");
    f.claim();
    f.commit(f.observation(TaskEvidenceDeliveryMode::Enforce), f.effect())
        .unwrap();
    f.release();
    let mut operator = f.queue();
    let binding = operator.evidence_binding.clone();
    operator.integration_note = "operator must resolve the conflict".into();
    operator.evidence_binding = None;
    operator.evidence_observations.clear();
    f.base
        .adapter
        .upsert_runtime_distributor_queue_record(&f.base.workspace, &operator)
        .unwrap();
    let stored = f.queue();
    assert_eq!(stored.evidence_binding, binding);
    assert_eq!(stored.evidence_wait, None);
    assert_eq!(stored.evidence_observations.len(), 1);
    assert!(
        f.commit(
            f.observation(TaskEvidenceDeliveryMode::Observe),
            TaskDeliveryEvidenceOperation::Recheck
        )
        .is_err()
    );
    assert_eq!(f.queue(), stored);
}

#[test]
fn legacy_queue_without_current_task_is_observable_but_cannot_pass_enforcement() {
    let workspace = temp_workspace("delivery-evidence-missing-task");
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let queue =
        super::super::queue_record_for_task("legacy-queue", "legacy-session", "missing-task");
    adapter
        .upsert_runtime_distributor_queue_record(&workspace, &queue)
        .unwrap();
    assert!(
        adapter
            .try_acquire_distributor_queue_claim(&workspace, &queue.queue_item_id, "legacy-owner")
            .unwrap()
    );
    let mut expected = adapter
        .load_delivery_evidence(&workspace, &queue, TaskEvidenceDeliveryStage::Push)
        .unwrap();
    assert!(expected.task.is_none());
    assert!(expected.queue.evidence_binding.is_none());
    for mode in [
        TaskEvidenceDeliveryMode::Observe,
        TaskEvidenceDeliveryMode::Enforce,
    ] {
        let observation = TaskDeliveryEvidenceObservation {
            stage: TaskEvidenceDeliveryStage::Push,
            mode,
            scope: None,
            evidence_revision: expected.evidence_revision,
            source: None,
            criteria: Vec::new(),
            reasons: vec![TaskDeliveryEvidenceReason::CriteriaMissing],
            observed_at: NOW.into(),
        };
        let committed = adapter
            .commit_delivery_evidence_observation(
                &workspace,
                &TaskDeliveryEvidenceObservationCommit {
                    expected: expected.clone(),
                    operation: TaskDeliveryEvidenceOperation::Effect {
                        owner_token: "legacy-owner".into(),
                        preflight_permit: expected.permit,
                    },
                    observation,
                },
            )
            .unwrap();
        assert_eq!(
            committed.effect_allowed,
            mode == TaskEvidenceDeliveryMode::Observe
        );
        expected = adapter
            .load_delivery_evidence(
                &workspace,
                &committed.updated_queue,
                TaskEvidenceDeliveryStage::Push,
            )
            .unwrap();
    }
    assert_eq!(
        expected.queue.queue_state,
        ParallelModeQueueItemState::Blocked
    );
    assert_eq!(
        expected.queue.evidence_wait,
        Some(TaskEvidenceDeliveryStage::Push)
    );
}
