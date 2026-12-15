mod task_usage;

use super::approval::{ApprovalReviewPersistenceCoordinator, ApprovalReviewPersistenceSettlement};
use super::conversation_runtime::{ConversationRuntimeAuthority, TurnAuthorityAdmission};
use super::post_turn_state::{
    ActivePostTurnEvaluation, PendingPostTurnEvaluation, PostTurnHostStep, PostTurnRouteWork,
};
use super::{
    ApprovalDecisionAdmission, ApprovalDecisionCorrelation, ApprovalReviewPersistenceCorrelation,
    ConversationLoadCorrelation, ConversationRuntimeSnapshot, PostTurnEvaluationCorrelation,
    PostTurnRouteResolution, SessionRenameCorrelation, StopRequestAdmission, StopRequestAttempt,
    StopRequestCorrelation, ThreadActivitySummary, TurnSteerAdmission, TurnSteerCorrelation,
    TurnStreamEvent, TurnStreamSnapshot, TurnStreamStartRejection, TurnStreamState,
    TurnStreamUpdate, TurnSubmissionAdmission, TurnSubmissionCorrelation, TurnSubmissionRequest,
};
use crate::domain::conversation::{
    ConversationApprovalDecision, ConversationApprovalRequestIdentity,
    ConversationTurnSteerReceipt, ConversationTurnSteerRequest,
};
use crate::domain::conversation_item_lifecycle::ConversationItemLifecycleProjection;
use crate::domain::kernel_event::KernelEvent;
use crate::domain::planning::{PostTurnContinuationGate, PostTurnExecution, PostTurnRequest};

#[derive(Debug, Clone)]
struct DeferredConversationLoadIntent {
    thread_id: String,
    fallback_workspace_directory: String,
}

/*
 * 턴 종료 뒤 평가에 넘길 값이다 (plan 18 K1-4). 이전에는 TUI 가 화면 기록에서 꺼냈다. core 는 이 대화에서
 * 제출한 마지막 사용자 문장과 마지막 응답만 기억한다. 전체 기록은 갖지 않는다.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PostTurnMessages {
    latest_user_message: Option<String>,
    latest_agent_reply: Option<String>,
}

#[derive(Debug, Clone)]
struct ActiveTurnSteer {
    correlation: TurnSteerCorrelation,
    expected_turn_id: String,
}

#[derive(Debug, Clone, Copy)]
struct ActiveStopRequest {
    correlation: StopRequestCorrelation,
    pending_attempt: Option<StopRequestAttempt>,
    synchronize_after_turn_started: bool,
    invalidated: bool,
    // 이 정지는 턴 하나만 멈춘다 (#2304). 다른 턴에 닿지 않으므로 새 턴을 막지 않는다.
    targeted: bool,
}

#[derive(Debug)]
pub(super) struct LoadedConversationStreamIdentity {
    pub(super) thread_id: String,
    pub(super) title: String,
    pub(super) workspace_directory: String,
    pub(super) item_lifecycle: ConversationItemLifecycleProjection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StopEffectIntent {
    Request {
        correlation: StopRequestCorrelation,
        attempt: StopRequestAttempt,
    },
    // 정지 뒤에 시작한 뒤의 턴 하나만 멈춘다 (#2304). 완료는 `AfterTurnStarted` 시도로 돌아온다.
    InterruptTurn {
        correlation: StopRequestCorrelation,
        thread_id: String,
        turn_id: String,
    },
    Invalidate {
        correlation: StopRequestCorrelation,
    },
}

#[derive(Debug)]
pub(super) enum ConversationLoadAdmission {
    Deferred {
        stop_effects: Vec<StopEffectIntent>,
    },
    Started {
        correlation: ConversationLoadCorrelation,
        fallback_workspace_directory: String,
        stop_effects: Vec<StopEffectIntent>,
    },
}

#[derive(Debug)]
pub(super) struct ConversationLifecycleReduction {
    pub(super) stop_effects: Vec<StopEffectIntent>,
}

#[derive(Debug)]
pub(super) struct TurnStreamReduction {
    // 이 스트림 이벤트로 턴이 끝나서 평가를 기다린다. 값은 그 턴의 planning 작업 공간이다.
    pub(super) post_turn_evaluation_due_workspace: Option<String>,
    pub(super) snapshots: Vec<TurnStreamSnapshot>,
    // 화면에 공개하지 않는 백그라운드 턴도 수용한 사용량을 기록한다.
    pub(super) usage_records: Vec<KernelEvent>,
    pub(super) stop_effects: Vec<StopEffectIntent>,
    pub(super) approval_review_persistence: Option<ApprovalReviewPersistenceCorrelation>,
}

#[derive(Debug)]
pub(super) struct StopRequestCompletionReduction {
    pub(super) publish_completion: bool,
    pub(super) settlement_finished: bool,
    pub(super) stop_effects: Vec<StopEffectIntent>,
}

/*
 * thread 하나의 턴 상태이다 (plan 18 K2-2). 진행 중 턴, 스트림, 정지·steer, 승인 검토 저장, 턴 종료 후
 * 평가가 여기에 모인다. 세대 번호와 대화 로드 절차는 모든 thread 에 걸쳐야 하므로 reducer 에 남는다.
 */
#[derive(Clone)]
struct ThreadSession {
    turn_stream_state: TurnStreamState,
    conversation_runtime: ConversationRuntimeAuthority,
    guarded_session_rename_stream: Option<(TurnSubmissionCorrelation, SessionRenameCorrelation)>,
    post_turn_continuation_gate: PostTurnContinuationGate,
    active_stop_request: Option<ActiveStopRequest>,
    active_turn_steer: Option<ActiveTurnSteer>,
    post_turn_messages: PostTurnMessages,
    // 자동 후속 턴에 쓸 턴 옵션이다 (plan 18 K1-5). 대화 로드, 제출, 클라이언트 변경으로 갱신한다.
    turn_options: crate::domain::conversation::ConversationTurnOptions,
    // 지금 턴을 낸 명령의 연산 id 이다 (plan 18 K4-4). 턴을 받을 때마다 다시 정한다. 명령이 낸 턴이 아니면 비어 있다.
    op_id: Option<i64>,
    // 승인 검토 저장 실패를 이 thread 에 알릴 턴이다 (#2796). 턴이 끝나도 남는다. 다른 thread 의 턴은 바꾸지 않는다.
    approval_review_turn: Option<TurnSubmissionCorrelation>,
    /*
     * 이 thread 가 자동 후속 차선을 가진다 (plan 18 Q5-3). 동시 턴 수가 2 이상일 때만 쓴다. 턴을 받을 때 정하고, 일이
     * 남은 동안만 뜻이 있다. 그래서 자동 후속이 끝나면(한도, 멈춤, 큐가 빔) 따로 놓지 않아도 차선이 풀린다.
     */
    holds_auto_follow_lane: bool,
}

impl ThreadSession {
    fn new() -> Self {
        Self {
            turn_stream_state: TurnStreamState::new(),
            conversation_runtime: ConversationRuntimeAuthority::new(),
            guarded_session_rename_stream: None,
            post_turn_continuation_gate: PostTurnContinuationGate::default(),
            active_stop_request: None,
            active_turn_steer: None,
            post_turn_messages: PostTurnMessages::default(),
            turn_options: Default::default(),
            op_id: None,
            approval_review_turn: None,
            holds_auto_follow_lane: false,
        }
    }

    /// 대화를 다른 것으로 바꿔도 이어서 처리해야 할 일이 있다 (턴, 자동 후속, 평가, 정지, steer).
    fn is_busy(&self) -> bool {
        !self
            .conversation_runtime
            .snapshot()
            .can_accept_manual_prompt()
            || self.has_post_turn_work()
            || self.active_stop_request.is_some()
            || self.active_turn_steer.is_some()
    }

    /// 보는 자리에 둘 새 session 이다. 자동 후속 설정과 턴 옵션만 이어받는다. 평가 취소 gate 는 worker 와
    /// 공유되므로 새로 만든다.
    fn detached_view(&self) -> Self {
        let mut view = Self::new();
        view.conversation_runtime = self.conversation_runtime.clone();
        view.conversation_runtime.invalidate_conversation();
        // 평가 대기는 뒤로 보낸 session 에 남는다. 보는 자리는 이전처럼 빈 상태에서 시작한다.
        view.conversation_runtime.discard_due_post_turn();
        view.turn_options = self.turn_options.clone();
        view
    }

    fn owns_turn(&self, correlation: TurnSubmissionCorrelation) -> bool {
        self.conversation_runtime.active_turn_correlation() == Some(correlation)
    }

    fn awaits_post_turn_route(&self, correlation: &PostTurnEvaluationCorrelation) -> bool {
        self.conversation_runtime
            .post_turn()
            .awaits_route(correlation)
    }

    fn evaluates_post_turn(&self, correlation: &PostTurnEvaluationCorrelation) -> bool {
        self.conversation_runtime.post_turn().evaluates(correlation)
    }

    fn has_post_turn_work(&self) -> bool {
        self.conversation_runtime.post_turn().has_unsettled_work()
    }

    fn has_due_post_turn(&self) -> bool {
        self.conversation_runtime.post_turn().is_due()
    }

    fn active_post_turn_evaluation(&self) -> Option<&ActivePostTurnEvaluation> {
        self.conversation_runtime.post_turn().active_evaluation()
    }

    fn active_post_turn_evaluation_correlation(&self) -> Option<&PostTurnEvaluationCorrelation> {
        self.active_post_turn_evaluation()
            .map(|active| &active.correlation)
    }

    fn activity_summary(&self) -> Option<ThreadActivitySummary> {
        let thread_id = self.turn_stream_state.thread_id()?.to_string();
        let runtime = self.conversation_runtime.snapshot();
        Some(ThreadActivitySummary {
            thread_id,
            running: runtime.active_turn.is_some(),
            active_turn_id: runtime
                .active_turn
                .as_ref()
                .and_then(|turn| turn.turn_id.clone()),
            approval: runtime
                .approval
                .as_ref()
                .map(|approval| approval.request.clone()),
            auto_follow_active: runtime.auto_follow.has_live_activity()
                || self.has_post_turn_work(),
        })
    }

    fn streams_thread(&self, thread_id: &str) -> bool {
        self.turn_stream_state.matches_thread(thread_id)
    }

    /// 이 thread 의 도는 턴에 steer 를 받는다 (plan 18 K3-3a). 세대 번호는 모든 thread 에서 유일하므로 reducer 가 준다.
    fn admit_turn_steer(
        &mut self,
        next_generation: &mut u64,
        request: &ConversationTurnSteerRequest,
    ) -> TurnSteerAdmission {
        if let Some(active) = &self.active_turn_steer {
            return TurnSteerAdmission::RejectedActive {
                active_correlation: active.correlation,
            };
        }
        let Some(turn_submission) = self.conversation_runtime.active_turn_correlation() else {
            return TurnSteerAdmission::RejectedUnavailable;
        };
        if !self
            .turn_stream_state
            .matches_active_turn(&request.thread_id, &request.expected_turn_id)
        {
            return TurnSteerAdmission::RejectedUnavailable;
        }
        let correlation = TurnSteerCorrelation::new(
            take_generation(next_generation, "active turn steer"),
            turn_submission,
        );
        self.active_turn_steer = Some(ActiveTurnSteer {
            correlation,
            expected_turn_id: request.expected_turn_id.clone(),
        });
        TurnSteerAdmission::Accepted { correlation }
    }

    /// 이 thread 가 기다리는 승인의 결정을 받는다 (plan 18 K3-3a).
    fn admit_approval_decision(
        &mut self,
        next_generation: &mut u64,
        request_identity: ConversationApprovalRequestIdentity,
        decision: ConversationApprovalDecision,
    ) -> ApprovalDecisionAdmission {
        if let Some(active) = self.conversation_runtime.active_approval_decision() {
            return ApprovalDecisionAdmission::RejectedActive {
                active_correlation: active.clone(),
            };
        }
        let Some(turn_submission) = self.conversation_runtime.active_turn_correlation() else {
            return ApprovalDecisionAdmission::RejectedUnavailable;
        };
        if !self
            .turn_stream_state
            .matches_pending_approval(&request_identity)
        {
            return ApprovalDecisionAdmission::RejectedUnavailable;
        }
        let correlation = ApprovalDecisionCorrelation::new(
            take_generation(next_generation, "approval decision"),
            turn_submission,
            request_identity,
            decision,
        );
        if !self
            .conversation_runtime
            .begin_approval_decision(correlation.clone())
        {
            return ApprovalDecisionAdmission::RejectedUnavailable;
        }
        ApprovalDecisionAdmission::Accepted { correlation }
    }

    /// 이 thread 가 내거나 돌리는 턴이다 (plan 19 Q3-2). 턴이 없으면 `None` 이다.
    fn thread_turn(&self) -> Option<crate::domain::kernel_event::ThreadTurn> {
        let thread_id = self.turn_stream_state.thread_id()?.to_string();
        let runtime = self.conversation_runtime.snapshot();
        let active_turn = runtime.active_turn.as_ref()?;
        Some(crate::domain::kernel_event::ThreadTurn {
            thread_id,
            turn_id: active_turn.turn_id.clone(),
            op_id: self.op_id,
        })
    }

    /// 이 thread 에 턴을 넣는다 (plan 18 K2-3). `other` 는 다른 session 때문에 받을 수 없는 이유이다.
    fn admit_turn_submission(
        &mut self,
        request: &TurnSubmissionRequest,
        other: OtherSessionBlocks,
        next_generation: &mut u64,
    ) -> TurnSubmissionAdmission {
        // thread 하나의 턴은 하나이다 (plan 18 K2-3). 다른 thread 의 턴은 정책의 수까지 함께 돈다 (plan 18 Q5-1).
        if let Some(active_correlation) = self
            .conversation_runtime
            .active_turn_correlation()
            .or(other.turn_without_room)
        {
            if request.prompt_origin == super::CorePromptOrigin::AutoFollow {
                self.conversation_runtime
                    .cancel_queued_auto_follow_submission();
            }
            return TurnSubmissionAdmission::RejectedActive { active_correlation };
        }
        /*
         * 끝나지 않은 정지 시도가 있으면 턴을 받지 않는다. 정지는 app-server 의 모든 턴에 닿는 신호라서, 늦게 나간
         * 정지가 새 턴을 멈출 수 있다. 뒤의 session 의 정지도 본다. 정지 중에 새 대화를 열면 그 요청은 뒤로 간다.
         */
        if let Some(active_stop) = self
            .active_stop_request
            .filter(|active| active.pending_attempt.is_some())
            .or(other.pending_stop)
        {
            if request.prompt_origin == super::CorePromptOrigin::AutoFollow {
                self.conversation_runtime
                    .cancel_queued_auto_follow_submission();
            }
            return TurnSubmissionAdmission::RejectedStopPending {
                stop_correlation: active_stop.correlation,
            };
        }
        if matches!(
            request.prompt_origin,
            super::CorePromptOrigin::Manual | super::CorePromptOrigin::ManualIntake
        ) && self.turn_stream_state.has_unapplied_confirmed_terminal()
        {
            return TurnSubmissionAdmission::RejectedUnavailable;
        }
        match self.conversation_runtime.classify_turn_admission(request) {
            TurnAuthorityAdmission::Accepted => {}
            TurnAuthorityAdmission::RejectedPreservingLease => {
                return TurnSubmissionAdmission::RejectedUnavailable;
            }
            TurnAuthorityAdmission::RejectedMalformedCurrentAutoFollowTarget => {
                self.conversation_runtime
                    .cancel_queued_auto_follow_submission();
                return TurnSubmissionAdmission::RejectedUnavailable;
            }
        }
        let correlation =
            TurnSubmissionCorrelation::new(take_generation(next_generation, "turn submission"));
        self.guarded_session_rename_stream = None;
        // 새 턴은 이전 턴의 연산에 속하지 않는다. 명령이 낸 턴이면 부르는 쪽이 뒤에 넣는다.
        self.op_id = None;
        if !request.transcript_text.trim().is_empty() {
            self.post_turn_messages.latest_user_message = Some(request.transcript_text.clone());
        }
        self.turn_options = request.turn_options.clone();
        self.conversation_runtime.begin_turn(correlation, request);
        self.approval_review_turn = Some(correlation);
        self.turn_stream_state.begin_submission();
        self.prune_post_turn_evaluation_for_lifecycle();
        TurnSubmissionAdmission::Accepted { correlation }
    }

    /// 이 thread 의 턴 스트림 이벤트를 처리한다. 승인 검토 저장의 쓰기는 모든 thread 가 한 줄을 쓰므로 reducer 가 준다.
    fn apply_turn_stream_event(
        &mut self,
        correlation: TurnSubmissionCorrelation,
        mut event: TurnStreamEvent,
        approval_review_persistence: &mut ApprovalReviewPersistenceCoordinator,
    ) -> TurnStreamReduction {
        if let TurnStreamEvent::ThreadPrepared {
            thread_id, title, ..
        } = &mut event
            && let Some(guarded_rename) = self
                .guarded_session_rename_stream
                .as_ref()
                .filter(|(turn, _)| *turn == correlation)
                .map(|(_, rename)| rename.clone())
        {
            if thread_id == &guarded_rename.request.thread_id {
                *title = guarded_rename.request.name;
            }
            self.guarded_session_rename_stream = None;
        }
        if let TurnStreamEvent::AgentMessageCompleted { text, .. } = &event
            && !text.trim().is_empty()
        {
            // 비어 있지 않은 마지막 응답을 쓴다. 병렬 슬롯 루프와 TUI 의 규칙과 같다.
            self.post_turn_messages.latest_agent_reply = Some(text.clone());
        }
        // 턴 종료 처리 전의 작업 공간이다. TUI 는 같은 순서로 골랐다 (활성 턴, 스트림, 실행 캡처).
        let active_turn_workspace = self
            .conversation_runtime
            .snapshot()
            .active_turn
            .as_ref()
            .map(|turn| turn.workspace_directory.clone())
            .filter(|workspace| !workspace.trim().is_empty());
        let stream_snapshot = self.turn_stream_state.apply_stream_event(event);
        let post_turn_evaluation_due_workspace = match &stream_snapshot.update {
            TurnStreamUpdate::TurnCompleted {
                turn_id,
                changed_planning_file_paths,
                execution_snapshot_capture,
                ..
            } => {
                let stream_workspace = stream_snapshot
                    .cwd
                    .clone()
                    .filter(|workspace| !workspace.trim().is_empty());
                let planning_workspace_directory = stream_workspace.clone().unwrap_or_default();
                let workspace_directory = active_turn_workspace
                    .or(stream_workspace)
                    .or_else(|| {
                        execution_snapshot_capture
                            .as_ref()
                            .map(|capture| capture.workspace_directory.clone())
                    })
                    .unwrap_or_else(|| planning_workspace_directory.clone());
                self.conversation_runtime
                    .mark_post_turn_due(PendingPostTurnEvaluation {
                        thread_id: stream_snapshot.thread_id.clone().unwrap_or_default(),
                        completed_turn_id: turn_id.clone(),
                        workspace_directory,
                        planning_workspace_directory: planning_workspace_directory.clone(),
                        changed_planning_file_paths: changed_planning_file_paths.clone(),
                        execution_snapshot_capture: execution_snapshot_capture.clone(),
                        latest_user_message: self.post_turn_messages.latest_user_message.clone(),
                        latest_agent_reply: self.post_turn_messages.latest_agent_reply.clone(),
                    });
                Some(planning_workspace_directory)
            }
            _ => None,
        };
        match &stream_snapshot.update {
            TurnStreamUpdate::TurnStarted { turn_id, .. } => {
                self.conversation_runtime
                    .mark_turn_started(correlation, turn_id.clone());
            }
            TurnStreamUpdate::ApprovalRequested { request } => {
                self.conversation_runtime
                    .set_pending_approval(request.clone());
            }
            TurnStreamUpdate::ApprovalReviewUpdated { review } => {
                self.conversation_runtime
                    .set_approval_review(review.clone());
            }
            TurnStreamUpdate::ApprovalResolved {
                request_identity, ..
            } => {
                self.conversation_runtime
                    .clear_pending_approval(request_identity);
            }
            TurnStreamUpdate::AttachmentObserved { .. }
            | TurnStreamUpdate::SessionRenamed { .. }
            | TurnStreamUpdate::ThreadPrepared { .. }
            | TurnStreamUpdate::TurnStartedIgnored { .. }
            | TurnStreamUpdate::RuntimeEnvelopeObserved { .. }
            | TurnStreamUpdate::ItemLifecycleObserved { .. }
            | TurnStreamUpdate::ProgressiveActivityObserved { .. }
            | TurnStreamUpdate::StatusUpdated { .. }
            | TurnStreamUpdate::AgentMessageCompleted { .. }
            | TurnStreamUpdate::ToolActivity { .. }
            | TurnStreamUpdate::ApprovalResolutionIgnored { .. }
            | TurnStreamUpdate::TurnInterruptRequestFailed { .. }
            | TurnStreamUpdate::TurnRetrying { .. }
            | TurnStreamUpdate::TurnCompleted { .. }
            | TurnStreamUpdate::TurnTerminal { .. }
            | TurnStreamUpdate::TurnTerminalIgnored { .. }
            | TurnStreamUpdate::Failed { .. }
            | TurnStreamUpdate::RuntimeFailureIgnored { .. }
            | TurnStreamUpdate::RuntimeNotice { .. } => {}
        }
        let closes_submission = matches!(
            &stream_snapshot.update,
            TurnStreamUpdate::TurnCompleted { .. }
                | TurnStreamUpdate::TurnTerminal { .. }
                | TurnStreamUpdate::Failed { .. }
        );
        let rejected_terminal = matches!(
            &stream_snapshot.update,
            TurnStreamUpdate::TurnTerminalIgnored { .. }
        );
        let rejected_start = matches!(
            &stream_snapshot.update,
            TurnStreamUpdate::TurnStartedIgnored {
                rejection: TurnStreamStartRejection::TurnMismatch { .. },
                ..
            }
        );
        let turn_started = matches!(
            &stream_snapshot.update,
            TurnStreamUpdate::TurnStarted { .. }
        );
        let retry_reopens_stop = matches!(
            &stream_snapshot.update,
            TurnStreamUpdate::TurnRetrying {
                correlation_failure: None,
                ..
            }
        );
        let approval_review_persistence = match &stream_snapshot.update {
            TurnStreamUpdate::ApprovalReviewUpdated { review } => stream_snapshot
                .cwd
                .clone()
                .zip(stream_snapshot.thread_id.clone())
                .and_then(|(workspace_directory, thread_id)| {
                    approval_review_persistence.enqueue(
                        correlation,
                        workspace_directory,
                        thread_id,
                        review.clone(),
                    )
                }),
            _ => None,
        };
        let mut snapshots = vec![stream_snapshot];
        let mut stop_effects = Vec::new();
        if rejected_start {
            snapshots.push(
                self.turn_stream_state
                    .apply_stream_event(TurnStreamEvent::Failed {
                        message: "active turn returned a start event with mismatched turn identity"
                            .to_string(),
                    }),
            );
            self.clear_stop_request_for_turn(correlation, &mut stop_effects);
            self.conversation_runtime.finish_turn(correlation);
            self.guarded_session_rename_stream = None;
        } else if rejected_terminal {
            snapshots.push(
                self.turn_stream_state
                    .apply_stream_event(TurnStreamEvent::Failed {
                        message: "active turn returned a terminal receipt with mismatched identity"
                            .to_string(),
                    }),
            );
            self.clear_stop_request_for_turn(correlation, &mut stop_effects);
            self.conversation_runtime.finish_turn(correlation);
            self.guarded_session_rename_stream = None;
        } else if closes_submission {
            self.clear_stop_request_for_turn(correlation, &mut stop_effects);
            self.conversation_runtime.finish_turn(correlation);
            self.guarded_session_rename_stream = None;
        } else if retry_reopens_stop {
            self.clear_stop_request_for_turn(correlation, &mut stop_effects);
        } else if turn_started {
            self.schedule_stop_synchronization_after_turn_started(&mut stop_effects);
        }
        self.prune_post_turn_evaluation_for_lifecycle();
        let usage_records = task_usage::usage_events(&snapshots, self.op_id);
        TurnStreamReduction {
            post_turn_evaluation_due_workspace,
            snapshots,
            usage_records,
            stop_effects,
            approval_review_persistence,
        }
    }

    fn complete_stop_request(
        &mut self,
        correlation: StopRequestCorrelation,
        attempt: StopRequestAttempt,
        failed: bool,
    ) -> Option<StopRequestCompletionReduction> {
        if self.active_stop_request.is_none_or(|active| {
            active.correlation != correlation || active.pending_attempt != Some(attempt)
        }) {
            return None;
        }
        self.active_stop_request
            .as_mut()
            .expect("exact active stop request must remain present")
            .pending_attempt = None;
        let invalidated = self
            .active_stop_request
            .is_some_and(|active| active.invalidated);
        if failed || invalidated || correlation.turn_submission.is_none() {
            self.active_stop_request = None;
        }
        let mut stop_effects = Vec::new();
        if !failed && !invalidated {
            self.schedule_stop_synchronization_after_turn_started(&mut stop_effects);
        }
        Some(StopRequestCompletionReduction {
            publish_completion: !invalidated,
            settlement_finished: self.active_stop_request.is_none(),
            stop_effects,
        })
    }

    fn admit_post_turn_evaluation(
        &mut self,
        next_generation: &mut u64,
        request: &mut PostTurnRequest,
        continues_auto_follow: bool,
    ) -> Option<PostTurnEvaluationCorrelation> {
        self.prune_post_turn_evaluation_for_lifecycle();
        if self.active_post_turn_evaluation().is_some()
            || !self.turn_stream_state.can_start_post_turn_evaluation(
                &request.context.thread_id,
                &request.completed_turn_id,
            )
        {
            return None;
        }
        let runtime = self.conversation_runtime.snapshot();
        /*
         * The TUI may carry a compatibility copy while mapping the request,
         * but it is never authoritative. Bind evaluation to the handoff owned
         * by the exact admitted turn/post-turn route before any worker starts.
         */
        request.context.previous_handoff_task = runtime.planning_handoff.clone();
        let auto_follow = runtime.auto_follow;
        let parallel_continuation_enabled = request.context.parallel_mode_enabled
            && auto_follow.parallel_post_turn_continuation_allowed();
        request.context.planning_settlement_paused =
            auto_follow.continuation_paused && !parallel_continuation_enabled;
        request.context.continuation_paused = (!auto_follow.is_enabled()
            || auto_follow.continuation_paused)
            && !parallel_continuation_enabled;
        request.context.can_queue_next =
            auto_follow.can_queue_next() || parallel_continuation_enabled;
        request.context.stop_keyword = auto_follow.stop_keyword.clone();
        request.context.stop_keyword_matched = request
            .context
            .latest_main_reply
            .as_deref()
            .is_some_and(|reply| auto_follow.matches_stop_keyword(reply));
        request.context.no_file_changes_stop_matched =
            auto_follow.stop_on_no_file_changes && request.changed_planning_file_paths.is_empty();
        if !continues_auto_follow {
            // 자동 후속 차선은 다른 thread 가 가졌다 (plan 18 Q5-3). 평가는 planning 정산만 하고 이어 가지 않는다.
            request.context.continuation_paused = true;
            request.context.can_queue_next = false;
        }
        let correlation = PostTurnEvaluationCorrelation::new(
            take_generation(next_generation, "post-turn evaluation"),
            request.context.thread_id.clone(),
            request.completed_turn_id.clone(),
            request.workspace_directory.clone(),
            request.context.planning_workspace_directory.clone(),
        );
        request.continuation_permit = self.post_turn_continuation_gate.capture();
        self.conversation_runtime
            .begin_post_turn_evaluation(ActivePostTurnEvaluation {
                correlation: correlation.clone(),
                continuation_permit: request.continuation_permit.clone(),
            });
        Some(correlation)
    }

    /// 이 thread 가 돌리는 평가의 완료를 받는다. 정확히 그 평가의 완료만 받는다.
    fn accept_post_turn_evaluation(
        &mut self,
        correlation: &PostTurnEvaluationCorrelation,
        execution: &PostTurnExecution,
    ) -> bool {
        if self.active_post_turn_evaluation_correlation() != Some(correlation)
            || !correlation.matches_execution(execution)
        {
            return false;
        }
        if !self
            .turn_stream_state
            .accept_post_turn_evaluation_completion(execution)
        {
            return false;
        }
        self.conversation_runtime
            .await_post_turn_route(correlation.clone(), Box::new(execution.clone()))
    }

    fn set_parallel_post_turn_rearm(&mut self, rearmed: bool) {
        /*
         * Turning parallel routing off must not revoke an independently
         * authorized single-session continuation. In that case the exact
         * worker may finish and NativeClientRuntime will resolve its route to
         * AutoSubmit after the parallel control-plane declines it. Every other
         * parallel policy change still settles the in-flight correlation before
         * changing authority, so a late worker cannot regain a route.
         */
        let preserves_single_session_continuation = !rearmed
            && self
                .conversation_runtime
                .snapshot()
                .auto_follow
                .can_queue_next();
        if !preserves_single_session_continuation {
            self.settle_post_turn_continuation_for_policy_change();
        }
        self.conversation_runtime
            .set_parallel_post_turn_rearm(rearmed);
    }

    fn prune_post_turn_evaluation_for_lifecycle(&mut self) {
        let should_prune = self.active_post_turn_evaluation().is_some_and(|active| {
            !self.turn_stream_state.can_start_post_turn_evaluation(
                &active.correlation.thread_id,
                &active.correlation.completed_turn_id,
            )
        });
        if should_prune {
            self.cancel_active_post_turn_evaluation();
        }
    }

    fn cancel_active_post_turn_evaluation(&mut self) {
        if let Some(active) = self.conversation_runtime.cancel_post_turn_evaluation() {
            active.continuation_permit.invalidate_if_current();
        }
    }

    fn invalidate_post_turn_continuation(&mut self) {
        self.post_turn_continuation_gate.advance();
        self.cancel_active_post_turn_evaluation();
    }

    fn settle_post_turn_continuation_for_policy_change(&mut self) {
        self.post_turn_continuation_gate.advance();
        let active = self.active_post_turn_evaluation().cloned();
        if let Some(active) = active.as_ref()
            && !self.turn_stream_state.settle_post_turn_terminal(
                &active.correlation.thread_id,
                &active.correlation.completed_turn_id,
            )
        {
            // gate 를 이미 넘겼으므로 permit 은 따로 무효로 만들지 않는다 (Q2-1 이전 동작).
            let _ = self.conversation_runtime.cancel_post_turn_evaluation();
            return;
        }
        let settled = self
            .conversation_runtime
            .settle_in_flight_post_turn_without_continuation();
        if let Some(active) = active {
            debug_assert_eq!(
                settled.as_ref(),
                Some(&active.correlation),
                "post-turn worker and runtime authority must settle the same correlation"
            );
        }
    }

    fn schedule_stop_synchronization_after_turn_started(
        &mut self,
        stop_effects: &mut Vec<StopEffectIntent>,
    ) {
        let Some(active) = self.active_stop_request else {
            return;
        };
        if active.invalidated
            || !active.synchronize_after_turn_started
            || active.pending_attempt.is_some()
            || active.correlation.turn_submission
                != self.conversation_runtime.active_turn_correlation()
            || !self.turn_stream_state.has_active_turn()
        {
            return;
        }
        let intent = if active.targeted {
            let Some((thread_id, Some(turn_id))) = self
                .thread_turn()
                .map(|turn| (turn.thread_id, turn.turn_id))
            else {
                return;
            };
            StopEffectIntent::InterruptTurn {
                correlation: active.correlation,
                thread_id,
                turn_id,
            }
        } else {
            StopEffectIntent::Request {
                correlation: active.correlation,
                attempt: StopRequestAttempt::AfterTurnStarted,
            }
        };
        let active = self
            .active_stop_request
            .as_mut()
            .expect("the checked stop request must remain present");
        active.synchronize_after_turn_started = false;
        active.pending_attempt = Some(StopRequestAttempt::AfterTurnStarted);
        stop_effects.push(intent);
    }

    fn clear_stop_request_for_turn(
        &mut self,
        correlation: TurnSubmissionCorrelation,
        stop_effects: &mut Vec<StopEffectIntent>,
    ) {
        if self
            .active_stop_request
            .is_none_or(|active| active.correlation.turn_submission != Some(correlation))
        {
            return;
        }
        self.invalidate_stop_request_for_lifecycle(stop_effects);
    }

    fn invalidate_stop_request_for_lifecycle(&mut self, stop_effects: &mut Vec<StopEffectIntent>) {
        let Some(active) = self.active_stop_request.as_mut() else {
            return;
        };
        if active.pending_attempt.is_none() {
            self.active_stop_request = None;
            return;
        }
        if active.invalidated {
            return;
        }
        active.invalidated = true;
        active.synchronize_after_turn_started = false;
        stop_effects.push(StopEffectIntent::Invalidate {
            correlation: active.correlation,
        });
    }
}

/// 다른 session 때문에 새 턴을 받을 수 없는 이유이다. 턴을 넣기 전에 reducer 가 읽어 둔다.
struct OtherSessionBlocks {
    turn_without_room: Option<TurnSubmissionCorrelation>,
    pending_stop: Option<ActiveStopRequest>,
}

/*
 * 커널이 session 에 주는 번호이다 (plan 18 Q5-2c). thread id 는 키로 쓰지 않는다: 턴을 받은 뒤에 정해지고
 * (`ThreadPrepared`), thread id 가 없는 채로 뒤로 가는 session 이 있다. session 을 뒤로 보낼 때 새 번호를 준다.
 * 그래서 뒤의 session 의 번호 차례는 뒤로 보낸 차례이다.
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SessionKey(u64);

/*
 * session 의 맵과 보는 자리이다 (plan 18 Q5-2c). 보는 자리는 맵의 키이다. 보는 session 은 늘 맵에 있다. 규칙은
 * 키로 session 을 찾아 그 session 만 고친다. thread id 는 session 의 값이다.
 */
#[derive(Clone)]
struct ThreadSessions {
    by_key: std::collections::BTreeMap<SessionKey, ThreadSession>,
    viewed: SessionKey,
    next_key: u64,
}

impl ThreadSessions {
    fn new() -> Self {
        let viewed = SessionKey(0);
        Self {
            by_key: std::collections::BTreeMap::from([(viewed, ThreadSession::new())]),
            viewed,
            next_key: 1,
        }
    }

    fn issue_key(&mut self) -> SessionKey {
        SessionKey(take_generation(&mut self.next_key, "thread session key"))
    }

    /// 클라이언트가 보는 session 이다. 보지 않는 session 의 결과는 화면용 투영으로 내지 않는다.
    fn is_viewed(&self, key: SessionKey) -> bool {
        key == self.viewed
    }

    fn viewed(&self) -> &ThreadSession {
        &self.by_key[&self.viewed]
    }

    fn viewed_mut(&mut self) -> &mut ThreadSession {
        self.get_mut(self.viewed)
    }

    fn get_mut(&mut self, key: SessionKey) -> &mut ThreadSession {
        self.by_key
            .get_mut(&key)
            .expect("a found session key must remain in the map until it is settled")
    }

    /// 뒤의 session 이다. 뒤로 보낸 차례이다.
    fn background(&self) -> impl Iterator<Item = (SessionKey, &ThreadSession)> + '_ {
        self.by_key
            .iter()
            .filter(|(key, _)| !self.is_viewed(**key))
            .map(|(key, session)| (*key, session))
    }

    fn background_mut(&mut self) -> impl Iterator<Item = &mut ThreadSession> + '_ {
        let viewed = self.viewed;
        self.by_key
            .iter_mut()
            .filter(move |(key, _)| **key != viewed)
            .map(|(_, session)| session)
    }

    /// 모든 session 이다. 보는 session 이 먼저이고 뒤의 session 이 뒤로 보낸 차례로 온다.
    fn all(&self) -> impl Iterator<Item = &ThreadSession> + '_ {
        std::iter::once(self.viewed()).chain(self.background().map(|(_, session)| session))
    }

    /// `owns` 가 맞는 session 의 키이다. 보는 session 을 먼저 본다.
    fn find(&self, owns: impl Fn(&ThreadSession) -> bool) -> Option<SessionKey> {
        if owns(self.viewed()) {
            return Some(self.viewed);
        }
        self.background()
            .find(|(_, session)| owns(session))
            .map(|(key, _)| key)
    }

    /// 모든 session 에 `reduce` 를 실행한다. 보는 session 이 먼저이다. 일이 끝난 뒤의 session 은 지운다.
    fn for_each(&mut self, mut reduce: impl FnMut(&mut ThreadSession)) {
        reduce(self.viewed_mut());
        self.background_mut().for_each(&mut reduce);
        let viewed = self.viewed;
        self.by_key
            .retain(|key, session| *key == viewed || session.is_busy());
    }

    /// 규칙을 처리한 뒤에 부른다. 일이 끝난 뒤의 session 은 지운다. 보는 session 은 지우지 않는다.
    fn settle(&mut self, key: SessionKey) {
        if !self.is_viewed(key)
            && self
                .by_key
                .get(&key)
                .is_some_and(|session| !session.is_busy())
        {
            self.by_key.remove(&key);
        }
    }

    /// 뒤에 session 을 더한다. 뒤의 차례의 끝이다.
    fn push_background(&mut self, session: ThreadSession) {
        let key = self.issue_key();
        self.by_key.insert(key, session);
    }

    /// 보는 session 에 일이 남아 있으면 뒤로 보내고, 보는 자리에는 새 session 을 둔다.
    fn send_busy_viewed_to_background(&mut self) {
        if !self.viewed().is_busy() {
            return;
        }
        let view = self.viewed().detached_view();
        let busy = self
            .by_key
            .remove(&self.viewed)
            .expect("the viewed session must remain in the map");
        self.push_background(busy);
        self.viewed = self.issue_key();
        self.by_key.insert(self.viewed, view);
    }

    /// 뒤의 session 을 보는 자리로 가져온다. 이전에 보던 session 은 버린다.
    fn view_background(&mut self, key: SessionKey) {
        let previous = std::mem::replace(&mut self.viewed, key);
        self.by_key.remove(&previous);
    }

    fn background_count(&self) -> usize {
        self.by_key.len() - 1
    }
}

#[derive(Clone)]
pub(super) struct ConversationTurnFeatureReducer {
    /*
     * session 의 맵과 보는 자리이다 (plan 18 Q5-2c). 클라이언트가 다른 대화를 열 때 일이 남아 있던 session 은 뒤에
     * 남는다 (plan 18 K2-3). correlation 으로 주인을 찾아 끝까지 처리하고, 일이 끝나면 지운다. 보는 thread 를 다시
     * 열면 보는 자리로 돌아온다.
     */
    sessions: ThreadSessions,
    // 함께 도는 턴의 수의 정책이다 (plan 18 Q5-1). 커널을 조립할 때 정한다.
    turn_concurrency: super::TurnConcurrencyPolicy,
    // 승인 검토 저장은 모든 thread 를 통틀어 한 줄로 차례대로 한다. 그래서 session 밖에 둔다. 실패를 알릴 턴은 session 에 있다.
    approval_review_persistence: ApprovalReviewPersistenceCoordinator,
    // 클라이언트에 마지막으로 알린 뒤의 thread 요약이다 (plan 18 K2-4).
    published_thread_activity: Vec<ThreadActivitySummary>,
    // 그 요약을 알릴 때의 thread 별 턴이다 (plan 19 Q3-2, plan 18 K4-4). 턴 기록의 이전 값이다.
    published_thread_turns: Vec<crate::domain::kernel_event::ThreadTurn>,
    // 호스트가 꺼내 가기 전의 판단 사건이다 (plan 19 Q3-1, Q3-2). 클라이언트에 알릴 thread 요약처럼 내보낼 값이다.
    kernel_records: Vec<crate::domain::kernel_event::KernelEvent>,
    // 효과의 완료를 기다리는 명령이다 (plan 18 K4-4b). 완료가 오면 그 연산의 끝을 기록한다. 기록과 같은 곳에 둔다.
    command_operations: super::command_operation::CommandOperationTracker,
    next_conversation_load_generation: u64,
    in_flight_conversation_load: Option<ConversationLoadCorrelation>,
    deferred_conversation_load: Option<DeferredConversationLoadIntent>,
    next_turn_submission_generation: u64,
    next_post_turn_evaluation_generation: u64,
    next_stop_request_generation: u64,
    next_turn_steer_generation: u64,
    next_approval_decision_generation: u64,
}

impl std::fmt::Debug for ConversationTurnFeatureReducer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConversationTurnFeatureReducer")
            .field(
                "conversation_runtime",
                &self.sessions.viewed().conversation_runtime,
            )
            .field(
                "in_flight_conversation_load",
                &self.in_flight_conversation_load,
            )
            .field(
                "post_turn",
                self.sessions.viewed().conversation_runtime.post_turn(),
            )
            .field(
                "active_stop_request",
                &self.sessions.viewed().active_stop_request,
            )
            .field(
                "active_turn_steer",
                &self.sessions.viewed().active_turn_steer,
            )
            .field("background_sessions", &self.sessions.background_count())
            .finish_non_exhaustive()
    }
}

impl ConversationTurnFeatureReducer {
    /// 이 평가가 클라이언트가 보지 않는 thread 의 것이다. 그 결과는 클라이언트에 알리지 않는다.
    pub(super) fn post_turn_evaluation_is_background(
        &self,
        correlation: &PostTurnEvaluationCorrelation,
    ) -> bool {
        let owns = |session: &ThreadSession| {
            session.evaluates_post_turn(correlation) || session.awaits_post_turn_route(correlation)
        };
        !owns(self.sessions.viewed())
            && self.sessions.background().any(|(_, session)| owns(session))
    }

    /// 마지막으로 알린 뒤 일이 남은 thread 요약이 바뀌었으면 새 요약을 돌려준다 (plan 18 K2-4, K3-3a).
    /// 보는 thread 도 일이 남아 있으면 담는다. 원격 클라이언트는 보는 자리를 모르기 때문이다.
    pub(super) fn take_thread_activity_change(&mut self) -> Option<Vec<ThreadActivitySummary>> {
        let busy_sessions = || {
            std::iter::once(self.sessions.viewed())
                .filter(|session| session.is_busy())
                .chain(self.sessions.background().map(|(_, session)| session))
        };
        let activity = busy_sessions()
            .filter_map(ThreadSession::activity_summary)
            .collect::<Vec<_>>();
        let turns = busy_sessions()
            .filter_map(ThreadSession::thread_turn)
            .collect::<Vec<_>>();
        // 턴의 연산 id 는 요약에 없다. 그래서 턴도 따로 견준다. 보통은 요약과 함께 바뀐다.
        if activity == self.published_thread_activity && turns == self.published_thread_turns {
            return None;
        }
        self.published_thread_activity = activity.clone();
        self.published_thread_turns = turns;
        Some(activity)
    }

    /// 명령이 낸 효과에 그 연산을 묶는다 (plan 18 K4-4b). 효과의 완료가 그 명령의 끝이다.
    pub(super) fn track_command_operation(
        &mut self,
        effect: super::command_operation::CommandEffectKey,
        operation: super::command_operation::OpenCommandOperation,
    ) {
        self.command_operations.track(effect, operation);
    }

    /// 완료된 효과를 기다리던 명령을 꺼낸다. 기록된 명령이 낸 효과가 아니면 `None` 이다.
    pub(super) fn complete_command_operation(
        &mut self,
        effect: &super::command_operation::CommandEffectKey,
    ) -> Option<super::command_operation::OpenCommandOperation> {
        self.command_operations.complete(effect)
    }

    pub(super) fn record_kernel_event(&mut self, event: crate::domain::kernel_event::KernelEvent) {
        self.kernel_records.push(event);
    }

    pub(super) fn has_kernel_record(
        &self,
        event: &crate::domain::kernel_event::KernelEvent,
    ) -> bool {
        self.kernel_records.contains(event)
    }

    pub(super) fn take_kernel_records(&mut self) -> Vec<crate::domain::kernel_event::KernelEvent> {
        std::mem::take(&mut self.kernel_records)
    }

    /// 마지막으로 thread 요약을 알릴 때의 thread 별 턴이다 (plan 19 Q3-2). 턴 기록의 이전 값이다.
    pub(super) fn published_thread_turns(&self) -> Vec<crate::domain::kernel_event::ThreadTurn> {
        self.published_thread_turns.clone()
    }

    /// 이 턴 제출을 낸 명령의 연산 id 이다 (plan 18 K4-4). 명령이 낸 턴이 아니면 `None` 이다.
    pub(super) fn operation_of_turn(&self, correlation: TurnSubmissionCorrelation) -> Option<i64> {
        self.sessions
            .all()
            .find(|session| session.owns_turn(correlation))
            .and_then(|session| session.op_id)
    }

    /// 마지막으로 알린 thread 요약의 기다리는 승인이다 (plan 19 Q3-5). 승인 기록의 이전 값이다.
    pub(super) fn published_thread_approvals(
        &self,
    ) -> Vec<crate::domain::kernel_event::PendingApproval> {
        pending_approvals(&self.published_thread_activity)
    }

    /// 이 thread 는 클라이언트가 보지 않는 중이다.
    pub(super) fn thread_is_background(&self, thread_id: &str) -> bool {
        !self.sessions.viewed().streams_thread(thread_id)
            && self
                .sessions
                .background()
                .any(|(_, session)| session.streams_thread(thread_id))
    }

    /*
     * `slot` 이 아닌 session 들이다. 차례는 Q5-2 이전과 같다: 뒤의 session 을 차례대로 보고, `slot` 이 뒤의 자리이면
     * 그 자리에서 보는 session 을 본다. 거절이 대는 턴과 정지가 이 차례로 정해진다.
     */
    fn other_sessions(&self, slot: SessionKey) -> impl Iterator<Item = &ThreadSession> + '_ {
        self.sessions.background().map(move |(key, session)| {
            if key == slot {
                self.sessions.viewed()
            } else {
                session
            }
        })
    }

    /*
     * 다른 session 때문에 `slot` 의 session 이 새 턴을 받을 수 없는 이유이다. 다른 session 의 턴이 정책의 수만큼
     * 돌면 그 턴 중 하나이다 (plan 18 Q5-1). 정책 값이 1 이면 다른 session 의 턴 하나가 자리를 모두 쓴다.
     */
    fn other_session_blocks(&self, slot: SessionKey) -> OtherSessionBlocks {
        let turns = || {
            self.other_sessions(slot)
                .filter_map(|session| session.conversation_runtime.active_turn_correlation())
        };
        OtherSessionBlocks {
            turn_without_room: if self.turn_concurrency.has_room(turns().count()) {
                None
            } else {
                turns().next()
            },
            pending_stop: self.other_sessions(slot).find_map(|session| {
                session
                    .active_stop_request
                    .filter(|active| active.pending_attempt.is_some() && !active.targeted)
            }),
        }
    }

    /*
     * 호스트가 다음에 할 턴 뒤 일이다 (plan 19 Q2-2). Q2-2 이전의 호스트처럼 평가 시작을 경로 결정보다 먼저 한다. 보는
     * session 을 먼저 보고 뒤의 session 을 본다. `ThreadSessions::find` 가 같은 차례로 주인을 찾는다.
     */
    pub(super) fn next_post_turn_host_step(&self) -> Option<PostTurnHostStep> {
        let sessions = || self.sessions.all();
        if let Some(pending) =
            sessions().find_map(|session| session.conversation_runtime.post_turn().due_evaluation())
        {
            return Some(PostTurnHostStep::StartEvaluation {
                planning_workspace_directory: pending.planning_workspace_directory.clone(),
            });
        }
        let mut awaiting = sessions()
            .filter_map(|session| {
                let (correlation, execution) =
                    session.conversation_runtime.post_turn().awaiting_route()?;
                Some((session, correlation, execution))
            })
            .collect::<Vec<_>>();
        if self.turn_concurrency.allows_several() {
            /*
             * 차선이 없는 thread 의 평가는 이어 가지 않고 끝낸다 (plan 18 Q5-3). 평가기가 프롬프트를 답했어도 같다. 차선을
             * 가진 thread 의 평가만 경로를 고른다. 그래서 planning 큐의 머리를 두 thread 가 함께 집지 않는다.
             */
            let (lane, plain): (Vec<_>, Vec<_>) = awaiting
                .into_iter()
                .partition(|(session, _, _)| session.holds_auto_follow_lane);
            if !plain.is_empty() {
                return Some(PostTurnHostStep::SettleWithoutContinuation {
                    correlations: plain
                        .iter()
                        .map(|(_, correlation, _)| (*correlation).clone())
                        .collect(),
                });
            }
            awaiting = lane;
        }
        match awaiting.as_slice() {
            [] => None,
            [(session, correlation, execution)] => Some(PostTurnHostStep::RouteContinuation(
                Box::new(PostTurnRouteWork {
                    correlation: (*correlation).clone(),
                    execution: Box::new((*execution).clone()),
                    runtime: session.conversation_runtime.snapshot(),
                }),
            )),
            several => Some(PostTurnHostStep::SettleWithoutContinuation {
                correlations: several
                    .iter()
                    .map(|(_, correlation, _)| (*correlation).clone())
                    .collect(),
            }),
        }
    }

    /// 자동 후속 턴을 만들 때 쓰는 그 thread 의 runtime 값과 턴 옵션이다.
    pub(super) fn turn_context_for_thread(
        &self,
        thread_id: &str,
    ) -> (
        ConversationRuntimeSnapshot,
        crate::domain::conversation::ConversationTurnOptions,
    ) {
        let session = self
            .sessions
            .all()
            .find(|session| session.streams_thread(thread_id))
            .unwrap_or(self.sessions.viewed());
        (
            session.conversation_runtime.snapshot(),
            session.turn_options.clone(),
        )
    }

    /// 일이 남은 session 이 있다 (턴, 승인, 자동 후속, 평가, 정지, steer). 보는 session 과 뒤로 보낸 session 을 함께 본다.
    pub(super) fn has_busy_session(&self) -> bool {
        self.sessions.all().any(ThreadSession::is_busy)
    }

    #[cfg(test)]
    pub(super) fn background_session_count(&self) -> usize {
        self.sessions.background_count()
    }

    pub(super) fn new() -> Self {
        Self {
            sessions: ThreadSessions::new(),
            turn_concurrency: super::TurnConcurrencyPolicy::default(),
            approval_review_persistence: ApprovalReviewPersistenceCoordinator::new(),
            published_thread_activity: Vec::new(),
            published_thread_turns: Vec::new(),
            command_operations: Default::default(),
            kernel_records: Vec::new(),
            next_conversation_load_generation: 1,
            in_flight_conversation_load: None,
            deferred_conversation_load: None,
            next_turn_submission_generation: 1,
            next_post_turn_evaluation_generation: 1,
            next_stop_request_generation: 1,
            next_turn_steer_generation: 1,
            next_approval_decision_generation: 1,
        }
    }

    pub(super) fn set_turn_options(
        &mut self,
        turn_options: crate::domain::conversation::ConversationTurnOptions,
    ) {
        self.sessions.viewed_mut().turn_options = turn_options;
    }

    /// 호스트가 평가를 시작할 때 가져간다. 한 번만 가져갈 수 있다.
    /*
     * 평가를 기다리는 턴을 꺼내서 바로 평가를 시작한다 (plan 18 K2-3). 꺼내기와 시작을 한 session 안에서
     * 함께 한다. 따로 하면 뒤에서 도는 session 이 그 사이에 "할 일 없음"으로 지워진다.
     */
    pub(super) fn start_due_post_turn_evaluation(
        &mut self,
        build_request: impl FnOnce(PendingPostTurnEvaluation) -> PostTurnRequest,
    ) -> Option<(PostTurnEvaluationCorrelation, PostTurnRequest)> {
        let slot = self.sessions.find(ThreadSession::has_due_post_turn)?;
        let continues_auto_follow = self.continues_auto_follow(slot);
        let session = self.sessions.get_mut(slot);
        let started = session
            .conversation_runtime
            .take_due_post_turn()
            .and_then(|pending| {
                let mut request = build_request(pending);
                let correlation = session.admit_post_turn_evaluation(
                    &mut self.next_post_turn_evaluation_generation,
                    &mut request,
                    continues_auto_follow,
                )?;
                Some((correlation, request))
            });
        self.sessions.settle(slot);
        started
    }

    pub(super) fn runtime_snapshot(&self) -> ConversationRuntimeSnapshot {
        self.sessions.viewed().conversation_runtime.snapshot()
    }

    pub(super) fn active_conversation_load_for_thread(
        &self,
        thread_id: &str,
    ) -> Option<ConversationLoadCorrelation> {
        self.in_flight_conversation_load
            .as_ref()
            .filter(|load| load.requested_thread_id == thread_id)
            .cloned()
    }

    pub(super) fn admit_conversation_load(
        &mut self,
        thread_id: String,
        fallback_workspace_directory: String,
        blocked_by_session_rename: bool,
    ) -> ConversationLoadAdmission {
        /*
         * 대화를 여는 일은 보는 thread 만 바꾼다 (plan 18 K2-3, KP-03). 일이 남은 session 은 뒤에서 계속 돈다.
         * 이름 바꾸기 때문에 로드가 미뤄져도 같다. 정지가 끝나기를 기다리는 session 만 보는 자리에 남는다.
         */
        if !self.stop_request_settlement_pending() {
            self.sessions.send_busy_viewed_to_background();
        }
        let viewed = self.sessions.viewed_mut();
        viewed.invalidate_post_turn_continuation();
        let mut stop_effects = Vec::new();
        viewed.invalidate_stop_request_for_lifecycle(&mut stop_effects);
        if self.stop_request_settlement_pending() || blocked_by_session_rename {
            self.deferred_conversation_load = Some(DeferredConversationLoadIntent {
                thread_id,
                fallback_workspace_directory,
            });
            return ConversationLoadAdmission::Deferred { stop_effects };
        }

        self.deferred_conversation_load = None;
        let viewed = self.sessions.viewed_mut();
        viewed.active_stop_request = None;
        viewed.active_turn_steer = None;
        viewed.conversation_runtime.invalidate_conversation();
        viewed.approval_review_turn = None;
        viewed.guarded_session_rename_stream = None;
        let correlation = ConversationLoadCorrelation::new(
            take_generation(
                &mut self.next_conversation_load_generation,
                "conversation load",
            ),
            thread_id,
        );
        self.in_flight_conversation_load = Some(correlation.clone());
        viewed.turn_stream_state = TurnStreamState::new();
        viewed.prune_post_turn_evaluation_for_lifecycle();
        ConversationLoadAdmission::Started {
            correlation,
            fallback_workspace_directory,
            stop_effects,
        }
    }

    pub(super) fn take_deferred_conversation_load(&mut self) -> Option<(String, String)> {
        self.deferred_conversation_load
            .take()
            .map(|intent| (intent.thread_id, intent.fallback_workspace_directory))
    }

    pub(super) fn reduce_conversation_invalidation(&mut self) -> ConversationLifecycleReduction {
        /*
         * 새 대화를 열면 일이 남은 session 은 뒤에서 계속 돈다 (plan 18 K2-3). 정지가 끝나기를 기다리는 session 도
         * 뒤로 보낸다. 그 정지 요청은 대화를 떠나므로 먼저 무효로 만든다 (다른 대화를 열 때와 같다). 정지 완료는
         * 뒤의 session 을 찾아간다. 이전에는 그 session 을 보는 자리에서 지워서, 돌고 있는 턴을 커널이 잊었다:
         * 남은 일이 없다고 답했고 두 번째 턴을 받았다 (plan 19 Q3-7 의 시뮬레이션이 찾았다).
         */
        let mut stop_effects = Vec::new();
        if self.stop_request_settlement_pending() {
            self.sessions
                .viewed_mut()
                .invalidate_stop_request_for_lifecycle(&mut stop_effects);
        }
        self.sessions.send_busy_viewed_to_background();
        let viewed = self.sessions.viewed_mut();
        viewed.invalidate_post_turn_continuation();
        self.deferred_conversation_load = None;
        self.in_flight_conversation_load = None;
        // 정지 요청이나 steer 가 있던 session 은 일이 남은 session 이라 위에서 뒤로 갔다. 보는 자리에는 둘 다 없다.
        viewed.conversation_runtime.invalidate_conversation();
        viewed.approval_review_turn = None;
        viewed.guarded_session_rename_stream = None;
        viewed.turn_stream_state = TurnStreamState::new();
        ConversationLifecycleReduction { stop_effects }
    }

    pub(super) fn complete_conversation_load(
        &mut self,
        correlation: &ConversationLoadCorrelation,
        loaded_identity: Option<LoadedConversationStreamIdentity>,
    ) -> Option<ConversationLifecycleReduction> {
        if self.in_flight_conversation_load.as_ref() != Some(correlation) {
            return None;
        }
        let viewed = self.sessions.viewed_mut();
        viewed.invalidate_post_turn_continuation();
        self.in_flight_conversation_load = None;
        let mut stop_effects = Vec::new();
        viewed.invalidate_stop_request_for_lifecycle(&mut stop_effects);
        viewed.active_turn_steer = None;
        viewed.conversation_runtime.invalidate_conversation();
        viewed.approval_review_turn = None;
        viewed.guarded_session_rename_stream = None;
        viewed.turn_stream_state = TurnStreamState::new();
        // 다른 대화를 열면 이전 대화의 메시지와 평가 대기 턴은 버린다.
        viewed.post_turn_messages = PostTurnMessages::default();
        viewed.conversation_runtime.discard_due_post_turn();
        let resumed_key = loaded_identity.as_ref().and_then(|identity| {
            self.sessions
                .background()
                .find(|(_, session)| session.streams_thread(&identity.thread_id))
                .map(|(key, _)| key)
        });
        if let Some(key) = resumed_key {
            // 뒤에서 돌던 thread 를 다시 열었다. 진행 상태와 승인 검토 저장의 턴을 그대로 보는 자리로 가져온다.
            self.sessions.view_background(key);
        } else if let Some(identity) = loaded_identity {
            self.sessions
                .viewed_mut()
                .turn_stream_state
                .seed_loaded_thread_projection(
                    identity.thread_id,
                    identity.title,
                    identity.workspace_directory,
                    identity.item_lifecycle,
                );
        }
        self.sessions
            .viewed_mut()
            .prune_post_turn_evaluation_for_lifecycle();
        Some(ConversationLifecycleReduction { stop_effects })
    }

    pub(super) fn admit_turn_submission(
        &mut self,
        request: &TurnSubmissionRequest,
    ) -> TurnSubmissionAdmission {
        // 자동 후속 턴은 원래 thread 의 session 에 넣는다. 사람이 낸 턴과 주인이 없는 자동 후속 턴은 보는 session 에 넣는다.
        let slot = request
            .auto_follow_source
            .as_ref()
            .filter(|_| request.prompt_origin == super::CorePromptOrigin::AutoFollow)
            .and_then(|source| {
                self.sessions
                    .find(|session| session.streams_thread(&source.thread_id))
            })
            .unwrap_or(self.sessions.viewed);
        // A raw manual submission belongs to the viewed thread. In an empty view,
        // single-turn recovery can still resume the last thread. With concurrent turns,
        // a background session must retain sole ownership of its thread.
        if request.prompt_origin != super::CorePromptOrigin::AutoFollow
            && let Some(target) = request.thread_id.as_deref()
        {
            let viewed = self.sessions.viewed().turn_stream_state.thread_id();
            if viewed.is_some_and(|thread| thread != target)
                || (self.turn_concurrency.allows_several() && self.thread_is_background(target))
            {
                return TurnSubmissionAdmission::RejectedUnavailable;
            }
        }
        let admission = self.admit_turn_submission_at(slot, request);
        self.sessions.settle(slot);
        admission
    }

    /// 이 thread 의 session 이 있다. 보는 thread 이거나 일이 남은 thread 이다 (plan 18 K3-3b).
    pub(super) fn has_session_for_thread(&self, thread_id: &str) -> bool {
        self.sessions
            .all()
            .any(|session| session.streams_thread(thread_id))
    }

    /*
     * 이 thread 는 지금 새 프롬프트를 받을 수 없다 (plan 18 K3-3b). 그 thread 에 일이 남아 있거나, 도는 턴이 정책의
     * 수만큼 있다 (plan 18 Q5-1). 준비는 planning 작업을 만들므로 그 전에 거절한다.
     */
    pub(super) fn thread_rejects_new_prompt(&self, thread_id: &str) -> bool {
        let sessions = || self.sessions.all();
        let running = sessions()
            .filter(|session| {
                session
                    .conversation_runtime
                    .active_turn_correlation()
                    .is_some()
            })
            .count();
        !self.turn_concurrency.has_room(running)
            || sessions().any(|session| session.streams_thread(thread_id) && session.is_busy())
    }

    /*
     * 동시 턴 수가 2 이상일 때, 큐에 남긴 thread 프롬프트를 지금 낼 자리가 있다 (plan 18 Q5-3). 턴을 받는 규칙과 같은
     * 것을 본다: 그 thread 가 쉬고, 도는 턴이 정책의 수보다 적고, 끝나지 않은 정지가 없다. 다시 낸 프롬프트는 거절되면
     * 버려지므로 받을 수 있을 때만 낸다. 같은 planning 작업을 다른 thread 의 일이 쥐고 있으면 기다린다.
     */
    pub(super) fn queued_thread_prompt_has_room(&self, thread_id: &str, task_id: &str) -> bool {
        self.turn_concurrency.allows_several()
            && !self.thread_rejects_new_prompt(thread_id)
            && !self.sessions.all().any(|session| {
                session
                    .active_stop_request
                    .is_some_and(|active| active.pending_attempt.is_some() && !active.targeted)
                    || (session.is_busy()
                        && session
                            .conversation_runtime
                            .snapshot()
                            .planning_handoff
                            .is_some_and(|handoff| handoff.task_id == task_id))
            })
    }

    /// 함께 도는 턴의 수의 정책을 정한다 (plan 18 Q5-1). 커널을 조립할 때 한 번 부른다.
    pub(super) fn set_turn_concurrency(&mut self, policy: super::TurnConcurrencyPolicy) {
        self.turn_concurrency = policy;
    }

    /*
     * thread 를 지정한 턴을 그 thread 의 session 에 넣는다 (plan 18 K3-3b). 그 thread 의 session 이 없으면 보는
     * session 의 설정으로 뒤에 새로 만든다. 보는 자리는 바꾸지 않는다. 거절되면 새 session 은 일이 없어서 지워진다.
     */
    pub(super) fn admit_thread_turn_submission(
        &mut self,
        thread_id: &str,
        request: &TurnSubmissionRequest,
        op_id: Option<i64>,
    ) -> TurnSubmissionAdmission {
        if !self.has_session_for_thread(thread_id) {
            let mut session = self.sessions.viewed().detached_view();
            session.turn_stream_state.seed_loaded_thread_projection(
                thread_id,
                "",
                request.workspace_directory.clone(),
                ConversationItemLifecycleProjection::default(),
            );
            self.sessions.push_background(session);
        }
        let Some(slot) = self
            .sessions
            .find(|session| session.streams_thread(thread_id))
        else {
            return TurnSubmissionAdmission::RejectedUnavailable;
        };
        let admission = self.admit_turn_submission_at(slot, request);
        if matches!(admission, TurnSubmissionAdmission::Accepted { .. }) {
            self.sessions.get_mut(slot).op_id = op_id;
        }
        self.sessions.settle(slot);
        admission
    }

    /// `slot` 의 session 에 턴을 넣는다. 다른 session 의 턴과 정지는 먼저 읽는다. 규칙은 session 하나만 고친다.
    fn admit_turn_submission_at(
        &mut self,
        slot: SessionKey,
        request: &TurnSubmissionRequest,
    ) -> TurnSubmissionAdmission {
        let other = self.other_session_blocks(slot);
        let admission = self.sessions.get_mut(slot).admit_turn_submission(
            request,
            other,
            &mut self.next_turn_submission_generation,
        );
        if matches!(admission, TurnSubmissionAdmission::Accepted { .. })
            && self.turn_concurrency.allows_several()
        {
            // 차선을 가진 다른 thread 가 없으면 이 thread 가 차선을 가진다. 있으면 이 턴은 보통의 대화 턴이다.
            let held_elsewhere = self
                .sessions
                .by_key
                .iter()
                .any(|(key, session)| *key != slot && Self::holds_lane(session));
            self.sessions.get_mut(slot).holds_auto_follow_lane = !held_elsewhere;
        }
        admission
    }

    /*
     * 자동 후속 차선을 가진 session 이다 (plan 18 Q5-3). 차선은 일이 남은 session 만 쥔다. 턴을 받을 때 다른 session 이
     * 쥐고 있으면 차선을 주지 않으므로, 쥔 session 은 많아야 하나이다.
     */
    fn auto_follow_lane_holder(&self) -> Option<SessionKey> {
        self.sessions
            .by_key
            .iter()
            .find(|(_, session)| Self::holds_lane(session))
            .map(|(key, _)| *key)
    }

    /// 차선의 표시는 일이 남은 동안만 뜻이 있다. 일을 마친 session 의 표시는 다음 턴을 받을 때 다시 정한다.
    fn holds_lane(session: &ThreadSession) -> bool {
        session.holds_auto_follow_lane && session.is_busy()
    }

    /// 이 session 의 턴 뒤에 자동 후속을 이어 갈 수 있다. 동시 턴 수가 1 이면 차선이 없고 지금처럼 이어 간다.
    fn continues_auto_follow(&self, slot: SessionKey) -> bool {
        !self.turn_concurrency.allows_several() || self.auto_follow_lane_holder() == Some(slot)
    }

    pub(super) fn reduce_session_rename_projection(
        &mut self,
        correlation: &SessionRenameCorrelation,
    ) -> Option<TurnStreamSnapshot> {
        let viewed = self.sessions.viewed_mut();
        if viewed
            .turn_stream_state
            .matches_thread(&correlation.request.thread_id)
            && let Some(turn_correlation) = viewed.conversation_runtime.active_turn_correlation()
        {
            viewed.guarded_session_rename_stream = Some((turn_correlation, correlation.clone()));
        }
        viewed
            .turn_stream_state
            .apply_session_rename(&correlation.request.thread_id, &correlation.request.name)
    }

    pub(super) fn apply_correlated_turn_stream_event(
        &mut self,
        correlation: TurnSubmissionCorrelation,
        event: TurnStreamEvent,
    ) -> Option<TurnStreamReduction> {
        let slot = self
            .sessions
            .find(|session| session.owns_turn(correlation))?;
        let mut reduction = self.sessions.get_mut(slot).apply_turn_stream_event(
            correlation,
            event,
            &mut self.approval_review_persistence,
        );
        self.sessions.settle(slot);
        if !self.sessions.is_viewed(slot) {
            // 클라이언트는 이 thread 를 보지 않는다. 화면용 투영은 보내지 않는다.
            reduction.snapshots.clear();
        }
        Some(reduction)
    }

    pub(super) fn complete_approval_review_persistence(
        &mut self,
        correlation: &ApprovalReviewPersistenceCorrelation,
    ) -> Option<ApprovalReviewPersistenceSettlement> {
        self.approval_review_persistence.complete(correlation)
    }

    /*
     * 승인 검토 저장의 실패를 그 저장을 낸 thread 에 알린다 (#2796). 그 thread 의 자리에 남은 턴이 저장의 턴과 같아야
     * 한다. 다른 thread 의 턴은 그 자리를 바꾸지 않는다. 보지 않는 thread 이면 화면용 투영은 내지 않는다.
     */
    pub(super) fn apply_approval_review_persistence_failure(
        &mut self,
        correlation: &ApprovalReviewPersistenceCorrelation,
        notice: String,
    ) -> Option<TurnStreamSnapshot> {
        let slot = self.sessions.find(|session| {
            session.approval_review_turn == Some(correlation.turn_submission)
                && session
                    .turn_stream_state
                    .matches_conversation(&correlation.workspace_directory, &correlation.thread_id)
        })?;
        let snapshot = self
            .sessions
            .get_mut(slot)
            .turn_stream_state
            .apply_runtime_notice(notice);
        self.sessions.is_viewed(slot).then_some(snapshot)
    }

    pub(super) fn apply_runtime_notice(&mut self, notice: String) -> TurnStreamSnapshot {
        self.sessions
            .viewed_mut()
            .turn_stream_state
            .apply_runtime_notice(notice)
    }

    pub(super) fn apply_correlated_runtime_notice(
        &mut self,
        correlation: TurnSubmissionCorrelation,
        notice: String,
    ) -> Option<TurnStreamSnapshot> {
        let slot = self
            .sessions
            .find(|session| session.owns_turn(correlation))?;
        let snapshot = self
            .sessions
            .get_mut(slot)
            .turn_stream_state
            .apply_runtime_notice(notice);
        self.sessions.settle(slot);
        // 클라이언트는 뒤의 thread 를 보지 않는다. 화면용 투영은 보내지 않는다.
        self.sessions.is_viewed(slot).then_some(snapshot)
    }

    pub(super) fn apply_turn_workspace_change(
        &mut self,
        correlation: TurnSubmissionCorrelation,
        workspace_directory: String,
    ) -> bool {
        let Some(slot) = self.sessions.find(|session| session.owns_turn(correlation)) else {
            return false;
        };
        let replaced = self
            .sessions
            .get_mut(slot)
            .conversation_runtime
            .replace_active_turn_workspace(correlation, workspace_directory);
        self.sessions.settle(slot);
        replaced && self.sessions.is_viewed(slot)
    }

    pub(super) fn admit_stop_request(&mut self) -> StopRequestAdmission {
        let viewed = self.sessions.viewed_mut();
        /*
         * 뒤에서 받은 정지 기록(targeted)이 시도 없이 남아 있으면 새 정지로 바꾼다 (#2796). 그 기록은 다른 thread 를
         * 볼 때 낸 정지가 이 턴을 대상으로 적은 것이다. 그 정지가 실패했어도 이 thread 를 다시 멈출 수 있어야 한다.
         */
        if let Some(active) = viewed
            .active_stop_request
            .filter(|active| !active.targeted || active.pending_attempt.is_some())
        {
            return StopRequestAdmission::RejectedActive {
                active_correlation: active.correlation,
            };
        }
        let correlation = StopRequestCorrelation::new(
            take_generation(
                &mut self.next_stop_request_generation,
                "runtime stop request",
            ),
            viewed.conversation_runtime.active_turn_correlation(),
        );
        viewed.active_stop_request = Some(ActiveStopRequest {
            correlation,
            pending_attempt: Some(StopRequestAttempt::Initial),
            synchronize_after_turn_started: correlation.turn_submission.is_some()
                && !viewed.turn_stream_state.has_active_turn(),
            invalidated: false,
            targeted: false,
        });
        self.record_stop_for_background_turns();
        StopRequestAdmission::Accepted { correlation }
    }

    /*
     * 정지는 app-server 의 모든 턴에 닿는다. 뒤의 session 의 턴도 정지의 대상으로 적는다 (#2796). 그 기록은 그 턴만
     * 가리키므로 새 턴을 막지 않는다. 턴이 끝나면 지운다.
     * 정지는 그 뒤에 시작한 스트림은 막지 못한다. 그래서 아직 시작하지 않은 턴은 시작하면 그 턴만 멈춘다 (#2304). 그 사이에
     * 사람이 낸 새 턴은 멈추지 않는다. 턴이 시작 전에 끝나면 의도는 그대로 지운다.
     */
    fn record_stop_for_background_turns(&mut self) {
        for session in self.sessions.background_mut() {
            let Some(turn) = session.conversation_runtime.active_turn_correlation() else {
                continue;
            };
            if session.active_stop_request.is_some() {
                continue;
            }
            let started = session.turn_stream_state.has_active_turn();
            session.active_stop_request = Some(ActiveStopRequest {
                correlation: StopRequestCorrelation::new(
                    take_generation(
                        &mut self.next_stop_request_generation,
                        "runtime stop request",
                    ),
                    Some(turn),
                ),
                pending_attempt: None,
                synchronize_after_turn_started: !started,
                invalidated: false,
                targeted: true,
            });
        }
    }

    pub(super) fn complete_stop_request(
        &mut self,
        correlation: StopRequestCorrelation,
        attempt: StopRequestAttempt,
        failed: bool,
    ) -> Option<StopRequestCompletionReduction> {
        let slot = self.sessions.find(|session| {
            session
                .active_stop_request
                .is_some_and(|active| active.correlation == correlation)
        })?;
        let reduction =
            self.sessions
                .get_mut(slot)
                .complete_stop_request(correlation, attempt, failed);
        self.sessions.settle(slot);
        reduction
    }

    pub(super) fn stop_request_settlement_pending(&self) -> bool {
        self.sessions
            .viewed()
            .active_stop_request
            .is_some_and(|active| active.pending_attempt.is_some())
    }

    /// steer 는 thread id 로 그 thread 의 session 을 찾는다 (plan 18 K3-3a). 원격 클라이언트는 보지 않는 thread 도
    /// steer 할 수 있다.
    pub(super) fn admit_turn_steer(
        &mut self,
        request: &ConversationTurnSteerRequest,
    ) -> TurnSteerAdmission {
        let Some(slot) = self
            .sessions
            .find(|session| session.streams_thread(&request.thread_id))
        else {
            return TurnSteerAdmission::RejectedUnavailable;
        };
        let admission = self
            .sessions
            .get_mut(slot)
            .admit_turn_steer(&mut self.next_turn_steer_generation, request);
        self.sessions.settle(slot);
        admission
    }

    pub(super) fn complete_turn_steer(
        &mut self,
        correlation: TurnSteerCorrelation,
        result: Result<ConversationTurnSteerReceipt, String>,
    ) -> Option<Result<ConversationTurnSteerReceipt, String>> {
        let slot = self.sessions.find(|session| {
            session
                .active_turn_steer
                .as_ref()
                .is_some_and(|active| active.correlation == correlation)
        })?;
        let active = self.sessions.get_mut(slot).active_turn_steer.take();
        self.sessions.settle(slot);
        // 보지 않는 thread 의 steer 결과는 정리만 하고 클라이언트에 알리지 않는다.
        let active = active.filter(|_| self.sessions.is_viewed(slot))?;
        Some(result.and_then(|receipt| {
            if receipt.turn_id == active.expected_turn_id {
                Ok(receipt)
            } else {
                Err("turn steer provider returned a different turn".to_string())
            }
        }))
    }

    /// 승인 결정은 승인 id 로 그 승인을 기다리는 session 을 찾는다 (plan 18 K3-3a).
    pub(super) fn admit_approval_decision(
        &mut self,
        request_identity: ConversationApprovalRequestIdentity,
        decision: ConversationApprovalDecision,
    ) -> ApprovalDecisionAdmission {
        let Some(slot) = self.sessions.find(|session| {
            session
                .turn_stream_state
                .matches_pending_approval(&request_identity)
        }) else {
            return ApprovalDecisionAdmission::RejectedUnavailable;
        };
        let admission = self.sessions.get_mut(slot).admit_approval_decision(
            &mut self.next_approval_decision_generation,
            request_identity,
            decision,
        );
        self.sessions.settle(slot);
        admission
    }

    pub(super) fn complete_approval_decision(
        &mut self,
        correlation: &ApprovalDecisionCorrelation,
        succeeded: bool,
    ) -> bool {
        let Some(slot) = self.sessions.find(|session| {
            session.conversation_runtime.active_approval_decision() == Some(correlation)
        }) else {
            return false;
        };
        let completed = self
            .sessions
            .get_mut(slot)
            .conversation_runtime
            .complete_approval_decision(correlation, succeeded);
        self.sessions.settle(slot);
        // 보지 않는 thread 의 승인 결과는 상태에만 반영하고 클라이언트에 알리지 않는다.
        completed && self.sessions.is_viewed(slot)
    }

    pub(super) fn admit_post_turn_evaluation(
        &mut self,
        request: &mut PostTurnRequest,
    ) -> Option<PostTurnEvaluationCorrelation> {
        let slot = self.sessions.find(|session| {
            session.turn_stream_state.can_start_post_turn_evaluation(
                &request.context.thread_id,
                &request.completed_turn_id,
            )
        })?;
        let continues_auto_follow = self.continues_auto_follow(slot);
        let correlation = self.sessions.get_mut(slot).admit_post_turn_evaluation(
            &mut self.next_post_turn_evaluation_generation,
            request,
            continues_auto_follow,
        );
        self.sessions.settle(slot);
        correlation
    }

    pub(super) fn complete_post_turn_evaluation(
        &mut self,
        correlation: &PostTurnEvaluationCorrelation,
        execution: &PostTurnExecution,
    ) -> bool {
        let Some(slot) = self
            .sessions
            .find(|session| session.evaluates_post_turn(correlation))
        else {
            return false;
        };
        // 대화를 여는 중에는 보는 session 의 평가 결과를 버린다. 뒤의 session 은 대화 로드와 관계없다.
        if self.sessions.is_viewed(slot) && self.in_flight_conversation_load.is_some() {
            return false;
        }
        let accepted = self
            .sessions
            .get_mut(slot)
            .accept_post_turn_evaluation(correlation, execution);
        self.sessions.settle(slot);
        accepted
    }

    pub(super) fn resolve_post_turn_route(
        &mut self,
        correlation: &PostTurnEvaluationCorrelation,
        resolution: PostTurnRouteResolution,
    ) -> Option<(Box<PostTurnExecution>, PostTurnRouteResolution)> {
        let slot = self
            .sessions
            .find(|session| session.awaits_post_turn_route(correlation))?;
        let resolved = self
            .sessions
            .get_mut(slot)
            .conversation_runtime
            .resolve_post_turn_route(correlation, resolution);
        self.sessions.settle(slot);
        resolved
    }

    // 자동 후속 정책은 모든 session 에 같이 적용한다 (plan 18 K2-3). 뒤에서 도는 자동 후속도 멈춰야 한다.
    pub(super) fn set_auto_follow_max_turns(&mut self, value: usize) {
        self.sessions.for_each(|session| {
            session.settle_post_turn_continuation_for_policy_change();
            session
                .conversation_runtime
                .set_auto_follow_max_turns(value);
        });
        let auto_follow = &self.runtime_snapshot().auto_follow;
        self.record_kernel_event(KernelEvent::AutoFollowConfigured {
            max_auto_turns: auto_follow.max_auto_turns,
            continuation_paused: auto_follow.continuation_paused,
        });
    }

    pub(super) fn pause_post_turn_continuation(&mut self) {
        self.sessions.for_each(|session| {
            session.settle_post_turn_continuation_for_policy_change();
            session.conversation_runtime.pause_post_turn_continuation();
        });
        self.record_kernel_event(KernelEvent::AutoFollowConfigured {
            max_auto_turns: self.runtime_snapshot().auto_follow.max_auto_turns,
            continuation_paused: true,
        });
    }

    pub(super) fn set_parallel_post_turn_rearm(&mut self, rearmed: bool) {
        self.sessions
            .for_each(|session| session.set_parallel_post_turn_rearm(rearmed));
    }

    #[cfg(test)]
    pub(super) fn active_post_turn_evaluation_correlation(
        &self,
    ) -> Option<&PostTurnEvaluationCorrelation> {
        self.sessions
            .viewed()
            .active_post_turn_evaluation_correlation()
    }

    #[cfg(test)]
    pub(super) fn begin_test_turn_submission(&mut self) -> TurnSubmissionCorrelation {
        assert!(
            self.sessions
                .viewed()
                .conversation_runtime
                .active_turn_correlation()
                .is_none(),
            "test turn submission must not supersede an active generation"
        );
        let request = TurnSubmissionRequest {
            turn_overrides: None,
            transcript_text: String::new(),
            workspace_directory: "/workspace".to_string(),
            thread_id: None,
            image_paths: Vec::new(),
            prompt: "test prompt".to_string(),
            prompt_origin: super::CorePromptOrigin::Manual,
            auto_follow_source: None,
            planning_handoff: None,
            turn_options: crate::domain::conversation::ConversationTurnOptions::default(),
            slot_lease_handoff: None,
        };
        let TurnSubmissionAdmission::Accepted { correlation } =
            self.admit_turn_submission(&request)
        else {
            panic!("test turn submission should be admitted");
        };
        correlation
    }

    #[cfg(test)]
    pub(super) fn active_turn_submission_for_test(&self) -> Option<TurnSubmissionCorrelation> {
        self.sessions
            .viewed()
            .conversation_runtime
            .active_turn_correlation()
    }

    #[cfg(test)]
    pub(super) fn active_turn_steer_for_test(&self) -> Option<TurnSteerCorrelation> {
        self.sessions
            .viewed()
            .active_turn_steer
            .as_ref()
            .map(|active| active.correlation)
    }

    #[cfg(test)]
    pub(super) fn active_approval_decision_for_test(&self) -> Option<&ApprovalDecisionCorrelation> {
        self.sessions
            .viewed()
            .conversation_runtime
            .active_approval_decision()
    }

    #[cfg(test)]
    pub(super) fn approval_decision_is_submitted_for_test(&self) -> bool {
        self.sessions
            .viewed()
            .conversation_runtime
            .snapshot()
            .approval
            .as_ref()
            .is_some_and(|approval| approval.phase == super::ApprovalAuthorityPhase::Submitted)
    }

    #[cfg(test)]
    pub(super) fn exhaust_stop_generation_for_test(&mut self) {
        self.next_stop_request_generation = u64::MAX;
    }

    #[cfg(test)]
    pub(super) fn exhaust_approval_generation_for_test(&mut self) {
        self.next_approval_decision_generation = u64::MAX;
    }

    #[cfg(test)]
    pub(super) fn exhaust_post_turn_generation_for_test(&mut self) {
        self.next_post_turn_evaluation_generation = u64::MAX;
    }
}

impl Default for ConversationTurnFeatureReducer {
    fn default() -> Self {
        Self::new()
    }
}

fn take_generation(next_generation: &mut u64, operation: &str) -> u64 {
    let generation = *next_generation;
    *next_generation = generation
        .checked_add(1)
        .unwrap_or_else(|| panic!("{operation} generation exhausted"));
    generation
}

/// thread 요약에서 기다리는 승인을 꺼낸다 (plan 19 Q3-5). 요청의 내용은 담지 않는다.
pub(super) fn pending_approvals(
    activity: &[ThreadActivitySummary],
) -> Vec<crate::domain::kernel_event::PendingApproval> {
    use crate::domain::conversation::ConversationApprovalRequestKind as Kind;
    use crate::domain::kernel_event::{ApprovalRequestKind, PendingApproval};
    activity
        .iter()
        .filter_map(|thread| {
            let request = thread.approval.as_ref()?;
            Some(PendingApproval::new(
                &thread.thread_id,
                thread.active_turn_id.as_deref(),
                &request.approval_id,
                match request.kind {
                    Kind::CommandExecution => ApprovalRequestKind::CommandExecution,
                    Kind::FileChange => ApprovalRequestKind::FileChange,
                    Kind::Permissions => ApprovalRequestKind::Permissions,
                },
                &request.summary,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::planning::{
        PlanningWorkerPanelState, PostTurnAutoFollowSkipReason, PostTurnContext,
        PostTurnContinuationAction, PostTurnOutcome, PostTurnProvenance, RuntimeProjection,
        TaskHandoff,
    };

    fn turn_request() -> TurnSubmissionRequest {
        TurnSubmissionRequest {
            turn_overrides: None,
            transcript_text: String::new(),
            workspace_directory: "/workspace".to_string(),
            thread_id: None,
            image_paths: Vec::new(),
            prompt: "test prompt".to_string(),
            prompt_origin: super::super::CorePromptOrigin::Manual,
            auto_follow_source: None,
            planning_handoff: None,
            turn_options: crate::domain::conversation::ConversationTurnOptions::default(),
            slot_lease_handoff: None,
        }
    }

    fn queued_auto_follow_authority(reducer: &mut ConversationTurnFeatureReducer) {
        let correlation =
            PostTurnEvaluationCorrelation::new(1, "thread-1", "turn-1", "/workspace", "/workspace");
        let execution = Box::new(PostTurnExecution {
            thread_id: "thread-1".to_string(),
            completed_turn_id: "turn-1".to_string(),
            runtime_projection_workspace_directory: "/workspace".to_string(),
            evaluation: PostTurnOutcome {
                provenance: PostTurnProvenance::new("turn-1".to_string()),
                runtime_projection: RuntimeProjection::invalid("planning blocked"),
                planning_repair_state: None,
                runtime_notices: Vec::new(),
                action: PostTurnContinuationAction::SkipAutoFollow {
                    reason: PostTurnAutoFollowSkipReason::PlanningBlocked,
                },
                operator_alerts: Vec::new(),
            },
            planning_worker_panel_state: PlanningWorkerPanelState::default(),
        });
        reducer
            .sessions
            .viewed_mut()
            .conversation_runtime
            .set_auto_follow_max_turns(1);
        reducer
            .sessions
            .viewed_mut()
            .conversation_runtime
            .begin_post_turn_evaluation(ActivePostTurnEvaluation::for_test(correlation.clone()));
        assert!(
            reducer
                .sessions
                .viewed_mut()
                .conversation_runtime
                .await_post_turn_route(correlation.clone(), execution)
        );
        assert!(
            reducer
                .sessions
                .viewed_mut()
                .conversation_runtime
                .resolve_post_turn_route(&correlation, PostTurnRouteResolution::AutoSubmit)
                .is_some()
        );
    }

    fn started_load(
        reducer: &mut ConversationTurnFeatureReducer,
        thread_id: &str,
    ) -> ConversationLoadCorrelation {
        let ConversationLoadAdmission::Started { correlation, .. } =
            reducer.admit_conversation_load(thread_id.to_string(), "/workspace".to_string(), false)
        else {
            panic!("conversation load should start");
        };
        correlation
    }

    #[test]
    fn conversation_load_completion_requires_the_latest_exact_generation_once() {
        let mut reducer = ConversationTurnFeatureReducer::new();
        let first = started_load(&mut reducer, "thread-a");
        let second = started_load(&mut reducer, "thread-b");
        let current = started_load(&mut reducer, "thread-a");

        assert!(reducer.complete_conversation_load(&first, None).is_none());
        assert!(reducer.complete_conversation_load(&second, None).is_none());
        assert!(reducer.complete_conversation_load(&current, None).is_some());
        assert!(reducer.complete_conversation_load(&current, None).is_none());
    }

    #[test]
    fn deferred_load_and_invalidation_share_the_same_authority_slice() {
        let mut reducer = ConversationTurnFeatureReducer::new();
        assert!(matches!(
            reducer.admit_conversation_load(
                "thread-a".to_string(),
                "/workspace-a".to_string(),
                true,
            ),
            ConversationLoadAdmission::Deferred { .. }
        ));
        assert_eq!(
            reducer.take_deferred_conversation_load(),
            Some(("thread-a".to_string(), "/workspace-a".to_string()))
        );

        let correlation = started_load(&mut reducer, "thread-a");
        reducer.reduce_conversation_invalidation();
        assert!(
            reducer
                .complete_conversation_load(&correlation, None)
                .is_none()
        );
        assert!(reducer.take_deferred_conversation_load().is_none());
    }

    #[test]
    fn turn_and_stop_admissions_cannot_bypass_each_other() {
        let mut reducer = ConversationTurnFeatureReducer::new();
        let TurnSubmissionAdmission::Accepted { correlation: turn } =
            reducer.admit_turn_submission(&turn_request())
        else {
            panic!("first turn should start");
        };
        assert!(matches!(
            reducer.admit_turn_submission(&turn_request()),
            TurnSubmissionAdmission::RejectedActive {
                active_correlation
            } if active_correlation == turn
        ));

        let StopRequestAdmission::Accepted { correlation: stop } = reducer.admit_stop_request()
        else {
            panic!("first stop should start");
        };
        assert_eq!(stop.turn_submission, Some(turn));
        assert!(matches!(
            reducer.admit_stop_request(),
            StopRequestAdmission::RejectedActive {
                active_correlation
            } if active_correlation == stop
        ));
        assert!(matches!(
            reducer.admit_turn_submission(&turn_request()),
            TurnSubmissionAdmission::RejectedActive {
                active_correlation
            } if active_correlation == turn
        ));

        let mut idle = ConversationTurnFeatureReducer::new();
        let StopRequestAdmission::Accepted {
            correlation: idle_stop,
        } = idle.admit_stop_request()
        else {
            panic!("idle stop should start");
        };
        assert!(matches!(
            idle.admit_turn_submission(&turn_request()),
            TurnSubmissionAdmission::RejectedStopPending {
                stop_correlation
            } if stop_correlation == idle_stop
        ));

        let settlement = reducer
            .complete_stop_request(stop, StopRequestAttempt::Initial, true)
            .expect("exact stop completion should settle");
        assert!(settlement.publish_completion);
        assert!(settlement.settlement_finished);
        // plan 18 K2-3: leaving the conversation keeps the running turn in the background, and only
        // one conversation turn runs across all threads.
        reducer.reduce_conversation_invalidation();
        assert_eq!(reducer.background_session_count(), 1);
        assert!(matches!(
            reducer.admit_turn_submission(&turn_request()),
            TurnSubmissionAdmission::RejectedActive {
                active_correlation
            } if active_correlation == turn
        ));
    }

    #[test]
    fn a_queued_prompt_waits_while_another_thread_holds_its_planning_task() {
        // plan 18 Q5-3: two threads must not run the same planning task.
        let mut reducer = ConversationTurnFeatureReducer::new();
        reducer.set_turn_concurrency(super::super::TurnConcurrencyPolicy::new(2));
        let mut request = turn_request();
        request.prompt_origin = super::super::CorePromptOrigin::ManualIntake;
        request.planning_handoff = Some(crate::domain::planning::TaskHandoff {
            task_id: "task-2".to_string(),
            task_title: "Task 2".to_string(),
            direction_id: "direction-1".to_string(),
            combined_priority: 0,
            updated_at: String::new(),
            status_label: String::new(),
        });
        accepted_turn(reducer.admit_thread_turn_submission("thread-a", &request, None));

        assert!(!reducer.queued_thread_prompt_has_room("thread-beta", "task-2"));
        assert!(reducer.queued_thread_prompt_has_room("thread-beta", "task-3"));
        assert!(!reducer.queued_thread_prompt_has_room("thread-a", "task-3"));
    }

    #[test]
    fn a_turn_without_room_names_the_first_turn_of_the_other_sessions() {
        // plan 18 Q5-2: the other sessions keep the order that they had when sessions were swapped.
        let mut reducer = ConversationTurnFeatureReducer::new();
        reducer.set_turn_concurrency(super::super::TurnConcurrencyPolicy::new(2));
        let accepted = |admission| match admission {
            TurnSubmissionAdmission::Accepted { correlation } => correlation,
            other => panic!("the turn must be accepted: {other:?}"),
        };
        let viewed = accepted(reducer.admit_turn_submission(&turn_request()));
        let background =
            accepted(reducer.admit_thread_turn_submission("thread-b", &turn_request(), None));
        assert_ne!(viewed, background);

        // The session of `thread-c` is the second background session. The other sessions are the
        // first background session and then the viewed session.
        assert_eq!(
            reducer.admit_thread_turn_submission("thread-c", &turn_request(), None),
            TurnSubmissionAdmission::RejectedActive {
                active_correlation: background
            }
        );
        assert_eq!(
            reducer.background_session_count(),
            1,
            "the refused session has no work and is removed"
        );
    }

    fn accepted_turn(admission: TurnSubmissionAdmission) -> TurnSubmissionCorrelation {
        match admission {
            TurnSubmissionAdmission::Accepted { correlation } => correlation,
            other => panic!("the turn must be accepted: {other:?}"),
        }
    }

    /// 값 2 에서 보는 thread-a 의 턴과 뒤의 thread-b 의 턴을 함께 돌린다. thread-b 의 턴만 시작했다.
    fn two_running_threads() -> (
        ConversationTurnFeatureReducer,
        TurnSubmissionCorrelation,
        TurnSubmissionCorrelation,
    ) {
        let mut reducer = ConversationTurnFeatureReducer::new();
        reducer.set_turn_concurrency(super::super::TurnConcurrencyPolicy::new(2));
        let first = accepted_turn(reducer.admit_turn_submission(&turn_request()));
        reducer
            .apply_correlated_turn_stream_event(
                first,
                TurnStreamEvent::ThreadPrepared {
                    thread_id: "thread-a".to_string(),
                    title: String::new(),
                    cwd: "/workspace".to_string(),
                    runtime_envelope: Box::default(),
                },
            )
            .expect("the first turn owns thread-a");
        let second =
            accepted_turn(reducer.admit_thread_turn_submission("thread-b", &turn_request(), None));
        reducer
            .apply_correlated_turn_stream_event(
                second,
                TurnStreamEvent::TurnStarted {
                    turn_id: "turn-b".to_string(),
                    runtime_request: Box::default(),
                },
            )
            .expect("the second turn starts in the background");
        (reducer, first, second)
    }

    #[test]
    fn a_second_turn_keeps_the_approval_review_turn_of_the_first_thread() {
        // #2796: each thread keeps the turn whose approval review persistence failure it reports.
        let (mut reducer, first, second) = two_running_threads();
        assert_eq!(reducer.sessions.viewed().approval_review_turn, Some(first));
        let review = crate::domain::conversation::ConversationApprovalReview {
            target_item_id: "tool-1".to_string(),
            status: crate::domain::conversation::ConversationApprovalReviewStatus::Unknown(
                "waiting".to_string(),
            ),
            risk_level: None,
            rationale: None,
        };
        let failure = |turn, thread_id: &str| {
            ApprovalReviewPersistenceCorrelation::new(
                1,
                turn,
                "/workspace",
                thread_id,
                review.clone(),
            )
        };

        let snapshot = reducer
            .apply_approval_review_persistence_failure(
                &failure(first, "thread-a"),
                "failed".to_string(),
            )
            .expect("the failure of the first turn reaches the viewed thread-a");
        assert!(matches!(
            snapshot.update,
            TurnStreamUpdate::RuntimeNotice { ref notice } if notice == "failed"
        ));
        let thread_b = reducer
            .sessions
            .find(|session| session.streams_thread("thread-b"))
            .expect("thread-b is in the background");
        assert_eq!(
            reducer.sessions.get_mut(thread_b).approval_review_turn,
            Some(second)
        );
        let probe_revision = |reducer: &mut ConversationTurnFeatureReducer| {
            reducer
                .sessions
                .get_mut(thread_b)
                .turn_stream_state
                .apply_runtime_notice("probe".to_string())
                .revision
        };
        let before = probe_revision(&mut reducer);
        assert!(
            reducer
                .apply_approval_review_persistence_failure(
                    &failure(second, "thread-b"),
                    "failed".to_string(),
                )
                .is_none(),
            "the background thread-b gets no screen projection"
        );
        assert_eq!(
            probe_revision(&mut reducer),
            before + 2,
            "the failure still reaches the session of thread-b"
        );
        assert!(
            reducer
                .apply_approval_review_persistence_failure(
                    &failure(first, "thread-b"),
                    "failed".to_string(),
                )
                .is_none(),
            "the turn and the thread must belong to the same session"
        );
    }

    #[test]
    fn a_stop_records_the_turn_of_a_thread_that_is_not_viewed() {
        // #2796: the stop reaches every app-server turn, so the background turn is a target too.
        let (mut reducer, first, second) = two_running_threads();
        let StopRequestAdmission::Accepted { correlation: stop } = reducer.admit_stop_request()
        else {
            panic!("the stop should start");
        };
        assert_eq!(stop.turn_submission, Some(first));
        let thread_b = reducer
            .sessions
            .find(|session| session.streams_thread("thread-b"))
            .expect("thread-b is in the background");
        let recorded = reducer
            .sessions
            .get_mut(thread_b)
            .active_stop_request
            .expect("the stop names the background turn");
        assert_eq!(recorded.correlation.turn_submission, Some(second));
        assert!(recorded.targeted);
        assert!(
            !recorded.synchronize_after_turn_started,
            "a started turn was reached by the stop itself"
        );

        // A viewed thread-b can be stopped again: the record has no attempt of its own.
        reducer
            .complete_stop_request(stop, StopRequestAttempt::Initial, false)
            .expect("the stop completes");
        let load = started_load(&mut reducer, "thread-b");
        reducer
            .complete_conversation_load(
                &load,
                Some(LoadedConversationStreamIdentity {
                    thread_id: "thread-b".to_string(),
                    title: String::new(),
                    workspace_directory: "/workspace".to_string(),
                    item_lifecycle: ConversationItemLifecycleProjection::default(),
                }),
            )
            .expect("thread-b opens");
        let StopRequestAdmission::Accepted { correlation: again } = reducer.admit_stop_request()
        else {
            panic!("the viewed thread-b should accept a new stop");
        };
        assert_eq!(again.turn_submission, Some(second));
    }

    #[test]
    fn manual_submission_cannot_replace_another_viewed_thread() {
        let mut reducer = ConversationTurnFeatureReducer::new();
        reducer
            .sessions
            .viewed_mut()
            .turn_stream_state
            .seed_loaded_thread_projection(
                "viewed",
                "",
                "/workspace",
                ConversationItemLifecycleProjection::default(),
            );
        let mut request = turn_request();
        request.thread_id = Some("previous".into());
        assert_eq!(
            reducer.admit_turn_submission(&request),
            TurnSubmissionAdmission::RejectedUnavailable
        );
        assert!(reducer.runtime_snapshot().active_turn.is_none());
        request.thread_id = Some("viewed".into());
        assert!(matches!(
            reducer.admit_turn_submission(&request),
            TurnSubmissionAdmission::Accepted { .. }
        ));
    }

    fn busy_session(thread_id: &str) -> ThreadSession {
        let mut session = ThreadSession::new();
        session.turn_stream_state.seed_loaded_thread_projection(
            thread_id,
            "",
            "/workspace",
            ConversationItemLifecycleProjection::default(),
        );
        session.active_stop_request = Some(ActiveStopRequest {
            correlation: StopRequestCorrelation::new(1, None),
            pending_attempt: None,
            synchronize_after_turn_started: false,
            invalidated: false,
            targeted: true,
        });
        session
    }

    fn background_threads(sessions: &ThreadSessions) -> Vec<Option<&str>> {
        sessions
            .background()
            .map(|(_, session)| session.turn_stream_state.thread_id())
            .collect()
    }

    #[test]
    fn a_session_keeps_its_key_while_the_view_moves_away_and_back() {
        // plan 18 Q5-2c: the owner of a thread is found by its key, not by the viewed slot.
        let mut sessions = ThreadSessions::new();
        *sessions.viewed_mut() = busy_session("thread-a");
        sessions.send_busy_viewed_to_background();

        let owner = sessions
            .find(|session| session.streams_thread("thread-a"))
            .expect("the background session still owns thread-a");
        assert!(!sessions.is_viewed(owner));
        assert_eq!(sessions.viewed().turn_stream_state.thread_id(), None);

        sessions.view_background(owner);
        assert!(sessions.is_viewed(owner));
        assert_eq!(sessions.background_count(), 0);
        assert_eq!(
            sessions.find(|session| session.streams_thread("thread-a")),
            Some(owner)
        );
    }

    #[test]
    fn the_background_order_is_the_order_in_which_sessions_left_the_view() {
        // plan 18 Q5-2c: the order is the same as the background list before the map.
        let mut sessions = ThreadSessions::new();
        *sessions.viewed_mut() = busy_session("thread-a");
        sessions.send_busy_viewed_to_background();
        sessions.push_background(busy_session("thread-b"));
        *sessions.viewed_mut() = busy_session("thread-c");
        sessions.send_busy_viewed_to_background();
        assert_eq!(
            background_threads(&sessions),
            [Some("thread-a"), Some("thread-b"), Some("thread-c")]
        );

        let thread_a = sessions
            .find(|session| session.streams_thread("thread-a"))
            .expect("thread-a is in the background");
        sessions.view_background(thread_a);
        sessions.send_busy_viewed_to_background();
        assert_eq!(
            background_threads(&sessions),
            [Some("thread-b"), Some("thread-c"), Some("thread-a")]
        );
    }

    #[test]
    fn settling_removes_an_idle_background_session_but_never_the_viewed_session() {
        let mut sessions = ThreadSessions::new();
        sessions.settle(sessions.viewed);
        assert_eq!(sessions.viewed().turn_stream_state.thread_id(), None);

        sessions.push_background(busy_session("thread-b"));
        let thread_b = sessions
            .find(|session| session.streams_thread("thread-b"))
            .expect("thread-b is in the background");
        sessions.settle(thread_b);
        assert_eq!(sessions.background_count(), 1, "a busy session stays");

        sessions.get_mut(thread_b).active_stop_request = None;
        sessions.settle(thread_b);
        assert_eq!(sessions.background_count(), 0);
    }

    #[test]
    fn stop_pending_rejection_settles_a_queued_auto_follow_submission() {
        let mut reducer = ConversationTurnFeatureReducer::new();
        queued_auto_follow_authority(&mut reducer);
        assert!(matches!(
            reducer.runtime_snapshot().auto_follow.phase,
            super::super::AutoFollowPhase::Queued { .. }
        ));
        let StopRequestAdmission::Accepted { correlation: stop } = reducer.admit_stop_request()
        else {
            panic!("the stop request should own the idle runtime");
        };
        let mut auto_turn = turn_request();
        auto_turn.prompt_origin = super::super::CorePromptOrigin::AutoFollow;

        assert!(matches!(
            reducer.admit_turn_submission(&auto_turn),
            TurnSubmissionAdmission::RejectedStopPending {
                stop_correlation
            } if stop_correlation == stop
        ));
        assert!(matches!(
            reducer.runtime_snapshot().auto_follow.phase,
            super::super::AutoFollowPhase::Idle
        ));
        assert!(reducer.runtime_snapshot().can_accept_manual_prompt());
    }

    #[test]
    fn malformed_exact_auto_follow_target_cancels_only_the_owned_queue_lease() {
        let mut reducer = ConversationTurnFeatureReducer::new();
        queued_auto_follow_authority(&mut reducer);
        let source =
            PostTurnEvaluationCorrelation::new(1, "thread-1", "turn-1", "/workspace", "/workspace");
        let mut malformed = turn_request();
        malformed.prompt_origin = super::super::CorePromptOrigin::AutoFollow;
        malformed.thread_id = Some("thread-1".to_string());
        malformed.workspace_directory = "/wrong-workspace".to_string();
        malformed.auto_follow_source = Some(source);

        assert_eq!(
            reducer.admit_turn_submission(&malformed),
            TurnSubmissionAdmission::RejectedUnavailable
        );
        assert!(matches!(
            reducer.runtime_snapshot().auto_follow.phase,
            super::super::AutoFollowPhase::Idle
        ));
        assert!(
            reducer.runtime_snapshot().can_accept_manual_prompt(),
            "a malformed request that owns the current lease must not leave manual input locked"
        );
    }

    #[test]
    fn duplicate_turn_start_is_ignored_and_conflicting_start_closes_the_generation() {
        let mut reducer = ConversationTurnFeatureReducer::new();
        let TurnSubmissionAdmission::Accepted { correlation } =
            reducer.admit_turn_submission(&turn_request())
        else {
            panic!("manual turn should be admitted");
        };
        reducer
            .apply_correlated_turn_stream_event(
                correlation,
                TurnStreamEvent::ThreadPrepared {
                    thread_id: "thread-1".to_string(),
                    title: "Core stream".to_string(),
                    cwd: "/workspace".to_string(),
                    runtime_envelope: Box::default(),
                },
            )
            .expect("thread preparation should be correlated");
        reducer
            .apply_correlated_turn_stream_event(
                correlation,
                TurnStreamEvent::TurnStarted {
                    turn_id: "turn-1".to_string(),
                    runtime_request: Box::default(),
                },
            )
            .expect("first turn start should be accepted");
        let running = reducer.runtime_snapshot();

        let duplicate = reducer
            .apply_correlated_turn_stream_event(
                correlation,
                TurnStreamEvent::TurnStarted {
                    turn_id: "turn-1".to_string(),
                    runtime_request: Box::default(),
                },
            )
            .expect("duplicate start should be reported as ignored");
        assert!(matches!(
            duplicate.snapshots.as_slice(),
            [TurnStreamSnapshot {
                update: TurnStreamUpdate::TurnStartedIgnored {
                    rejection: TurnStreamStartRejection::Duplicate,
                    ..
                },
                ..
            }]
        ));
        assert_eq!(reducer.runtime_snapshot(), running);

        let conflicting = reducer
            .apply_correlated_turn_stream_event(
                correlation,
                TurnStreamEvent::TurnStarted {
                    turn_id: "turn-forged".to_string(),
                    runtime_request: Box::default(),
                },
            )
            .expect("conflicting start should fail the active generation closed");
        assert!(matches!(
            conflicting.snapshots.as_slice(),
            [
                TurnStreamSnapshot {
                    update: TurnStreamUpdate::TurnStartedIgnored {
                        rejection: TurnStreamStartRejection::TurnMismatch { .. },
                        ..
                    },
                    ..
                },
                TurnStreamSnapshot {
                    update: TurnStreamUpdate::Failed { .. },
                    ..
                },
            ]
        ));
        assert!(reducer.runtime_snapshot().active_turn.is_none());
    }

    #[test]
    fn rejected_parallel_intake_cannot_replace_the_completed_turn_handoff() {
        fn handoff(task_id: &str) -> TaskHandoff {
            TaskHandoff {
                task_id: task_id.to_string(),
                task_title: format!("Task {task_id}"),
                direction_id: "direction-1".to_string(),
                combined_priority: 10,
                updated_at: "2026-07-27T00:00:00Z".to_string(),
                status_label: "Ready".to_string(),
            }
        }

        let mut reducer = ConversationTurnFeatureReducer::new();
        let task_a = handoff("task-a");
        let task_b = handoff("task-b");
        let mut turn_a = turn_request();
        turn_a.prompt_origin = super::super::CorePromptOrigin::ManualIntake;
        turn_a.planning_handoff = Some(task_a.clone());
        let TurnSubmissionAdmission::Accepted {
            correlation: turn_a_correlation,
        } = reducer.admit_turn_submission(&turn_a)
        else {
            panic!("manual intake A should be admitted");
        };

        let mut parallel_intake_b = turn_request();
        parallel_intake_b.prompt_origin = super::super::CorePromptOrigin::ManualIntake;
        parallel_intake_b.planning_handoff = Some(task_b.clone());
        assert!(matches!(
            reducer.admit_turn_submission(&parallel_intake_b),
            TurnSubmissionAdmission::RejectedActive { .. }
        ));
        assert_eq!(
            reducer.runtime_snapshot().planning_handoff,
            Some(task_a.clone())
        );

        reducer
            .apply_correlated_turn_stream_event(
                turn_a_correlation,
                TurnStreamEvent::ThreadPrepared {
                    thread_id: "thread-1".to_string(),
                    title: "Core stream".to_string(),
                    cwd: "/workspace".to_string(),
                    runtime_envelope: Box::default(),
                },
            )
            .expect("thread preparation should be correlated");
        reducer
            .apply_correlated_turn_stream_event(
                turn_a_correlation,
                TurnStreamEvent::TurnStarted {
                    turn_id: "turn-a".to_string(),
                    runtime_request: Box::default(),
                },
            )
            .expect("turn A should start");
        reducer
            .apply_correlated_turn_stream_event(
                turn_a_correlation,
                TurnStreamEvent::TurnTerminal {
                    receipt:
                        crate::domain::turn_terminal::ConversationTurnTerminalReceipt::completed(
                            "thread-1",
                            "turn-a",
                            Vec::new(),
                        )
                        .with_application_delivery(
                            crate::domain::turn_terminal::ConversationTurnApplicationDelivery::Confirmed,
                        ),
                    execution_snapshot_capture: None,
                },
            )
            .expect("turn A terminal should settle");

        let mut post_turn = PostTurnRequest {
            context: PostTurnContext {
                thread_id: "thread-1".to_string(),
                planning_workspace_directory: "/workspace".to_string(),
                latest_user_message: None,
                latest_main_reply: None,
                previous_handoff_task: Some(task_b),
                current_runtime_projection: RuntimeProjection::invalid("refresh required"),
                parallel_mode_enabled: true,
                parallel_automation_epoch_id: Some(1),
                planning_settlement_paused: false,
                continuation_paused: false,
                can_queue_next: false,
                stop_keyword: ":stop".to_string(),
                stop_keyword_matched: false,
                no_file_changes_stop_matched: false,
                mode_label: "test".to_string(),
            },
            workspace_directory: "/workspace".to_string(),
            completed_turn_id: "turn-a".to_string(),
            changed_planning_file_paths: Vec::new(),
            execution_snapshot_capture: None,
            planning_worker_panel_state: PlanningWorkerPanelState::default(),
            continuation_permit: PostTurnContinuationGate::default().capture(),
        };

        assert!(reducer.admit_post_turn_evaluation(&mut post_turn).is_some());
        assert_eq!(post_turn.context.previous_handoff_task, Some(task_a));
    }
}
