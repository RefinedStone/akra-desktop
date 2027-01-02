use std::collections::BTreeMap;

use chrono::{DateTime, Utc};

use super::orchestrator::{ParallelModeDispatchCommandKind, ParallelModePostTurnQueueDecision};
use super::{
    IntegrationAttestation, IntegrationMethod, ParallelModeAgentSessionDetailSnapshot,
    ParallelModeAutomationTrigger, ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot,
    ParallelModeCapabilityState, ParallelModeDispatchBlockReason, ParallelModeDispatchCommandState,
    ParallelModeDispatchOutcome, ParallelModeDispatchTaskCandidate,
    ParallelModeLiveSessionDetailDefaults, ParallelModeOrchestratorState,
    ParallelModeOrchestratorStateMachine, ParallelModePoolResetPolicy, ParallelModePoolResetScope,
    ParallelModePoolSlotCleanupDecision, ParallelModePoolSlotState,
    ParallelModePostTurnQueueSignal, ParallelModeReadinessSnapshot, ParallelModeReadinessState,
    ParallelModeRuntimeEvent, ParallelModeRuntimeEventEntry, ParallelModeRuntimeEventsSnapshot,
    ParallelModeSlotLeaseRequest, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
    ParallelModeSupervisorDetailSnapshot, ParallelModeSupervisorState, PrValidationCatchUpState,
    PrValidationCheckKind, PrValidationCommitSha, PrValidationCompletion,
    PrValidationCompletionBlocker, PrValidationEvent, PrValidationFinding, PrValidationFindingKey,
    PrValidationFindingSource, PrValidationPhase, PrValidationProviderCompletion,
    PrValidationProviderKey, PrValidationRecord, PrValidationRecordKey,
    PrValidationRemediationCorrelation, PrValidationRequiredCheck, PrValidationTarget,
    PrValidationTargetShaSnapshot, PrValidationTerminalReason, PrValidationTransitionRejection,
};
use super::{ParallelModeDeliveryTargetSnapshot, ParallelModeRepositoryVisibility};

// readiness 집계의 최우선 안전 규칙을 고정한다. 하나라도 Blocked가 있으면 다른
// capability가 Ready여도 병렬 실행을 막아 supervisor가 Recover 경로로 갈 수 있어야 한다.
#[test]
fn readiness_derivation_marks_blocked_when_any_blocker_exists() {
    let readiness = ParallelModeReadinessState::derive_from_capabilities(&[
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GitRepository,
            ParallelModeCapabilityState::Ready,
            "ready",
            None,
        ),
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Blocked,
            "planning invalid",
            Some("repair planning".to_string()),
        ),
    ]);

    assert_eq!(readiness, ParallelModeReadinessState::Blocked);
}

// PushRemote는 병렬 모드의 품질을 낮추지만 즉시 중단할 필수 blocker는 아니다.
// 이 테스트는 선택 capability 실패가 전체 상태를 Degraded로만 끌어내리는 계약을 지킨다.
#[test]
fn readiness_derivation_marks_degraded_when_only_optional_capabilities_fail() {
    let readiness = ParallelModeReadinessState::derive_from_capabilities(&[
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GitRepository,
            ParallelModeCapabilityState::Ready,
            "ready",
            None,
        ),
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::PushRemote,
            ParallelModeCapabilityState::Degraded,
            "push unavailable",
            Some("restore auth".to_string()),
        ),
    ]);

    assert_eq!(readiness, ParallelModeReadinessState::Degraded);
}

// Repairing은 곧 Ready가 될 가능성이 있는 중간 상태다. Blocked와 달리 복구 대기
// 신호인 Degraded에 머물러 사용자가 진행 가능성과 위험을 구분하게 한다.
#[test]
fn readiness_derivation_marks_degraded_when_capability_is_repairing() {
    let readiness = ParallelModeReadinessState::derive_from_capabilities(&[
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GitRepository,
            ParallelModeCapabilityState::Ready,
            "ready",
            None,
        ),
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Repairing,
            "repair in progress",
            Some("wait for repair".to_string()),
        ),
    ]);

    assert_eq!(readiness, ParallelModeReadinessState::Degraded);
}

// 모든 필수 capability가 Ready이면 병렬 모드 gate가 열린다. 이 baseline이 있어
// 새 capability를 추가할 때 Ready 경로를 불필요하게 막는 회귀를 바로 잡는다.
#[test]
fn readiness_derivation_marks_ready_when_all_capabilities_are_ready() {
    let readiness = ParallelModeReadinessState::derive_from_capabilities(&[
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GitRepository,
            ParallelModeCapabilityState::Ready,
            "ready",
            None,
        ),
        ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Ready,
            "ready",
            None,
        ),
    ]);

    assert_eq!(readiness, ParallelModeReadinessState::Ready);
}

// Operator-facing labels are shared by TUI badges, summaries, and diagnostics.
// Keep every public readiness/capability enum variant covered so new rows do
// not silently diverge from the compact vocabulary.
#[test]
fn readiness_and_capability_labels_cover_parallel_diagnostics_vocabulary() {
    assert_eq!(ParallelModeReadinessState::Repairing.label(), "repairing");
    assert!(!ParallelModeReadinessState::Repairing.allows_parallel_mode());

    assert_eq!(
        ParallelModeCapabilityKey::GitWorktree.label(),
        "git worktree"
    );
    assert_eq!(ParallelModeCapabilityKey::GhAuth.label(), "gh auth");
    assert_eq!(ParallelModeCapabilityKey::Planning.label(), "planning");
    assert_eq!(
        ParallelModeCapabilityKey::AuthorityStore.label(),
        "authority store"
    );

    assert_eq!(ParallelModeCapabilityState::Repairing.label(), "repairing");
}

#[test]
fn orchestrator_labels_and_parsers_cover_control_plane_vocabulary() {
    assert_eq!(ParallelModePoolResetScope::PoolOnly.label(), "pool_only");
    assert_eq!(
        ParallelModePoolResetScope::PoolOnly.status_detail(),
        "pool-only reset; planning tasks preserved"
    );

    for (state, expected) in [
        (ParallelModeOrchestratorState::Off, "off"),
        (
            ParallelModeOrchestratorState::ReadinessBlocked,
            "readiness_blocked",
        ),
        (
            ParallelModeOrchestratorState::PoolResetting,
            "pool_resetting",
        ),
        (ParallelModeOrchestratorState::Dispatching, "dispatching"),
        (ParallelModeOrchestratorState::Supervising, "supervising"),
        (
            ParallelModeOrchestratorState::IntegrationBlocked,
            "integration_blocked",
        ),
    ] {
        assert_eq!(state.label(), expected);
    }

    assert_eq!(
        ParallelModeDispatchCommandKind::DispatchReadyQueue.label(),
        "dispatch_ready_queue"
    );
    assert_eq!(
        ParallelModeDispatchCommandKind::from_label("dispatch_ready_queue"),
        Some(ParallelModeDispatchCommandKind::DispatchReadyQueue)
    );
    assert_eq!(ParallelModeDispatchCommandKind::from_label("unknown"), None);

    for (state, expected) in [
        (ParallelModeDispatchCommandState::Pending, "pending"),
        (ParallelModeDispatchCommandState::Running, "running"),
        (ParallelModeDispatchCommandState::Completed, "completed"),
        (ParallelModeDispatchCommandState::Blocked, "blocked"),
        (ParallelModeDispatchCommandState::Canceled, "canceled"),
    ] {
        assert_eq!(state.label(), expected);
        assert_eq!(
            ParallelModeDispatchCommandState::from_label(expected),
            Some(state)
        );
    }
    assert_eq!(
        ParallelModeDispatchCommandState::from_label("unknown"),
        None
    );

    assert_eq!(
        ParallelModeDispatchBlockReason::RuntimeAlreadyOwnsTask.label(),
        "runtime_already_owns_task"
    );
}

#[test]
fn pool_slot_state_labels_cover_board_vocabulary() {
    assert_eq!(ParallelModePoolSlotState::Leased.label(), "leased");
    assert_eq!(
        ParallelModePoolSlotState::AwaitingCleanup.label(),
        "awaiting_cleanup"
    );
    assert_eq!(ParallelModePoolSlotState::Missing.label(), "missing");
}

#[test]
fn slot_lease_request_from_task_identity_normalizes_parallel_agent_slug() {
    let request = ParallelModeSlotLeaseRequest::from_task_identity(
        " task-supersession-runtime ",
        "Wire runtime into slot lease lifecycle",
    );

    assert_eq!(request.task_id, "task-supersession-runtime");
    assert_eq!(request.task_title, "Wire runtime into slot lease lifecycle");
    assert_eq!(request.agent_id, "agent-task-supersession-runtime");
    assert_eq!(request.task_slug, "task-supersession-runtime");
}

#[test]
fn slot_lease_request_from_task_identity_falls_back_to_task_title_slug() {
    let request =
        ParallelModeSlotLeaseRequest::from_task_identity(" !!! ", "Wire Runtime Into Slot Lease");

    assert_eq!(request.task_id, "!!!");
    assert_eq!(request.task_title, "Wire Runtime Into Slot Lease");
    assert_eq!(request.agent_id, "agent-wire-runtime-into-slot-lease");
    assert_eq!(request.task_slug, "wire-runtime-into-slot-lease");
}

#[test]
fn slot_lease_request_uses_default_slug_when_task_identity_has_no_words() {
    let request = ParallelModeSlotLeaseRequest::from_task_identity(" !!! ", " ??? ");

    assert_eq!(request.task_slug, "task");
    assert_eq!(request.agent_id, "agent-agent");
}

#[test]
fn slot_lease_request_slug_trims_separator_runs_from_task_id() {
    let request =
        ParallelModeSlotLeaseRequest::from_task_identity(" Task -- Needs Cleanup!!! ", "Fallback");

    assert_eq!(request.task_slug, "task-needs-cleanup");
    assert_eq!(request.agent_id, "agent-task-needs-cleanup");
}

// supervisor 상태는 mode toggle과 readiness gate를 함께 본다. 같은 Blocked
// snapshot이어도 사용자가 병렬 모드를 꺼두면 Recover가 아니라 Prepare에 남아야 한다.
#[test]
fn supervisor_state_recovers_when_enabled_readiness_blocks_parallel_mode() {
    let readiness = ParallelModeReadinessSnapshot::new(
        "/repo",
        ParallelModeReadinessState::Blocked,
        Vec::new(),
        None,
    );

    assert_eq!(
        ParallelModeSupervisorState::derive(true, Some(&readiness)),
        ParallelModeSupervisorState::Recover
    );
    assert_eq!(
        ParallelModeSupervisorState::derive(false, Some(&readiness)),
        ParallelModeSupervisorState::Prepare
    );
}

#[test]
fn control_plane_entry_decision_selects_initial_reset_policy_in_domain() {
    let initial_entry =
        ParallelModeOrchestratorStateMachine::decide_parallel_entry(false, true, true);
    let guarded_reentry =
        ParallelModeOrchestratorStateMachine::decide_parallel_entry(false, true, false);
    let already_enabled =
        ParallelModeOrchestratorStateMachine::decide_parallel_entry(true, true, false);
    let readiness_blocked =
        ParallelModeOrchestratorStateMachine::decide_parallel_entry(false, false, true);

    assert_eq!(
        initial_entry.plan.state,
        ParallelModeOrchestratorState::PoolResetting
    );
    assert_eq!(
        initial_entry.plan.reset_scope,
        Some(ParallelModePoolResetScope::PoolOnly)
    );
    assert_eq!(
        initial_entry.reset_policy,
        Some(ParallelModePoolResetPolicy::ForceDisposable)
    );
    assert_eq!(
        guarded_reentry.reset_policy,
        Some(ParallelModePoolResetPolicy::ProtectLive)
    );
    assert_eq!(
        already_enabled.plan.state,
        ParallelModeOrchestratorState::Supervising
    );
    assert!(already_enabled.reset_policy.is_none());
    assert_eq!(
        readiness_blocked.plan.state,
        ParallelModeOrchestratorState::ReadinessBlocked
    );
    assert!(readiness_blocked.reset_policy.is_none());
}

// parallel entry state machine은 `:parallel`을 off -> on으로 진입할 때만 pool reset을
// 요청한다. reset scope는 pool-only로 고정되어 planning task authority를 건드리지 않는다.
#[test]
fn orchestrator_entry_plan_resets_pool_only_on_off_to_on_entry() {
    let first_entry = ParallelModeOrchestratorStateMachine::plan_parallel_entry(false, true);
    let refresh_entry = ParallelModeOrchestratorStateMachine::plan_parallel_entry(true, true);
    let blocked_entry = ParallelModeOrchestratorStateMachine::plan_parallel_entry(false, false);

    assert_eq!(
        first_entry.state,
        ParallelModeOrchestratorState::PoolResetting
    );
    assert_eq!(
        first_entry.reset_scope,
        Some(ParallelModePoolResetScope::PoolOnly)
    );
    assert_eq!(
        refresh_entry.state,
        ParallelModeOrchestratorState::Supervising
    );
    assert_eq!(refresh_entry.reset_scope, None);
    assert_eq!(
        blocked_entry.state,
        ParallelModeOrchestratorState::ReadinessBlocked
    );
    assert_eq!(blocked_entry.reset_scope, None);
}

#[test]
fn dispatch_outcome_carries_trigger_and_structured_status_inputs() {
    let mut outcome = ParallelModeDispatchOutcome::new(
        ParallelModeAutomationTrigger::MainTurnPostEvaluation,
        "/repo",
        7,
    );
    outcome.idle_slot_count = 2;
    outcome.candidate_task_ids = vec!["task-1".to_string(), "task-2".to_string()];
    outcome.launched_task_ids = vec!["task-1".to_string()];

    assert_eq!(outcome.trigger.label(), "main_turn_post_evaluation");
    assert_eq!(outcome.workspace_directory, "/repo");
    assert_eq!(outcome.epoch_id, 7);
    assert_eq!(outcome.status_detail(), "auto dispatched 1 worker(s)");

    outcome.blocked_reason = Some("no idle slot is available for auto dispatch".to_string());
    outcome.status_copy_input.clear();
    assert_eq!(
        outcome.status_detail(),
        "auto dispatch blocked / no idle slot is available for auto dispatch"
    );
}

#[test]
fn post_turn_queue_continuation_dispatches_from_all_parallel_queue_signals() {
    let auto_follow = ParallelModeOrchestratorStateMachine::post_turn_queue_continuation(
        true,
        Some(ParallelModePostTurnQueueSignal::AutoFollowQueued),
        false,
    );
    let parallel_completion = ParallelModeOrchestratorStateMachine::post_turn_queue_continuation(
        true,
        Some(ParallelModePostTurnQueueSignal::ParallelCompletionFinalized),
        true,
    );

    assert_eq!(
        auto_follow,
        ParallelModePostTurnQueueDecision::Dispatch {
            trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
            consume_auto_follow_prompt: true
        }
    );
    assert_eq!(
        parallel_completion.dispatch_trigger(),
        Some(ParallelModeAutomationTrigger::ParallelOfficialCompletion)
    );
    assert!(!parallel_completion.should_consume_auto_follow_prompt());
}

#[test]
fn post_turn_queue_continuation_ignores_parallel_completion_without_ready_head() {
    let decision = ParallelModeOrchestratorStateMachine::post_turn_queue_continuation(
        true,
        Some(ParallelModePostTurnQueueSignal::ParallelCompletionFinalized),
        false,
    );
    let disabled = ParallelModeOrchestratorStateMachine::post_turn_queue_continuation(
        false,
        Some(ParallelModePostTurnQueueSignal::AutoFollowQueued),
        true,
    );

    assert_eq!(decision, ParallelModePostTurnQueueDecision::NoDispatch);
    assert_eq!(decision.dispatch_trigger(), None);
    assert!(!decision.should_consume_auto_follow_prompt());
    assert_eq!(disabled, ParallelModePostTurnQueueDecision::NoDispatch);
}

#[test]
fn runtime_dispatch_commands_are_emitted_from_central_parallel_events() {
    let commands = ParallelModeOrchestratorStateMachine::runtime_dispatch_commands(
        true,
        ParallelModeRuntimeEvent::ParallelCompletionFinalized,
        true,
        Some("queue-head-42".to_string()),
        Some(7),
        "2026-05-08T00:00:00+00:00",
    );

    assert_eq!(commands.len(), 1);
    let command = &commands[0];
    assert_eq!(command.command_id, "dispatch-ready-queue-queue-head-42");
    assert_eq!(
        command.trigger,
        ParallelModeAutomationTrigger::ParallelOfficialCompletion
    );
    assert_eq!(command.state, ParallelModeDispatchCommandState::Pending);
    assert_eq!(command.epoch_id, Some(7));

    let auto_follow = ParallelModeOrchestratorStateMachine::runtime_dispatch_commands(
        true,
        ParallelModeRuntimeEvent::AutoFollowQueued,
        false,
        None,
        Some(8),
        "2026-05-08T00:00:01+00:00",
    );
    assert_eq!(auto_follow.len(), 1);
    assert_eq!(
        auto_follow[0].trigger,
        ParallelModeAutomationTrigger::MainTurnPostEvaluation
    );
    assert_eq!(auto_follow[0].epoch_id, Some(8));

    for event in [
        ParallelModeRuntimeEvent::TaskIntakeCommitted,
        ParallelModeRuntimeEvent::SlotCapacityAvailable,
    ] {
        let task_intake_commands = ParallelModeOrchestratorStateMachine::runtime_dispatch_commands(
            true,
            event,
            true,
            Some("queue-head-42".to_string()),
            Some(9),
            "2026-05-08T00:00:02+00:00",
        );

        assert_eq!(task_intake_commands.len(), 1);
        assert_eq!(
            task_intake_commands[0].trigger,
            ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
        );
        assert_eq!(task_intake_commands[0].epoch_id, Some(9));
    }
}

#[test]
fn runtime_dispatch_commands_require_mode_and_actionable_head() {
    let disabled = ParallelModeOrchestratorStateMachine::runtime_dispatch_commands(
        false,
        ParallelModeRuntimeEvent::TaskIntakeCommitted,
        true,
        Some("queue-head-42".to_string()),
        None,
        "2026-05-08T00:00:00+00:00",
    );
    let missing_head = ParallelModeOrchestratorStateMachine::runtime_dispatch_commands(
        true,
        ParallelModeRuntimeEvent::ParallelCompletionFinalized,
        false,
        None,
        None,
        "2026-05-08T00:00:00+00:00",
    );
    let mode_disabled = ParallelModeOrchestratorStateMachine::runtime_dispatch_commands(
        true,
        ParallelModeRuntimeEvent::ModeDisabled,
        true,
        Some("queue-head-42".to_string()),
        None,
        "2026-05-08T00:00:00+00:00",
    );

    assert!(disabled.is_empty());
    assert!(missing_head.is_empty());
    assert!(mode_disabled.is_empty());
}

#[test]
fn runtime_events_snapshot_reports_latest_visible_event() {
    let snapshot = ParallelModeRuntimeEventsSnapshot::new(
        vec![ParallelModeRuntimeEventEntry::new(
            7,
            "slot_lease_upsert",
            "slot_lease",
            "slot-1",
            3,
            "runtime slot lease stored / slot: slot-1 / state: running",
            "2026-05-04T10:00:00+00:00",
        )],
        4,
        "no runtime events captured yet",
    );

    assert_eq!(snapshot.visible_count(), 1);
    assert_eq!(
        snapshot.compact_summary(),
        "events 1/4 / latest #7 slot_lease_upsert slot_lease:slot-1"
    );
}

#[test]
fn runtime_events_snapshot_empty_summary_uses_empty_state_copy() {
    let snapshot = ParallelModeRuntimeEventsSnapshot::empty("no runtime events captured yet");

    assert_eq!(snapshot.visible_count(), 0);
    assert_eq!(snapshot.total_event_count, 0);
    assert_eq!(snapshot.latest(), None);
    assert_eq!(
        snapshot.compact_summary(),
        "no runtime events captured yet".to_string()
    );
}

// dispatch eligibility도 같은 state machine이 판단한다. runtime이 이미 소유한 task는
// 중복 실행하지 않고, startup 실패 후 task가 갱신되기 전까지는 같은 실패를 반복하지 않는다.
#[test]
fn orchestrator_dispatch_eligibility_blocks_runtime_and_stale_failed_start_tasks() {
    let runtime_owned =
        ParallelModeOrchestratorStateMachine::dispatch_eligibility(true, None, Some(10));
    let stale_failed_start =
        ParallelModeOrchestratorStateMachine::dispatch_eligibility(false, Some(20), Some(10));
    let changed_after_failure =
        ParallelModeOrchestratorStateMachine::dispatch_eligibility(false, Some(10), Some(20));

    assert_eq!(
        runtime_owned.block_reason,
        Some(ParallelModeDispatchBlockReason::RuntimeAlreadyOwnsTask)
    );
    assert_eq!(
        stale_failed_start.block_reason,
        Some(ParallelModeDispatchBlockReason::StartupFailedUntilTaskChanges)
    );
    assert!(changed_after_failure.is_dispatchable());
}

// dispatch 후보 선정은 capacity, 이미 처리 중인 task, startup 실패 차단을 함께 판단한다.
// capacity는 exclusion 뒤에 적용되어야 앞쪽 task가 제외되어도 뒤쪽 ready task가 idle slot을 채운다.
#[test]
fn orchestrator_dispatch_selection_applies_capacity_after_exclusion() {
    let selection = ParallelModeOrchestratorStateMachine::select_dispatch_candidates(
        2,
        usize::MAX,
        vec!["task-1".to_string()],
        &BTreeMap::from([("task-2".to_string(), 20)]),
        vec![
            ParallelModeDispatchTaskCandidate::new("task-1", Some(10)),
            ParallelModeDispatchTaskCandidate::new("task-2", Some(10)),
            ParallelModeDispatchTaskCandidate::new("task-3", Some(10)),
            ParallelModeDispatchTaskCandidate::new("task-4", Some(10)),
        ],
    );

    assert_eq!(selection.dispatch_capacity, 2);
    assert_eq!(selection.excluded_task_ids, vec!["task-1", "task-2"]);
    assert_eq!(selection.selected_task_ids, vec!["task-3", "task-4"]);
}

#[test]
fn orchestrator_dispatch_selection_reopens_failed_start_task_after_task_update() {
    let selection = ParallelModeOrchestratorStateMachine::select_dispatch_candidates(
        1,
        usize::MAX,
        Vec::new(),
        &BTreeMap::from([("task-1".to_string(), 10)]),
        vec![ParallelModeDispatchTaskCandidate::new("task-1", Some(20))],
    );

    assert!(selection.excluded_task_ids.is_empty());
    assert_eq!(selection.selected_task_ids, vec!["task-1"]);
}

// roster projection은 lease 생명주기와 runtime detail을 합쳐 TUI 목록을 만든다.
// Running lease의 후속 pipeline label은 runtime detail이 우선하고, Leased/Cleanup은
// 도메인 기본 label과 duration fallback을 유지하는 정렬 규칙을 검증한다.
#[test]
fn roster_projection_sorts_active_leases_and_applies_runtime_detail_overrides() {
    let running = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Running,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );
    let leased = lease(
        "slot-2",
        "task-2",
        "Task Two",
        "agent-2",
        ParallelModeSlotLeaseState::Leased,
        "2026-01-01T00:10:00Z",
        None,
    );
    let cleanup = lease(
        "slot-3",
        "task-3",
        "Task Three",
        "agent-3",
        ParallelModeSlotLeaseState::CleanupPending,
        "2026-01-01T00:20:00Z",
        Some("2026-01-01T00:25:00Z"),
    );
    let detail = session_detail(
        &running,
        "commit_ready",
        "official ledger refresh accepted the completion report",
    );
    let duration_labels = BTreeMap::from([(running.session_key(), "7m".to_string())]);

    // 입력 순서를 cleanup, leased, running으로 흔들어 selection_priority가 실제
    // 화면 순서를 결정한다는 점을 드러낸다.
    let roster = super::ParallelModeAgentRosterSnapshot::project_from_leases(
        vec![cleanup, leased, running],
        &[detail],
        true,
        &duration_labels,
    );

    assert_eq!(roster.active_count(), 3);
    assert_eq!(
        roster.empty_state,
        "no agent sessions launched in this slice"
    );
    assert_eq!(roster.entries[0].slot_id, "slot-1");
    let running_identity = roster.entries[0]
        .lease_identity
        .as_ref()
        .expect("live roster entry should preserve typed lease identity");
    assert_eq!(running_identity.task_id, "task-1");
    assert_eq!(running_identity.session_key, "slot-1@2026-01-01T00:00:00Z");
    assert_eq!(running_identity.lease_generation, None);
    assert_eq!(roster.entries[0].state_label, "commit_ready");
    assert_eq!(roster.entries[0].duration_label, "official");
    assert_eq!(
        roster.entries[0].latest_summary,
        "official ledger refresh accepted the completion report"
    );
    assert_eq!(roster.entries[1].slot_id, "slot-2");
    assert_eq!(roster.entries[1].state_label, "starting");
    assert_eq!(roster.entries[1].duration_label, "launch pending");
    assert_eq!(roster.entries[2].slot_id, "slot-3");
    assert_eq!(roster.entries[2].state_label, "cleanup_pending");
    assert_eq!(roster.entries[2].duration_label, "complete");
}

// failed detail은 operator가 원인과 slot 상태를 볼 수 있도록 roster row에는 남긴다.
// 다만 더 이상 실행 중인 worker가 아니므로 header의 active count와 live pulse에서는 제외되어야 한다.
#[test]
fn roster_active_count_excludes_failed_runtime_detail_rows() {
    let failed_running = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Running,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );
    let detail = session_detail(
        &failed_running,
        "failed",
        "official completion refresh failed",
    );

    let roster = super::ParallelModeAgentRosterSnapshot::project_from_leases(
        vec![failed_running],
        &[detail],
        true,
        &BTreeMap::new(),
    );

    assert_eq!(roster.entries.len(), 1);
    assert_eq!(roster.active_count(), 0);
    assert_eq!(roster.compact_summary(), "0 active");
    assert_eq!(roster.entries[0].state_label, "failed");
    assert_eq!(roster.entries[0].duration_label, "blocked");
    assert_eq!(
        roster.entries[0].latest_summary,
        "official completion refresh failed"
    );
}

// stale ledger refresh recovery는 실제 작업 실패가 아니지만, 더 이상 live worker도 아니다.
// row는 남기고 active count에서는 제외해 로딩이 다시 살아나지 않게 한다.
#[test]
fn roster_active_count_excludes_official_refresh_recovery_rows() {
    let stale_running = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Running,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );
    let detail = session_detail(
        &stale_running,
        "official_refresh_recovery_needed",
        "official completion refresh needs recovery",
    );

    let roster = super::ParallelModeAgentRosterSnapshot::project_from_leases(
        vec![stale_running],
        &[detail],
        true,
        &BTreeMap::new(),
    );

    assert_eq!(roster.entries.len(), 1);
    assert_eq!(roster.active_count(), 0);
    assert_eq!(
        roster.entries[0].state_label,
        "official_refresh_recovery_needed"
    );
    assert_eq!(roster.entries[0].duration_label, "recovery needed");
}

// live detail은 저장된 agent history가 비어 있거나 일부 필드를 잃어도 lease에서
// 화면에 필요한 최소 runtime 정보를 복원한다. CleanupPending은 완료된 branch가
// slot cleanup만 기다린다는 distributor 설명까지 채워야 한다.
#[test]
fn live_detail_enrichment_fills_missing_runtime_fields_from_lease() {
    let cleanup = lease(
        "slot-3",
        "task-3",
        "Task Three",
        "agent-3",
        ParallelModeSlotLeaseState::CleanupPending,
        "2026-01-01T00:20:00Z",
        Some("2026-01-01T00:25:00Z"),
    );
    let mut detail = session_detail(&cleanup, "running", "");
    // 실제 ledger나 세션 기록이 부분적으로 비어 들어오는 상황을 만든다.
    // fallback이 lease와 defaults에서 채워지는지 확인하려는 의도다.
    detail.validation_summary.clear();
    detail.authority_refresh_outcome.clear();
    detail.updated_at.clear();

    let enriched = ParallelModeAgentSessionDetailSnapshot::live_for_lease(
        &cleanup,
        Some(detail),
        live_defaults(),
    );

    assert_eq!(enriched.session_key, cleanup.session_key());
    assert_eq!(enriched.state_label, "cleanup_pending");
    assert_eq!(enriched.completion_state_label, "merged");
    assert_eq!(
        enriched.latest_summary,
        "agent session reported completion and slot cleanup is pending"
    );
    assert_eq!(enriched.validation_summary, "validation unavailable");
    assert_eq!(enriched.authority_refresh_outcome, "authority unavailable");
    assert_eq!(
        enriched.distributor_outcome.as_deref(),
        Some("branch is merged into prerelease and the slot is awaiting cleanup")
    );
    assert_eq!(enriched.updated_at, "2026-01-01T00:25:00Z");
    assert_eq!(
        cleanup.runtime_state_override(&session_detail(&cleanup, "failed", "cleanup failed")),
        Some(super::ParallelModeAgentRosterState::Failed)
    );
}

// plan 18 K4-2: roster 의 상태는 정해진 값이다. lease 상태 셋과, 일을 마친 뒤의 전달 단계가 그 값이다. 전달 단계의
// 이름은 session detail 의 이름과 같아야 한다. 이름이 어긋나면 그 단계가 조용히 lease 상태로 보인다.
#[test]
fn the_roster_state_is_a_closed_set_with_the_names_the_roster_already_shows() {
    use super::agent_session::{roster_state, roster_state_label};
    use super::{ParallelModeAgentRosterEntry, ParallelModeAgentRosterState as State};
    let lease_in = |state| {
        lease(
            "slot-1",
            "task-1",
            "Task One",
            "agent-1",
            state,
            "2026-01-01T00:00:00Z",
            Some("2026-01-01T00:05:00Z"),
        )
    };
    for (lease_state, expected) in [
        (ParallelModeSlotLeaseState::Leased, State::Starting),
        (ParallelModeSlotLeaseState::Running, State::Running),
        (
            ParallelModeSlotLeaseState::CleanupPending,
            State::CleanupPending,
        ),
    ] {
        let lease = lease_in(lease_state);
        assert_eq!(roster_state(&lease, None), expected);
        assert_eq!(roster_state_label(&lease, None), expected.name());
    }
    // 도는 lease 는 detail 이 알린 전달 단계를 보인다. 그 이름마다 같은 이름의 상태가 있다.
    let running = lease_in(ParallelModeSlotLeaseState::Running);
    for label in [
        "reported_complete",
        "ledger_refreshing",
        "commit_ready",
        "merge_queued",
        "pushing",
        "pr_pending",
        "merge_pending",
        "integrating",
        "official_refresh_recovery_needed",
        "failed",
    ] {
        let detail = session_detail(&running, label, "");
        assert_eq!(
            running.runtime_state_override(&detail).map(State::name),
            Some(label),
            "the lease should show the delivery stage"
        );
        assert_eq!(roster_state_label(&running, Some(&detail)), label);
    }
    // 전달 단계는 lease 상태 셋을 뺀 나머지이다. 위의 열 개가 그 전부이다.
    assert_eq!(
        State::ALL
            .iter()
            .filter(|state| state.is_delivery_stage())
            .count(),
        10
    );
    // cleanup 을 기다리는 lease 는 두 단계만 보인다. 임대만 된 lease 는 덮지 않는다.
    let cleanup = lease_in(ParallelModeSlotLeaseState::CleanupPending);
    let shown_in_cleanup = State::ALL
        .iter()
        .filter(|state| {
            cleanup
                .runtime_state_override(&session_detail(&cleanup, state.name(), ""))
                .is_some()
        })
        .map(|state| state.name())
        .collect::<Vec<_>>();
    assert_eq!(
        shown_in_cleanup,
        ["official_refresh_recovery_needed", "failed"]
    );
    let leased = lease_in(ParallelModeSlotLeaseState::Leased);
    assert_eq!(
        leased.runtime_state_override(&session_detail(&leased, "failed", "")),
        None
    );
    // detail 의 다른 이름은 roster 의 상태가 아니다. lease 상태를 보인다.
    let detail = session_detail(&running, "in_progress", "");
    assert_eq!(roster_state(&running, Some(&detail)), State::Running);
    // 손으로 만든 행의 이름이 roster 의 이름이 아니면 상태가 없다.
    let row = |label: &str| ParallelModeAgentRosterEntry::new("a", "t", "s", "b", label, "", "");
    assert_eq!(row("pr_pending").state(), Some(State::PrPending));
    assert_eq!(row("review").state(), None);
    assert_eq!(State::ALL.len(), 13);
}

// runtime detail 선택은 현재 queue head가 가장 강한 신호다. queue head가 없으면
// active lease, 둘 다 없으면 history로 내려가 supervisor detail panel이 비지 않게 한다.
#[test]
fn runtime_detail_selection_prefers_active_queue_head_then_active_lease_then_history() {
    let running = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Running,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );
    let leased = lease(
        "slot-2",
        "task-2",
        "Task Two",
        "agent-2",
        ParallelModeSlotLeaseState::Leased,
        "2026-01-01T00:10:00Z",
        None,
    );
    let history = vec![session_detail(
        &running,
        "running",
        "agent session entered the running state",
    )];

    let queue_selected = ParallelModeAgentSessionDetailSnapshot::select_runtime_detail(
        &[running.clone(), leased.clone()],
        &history,
        Some(leased.session_key().as_str()),
        live_defaults(),
    )
    .expect("active queue lease should produce live detail");
    assert_eq!(queue_selected.slot_id, "slot-2");
    assert_eq!(queue_selected.state_label, "assigned");

    // queue head가 없을 때는 roster 정렬에서 가장 우선인 active lease가 detail 주인이 된다.
    let lease_selected = ParallelModeAgentSessionDetailSnapshot::select_runtime_detail(
        &[leased, running],
        &history,
        None,
        live_defaults(),
    )
    .expect("active lease should produce live detail");
    assert_eq!(lease_selected.slot_id, "slot-1");
    assert_eq!(lease_selected.state_label, "running");

    // active lease가 전혀 없어도 마지막 history가 있으면 supervisor detail은
    // 최근 완료/실패 맥락을 계속 보여준다.
    let history_selected = ParallelModeAgentSessionDetailSnapshot::select_runtime_detail(
        &[],
        &history,
        None,
        live_defaults(),
    )
    .expect("history fallback should be selected");
    assert_eq!(history_selected.slot_id, "slot-1");
}

#[test]
fn runtime_detail_selection_keeps_active_queue_history_and_starting_detail_paths() {
    let leased = lease(
        "slot-2",
        "task-2",
        "Task Two",
        "agent-2",
        ParallelModeSlotLeaseState::Leased,
        "2026-01-01T00:10:00Z",
        None,
    );
    let history_detail = session_detail(
        &leased,
        "assigned",
        "agent thread was prepared for execution",
    );

    let live_selected = ParallelModeAgentSessionDetailSnapshot::select_runtime_detail(
        std::slice::from_ref(&leased),
        std::slice::from_ref(&history_detail),
        Some(leased.session_key().as_str()),
        live_defaults(),
    )
    .expect("active queue live lease should be selected");
    assert_eq!(live_selected.state_label, "starting");
    assert_eq!(
        live_selected.latest_summary,
        "agent thread was prepared for execution"
    );

    let history_selected = ParallelModeAgentSessionDetailSnapshot::select_runtime_detail(
        &[],
        std::slice::from_ref(&history_detail),
        Some(leased.session_key().as_str()),
        live_defaults(),
    )
    .expect("active queue history detail should be selected without a live lease");
    assert_eq!(history_selected.session_key, leased.session_key());
}

#[test]
fn running_roster_entry_uses_runtime_summary_fallback_when_detail_is_absent() {
    let running = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Running,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );

    let roster = super::ParallelModeAgentRosterSnapshot::project_from_leases(
        vec![running],
        &[],
        true,
        &BTreeMap::new(),
    );

    assert_eq!(roster.entries[0].state_label, "running");
    assert_eq!(
        roster.entries[0].latest_summary,
        "agent session is active in the leased slot"
    );
}

#[test]
fn agent_roster_duration_labels_cover_pipeline_state_vocabulary() {
    let states = [
        ("reported_complete", "reported"),
        ("ledger_refreshing", "refreshing"),
        ("pushing", "pushing"),
        ("pr_pending", "pr pending"),
        ("merge_pending", "merge pending"),
        ("integrating", "integrating"),
    ];

    for (state_label, expected_duration) in states {
        let running = lease(
            "slot-1",
            "task-1",
            "Task One",
            "agent-1",
            ParallelModeSlotLeaseState::Running,
            "2026-01-01T00:00:00Z",
            Some("2026-01-01T00:05:00Z"),
        );
        let detail = session_detail(&running, state_label, "pipeline state projected");

        let roster = super::ParallelModeAgentRosterSnapshot::project_from_leases(
            vec![running],
            std::slice::from_ref(&detail),
            true,
            &BTreeMap::new(),
        );

        assert_eq!(roster.entries[0].duration_label, expected_duration);
    }
}

#[test]
fn runtime_detail_selection_uses_slot_id_tie_breaker_for_equal_priority_leases() {
    let slot_one = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Running,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );
    let slot_two = lease(
        "slot-2",
        "task-2",
        "Task Two",
        "agent-2",
        ParallelModeSlotLeaseState::Running,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );

    let selected = ParallelModeAgentSessionDetailSnapshot::select_runtime_detail(
        &[slot_one, slot_two],
        &[],
        None,
        live_defaults(),
    )
    .expect("equal-priority leases should still select a stable detail");

    assert_eq!(selected.slot_id, "slot-1");
}

// cleanup decision은 branch 통합 여부를 slot 반환의 마지막 gate로 삼는다.
// Running lease는 worktree가 clean이어도 건드리지 않고, lease가 사라진 잔여물은
// clean+integrated가 모두 참일 때만 자동 청소 후보가 된다.
#[test]
fn pool_slot_cleanup_decision_respects_lease_state_and_branch_integration() {
    assert!(
        ParallelModePoolSlotCleanupDecision::new(
            Some(ParallelModeSlotLeaseState::CleanupPending),
            false,
            true
        )
        .is_cleanup_ready()
    );
    assert!(
        !ParallelModePoolSlotCleanupDecision::new(
            Some(ParallelModeSlotLeaseState::Running),
            true,
            true
        )
        .is_cleanup_ready()
    );
    assert!(ParallelModePoolSlotCleanupDecision::new(None, true, true).is_cleanup_ready());
    assert!(!ParallelModePoolSlotCleanupDecision::new(None, false, true).is_cleanup_ready());
    assert!(!ParallelModePoolSlotCleanupDecision::new(None, true, false).is_cleanup_ready());
}

// board row projection은 lease 생명주기를 TUI slot 상태로 바꾸는 단일 경계다.
// CleanupPending lease는 AwaitingCleanup slot으로 보이고 owner label은 agent/task 조합이다.
#[test]
fn pool_slot_snapshot_projects_lease_state_to_pool_slot_state() {
    let lease = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::CleanupPending,
        "2026-01-01T00:00:00Z",
        Some("2026-01-01T00:05:00Z"),
    );

    let slot = super::ParallelModePoolSlotSnapshot::from_lease(
        "slot-1",
        lease.branch_name.as_str(),
        "slot-1 / clean",
        &lease,
    );

    assert_eq!(slot.state, ParallelModePoolSlotState::AwaitingCleanup);
    assert_eq!(slot.owner_label, "agent-1 / task-1");
    let owner = slot
        .owner_identity
        .expect("lease-backed slot must preserve typed owner identity");
    assert_eq!(owner.agent_id, "agent-1");
    assert_eq!(owner.task_id, "task-1");
    assert_eq!(owner.session_key, lease.session_key());
    assert_eq!(owner.lease_generation, lease.lease_generation);
}

#[test]
fn pool_board_compact_summary_lists_all_non_idle_pressure_states() {
    let snapshot = super::ParallelModePoolBoardSnapshot::new(
        7,
        "/repo/.akra-worktrees",
        "ready",
        vec![
            super::ParallelModePoolSlotSnapshot::new(
                "slot-1",
                ParallelModePoolSlotState::Idle,
                "prerelease",
                "slot-1",
                "idle",
            ),
            super::ParallelModePoolSlotSnapshot::new(
                "slot-2",
                ParallelModePoolSlotState::Leased,
                "akra-agent/slot-2/task-2",
                "slot-2",
                "agent-2 / task-2",
            ),
            super::ParallelModePoolSlotSnapshot::new(
                "slot-3",
                ParallelModePoolSlotState::Running,
                "akra-agent/slot-3/task-3",
                "slot-3",
                "agent-3 / task-3",
            ),
            super::ParallelModePoolSlotSnapshot::new(
                "slot-4",
                ParallelModePoolSlotState::AwaitingCleanup,
                "akra-agent/slot-4/task-4",
                "slot-4",
                "agent-4 / task-4",
            ),
            super::ParallelModePoolSlotSnapshot::new(
                "slot-5",
                ParallelModePoolSlotState::Blocked,
                "akra-agent/slot-5/task-5",
                "slot-5",
                "blocked",
            ),
            super::ParallelModePoolSlotSnapshot::new(
                "slot-6",
                ParallelModePoolSlotState::Missing,
                "akra-agent/slot-6/task-6",
                "slot-6",
                "missing",
            ),
            super::ParallelModePoolSlotSnapshot::new(
                "slot-7",
                ParallelModePoolSlotState::Unavailable,
                "akra-agent/slot-7/task-7",
                "slot-7",
                "unavailable",
            ),
        ],
    );

    assert_eq!(
        snapshot.compact_summary(),
        "idle 1/7 / leased 1 / running 1 / cleanup 1 / blocked 1 / missing 1 / unavailable 1"
    );
}

#[test]
fn lease_generation_distinguishes_identical_reallocations() {
    let first = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Leased,
        "2026-07-10T12:00:00Z",
        None,
    )
    .with_lease_generation("1111111111111111111111111111111111111111111111111111111111111111");
    let second = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Leased,
        "2026-07-10T12:00:00Z",
        None,
    )
    .with_lease_generation("2222222222222222222222222222222222222222222222222222222222222222");
    let legacy = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Leased,
        "2026-07-10T12:00:00Z",
        None,
    );

    assert_ne!(first.session_key(), second.session_key());
    assert_eq!(legacy.session_key(), "slot-1@2026-07-10T12:00:00Z");
}

#[test]
fn lease_generation_deserialization_accepts_legacy_none_and_rejects_malformed_values() {
    let legacy = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Leased,
        "2026-07-10T12:00:00Z",
        None,
    );
    let legacy_json = serde_json::to_value(&legacy).expect("legacy lease should serialize");
    assert!(
        serde_json::from_value::<ParallelModeSlotLeaseSnapshot>(legacy_json)
            .expect("missing generation should remain legacy-compatible")
            .has_valid_lease_generation()
    );

    for malformed in [
        "short",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg",
    ] {
        let mut value = serde_json::to_value(&legacy).expect("lease should serialize");
        value["lease_generation"] = serde_json::Value::String(malformed.to_string());
        let error = serde_json::from_value::<ParallelModeSlotLeaseSnapshot>(value)
            .expect_err("malformed persisted generation must fail closed");
        assert!(error.to_string().contains("64 lowercase hexadecimal"));
    }
}

#[test]
fn supervisor_detail_lane_sessions_are_sorted_deduplicated_and_exactly_joined() {
    let first_lease = lease(
        "slot-1",
        "task-1",
        "Task One",
        "agent-1",
        ParallelModeSlotLeaseState::Running,
        "2026-07-10T12:00:00Z",
        Some("2026-07-10T12:01:00Z"),
    );
    let second_lease = lease(
        "slot-2",
        "task-2",
        "Task Two",
        "agent-2",
        ParallelModeSlotLeaseState::Running,
        "2026-07-10T12:02:00Z",
        Some("2026-07-10T12:03:00Z"),
    );
    let first = session_detail(&first_lease, "running", "first active lane");
    let second = session_detail(&second_lease, "commit_ready", "second delivery lane");
    let snapshot =
        ParallelModeSupervisorDetailSnapshot::new(Some(second.clone()), "no selected detail")
            .with_lane_sessions(vec![second.clone(), first.clone(), first]);

    assert_eq!(
        snapshot
            .lane_sessions
            .iter()
            .map(|detail| detail.slot_id.as_str())
            .collect::<Vec<_>>(),
        vec!["slot-1", "slot-2"]
    );
}

#[test]
fn pr_validation_legal_transitions_preserve_immutable_identity_and_correlation() {
    let registered = validation_record();
    let finding = finding("review", "event-7", "review requested a change");
    let correlation = PrValidationRemediationCorrelation::new(
        finding.key().clone(),
        PrValidationRecordKey::new("unit-remediation-7").unwrap(),
    );

    let observing = registered
        .transition(PrValidationEvent::BeginPreMergeObservation)
        .unwrap();
    let with_finding = observing
        .transition(PrValidationEvent::FindingObserved(finding.clone()))
        .unwrap();
    let queued = with_finding
        .transition(PrValidationEvent::RemediationQueued(correlation.clone()))
        .unwrap();
    let running = queued
        .transition(PrValidationEvent::RemediationStarted {
            finding_key: finding.key().clone(),
        })
        .unwrap();
    let resumed = running
        .transition(PrValidationEvent::RemediationCompleted {
            finding_key: finding.key().clone(),
        })
        .unwrap();

    assert_eq!(registered.phase(), PrValidationPhase::Registered);
    assert_eq!(observing.phase(), PrValidationPhase::PreMergeObservation);
    assert_eq!(queued.phase(), PrValidationPhase::RemediationQueued);
    assert_eq!(running.phase(), PrValidationPhase::RemediationRunning);
    assert_eq!(resumed.phase(), PrValidationPhase::PreMergeObservation);
    assert_eq!(resumed.key(), registered.key());
    assert_eq!(resumed.target(), registered.target());
    assert_eq!(resumed.remediation_for(finding.key()), Some(&correlation));
}

#[test]
fn pr_validation_duplicate_and_reordered_findings_have_stable_identity() {
    let review = finding("review", "event-7", "first body");
    let edited_review = finding("review", "event-7", "edited body");
    let check = finding("check_run", "event-9", "failed check");
    assert_eq!(review.key(), edited_review.key());

    let forward = observing_validation_record()
        .transition(PrValidationEvent::FindingObserved(review.clone()))
        .unwrap()
        .transition(PrValidationEvent::FindingObserved(check.clone()))
        .unwrap()
        .transition(PrValidationEvent::FindingObserved(edited_review))
        .unwrap();
    let reversed = observing_validation_record()
        .transition(PrValidationEvent::FindingObserved(check))
        .unwrap()
        .transition(PrValidationEvent::FindingObserved(review))
        .unwrap();

    assert_eq!(forward.finding_keys(), reversed.finding_keys());
    assert_eq!(forward.finding_keys().len(), 2);
}

#[test]
fn pr_validation_sha_change_resets_completion_and_rejects_stale_evidence() {
    let old_completion = complete_validation("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let new_target = PrValidationTargetShaSnapshot::new(
        sha("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        sha("2222222222222222222222222222222222222222"),
    );
    let changed = observing_validation_record()
        .transition(PrValidationEvent::TargetShaChanged(new_target.clone()))
        .unwrap();

    assert_eq!(changed.target_shas(), &new_target);
    assert_eq!(changed.phase(), PrValidationPhase::PreMergeObservation);
    assert_eq!(
        changed.transition(PrValidationEvent::Settle(old_completion)),
        Err(PrValidationTransitionRejection::TargetShaMismatch {
            expected: new_target.source_sha().clone(),
            observed: sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        })
    );
}

#[test]
fn pr_validation_attestation_owns_post_merge_identity_and_rejects_conflicts() {
    let integrated_at = DateTime::parse_from_rfc3339("2026-08-10T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let evidence_sha = sha("cccccccccccccccccccccccccccccccccccccccc");
    let attestation = IntegrationAttestation::new(
        IntegrationMethod::DistributorCherryPick,
        sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        Some(sha("1111111111111111111111111111111111111111")),
        evidence_sha.clone(),
        Some(42),
        None,
        integrated_at,
        integrated_at,
    )
    .unwrap();
    let integrated = validation_record()
        .transition(PrValidationEvent::IntegrationAttested(attestation.clone()))
        .unwrap();

    assert_eq!(integrated.phase(), PrValidationPhase::PostMergeObservation);
    assert_eq!(integrated.integration_attestation(), Some(&attestation));
    assert_eq!(integrated.evidence_sha(), Some(&evidence_sha));
    assert_eq!(
        integrated
            .clone()
            .transition(PrValidationEvent::IntegrationAttested(attestation))
            .unwrap(),
        integrated,
        "replayed remote verification must be idempotent"
    );

    let github_conflict = IntegrationAttestation::new(
        IntegrationMethod::GithubRebaseMerge,
        sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        Some(sha("1111111111111111111111111111111111111111")),
        evidence_sha.clone(),
        Some(42),
        Some(evidence_sha),
        integrated_at,
        integrated_at,
    )
    .unwrap();
    assert!(matches!(
        integrated.transition(PrValidationEvent::IntegrationAttested(github_conflict)),
        Err(PrValidationTransitionRejection::IntegrationAuthorityConflict { .. })
    ));
}

#[test]
fn pr_validation_attestation_rejects_wrong_source_and_remote_time_order() {
    let integrated_at = DateTime::parse_from_rfc3339("2026-08-10T00:00:02Z")
        .unwrap()
        .with_timezone(&Utc);
    let verified_at = DateTime::parse_from_rfc3339("2026-08-10T00:00:01Z")
        .unwrap()
        .with_timezone(&Utc);
    assert!(
        IntegrationAttestation::new(
            IntegrationMethod::DistributorCherryPick,
            sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            None,
            sha("cccccccccccccccccccccccccccccccccccccccc"),
            Some(42),
            None,
            integrated_at,
            verified_at,
        )
        .is_err()
    );

    let wrong_source = IntegrationAttestation::new(
        IntegrationMethod::DistributorCherryPick,
        sha("dddddddddddddddddddddddddddddddddddddddd"),
        None,
        sha("cccccccccccccccccccccccccccccccccccccccc"),
        Some(42),
        None,
        verified_at,
        verified_at,
    )
    .unwrap();
    assert!(matches!(
        validation_record().transition(PrValidationEvent::IntegrationAttested(wrong_source)),
        Err(PrValidationTransitionRejection::IntegrationSourceShaMismatch { .. })
    ));
}

#[test]
fn pr_validation_completion_predicate_reports_every_incomplete_branch() {
    let target_sha = sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let pending_provider = PrValidationProviderKey::new("code-review").unwrap();
    let watchable_provider = PrValidationProviderKey::new("external-review").unwrap();
    let pending_check =
        PrValidationRequiredCheck::new(PrValidationCheckKind::CheckRun, "cargo-test", false)
            .unwrap();
    let completion = PrValidationCompletion::new(
        target_sha,
        vec![
            PrValidationProviderCompletion::pending(pending_provider.clone()),
            PrValidationProviderCompletion::watchable(watchable_provider.clone()),
        ],
        vec![pending_check.clone()],
        PrValidationCatchUpState::NotObserved,
    );

    assert_eq!(
        completion.blockers(),
        vec![
            PrValidationCompletionBlocker::ProviderNotTerminal(pending_provider),
            PrValidationCompletionBlocker::RequiredCheckNotSuccessful(pending_check.key().clone()),
            PrValidationCompletionBlocker::FinalCatchUpNotObserved,
        ]
    );
    assert!(completion.has_watchable_providers());

    let unseen = PrValidationCompletion::new(
        sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        vec![],
        vec![],
        PrValidationCatchUpState::UnseenRelevantEvents,
    );
    assert_eq!(
        unseen.blockers(),
        vec![PrValidationCompletionBlocker::FinalCatchUpHasUnseenRelevantEvents]
    );
    assert!(!unseen.is_complete());
}

#[test]
fn pr_validation_settle_requires_post_merge_and_complete_sha_bound_evidence() {
    let merge_sha = sha("cccccccccccccccccccccccccccccccccccccccc");
    let post_merge = observing_validation_record()
        .transition(PrValidationEvent::MergeObserved(merge_sha.clone()))
        .unwrap()
        .transition(PrValidationEvent::BeginPostMergeObservation)
        .unwrap();
    let unfinished = PrValidationCompletion::new(
        merge_sha.clone(),
        vec![PrValidationProviderCompletion::pending(
            PrValidationProviderKey::new("code-review").unwrap(),
        )],
        vec![],
        PrValidationCatchUpState::NoUnseenRelevantEvents,
    );

    assert!(matches!(
        post_merge
            .clone()
            .transition(PrValidationEvent::Settle(unfinished)),
        Err(PrValidationTransitionRejection::CompletionIncomplete(_))
    ));

    let settled = post_merge
        .transition(PrValidationEvent::Settle(complete_validation(
            merge_sha.as_str(),
        )))
        .unwrap();
    assert_eq!(settled.phase(), PrValidationPhase::Settled);
    assert_eq!(
        settled.terminal_reason(),
        Some(&PrValidationTerminalReason::AllConfiguredSourcesComplete)
    );
}

#[test]
fn pr_validation_invalid_transitions_are_typed_and_never_panic() {
    let registered = validation_record();
    let rejection = registered
        .transition(PrValidationEvent::BeginPostMergeObservation)
        .unwrap_err();

    assert_eq!(
        rejection,
        PrValidationTransitionRejection::InvalidTransition {
            phase: PrValidationPhase::Registered,
            event: "begin_post_merge_observation",
        }
    );
}

fn validation_record() -> PrValidationRecord {
    PrValidationRecord::register(
        PrValidationRecordKey::new("unit-42").unwrap(),
        PrValidationTarget::new("Owner/Repository", 42).unwrap(),
        PrValidationTargetShaSnapshot::new(
            sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            sha("1111111111111111111111111111111111111111"),
        ),
    )
}

fn observing_validation_record() -> PrValidationRecord {
    validation_record()
        .transition(PrValidationEvent::BeginPreMergeObservation)
        .unwrap()
}

fn finding(source: &str, event_id: &str, summary: &str) -> PrValidationFinding {
    PrValidationFinding::new(
        PrValidationFindingKey::new(PrValidationFindingSource::new(source).unwrap(), event_id)
            .unwrap(),
        sha("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        summary,
    )
    .unwrap()
}

fn complete_validation(target_sha: &str) -> PrValidationCompletion {
    PrValidationCompletion::new(
        sha(target_sha),
        vec![PrValidationProviderCompletion::terminal(
            PrValidationProviderKey::new("code-review").unwrap(),
        )],
        vec![
            PrValidationRequiredCheck::new(PrValidationCheckKind::CheckRun, "cargo-test", true)
                .unwrap(),
            PrValidationRequiredCheck::new(
                PrValidationCheckKind::WorkflowRun,
                "native-validation",
                true,
            )
            .unwrap(),
        ],
        PrValidationCatchUpState::NoUnseenRelevantEvents,
    )
}

fn sha(value: &str) -> PrValidationCommitSha {
    PrValidationCommitSha::new(value).unwrap()
}

// 테스트 fixture lease는 실제 pool allocation이 만드는 branch/worktree naming을 축약한다.
// session_key, owner label, runtime fallback이 같은 데이터 모양을 전제로 동작한다.
fn lease(
    slot_id: &str,
    task_id: &str,
    task_title: &str,
    agent_id: &str,
    state: ParallelModeSlotLeaseState,
    leased_at: &str,
    running_started_at: Option<&str>,
) -> ParallelModeSlotLeaseSnapshot {
    ParallelModeSlotLeaseSnapshot::new(
        slot_id,
        task_id,
        task_title,
        agent_id,
        format!("akra-agent/{slot_id}/{task_id}"),
        format!("/repo/.akra-worktrees/{slot_id}"),
        state,
        leased_at,
        running_started_at.map(str::to_string),
    )
}

// agent session detail fixture는 lease에서 온 ownership 필드와 runtime pipeline 필드를
// 한 번에 채운다. 각 테스트는 필요한 필드만 덮어써 projection fallback을 분리해서 검증한다.
fn session_detail(
    lease: &ParallelModeSlotLeaseSnapshot,
    state_label: &str,
    latest_summary: &str,
) -> ParallelModeAgentSessionDetailSnapshot {
    ParallelModeAgentSessionDetailSnapshot::new(
        lease.session_key(),
        lease.agent_id.clone(),
        lease.task_id.clone(),
        lease.task_title.clone(),
        lease.slot_id.clone(),
        Some("thread-1".to_string()),
        lease.worktree_path.clone(),
        lease.branch_name.clone(),
        lease.leased_at.clone(),
        state_label,
        state_label,
        latest_summary,
        "cargo test passed",
        "authority refreshed",
        None,
        Vec::new(),
        "2026-01-01T00:30:00Z",
    )
}

// live default fixture는 runtime detail에 빈 문자열이 들어온 경우 domain fallback으로
// 들어갈 문구를 고정한다. 이 값이 바뀌면 TUI의 unavailable 표현도 같이 바뀐다.
fn live_defaults() -> ParallelModeLiveSessionDetailDefaults<'static> {
    ParallelModeLiveSessionDetailDefaults {
        validation_summary: "validation unavailable",
        authority_refresh_outcome: "authority unavailable",
    }
}

#[test]
fn start_commit_is_optional_and_round_trips_in_the_lease() {
    let request = ParallelModeSlotLeaseRequest::from_task_identity("task", "Task");
    assert!(request.start_commit_sha.is_none());
    let start = "a".repeat(40);
    assert_eq!(
        request.with_start_commit_sha(&start).start_commit_sha,
        Some(start.clone())
    );
    let legacy = lease(
        "slot-1",
        "task",
        "Task",
        "agent",
        ParallelModeSlotLeaseState::Leased,
        "now",
        None,
    );
    let json = serde_json::to_string(&legacy).unwrap();
    assert!(!json.contains("start_commit_sha"));
    assert!(
        serde_json::from_str::<ParallelModeSlotLeaseSnapshot>(&json)
            .unwrap()
            .start_commit_sha
            .is_none()
    );
    let legacy = legacy.with_delivery_target(ParallelModeDeliveryTargetSnapshot::new(
        "origin",
        "owner/repo",
        ParallelModeRepositoryVisibility::Private,
        "dev",
        "b".repeat(40),
    ));
    assert_eq!(
        legacy.execution_base_commit_sha(),
        Some("b".repeat(40).as_str())
    );
    assert_eq!(
        legacy.frozen_source_base_commit_sha(),
        legacy.execution_base_commit_sha()
    );
    let selected = legacy
        .with_start_commit_sha(Some(start.clone()))
        .with_source_range_base_commit_sha(Some("c".repeat(40)));
    let restored: ParallelModeSlotLeaseSnapshot =
        serde_json::from_str(&serde_json::to_string(&selected).unwrap()).unwrap();
    assert_eq!(restored.start_commit_sha, Some(start));
    assert_eq!(restored, selected);
    assert_eq!(
        restored.execution_base_commit_sha(),
        restored.start_commit_sha.as_deref()
    );
    assert_eq!(
        restored.frozen_source_base_commit_sha(),
        Some("c".repeat(40).as_str())
    );
    let missing_range = restored.clone().with_source_range_base_commit_sha(None);
    assert!(missing_range.frozen_source_base_commit_sha().is_none());
    assert!(!restored.same_generation_as(&missing_range));
    assert!(!restored.same_generation_as(&restored.clone().with_start_commit_sha(None)));
    assert!(
        !restored.same_generation_as(&restored.clone().with_start_commit_sha(Some("b".repeat(40))))
    );
}
