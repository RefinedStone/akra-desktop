//! 승인 기준 두 개와 실행 중인 lease 하나를 가진 저장소이다.
pub mod delivery;
pub mod maintenance;
use super::{
    SqlitePlanningAuthorityAdapter, authority_connection, authority_task,
    empty_test_queue_projection, temp_workspace, test_direction_catalog,
};
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit,
    PlanningTaskAuthorityCommitResult, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::task_evidence_repository_port::*;
use crate::domain::parallel_mode::{ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState};
use crate::domain::planning::evidence::*;
use crate::domain::planning::{
    TASK_AUTHORITY_FORMAT_VERSION, TaskAcceptanceChannel, TaskAcceptanceCriterion,
    TaskAuthorityDocument, TaskDefinition,
};

pub const NOW: &str = "2026-11-23T12:00:00Z";

pub struct Fixture {
    pub workspace: String,
    pub adapter: SqlitePlanningAuthorityAdapter,
    pub lease: ParallelModeSlotLeaseSnapshot,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        Self::with_before_lease(label, |_| {})
    }

    pub fn with_before_lease(label: &str, before_lease: impl FnOnce(&mut Self)) -> Self {
        Self::with_workspace(temp_workspace(label), before_lease)
    }

    pub fn with_workspace(workspace: String, before_lease: impl FnOnce(&mut Self)) -> Self {
        let adapter = SqlitePlanningAuthorityAdapter::new();
        adapter
            .commit_direction_authority_snapshot(
                &workspace,
                PlanningDirectionAuthorityCommit {
                    observed_planning_revision: None,
                    directions: &test_direction_catalog(&["direction-1"]),
                    authority_mutation_owner_token: None,
                },
            )
            .unwrap();
        let mut task = authority_task("evidence-task", "direction-1");
        task.acceptance = vec![criterion("criterion one"), criterion("criterion two")];
        task.acceptance_revision = 1;
        let lease = ParallelModeSlotLeaseSnapshot::new(
            "slot-1",
            &task.id,
            &task.title,
            "fixture-worker",
            "akra-agent/slot-1",
            format!("{workspace}/slot-1"),
            ParallelModeSlotLeaseState::Running,
            NOW,
            Some(NOW.into()),
        )
        .with_lease_generation("a".repeat(64));
        let mut fixture = Self {
            workspace,
            adapter,
            lease,
        };
        fixture.save(vec![task]);
        before_lease(&mut fixture);
        fixture
            .adapter
            .upsert_runtime_slot_lease(&fixture.workspace, &fixture.lease)
            .unwrap();
        fixture
    }

    pub fn save(&self, tasks: Vec<TaskDefinition>) {
        let revision = self
            .adapter
            .load_task_authority_snapshot(&self.workspace)
            .unwrap()
            .map(|snapshot| snapshot.planning_revision);
        let result = self
            .adapter
            .commit_task_authority_snapshot(
                &self.workspace,
                PlanningTaskAuthorityCommit {
                    observed_planning_revision: revision,
                    task_authority: &TaskAuthorityDocument {
                        version: TASK_AUTHORITY_FORMAT_VERSION,
                        tasks,
                    },
                    queue_projection: &empty_test_queue_projection(),
                },
            )
            .unwrap();
        assert!(matches!(
            result,
            PlanningTaskAuthorityCommitResult::Committed { .. }
        ));
    }

    pub fn snapshot(&self) -> TaskEvidenceStoredSnapshot {
        self.adapter
            .load_current_snapshot(&self.workspace, &TaskEvidenceSnapshotQuery::default())
            .unwrap()
    }

    pub fn prepare_commit(&self, id: &str) -> TaskEvidencePrepareCommit {
        TaskEvidencePrepareCommit {
            request_id: id.into(),
            scope: self.snapshot().tasks[0].scope.clone(),
            criterion_id: "criterion one".into(),
            lease: self.lease.clone(),
            prepared_tree: TaskEvidenceTree {
                head_commit_sha: "b".repeat(40),
                tree_sha: "c".repeat(40),
                worktree_clean: false,
            },
            at: NOW.into(),
        }
    }

    pub fn prepare(&self, id: &str) -> TaskEvidenceAttempt {
        self.adapter
            .prepare_attempt(&self.workspace, &self.prepare_commit(id))
            .unwrap()
            .value
    }

    pub fn record_commit(&self, attempt: &TaskEvidenceAttempt) -> TaskEvidenceRecordCommit {
        TaskEvidenceRecordCommit {
            attempt: attempt.clone(),
            lease: self.lease.clone(),
            status: TaskEvidenceStatus::Pass,
            artifact: TaskEvidenceArtifact {
                sha256: "d".repeat(64),
                size_bytes: 16,
            },
            recorded_tree: attempt.prepared_tree.clone(),
            note: Some("fixture result".into()),
            by: "fixture-worker".into(),
            at: NOW.into(),
        }
    }

    pub fn counters(&self) -> (u64, u64, u64, u64) {
        authority_connection(&self.workspace).query_row(
            "SELECT revision,entry_count,artifact_bytes,reserved_bytes FROM task_evidence_state WHERE singleton=1", [],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).unwrap()
    }
}

pub fn criterion(id: &str) -> TaskAcceptanceCriterion {
    TaskAcceptanceCriterion {
        id: id.into(),
        scenario: "The result is observable".into(),
        channel: TaskAcceptanceChannel::Command,
        essential: true,
        verification_recipe: None,
    }
}

pub fn reason(error: anyhow::Error) -> TaskEvidenceError {
    *error
        .downcast_ref::<TaskEvidenceError>()
        .expect("typed evidence rejection")
}
