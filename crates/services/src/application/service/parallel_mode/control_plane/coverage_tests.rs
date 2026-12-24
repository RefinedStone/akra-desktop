use super::*;

const WORKSPACE: &str = "/repo";

fn open_epoch(runtime: &mut ParallelModeControlPlaneRuntime) {
    runtime.handle(ParallelModeControlPlaneCommand::OpenEpoch {
        workspace_directory: WORKSPACE.to_string(),
    });
}

fn only_effect_id(
    outcome: &ParallelModeControlPlaneRuntimeOutcome,
) -> ParallelModeControlPlaneEffectId {
    outcome
        .effects
        .first()
        .and_then(ParallelModeControlPlaneEffect::effect_id)
        .expect("outcome should contain one identified effect")
}

fn only_pending_dispatch_poll_correlation(
    outcome: &ParallelModeControlPlaneRuntimeOutcome,
) -> ParallelModePendingDispatchPollCorrelation {
    match outcome.effects.as_slice() {
        [ParallelModeControlPlaneEffect::PollPendingDispatchWake { correlation }] => {
            correlation.clone()
        }
        effects => panic!("expected one pending dispatch poll effect, got {effects:?}"),
    }
}

fn wake(epoch_id: u64) -> ParallelModeControlPlaneWake {
    ParallelModeControlPlaneWake::new(
        WORKSPACE,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
        epoch_id,
        Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
    )
}

fn worker_event(
    kind: ParallelModeControlPlaneWorkerEventKind,
    notices: Vec<String>,
) -> ParallelModeControlPlaneWorkerEvent {
    ParallelModeControlPlaneWorkerEvent::new(WORKSPACE, 1, "task-1", "Task One", kind, notices)
}

#[test]
fn utility_effect_ids_inspection_and_reset_tick_signature_cover_process_edges() {
    assert_eq!(
        ParallelModeControlPlaneEffect::InspectSupervisor {
            correlation: ParallelModeSupervisorInspectionCorrelation::new(
                1,
                WORKSPACE.to_string(),
                None,
            ),
            mode_enabled: false,
            reconcile_pool: false,
        }
        .effect_id(),
        None
    );
    assert_eq!(
        ParallelModeControlPlaneEffect::PollPendingDispatchWake {
            correlation: ParallelModePendingDispatchPollCorrelation::new(
                1,
                WORKSPACE.to_string(),
                1,
            ),
        }
        .effect_id(),
        None
    );
    assert_eq!(
        ParallelModeControlPlaneEffect::MutateDispatchCommands {
            correlation: ParallelModeDispatchMutationCorrelation::new(1, WORKSPACE.to_string(), 1,),
            mutation: ParallelModeDispatchMutation::EnqueueSlotCapacity,
        }
        .effect_id(),
        None
    );
    assert_eq!(
        ParallelModeControlPlaneEffect::MutateDispatchCommands {
            correlation: ParallelModeDispatchMutationCorrelation::new(2, WORKSPACE.to_string(), 1,),
            mutation: ParallelModeDispatchMutation::EnqueueForTrigger {
                trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
                reason: "deferred".to_string(),
            },
        }
        .effect_id(),
        None
    );
    assert_eq!(
        ParallelModeControlPlaneEffect::MutateDispatchCommands {
            correlation: ParallelModeDispatchMutationCorrelation::new(3, WORKSPACE.to_string(), 1,),
            mutation: ParallelModeDispatchMutation::Cancel {
                reason: "disabled".to_string(),
            },
        }
        .effect_id(),
        None
    );

    let mut runtime = ParallelModeControlPlaneRuntime::new();
    let inspected = runtime.handle(ParallelModeControlPlaneCommand::InspectSupervisor {
        workspace_directory: WORKSPACE.to_string(),
        reconcile_pool: true,
        show_status: true,
    });
    assert_eq!(
        inspected.effects,
        vec![ParallelModeControlPlaneEffect::InspectSupervisor {
            correlation: ParallelModeSupervisorInspectionCorrelation::new(
                1,
                WORKSPACE.to_string(),
                None,
            ),
            mode_enabled: false,
            reconcile_pool: false,
        }]
    );

    open_epoch(&mut runtime);
    let tick_started = runtime.handle(ParallelModeControlPlaneCommand::RunOrchestratorTick {
        workspace_directory: WORKSPACE.to_string(),
        signature: "sig-1".to_string(),
    });
    assert_eq!(
        only_effect_id(&tick_started).kind,
        ParallelModeControlPlaneEffectKind::RunOrchestratorTick
    );
    assert_eq!(
        runtime.store().last_orchestrator_tick_signature.as_deref(),
        Some("sig-1")
    );
    runtime.reset_orchestrator_tick_signature();
    assert!(runtime.store().last_orchestrator_tick_signature.is_none());
}

#[test]
fn inspection_queues_exact_parallel_entry_instead_of_downgrading_enable_to_refresh() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut runtime);
    let inspected = runtime.handle(ParallelModeControlPlaneCommand::InspectSupervisor {
        workspace_directory: WORKSPACE.to_string(),
        reconcile_pool: false,
        show_status: false,
    });
    let correlation = match inspected.effects.as_slice() {
        [ParallelModeControlPlaneEffect::InspectSupervisor { correlation, .. }] => {
            correlation.clone()
        }
        effects => panic!("inspection should start immediately, got {effects:?}"),
    };

    let enabled = runtime.handle(ParallelModeControlPlaneCommand::Enable {
        workspace_directory: WORKSPACE.to_string(),
    });
    assert!(enabled.effects.is_empty());
    assert!(enabled.events.iter().any(|event| matches!(
        event,
        ParallelModeControlPlaneEvent::ModeEnabled { epoch_id: 1, .. }
    )));
    assert!(!enabled.events.iter().any(|event| matches!(
        event,
        ParallelModeControlPlaneEvent::SupervisorRefreshQueued
    )));
    let enabled_again = runtime.handle(ParallelModeControlPlaneCommand::Enable {
        workspace_directory: WORKSPACE.to_string(),
    });
    assert!(enabled_again.effects.is_empty());
    assert!(!enabled_again.events.iter().any(|event| matches!(
        event,
        ParallelModeControlPlaneEvent::SupervisorRefreshQueued
    )));

    let completed = runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorInspectionCompleted {
            correlation,
            succeeded: true,
        },
    );
    assert!(matches!(
        completed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::EnterParallelMode {
            epoch_id: 1,
            mode_was_enabled: false,
            initial_pool_reset_required: true,
            ..
        }]
    ));
    assert!(completed.events.iter().any(|event| matches!(
        event,
        ParallelModeControlPlaneEvent::SupervisorInspectionCompleted {
            projection_current: false,
            ..
        }
    )));
    assert!(completed.effects.iter().all(|effect| !matches!(
        effect,
        ParallelModeControlPlaneEffect::RefreshSupervisor { .. }
    )));
}

#[test]
fn stronger_inspection_intent_runs_after_passive_inspection_completes() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    runtime.force_mode_for_test(WORKSPACE, true);
    let passive = runtime.handle(ParallelModeControlPlaneCommand::InspectSupervisor {
        workspace_directory: WORKSPACE.to_string(),
        reconcile_pool: false,
        show_status: false,
    });
    let passive_correlation = match passive.effects.as_slice() {
        [
            ParallelModeControlPlaneEffect::InspectSupervisor {
                correlation,
                reconcile_pool: false,
                ..
            },
        ] => correlation.clone(),
        effects => panic!("passive inspection should start, got {effects:?}"),
    };

    let stronger = runtime.handle(ParallelModeControlPlaneCommand::InspectSupervisor {
        workspace_directory: WORKSPACE.to_string(),
        reconcile_pool: true,
        show_status: true,
    });
    assert!(stronger.events.is_empty());
    assert!(stronger.effects.is_empty());

    let completed = runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorInspectionCompleted {
            correlation: passive_correlation.clone(),
            succeeded: true,
        },
    );
    let stronger_correlation = match completed.effects.as_slice() {
        [
            ParallelModeControlPlaneEffect::InspectSupervisor {
                correlation,
                mode_enabled: true,
                reconcile_pool: true,
            },
        ] => correlation,
        effects => panic!("stronger inspection should run next, got {effects:?}"),
    };
    assert!(stronger_correlation.operation_id > passive_correlation.operation_id);
    assert!(completed.events.iter().any(|event| matches!(
        event,
        ParallelModeControlPlaneEvent::SupervisorInspectionStarted {
            correlation,
            show_status: true,
        } if correlation == stronger_correlation
    )));
}

#[test]
fn inspection_epoch_binding_and_completion_validate_the_exact_workspace() {
    let mut passive_runtime = ParallelModeControlPlaneRuntime::new();
    passive_runtime.force_epoch_for_test("/active", 7);
    let passive = passive_runtime.handle(ParallelModeControlPlaneCommand::InspectSupervisor {
        workspace_directory: "/inspected".to_string(),
        reconcile_pool: false,
        show_status: false,
    });
    let passive_correlation = match passive.effects.as_slice() {
        [ParallelModeControlPlaneEffect::InspectSupervisor { correlation, .. }] => correlation,
        effects => panic!("passive workspace inspection should start, got {effects:?}"),
    };
    assert_eq!(passive_correlation.epoch_id, None);

    let mut active_runtime = ParallelModeControlPlaneRuntime::new();
    active_runtime.force_epoch_for_test("/first", 7);
    let active = active_runtime.handle(ParallelModeControlPlaneCommand::InspectSupervisor {
        workspace_directory: "/first".to_string(),
        reconcile_pool: false,
        show_status: false,
    });
    let active_correlation = match active.effects.as_slice() {
        [ParallelModeControlPlaneEffect::InspectSupervisor { correlation, .. }] => {
            correlation.clone()
        }
        effects => panic!("active workspace inspection should start, got {effects:?}"),
    };
    assert_eq!(active_correlation.epoch_id, Some(7));

    active_runtime.force_epoch_for_test("/second", 7);
    let stale = active_runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorInspectionCompleted {
            correlation: active_correlation,
            succeeded: true,
        },
    );
    assert!(matches!(
        stale.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { reason, .. }]
            if reason == "parallel supervisor inspection context is stale"
    ));
}

#[test]
fn unchanged_recovery_signature_dedupes_until_external_state_changes_in_same_epoch() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut runtime);
    let dirty_signature = "head:none|recovery:slot-2|source:untracked|head:abc";
    let started = runtime.handle(ParallelModeControlPlaneCommand::RunOrchestratorTick {
        workspace_directory: WORKSPACE.to_string(),
        signature: dirty_signature.to_string(),
    });
    let tick_id = only_effect_id(&started);
    let completed = runtime.handle(ParallelModeControlPlaneCommand::OrchestratorTickCompleted {
        workspace_directory: WORKSPACE.to_string(),
        epoch_id: 1,
        effect_id: tick_id,
        blocked: true,
    });
    let refresh_id = completed
        .effects
        .iter()
        .find_map(ParallelModeControlPlaneEffect::effect_id)
        .expect("blocked recovery should refresh the supervisor");
    let refreshed = runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorSnapshotRefreshCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: refresh_id,
            follow_up_tick_signature: Some(dirty_signature.to_string()),
        },
    );
    assert!(refreshed.effects.iter().all(|effect| !matches!(
        effect,
        ParallelModeControlPlaneEffect::RunOrchestratorTick { .. }
    )));
    let poll_correlation = only_pending_dispatch_poll_correlation(&refreshed);
    let polled = runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation: poll_correlation,
        result: Ok(None),
        distributor_retry_signature: None,
    });
    assert!(polled.effects.iter().all(|effect| !matches!(
        effect,
        ParallelModeControlPlaneEffect::RunOrchestratorTick { .. }
    )));
    let unchanged = runtime.handle(ParallelModeControlPlaneCommand::RunOrchestratorTick {
        workspace_directory: WORKSPACE.to_string(),
        signature: dirty_signature.to_string(),
    });
    assert!(unchanged.effects.is_empty());

    let repaired = runtime.handle(ParallelModeControlPlaneCommand::RunOrchestratorTick {
        workspace_directory: WORKSPACE.to_string(),
        signature: "head:none|recovery:slot-2|source:clean|head:def".to_string(),
    });
    assert!(matches!(
        repaired.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RunOrchestratorTick { epoch_id: 1, .. }]
    ));
}

#[test]
fn stale_workspace_and_epoch_commands_return_without_scheduling_effects() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    runtime.force_epoch_for_test(WORKSPACE, 7);

    let disabled = runtime.handle(ParallelModeControlPlaneCommand::Disable {
        workspace_directory: "/other".to_string(),
    });
    assert_eq!(
        disabled.events,
        vec![ParallelModeControlPlaneEvent::StaleCommandDropped {
            workspace_directory: "/other".to_string(),
            epoch_id: 0,
            reason: "disable command targets a different workspace".to_string(),
        }]
    );

    let stale_wake = runtime.handle(ParallelModeControlPlaneCommand::WakeOrchestrator(
        ParallelModeControlPlaneWake::new(
            WORKSPACE,
            ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
            99,
            None,
        ),
    ));
    assert!(matches!(
        stale_wake.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { epoch_id: 99, .. }]
    ));
    assert!(stale_wake.effects.is_empty());

    let missing_tick = runtime.handle(ParallelModeControlPlaneCommand::RunOrchestratorTick {
        workspace_directory: "/other".to_string(),
        signature: "sig".to_string(),
    });
    assert!(matches!(
        missing_tick.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped {
            workspace_directory,
            epoch_id: 0,
            ..
        }] if workspace_directory == "/other"
    ));

    let mut closed = ParallelModeControlPlaneRuntime::new();
    let withheld = closed.handle(ParallelModeControlPlaneCommand::RequestDispatch {
        workspace_directory: WORKSPACE.to_string(),
        trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
    });
    assert_eq!(
        withheld.events,
        vec![
            ParallelModeControlPlaneEvent::StaleCommandDropped {
                workspace_directory: WORKSPACE.to_string(),
                epoch_id: 0,
                reason: "parallel automation epoch is not open for workspace".to_string(),
            },
            ParallelModeControlPlaneEvent::DispatchWithheld {
                trigger: Some(ParallelModeAutomationTrigger::MainTurnPostEvaluation),
                reason: "automation epoch is not open".to_string(),
            },
        ]
    );

    let poll_without_epoch =
        closed.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
            workspace_directory: WORKSPACE.to_string(),
            follow_up_tick_signature: None,
        });
    assert!(matches!(
        poll_without_epoch.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { epoch_id: 0, .. }]
    ));
}

#[test]
fn entry_completion_branches_close_refresh_and_reject_unknown_entries() {
    let mut unknown_runtime = ParallelModeControlPlaneRuntime::new();
    let enabled = unknown_runtime.handle(ParallelModeControlPlaneCommand::Enable {
        workspace_directory: WORKSPACE.to_string(),
    });
    assert_eq!(
        only_effect_id(&enabled).kind,
        ParallelModeControlPlaneEffectKind::EnterParallelMode
    );
    let unknown_entry = unknown_runtime.handle(ParallelModeControlPlaneCommand::EntryCompleted {
        workspace_directory: WORKSPACE.to_string(),
        epoch_id: 1,
        effect_id: ParallelModeControlPlaneEffectId::new(
            999,
            ParallelModeControlPlaneEffectKind::EnterParallelMode,
        ),
        mode_enabled: true,
        mode_was_enabled: false,
        initial_pool_reset_completed: true,
        has_actionable_queue_head: false,
        follow_up_tick_signature: None,
    });
    assert_eq!(
        unknown_entry.events,
        vec![ParallelModeControlPlaneEvent::StaleCommandDropped {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            reason: "unknown parallel entry".to_string(),
        }]
    );

    let mut close_runtime = ParallelModeControlPlaneRuntime::new();
    let close_enabled = close_runtime.handle(ParallelModeControlPlaneCommand::Enable {
        workspace_directory: WORKSPACE.to_string(),
    });
    let close_id = only_effect_id(&close_enabled);
    let closed = close_runtime.handle(ParallelModeControlPlaneCommand::EntryCompleted {
        workspace_directory: WORKSPACE.to_string(),
        epoch_id: 1,
        effect_id: close_id,
        mode_enabled: false,
        mode_was_enabled: false,
        initial_pool_reset_completed: true,
        has_actionable_queue_head: true,
        follow_up_tick_signature: None,
    });
    assert!(matches!(
        closed.events.as_slice(),
        [
            ParallelModeControlPlaneEvent::EffectCompleted { .. },
            ParallelModeControlPlaneEvent::EpochClosed { epoch_id: 1, .. },
            ParallelModeControlPlaneEvent::ModeDisabled { .. }
        ]
    ));
    assert_eq!(close_runtime.store().current_epoch_id, None);

    let mut refresh_runtime = ParallelModeControlPlaneRuntime::new();
    let first_enable = refresh_runtime.handle(ParallelModeControlPlaneCommand::Enable {
        workspace_directory: WORKSPACE.to_string(),
    });
    let first_entry_id = only_effect_id(&first_enable);
    let second_enable = refresh_runtime.handle(ParallelModeControlPlaneCommand::Enable {
        workspace_directory: WORKSPACE.to_string(),
    });
    assert_eq!(
        second_enable.events,
        vec![
            ParallelModeControlPlaneEvent::ModeEnabled {
                workspace_directory: WORKSPACE.to_string(),
                epoch_id: 1,
            },
            ParallelModeControlPlaneEvent::SupervisorRefreshQueued,
        ]
    );
    let refreshed = refresh_runtime.handle(ParallelModeControlPlaneCommand::EntryCompleted {
        workspace_directory: WORKSPACE.to_string(),
        epoch_id: 1,
        effect_id: first_entry_id,
        mode_enabled: true,
        mode_was_enabled: true,
        initial_pool_reset_completed: false,
        has_actionable_queue_head: false,
        follow_up_tick_signature: None,
    });
    assert!(matches!(
        refreshed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RefreshSupervisor { epoch_id: 1, .. }]
    ));
}

#[test]
fn completion_commands_cover_specific_wake_refresh_tick_and_worker_arms() {
    let mut worker_runtime = ParallelModeControlPlaneRuntime::new();
    worker_runtime.force_mode_for_test(WORKSPACE, true);
    let worker_completed =
        worker_runtime.handle(ParallelModeControlPlaneCommand::WorkerCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            trigger: ParallelModeAutomationTrigger::ParallelOfficialCompletion,
        });
    assert!(matches!(
        worker_completed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RunOrchestrator { wake, .. }]
            if wake.trigger == ParallelModeAutomationTrigger::ParallelOfficialCompletion
    ));

    let mut wake_runtime = ParallelModeControlPlaneRuntime::new();
    wake_runtime.force_mode_for_test(WORKSPACE, true);
    let requested = wake_runtime.handle(ParallelModeControlPlaneCommand::RequestDispatch {
        workspace_directory: WORKSPACE.to_string(),
        trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
    });
    let wake_id = only_effect_id(&requested);
    let closed = wake_runtime.handle(ParallelModeControlPlaneCommand::OrchestratorWakeCompleted {
        workspace_directory: WORKSPACE.to_string(),
        epoch_id: 1,
        effect_id: wake_id,
        mode_enabled: false,
        follow_up_tick_signature: Some("ignored".to_string()),
    });
    assert!(matches!(
        closed.events.as_slice(),
        [
            ParallelModeControlPlaneEvent::EffectCompleted { .. },
            ParallelModeControlPlaneEvent::EpochClosed { .. },
            ParallelModeControlPlaneEvent::ModeDisabled { .. }
        ]
    ));

    let mut refresh_runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut refresh_runtime);
    let refresh = refresh_runtime.handle(ParallelModeControlPlaneCommand::RefreshSupervisor {
        workspace_directory: WORKSPACE.to_string(),
    });
    let wrong_kind = refresh_runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorSnapshotRefreshCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: ParallelModeControlPlaneEffectId::new(
                77,
                ParallelModeControlPlaneEffectKind::RunOrchestrator,
            ),
            follow_up_tick_signature: None,
        },
    );
    assert!(matches!(
        wrong_kind.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { reason, .. }]
            if reason == "unknown supervisor refresh"
    ));
    let refresh_id = only_effect_id(&refresh);
    let refreshed = refresh_runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorSnapshotRefreshCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: refresh_id,
            follow_up_tick_signature: None,
        },
    );
    assert!(matches!(
        refreshed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::PollPendingDispatchWake { correlation }]
            if correlation.epoch_id == 1
    ));

    let mut tick_runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut tick_runtime);
    let tick = tick_runtime.handle(ParallelModeControlPlaneCommand::RunOrchestratorTick {
        workspace_directory: WORKSPACE.to_string(),
        signature: "tick".to_string(),
    });
    let tick_id = only_effect_id(&tick);
    let tick_completed =
        tick_runtime.handle(ParallelModeControlPlaneCommand::OrchestratorTickCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: tick_id,
            blocked: false,
        });
    assert!(matches!(
        tick_completed.effects.as_slice(),
        [
            ParallelModeControlPlaneEffect::RefreshSupervisor { epoch_id: 1, .. },
            ParallelModeControlPlaneEffect::MutateDispatchCommands {
                correlation: ParallelModeDispatchMutationCorrelation { epoch_id: 1, .. },
                mutation: ParallelModeDispatchMutation::EnqueueSlotCapacity,
            }
        ]
    ));

    let stale_tick =
        tick_runtime.handle(ParallelModeControlPlaneCommand::OrchestratorTickCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: tick_id,
            blocked: true,
        });
    assert!(matches!(
        stale_tick.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { reason, .. }]
            if reason == "unknown orchestrator tick"
    ));
}

#[test]
fn pending_dispatch_poll_and_request_edges_cover_ready_stale_busy_and_error_paths() {
    let mut ready_runtime = ParallelModeControlPlaneRuntime::new();
    ready_runtime.force_mode_for_test(WORKSPACE, true);
    let ready = ready_runtime.handle(ParallelModeControlPlaneCommand::RequestDispatch {
        workspace_directory: WORKSPACE.to_string(),
        trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
    });
    assert!(matches!(
        ready.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RunOrchestrator { wake, .. }]
            if wake.trigger == ParallelModeAutomationTrigger::MainTurnPostEvaluation
    ));

    let mut stale_runtime = ParallelModeControlPlaneRuntime::new();
    stale_runtime.force_mode_for_test(WORKSPACE, true);
    let stale_epoch =
        stale_runtime.handle(ParallelModeControlPlaneCommand::RequestDispatchForEpoch {
            workspace_directory: WORKSPACE.to_string(),
            trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
            epoch_id: 99,
        });
    assert!(matches!(
        stale_epoch.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { epoch_id: 99, .. }]
    ));

    let mut busy_runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut busy_runtime);
    let refresh = busy_runtime.handle(ParallelModeControlPlaneCommand::RefreshSupervisor {
        workspace_directory: WORKSPACE.to_string(),
    });
    let busy_poll = busy_runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: WORKSPACE.to_string(),
        follow_up_tick_signature: Some("tick".to_string()),
    });
    assert!(busy_poll.effects.is_empty());
    assert!(busy_poll.events.is_empty());
    let refresh_id = only_effect_id(&refresh);
    let polled_after_refresh = busy_runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorSnapshotRefreshCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: refresh_id,
            follow_up_tick_signature: Some("tick".to_string()),
        },
    );
    assert!(matches!(
        polled_after_refresh.effects.as_slice(),
        [ParallelModeControlPlaneEffect::PollPendingDispatchWake { correlation }]
            if correlation.workspace_directory == WORKSPACE && correlation.epoch_id == 1
    ));
    assert_eq!(
        busy_runtime
            .store
            .pending_dispatch_poll_in_flight
            .as_ref()
            .and_then(|in_flight| in_flight.follow_up_tick_signature.as_deref()),
        Some("tick")
    );

    let mut polled_runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut polled_runtime);
    let started_error =
        polled_runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
            workspace_directory: WORKSPACE.to_string(),
            follow_up_tick_signature: None,
        });
    let error_correlation = only_pending_dispatch_poll_correlation(&started_error);
    let error = polled_runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation: error_correlation,
        result: Err("sqlite busy".to_string()),
        distributor_retry_signature: None,
    });
    assert_eq!(
        error.events,
        vec![ParallelModeControlPlaneEvent::DispatchWithheld {
            trigger: Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch),
            reason: "pending dispatch command poll failed: sqlite busy".to_string(),
        }]
    );

    let started_wake =
        polled_runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
            workspace_directory: WORKSPACE.to_string(),
            follow_up_tick_signature: Some("unused".to_string()),
        });
    let wake_correlation = only_pending_dispatch_poll_correlation(&started_wake);
    let wake_polled =
        polled_runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
            correlation: wake_correlation,
            result: Ok(Some(wake(1))),
            distributor_retry_signature: None,
        });
    assert!(matches!(
        wake_polled.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RunOrchestrator { .. }]
    ));

    let stale_polled =
        polled_runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
            correlation: ParallelModePendingDispatchPollCorrelation::new(
                99,
                WORKSPACE.to_string(),
                99,
            ),
            result: Ok(None),
            distributor_retry_signature: None,
        });
    assert!(matches!(
        stale_polled.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { epoch_id: 99, .. }]
    ));
}

#[test]
fn pending_dispatch_poll_coalesces_ticks_and_keeps_the_stronger_follow_up() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut runtime);
    let started = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: WORKSPACE.to_string(),
        follow_up_tick_signature: None,
    });
    let correlation = only_pending_dispatch_poll_correlation(&started);

    let coalesced = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: WORKSPACE.to_string(),
        follow_up_tick_signature: Some("coalesced-tick".to_string()),
    });
    assert!(coalesced.effects.is_empty());
    assert_eq!(
        runtime
            .store
            .pending_dispatch_poll_in_flight
            .as_ref()
            .map(|in_flight| &in_flight.correlation),
        Some(&correlation)
    );

    let completed = runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation,
        result: Ok(None),
        distributor_retry_signature: None,
    });
    assert!(matches!(
        completed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RunOrchestratorTick { signature, .. }]
            if signature == "coalesced-tick"
    ));
}

#[test]
fn a_due_distributor_retry_runs_one_tick_for_each_signature() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut runtime);
    let mut poll = |signature: &str| {
        // 앞 tick이 끝난 뒤 queue 상태 signature가 기록된 상황이다.
        runtime.store.orchestrator_tick_in_flight = None;
        runtime.store.last_orchestrator_tick_signature = Some("queue-head".to_string());
        let started = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
            workspace_directory: WORKSPACE.to_string(),
            follow_up_tick_signature: None,
        });
        let correlation = only_pending_dispatch_poll_correlation(&started);
        runtime
            .handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
                correlation,
                result: Ok(None),
                distributor_retry_signature: Some(signature.to_string()),
            })
            .effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    ParallelModeControlPlaneEffect::RunOrchestratorTick { signature: ran, .. }
                        if ran == signature
                )
            })
            .count()
    };

    assert_eq!(poll("retry-1"), 1);
    assert_eq!(poll("retry-1"), 0);
    assert_eq!(poll("retry-2"), 1);
}

#[test]
fn deduped_poll_follow_up_still_drains_work_queued_while_authority_was_loading() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut runtime);
    runtime.store.last_orchestrator_tick_signature = Some("same-tick".to_string());
    let started = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: WORKSPACE.to_string(),
        follow_up_tick_signature: Some("same-tick".to_string()),
    });
    let correlation = only_pending_dispatch_poll_correlation(&started);
    runtime.store.pending_supervisor_refresh = true;

    let completed = runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation,
        result: Ok(None),
        distributor_retry_signature: None,
    });

    assert!(matches!(
        completed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RefreshSupervisor { .. }]
    ));
}

#[test]
fn new_poll_follow_up_yields_to_queued_refresh_before_queued_wake() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut runtime);
    let started = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: WORKSPACE.to_string(),
        follow_up_tick_signature: Some("new-tick".to_string()),
    });
    let correlation = only_pending_dispatch_poll_correlation(&started);
    runtime.store.pending_supervisor_refresh = true;
    runtime.store.pending_orchestrator_wake = Some(ParallelModeControlPlaneWake::new(
        WORKSPACE,
        ParallelModeAutomationTrigger::ParallelOfficialCompletion,
        1,
        None,
    ));

    let completed = runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation,
        result: Ok(None),
        distributor_retry_signature: None,
    });

    assert!(matches!(
        completed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RefreshSupervisor { .. }]
    ));
    assert_eq!(
        runtime
            .store
            .pending_orchestrator_wake
            .as_ref()
            .map(|wake| wake.trigger),
        Some(ParallelModeAutomationTrigger::ParallelOfficialCompletion)
    );
    assert!(
        completed.effects.iter().all(|effect| !matches!(
            effect,
            ParallelModeControlPlaneEffect::RunOrchestratorTick { .. }
        )),
        "the captured tick signature is stale once a newer refresh is queued"
    );
}

#[test]
fn new_poll_follow_up_yields_to_a_wake_queued_while_authority_was_loading() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut runtime);
    let started = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: WORKSPACE.to_string(),
        follow_up_tick_signature: Some("new-tick".to_string()),
    });
    let correlation = only_pending_dispatch_poll_correlation(&started);
    runtime.store.pending_orchestrator_wake = Some(ParallelModeControlPlaneWake::new(
        WORKSPACE,
        ParallelModeAutomationTrigger::MainTurnPostEvaluation,
        1,
        None,
    ));

    let completed = runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation,
        result: Ok(None),
        distributor_retry_signature: None,
    });

    assert!(matches!(
        completed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RunOrchestrator { wake, .. }]
            if wake.trigger == ParallelModeAutomationTrigger::MainTurnPostEvaluation
    ));
    assert!(
        completed.effects.iter().all(|effect| !matches!(
            effect,
            ParallelModeControlPlaneEffect::RunOrchestratorTick { .. }
        )),
        "a wake accepted during the poll must run before the captured follow-up tick"
    );
}

#[test]
fn pending_dispatch_poll_rejects_disable_workspace_switch_duplicate_and_aba_completions() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    runtime.handle(ParallelModeControlPlaneCommand::OpenEpoch {
        workspace_directory: "/first".to_string(),
    });
    let first = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: "/first".to_string(),
        follow_up_tick_signature: None,
    });
    let stale = only_pending_dispatch_poll_correlation(&first);

    let disabled = runtime.handle(ParallelModeControlPlaneCommand::Disable {
        workspace_directory: "/first".to_string(),
    });
    let cancel_correlation = match disabled.effects.as_slice() {
        [
            ParallelModeControlPlaneEffect::MutateDispatchCommands {
                correlation,
                mutation: ParallelModeDispatchMutation::Cancel { .. },
            },
        ] => correlation.clone(),
        effects => panic!("expected one disable cancellation, got {effects:?}"),
    };
    runtime.handle(ParallelModeControlPlaneCommand::OpenEpoch {
        workspace_directory: "/second".to_string(),
    });
    let queued_poll = runtime.handle(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
        workspace_directory: "/second".to_string(),
        follow_up_tick_signature: None,
    });
    assert!(queued_poll.effects.is_empty());
    let second = runtime.handle(ParallelModeControlPlaneCommand::DispatchMutationCompleted {
        correlation: cancel_correlation,
        result: Ok(0),
    });
    let current = only_pending_dispatch_poll_correlation(&second);
    assert!(current.operation_id > stale.operation_id);
    assert!(current.epoch_id > stale.epoch_id);

    let stale_completion =
        runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
            correlation: stale,
            result: Ok(None),
            distributor_retry_signature: None,
        });
    assert!(matches!(
        stale_completion.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { reason, .. }]
            if reason == "unknown pending dispatch poll"
    ));
    assert_eq!(
        runtime
            .store
            .pending_dispatch_poll_in_flight
            .as_ref()
            .map(|in_flight| &in_flight.correlation),
        Some(&current)
    );

    let mut forged = current.clone();
    forged.operation_id = forged.operation_id.saturating_add(1);
    let forged_completion =
        runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
            correlation: forged,
            result: Ok(None),
            distributor_retry_signature: None,
        });
    assert!(matches!(
        forged_completion.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { reason, .. }]
            if reason == "unknown pending dispatch poll"
    ));
    assert_eq!(
        runtime
            .store
            .pending_dispatch_poll_in_flight
            .as_ref()
            .map(|in_flight| &in_flight.correlation),
        Some(&current)
    );

    let accepted = runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation: current.clone(),
        result: Ok(None),
        distributor_retry_signature: None,
    });
    assert!(accepted.effects.is_empty());
    assert!(runtime.store.pending_dispatch_poll_in_flight.is_none());
    let duplicate = runtime.handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
        correlation: current,
        result: Ok(None),
        distributor_retry_signature: None,
    });
    assert!(matches!(
        duplicate.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { reason, .. }]
            if reason == "unknown pending dispatch poll"
    ));
}

#[test]
fn projection_ready_and_effect_completion_drain_or_refresh_pending_work() {
    let mut drain_runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut drain_runtime);
    let refresh = drain_runtime.handle(ParallelModeControlPlaneCommand::RefreshSupervisor {
        workspace_directory: WORKSPACE.to_string(),
    });
    let refresh_id = only_effect_id(&refresh);
    let queued = drain_runtime.handle(ParallelModeControlPlaneCommand::WakeOrchestrator(wake(1)));
    assert!(matches!(
        queued.events.as_slice(),
        [ParallelModeControlPlaneEvent::OrchestratorWakeQueued { epoch_id: 1, .. }]
    ));
    let drained = drain_runtime.handle(
        ParallelModeControlPlaneCommand::SupervisorSnapshotRefreshCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: refresh_id,
            follow_up_tick_signature: Some("ignored".to_string()),
        },
    );
    assert!(matches!(
        drained.events.as_slice(),
        [
            ParallelModeControlPlaneEvent::EffectCompleted { .. },
            ParallelModeControlPlaneEvent::OrchestratorWakeDequeued { .. },
            ParallelModeControlPlaneEvent::EffectStarted { .. }
        ]
    ));

    let mut stale_wake_runtime = ParallelModeControlPlaneRuntime::new();
    stale_wake_runtime.force_epoch_for_test(WORKSPACE, 1);
    stale_wake_runtime.store.pending_orchestrator_wake = Some(ParallelModeControlPlaneWake::new(
        WORKSPACE,
        ParallelModeAutomationTrigger::TaskIntakeAfterEpoch,
        2,
        None,
    ));
    let mut stale_outcome = ParallelModeControlPlaneRuntimeOutcome::new();
    assert!(!stale_wake_runtime.drain_pending_orchestrator_wake(&mut stale_outcome));
    assert!(matches!(
        stale_outcome.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { epoch_id: 2, .. }]
    ));

    let mut busy_drain_runtime = ParallelModeControlPlaneRuntime::new();
    let busy_id = busy_drain_runtime.force_supervisor_refresh_in_flight_for_test(WORKSPACE, 1);
    busy_drain_runtime.store.pending_orchestrator_wake = Some(wake(1));
    let mut busy_outcome = ParallelModeControlPlaneRuntimeOutcome::new();
    assert!(!busy_drain_runtime.drain_pending_orchestrator_wake(&mut busy_outcome));
    assert!(busy_drain_runtime.store.pending_orchestrator_wake.is_some());
    let after_busy = busy_drain_runtime.handle(ParallelModeControlPlaneCommand::EffectCompleted {
        workspace_directory: WORKSPACE.to_string(),
        epoch_id: 1,
        effect_id: busy_id,
    });
    assert!(matches!(
        after_busy.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RunOrchestrator { .. }]
    ));

    let mut no_pending_runtime = ParallelModeControlPlaneRuntime::new();
    no_pending_runtime.force_epoch_for_test(WORKSPACE, 1);
    let mut no_pending_outcome = ParallelModeControlPlaneRuntimeOutcome::new();
    assert!(!no_pending_runtime.drain_pending_orchestrator_wake(&mut no_pending_outcome));
    assert!(no_pending_outcome.events.is_empty());

    let mut busy_schedule_runtime = ParallelModeControlPlaneRuntime::new();
    busy_schedule_runtime.force_supervisor_refresh_in_flight_for_test(WORKSPACE, 1);
    busy_schedule_runtime.store.pending_orchestrator_wake = Some(wake(1));
    let mut busy_schedule_outcome = ParallelModeControlPlaneRuntimeOutcome::new();
    busy_schedule_runtime.schedule_after_projection_ready(
        WORKSPACE.to_string(),
        1,
        Some("tick-after-busy".to_string()),
        &mut busy_schedule_outcome,
    );
    assert!(matches!(busy_schedule_outcome.effects.as_slice(), []));

    let mut refresh_follow_up_runtime = ParallelModeControlPlaneRuntime::new();
    refresh_follow_up_runtime.force_mode_for_test(WORKSPACE, true);
    let wake_started =
        refresh_follow_up_runtime.handle(ParallelModeControlPlaneCommand::RequestDispatch {
            workspace_directory: WORKSPACE.to_string(),
            trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
        });
    let wake_id = only_effect_id(&wake_started);
    refresh_follow_up_runtime.store.pending_supervisor_refresh = true;
    let follow_up =
        refresh_follow_up_runtime.handle(ParallelModeControlPlaneCommand::EffectCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: wake_id,
        });
    assert!(matches!(
        follow_up.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RefreshSupervisor { epoch_id: 1, .. }]
    ));
}

#[test]
fn worker_event_received_maps_notices_stream_failures_refreshes_and_wakes() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    runtime.force_mode_for_test(WORKSPACE, true);

    let completed = runtime.handle(ParallelModeControlPlaneCommand::WorkerEventReceived {
        event: worker_event(
            ParallelModeControlPlaneWorkerEventKind::Completed,
            vec!["official completion refreshed".to_string()],
        ),
        has_actionable_queue_head: true,
    });
    assert!(matches!(
        completed.events.as_slice(),
        [
            ParallelModeControlPlaneEvent::WorkerCompleted { .. },
            ParallelModeControlPlaneEvent::ConversationRuntimeNotice { notice, .. },
            ParallelModeControlPlaneEvent::EffectStarted { .. },
            ParallelModeControlPlaneEvent::OrchestratorWakeQueued { .. }
        ] if notice == "official completion refreshed"
    ));
    assert!(matches!(
        completed.effects.as_slice(),
        [ParallelModeControlPlaneEffect::RefreshSupervisor { .. }]
    ));

    let mut stream_runtime = ParallelModeControlPlaneRuntime::new();
    stream_runtime.force_mode_for_test(WORKSPACE, true);
    let stream_failed =
        stream_runtime.handle(ParallelModeControlPlaneCommand::WorkerEventReceived {
            event: worker_event(
                ParallelModeControlPlaneWorkerEventKind::StreamFailed,
                vec!["stream failed".to_string()],
            ),
            has_actionable_queue_head: true,
        });
    assert!(matches!(
        stream_failed.events.as_slice(),
        [
            ParallelModeControlPlaneEvent::WorkerStreamFailed { task_id, .. },
            ParallelModeControlPlaneEvent::ConversationRuntimeNotice { notice, .. },
            ParallelModeControlPlaneEvent::EffectStarted { .. }
        ] if task_id == "task-1" && notice == "stream failed"
    ));
    assert!(matches!(
        worker_event_to_control_plane_event(&worker_event(
            ParallelModeControlPlaneWorkerEventKind::StreamFailed,
            Vec::new(),
        )),
        ParallelModeControlPlaneEvent::WorkerStreamFailed { .. }
    ));
}

#[test]
fn unknown_effect_completion_reasons_cover_refresh_and_specific_kind_mismatches() {
    let mut generic_runtime = ParallelModeControlPlaneRuntime::new();
    open_epoch(&mut generic_runtime);
    let unknown_refresh =
        generic_runtime.handle(ParallelModeControlPlaneCommand::EffectCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: ParallelModeControlPlaneEffectId::new(
                42,
                ParallelModeControlPlaneEffectKind::RefreshSupervisor,
            ),
        });
    assert_eq!(
        unknown_refresh.events,
        vec![ParallelModeControlPlaneEvent::StaleCommandDropped {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            reason: "unknown supervisor refresh".to_string(),
        }]
    );

    let mut wake_runtime = ParallelModeControlPlaneRuntime::new();
    wake_runtime.force_mode_for_test(WORKSPACE, true);
    let started = wake_runtime.handle(ParallelModeControlPlaneCommand::RequestDispatch {
        workspace_directory: WORKSPACE.to_string(),
        trigger: ParallelModeAutomationTrigger::MainTurnPostEvaluation,
    });
    assert_eq!(
        only_effect_id(&started).kind,
        ParallelModeControlPlaneEffectKind::RunOrchestrator
    );
    let wrong_kind =
        wake_runtime.handle(ParallelModeControlPlaneCommand::OrchestratorWakeCompleted {
            workspace_directory: WORKSPACE.to_string(),
            epoch_id: 1,
            effect_id: ParallelModeControlPlaneEffectId::new(
                1,
                ParallelModeControlPlaneEffectKind::RefreshSupervisor,
            ),
            mode_enabled: true,
            follow_up_tick_signature: None,
        });
    assert!(matches!(
        wrong_kind.events.as_slice(),
        [ParallelModeControlPlaneEvent::StaleCommandDropped { reason, .. }]
            if reason == "unknown orchestrator wake"
    ));
}

#[test]
fn unsettled_dispatch_cleanup_ledger_is_bounded_and_updates_exact_correlation() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();

    for operation_id in 1..=(MAX_UNSETTLED_DISPATCH_CLEANUPS as u64 + 1) {
        runtime.record_unsettled_dispatch_cleanup(
            ParallelModeDispatchCleanupCorrelation {
                operation_id,
                workspace_directory: "/cleanup-workspace".to_string(),
                epoch_id: 4,
                command_identity: CANCEL_DISPATCH_COMMAND_IDENTITY.to_string(),
            },
            format!("failure {operation_id}"),
        );
    }

    assert_eq!(
        runtime.store.unsettled_dispatch_cleanups.len(),
        MAX_UNSETTLED_DISPATCH_CLEANUPS
    );
    assert_eq!(
        runtime
            .store
            .unsettled_dispatch_cleanups
            .front()
            .expect("bounded ledger should retain the newest cleanup window")
            .correlation
            .operation_id,
        2
    );
    let bounded_projection = runtime.global_runtime_notice_projection();
    assert_eq!(bounded_projection.len(), MAX_UNSETTLED_DISPATCH_CLEANUPS);
    assert_eq!(
        bounded_projection
            .first()
            .expect("owned projection should preserve the bounded ledger order")
            .cleanup_correlation
            .operation_id,
        2
    );

    let exact_correlation = runtime
        .store
        .unsettled_dispatch_cleanups
        .front()
        .expect("retained exact cleanup correlation")
        .correlation
        .clone();
    runtime.record_unsettled_dispatch_cleanup(
        exact_correlation.clone(),
        "retry failed again".to_string(),
    );

    assert_eq!(
        runtime.store.unsettled_dispatch_cleanups.len(),
        MAX_UNSETTLED_DISPATCH_CLEANUPS
    );
    assert_eq!(
        runtime
            .store
            .unsettled_dispatch_cleanups
            .iter()
            .find(|cleanup| cleanup.correlation == exact_correlation)
            .expect("exact cleanup retry should update its existing ledger row")
            .error,
        "retry failed again"
    );
    let exact_projection = runtime.global_runtime_notice_projection();
    assert_eq!(
        exact_projection
            .iter()
            .filter(|notice| notice.cleanup_correlation == exact_correlation)
            .count(),
        1,
        "duplicate failure for one exact correlation must not append a projection row"
    );
    let exact_notice = exact_projection
        .iter()
        .find(|notice| notice.cleanup_correlation == exact_correlation)
        .expect("exact cleanup retry should update its existing projection row");
    assert!(exact_notice.notice.contains("retry failed again"));
    assert!(!exact_notice.notice.contains("failure 2"));
    assert!(
        bounded_projection[0].notice.contains("failure 2"),
        "an already captured projection must remain an owned immutable snapshot"
    );
}

#[test]
fn cleanup_projection_settlement_is_exact_across_operation_aba() {
    let mut runtime = ParallelModeControlPlaneRuntime::new();
    let original_cleanup = ParallelModeDispatchCleanupCorrelation {
        operation_id: 41,
        workspace_directory: "/cleanup-aba".to_string(),
        epoch_id: 7,
        command_identity: CANCEL_DISPATCH_COMMAND_IDENTITY.to_string(),
    };
    let replacement_cleanup = ParallelModeDispatchCleanupCorrelation {
        operation_id: 42,
        ..original_cleanup.clone()
    };
    runtime.record_unsettled_dispatch_cleanup(
        original_cleanup.clone(),
        "original cleanup failed".to_string(),
    );
    runtime.record_unsettled_dispatch_cleanup(
        replacement_cleanup.clone(),
        "replacement cleanup failed".to_string(),
    );

    let retry_correlation = ParallelModeDispatchMutationCorrelation {
        operation_id: 43,
        workspace_directory: original_cleanup.workspace_directory.clone(),
        epoch_id: original_cleanup.epoch_id,
    };
    let retry = ParallelModeDispatchMutation::RetryCancel {
        original_cleanup: original_cleanup.clone(),
    };
    let mut outcome = ParallelModeControlPlaneRuntimeOutcome::new();
    runtime.record_dispatch_mutation_result(&retry_correlation, &retry, Ok(0), false, &mut outcome);

    let projection = runtime.global_runtime_notice_projection();
    assert_eq!(projection.len(), 1);
    assert_eq!(
        projection[0].cleanup_correlation, replacement_cleanup,
        "settling the original operation must not clear its ABA replacement"
    );
    assert!(projection[0].notice.contains("replacement cleanup failed"));
    assert!(matches!(
        outcome.events.as_slice(),
        [
            ParallelModeControlPlaneEvent::DispatchCommandsCancelled { .. },
            ParallelModeControlPlaneEvent::DispatchCleanupSettled {
                original_cleanup: settled,
                retry_operation_id: 43,
            },
        ] if settled == &original_cleanup
    ));
}
