/*
SQLite planning authority adapter가 application port의 snapshot 계약을 실제 DB 저장소 위에서도
지키는지 검증한다. service 계층은 `PlanningTaskRepositoryPort`만 보므로, 테스트는 concrete adapter를
포트 메서드로 호출해 task authority 문서와 queue projection의 동시 round-trip을 고정한다.
*/
use super::test_support::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::service::planning::{
    PlanningQueueCancellationRequest, PlanningQueueCancellationTarget, PlanningServices,
};
use crate::domain::parallel_mode::ParallelModeSlotLeaseState;
use crate::domain::planning::{
    DirectionCatalogDocument, DirectionDefinition, DirectionState, PriorityQueueService,
    QueueIdleConfig, TaskAuthorityDocument, TaskStatus,
};
use std::sync::Arc;

#[test]
fn queue_cancellation_persists_cancelled_state_across_adapter_restart() {
    let workspace_dir = temp_workspace("queue-cancellation-restart");
    let adapter = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let directions = DirectionCatalogDocument {
        version: 1,
        queue_idle: QueueIdleConfig::default(),
        directions: vec![DirectionDefinition {
            id: "direction-1".to_string(),
            title: "Direction 1".to_string(),
            summary: "Queue cancellation persistence".to_string(),
            success_criteria: vec!["done".to_string()],
            scope_hints: Vec::new(),
            detail_doc_path: String::new(),
            state: DirectionState::Active,
        }],
    };
    let ready_tasks = (0..17)
        .map(|index| authority_task(&format!("task-cancel-{index}"), "direction-1"))
        .collect::<Vec<_>>();
    let task_authority = TaskAuthorityDocument {
        version: 1,
        tasks: ready_tasks.clone(),
    };
    let queue_projection = PriorityQueueService::new()
        .build_projection(&directions, &task_authority)
        .expect("queue projection should build");
    adapter
        .commit_direction_authority_snapshot(
            &workspace_dir,
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: None,
                directions: &directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("direction authority should seed");
    adapter
        .commit_task_authority_snapshot(
            &workspace_dir,
            PlanningTaskAuthorityCommit {
                observed_planning_revision: None,
                task_authority: &task_authority,
                queue_projection: &queue_projection,
            },
        )
        .expect("task authority should seed");
    let queue = PlanningServices::from_ports(
        Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
        adapter.clone(),
        adapter.clone(),
        Arc::new(NoopPlanningWorkerPort),
    )
    .queue;
    let before = queue
        .load_authority_snapshot(&workspace_dir)
        .expect("queue authority should load");
    let cancellation = PlanningQueueCancellationRequest {
        workspace_directory: workspace_dir.clone(),
        expected_planning_revision: before.planning_revision,
        targets: ready_tasks
            .into_iter()
            .map(|task| PlanningQueueCancellationTarget {
                task_id: task.id,
                expected_status: task.status,
                expected_updated_at: task.updated_at,
            })
            .collect(),
    };

    adapter
        .upsert_runtime_slot_lease(
            &workspace_dir,
            &slot_lease_for_task(
                "slot-queue-cancel",
                "task-cancel-0",
                ParallelModeSlotLeaseState::Running,
            ),
        )
        .expect("running task lease should persist");
    let blocked = queue
        .cancel_tasks(cancellation.clone())
        .expect_err("running task must reject queue cancellation");
    assert!(blocked.to_string().contains("cannot be edited while slot"));
    let unchanged = queue
        .load_authority_snapshot(&workspace_dir)
        .expect("blocked cancellation should preserve authority");
    assert_eq!(unchanged.planning_revision, before.planning_revision);
    assert!(
        unchanged
            .tasks
            .iter()
            .all(|task| task.status == TaskStatus::Ready)
    );
    adapter
        .remove_runtime_slot_lease(&workspace_dir, "slot-queue-cancel")
        .expect("test lease should release");

    let cancelled = queue
        .cancel_tasks(cancellation)
        .expect("ready task should be cancelled");
    assert_eq!(cancelled.applied_command_count, 17);
    assert_eq!(
        cancelled.committed_planning_revision,
        before.planning_revision + 1
    );
    drop(queue);
    drop(adapter);

    let restarted = SqlitePlanningAuthorityAdapter::new();
    let snapshot = restarted
        .load_task_authority_snapshot(&workspace_dir)
        .expect("restarted adapter should load")
        .expect("task authority should persist");
    assert!(
        snapshot
            .task_authority
            .tasks
            .iter()
            .all(|task| task.status == TaskStatus::Cancelled)
    );
    assert!(snapshot.queue_projection.next_task.is_none());
    assert!(snapshot.queue_projection.active_tasks.is_empty());
}

mod task_acceptance;
mod task_evidence {
    mod delivery {
        mod attention;
    }
    mod maintenance;
    mod preview;
}
