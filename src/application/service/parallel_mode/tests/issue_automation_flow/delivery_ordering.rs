//! #3506: ordering seen in a real run. The pool is already on when the human approves,
//! and the queue reaches the push stage before the delivery permit is stored.
use super::support::FlowServices;
use super::*;
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeAutomationTrigger,
    ParallelModeDispatchCommandState, stable_short_hash,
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

    let issue_wakes = |services: &FlowServices| {
        SqlitePlanningAuthorityAdapter::load_runtime_projections(&services.workspace)
            .unwrap()
            .dispatch_commands
            .into_iter()
            .filter(|command| {
                command
                    .command_id
                    .starts_with("dispatch-ready-queue-issue-")
            })
            .count()
    };
    let wakes_before_delivery = issue_wakes(&services);
    services.tick(30).unwrap();
    assert!(services.work().unwrap().unwrap().delivery_granted);
    // No client may be viewing the pool. The delivery grant itself must store a wake.
    assert_eq!(issue_wakes(&services), wakes_before_delivery + 1);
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
fn a_worker_that_cannot_read_its_issue_binding_frees_the_unstarted_slot() {
    use crate::application::port::outbound::parallel_agent_worker_port::NoopParallelAgentWorkerPort;
    use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
    use crate::application::service::parallel_mode::orchestrator_loop::run_parallel_dispatch_worker;
    use crate::application::service::parallel_mode::turn::ParallelModeTurnService;
    use crate::application::service::planning::PlanningServices;

    let fixture = FlowFixture::new("issue-flow-binding-unreadable");
    let services = fixture.services();
    services.collect_and_triage().unwrap();
    services.tick(10).unwrap();
    services.approve_start().unwrap();
    services.tick(20).unwrap();
    let task_ids = services.task_ids().unwrap();
    let lease = services
        .parallel
        .acquire_slot_lease(
            &services.workspace,
            sample_lease_request(&task_ids[0], "Issue work", "flow-worker", "flow-result"),
        )
        .unwrap();

    // 이 서비스에는 issue binding 저장소가 없다. 배분한 뒤 binding 을 읽지 못하는 경우와 같다.
    let result = run_parallel_dispatch_worker(
        super::super::orchestrator_loop::unstarted_worker_request(&services.workspace, &lease),
        Arc::new(NoopParallelAgentWorkerPort),
        ParallelModeTurnService::new(test_parallel_mode_service()),
        PlanningServices::from_ports(
            Arc::new(
                crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter::new(),
            ),
            services.planning.clone(),
            services.planning.clone(),
            Arc::new(NoopPlanningWorkerPort),
        ),
    );

    assert!(
        result.notices[0].contains("issue binding"),
        "{:?}",
        result.notices
    );
    let projection =
        SqlitePlanningAuthorityAdapter::load_runtime_projections(&services.workspace).unwrap();
    assert!(
        !projection.slot_leases.contains_key(&lease.slot_id),
        "{:?}",
        result.notices
    );
    assert!(projection.task_dispatch_blocks.is_empty());
}

pub(crate) fn exercise_interrupted_issue_completion() {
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

    let worker_path = std::path::Path::new(&lease.worktree_path);
    fixture.repo.commit_file_in_slot(
        worker_path,
        "committed.txt",
        "worker result",
        "worker result",
    );
    std::fs::write(worker_path.join("flow-result.txt"), "unfinished work").unwrap();
    run_git(worker_path, &["add", "flow-result.txt"]);
    std::fs::write(worker_path.join("untracked.txt"), "untracked work").unwrap();
    services
        .parallel
        .mark_workspace_official_completion_failed_for_lease(
            &lease,
            ParallelModeAgentSessionDetailSnapshot::EPOCH_CLOSED_BEFORE_COMPLETION,
        )
        .unwrap()
        .expect("the matching running lease records the failure");
    drop(services);

    let restarted = fixture.services();
    let runtime = GitParallelModeRuntimeAdapter::new();
    let archive = fixture.repo.pool_root().join(format!(
        ".interrupted-{}-{}",
        lease.slot_id,
        stable_short_hash(&lease.session_key())
    ));
    std::fs::create_dir(&archive).unwrap();
    reconcile_pool_board(restarted.planning.as_ref(), &runtime, &restarted.workspace);
    let blocked =
        SqlitePlanningAuthorityAdapter::load_runtime_projections(&restarted.workspace).unwrap();
    assert_eq!(current_branch(worker_path), lease.branch_name);
    assert!(blocked.slot_leases[&lease.slot_id].same_generation_as(&lease));
    std::fs::remove_dir(&archive).unwrap();

    reconcile_pool_board(restarted.planning.as_ref(), &runtime, &restarted.workspace);
    let projection =
        SqlitePlanningAuthorityAdapter::load_runtime_projections(&restarted.workspace).unwrap();
    assert!(!projection.slot_leases.contains_key(&lease.slot_id));
    assert!(projection.distributor_queue_records.is_empty());
    assert_eq!(current_branch(&archive), lease.branch_name);
    assert_eq!(
        std::fs::read_to_string(archive.join("committed.txt")).unwrap(),
        "worker result"
    );
    assert_eq!(
        std::fs::read_to_string(archive.join("untracked.txt")).unwrap(),
        "untracked work"
    );
    assert_eq!(
        run_command(
            "git",
            ["-C", archive.to_str().unwrap(), "show", ":flow-result.txt"],
            None
        )
        .as_deref(),
        Some("unfinished work")
    );
    assert!(!worker_path.join("committed.txt").exists());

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
    let replacement = restarted
        .parallel
        .acquire_slot_lease(
            &restarted.workspace,
            sample_lease_request(&task_ids[0], "Issue work", "flow-worker", "flow-result"),
        )
        .unwrap();
    assert_eq!(replacement.slot_id, lease.slot_id);
    assert!(!replacement.same_generation_as(&lease));
    assert!(
        restarted
            .parallel
            .mark_workspace_official_completion_failed_for_lease(
                &lease,
                ParallelModeAgentSessionDetailSnapshot::EPOCH_CLOSED_BEFORE_COMPLETION,
            )
            .unwrap()
            .is_none()
    );
    assert_eq!(current_branch(&archive), lease.branch_name);

    // The retry result must be deliverable: the tracked issue may not stay failed.
    fixture
        .complete_worker(&restarted, task_ids[0].clone(), replacement)
        .unwrap();
    restarted.tick(50).unwrap();
    let tracked = restarted
        .store
        .get_issue(&restarted.workspace, &fixture.issue)
        .unwrap()
        .unwrap();
    assert_eq!(
        tracked.state(),
        crate::domain::issue_automation::IssueAutomationState::Running
    );
    assert!(restarted.work().unwrap().unwrap().delivery_granted);
}
