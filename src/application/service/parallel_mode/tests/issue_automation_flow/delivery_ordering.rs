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
