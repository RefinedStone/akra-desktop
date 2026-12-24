use crate::core::app::{
    AppCommand, AppSnapshot, CoreController, CoreDispatchOutcome, CoreEffect, CoreInput,
};

use super::input_mailbox::CoreInputReceiver;

/*
 * CoreRuntime is the crate-private headless command loop around CoreController.
 * Composition-owned facades submit commands, while background workers send
 * CoreInput back through the queue so every state change still passes through
 * the controller.
 */
pub(crate) struct CoreRuntime<E> {
    controller: CoreController,
    effect_executor: E,
    input_receiver: CoreInputReceiver,
    // A read-only binding, not another command bus or an execution authority.
    parallel_mode_source: Option<Box<dyn Fn() -> bool + Send>>,
    // 기록의 저장을 기다리는 효과이다 (#3934). 기록이 없는 호스트는 `None` 이고 효과를 바로 낸다.
    held_effects: Option<Vec<CoreEffect>>,
}

pub(crate) trait CoreEffectExecutor {
    // Bounded local effects may return an immediate completion when their mutation must remain
    // serialized with the command dispatch. Long-running provider work returns None and reports
    // completion through CoreInputSender instead.
    fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput>;
}

/// 조립은 실행기를 상자에 담아 바꿀 수 있다. 시뮬레이션 시험은 효과를 기록만 하는 실행기를 넣는다 (plan 19 Q1).
impl<E> CoreEffectExecutor for Box<E>
where
    E: CoreEffectExecutor + ?Sized,
{
    fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
        (**self).run_effect(effect)
    }
}

impl<E> CoreRuntime<E>
where
    E: CoreEffectExecutor,
{
    pub(crate) fn new(effect_executor: E, input_receiver: CoreInputReceiver) -> Self {
        Self::from_parts(CoreController::new(), effect_executor, input_receiver)
    }

    /// 동시 턴 수를 정한 core 이다. 제품은 값 1 만 쓰고, 시뮬레이션이 값 2 를 쓴다 (plan 18 Q5-3).
    #[cfg(test)]
    pub(crate) fn new_with_turn_concurrency(
        effect_executor: E,
        input_receiver: CoreInputReceiver,
        policy: crate::core::app::TurnConcurrencyPolicy,
    ) -> Self {
        Self::from_parts(
            CoreController::with_turn_concurrency(policy),
            effect_executor,
            input_receiver,
        )
    }

    fn from_parts(
        controller: CoreController,
        effect_executor: E,
        input_receiver: CoreInputReceiver,
    ) -> Self {
        Self {
            controller,
            effect_executor,
            input_receiver,
            parallel_mode_source: None,
            held_effects: None,
        }
    }

    pub(crate) fn bind_parallel_mode_source(&mut self, source: impl Fn() -> bool + Send + 'static) {
        self.parallel_mode_source = Some(Box::new(source));
    }

    pub(crate) fn snapshot(&self) -> AppSnapshot {
        self.controller.snapshot()
    }

    /// core 에 끝나지 않은 일이 있다 (plan 18 K3-5).
    pub(crate) fn has_remaining_work(&self) -> bool {
        self.controller.has_remaining_work()
    }

    /// 시작 점검이 성공한 작업 공간이다 (plan 18 K2-6). 호스트가 GitHub 리뷰 폴링 설정 시작에 쓴다.
    pub(crate) fn startup_ready_workspace(&self) -> Option<String> {
        self.controller.startup_ready_workspace()
    }

    /// core 의 다음 시계 일의 마감 시각이다 (plan 19 Q3-4). 호스트는 이 시각까지만 잔다.
    pub(crate) fn next_deadline(&self, now: std::time::Instant) -> Option<std::time::Instant> {
        self.controller.next_deadline(now)
    }

    /// 호스트가 다음에 할 턴 뒤 일이다 (plan 19 Q2-2). 호스트는 매 dispatch 뒤에 이것을 묻는다.
    pub(crate) fn next_post_turn_host_step(&self) -> Option<crate::core::app::PostTurnHostStep> {
        self.controller.next_post_turn_host_step()
    }

    /// 이 런타임의 입력 대기를 깨운다 (plan 19 Q2-4). 커널 호스트의 다른 입력함이 쓴다.
    pub(crate) fn input_waker(&self) -> super::CoreInputWaker {
        self.input_receiver.waker()
    }

    /// core 가 쌓은 판단 사건을 꺼낸다 (plan 19 Q3-2). 호스트가 dispatch 뒤에 꺼내 사건 기록에 쓴다.
    pub(crate) fn take_kernel_records(&mut self) -> Vec<crate::core::app::KernelEvent> {
        self.controller.take_kernel_records()
    }

    /// 이제부터 `waits_for_its_record` 인 효과를 내지 않고 모은다 (#3934). 호스트가 기록을 저장한 뒤에 낸다.
    pub(crate) fn hold_effects_until_recorded(&mut self) {
        self.held_effects.get_or_insert_default();
    }

    pub(crate) fn take_held_effects(&mut self) -> Vec<CoreEffect> {
        self.held_effects
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// 모아 둔 효과 하나를 낸다. 바로 끝난 효과의 완료는 호스트가 다시 dispatch 한다.
    pub(crate) fn run_held_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
        self.effect_executor.run_effect(effect)
    }

    pub(crate) fn dispatch_command(&mut self, command: AppCommand) -> CoreDispatchOutcome {
        self.dispatch_input(CoreInput::Command(command))
    }

    #[cfg(test)]
    pub(crate) fn drain_pending_inputs(&mut self, max_inputs: usize) -> Vec<CoreDispatchOutcome> {
        let mut outcomes = Vec::new();

        for _ in 0..max_inputs {
            let Some(outcome) = self.poll_pending_input() else {
                break;
            };
            outcomes.push(outcome);
        }

        outcomes
    }

    /// 입력이 올 때까지 최대 `timeout` 만큼 기다린다 (plan 18 K1-6). 런타임 호스트가 polling 대신 쓴다.
    pub(crate) fn wait_pending_input(
        &mut self,
        timeout: std::time::Duration,
    ) -> Option<CoreDispatchOutcome> {
        let input = self.input_receiver.recv_timeout(timeout).ok()?;
        Some(self.dispatch_input(input))
    }

    pub(crate) fn poll_pending_input(&mut self) -> Option<CoreDispatchOutcome> {
        let input = self.input_receiver.try_recv().ok()?;
        Some(self.dispatch_input(input))
    }

    pub(crate) fn dispatch_input(&mut self, input: CoreInput) -> CoreDispatchOutcome {
        // Linearization point for admission: AFTER receiving the input, including immediate
        // completions. Never hold the control-plane lock across a reducer or an effect.
        if let Some(read) = &self.parallel_mode_source {
            self.controller.observe_parallel_mode(read());
        }
        let mut outcome = self.controller.handle_input(input);
        let effects = outcome.effects.clone();
        for effect in effects {
            if let Some(held) = &mut self.held_effects
                && effect.waits_for_its_record()
            {
                held.push(effect);
                continue;
            }
            let Some(immediate_input) = self.effect_executor.run_effect(effect) else {
                continue;
            };
            let immediate_outcome = self.dispatch_input(immediate_input);
            outcome.events.extend(immediate_outcome.events);
            outcome.effects.extend(immediate_outcome.effects);
            outcome.snapshot = immediate_outcome.snapshot;
        }
        outcome
    }

    #[cfg(test)]
    pub(crate) fn begin_test_turn_submission(
        &mut self,
    ) -> crate::core::app::TurnSubmissionCorrelation {
        self.controller.begin_test_turn_submission()
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn test_post_turn_evaluation_is_in_flight(
        &self,
        thread_id: &str,
        completed_turn_id: &str,
    ) -> bool {
        self.controller
            .test_post_turn_evaluation_is_in_flight(thread_id, completed_turn_id)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc::TrySendError;

    use super::*;
    use crate::core::app::{
        AppEvent, ApprovalDecisionAdmission, ApprovalDecisionCorrelation, CoreEffectCompletion,
        CorePromptOrigin, GithubReviewPollCorrelation, GithubReviewPollingSetupCorrelation,
        GithubReviewPollingSetupMode, GithubReviewPollingSetupRequest,
        GithubReviewPollingSetupResult, ManualPromptPreparationAdmission,
        ManualPromptPreparationIntent, PlanningRuntimeRefreshCorrelation,
        PlanningRuntimeRefreshSnapshot, QueueAuthorityLoadCorrelation, QueueAuthoritySnapshot,
        QueueMutationCommitSnapshot, QueueMutationCorrelation, QueueMutationIntent,
        QueueMutationKind, QueueMutationResult, QueueMutationTarget, ReviewCenterLoadCorrelation,
        ReviewCenterSnapshot, SessionRenameAdmission, SessionRenameCorrelation,
        StartupAttachmentSnapshot, StartupCheckCorrelation, StartupDiagnosticSnapshot,
        StartupReadySnapshot, StartupSnapshot, StopRequestAdmission, StopRequestAttempt,
        StopRequestCorrelation, TurnSteerAdmission, TurnSteerCorrelation, TurnStreamEvent,
        TurnSubmissionAdmission, TurnSubmissionCorrelation, TurnSubmissionRequest,
    };
    use crate::core::runtime::input_mailbox::{CORE_INPUT_CHANNEL_CAPACITY, core_input_channel};
    use crate::domain::conversation::{
        ConversationApprovalDecision, ConversationApprovalRequest,
        ConversationApprovalRequestIdentity, ConversationApprovalRequestKind,
        ConversationTurnSteerRequest,
    };
    use crate::domain::github_review::{
        GithubPullRequestActivitySnapshot, GithubPullRequestPollResult, GithubPullRequestPollState,
        GithubPullRequestTarget,
    };
    use crate::domain::planning::{
        ManualPromptCorrelation, ManualPromptRequest, PlanningWorkerPanelState,
        PlanningWorkerStatus, PostTurnAutoFollowSkipReason, PostTurnContext,
        PostTurnContinuationAction, PostTurnContinuationGate, PostTurnExecution, PostTurnOutcome,
        PostTurnProvenance, PostTurnRequest, RuntimeProjection, TaskStatus,
    };
    use crate::domain::turn_terminal::{
        ConversationTurnApplicationDelivery, ConversationTurnTerminalReceipt,
    };

    #[test]
    fn core_input_channel_applies_backpressure_and_reports_disconnect() {
        let (sender, receiver) = core_input_channel();
        for _ in 0..CORE_INPUT_CHANNEL_CAPACITY {
            sender
                .try_send(CoreInput::Command(AppCommand::Noop))
                .expect("inputs within the fixed capacity should be admitted");
        }
        assert!(matches!(
            sender.try_send(CoreInput::Command(AppCommand::Noop)),
            Err(TrySendError::Full(_))
        ));
        drop(receiver);
        assert!(sender.send(CoreInput::Command(AppCommand::Noop)).is_err());
    }

    #[derive(Clone, Default)]
    struct RecordingEffectExecutor {
        effects: Rc<RefCell<Vec<CoreEffect>>>,
    }

    impl RecordingEffectExecutor {
        fn recorded_effects(&self) -> Vec<CoreEffect> {
            self.effects.borrow().clone()
        }
    }

    impl CoreEffectExecutor for RecordingEffectExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            self.effects.borrow_mut().push(effect);
            None
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateManualPromptExecutor;

    impl CoreEffectExecutor for ImmediateManualPromptExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::PrepareManualPrompt(request) = effect else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::ManualPromptPrepared(Box::new(
                    crate::domain::planning::ManualPromptOutcome::Rejected {
                        correlation: request.correlation,
                        transcript_text: request.raw_prompt,
                        runtime_projection: Box::new(
                            crate::domain::planning::RuntimeProjection::invalid("blocked"),
                        ),
                        reason: "blocked".to_string(),
                    },
                )),
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediatePostTurnExecutor;

    impl CoreEffectExecutor for ImmediatePostTurnExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::EvaluatePostTurn {
                correlation,
                request,
            } = effect
            else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::PostTurnEvaluationCompleted {
                    correlation,
                    execution: Box::new(PostTurnExecution {
                        thread_id: request.context.thread_id.clone(),
                        completed_turn_id: request.completed_turn_id.clone(),
                        runtime_projection_workspace_directory: request.workspace_directory.clone(),
                        evaluation: PostTurnOutcome {
                            provenance: PostTurnProvenance::new(request.completed_turn_id.clone()),
                            runtime_projection: request.context.current_runtime_projection.clone(),
                            planning_repair_state: None,
                            runtime_notices: Vec::new(),
                            action: PostTurnContinuationAction::SkipAutoFollow {
                                reason: PostTurnAutoFollowSkipReason::PlanningQueueDrained,
                            },
                            operator_alerts: Vec::new(),
                        },
                        planning_worker_panel_state: request.planning_worker_panel_state,
                    }),
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateReviewCenterExecutor;

    impl CoreEffectExecutor for ImmediateReviewCenterExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::LoadReviewCenter { correlation } = effect else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::ReviewCenterLoaded {
                    correlation,
                    snapshot: ReviewCenterSnapshot {
                        current_thread_reviews: Ok(Vec::new()),
                        pending_inbox: Ok(Vec::new()),
                        recent_history: Ok(Vec::new()),
                    },
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateQueueAuthorityExecutor;

    impl CoreEffectExecutor for ImmediateQueueAuthorityExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::LoadQueueAuthority { correlation } = effect else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::QueueAuthorityLoaded {
                    correlation,
                    result: Ok(Box::new(QueueAuthoritySnapshot {
                        runtime_projection:
                            crate::domain::planning::RuntimeProjection::uninitialized(),
                        planning_revision: 0,
                        tasks: Vec::new(),
                    })),
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediatePlanningRuntimeExecutor;

    impl CoreEffectExecutor for ImmediatePlanningRuntimeExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::LoadPlanningRuntime { correlation } = effect else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::PlanningRuntimeLoaded {
                    correlation,
                    result: Ok(Box::new(PlanningRuntimeRefreshSnapshot::new(
                        crate::domain::planning::RuntimeProjection::invalid("loaded"),
                    ))),
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateQueueMutationExecutor;

    impl CoreEffectExecutor for ImmediateQueueMutationExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::ExecuteQueueMutation { correlation } = effect else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::QueueMutationCompleted {
                    correlation,
                    result: Box::new(QueueMutationResult {
                        mutation: Ok(QueueMutationCommitSnapshot {
                            committed_planning_revision: 8,
                            committed_task_ids: vec!["task-1".to_string()],
                        }),
                        authority: Ok(QueueAuthoritySnapshot {
                            runtime_projection:
                                crate::domain::planning::RuntimeProjection::uninitialized(),
                            planning_revision: 8,
                            tasks: Vec::new(),
                        }),
                    }),
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateSessionRenameExecutor;

    impl CoreEffectExecutor for ImmediateSessionRenameExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::RenameSession { correlation } = effect else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::SessionRenamed {
                    correlation,
                    result: Ok(()),
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateStopRequestExecutor;

    impl CoreEffectExecutor for ImmediateStopRequestExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::RequestStopAllSessions {
                correlation,
                attempt,
            } = effect
            else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::StopRequestAttemptCompleted {
                    correlation,
                    attempt,
                    result: Ok(()),
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateApprovalDecisionExecutor;

    impl CoreEffectExecutor for ImmediateApprovalDecisionExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            let CoreEffect::SubmitApprovalDecision { correlation } = effect else {
                return None;
            };
            Some(CoreInput::EffectCompleted(
                CoreEffectCompletion::ApprovalDecisionSubmitted {
                    correlation,
                    result: Ok(()),
                },
            ))
        }
    }

    #[derive(Clone, Default)]
    struct ImmediateGithubReviewPollExecutor;

    impl CoreEffectExecutor for ImmediateGithubReviewPollExecutor {
        fn run_effect(&self, effect: CoreEffect) -> Option<CoreInput> {
            match effect {
                CoreEffect::SetupGithubReviewPolling {
                    correlation,
                    request,
                } => {
                    let target = request
                        .mode
                        .explicit_target()
                        .expect("test setup should be explicit")
                        .clone();
                    Some(CoreInput::EffectCompleted(
                        CoreEffectCompletion::GithubReviewPollingSetupCompleted {
                            correlation,
                            result: Ok(GithubReviewPollingSetupResult::Active { target }),
                        },
                    ))
                }
                CoreEffect::PollGithubReview { correlation, .. } => {
                    let target = correlation.target.clone();
                    Some(CoreInput::EffectCompleted(
                        CoreEffectCompletion::GithubReviewPollCompleted {
                            correlation,
                            result: Ok(Box::new(GithubPullRequestPollResult {
                                snapshot: GithubPullRequestActivitySnapshot {
                                    target,
                                    title: "Review poll".to_string(),
                                    url: "https://github.com/acme/widgets/pull/42".to_string(),
                                    head_branch: "feature".to_string(),
                                    base_branch: "prerelease".to_string(),
                                    events: Vec::new(),
                                },
                                changes: Vec::new(),
                                next_state: GithubPullRequestPollState {
                                    latest_submitted_at: Some("2026-07-19T10:00:00Z".to_string()),
                                    seen_events_at_latest_timestamp: Vec::new(),
                                },
                            })),
                        },
                    ))
                }
                _ => None,
            }
        }
    }

    #[test]
    fn dispatch_command_updates_state_and_runs_returned_effects() {
        let (_tx, rx) = core_input_channel();
        let effects = RecordingEffectExecutor::default();
        let mut runtime = CoreRuntime::new(effects.clone(), rx);

        let outcome = runtime.dispatch_command(AppCommand::RunStartupChecks {
            workspace_directory: "/tmp/workspace".to_string(),
        });

        assert_eq!(outcome.snapshot.startup, StartupSnapshot::Loading);
        assert_eq!(
            outcome.events,
            vec![AppEvent::StartupChanged {
                correlation: StartupCheckCorrelation::new(1, "/tmp/workspace"),
                snapshot: StartupSnapshot::Loading,
            }]
        );
        assert_eq!(
            effects.recorded_effects(),
            vec![CoreEffect::RunStartupChecks {
                correlation: StartupCheckCorrelation::new(1, "/tmp/workspace"),
            }]
        );
        assert_eq!(runtime.snapshot().startup, StartupSnapshot::Loading);
    }

    #[test]
    fn immediate_session_rename_emits_admission_before_completion() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateSessionRenameExecutor, rx);
        let correlation = SessionRenameCorrelation::new(
            1,
            crate::domain::recent_sessions::SessionRenameRequest::new("thread-1", "Renamed"),
        );

        let outcome =
            runtime.dispatch_command(AppCommand::RenameSession(correlation.request.clone()));

        assert!(matches!(
            outcome.events.as_slice(),
            [
                AppEvent::SessionRenameAdmissionResolved(SessionRenameAdmission::Accepted {
                    correlation: admitted,
                }),
                AppEvent::SessionRenameCompleted {
                    correlation: completed,
                    result: Ok(_),
                },
            ] if admitted == &correlation && completed == &correlation
        ));
    }

    #[test]
    fn submit_turn_admission_runs_exactly_one_worker_until_the_active_turn_closes() {
        let (_tx, rx) = core_input_channel();
        let effects = RecordingEffectExecutor::default();
        let mut runtime = CoreRuntime::new(effects.clone(), rx);
        let request = TurnSubmissionRequest {
            transcript_text: String::new(),
            workspace_directory: "/tmp/workspace".to_string(),
            thread_id: Some("thread-1".to_string()),
            image_paths: Vec::new(),
            prompt: "ship it".to_string(),
            prompt_origin: CorePromptOrigin::Manual,
            auto_follow_source: None,
            planning_handoff: None,
            turn_options: Default::default(),
            slot_lease_handoff: None,
        };

        let first = runtime.dispatch_command(AppCommand::SubmitTurn(Box::new(request.clone())));
        let rejected = runtime.dispatch_command(AppCommand::SubmitTurn(Box::new(request.clone())));
        let first_correlation = crate::core::app::TurnSubmissionCorrelation::new(1);

        assert!(matches!(
            first.events.as_slice(),
            [
                AppEvent::ConversationRuntimeAuthorityChanged(authority),
                AppEvent::TurnSubmissionAdmissionResolved(
                    TurnSubmissionAdmission::Accepted { correlation },
                ),
            ] if *correlation == first_correlation
                && authority.active_turn.as_ref().is_some_and(|active| {
                    active.correlation == first_correlation
                        && active.phase == crate::core::app::ActiveTurnPhase::Submitting
                        && active.workspace_directory == request.workspace_directory
                        && active.turn_id.is_none()
                        && active.prompt_origin == CorePromptOrigin::Manual
                })
                && first.snapshot.conversation_runtime == **authority
        ));
        assert_eq!(
            rejected.events,
            vec![AppEvent::TurnSubmissionAdmissionResolved(
                TurnSubmissionAdmission::RejectedActive {
                    active_correlation: first_correlation,
                },
            )]
        );
        assert!(rejected.effects.is_empty());
        assert_eq!(first.snapshot.revision, 1);
        assert_eq!(
            effects.recorded_effects(),
            vec![CoreEffect::SubmitTurn {
                correlation: first_correlation,
                request: Box::new(request.clone()),
            }]
        );

        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: first_correlation,
            event: TurnStreamEvent::Failed {
                message: "worker stopped before turn/start".to_string(),
            },
        });
        let retried = runtime.dispatch_command(AppCommand::SubmitTurn(Box::new(request.clone())));
        let retry_correlation = crate::core::app::TurnSubmissionCorrelation::new(2);

        assert!(matches!(
            retried.events.as_slice(),
            [
                AppEvent::ConversationRuntimeAuthorityChanged(authority),
                AppEvent::TurnSubmissionAdmissionResolved(
                    TurnSubmissionAdmission::Accepted { correlation },
                ),
            ] if *correlation == retry_correlation
                && authority.active_turn.as_ref().is_some_and(|active| {
                    active.correlation == retry_correlation
                        && active.phase == crate::core::app::ActiveTurnPhase::Submitting
                        && active.workspace_directory == request.workspace_directory
                        && active.turn_id.is_none()
                        && active.prompt_origin == CorePromptOrigin::Manual
                })
                && retried.snapshot.conversation_runtime == **authority
        ));
        assert_eq!(
            effects.recorded_effects(),
            vec![
                CoreEffect::SubmitTurn {
                    correlation: first_correlation,
                    request: Box::new(request.clone()),
                },
                CoreEffect::SubmitTurn {
                    correlation: retry_correlation,
                    request: Box::new(request),
                },
            ]
        );
    }

    #[test]
    fn steer_turn_admission_runs_exactly_one_worker_until_completion() {
        let (_tx, rx) = core_input_channel();
        let effects = RecordingEffectExecutor::default();
        let mut runtime = CoreRuntime::new(effects.clone(), rx);
        let submission_request = TurnSubmissionRequest {
            transcript_text: String::new(),
            workspace_directory: "/tmp/workspace".to_string(),
            thread_id: Some("thread-1".to_string()),
            image_paths: Vec::new(),
            prompt: "ship it".to_string(),
            prompt_origin: CorePromptOrigin::Manual,
            auto_follow_source: None,
            planning_handoff: None,
            turn_options: Default::default(),
            slot_lease_handoff: None,
        };
        let turn_submission = crate::core::app::TurnSubmissionCorrelation::new(1);
        runtime.dispatch_command(AppCommand::SubmitTurn(Box::new(submission_request)));
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::ThreadPrepared {
                thread_id: "thread-1".to_string(),
                title: "Core runtime".to_string(),
                cwd: "/tmp/workspace".to_string(),
                runtime_envelope: Box::default(),
            },
        });
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::default(),
            },
        });
        let request = ConversationTurnSteerRequest {
            thread_id: "thread-1".to_string(),
            expected_turn_id: "turn-1".to_string(),
            prompt: "focus the active work".to_string(),
        };

        let accepted = runtime.dispatch_command(AppCommand::SteerTurn(request.clone()));
        let rejected = runtime.dispatch_command(AppCommand::SteerTurn(request.clone()));
        let correlation = TurnSteerCorrelation::new(1, turn_submission);
        assert_eq!(
            accepted.events,
            vec![AppEvent::TurnSteerAdmissionResolved(
                TurnSteerAdmission::Accepted { correlation },
            )]
        );
        assert_eq!(
            rejected.events,
            vec![AppEvent::TurnSteerAdmissionResolved(
                TurnSteerAdmission::RejectedActive {
                    active_correlation: correlation,
                },
            )]
        );
        assert_eq!(
            effects
                .recorded_effects()
                .into_iter()
                .filter(|effect| matches!(effect, CoreEffect::SteerTurn { .. }))
                .collect::<Vec<_>>(),
            vec![CoreEffect::SteerTurn {
                correlation,
                request: request.clone(),
            }]
        );

        runtime.dispatch_input(CoreInput::EffectCompleted(
            CoreEffectCompletion::TurnSteered {
                correlation,
                result: Ok(crate::domain::conversation::ConversationTurnSteerReceipt {
                    turn_id: "turn-1".to_string(),
                }),
            },
        ));
        let retried = runtime.dispatch_command(AppCommand::SteerTurn(request.clone()));
        let retry_correlation = TurnSteerCorrelation::new(2, turn_submission);
        assert_eq!(
            retried.events,
            vec![AppEvent::TurnSteerAdmissionResolved(
                TurnSteerAdmission::Accepted {
                    correlation: retry_correlation,
                },
            )]
        );
        assert_eq!(
            effects
                .recorded_effects()
                .into_iter()
                .filter(|effect| matches!(effect, CoreEffect::SteerTurn { .. }))
                .collect::<Vec<_>>(),
            vec![
                CoreEffect::SteerTurn {
                    correlation,
                    request: request.clone(),
                },
                CoreEffect::SteerTurn {
                    correlation: retry_correlation,
                    request,
                },
            ]
        );
    }

    #[test]
    fn immediate_approval_effect_emits_admission_before_completion() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateApprovalDecisionExecutor, rx);
        let turn_submission = runtime.begin_test_turn_submission();
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::ThreadPrepared {
                thread_id: "thread-1".to_string(),
                title: "Core runtime".to_string(),
                cwd: "/tmp/workspace".to_string(),
                runtime_envelope: Box::default(),
            },
        });
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::default(),
            },
        });
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::ApprovalRequested {
                request: ConversationApprovalRequest {
                    approval_id: "approval-1".to_string(),
                    server_request_id: "server-approval-1".to_string(),
                    method: "item/commandExecution/requestApproval".to_string(),
                    kind: ConversationApprovalRequestKind::CommandExecution,
                    summary: "Command execution requested.".to_string(),
                    details: Vec::new(),
                },
            },
        });
        let correlation = ApprovalDecisionCorrelation::new(
            1,
            turn_submission,
            ConversationApprovalRequestIdentity {
                approval_id: "approval-1".to_string(),
                server_request_id: "server-approval-1".to_string(),
            },
            ConversationApprovalDecision::Accept,
        );

        let outcome = runtime.dispatch_command(AppCommand::SubmitApprovalDecision {
            request_identity: correlation.request_identity.clone(),
            decision: ConversationApprovalDecision::Accept,
        });

        assert_eq!(
            outcome.effects,
            vec![CoreEffect::SubmitApprovalDecision {
                correlation: correlation.clone(),
            }]
        );
        assert!(matches!(
            outcome.events.as_slice(),
            [
                AppEvent::ConversationRuntimeAuthorityChanged(admitting),
                AppEvent::ApprovalDecisionAdmissionResolved(
                    ApprovalDecisionAdmission::Accepted {
                        correlation: admitted,
                    },
                ),
                AppEvent::ConversationRuntimeAuthorityChanged(submitted),
                AppEvent::ApprovalDecisionSubmissionCompleted {
                    correlation: completed,
                    result: Ok(()),
                },
            ] if admitted == &correlation
                && completed == &correlation
                && admitting.approval.as_ref().is_some_and(|approval| {
                    approval.decision.as_ref() == Some(&correlation)
                        && approval.phase == crate::core::app::ApprovalAuthorityPhase::Submitting
                })
                && submitted.approval.as_ref().is_some_and(|approval| {
                    approval.decision.as_ref() == Some(&correlation)
                        && approval.phase == crate::core::app::ApprovalAuthorityPhase::Submitted
                })
                && outcome.snapshot.conversation_runtime == **submitted
        ));
        let waiting_for_resolution = runtime.dispatch_command(AppCommand::SubmitApprovalDecision {
            request_identity: correlation.request_identity.clone(),
            decision: ConversationApprovalDecision::Decline,
        });
        assert_eq!(
            waiting_for_resolution.events,
            vec![AppEvent::ApprovalDecisionAdmissionResolved(
                ApprovalDecisionAdmission::RejectedActive {
                    active_correlation: correlation,
                },
            )]
        );
        assert!(waiting_for_resolution.effects.is_empty());
    }

    #[test]
    fn immediate_github_review_poll_emits_started_before_completed() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateGithubReviewPollExecutor, rx);
        let target = GithubPullRequestTarget::new("acme/widgets", 42);
        let setup_correlation = GithubReviewPollingSetupCorrelation::new(1, "/workspace");
        runtime.dispatch_command(AppCommand::SetupGithubReviewPolling(
            GithubReviewPollingSetupRequest::new(
                "/workspace",
                GithubReviewPollingSetupMode::Explicit {
                    target: target.clone(),
                },
                std::time::Duration::from_secs(60),
            ),
        ));
        let correlation = GithubReviewPollCorrelation::new(1, target.clone());
        let t0 = std::time::Instant::now();

        let outcome = runtime.dispatch_input(CoreInput::Tick { now: t0 });

        assert_eq!(
            outcome.effects,
            vec![CoreEffect::PollGithubReview {
                setup_correlation: setup_correlation.clone(),
                correlation: correlation.clone(),
                previous_state: None,
            }]
        );
        assert!(matches!(
            outcome.events.as_slice(),
            [
                AppEvent::GithubReviewPollStarted {
                    correlation: started,
                },
                AppEvent::GithubReviewPollCompleted {
                    correlation: completed,
                    result: Ok(result),
                },
            ] if started == &correlation
                && completed == &correlation
                && result.snapshot.target == target
        ));

        let too_early = runtime.dispatch_input(CoreInput::Tick {
            now: t0 + std::time::Duration::from_secs(59),
        });
        assert!(
            too_early.effects.is_empty(),
            "the next poll waits one interval"
        );
        let next = runtime.dispatch_input(CoreInput::Tick {
            now: t0 + std::time::Duration::from_secs(61),
        });
        assert!(matches!(
            next.effects.as_slice(),
            [CoreEffect::PollGithubReview {
                setup_correlation: next_setup,
                correlation: GithubReviewPollCorrelation { generation: 2, .. },
                previous_state: Some(GithubPullRequestPollState {
                    latest_submitted_at: Some(latest),
                    ..
                }),
            }] if next_setup == &setup_correlation && latest == "2026-07-19T10:00:00Z"
        ));
    }

    #[test]
    fn prepare_manual_prompt_command_runs_prepare_effect_without_snapshot_change() {
        let (_tx, rx) = core_input_channel();
        let effects = RecordingEffectExecutor::default();
        let mut runtime = CoreRuntime::new(effects.clone(), rx);
        let intent = ManualPromptPreparationIntent {
            workspace_directory: "/tmp/workspace".to_string(),
            raw_prompt: "ship it".to_string(),
            parent_thread_id: Some("thread-1".to_string()),
            parent_turn_id: None,
        };
        let correlation = ManualPromptCorrelation {
            request_id: 1,
            generation: 1,
            workspace_directory: "/tmp/workspace".to_string(),
        };
        let request = ManualPromptRequest {
            correlation: correlation.clone(),
            raw_prompt: intent.raw_prompt.clone(),
            parent_thread_id: intent.parent_thread_id.clone(),
            parent_turn_id: intent.parent_turn_id.clone(),
        };

        let outcome = runtime.dispatch_command(AppCommand::PrepareManualPrompt(Box::new(intent)));

        assert_eq!(
            outcome.events,
            vec![AppEvent::ManualPromptPreparationAdmissionResolved(
                ManualPromptPreparationAdmission::Accepted { correlation },
            )]
        );
        assert_eq!(*outcome.snapshot, AppSnapshot::initial());
        assert_eq!(
            effects.recorded_effects(),
            vec![CoreEffect::PrepareManualPrompt(Box::new(request))]
        );
    }

    #[test]
    fn immediate_manual_prompt_effect_is_accepted_before_dispatch_returns() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateManualPromptExecutor, rx);
        let intent = ManualPromptPreparationIntent {
            workspace_directory: "/tmp/workspace".to_string(),
            raw_prompt: "ship it".to_string(),
            parent_thread_id: None,
            parent_turn_id: None,
        };
        let correlation = ManualPromptCorrelation {
            request_id: 1,
            generation: 1,
            workspace_directory: "/tmp/workspace".to_string(),
        };
        let request = ManualPromptRequest {
            correlation: correlation.clone(),
            raw_prompt: intent.raw_prompt.clone(),
            parent_thread_id: None,
            parent_turn_id: None,
        };

        let outcome =
            runtime.dispatch_command(AppCommand::PrepareManualPrompt(Box::new(intent.clone())));

        assert_eq!(
            outcome.effects,
            vec![CoreEffect::PrepareManualPrompt(Box::new(request.clone()))]
        );
        assert!(matches!(
            outcome.events.as_slice(),
            [
                AppEvent::ManualPromptPreparationAdmissionResolved(
                    ManualPromptPreparationAdmission::Accepted {
                        correlation: accepted,
                    },
                ),
                AppEvent::ManualPromptPrepared(result),
            ] if accepted == &correlation && result.correlation() == &correlation
        ));
        let second = runtime.dispatch_command(AppCommand::PrepareManualPrompt(Box::new(intent)));
        assert!(matches!(
            second.events.as_slice(),
            [
                AppEvent::ManualPromptPreparationAdmissionResolved(
                    ManualPromptPreparationAdmission::Accepted {
                        correlation: accepted,
                    },
                ),
                AppEvent::ManualPromptPrepared(result),
            ] if accepted.generation == 2
                && accepted.request_id == accepted.generation
                && result.correlation() == accepted
        ));
    }

    #[test]
    fn immediate_post_turn_completion_keeps_started_event_first() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediatePostTurnExecutor, rx);
        let turn_submission = runtime.begin_test_turn_submission();
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::ThreadPrepared {
                thread_id: "thread-1".to_string(),
                title: "Core runtime".to_string(),
                cwd: "/tmp/workspace".to_string(),
                runtime_envelope: Box::default(),
            },
        });
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::default(),
            },
        });
        runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::TurnTerminal {
                receipt: ConversationTurnTerminalReceipt::completed(
                    "thread-1",
                    "turn-1",
                    Vec::new(),
                )
                .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed),
                execution_snapshot_capture: None,
            },
        });
        let forged_adapter_seed = PlanningWorkerPanelState {
            status: PlanningWorkerStatus::RefreshSucceeded,
            last_summary: Some("adapter-owned history must be ignored".to_string()),
            ..PlanningWorkerPanelState::default()
        };
        let request = PostTurnRequest {
            context: PostTurnContext {
                thread_id: "thread-1".to_string(),
                planning_workspace_directory: "/tmp/workspace".to_string(),
                latest_user_message: None,
                latest_main_reply: None,
                previous_handoff_task: None,
                current_runtime_projection: RuntimeProjection::invalid("refresh required"),
                parallel_mode_enabled: false,
                parallel_automation_epoch_id: None,
                planning_settlement_paused: false,
                continuation_paused: false,
                can_queue_next: false,
                stop_keyword: ":stop".to_string(),
                stop_keyword_matched: false,
                no_file_changes_stop_matched: false,
                mode_label: "test".to_string(),
            },
            workspace_directory: "/tmp/workspace".to_string(),
            completed_turn_id: "turn-1".to_string(),
            changed_planning_file_paths: Vec::new(),
            execution_snapshot_capture: None,
            planning_worker_panel_state: forged_adapter_seed,
            continuation_permit: PostTurnContinuationGate::default().capture(),
        };

        let outcome = runtime.dispatch_command(AppCommand::EvaluatePostTurn(Box::new(request)));

        let started = outcome
            .events
            .iter()
            .find_map(|event| match event {
                AppEvent::PostTurnEvaluationStarted(started) => Some(started),
                _ => None,
            })
            .expect("the immediate executor should publish the admitted start state");
        let completed = outcome
            .events
            .iter()
            .find_map(|event| match event {
                AppEvent::PostTurnContinuationRoutingRequested { execution, .. } => Some(execution),
                _ => None,
            })
            .expect("the immediate executor should return through correlated routing");
        assert_eq!(started.status, PlanningWorkerStatus::RefreshRunning);
        assert!(started.last_summary.is_none());
        assert_eq!(completed.planning_worker_panel_state, *started);
    }

    #[test]
    fn immediate_review_center_effect_is_started_before_loaded_and_advances_generation() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateReviewCenterExecutor, rx);
        let snapshot = ReviewCenterSnapshot {
            current_thread_reviews: Ok(Vec::new()),
            pending_inbox: Ok(Vec::new()),
            recent_history: Ok(Vec::new()),
        };
        let first_correlation =
            ReviewCenterLoadCorrelation::new(1, "/tmp/workspace", Some("thread-1".to_string()));

        let first = runtime.dispatch_command(AppCommand::LoadReviewCenter {
            workspace_directory: "/tmp/workspace".to_string(),
            active_thread_id: Some("thread-1".to_string()),
        });

        assert_eq!(
            first.events,
            vec![
                AppEvent::ReviewCenterLoadStarted {
                    correlation: first_correlation.clone(),
                },
                AppEvent::ReviewCenterLoaded {
                    correlation: first_correlation.clone(),
                    snapshot: snapshot.clone(),
                },
            ]
        );
        assert_eq!(
            first.effects,
            vec![CoreEffect::LoadReviewCenter {
                correlation: first_correlation,
            }]
        );

        let second_correlation =
            ReviewCenterLoadCorrelation::new(2, "/tmp/workspace", Some("thread-1".to_string()));
        let second = runtime.dispatch_command(AppCommand::LoadReviewCenter {
            workspace_directory: "/tmp/workspace".to_string(),
            active_thread_id: Some("thread-1".to_string()),
        });
        assert_eq!(
            second.events,
            vec![
                AppEvent::ReviewCenterLoadStarted {
                    correlation: second_correlation.clone(),
                },
                AppEvent::ReviewCenterLoaded {
                    correlation: second_correlation,
                    snapshot,
                },
            ]
        );
    }

    #[test]
    fn immediate_queue_authority_effect_is_started_before_loaded_and_advances_generation() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateQueueAuthorityExecutor, rx);
        let snapshot = QueueAuthoritySnapshot {
            runtime_projection: crate::domain::planning::RuntimeProjection::uninitialized(),
            planning_revision: 0,
            tasks: Vec::new(),
        };
        let first_correlation =
            QueueAuthorityLoadCorrelation::new(1, "/tmp/workspace", Some("thread-1".to_string()));

        let first = runtime.dispatch_command(AppCommand::LoadQueueAuthority {
            workspace_directory: "/tmp/workspace".to_string(),
            active_thread_id: Some("thread-1".to_string()),
        });

        assert_eq!(
            first.events,
            vec![
                AppEvent::QueueAuthorityLoadStarted {
                    correlation: first_correlation.clone(),
                },
                AppEvent::QueueAuthorityLoaded {
                    correlation: first_correlation.clone(),
                    result: Ok(Box::new(snapshot.clone())),
                },
            ]
        );
        assert_eq!(
            first.effects,
            vec![CoreEffect::LoadQueueAuthority {
                correlation: first_correlation,
            }]
        );

        let second_correlation =
            QueueAuthorityLoadCorrelation::new(2, "/tmp/workspace", Some("thread-1".to_string()));
        let second = runtime.dispatch_command(AppCommand::LoadQueueAuthority {
            workspace_directory: "/tmp/workspace".to_string(),
            active_thread_id: Some("thread-1".to_string()),
        });
        assert_eq!(
            second.events,
            vec![
                AppEvent::QueueAuthorityLoadStarted {
                    correlation: second_correlation.clone(),
                },
                AppEvent::QueueAuthorityLoaded {
                    correlation: second_correlation,
                    result: Ok(Box::new(snapshot)),
                },
            ]
        );
    }

    #[test]
    fn immediate_planning_runtime_effect_is_started_before_refreshed() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediatePlanningRuntimeExecutor, rx);
        let correlation = PlanningRuntimeRefreshCorrelation::new(1, "/tmp/workspace");
        let doctor = PlanningRuntimeRefreshSnapshot::new(
            crate::domain::planning::RuntimeProjection::invalid("loaded"),
        )
        .doctor;

        let outcome = runtime.dispatch_command(AppCommand::RefreshPlanningRuntime {
            workspace_directory: "/tmp/workspace".to_string(),
        });

        assert_eq!(
            outcome.events,
            vec![
                AppEvent::PlanningRuntimeRefreshStarted {
                    correlation: correlation.clone(),
                },
                AppEvent::PlanningRuntimeRefreshed {
                    correlation: correlation.clone(),
                    result: Ok(doctor),
                },
            ]
        );
        assert_eq!(
            outcome.effects,
            vec![CoreEffect::LoadPlanningRuntime { correlation }]
        );
        assert_eq!(
            *outcome.snapshot.planning_parallel.planning_runtime,
            crate::domain::planning::RuntimeProjection::invalid("loaded")
        );
        let current = runtime.dispatch_command(AppCommand::Noop);
        assert!(
            std::sync::Arc::ptr_eq(&outcome.snapshot, &current.snapshot),
            "immediate completion must return the runtime's final shared snapshot"
        );
    }

    #[test]
    fn immediate_queue_mutation_effect_is_started_before_completed_and_reopens_the_gate() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateQueueMutationExecutor, rx);
        let intent = QueueMutationIntent {
            workspace_directory: "/tmp/workspace".to_string(),
            active_thread_id: Some("thread-1".to_string()),
            kind: QueueMutationKind::RemoveSelected,
            expected_planning_revision: 7,
            targets: vec![QueueMutationTarget {
                task_id: "task-1".to_string(),
                expected_status: TaskStatus::Ready,
                expected_updated_at: "2026-07-19T00:00:00Z".to_string(),
            }],
            receipt_at_start: None,
        };
        let first_correlation = QueueMutationCorrelation::new(1, intent.clone());

        let first =
            runtime.dispatch_command(AppCommand::SubmitQueueMutation(Box::new(intent.clone())));

        assert_eq!(
            first.effects,
            vec![CoreEffect::ExecuteQueueMutation {
                correlation: first_correlation.clone(),
            }]
        );
        assert!(matches!(
            first.events.as_slice(),
            [
                AppEvent::QueueMutationStarted {
                    correlation: started,
                },
                AppEvent::QueueMutationCompleted {
                    correlation: completed,
                    result,
                },
            ] if started == &first_correlation
                && completed == &first_correlation
                && matches!(
                    &result.mutation,
                    Ok(QueueMutationCommitSnapshot {
                        committed_planning_revision: 8,
                        committed_task_ids,
                    }) if committed_task_ids == &["task-1".to_string()]
                )
                && matches!(
                    &result.authority,
                    Ok(QueueAuthoritySnapshot {
                        planning_revision: 8,
                        ..
                    })
                )
        ));

        let second =
            runtime.dispatch_command(AppCommand::SubmitQueueMutation(Box::new(intent.clone())));
        assert_eq!(
            second.effects,
            vec![CoreEffect::ExecuteQueueMutation {
                correlation: QueueMutationCorrelation::new(2, intent),
            }]
        );
    }

    #[test]
    fn immediate_stop_request_is_admitted_before_completion_and_resynchronizes_after_start() {
        let (_tx, rx) = core_input_channel();
        let mut runtime = CoreRuntime::new(ImmediateStopRequestExecutor, rx);
        let turn_submission = TurnSubmissionCorrelation::new(1);
        runtime.dispatch_command(AppCommand::SubmitTurn(Box::new(TurnSubmissionRequest {
            transcript_text: String::new(),
            workspace_directory: "/tmp/workspace".to_string(),
            thread_id: Some("thread-1".to_string()),
            image_paths: Vec::new(),
            prompt: "ship it".to_string(),
            prompt_origin: CorePromptOrigin::Manual,
            auto_follow_source: None,
            planning_handoff: None,
            turn_options: Default::default(),
            slot_lease_handoff: None,
        })));
        let correlation = StopRequestCorrelation::new(1, Some(turn_submission));

        let requested = runtime.dispatch_command(AppCommand::RequestStopAllSessions);
        assert!(matches!(
            requested.events.as_slice(),
            [
                AppEvent::ConversationRuntimeAuthorityChanged(authority),
                AppEvent::StopRequestAdmissionResolved(StopRequestAdmission::Accepted {
                    correlation: admitted,
                }),
                AppEvent::StopRequestAttemptCompleted {
                    correlation: completed,
                    attempt: StopRequestAttempt::Initial,
                    result: Ok(()),
                },
            ] if *admitted == correlation
                && *completed == correlation
                && authority.active_turn.as_ref().is_some_and(|active| {
                    active.correlation == turn_submission
                        && active.phase == crate::core::app::ActiveTurnPhase::Submitting
                        && active.turn_id.is_none()
                })
                && authority.auto_follow.continuation_paused
                && requested.snapshot.conversation_runtime == **authority
        ));
        assert_eq!(
            requested.effects,
            vec![CoreEffect::RequestStopAllSessions {
                correlation,
                attempt: StopRequestAttempt::Initial,
            }]
        );

        let started = runtime.dispatch_input(CoreInput::ConversationStreamUpdated {
            correlation: turn_submission,
            event: TurnStreamEvent::TurnStarted {
                turn_id: "turn-1".to_string(),
                runtime_request: Box::default(),
            },
        });
        assert_eq!(
            started.effects,
            vec![CoreEffect::RequestStopAllSessions {
                correlation,
                attempt: StopRequestAttempt::AfterTurnStarted,
            }]
        );
        assert!(matches!(
            started.events.as_slice(),
            [
                AppEvent::ConversationRuntimeAuthorityChanged(authority),
                AppEvent::TurnStreamSnapshotChanged(_),
                AppEvent::StopRequestAttemptCompleted {
                    correlation: completed,
                    attempt: StopRequestAttempt::AfterTurnStarted,
                    result: Ok(()),
                },
            ] if *completed == correlation
                && authority.active_turn.as_ref().is_some_and(|active| {
                    active.correlation == turn_submission
                        && active.phase == crate::core::app::ActiveTurnPhase::Running
                        && active.turn_id.as_deref() == Some("turn-1")
                })
                && authority.auto_follow.continuation_paused
                && started.snapshot.conversation_runtime == **authority
        ));

        let duplicate = runtime.dispatch_command(AppCommand::RequestStopAllSessions);
        assert_eq!(
            duplicate.events,
            vec![AppEvent::StopRequestAdmissionResolved(
                StopRequestAdmission::RejectedActive {
                    active_correlation: correlation,
                },
            )]
        );
        assert!(duplicate.effects.is_empty());
    }

    #[test]
    fn drain_pending_inputs_reenters_completions_through_controller() {
        let (tx, rx) = core_input_channel();
        let effects = RecordingEffectExecutor::default();
        let mut runtime = CoreRuntime::new(effects.clone(), rx);
        runtime.dispatch_command(AppCommand::RunStartupChecks {
            workspace_directory: "/tmp/workspace".to_string(),
        });
        let ready = StartupReadySnapshot {
            cwd: "/tmp/workspace".to_string(),
            workspace_path: "/tmp/workspace".to_string(),
            can_continue: true,
            codex_binary: StartupDiagnosticSnapshot {
                ok: true,
                detail: "/usr/bin/codex".to_string(),
            },
            workspace: StartupDiagnosticSnapshot {
                ok: true,
                detail: "git repo: /tmp/workspace".to_string(),
            },
            app_server_initialize: StartupDiagnosticSnapshot {
                ok: true,
                detail: "initialized".to_string(),
            },
            account: StartupDiagnosticSnapshot {
                ok: true,
                detail: "authenticated".to_string(),
            },
            attachment: StartupAttachmentSnapshot {
                mode_label: "provider-launched".to_string(),
                recovery_anchor_label: "provider-thread-id".to_string(),
            },
            warnings: Vec::new(),
            schema_snapshot: "embedded schema".to_string(),
        };

        tx.send(CoreInput::EffectCompleted(
            CoreEffectCompletion::StartupChecksLoaded {
                correlation: StartupCheckCorrelation::new(1, "/tmp/workspace"),
                result: Ok(Box::new(ready.clone())),
            },
        ))
        .unwrap();

        let outcomes = runtime.drain_pending_inputs(8);

        assert_eq!(outcomes.len(), 1);
        // 시작 점검 Ready 뒤에 core 가 세션 목록 첫 페이지 로드를 이어서 시작한다 (plan 18 K1-3).
        assert_eq!(
            outcomes[0].events.first(),
            Some(&AppEvent::StartupChanged {
                correlation: StartupCheckCorrelation::new(1, "/tmp/workspace"),
                snapshot: StartupSnapshot::Ready(Box::new(ready.clone())),
            })
        );
        assert!(
            outcomes[0]
                .events
                .iter()
                .any(|event| matches!(event, AppEvent::SessionCatalogChanged(_))),
            "{:?}",
            outcomes[0].events
        );
        assert_eq!(
            runtime.snapshot().startup,
            StartupSnapshot::Ready(Box::new(ready))
        );
        let recorded = effects.recorded_effects();
        assert_eq!(
            recorded.first(),
            Some(&CoreEffect::RunStartupChecks {
                correlation: StartupCheckCorrelation::new(1, "/tmp/workspace"),
            })
        );
        assert!(
            matches!(
                recorded.as_slice(),
                [_, CoreEffect::LoadSessionCatalog { .. }]
            ),
            "{recorded:?}"
        );
    }

    #[test]
    fn drain_pending_inputs_respects_batch_limit() {
        let (tx, rx) = core_input_channel();
        let effects = RecordingEffectExecutor::default();
        let mut runtime = CoreRuntime::new(effects, rx);

        tx.send(CoreInput::Command(AppCommand::Noop)).unwrap();
        tx.send(CoreInput::Command(AppCommand::Noop)).unwrap();

        let first_batch = runtime.drain_pending_inputs(1);

        assert_eq!(first_batch.len(), 1);

        let second_batch = runtime.drain_pending_inputs(1);

        assert_eq!(second_batch.len(), 1);
        assert!(runtime.drain_pending_inputs(1).is_empty());
    }
}
