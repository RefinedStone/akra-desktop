//! 전달 증거가 필요한 대기열 항목 하나를 가진 저장소이다.
use super::*;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityDistributorQueueRecord;
use crate::application::port::outbound::task_delivery_evidence_repository_port::*;
use crate::domain::parallel_mode::{
    ParallelModeDeliveryTargetSnapshot, ParallelModeRepositoryVisibility,
};
use crate::domain::planning::delivery_evidence::*;

pub struct DeliveryFixture {
    pub base: Fixture,
    pub owner: String,
}

impl DeliveryFixture {
    pub fn new(label: &str) -> Self {
        Self::new_inner(label, false)
    }

    pub fn new_inner(label: &str, host_recipe: bool) -> Self {
        Self::configured(label, host_recipe, false)
    }

    fn configured(label: &str, host_recipe: bool, screen_only: bool) -> Self {
        Self::configured_before_lease(label, host_recipe, screen_only, |_| {})
    }

    pub fn configured_before_lease(
        label: &str,
        host_recipe: bool,
        screen_only: bool,
        before_lease: impl FnOnce(&Fixture),
    ) -> Self {
        let base = Fixture::with_before_lease(label, |base| {
            if host_recipe || screen_only {
                let mut task = base.snapshot().tasks[0].task.clone();
                for criterion in &mut task.acceptance {
                    if screen_only {
                        criterion.channel = TaskAcceptanceChannel::Screen;
                        criterion.verification_recipe = None;
                    } else {
                        criterion.verification_recipe = Some(
                            crate::domain::planning::verification::TaskVerificationRecipe::GitDiffCheckV1,
                        );
                    }
                }
                task.acceptance_revision += 1;
                base.save(vec![task]);
            }
            // The first Running lease already carries the source checked by Dispatch authority.
            base.lease =
                base.lease
                    .clone()
                    .with_delivery_target(ParallelModeDeliveryTargetSnapshot::new(
                        "origin",
                        "owner/repo",
                        ParallelModeRepositoryVisibility::Private,
                        "prerelease",
                        "b".repeat(40),
                    ));
            before_lease(base);
        });
        let mut queue = super::super::queue_record_for_task(
            "delivery-queue",
            &base.lease.session_key(),
            &base.lease.task_id,
        );
        queue.task_title = base.lease.task_title.clone();
        queue.source_branch = base.lease.branch_name.clone();
        queue.branch_name = base.lease.branch_name.clone();
        queue.worktree_path = base.lease.worktree_path.clone();
        queue.source_base_commit_sha = "b".repeat(40);
        queue.source_commit_sha = "d".repeat(40);
        queue.commit_sha = queue.source_commit_sha.clone();
        queue.original_commit_sha = Some(queue.source_commit_sha.clone());
        base.adapter
            .upsert_runtime_distributor_queue_record(&base.workspace, &queue)
            .unwrap();
        let fixture = Self {
            base,
            owner: "delivery-fixture-owner".into(),
        };
        assert!(fixture.queue().evidence_binding.is_some());
        fixture
    }

    pub fn queue(&self) -> PlanningAuthorityDistributorQueueRecord {
        self.base
            .adapter
            .load_runtime_projections(&self.base.workspace)
            .unwrap()
            .distributor_queue_records
            .into_iter()
            .find(|queue| queue.queue_item_id == "delivery-queue")
            .unwrap()
    }

    pub fn snapshot(&self, stage: TaskEvidenceDeliveryStage) -> StoredTaskDeliveryEvidence {
        self.base
            .adapter
            .load_delivery_evidence(&self.base.workspace, &self.queue(), stage)
            .unwrap()
    }

    pub fn claim(&self) {
        assert!(
            self.base
                .adapter
                .try_acquire_distributor_queue_claim(
                    &self.base.workspace,
                    "delivery-queue",
                    &self.owner
                )
                .unwrap()
        );
    }

    pub fn release(&self) {
        self.base
            .adapter
            .release_distributor_queue_claim(&self.base.workspace, "delivery-queue", &self.owner)
            .unwrap();
    }

    pub fn observation(&self, mode: TaskEvidenceDeliveryMode) -> TaskDeliveryEvidenceObservation {
        let snapshot = self.snapshot(TaskEvidenceDeliveryStage::Push);
        TaskDeliveryEvidenceObservation {
            stage: TaskEvidenceDeliveryStage::Push,
            mode,
            scope: snapshot.task.as_ref().map(|task| task.scope.clone()),
            evidence_revision: snapshot.evidence_revision,
            source: Some(source()),
            criteria: snapshot
                .task
                .as_ref()
                .map(|task| {
                    task.task
                        .acceptance
                        .iter()
                        .filter(|criterion| criterion.essential)
                        .map(|criterion| TaskDeliveryCriterionObservation {
                            criterion_id: criterion.id.clone(),
                            state: TaskDeliveryCriterionState::Blocked,
                            reason: Some(TaskDeliveryEvidenceReason::EvidenceMissing),
                            receipt_event_id: None,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            reasons: vec![TaskDeliveryEvidenceReason::EvidenceMissing],
            observed_at: NOW.into(),
        }
    }

    pub fn commit(
        &self,
        observation: TaskDeliveryEvidenceObservation,
        operation: TaskDeliveryEvidenceOperation,
    ) -> anyhow::Result<TaskDeliveryEvidenceObservationCommitResult> {
        let expected = self.snapshot(observation.stage);
        self.base.adapter.commit_delivery_evidence_observation(
            &self.base.workspace,
            &TaskDeliveryEvidenceObservationCommit {
                expected,
                operation,
                observation,
            },
        )
    }

    pub fn effect(&self) -> TaskDeliveryEvidenceOperation {
        TaskDeliveryEvidenceOperation::Effect {
            owner_token: self.owner.clone(),
            preflight_permit: self.snapshot(TaskEvidenceDeliveryStage::Push).permit,
        }
    }

    pub fn waive_all(&self) -> TaskDeliveryEvidenceObservation {
        let task = self.base.snapshot().tasks.remove(0);
        let mut criteria = Vec::new();
        for criterion in task
            .task
            .acceptance
            .iter()
            .filter(|criterion| criterion.essential)
        {
            let receipt = self
                .base
                .adapter
                .waive_criterion(
                    &self.base.workspace,
                    &TaskCriterionWaiverCommit {
                        request_id: format!("waive-{}-{}", task.scope.scope_id, criterion.id),
                        scope: task.scope.clone(),
                        criterion_id: criterion.id.clone(),
                        reason: "Human accepts this criterion for the current scope".into(),
                        confirmation_ref: "native-proof-ref".into(),
                        at: NOW.into(),
                    },
                )
                .unwrap()
                .value;
            criteria.push(TaskDeliveryCriterionObservation {
                criterion_id: criterion.id.clone(),
                state: TaskDeliveryCriterionState::Waived,
                reason: None,
                receipt_event_id: Some(receipt.event_id),
            });
        }
        let mut observation = self.observation(TaskEvidenceDeliveryMode::Enforce);
        observation.criteria = criteria;
        observation.reasons.clear();
        observation
    }

    pub fn audit_count(&self) -> u64 {
        authority_connection(&self.base.workspace).query_row(
            "SELECT count(*) FROM runtime_events WHERE event_kind='task_delivery_evidence_observed'", [], |row| row.get(0),
        ).unwrap()
    }
}

pub fn source() -> TaskEvidenceDeliverySource {
    TaskEvidenceDeliverySource {
        base_commit_sha: "b".repeat(40),
        base_tree_sha: "c".repeat(40),
        source_commit_sha: "d".repeat(40),
        source_tree_sha: "f".repeat(40),
        integration: None,
    }
}
