//! #3506: ordering seen in a real run. The pool is already on when the human approves,
//! and the queue reaches the push stage before the delivery permit is stored.
use super::*;
use crate::domain::parallel_mode::{
    ParallelModeAutomationTrigger, ParallelModeDispatchCommandState,
};

#[test]
fn start_approval_stores_a_dispatch_command_for_a_running_pool() {
    let fixture = FlowFixture::new("issue-flow-dispatch-wake");
    let services = fixture.services();
    services.collect_and_triage().unwrap();
    services.tick(10).unwrap();

    services.approve_start().unwrap();
    services.tick(20).unwrap();

    let commands = SqlitePlanningAuthorityAdapter::load_runtime_projections(&services.workspace)
        .unwrap()
        .dispatch_commands;
    assert!(
        commands.iter().any(|command| {
            command
                .command_id
                .starts_with("dispatch-ready-queue-issue-")
                && command.trigger == ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
                && command.state == ParallelModeDispatchCommandState::Pending
                && command.epoch_id.is_none()
        }),
        "{commands:?}"
    );
    assert!(
        services
            .parallel
            .pending_dispatch_wake(&services.workspace, 1)
            .unwrap()
            .is_some()
    );
}

#[test]
fn late_push_permit_changes_the_supervisor_tick_signature() {
    let fixture = FlowFixture::new("issue-flow-late-permit");
    let services = fixture.services();
    services.collect_and_triage().unwrap();
    services.tick(10).unwrap();
    services.approve_start().unwrap();
    services.tick(20).unwrap();
    fixture.finish_worker(&services).unwrap();

    // The distributor runs before the coordinator observes completion.
    services.process_delivery().unwrap();
    let blocked = SqlitePlanningAuthorityAdapter::load_runtime_projections(&services.workspace)
        .unwrap()
        .distributor_queue_records;
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].queue_state, ParallelModeQueueItemState::Blocked);
    assert!(
        blocked[0]
            .integration_note
            .starts_with("permit_missing: push"),
        "{}",
        blocked[0].integration_note
    );
    assert_eq!(fixture.github.pull_request_bodies.lock().unwrap().len(), 0);
    assert_eq!(
        services
            .parallel
            .pending_work_order_permit_rearm_signature(&services.workspace)
            .unwrap(),
        None
    );

    services.tick(30).unwrap();
    assert!(services.work().unwrap().unwrap().delivery_granted);
    let signature = services
        .parallel
        .pending_work_order_permit_rearm_signature(&services.workspace)
        .unwrap()
        .expect("a ready permit wait must wake the supervisor tick");
    assert!(signature.contains(&blocked[0].queue_item_id), "{signature}");

    services.process_delivery().unwrap();
    assert_eq!(fixture.github.pull_request_bodies.lock().unwrap().len(), 1);
    assert_eq!(
        services
            .parallel
            .pending_work_order_permit_rearm_signature(&services.workspace)
            .unwrap(),
        None
    );
}

#[test]
fn official_completion_failure_updates_issue_and_its_existing_status_comment() {
    let fixture = FlowFixture::new("issue-flow-official-completion-failed");
    let services = fixture.services();
    services.collect_and_triage().unwrap();
    services.tick(10).unwrap();
    services.approve_start().unwrap();
    services.tick(20).unwrap();
    let task_ids = services.task_ids().unwrap();
    assert_eq!(task_ids.len(), 1);
    let lease = services
        .parallel
        .acquire_slot_lease(
            &services.workspace,
            sample_lease_request(&task_ids[0], "Issue work", "flow-worker", "flow-result"),
        )
        .unwrap();
    services
        .parallel
        .record_workspace_slot_thread_prepared(&lease.worktree_path, "flow-worker-thread")
        .unwrap();
    services
        .parallel
        .mark_workspace_slot_running(&lease.worktree_path)
        .unwrap();
    services.tick(30).unwrap();
    let running = fixture.provider.comments().pop().unwrap();
    assert!(running.body.contains("상태: 실행 중"), "{}", running.body);

    let pending_file = std::path::Path::new(&lease.worktree_path).join("flow-result.txt");
    std::fs::write(&pending_file, "unfinished work").unwrap();
    services
        .parallel
        .mark_workspace_official_completion_failed_for_lease(
            &lease,
            "parallel automation epoch closed before official completion refresh",
        )
        .unwrap()
        .expect("the matching running lease records the failure");
    drop(services);

    let restarted = fixture.services();
    restarted.tick(40).unwrap();
    let execution = restarted
        .store
        .get_issue_execution(&restarted.workspace, &fixture.issue)
        .unwrap()
        .unwrap();
    assert_eq!(execution.progress.state, IssueExecutionState::Failed);
    assert_eq!(execution.progress.attempts.execution, 1);
    let detail = restarted.collection.issue(&fixture.issue).unwrap();
    let Some(IssueExecutionDetail::Ready(projected)) = detail.execution else {
        panic!("persisted failure must reach the issue detail query");
    };
    assert_eq!(projected.state, IssueExecutionState::Failed);
    assert_eq!(fixture.provider.create_count(), 1);
    assert_eq!(fixture.provider.comment_count(), 1);
    let updated = fixture.provider.comments().pop().unwrap();
    assert_eq!(updated.comment_id, running.comment_id);
    assert!(
        updated.body.contains("상태: 사람의 복구 대기"),
        "{}",
        updated.body
    );
    assert!(
        fixture
            .github
            .pull_request_bodies
            .lock()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        std::fs::read_to_string(pending_file).unwrap(),
        "unfinished work"
    );
}
