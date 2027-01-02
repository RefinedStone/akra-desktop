use std::time::{Duration, Instant};

use crate::application::service::parallel_mode::control_plane::effect_runner::{
    ParallelModeControlPlaneBackgroundEvent, ParallelModeControlPlaneEffectRunner,
    ParallelModeControlPlaneEventSink, ParallelModeControlPlaneLoadingStage,
};
use crate::diagnostics::event_log;
use crate::domain::parallel_mode::{
    ParallelModeAutomationTrigger, ParallelModeControlPlaneAggregate,
    ParallelModeControlPlaneWorkerEvent, ParallelModeDispatchOutcome,
    ParallelModePendingDispatchPollDecision, ParallelModePostTurnQueueSignal,
    ParallelModeReadinessSnapshot, ParallelModeSupervisorSnapshot,
};

use super::{
    ParallelModeControlPlaneCommand, ParallelModeControlPlaneEffect,
    ParallelModeControlPlaneEffectId, ParallelModeControlPlaneEvent,
    ParallelModeControlPlaneRuntime, ParallelModeControlPlaneRuntimeOutcome,
    ParallelModeControlPlaneRuntimeStore, ParallelModeDispatchCleanupCorrelation,
    ParallelModePendingDispatchPollCorrelation, ParallelModeSupervisorInspectionCorrelation,
    ParallelModeSupervisorInspectionSnapshot, ParallelModeSupervisorInspectionState,
};

const CONTROL_PLANE_TICK_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub enum ParallelModeControlPlanePresentationEvent {
    EnterProgress {
        workspace_directory: String,
        epoch_id: u64,
        effect_id: ParallelModeControlPlaneEffectId,
        readiness_snapshot: Option<ParallelModeReadinessSnapshot>,
        loading_stage: ParallelModeControlPlaneLoadingStage,
        status_text: String,
    },
    ReadinessSnapshotChanged {
        workspace_directory: String,
        snapshot: ParallelModeReadinessSnapshot,
    },
    SupervisorSnapshotChanged {
        workspace_directory: String,
        snapshot: Box<ParallelModeSupervisorSnapshot>,
    },
    StatusShown {
        workspace_directory: String,
        status_text: String,
    },
    ConversationRuntimeNotice {
        workspace_directory: String,
        notice: String,
    },
    GlobalRuntimeNoticesChanged,
    PostTurnAutoFollowPromptConsumed,
    PlanningRuntimeRefreshRequested {
        workspace_directory: String,
    },
    ModeDisabled {
        workspace_directory: String,
    },
}

pub struct ParallelModeControlPlaneController<S>
where
    S: ParallelModeControlPlaneEventSink,
{
    runtime: ParallelModeControlPlaneRuntime,
    effect_runner: ParallelModeControlPlaneEffectRunner<S>,
    readiness_snapshot: Option<ParallelModeReadinessSnapshot>,
    last_automation_trigger: Option<ParallelModeAutomationTrigger>,
    last_dispatch_withheld_reason: Option<String>,
    last_supervisor_refresh_at: Option<Instant>,
    last_orchestrator_wake_poll_at: Option<Instant>,
    last_cleanup_retry_at: Option<Instant>,
    cleanup_retry_deferred: bool,
    supervisor_inspection_state: ParallelModeSupervisorInspectionState,
}

pub struct ParallelModeControlPlaneService<S>
where
    S: ParallelModeControlPlaneEventSink,
{
    controller: ParallelModeControlPlaneController<S>,
}

impl<S> ParallelModeControlPlaneService<S>
where
    S: ParallelModeControlPlaneEventSink,
{
    pub fn new(effect_runner: ParallelModeControlPlaneEffectRunner<S>) -> Self {
        Self {
            controller: ParallelModeControlPlaneController::new(effect_runner),
        }
    }
}

impl<S> std::ops::Deref for ParallelModeControlPlaneService<S>
where
    S: ParallelModeControlPlaneEventSink,
{
    type Target = ParallelModeControlPlaneController<S>;

    fn deref(&self) -> &Self::Target {
        &self.controller
    }
}

impl<S> std::ops::DerefMut for ParallelModeControlPlaneService<S>
where
    S: ParallelModeControlPlaneEventSink,
{
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.controller
    }
}

#[derive(Debug, Clone)]
pub struct ParallelModePostTurnQueueContinuationOutcome {
    pub auto_follow_prompt_consumed: bool,
    pub presentation_events: Vec<ParallelModeControlPlanePresentationEvent>,
}

impl<S> ParallelModeControlPlaneController<S>
where
    S: ParallelModeControlPlaneEventSink,
{
    pub fn new(effect_runner: ParallelModeControlPlaneEffectRunner<S>) -> Self {
        Self {
            runtime: ParallelModeControlPlaneRuntime::new(),
            effect_runner,
            readiness_snapshot: None,
            last_automation_trigger: None,
            last_dispatch_withheld_reason: None,
            last_supervisor_refresh_at: None,
            last_orchestrator_wake_poll_at: None,
            last_cleanup_retry_at: None,
            cleanup_retry_deferred: false,
            supervisor_inspection_state: ParallelModeSupervisorInspectionState::Idle,
        }
    }

    pub fn store(&self) -> &ParallelModeControlPlaneRuntimeStore {
        self.runtime.store()
    }

    pub(super) fn global_runtime_notice_projection(
        &self,
    ) -> Vec<super::ParallelModeGlobalRuntimeNoticeProjection> {
        self.runtime.global_runtime_notice_projection()
    }

    pub fn mode_enabled(&self) -> bool {
        self.runtime.mode_enabled()
    }

    pub fn current_epoch_id(&self) -> Option<u64> {
        self.runtime.store().current_epoch_id
    }

    /// 이 제어부가 시작한 작업 스레드가 더는 큐를 배분하거나 작업을 시작하지 못하게 한다. 저장한 병렬 모드
    /// 설정은 바꾸지 않는다. 커널을 버릴 때 쓴다.
    pub fn stop_automation(&self) {
        self.effect_runner.cancel_all_epochs();
    }

    /// 병렬 제어부에 남은 일이 있다 (plan 18 K3-5 커널 내리기). 병렬 모드가 켜져 있거나, epoch 가 열려 있거나,
    /// 제어 효과가 진행 중이거나, 배분된 작업 스레드가 돈다.
    pub fn has_remaining_work(&self) -> bool {
        self.mode_enabled()
            || self.current_epoch_id().is_some()
            || self.control_effect_in_flight()
            || self.effect_runner.dispatch_workers_running()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn automation_epoch_is_active(&self, workspace_directory: &str, epoch_id: u64) -> bool {
        self.effect_runner
            .automation_epoch_is_active(workspace_directory, epoch_id)
    }

    pub fn supervisor_refresh_in_flight(&self) -> bool {
        self.runtime.store().supervisor_refresh_in_flight.is_some()
    }

    pub fn orchestrator_wake_in_flight(&self) -> bool {
        self.runtime.store().orchestrator_wake_in_flight.is_some()
    }

    pub fn orchestrator_tick_in_flight(&self) -> bool {
        self.runtime.store().orchestrator_tick_in_flight.is_some()
    }

    fn non_poll_control_effect_in_flight(&self) -> bool {
        self.runtime.store().parallel_entry_in_flight.is_some()
            || self.supervisor_refresh_in_flight()
            || self.orchestrator_wake_in_flight()
            || self.orchestrator_tick_in_flight()
            || self.runtime.store().dispatch_mutation_in_flight.is_some()
            || self.supervisor_inspection_state.is_loading()
    }

    pub fn control_effect_in_flight(&self) -> bool {
        self.non_poll_control_effect_in_flight()
            || self
                .runtime
                .store()
                .pending_dispatch_poll_in_flight
                .is_some()
    }

    pub fn supervisor_inspection_state(&self) -> &ParallelModeSupervisorInspectionState {
        &self.supervisor_inspection_state
    }

    pub fn last_automation_trigger(&self) -> Option<ParallelModeAutomationTrigger> {
        self.last_automation_trigger
    }

    pub fn last_dispatch_withheld_reason(&self) -> Option<&str> {
        self.last_dispatch_withheld_reason.as_deref()
    }

    pub fn clear_dispatch_withheld_reason(&mut self) {
        self.last_dispatch_withheld_reason = None;
    }

    pub fn continue_post_turn_queue(
        &mut self,
        workspace_directory: String,
        signal: Option<ParallelModePostTurnQueueSignal>,
        auto_follow_prompt_queued: bool,
        has_actionable_queue_head: bool,
    ) -> ParallelModePostTurnQueueContinuationOutcome {
        self.handle_post_turn_queue_continuation(
            workspace_directory,
            signal,
            auto_follow_prompt_queued,
            has_actionable_queue_head,
        )
    }

    fn handle_post_turn_queue_continuation(
        &mut self,
        workspace_directory: String,
        signal: Option<ParallelModePostTurnQueueSignal>,
        auto_follow_prompt_queued: bool,
        has_actionable_queue_head: bool,
    ) -> ParallelModePostTurnQueueContinuationOutcome {
        let command = ParallelModeControlPlaneCommand::ContinuePostTurnQueue {
            workspace_directory,
            signal,
            auto_follow_prompt_queued,
            has_actionable_queue_head,
        };
        let outcome = self.runtime.handle(command);
        let consume_auto_follow_prompt = outcome.events.iter().any(|event| {
            matches!(
                event,
                ParallelModeControlPlaneEvent::PostTurnAutoFollowPromptConsumed
            )
        });
        let presentation_events = self.drain_outcome(outcome);
        ParallelModePostTurnQueueContinuationOutcome {
            auto_follow_prompt_consumed: consume_auto_follow_prompt,
            presentation_events,
        }
    }

    pub fn handle_command(
        &mut self,
        command: ParallelModeControlPlaneCommand,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let outcome = self.runtime.handle(command);
        self.drain_outcome(outcome)
    }

    pub fn handle_background_event(
        &mut self,
        event: ParallelModeControlPlaneBackgroundEvent,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        match event {
            ParallelModeControlPlaneBackgroundEvent::EnterProgress {
                workspace_directory,
                epoch_id,
                effect_id,
                readiness_snapshot,
                loading_stage,
                status_text,
            } => self.enter_progress(
                workspace_directory,
                epoch_id,
                effect_id,
                readiness_snapshot,
                loading_stage,
                status_text,
            ),
            ParallelModeControlPlaneBackgroundEvent::Entered {
                workspace_directory,
                epoch_id,
                effect_id,
                mode_was_enabled,
                readiness_snapshot,
                supervisor_snapshot,
                status_text,
                initial_pool_reset_completed,
                has_actionable_queue_head,
                orchestrator_tick_signature,
            } => self.entry_completed(ParallelModeEntryResult {
                workspace_directory,
                epoch_id,
                effect_id,
                mode_was_enabled,
                readiness_snapshot,
                supervisor_snapshot: *supervisor_snapshot,
                status_text,
                initial_pool_reset_completed,
                has_actionable_queue_head,
                follow_up_tick_signature: orchestrator_tick_signature,
            }),
            ParallelModeControlPlaneBackgroundEvent::SupervisorInspectionCompleted {
                correlation,
                result,
            } => self.supervisor_inspection_completed(correlation, result),
            ParallelModeControlPlaneBackgroundEvent::PendingDispatchWakePolled {
                correlation,
                result,
                distributor_retry_signature,
            } => {
                self.pending_dispatch_wake_polled(correlation, result, distributor_retry_signature)
            }
            ParallelModeControlPlaneBackgroundEvent::DispatchMutationCompleted {
                correlation,
                result,
            } => {
                let outcome = self.runtime.handle(
                    ParallelModeControlPlaneCommand::DispatchMutationCompleted {
                        correlation,
                        result,
                    },
                );
                self.drain_outcome(outcome)
            }
            ParallelModeControlPlaneBackgroundEvent::SupervisorSnapshotRefreshed {
                workspace_directory,
                epoch_id,
                effect_id,
                supervisor_snapshot,
                orchestrator_tick_signature,
            } => self.supervisor_snapshot_refreshed(
                workspace_directory,
                epoch_id,
                effect_id,
                *supervisor_snapshot,
                orchestrator_tick_signature,
            ),
            ParallelModeControlPlaneBackgroundEvent::OrchestratorWakeCompleted {
                workspace_directory,
                effect_id,
                readiness_snapshot,
                supervisor_snapshot,
                outcome,
                orchestrator_tick_signature,
            } => self.orchestrator_wake_completed(
                workspace_directory,
                effect_id,
                readiness_snapshot,
                *supervisor_snapshot,
                outcome,
                orchestrator_tick_signature,
            ),
            ParallelModeControlPlaneBackgroundEvent::WorkerEvent {
                event,
                has_actionable_queue_head,
            } => self.worker_event_received(event, has_actionable_queue_head),
            ParallelModeControlPlaneBackgroundEvent::ConversationRuntimeNotice {
                workspace_directory,
                epoch_id,
                effect_id,
                notice,
            } => self.intermediate_runtime_notice(workspace_directory, epoch_id, effect_id, notice),
            ParallelModeControlPlaneBackgroundEvent::OrchestratorTickCompleted {
                workspace_directory,
                epoch_id,
                effect_id,
                blocked,
                notices,
            } => self.orchestrator_tick_completed(
                workspace_directory,
                epoch_id,
                effect_id,
                blocked,
                notices,
            ),
            ParallelModeControlPlaneBackgroundEvent::EffectFailed {
                workspace_directory,
                epoch_id,
                effect_id,
                error,
            } => self.effect_failed(workspace_directory, epoch_id, effect_id, error),
        }
    }

    pub fn tick(
        &mut self,
        now: Instant,
        workspace_directory: String,
        activity_pulse_visible: bool,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let mut events = Vec::new();
        let original_cleanup = self.runtime.oldest_unsettled_dispatch_cleanup();
        let cleanup_retry_due = original_cleanup.is_some() && self.cleanup_retry_interval_due(now);
        if cleanup_retry_due && self.cleanup_retry_deferred && !self.control_effect_in_flight() {
            events.extend(self.start_cleanup_retry(
                now,
                original_cleanup.expect("due cleanup retry must retain its correlation"),
            ));
            return events;
        }
        if self.supervisor_refresh_due(now, activity_pulse_visible) {
            self.last_supervisor_refresh_at = Some(now);
            events.extend(self.handle_command(
                ParallelModeControlPlaneCommand::RefreshSupervisor {
                    workspace_directory: workspace_directory.clone(),
                },
            ));
        }
        if self.orchestrator_wake_poll_due(now) {
            self.last_orchestrator_wake_poll_at = Some(now);
            events.extend(self.poll_pending_dispatch_wake(workspace_directory, None));
        }
        if cleanup_retry_due {
            if self.control_effect_in_flight() {
                self.cleanup_retry_deferred = true;
            } else {
                events.extend(self.start_cleanup_retry(
                    now,
                    original_cleanup.expect("due cleanup retry must retain its correlation"),
                ));
            }
        } else if original_cleanup.is_none() {
            self.cleanup_retry_deferred = false;
        }
        events
    }

    /*
     * `tick` 이 다음에 할 일의 마감 시각이다 (plan 19 Q3-4). 호스트는 이 시각까지만 잔다. 조건은 `tick` 과 같다:
     * 끝나지 않은 배분 정리의 재시도, 감독 화면을 볼 때의 새로 고침, 배분할 수 있을 때의 깨움 확인이다. 제어 효과가
     * 진행 중이라 `tick` 이 아무것도 못 하는 일은 마감에서 뺀다. 그 효과의 완료 이벤트가 호스트를 깨운다. epoch 가
     * 없으면 새로 고침 명령은 버려지므로 그때도 마감이 없다. 마감이 있는데 `tick` 이 시각을 넘기지 않으면 호스트가
     * 쉬지 않고 돈다.
     */
    pub fn next_deadline(&self, now: Instant, activity_pulse_visible: bool) -> Option<Instant> {
        let after_interval =
            |last: Option<Instant>| last.map_or(now, |last| last + CONTROL_PLANE_TICK_INTERVAL);
        let cleanup_retry = (self.runtime.oldest_unsettled_dispatch_cleanup().is_some()
            && !self.control_effect_in_flight())
        .then(|| after_interval(self.last_cleanup_retry_at));
        let supervisor_refresh = (activity_pulse_visible
            && self.current_epoch_id().is_some()
            && !self.non_poll_control_effect_in_flight())
        .then(|| after_interval(self.last_supervisor_refresh_at));
        let wake_poll = self
            .pending_dispatch_poll_ready()
            .then(|| after_interval(self.last_orchestrator_wake_poll_at));
        [cleanup_retry, supervisor_refresh, wake_poll]
            .into_iter()
            .flatten()
            .min()
    }

    fn pending_dispatch_poll_ready(&self) -> bool {
        ParallelModeControlPlaneAggregate::pending_dispatch_poll_readiness(
            self.mode_enabled(),
            self.current_epoch_id().is_some(),
            self.runtime.store().projection_ready,
            self.control_effect_in_flight(),
        ) == ParallelModePendingDispatchPollDecision::Ready
    }

    fn cleanup_retry_interval_due(&self, now: Instant) -> bool {
        self.last_cleanup_retry_at
            .is_none_or(|last_retry| now.duration_since(last_retry) >= CONTROL_PLANE_TICK_INTERVAL)
    }

    fn start_cleanup_retry(
        &mut self,
        now: Instant,
        original_cleanup: ParallelModeDispatchCleanupCorrelation,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        self.last_cleanup_retry_at = Some(now);
        self.cleanup_retry_deferred = false;
        self.handle_command(
            ParallelModeControlPlaneCommand::RetryUnsettledDispatchCleanup { original_cleanup },
        )
    }

    pub fn supervisor_refresh_due(&self, now: Instant, activity_pulse_visible: bool) -> bool {
        if self.non_poll_control_effect_in_flight() {
            return false;
        }
        if !activity_pulse_visible {
            return false;
        }

        self.last_supervisor_refresh_at.is_none_or(|last_refresh| {
            now.duration_since(last_refresh) >= CONTROL_PLANE_TICK_INTERVAL
        })
    }

    pub fn orchestrator_wake_poll_due(&self, now: Instant) -> bool {
        if self.control_effect_in_flight() {
            return false;
        }

        self.last_orchestrator_wake_poll_at
            .is_none_or(|last_poll| now.duration_since(last_poll) >= CONTROL_PLANE_TICK_INTERVAL)
    }

    pub fn poll_pending_dispatch_wake(
        &mut self,
        workspace_directory: String,
        follow_up_tick_signature: Option<String>,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        if !self.pending_dispatch_poll_ready() {
            return Vec::new();
        }
        self.handle_command(ParallelModeControlPlaneCommand::PollPendingDispatchWake {
            workspace_directory,
            follow_up_tick_signature,
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn force_mode_for_test(&mut self, workspace_directory: impl Into<String>, enabled: bool) {
        let workspace_directory = workspace_directory.into();
        self.runtime
            .force_mode_for_test(workspace_directory.clone(), enabled);
        if enabled {
            if let Some(epoch_id) = self.runtime.store().current_epoch_id {
                self.effect_runner
                    .activate_epoch(&workspace_directory, epoch_id);
            }
        } else {
            self.effect_runner.cancel_epoch(&workspace_directory);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_failed_cleanup_for_test(&mut self, workspace_directory: &str, epoch_id: u64) {
        self.runtime
            .record_failed_cleanup_for_test(workspace_directory, epoch_id);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn force_epoch_for_test(&mut self, workspace_directory: impl Into<String>, epoch_id: u64) {
        let workspace_directory = workspace_directory.into();
        self.runtime
            .force_epoch_for_test(workspace_directory.clone(), epoch_id);
        self.effect_runner
            .activate_epoch(&workspace_directory, epoch_id);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn force_supervisor_refresh_in_flight_for_test(
        &mut self,
        workspace_directory: impl Into<String>,
        epoch_id: u64,
    ) -> ParallelModeControlPlaneEffectId {
        let workspace_directory = workspace_directory.into();
        let effect_id = self
            .runtime
            .force_supervisor_refresh_in_flight_for_test(workspace_directory.clone(), epoch_id);
        self.effect_runner
            .activate_epoch(&workspace_directory, epoch_id);
        effect_id
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn force_parallel_entry_in_flight_for_test(
        &mut self,
        workspace_directory: impl Into<String>,
        epoch_id: u64,
    ) -> ParallelModeControlPlaneEffectId {
        let workspace_directory = workspace_directory.into();
        let effect_id = self
            .runtime
            .force_parallel_entry_in_flight_for_test(workspace_directory.clone(), epoch_id);
        self.effect_runner
            .activate_epoch(&workspace_directory, epoch_id);
        effect_id
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn force_readiness_snapshot_for_test(
        &mut self,
        readiness_snapshot: ParallelModeReadinessSnapshot,
    ) {
        self.readiness_snapshot = Some(readiness_snapshot);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn readiness_snapshot_for_test(&self) -> Option<ParallelModeReadinessSnapshot> {
        self.readiness_snapshot.clone()
    }

    fn enter_progress(
        &mut self,
        workspace_directory: String,
        epoch_id: u64,
        effect_id: ParallelModeControlPlaneEffectId,
        readiness_snapshot: Option<ParallelModeReadinessSnapshot>,
        loading_stage: ParallelModeControlPlaneLoadingStage,
        status_text: String,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        if !self.event_targets_current_effect(&workspace_directory, epoch_id, effect_id) {
            return Vec::new();
        }
        if let Some(readiness_snapshot) = readiness_snapshot.as_ref() {
            self.readiness_snapshot = Some(readiness_snapshot.clone());
        }
        vec![ParallelModeControlPlanePresentationEvent::EnterProgress {
            workspace_directory,
            epoch_id,
            effect_id,
            readiness_snapshot,
            loading_stage,
            status_text,
        }]
    }

    fn intermediate_runtime_notice(
        &self,
        workspace_directory: String,
        epoch_id: u64,
        effect_id: ParallelModeControlPlaneEffectId,
        notice: String,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        if !self.event_targets_current_effect(&workspace_directory, epoch_id, effect_id) {
            return Vec::new();
        }
        vec![
            ParallelModeControlPlanePresentationEvent::ConversationRuntimeNotice {
                workspace_directory,
                notice,
            },
        ]
    }

    fn entry_completed(
        &mut self,
        result: ParallelModeEntryResult,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let ParallelModeEntryResult {
            workspace_directory,
            epoch_id,
            effect_id,
            mode_was_enabled,
            readiness_snapshot,
            supervisor_snapshot,
            status_text,
            initial_pool_reset_completed,
            has_actionable_queue_head,
            follow_up_tick_signature,
        } = result;

        if !self.event_targets_active_workspace(&workspace_directory) {
            let outcome = self
                .runtime
                .handle(ParallelModeControlPlaneCommand::EntryCompleted {
                    workspace_directory,
                    epoch_id,
                    effect_id,
                    mode_enabled: false,
                    mode_was_enabled,
                    initial_pool_reset_completed: false,
                    has_actionable_queue_head: false,
                    follow_up_tick_signature: None,
                });
            return self.drain_outcome(outcome);
        }

        let mode_enabled = readiness_snapshot.allows_parallel_mode();
        let outcome = self
            .runtime
            .handle(ParallelModeControlPlaneCommand::EntryCompleted {
                workspace_directory: workspace_directory.clone(),
                epoch_id,
                effect_id,
                mode_enabled,
                mode_was_enabled,
                initial_pool_reset_completed,
                has_actionable_queue_head,
                follow_up_tick_signature,
            });
        if !outcome_effect_completed(&outcome, effect_id) {
            return self.drain_outcome(outcome);
        }

        self.readiness_snapshot = Some(readiness_snapshot.clone());
        let mut events = vec![
            ParallelModeControlPlanePresentationEvent::ReadinessSnapshotChanged {
                workspace_directory: workspace_directory.clone(),
                snapshot: readiness_snapshot,
            },
            ParallelModeControlPlanePresentationEvent::SupervisorSnapshotChanged {
                workspace_directory: workspace_directory.clone(),
                snapshot: Box::new(supervisor_snapshot),
            },
            ParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
                workspace_directory: workspace_directory.clone(),
            },
            ParallelModeControlPlanePresentationEvent::StatusShown {
                workspace_directory,
                status_text,
            },
        ];
        events.extend(self.drain_outcome(outcome));
        events
    }

    fn supervisor_snapshot_refreshed(
        &mut self,
        workspace_directory: String,
        epoch_id: u64,
        effect_id: ParallelModeControlPlaneEffectId,
        supervisor_snapshot: ParallelModeSupervisorSnapshot,
        follow_up_tick_signature: Option<String>,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        if !self.event_targets_active_workspace(&workspace_directory) {
            let outcome = self
                .runtime
                .handle(ParallelModeControlPlaneCommand::Disable {
                    workspace_directory,
                });
            return self.drain_outcome(outcome);
        }

        let outcome = self.runtime.handle(
            ParallelModeControlPlaneCommand::SupervisorSnapshotRefreshCompleted {
                workspace_directory: workspace_directory.clone(),
                epoch_id,
                effect_id,
                follow_up_tick_signature,
            },
        );
        if !outcome_effect_completed(&outcome, effect_id) {
            return self.drain_outcome(outcome);
        }

        let mut events = vec![
            ParallelModeControlPlanePresentationEvent::SupervisorSnapshotChanged {
                workspace_directory,
                snapshot: Box::new(supervisor_snapshot),
            },
        ];
        events.extend(self.drain_outcome(outcome));
        events
    }

    fn supervisor_inspection_completed(
        &mut self,
        correlation: ParallelModeSupervisorInspectionCorrelation,
        result: Result<ParallelModeSupervisorInspectionSnapshot, String>,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let show_status = match &self.supervisor_inspection_state {
            ParallelModeSupervisorInspectionState::Loading {
                correlation: pending,
                show_status,
            } if pending == &correlation => *show_status,
            _ => false,
        };
        let outcome = self.runtime.handle(
            ParallelModeControlPlaneCommand::SupervisorInspectionCompleted {
                correlation: correlation.clone(),
                succeeded: result.is_ok(),
            },
        );
        let Some(projection_current) =
            outcome_supervisor_inspection_projection_is_current(&outcome, &correlation)
        else {
            return self.drain_outcome(outcome);
        };
        if !projection_current {
            self.supervisor_inspection_state = ParallelModeSupervisorInspectionState::Idle;
            return self.drain_outcome(outcome);
        }

        let mut events = match result {
            Ok(snapshot) => {
                self.supervisor_inspection_state = ParallelModeSupervisorInspectionState::Ready {
                    correlation: correlation.clone(),
                };
                if correlation.epoch_id.is_some() {
                    self.readiness_snapshot = Some(snapshot.readiness_snapshot.clone());
                }
                let mut events = vec![
                    ParallelModeControlPlanePresentationEvent::ReadinessSnapshotChanged {
                        workspace_directory: correlation.workspace_directory.clone(),
                        snapshot: snapshot.readiness_snapshot.clone(),
                    },
                    ParallelModeControlPlanePresentationEvent::SupervisorSnapshotChanged {
                        workspace_directory: correlation.workspace_directory.clone(),
                        snapshot: snapshot.supervisor_snapshot,
                    },
                ];
                if show_status {
                    events.push(ParallelModeControlPlanePresentationEvent::StatusShown {
                        workspace_directory: correlation.workspace_directory,
                        status_text: format!(
                            "parallel readiness refreshed / state: {}",
                            snapshot.readiness_snapshot.readiness_label()
                        ),
                    });
                }
                events
            }
            Err(error) => {
                self.supervisor_inspection_state = ParallelModeSupervisorInspectionState::Failed {
                    correlation: correlation.clone(),
                    error: error.clone(),
                };
                vec![ParallelModeControlPlanePresentationEvent::StatusShown {
                    workspace_directory: correlation.workspace_directory,
                    status_text: format!(
                        "parallel readiness refresh failed / {error} / press Ctrl+R to retry"
                    ),
                }]
            }
        };
        events.extend(self.drain_outcome(outcome));
        events
    }

    fn pending_dispatch_wake_polled(
        &mut self,
        correlation: ParallelModePendingDispatchPollCorrelation,
        result: Result<Option<super::ParallelModeControlPlaneWake>, String>,
        distributor_retry_signature: Option<String>,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let outcome =
            self.runtime
                .handle(ParallelModeControlPlaneCommand::PendingDispatchWakePolled {
                    correlation,
                    result,
                    distributor_retry_signature,
                });
        self.drain_outcome(outcome)
    }

    fn orchestrator_wake_completed(
        &mut self,
        workspace_directory: String,
        effect_id: ParallelModeControlPlaneEffectId,
        readiness_snapshot: ParallelModeReadinessSnapshot,
        supervisor_snapshot: ParallelModeSupervisorSnapshot,
        outcome: ParallelModeDispatchOutcome,
        follow_up_tick_signature: Option<String>,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        if !self.event_targets_active_workspace(&workspace_directory) {
            let runtime_outcome = self
                .runtime
                .handle(ParallelModeControlPlaneCommand::Disable {
                    workspace_directory,
                });
            return self.drain_outcome(runtime_outcome);
        }

        let mode_enabled = readiness_snapshot.allows_parallel_mode();
        let runtime_outcome =
            self.runtime
                .handle(ParallelModeControlPlaneCommand::OrchestratorWakeCompleted {
                    workspace_directory: workspace_directory.clone(),
                    epoch_id: outcome.epoch_id,
                    effect_id,
                    mode_enabled,
                    follow_up_tick_signature,
                });
        if !outcome_effect_completed(&runtime_outcome, effect_id) {
            return self.drain_outcome(runtime_outcome);
        }

        self.readiness_snapshot = Some(readiness_snapshot.clone());
        self.record_dispatch_completed(&workspace_directory, &outcome);
        let status_text = format!(
            "parallel mode: dispatch refreshed / trigger: {} / {}",
            outcome.trigger.label(),
            outcome.status_detail()
        );
        let mut events = vec![
            ParallelModeControlPlanePresentationEvent::ReadinessSnapshotChanged {
                workspace_directory: workspace_directory.clone(),
                snapshot: readiness_snapshot,
            },
            ParallelModeControlPlanePresentationEvent::SupervisorSnapshotChanged {
                workspace_directory: workspace_directory.clone(),
                snapshot: Box::new(supervisor_snapshot),
            },
            ParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
                workspace_directory: workspace_directory.clone(),
            },
            ParallelModeControlPlanePresentationEvent::StatusShown {
                workspace_directory,
                status_text,
            },
        ];
        events.extend(self.drain_outcome(runtime_outcome));
        events
    }

    fn worker_event_received(
        &mut self,
        event: ParallelModeControlPlaneWorkerEvent,
        has_actionable_queue_head: bool,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let outcome = self
            .runtime
            .handle(ParallelModeControlPlaneCommand::WorkerEventReceived {
                event,
                has_actionable_queue_head,
            });
        self.drain_outcome(outcome)
    }

    fn orchestrator_tick_completed(
        &mut self,
        workspace_directory: String,
        epoch_id: u64,
        effect_id: ParallelModeControlPlaneEffectId,
        blocked: bool,
        notices: Vec<String>,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        if !self.event_targets_active_workspace(&workspace_directory) {
            let outcome = self
                .runtime
                .handle(ParallelModeControlPlaneCommand::Disable {
                    workspace_directory,
                });
            return self.drain_outcome(outcome);
        }

        let outcome =
            self.runtime
                .handle(ParallelModeControlPlaneCommand::OrchestratorTickCompleted {
                    workspace_directory: workspace_directory.clone(),
                    epoch_id,
                    effect_id,
                    blocked,
                });
        if !outcome_effect_completed(&outcome, effect_id) {
            return self.drain_outcome(outcome);
        }

        let notice_count = notices.len();
        let status_text = if blocked {
            format!("parallel mode: distributor retry blocked / notices: {notice_count}")
        } else {
            format!("parallel mode: distributor retry completed / notices: {notice_count}")
        };
        let mut events: Vec<_> = notices
            .into_iter()
            .map(
                |notice| ParallelModeControlPlanePresentationEvent::ConversationRuntimeNotice {
                    workspace_directory: workspace_directory.clone(),
                    notice,
                },
            )
            .collect();
        events.push(
            ParallelModeControlPlanePresentationEvent::PlanningRuntimeRefreshRequested {
                workspace_directory: workspace_directory.clone(),
            },
        );
        events.push(ParallelModeControlPlanePresentationEvent::StatusShown {
            workspace_directory,
            status_text,
        });
        events.extend(self.drain_outcome(outcome));
        events
    }

    fn effect_failed(
        &mut self,
        workspace_directory: String,
        epoch_id: u64,
        effect_id: ParallelModeControlPlaneEffectId,
        error: String,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let outcome = self
            .runtime
            .handle(ParallelModeControlPlaneCommand::EffectFailed {
                workspace_directory: workspace_directory.clone(),
                epoch_id,
                effect_id,
            });
        if !outcome_effect_completed(&outcome, effect_id) {
            return self.drain_outcome(outcome);
        }

        let mut events = vec![ParallelModeControlPlanePresentationEvent::StatusShown {
            workspace_directory,
            status_text: format!("parallel mode: operation failed / {error} / retry available"),
        }];
        events.extend(self.drain_outcome(outcome));
        events
    }

    fn drain_outcome(
        &mut self,
        outcome: ParallelModeControlPlaneRuntimeOutcome,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let mut presentation_events = self.reduce_runtime_events(outcome.events);
        for effect in outcome.effects {
            presentation_events.extend(self.run_effect(effect));
        }
        presentation_events
    }

    fn reduce_runtime_events(
        &mut self,
        events: Vec<ParallelModeControlPlaneEvent>,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        let mut presentation_events = Vec::new();
        for event in events {
            match event {
                ParallelModeControlPlaneEvent::StaleCommandDropped {
                    workspace_directory,
                    epoch_id,
                    reason,
                } => {
                    event_log::emit_lazy("parallel_control_plane_stale_command_dropped", || {
                        serde_json::json!({
                            "workspace": workspace_directory,
                            "epoch_id": epoch_id,
                            "reason": reason,
                        })
                    });
                }
                ParallelModeControlPlaneEvent::EffectStarted { effect_id } => {
                    event_log::emit_lazy("parallel_control_plane_effect_started", || {
                        serde_json::json!({
                            "sequence": effect_id.sequence,
                            "kind": effect_id.kind,
                        })
                    });
                }
                ParallelModeControlPlaneEvent::EffectCompleted { effect_id } => {
                    event_log::emit_lazy("parallel_control_plane_effect_completed", || {
                        serde_json::json!({
                            "sequence": effect_id.sequence,
                            "kind": effect_id.kind,
                        })
                    });
                }
                ParallelModeControlPlaneEvent::DispatchWithheld { trigger, reason } => {
                    self.record_dispatch_withheld(trigger, &reason);
                    if let Some(workspace_directory) =
                        self.runtime.store().workspace_directory.clone()
                    {
                        presentation_events.push(
                            ParallelModeControlPlanePresentationEvent::StatusShown {
                                workspace_directory,
                                status_text: format!("parallel mode: dispatch withheld / {reason}"),
                            },
                        );
                    }
                }
                ParallelModeControlPlaneEvent::DispatchCommandQueued {
                    workspace_directory,
                    trigger,
                    inserted_count,
                    reason,
                } => {
                    self.last_automation_trigger = Some(trigger);
                    self.last_dispatch_withheld_reason = None;
                    event_log::emit_lazy("parallel_orchestrator_wake_queued", || {
                        serde_json::json!({
                            "trigger": trigger.label(),
                            "workspace": &workspace_directory,
                            "epoch_id": self.current_epoch_id(),
                            "inserted_count": inserted_count,
                            "reason": "application control-plane effect",
                        })
                    });
                    presentation_events.push(
                        ParallelModeControlPlanePresentationEvent::StatusShown {
                            workspace_directory,
                            status_text: format!("parallel mode: dispatch deferred / {reason}"),
                        },
                    );
                }
                ParallelModeControlPlaneEvent::DispatchCommandsCancelled {
                    workspace_directory,
                    epoch_id,
                    cancelled_count,
                } => {
                    event_log::emit_lazy("parallel_dispatch_commands_cancelled", || {
                        serde_json::json!({
                            "workspace": workspace_directory,
                            "epoch_id": epoch_id,
                            "cancelled_count": cancelled_count,
                        })
                    });
                }
                ParallelModeControlPlaneEvent::DispatchMutationFailed {
                    operation_id,
                    workspace_directory,
                    epoch_id,
                    trigger,
                    reason,
                    presentation_current,
                    cleanup_correlation,
                } => {
                    event_log::emit_lazy("parallel_dispatch_mutation_failed", || {
                        serde_json::json!({
                            "workspace": &workspace_directory,
                            "epoch_id": epoch_id,
                            "operation_id": operation_id,
                            "trigger": trigger.map(|value| value.label()),
                            "reason": &reason,
                            "presentation_current": presentation_current,
                            "cleanup_correlation": &cleanup_correlation,
                        })
                    });
                    if presentation_current {
                        self.record_dispatch_withheld(trigger, &reason);
                        presentation_events.push(
                            ParallelModeControlPlanePresentationEvent::StatusShown {
                                workspace_directory,
                                status_text: format!("parallel mode: dispatch withheld / {reason}"),
                            },
                        );
                    }
                    if cleanup_correlation.is_some() {
                        presentation_events.push(
                            ParallelModeControlPlanePresentationEvent::GlobalRuntimeNoticesChanged,
                        );
                    }
                }
                ParallelModeControlPlaneEvent::DispatchCleanupSettled {
                    original_cleanup,
                    retry_operation_id,
                } => {
                    event_log::emit_lazy("parallel_dispatch_cleanup_settled", || {
                        serde_json::json!({
                            "workspace": &original_cleanup.workspace_directory,
                            "epoch_id": original_cleanup.epoch_id,
                            "operation_id": original_cleanup.operation_id,
                            "command_identity": &original_cleanup.command_identity,
                            "retry_operation_id": retry_operation_id,
                        })
                    });
                    presentation_events.push(
                        ParallelModeControlPlanePresentationEvent::GlobalRuntimeNoticesChanged,
                    );
                }
                ParallelModeControlPlaneEvent::PostTurnAutoFollowPromptConsumed => {
                    presentation_events.push(
                        ParallelModeControlPlanePresentationEvent::PostTurnAutoFollowPromptConsumed,
                    );
                }
                ParallelModeControlPlaneEvent::PostTurnDispatchRequested {
                    workspace_directory,
                    epoch_id,
                } => {
                    self.clear_dispatch_withheld_reason();
                    presentation_events.push(
                        ParallelModeControlPlanePresentationEvent::StatusShown {
                            workspace_directory,
                            status_text: format!(
                                "parallel mode: automation epoch {epoch_id} opened / dispatching accepted queue"
                            ),
                        },
                    );
                }
                ParallelModeControlPlaneEvent::ConversationRuntimeNotice {
                    workspace_directory,
                    notice,
                } => {
                    presentation_events.push(
                        ParallelModeControlPlanePresentationEvent::ConversationRuntimeNotice {
                            workspace_directory,
                            notice,
                        },
                    );
                }
                ParallelModeControlPlaneEvent::ModeDisabled {
                    workspace_directory,
                } => {
                    self.effect_runner.cancel_epoch(&workspace_directory);
                    self.readiness_snapshot = None;
                    self.supervisor_inspection_state = ParallelModeSupervisorInspectionState::Idle;
                    presentation_events.push(
                        ParallelModeControlPlanePresentationEvent::ModeDisabled {
                            workspace_directory,
                        },
                    );
                }
                ParallelModeControlPlaneEvent::EpochOpened {
                    workspace_directory,
                    epoch_id,
                } => {
                    self.supervisor_inspection_state = ParallelModeSupervisorInspectionState::Idle;
                    self.effect_runner
                        .activate_epoch(&workspace_directory, epoch_id);
                }
                ParallelModeControlPlaneEvent::EpochClosed {
                    workspace_directory,
                    ..
                } => {
                    self.effect_runner.cancel_epoch(&workspace_directory);
                    self.readiness_snapshot = None;
                    self.supervisor_inspection_state = ParallelModeSupervisorInspectionState::Idle;
                }
                ParallelModeControlPlaneEvent::SupervisorInspectionStarted {
                    correlation,
                    show_status,
                } => {
                    self.supervisor_inspection_state =
                        ParallelModeSupervisorInspectionState::Loading {
                            correlation: correlation.clone(),
                            show_status,
                        };
                    if show_status {
                        presentation_events.push(
                            ParallelModeControlPlanePresentationEvent::StatusShown {
                                workspace_directory: correlation.workspace_directory,
                                status_text:
                                    "parallel readiness refresh: loading / current board preserved"
                                        .to_string(),
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        presentation_events
    }

    fn run_effect(
        &mut self,
        effect: ParallelModeControlPlaneEffect,
    ) -> Vec<ParallelModeControlPlanePresentationEvent> {
        match effect {
            ParallelModeControlPlaneEffect::EnterParallelMode {
                effect_id,
                workspace_directory,
                epoch_id,
                mode_was_enabled,
                initial_pool_reset_required,
            } => {
                self.effect_runner.spawn_entry(
                    workspace_directory,
                    epoch_id,
                    effect_id,
                    mode_was_enabled,
                    initial_pool_reset_required,
                );
                Vec::new()
            }
            ParallelModeControlPlaneEffect::RefreshSupervisor {
                effect_id,
                workspace_directory,
                epoch_id,
            } => {
                let Some(readiness_snapshot) = self.readiness_snapshot.clone() else {
                    let outcome = self.runtime.handle(
                        ParallelModeControlPlaneCommand::SupervisorSnapshotRefreshCompleted {
                            workspace_directory,
                            epoch_id,
                            effect_id,
                            follow_up_tick_signature: None,
                        },
                    );
                    return self.drain_outcome(outcome);
                };
                self.effect_runner.spawn_supervisor_snapshot_refresh(
                    workspace_directory,
                    readiness_snapshot,
                    self.mode_enabled(),
                    epoch_id,
                    effect_id,
                );
                Vec::new()
            }
            ParallelModeControlPlaneEffect::InspectSupervisor {
                correlation,
                mode_enabled,
                reconcile_pool,
            } => {
                self.effect_runner.spawn_supervisor_inspection(
                    correlation,
                    mode_enabled,
                    reconcile_pool,
                );
                Vec::new()
            }
            ParallelModeControlPlaneEffect::RunOrchestrator { effect_id, wake } => {
                if wake.enqueue_trigger.is_some() || self.last_automation_trigger.is_none() {
                    self.last_automation_trigger = Some(wake.trigger);
                }
                self.last_dispatch_withheld_reason = None;
                event_log::emit_lazy("parallel_dispatch_requested", || {
                    serde_json::json!({
                        "trigger": wake.trigger.label(),
                        "workspace": &wake.workspace_directory,
                        "epoch_id": wake.epoch_id,
                        "effect_sequence": effect_id.sequence,
                    })
                });
                self.effect_runner.spawn_orchestrator_wake(
                    wake.workspace_directory,
                    wake.trigger,
                    wake.epoch_id,
                    wake.enqueue_trigger,
                    effect_id,
                );
                Vec::new()
            }
            ParallelModeControlPlaneEffect::RunOrchestratorTick {
                effect_id,
                workspace_directory,
                epoch_id,
                signature,
            } => {
                self.effect_runner.spawn_orchestrator_tick(
                    workspace_directory,
                    signature,
                    epoch_id,
                    effect_id,
                );
                Vec::new()
            }
            ParallelModeControlPlaneEffect::PollPendingDispatchWake { correlation } => {
                self.effect_runner
                    .spawn_pending_dispatch_wake_poll(correlation);
                Vec::new()
            }
            ParallelModeControlPlaneEffect::MutateDispatchCommands {
                correlation,
                mutation,
            } => {
                self.effect_runner
                    .spawn_dispatch_command_mutation(correlation, mutation);
                Vec::new()
            }
        }
    }

    fn event_targets_active_workspace(&self, workspace_directory: &str) -> bool {
        self.mode_enabled()
            && self.runtime.store().workspace_directory.as_deref() == Some(workspace_directory)
    }

    fn event_targets_current_effect(
        &self,
        workspace_directory: &str,
        epoch_id: u64,
        effect_id: ParallelModeControlPlaneEffectId,
    ) -> bool {
        self.event_targets_active_workspace(workspace_directory)
            && self.current_epoch_id() == Some(epoch_id)
            && self.runtime.store().effect_is_in_flight(effect_id)
    }

    fn record_dispatch_withheld(
        &mut self,
        trigger: Option<ParallelModeAutomationTrigger>,
        reason: &str,
    ) {
        self.last_automation_trigger = trigger;
        self.last_dispatch_withheld_reason = Some(reason.to_string());
        event_log::emit_lazy("parallel_dispatch_blocked", || {
            serde_json::json!({
                "trigger": trigger.map(|value| value.label()),
                "workspace": self.runtime.store().workspace_directory.as_deref(),
                "epoch_id": self.current_epoch_id(),
                "blocked_reason": reason,
            })
        });
    }

    fn record_dispatch_completed(
        &mut self,
        workspace_directory: &str,
        outcome: &ParallelModeDispatchOutcome,
    ) {
        if outcome.trigger != ParallelModeAutomationTrigger::TaskIntakeAfterEpoch
            || self.last_automation_trigger.is_none()
            || self.last_automation_trigger
                == Some(ParallelModeAutomationTrigger::TaskIntakeAfterEpoch)
        {
            self.last_automation_trigger = Some(outcome.trigger);
        }
        self.last_dispatch_withheld_reason = outcome.blocked_reason.clone();
        event_log::emit_lazy("parallel_dispatch_completed", || {
            serde_json::json!({
                "trigger": outcome.trigger.label(),
                "workspace": workspace_directory,
                "epoch_id": outcome.epoch_id,
                "idle_slot_count": outcome.idle_slot_count,
                "task_ids": &outcome.candidate_task_ids,
                "launched_count": outcome.launched_task_ids.len(),
                "blocked_reason": &outcome.blocked_reason,
            })
        });
    }
}

struct ParallelModeEntryResult {
    workspace_directory: String,
    epoch_id: u64,
    effect_id: ParallelModeControlPlaneEffectId,
    mode_was_enabled: bool,
    readiness_snapshot: ParallelModeReadinessSnapshot,
    supervisor_snapshot: ParallelModeSupervisorSnapshot,
    status_text: String,
    initial_pool_reset_completed: bool,
    has_actionable_queue_head: bool,
    follow_up_tick_signature: Option<String>,
}

fn outcome_effect_completed(
    outcome: &ParallelModeControlPlaneRuntimeOutcome,
    effect_id: ParallelModeControlPlaneEffectId,
) -> bool {
    outcome.events.iter().any(|event| {
        matches!(
            event,
            ParallelModeControlPlaneEvent::EffectCompleted {
                effect_id: completed,
            } if *completed == effect_id
        )
    })
}

fn outcome_supervisor_inspection_projection_is_current(
    outcome: &ParallelModeControlPlaneRuntimeOutcome,
    correlation: &ParallelModeSupervisorInspectionCorrelation,
) -> Option<bool> {
    outcome.events.iter().find_map(|event| {
        if let ParallelModeControlPlaneEvent::SupervisorInspectionCompleted {
            correlation: completed,
            projection_current,
            ..
        } = event
            && completed == correlation
        {
            return Some(*projection_current);
        }
        None
    })
}
