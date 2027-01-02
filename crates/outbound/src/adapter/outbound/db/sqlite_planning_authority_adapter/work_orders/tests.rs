use anyhow::Result;
use rusqlite::Connection;

use crate::application::port::outbound::kernel_event_log_port::KernelEventLogPort;
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningTaskAuthorityMutationAudit, PlanningTaskAuthoritySnapshot,
};
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningWorkOrderError, PlanningWorkOrderRegistration, PlanningWorkOrderRegistrationResult,
    PlanningWorkOrderRepositoryPort,
};
use crate::domain::kernel_event::{KernelEvent, RecordedKernelEvent};
use crate::domain::planning::{
    OriginSessionKind, TaskAuthorityDocument, TaskMutationProvenance, TaskStatus,
};

use super::super::table_exists;
use super::test_support::*;
use super::{SqlitePlanningAuthorityAdapter, ensure_work_order_tables};

mod handed;
mod lineage;
mod permits;
mod transactions;
mod validation_recovery;

#[test]
fn work_order_registration_survives_provenance_changes_event_pruning_and_restart() {
    let workspace = workspace("provenance-receipt-restart");
    let original = seed(&workspace, vec![task("legacy-task")]);
    let first = register_next(&workspace, "order-a", "task-a");
    assert_eq!(first.task_ids, vec!["task-a"]);
    assert!(first.permits.is_empty());
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let before_edit = snapshot(&workspace);
    let mut edited = before_edit.task_authority.clone();
    let original_task = edited
        .tasks
        .iter_mut()
        .find(|task| task.id == "task-a")
        .unwrap();
    original_task.title = "Operator changed the task".to_string();
    original_task.provenance = TaskMutationProvenance::new(OriginSessionKind::Planner)
        .with_thread_turn(
            Some("other-thread".to_string()),
            Some("other-turn".to_string()),
        );
    commit_document(&workspace, Some(before_edit.planning_revision), &edited);
    adapter
        .append_kernel_events(
            &workspace,
            &[RecordedKernelEvent {
                sequence: 1,
                recorded_at: "2026-11-20T00:00:00Z".to_string(),
                event: KernelEvent::TurnStarted {
                    thread_id: "synthetic-thread".to_string(),
                    turn_id: "synthetic-turn".to_string(),
                    op_id: None,
                },
            }],
        )
        .expect("synthetic receipt should persist");
    connection(&workspace)
        .execute("DELETE FROM kernel_events", [])
        .expect("fixture kernel records should prune");
    let after_edit = snapshot(&workspace);
    let after_edit_metadata = metadata(&workspace);

    // Deliberately stale revision and invalid replacement candidate must not affect a replay.
    let replay = register_document(
        &workspace,
        "order-a",
        "synthetic-source",
        "invalid candidate task",
        original.planning_revision,
        &TaskAuthorityDocument {
            version: 999,
            tasks: Vec::new(),
        },
    )
    .expect("durable identity should survive every mutable source");
    assert_eq!(
        replay,
        PlanningWorkOrderRegistrationResult::Existing {
            work_order: first.clone()
        }
    );
    assert_eq!(snapshot(&workspace), after_edit);
    assert_eq!(metadata(&workspace), after_edit_metadata);
    assert_eq!(count(&workspace, "planning_tasks"), 2);
    assert_eq!(count(&workspace, "kernel_events"), 0);
    assert_eq!(
        SqlitePlanningAuthorityAdapter::new()
            .load_work_order_for_task(&workspace, "task-a")
            .unwrap(),
        Some(first.clone())
    );

    let error = register_document(
        &workspace,
        "order-a",
        "different-origin",
        "task-a",
        -1,
        &edited,
    )
    .expect_err("same identity cannot move to another origin");
    assert_eq!(
        error.downcast_ref::<PlanningWorkOrderError>(),
        Some(&PlanningWorkOrderError::OriginConflict {
            work_order_id: "order-a".to_string()
        })
    );
    assert_eq!(stored(&workspace, "order-a"), first);
}

#[test]
fn work_order_revision_conflict_has_no_partial_task_and_retry_creates_only_one() {
    let workspace = workspace("revision-conflict");
    let observed = seed(&workspace, vec![task("legacy-task")]);
    let stale_candidate = candidate(&observed, "task-a");
    let mut concurrent = observed.task_authority.clone();
    concurrent.tasks[0].title = "Concurrent ordinary edit".to_string();
    commit_document(&workspace, Some(observed.planning_revision), &concurrent);
    let current = snapshot(&workspace);
    let before_metadata = metadata(&workspace);
    let before_audit = count(&workspace, "planning_task_mutation_events");
    assert_eq!(
        register_document(
            &workspace,
            "order-a",
            "synthetic-source",
            "task-a",
            observed.planning_revision,
            &stale_candidate,
        )
        .unwrap(),
        PlanningWorkOrderRegistrationResult::RevisionConflict {
            observed_planning_revision: observed.planning_revision,
            current_planning_revision: current.planning_revision,
        }
    );
    assert_eq!(snapshot(&workspace), current);
    assert_eq!(metadata(&workspace), before_metadata);
    assert_eq!(
        count(&workspace, "planning_task_mutation_events"),
        before_audit
    );
    assert!(
        SqlitePlanningAuthorityAdapter::new()
            .load_work_order(&workspace, "order-a")
            .unwrap()
            .is_none()
    );

    let record = register_next(&workspace, "order-a", "task-a");
    assert_eq!(count(&workspace, "planning_tasks"), 2);
    assert_eq!(
        register_document(
            &workspace,
            "order-a",
            "synthetic-source",
            "task-a",
            observed.planning_revision,
            &stale_candidate,
        )
        .unwrap(),
        PlanningWorkOrderRegistrationResult::Existing { work_order: record }
    );
    assert_eq!(count(&workspace, "planning_tasks"), 2);
}

#[test]
fn work_order_registration_rejects_changes_to_other_tasks_or_extra_creations() {
    let workspace = workspace("candidate-boundary");
    let before = seed(&workspace, vec![task("legacy-task")]);
    let mut changed_existing = candidate(&before, "task-a");
    changed_existing.tasks[0].title = "Unrelated replacement".to_string();
    let mut extra_creation = candidate(&before, "task-a");
    extra_creation.tasks.push(task("task-extra"));
    let absent_initial = candidate(&before, "different-task");
    let mut duplicate_initial = candidate(&before, "task-a");
    duplicate_initial.tasks[0] = task("task-a");
    for document in [
        changed_existing,
        extra_creation,
        absent_initial,
        duplicate_initial,
    ] {
        register_document(
            &workspace,
            "order-a",
            "synthetic-source",
            "task-a",
            before.planning_revision,
            &document,
        )
        .expect_err("registration may only append its one new task");
        assert_eq!(snapshot(&workspace), before);
        assert!(
            SqlitePlanningAuthorityAdapter::new()
                .load_work_order(&workspace, "order-a")
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn work_order_tables_are_additive_to_the_current_authority_schema() {
    // This probes additive work-order registration on the current authority schema.
    let schema_version = super::super::AUTHORITY_STORE_SCHEMA_VERSION;
    let expected_schema_version = schema_version.to_string();
    let workspace = workspace("work-order-additive-current-schema");
    let before = seed(&workspace, vec![task("legacy-task")]);
    let initial_metadata = metadata(&workspace);
    assert_eq!(
        initial_metadata.get("schema_version").map(String::as_str),
        Some(expected_schema_version.as_str())
    );
    {
        let connection = connection(&workspace);
        assert!(!table_exists(&connection, "planning_work_orders").unwrap());
        assert!(!table_exists(&connection, "planning_work_order_tasks").unwrap());
    }

    let record = register_next(&workspace, "compatibility-order", "compatibility-task");
    let after = snapshot(&workspace);
    assert_eq!(
        after.task_authority.tasks[0],
        before.task_authority.tasks[0]
    );
    assert_eq!(after.task_authority.tasks.len(), 2);
    assert_eq!(after.planning_revision, before.planning_revision + 1);
    assert_eq!(
        metadata(&workspace).get("schema_version"),
        initial_metadata.get("schema_version")
    );
    assert_eq!(
        SqlitePlanningAuthorityAdapter::new()
            .load_work_order_for_task(&workspace, "legacy-task")
            .unwrap(),
        None
    );
    let location =
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(&workspace)
            .unwrap();
    println!(
        "work_order_additive_current_schema_probe={}",
        serde_json::json!({
            "workspace": workspace,
            "authority_store_path": location.authority_store_path,
            "runtime_dir": location.runtime_dir,
            "repository_identity": location.repository_identity,
            "work_order_id": record.work_order_id,
            "initial_task_id": record.initial_task_id().unwrap(),
            "planning_revision": after.planning_revision,
            "schema_version": schema_version,
            "probe": "work_order_additive_current_schema",
        })
    );
}

#[test]
fn work_order_unknown_reads_do_not_change_legacy_tasks_or_revision() {
    let workspace = workspace("legacy-unchanged");
    let before = seed(&workspace, vec![task("legacy-task")]);
    let before_metadata = metadata(&workspace);
    let before_audit = count(&workspace, "planning_task_mutation_events");
    let adapter = SqlitePlanningAuthorityAdapter::new();
    assert_eq!(
        adapter
            .load_work_order(&workspace, "unknown-order")
            .unwrap(),
        None
    );
    assert_eq!(
        adapter
            .load_work_order_for_task(&workspace, "legacy-task")
            .unwrap(),
        None
    );
    assert_eq!(snapshot(&workspace), before);
    assert_eq!(metadata(&workspace), before_metadata);
    assert_eq!(
        count(&workspace, "planning_task_mutation_events"),
        before_audit
    );
    let mut changed = before.task_authority.clone();
    changed.tasks[0].title = "Legacy edit remains available".to_string();
    commit_document(&workspace, Some(before.planning_revision), &changed);
    assert_eq!(snapshot(&workspace).task_authority, changed);
    assert_eq!(count(&workspace, "planning_work_orders"), 0);
}

mod admission;

mod validation;

mod criteria_adoption;
