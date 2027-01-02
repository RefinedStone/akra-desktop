//! 작업 하나와 작업 지시를 가진 저장소이다.
pub mod validation_recovery;
use super::super::open_authority_connection;
use super::SqlitePlanningAuthorityAdapter;
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningDirectionAuthorityCommit, PlanningTaskAuthorityCommit,
    PlanningTaskAuthorityMutationAudit, PlanningTaskAuthoritySnapshot, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningWorkOrderRecord, PlanningWorkOrderRegistration, PlanningWorkOrderRegistrationResult,
    PlanningWorkOrderRepositoryPort,
};
use crate::domain::planning::{
    DirectionCatalogDocument, DirectionDefinition, DirectionState, OriginSessionKind,
    PriorityQueueProjection, PriorityQueueTask, QueueIdleConfig, QueueIdlePolicy, TaskActor,
    TaskAuthorityDocument, TaskDefinition, TaskMutationProvenance, TaskStatus,
};
use anyhow::Result;
use rusqlite::Connection;
use std::collections::BTreeMap;

pub fn workspace(prefix: &str) -> String {
    let path = crate::test_utils::platform_safe_temp_dir().join(format!(
        "akra-work-order-{prefix}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock should be valid")
            .as_nanos()
    ));
    std::fs::create_dir_all(&path).expect("fixture workspace should create");
    path.display().to_string()
}

pub fn connection(workspace: &str) -> Connection {
    let location =
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(workspace)
            .expect("fixture authority location should resolve");
    open_authority_connection(&location).expect("fixture authority should open")
}

pub fn task(task_id: &str) -> TaskDefinition {
    TaskDefinition {
        acceptance: Vec::new(),
        acceptance_revision: 0,
        id: task_id.to_string(),
        direction_id: "direction-work-order".to_string(),
        direction_relation_note: "synthetic work-order test".to_string(),
        title: format!("Task {task_id}"),
        description: "synthetic authority test task".to_string(),
        status: TaskStatus::Ready,
        base_priority: 50,
        dynamic_priority_delta: 0,
        priority_reason: String::new(),
        depends_on: Vec::new(),
        blocked_by: Vec::new(),
        created_by: TaskActor::System,
        last_updated_by: TaskActor::System,
        source_turn_id: None,
        provenance: TaskMutationProvenance::new(OriginSessionKind::System),
        updated_at: "2026-11-20T00:00:00Z".to_string(),
    }
}

pub fn projection(document: &TaskAuthorityDocument) -> PriorityQueueProjection {
    let active_tasks = document
        .tasks
        .iter()
        .enumerate()
        .map(|(index, task)| PriorityQueueTask {
            rank: index + 1,
            task_id: task.id.clone(),
            direction_id: task.direction_id.clone(),
            direction_title: "Work order fixture".to_string(),
            task_title: task.title.clone(),
            status: task.status,
            combined_priority: 50,
            updated_at: task.updated_at.clone(),
            rank_reasons: vec!["synthetic fixture order".to_string()],
        })
        .collect::<Vec<_>>();
    PriorityQueueProjection {
        next_task: active_tasks.first().cloned(),
        active_tasks,
        proposed_tasks: Vec::new(),
        skipped_tasks: Vec::new(),
    }
}

pub fn seed(workspace: &str, tasks: Vec<TaskDefinition>) -> PlanningTaskAuthoritySnapshot {
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let directions = DirectionCatalogDocument {
        version: 1,
        queue_idle: QueueIdleConfig {
            policy: QueueIdlePolicy::Stop,
            prompt_path: String::new(),
        },
        directions: vec![DirectionDefinition {
            id: "direction-work-order".to_string(),
            title: "Work order fixture".to_string(),
            summary: "synthetic direction".to_string(),
            success_criteria: vec!["one stable task".to_string()],
            scope_hints: Vec::new(),
            detail_doc_path: String::new(),
            state: DirectionState::Active,
        }],
    };
    adapter
        .commit_direction_authority_snapshot(
            workspace,
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: None,
                directions: &directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("fixture directions should commit");
    commit_document(
        workspace,
        None,
        &TaskAuthorityDocument { version: 1, tasks },
    );
    snapshot(workspace)
}

pub fn snapshot(workspace: &str) -> PlanningTaskAuthoritySnapshot {
    SqlitePlanningAuthorityAdapter::new()
        .load_task_authority_snapshot(workspace)
        .expect("task authority should load")
        .expect("task authority should exist")
}

pub fn commit_document(workspace: &str, revision: Option<i64>, document: &TaskAuthorityDocument) {
    SqlitePlanningAuthorityAdapter::new()
        .commit_task_authority_snapshot(
            workspace,
            PlanningTaskAuthorityCommit {
                observed_planning_revision: revision,
                task_authority: document,
                queue_projection: &projection(document),
            },
        )
        .expect("ordinary task authority should commit");
}

pub fn candidate(snapshot: &PlanningTaskAuthoritySnapshot, task_id: &str) -> TaskAuthorityDocument {
    let mut next = snapshot.task_authority.clone();
    next.tasks.push(task(task_id));
    next
}

pub fn register_document(
    workspace: &str,
    order_id: &str,
    origin: &str,
    task_id: &str,
    revision: i64,
    document: &TaskAuthorityDocument,
) -> Result<PlanningWorkOrderRegistrationResult> {
    let task_ids = [task_id.to_string()];
    let provenance = TaskMutationProvenance::new(OriginSessionKind::System);
    SqlitePlanningAuthorityAdapter::new().register_work_order(
        workspace,
        PlanningWorkOrderRegistration {
            acceptance_receipt: None,
            link_reference: None,
            work_order_id: order_id,
            origin,
            initial_task_id: task_id,
            observed_planning_revision: revision,
            task_authority: document,
            queue_projection: &projection(document),
            audit: PlanningTaskAuthorityMutationAudit {
                task_ids: &task_ids,
                legacy_source_turn_id: None,
                provenance: &provenance,
            },
        },
    )
}

pub fn register_next(workspace: &str, order_id: &str, task_id: &str) -> PlanningWorkOrderRecord {
    let before = snapshot(workspace);
    let result = register_document(
        workspace,
        order_id,
        "synthetic-source",
        task_id,
        before.planning_revision,
        &candidate(&before, task_id),
    )
    .expect("new work order should register");
    let PlanningWorkOrderRegistrationResult::Registered { work_order, .. } = result else {
        panic!("new work order should create a task");
    };
    work_order
}

pub fn stored(workspace: &str, order_id: &str) -> PlanningWorkOrderRecord {
    SqlitePlanningAuthorityAdapter::new()
        .load_work_order(workspace, order_id)
        .expect("work order should load")
        .expect("work order should exist")
}

pub fn metadata(workspace: &str) -> BTreeMap<String, String> {
    connection(workspace)
        .prepare("SELECT key, value FROM authority_metadata ORDER BY key")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        })
        .expect("metadata should load")
}

pub fn count(workspace: &str, table: &str) -> i64 {
    connection(workspace)
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("fixture row count should load")
}

// 루트의 시험만 쓴다. 이 crate 만 시험할 때 쓰지 않는 코드가 되지 않게 feature 로만 연다.
#[cfg(feature = "test-support")]
pub fn ensure_work_order_tables(connection: &Connection) {
    super::ensure_work_order_tables(connection).unwrap();
}
