use super::test_support::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityDistributorQueueRecord, PlanningAuthorityPort,
};
use crate::application::port::outbound::planning_task_repository_port::PlanningTaskRepositoryPort;
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::PlanningServices;
use crate::application::service::planning::admin::{
    PlanningAdminDirectionDeleteRequest, PlanningAdminDirectionMutationRequest,
    PlanningAdminTaskDeleteRequest, PlanningAdminTaskMutationRequest,
};
use crate::domain::parallel_mode::{
    ParallelModeQueueItemState, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
};
use crate::domain::planning::{
    DirectionCatalogDocument, DirectionDefinition, DirectionState, PLANNING_FORMAT_VERSION,
    QueueIdleConfig, QueueIdlePolicy, TaskActor, TaskAuthorityDocument, TaskDefinition,
};
use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn admin_acceptance_preserves_omission_rejects_stale_clear_and_records_user_changes() {
    let fixture = TestAdminFixture::new_repo_scoped("admin-acceptance-patch");
    let criteria = vec![acceptance_criterion("The command succeeds.")];
    let created = fixture
        .facade
        .upsert_task(acceptance_request(
            "",
            "Agreed task",
            Some(criteria.clone()),
        ))
        .expect("operator criteria should be accepted");
    let task_id = created
        .management
        .tasks
        .iter()
        .find(|task| task.title == "Agreed task")
        .expect("created task")
        .id
        .clone();
    let original = acceptance_task(&fixture, &task_id);
    assert_eq!(original.acceptance, criteria);
    assert_eq!(original.acceptance_revision, 1);
    assert_eq!(original.created_by, TaskActor::User);

    let stale_clear = editing(
        &fixture,
        acceptance_request(&task_id, "Stale title", Some(Vec::new())),
    );
    fixture
        .facade
        .upsert_task(editing(
            &fixture,
            acceptance_request(&task_id, "Renamed task", None),
        ))
        .expect("legacy edit must preserve criteria");
    let preserved = acceptance_task(&fixture, &task_id);
    assert_eq!(preserved.acceptance, criteria);
    assert_eq!(preserved.acceptance_revision, 1);
    let revision = current_revision(&fixture);
    let stale = fixture
        .facade
        .upsert_task(stale_clear)
        .expect_err("stale clear must fail");
    assert!(stale.to_string().contains("planning changed"));
    assert_eq!(acceptance_task(&fixture, &task_id), preserved);
    assert_eq!(current_revision(&fixture), revision);

    fixture
        .facade
        .upsert_task(editing(
            &fixture,
            acceptance_request(&task_id, "Renamed task", Some(Vec::new())),
        ))
        .expect("fresh explicit clear must succeed");
    let cleared = acceptance_task(&fixture, &task_id);
    assert!(cleared.acceptance.is_empty());
    assert_eq!(cleared.acceptance_revision, 2);
    assert_eq!(cleared.last_updated_by, TaskActor::User);
}

#[test]
fn admin_acceptance_changes_cannot_bypass_active_task_ownership() {
    let fixture = TestAdminFixture::new_repo_scoped("admin-acceptance-active");
    let created = fixture
        .facade
        .upsert_task(acceptance_request(
            "",
            "Active acceptance",
            Some(vec![acceptance_criterion("Original result.")]),
        ))
        .expect("task must be created before runtime ownership");
    let task_id = created
        .management
        .tasks
        .iter()
        .find(|task| task.title == "Active acceptance")
        .expect("created task")
        .id
        .clone();
    fixture
        .authority_port
        .upsert_runtime_slot_lease(
            &fixture.workspace.path,
            &slot_lease("slot-1", &task_id, ParallelModeSlotLeaseState::Running),
        )
        .expect("running lease");
    let original = acceptance_task(&fixture, &task_id);
    let revision = current_revision(&fixture);
    let change = editing(
        &fixture,
        acceptance_request(
            &task_id,
            "Active acceptance",
            Some(vec![acceptance_criterion("Changed result.")]),
        ),
    );
    let failure = fixture
        .facade
        .upsert_task(change.clone())
        .expect_err("active criteria edit must fail");
    assert!(failure.to_string().contains("is running"));
    assert_eq!(acceptance_task(&fixture, &task_id), original);
    assert_eq!(current_revision(&fixture), revision);
    fixture
        .authority_port
        .remove_runtime_slot_lease(&fixture.workspace.path, "slot-1")
        .expect("release running lease");
    fixture
        .facade
        .upsert_task(editing(&fixture, change))
        .expect("criteria edit becomes available after runtime cleanup");
    assert_eq!(acceptance_task(&fixture, &task_id).acceptance_revision, 2);
}

fn acceptance_task(fixture: &TestAdminFixture, task_id: &str) -> TaskDefinition {
    SqlitePlanningAuthorityAdapter::new()
        .load_task_authority_snapshot(&fixture.workspace.path)
        .unwrap()
        .expect("task authority must exist")
        .task_authority
        .tasks
        .into_iter()
        .find(|task| task.id == task_id)
        .expect("task must remain in authority")
}

#[test]
fn direction_crud_reports_notice_and_refreshed_management_view() {
    let fixture = TestAdminFixture::new("admin-crud-direction");

    let added = fixture
        .facade
        .upsert_direction(direction_request(
            "",
            "Release Planning",
            "active",
            "Initial release direction",
        ))
        .expect("new direction should be added through facade");
    let updated = fixture
        .facade
        .upsert_direction(editing_direction(
            &fixture,
            direction_request(
                "dir-release-planning",
                "Release Execution",
                "paused",
                "Updated release direction",
            ),
        ))
        .expect("existing direction should be updated through facade");
    let retained = fixture
        .facade
        .delete_direction(direction_delete_request(&fixture, "general-workstream"))
        .expect("default direction delete should be retained");
    let deleted = fixture
        .facade
        .delete_direction(direction_delete_request(&fixture, "dir-release-planning"))
        .expect("non-default direction should be deleted");

    assert_eq!(added.notice, "direction `dir-release-planning` added");
    assert!(
        added
            .management
            .directions
            .iter()
            .any(|direction| direction.id == "dir-release-planning")
    );
    assert_eq!(updated.notice, "direction `dir-release-planning` updated");
    assert!(updated.management.directions.iter().any(|direction| {
        direction.id == "dir-release-planning"
            && direction.title == "Release Execution"
            && direction.state == "paused"
    }));
    assert_eq!(
        retained.notice,
        "default direction `general-workstream` is retained"
    );
    assert_eq!(
        deleted.notice,
        "direction `dir-release-planning` deleted with 0 child tasks"
    );
    assert!(
        !deleted
            .management
            .directions
            .iter()
            .any(|direction| direction.id == "dir-release-planning")
    );
}

#[test]
fn task_crud_create_and_update_round_trips_through_management_view() {
    let fixture = TestAdminFixture::new("admin-crud-task-upsert");
    let added = fixture
        .facade
        .upsert_task(task_request(
            "",
            "",
            "Ship admin task bridge",
            "Create through admin",
            "ready",
            "70",
            "5",
            "operator priority",
            "",
            "",
        ))
        .expect("task create should commit through shared mutation service");
    let task_id = added
        .management
        .tasks
        .iter()
        .find(|task| task.title == "Ship admin task bridge")
        .expect("created task should be visible")
        .id
        .clone();
    let updated = fixture
        .facade
        .upsert_task(editing(
            &fixture,
            task_request(
                &task_id,
                "general-workstream",
                "Updated admin task",
                "Updated through admin",
                "awaiting_user",
                "65",
                "-2",
                "operator update",
                "",
                "",
            ),
        ))
        .expect("task update should commit through shared mutation service");
    let reloaded_task = updated
        .management
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .expect("updated task should remain visible");

    assert_eq!(added.notice, format!("task `{task_id}` added"));
    assert_eq!(updated.notice, format!("task `{task_id}` updated"));
    assert_eq!(reloaded_task.title, "Updated admin task");
    assert_eq!(reloaded_task.description, "Updated through admin");
    assert_eq!(reloaded_task.status, "awaiting_user");
    assert_eq!(reloaded_task.base_priority, 65);
    assert_eq!(reloaded_task.dynamic_priority_delta, -2);
    assert_eq!(reloaded_task.priority_reason, "operator update");
}

#[test]
fn admin_task_update_refuses_a_stale_form_and_keeps_the_newer_change() {
    let fixture = TestAdminFixture::new("admin-crud-stale-form");
    let added = fixture
        .facade
        .upsert_task(task_request(
            "",
            "",
            "Stale form task",
            "Original",
            "ready",
            "50",
            "0",
            "original",
            "",
            "",
        ))
        .expect("task create should commit");
    let task_id = added
        .management
        .tasks
        .iter()
        .find(|task| task.title == "Stale form task")
        .expect("created task should be visible")
        .id
        .clone();
    let edit = |title: &str| {
        task_request(
            &task_id,
            "general-workstream",
            title,
            title,
            "ready",
            "50",
            "0",
            "edit",
            "",
            "",
        )
    };

    // 폼을 연 뒤, 저장하기 전에 다른 쓰기(작업자)가 같은 작업을 바꾼다.
    let opened_form = editing(&fixture, edit("Edited from a stale form"));
    fixture
        .facade
        .upsert_task(editing(&fixture, edit("Changed by the worker")))
        .expect("the newer write should commit");

    let stale = fixture
        .facade
        .upsert_task(opened_form)
        .expect_err("a stale form must not overwrite the newer write");
    assert!(stale.to_string().contains("reload it and retry"), "{stale}");
    let missing = fixture
        .facade
        .upsert_task(edit("No revision"))
        .expect_err("an update without the observed revision must be refused");
    assert!(
        missing.to_string().contains("expected_planning_revision"),
        "{missing}"
    );

    let task = fixture
        .facade
        .load_management_view()
        .expect("management view should load")
        .tasks
        .into_iter()
        .find(|task| task.id == task_id)
        .expect("task should remain visible");
    assert_eq!(task.title, "Changed by the worker");
}

#[test]
fn admin_task_and_direction_edits_serialize_against_runtime_ownership() {
    let fixture = TestAdminFixture::new("admin-crud-runtime-edit-guard");
    let added = fixture
        .facade
        .upsert_task(task_request(
            "",
            "general-workstream",
            "Guarded task",
            "Original",
            "ready",
            "50",
            "0",
            "original",
            "",
            "",
        ))
        .expect("inactive task creation should be allowed");
    let task_id = added
        .management
        .tasks
        .iter()
        .find(|task| task.title == "Guarded task")
        .expect("created guarded task should be visible")
        .id
        .clone();
    let task_ids = vec![task_id.clone()];

    fixture
        .authority_port
        .acquire_admin_task_mutation_guard(&fixture.workspace.path, &task_ids, "operator-first")
        .expect("operator-first guard should acquire");
    let late_projection = fixture
        .authority_port
        .upsert_runtime_slot_lease(
            &fixture.workspace.path,
            &slot_lease("slot-1", &task_id, ParallelModeSlotLeaseState::Running),
        )
        .expect_err("late runtime projection must lose to the admin guard");
    assert!(late_projection.to_string().contains("admin mutation guard"));
    fixture
        .authority_port
        .release_admin_task_mutation_guard(&fixture.workspace.path, &task_ids, "operator-first")
        .expect("operator-first guard should release");

    fixture
        .facade
        .upsert_direction(direction_request(
            "",
            "Runtime owned",
            "active",
            "Runtime-owned",
        ))
        .expect("runtime-owned direction should be created before the lease");
    fixture
        .facade
        .upsert_task(editing(
            &fixture,
            task_request(
                &task_id,
                "dir-runtime-owned",
                "Guarded task",
                "Original",
                "ready",
                "50",
                "0",
                "original",
                "",
                "",
            ),
        ))
        .expect("task should move to the runtime-owned direction before the lease");

    fixture
        .authority_port
        .upsert_runtime_slot_lease(
            &fixture.workspace.path,
            &slot_lease("slot-1", &task_id, ParallelModeSlotLeaseState::Running),
        )
        .expect("runtime-first lease should persist");
    let task_error = fixture
        .facade
        .upsert_task(editing(
            &fixture,
            task_request(
                &task_id,
                "dir-runtime-owned",
                "Changed while running",
                "Changed",
                "cancelled",
                "1",
                "0",
                "changed",
                "",
                "",
            ),
        ))
        .expect_err("active task edit must fail closed");
    assert!(task_error.to_string().contains("slot `slot-1` is running"));
    let direction_error = fixture
        .facade
        .upsert_direction(editing_direction(
            &fixture,
            direction_request(
                "dir-runtime-owned",
                "Changed direction while running",
                "paused",
                "Changed",
            ),
        ))
        .expect_err("active child direction edit must fail closed");
    assert!(
        direction_error
            .to_string()
            .contains("slot slot-1 is running")
    );
    let direction_delete_error = fixture
        .facade
        .delete_direction(direction_delete_request(&fixture, "dir-runtime-owned"))
        .expect_err("active child direction delete must fail closed");
    assert!(
        direction_delete_error
            .to_string()
            .contains("slot slot-1 is running")
    );

    fixture
        .authority_port
        .remove_runtime_slot_lease(&fixture.workspace.path, "slot-1")
        .expect("runtime lease should clear");
    fixture
        .facade
        .upsert_task(editing(
            &fixture,
            task_request(
                &task_id,
                "dir-runtime-owned",
                "Changed after cleanup",
                "Changed",
                "awaiting_user",
                "1",
                "0",
                "changed",
                "",
                "",
            ),
        ))
        .expect("inactive task edit should be allowed");
    fixture
        .facade
        .upsert_direction(editing_direction(
            &fixture,
            direction_request(
                "dir-runtime-owned",
                "Changed direction after cleanup",
                "active",
                "Changed",
            ),
        ))
        .expect("inactive child direction edit should be allowed");
}

#[test]
fn admin_task_upsert_and_delete_wait_for_official_refresh_ownership() {
    let fixture = TestAdminFixture::new("admin-crud-official-refresh-guard");
    let added = fixture
        .facade
        .upsert_task(task_request(
            "",
            "general-workstream",
            "Refresh-owned task",
            "Original",
            "ready",
            "50",
            "0",
            "original",
            "",
            "",
        ))
        .expect("task should exist before official refresh ownership");
    let task_id = added
        .management
        .tasks
        .iter()
        .find(|task| task.title == "Refresh-owned task")
        .expect("created task should be visible")
        .id
        .clone();
    let refresh_order = fixture
        .authority_port
        .reserve_next_official_refresh_order(&fixture.workspace.path)
        .expect("refresh order should reserve");
    assert_eq!(
            fixture
                .authority_port
                .acquire_official_refresh_claim(
                    &fixture.workspace.path,
                    refresh_order,
                    "official-owner",
                )
                .expect("official refresh claim should acquire"),
            crate::application::port::outbound::planning_authority_port::PlanningAuthorityOfficialRefreshClaimStatus::Acquired
        );

    let update_error = fixture
        .facade
        .upsert_task(editing(
            &fixture,
            task_request(
                &task_id,
                "general-workstream",
                "Changed during refresh",
                "Changed",
                "ready",
                "50",
                "0",
                "changed",
                "",
                "",
            ),
        ))
        .expect_err("official refresh must block task updates");
    assert!(update_error.to_string().contains("official-refresh"));
    let delete_error = fixture
        .facade
        .delete_task(delete_request(&fixture.facade, task_id.clone()))
        .expect_err("official refresh must block task deletion");
    assert!(delete_error.to_string().contains("official-refresh"));

    fixture
        .authority_port
        .release_official_refresh_claim(&fixture.workspace.path, refresh_order, "official-owner")
        .expect("official refresh claim should release");
    fixture
        .facade
        .delete_task(delete_request(&fixture.facade, task_id))
        .expect("task deletion should proceed after refresh release");
}

#[test]
fn task_delete_preserves_authority_and_runtime_while_task_is_running() {
    let fixture = TestAdminFixture::new("admin-crud-task-delete");
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded documents should load");
    documents.directions = direction_catalog(vec![direction("general-workstream")]);
    documents.task_authority = TaskAuthorityDocument {
        version: PLANNING_FORMAT_VERSION,
        tasks: vec![
            task(
                "kept-dependency-task",
                "general-workstream",
                vec!["deleted-task"],
                Vec::new(),
            ),
            task(
                "kept-blocked-task",
                "general-workstream",
                Vec::new(),
                vec!["deleted-task"],
            ),
            task("deleted-task", "general-workstream", Vec::new(), Vec::new()),
        ],
    };
    fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect("fixture documents should commit");
    fixture
        .authority_port
        .upsert_runtime_slot_lease(
            &fixture.workspace.path,
            &slot_lease(
                "slot-1",
                "deleted-task",
                ParallelModeSlotLeaseState::Running,
            ),
        )
        .expect("runtime slot lease should persist");
    fixture
        .authority_port
        .upsert_runtime_distributor_queue_record(
            &fixture.workspace.path,
            &queue_record(
                "queue-1",
                "deleted-task",
                ParallelModeQueueItemState::Queued,
            ),
        )
        .expect("runtime queue record should persist");

    let error = fixture
        .facade
        .delete_task(delete_request(&fixture.facade, "deleted-task".to_string()))
        .expect_err("running task delete must be rejected");
    let management = fixture
        .facade
        .load_management_view()
        .expect("authority should remain readable after rejected delete");
    let kept_task = management
        .tasks
        .iter()
        .find(|task| task.id == "kept-dependency-task")
        .expect("dependency task should remain");
    let blocked_task = management
        .tasks
        .iter()
        .find(|task| task.id == "kept-blocked-task")
        .expect("blocked task should remain");
    let runtime = fixture
        .authority_port
        .load_runtime_projections(&fixture.workspace.path)
        .expect("runtime projection should reload after cleanup");

    assert!(
        management
            .tasks
            .iter()
            .any(|task| task.id == "deleted-task")
    );
    assert_eq!(kept_task.depends_on_text, "deleted-task");
    assert_eq!(blocked_task.blocked_by_text, "deleted-task");
    assert!(error.to_string().contains("slot `slot-1` is running"));
    assert_eq!(runtime.slot_leases.len(), 1);
    assert_eq!(runtime.distributor_queue_records.len(), 1);
}

#[test]
fn task_delete_cleans_terminal_runtime_residue_atomically() {
    let fixture = TestAdminFixture::new("admin-crud-terminal-task-delete");
    let mut documents = fixture
        .facade
        .load_operator_planning_documents()
        .expect("seeded documents should load");
    documents.directions = direction_catalog(vec![direction("general-workstream")]);
    documents.task_authority = TaskAuthorityDocument {
        version: PLANNING_FORMAT_VERSION,
        tasks: vec![task(
            "deleted-task",
            "general-workstream",
            Vec::new(),
            Vec::new(),
        )],
    };
    fixture
        .facade
        .commit_operator_planning_documents(documents)
        .expect("fixture documents should commit");
    fixture
        .authority_port
        .upsert_runtime_distributor_queue_record(
            &fixture.workspace.path,
            &queue_record(
                "queue-terminal",
                "deleted-task",
                ParallelModeQueueItemState::Queued,
            ),
        )
        .expect("active queue record should persist");
    assert!(
        fixture
            .authority_port
            .try_acquire_distributor_queue_claim(
                &fixture.workspace.path,
                "queue-terminal",
                "terminal-owner",
            )
            .expect("active queue claim should acquire")
    );
    fixture
        .authority_port
        .upsert_runtime_distributor_queue_record(
            &fixture.workspace.path,
            &queue_record(
                "queue-terminal",
                "deleted-task",
                ParallelModeQueueItemState::Done,
            ),
        )
        .expect("queue record should reach a terminal state");

    let outcome = fixture
        .facade
        .delete_task(delete_request(&fixture.facade, "deleted-task".to_string()))
        .expect("terminal-only task should delete");
    let runtime = fixture
        .authority_port
        .load_runtime_projections(&fixture.workspace.path)
        .expect("runtime projection should reload");

    assert_eq!(outcome.notice, "task `deleted-task` deleted");
    assert!(outcome.management.tasks.is_empty());
    assert!(runtime.distributor_queue_records.is_empty());
    assert!(
        !fixture
            .authority_port
            .renew_distributor_queue_claim(
                &fixture.workspace.path,
                "queue-terminal",
                "terminal-owner",
            )
            .expect("late claim renewal should fail closed")
    );
    assert!(
        !fixture
            .authority_port
            .try_acquire_distributor_queue_claim(
                &fixture.workspace.path,
                "queue-terminal",
                "late-owner",
            )
            .expect("late claim acquisition should fail closed")
    );
    let replay_error = fixture
        .authority_port
        .upsert_runtime_distributor_queue_record(
            &fixture.workspace.path,
            &queue_record(
                "queue-replayed",
                "deleted-task",
                ParallelModeQueueItemState::Done,
            ),
        )
        .expect_err("retired task projection replay must fail");
    assert!(replay_error.to_string().contains("retired planning task"));
}

#[test]
fn task_delete_rejects_blank_and_missing_ids() {
    let fixture = TestAdminFixture::new("admin-crud-task-delete-errors");

    let blank = fixture
        .facade
        .delete_task(delete_request(&fixture.facade, " ".to_string()))
        .expect_err("blank task id should fail");
    let missing = fixture
        .facade
        .delete_task(delete_request(&fixture.facade, "missing-task".to_string()))
        .expect_err("missing task id should fail");

    assert_eq!(blank.to_string(), "task id is required");
    assert_eq!(missing.to_string(), "task `missing-task` was not found");
}

// 지우기는 화면이 읽은 revision 을 보낸다 (plan 18 K4-9d).
fn delete_request(
    facade: &crate::application::service::planning::PlanningAdminFacadeService,
    id: impl Into<String>,
) -> PlanningAdminTaskDeleteRequest {
    PlanningAdminTaskDeleteRequest {
        id: id.into(),
        expected_planning_revision: facade
            .load_management_view()
            .expect("management view should load")
            .planning_revision
            .to_string(),
    }
}

// 수정 요청에 지금 보이는 planning revision 을 넣는다. admin 폼이 하는 일과 같다.
fn editing(
    fixture: &TestAdminFixture,
    mut request: PlanningAdminTaskMutationRequest,
) -> PlanningAdminTaskMutationRequest {
    request.expected_planning_revision = fixture
        .facade
        .load_management_view()
        .expect("management view should load")
        .planning_revision
        .to_string();
    request
}

fn direction_request(
    id: &str,
    title: &str,
    state: &str,
    summary: &str,
) -> PlanningAdminDirectionMutationRequest {
    PlanningAdminDirectionMutationRequest {
        id: id.to_string(),
        title: title.to_string(),
        summary: summary.to_string(),
        success_criteria_text: "done".to_string(),
        scope_hints_text: "scope".to_string(),
        detail_doc_path: String::new(),
        state: state.to_string(),
        expected_planning_revision: String::new(),
    }
}

// 고치기와 지우기는 화면이 읽은 revision 을 보낸다 (plan 18 K4-9d-3).
fn editing_direction(
    fixture: &TestAdminFixture,
    mut request: PlanningAdminDirectionMutationRequest,
) -> PlanningAdminDirectionMutationRequest {
    request.expected_planning_revision = current_revision(fixture);
    request
}

fn direction_delete_request(
    fixture: &TestAdminFixture,
    id: &str,
) -> PlanningAdminDirectionDeleteRequest {
    PlanningAdminDirectionDeleteRequest {
        id: id.to_string(),
        expected_planning_revision: current_revision(fixture),
    }
}

fn current_revision(fixture: &TestAdminFixture) -> String {
    fixture
        .facade
        .load_management_view()
        .expect("management view should load")
        .planning_revision
        .to_string()
}

fn direction_catalog(directions: Vec<DirectionDefinition>) -> DirectionCatalogDocument {
    DirectionCatalogDocument {
        version: PLANNING_FORMAT_VERSION,
        queue_idle: QueueIdleConfig {
            policy: QueueIdlePolicy::Stop,
            prompt_path: String::new(),
        },
        directions,
    }
}

fn direction(id: &str) -> DirectionDefinition {
    DirectionDefinition {
        id: id.to_string(),
        title: format!("Direction {id}"),
        summary: format!("Summary for {id}"),
        success_criteria: vec!["done".to_string()],
        scope_hints: Vec::new(),
        detail_doc_path: String::new(),
        state: DirectionState::Active,
    }
}

fn slot_lease(
    slot_id: &str,
    task_id: &str,
    state: ParallelModeSlotLeaseState,
) -> ParallelModeSlotLeaseSnapshot {
    ParallelModeSlotLeaseSnapshot::new(
        slot_id,
        task_id,
        format!("Task {task_id}"),
        "agent-1",
        format!("akra-agent/{slot_id}/{task_id}"),
        "/tmp/worktree",
        state,
        "2026-05-12T00:00:00+00:00",
        Some("2026-05-12T00:01:00+00:00".to_string()),
    )
}

fn queue_record(
    queue_item_id: &str,
    task_id: &str,
    queue_state: ParallelModeQueueItemState,
) -> PlanningAuthorityDistributorQueueRecord {
    PlanningAuthorityDistributorQueueRecord {
        evidence_binding: None,
        evidence_observations: Vec::new(),
        evidence_wait: None,
        link_reference: None,
        queue_item_id: queue_item_id.to_string(),
        queue_order_key: 1,
        session_key: "slot-1@2026-05-12T00:00:00+00:00".to_string(),
        slot_id: "slot-1".to_string(),
        agent_id: "agent-1".to_string(),
        task_id: task_id.to_string(),
        task_title: format!("Task {task_id}"),
        delivery_target: None,
        source_branch: "prerelease".to_string(),
        source_base_commit_sha: "base".to_string(),
        source_commit_sha: "source".to_string(),
        branch_name: format!("akra-agent/slot-1/{task_id}"),
        worktree_path: "/tmp/worktree".to_string(),
        commit_sha: "commit".to_string(),
        original_commit_sha: None,
        planning_refresh_state: "complete".to_string(),
        integration_state: "queued".to_string(),
        integration_base_commit_sha: None,
        integration_commit_sha: None,
        conflict_files: Vec::new(),
        recovery_note: None,
        validation_summary: "validation unavailable".to_string(),
        authority_refresh_outcome: "not refreshed".to_string(),
        github_capabilities: None,
        pull_request_number: None,
        pull_request_url: None,
        queue_state,
        integration_note: "queued".to_string(),
        enqueued_at: "2026-05-12T00:00:00+00:00".to_string(),
        updated_at: "2026-05-12T00:00:00+00:00".to_string(),
        retry_attempts: 0,
        retry_not_before: None,
    }
}

struct TestAdminFixture {
    workspace: TempPlanningWorkspace,
    facade: crate::application::service::planning::PlanningAdminFacadeService,
    authority_port: Arc<dyn PlanningAuthorityPort>,
}

impl TestAdminFixture {
    fn new(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new(prefix);
        let workspace_port: Arc<dyn PlanningWorkspacePort> =
            Arc::new(FilesystemPlanningWorkspaceAdapter::new());
        Self::from_workspace(
            workspace,
            workspace_port,
            Arc::new(SqlitePlanningAuthorityAdapter::new()),
        )
    }

    fn new_repo_scoped(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new_git(prefix);
        let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
        // 운영 composition과 같은 저장소 경계를 사용해 Windows에서도 direct filesystem을 거치지 않는다.
        let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
            FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
        );
        Self::from_workspace(workspace, workspace_port, sqlite)
    }

    fn from_workspace(
        workspace: TempPlanningWorkspace,
        workspace_port: Arc<dyn PlanningWorkspacePort>,
        sqlite: Arc<SqlitePlanningAuthorityAdapter>,
    ) -> Self {
        let authority_port: Arc<dyn PlanningAuthorityPort> = sqlite.clone();
        let task_repository_port: Arc<dyn PlanningTaskRepositoryPort> = sqlite;
        let planning = PlanningServices::from_ports(
            workspace_port.clone(),
            authority_port.clone(),
            task_repository_port.clone(),
            Arc::new(NoopPlanningWorkerPort),
        );
        let facade =
                crate::application::service::planning::PlanningAdminFacadeService::from_planning_with_authority(
                    workspace.path.clone(),
                    planning,
                    workspace_port,
                    authority_port.clone(),
                    task_repository_port,
                );
        Self {
            workspace,
            facade,
            authority_port,
        }
    }
}

struct TempPlanningWorkspace {
    path: String,
}

impl TempPlanningWorkspace {
    fn new(prefix: &str) -> Self {
        crate::test_utils::install_test_runtime_roots();
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
        fs::create_dir_all(&path).expect("temp planning workspace should be created");
        Self {
            path: path.display().to_string(),
        }
    }

    fn new_git(prefix: &str) -> Self {
        let workspace = Self::new(prefix);
        let output = crate::test_utils::git_command()
            .args(["init", "-q", workspace.path.as_str()])
            .output()
            .expect("git fixture initialization should run");
        assert!(
            output.status.success(),
            "git fixture initialization failed: {}",
            String::from_utf8_lossy(&output.stderr),
        );
        workspace
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
