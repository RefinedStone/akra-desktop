use super::test_support::*;
use super::*;
use crate::domain::parallel_mode::{
    ParallelModeAutomationTrigger, ParallelModeDispatchCommandSnapshot,
    ParallelModeDispatchCommandState,
};

fn session_detail(
    lease: &ParallelModeSlotLeaseSnapshot,
    thread_id: Option<String>,
    state_label: &str,
    completion_state_label: &str,
) -> ParallelModeAgentSessionDetailSnapshot {
    ParallelModeAgentSessionDetailSnapshot::new(
        lease.session_key(),
        lease.agent_id.clone(),
        lease.task_id.clone(),
        lease.task_title.clone(),
        lease.slot_id.clone(),
        thread_id,
        lease.worktree_path.clone(),
        lease.branch_name.clone(),
        lease.leased_at.clone(),
        state_label,
        completion_state_label,
        "summary",
        "validation",
        "authority",
        None,
        Vec::new(),
        "2026-05-23T00:00:00Z",
    )
}

fn context_with_runtime_rows(
    leases: Vec<ParallelModeSlotLeaseSnapshot>,
    session_details: Vec<ParallelModeAgentSessionDetailSnapshot>,
    queue_records: Vec<PlanningAuthorityDistributorQueueRecord>,
    dispatch_commands: Vec<ParallelModeDispatchCommandSnapshot>,
) -> PoolRuntimeContext {
    PoolRuntimeContext {
        repo_root: "/tmp/repo".to_string(),
        canonical_repo_root: PathBuf::from("/tmp/repo"),
        pool_root: PathBuf::from("/tmp/repo-akra-worktrees/akra-pool"),
        baseline_head: "abcdef1234567890".to_string(),
        integration_target_proof_is_fresh: false,
        worktree_records: Vec::new(),
        slot_leases: leases
            .into_iter()
            .map(|lease| (lease.slot_id.clone(), lease))
            .collect(),
        invalid_slot_leases: BTreeSet::new(),
        session_details,
        task_dispatch_blocks: Vec::new(),
        distributor_queue_records: queue_records,
        dispatch_commands,
        runtime_events: Vec::new(),
    }
}

fn dispatch_command(
    command_id: &str,
    state: ParallelModeDispatchCommandState,
) -> ParallelModeDispatchCommandSnapshot {
    let mut command = ParallelModeDispatchCommandSnapshot::dispatch_ready_queue(
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
        Some(format!("queue-head-{command_id}")),
        Some(1),
        "2026-05-23T00:00:00Z",
    );
    command.command_id = command_id.to_string();
    command.state = state;
    command.updated_at = "2026-05-23T00:00:00Z".to_string();
    command
}

#[test]
fn slot_git_status_copy_covers_all_dirty_labels_and_readiness_gates() {
    let dirty = SlotGitStatus {
        has_staged: true,
        has_unstaged: true,
        has_untracked: true,
        has_ignored: true,
        has_pending_operation: true,
    };
    let untracked_only = SlotGitStatus {
        has_untracked: true,
        ..Default::default()
    };

    assert_eq!(
        dirty.detail_label(),
        "staged changes, unstaged changes, untracked files, ignored files, git operation/lock metadata"
    );
    assert!(!dirty.is_clean_baseline());
    assert!(!untracked_only.is_clean_baseline());
    assert!(!untracked_only.is_clean_for_frozen_delivery());
    let ignored_only = SlotGitStatus {
        has_ignored: true,
        ..Default::default()
    };
    assert!(!ignored_only.is_clean_baseline());
    assert!(ignored_only.is_clean_for_frozen_delivery());
    assert_eq!(SlotGitStatus::default().detail_label(), "clean");
}

#[test]
fn reset_projection_helpers_deduplicate_sessions_queues_and_disposable_task_ids() {
    let slot_one = lease(
        "slot-1",
        "task-a",
        ParallelModeSlotLeaseState::Leased,
        "2020-01-01T00:00:00Z",
    );
    let slot_two = lease(
        "slot-2",
        " task-b ",
        ParallelModeSlotLeaseState::Running,
        "2020-01-01T00:01:00Z",
    );
    let slot_one_detail = session_detail(&slot_one, None, "assigned", "in_progress");
    let slot_two_detail = session_detail(&slot_two, None, "assigned", "in_progress");
    let context = context_with_runtime_rows(
        vec![slot_one.clone(), slot_two.clone()],
        vec![
            slot_one_detail.clone(),
            slot_one_detail.clone(),
            slot_two_detail.clone(),
        ],
        vec![
            queue_record("queue-1", "slot-1", "task-a"),
            queue_record("queue-1", "slot-1", "task-a"),
            queue_record("queue-2", "slot-2", "task-c"),
        ],
        vec![
            dispatch_command("command-pending", ParallelModeDispatchCommandState::Pending),
            dispatch_command("command-blocked", ParallelModeDispatchCommandState::Blocked),
        ],
    );
    let mut report = reset_report_for_slots(&["slot-1"]);

    collect_reset_projection_keys(&mut report, &context, "slot-1");
    collect_reset_projection_keys(&mut report, &context, "slot-1");

    assert_eq!(report.reset_session_keys, vec![slot_one.session_key()]);
    assert_eq!(report.reset_queue_item_ids, vec!["queue-1"]);
    assert_eq!(report.reset_dispatch_command_ids, vec!["command-pending"]);
    assert_eq!(
        disposable_runtime_task_ids(&context),
        vec!["task-a", "task-b", "task-c"]
    );
}
