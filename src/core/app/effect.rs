use super::{
    ApprovalDecisionCorrelation, ApprovalReviewPersistenceCorrelation, ConversationLoadCorrelation,
    ConversationPreferencePersistenceCorrelation, DirectionsMaintenanceLoadCorrelation,
    GithubReviewPollCorrelation, GithubReviewPollingSetupCorrelation,
    GithubReviewPollingSetupRequest, ParallelPeekLoadCorrelation, PlanningEditorMutationRequest,
    PlanningRuntimeRefreshCorrelation, PlanningWorkspaceOperationCorrelation,
    PostTurnEvaluationCorrelation, QueueAuthorityLoadCorrelation, QueueMutationCorrelation,
    ReviewCenterLoadCorrelation, SessionCatalogLoadCorrelation, SessionRenameCorrelation,
    StartupCheckCorrelation, StopRequestAttempt, StopRequestCorrelation, TurnSteerCorrelation,
    TurnSubmissionCorrelation, TurnSubmissionRequest,
};
use crate::domain::conversation::ConversationTurnSteerRequest;
use crate::domain::github_review::GithubPullRequestPollState;
use crate::domain::planning::{ManualPromptRequest, PostTurnRequest};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreEffect {
    RunStartupChecks {
        correlation: StartupCheckCorrelation,
    },
    LoadSessionCatalog {
        correlation: SessionCatalogLoadCorrelation,
    },
    RenameSession {
        correlation: SessionRenameCorrelation,
    },
    LoadConversation {
        correlation: ConversationLoadCorrelation,
        fallback_workspace_directory: String,
    },
    LoadParallelPeekConversation {
        correlation: ParallelPeekLoadCorrelation,
    },
    LoadReviewCenter {
        correlation: ReviewCenterLoadCorrelation,
    },
    LoadQueueAuthority {
        correlation: QueueAuthorityLoadCorrelation,
    },
    LoadDirectionsMaintenance {
        correlation: DirectionsMaintenanceLoadCorrelation,
    },
    LoadPlanningRuntime {
        correlation: PlanningRuntimeRefreshCorrelation,
    },
    ResetPlanningWorkspace {
        correlation: PlanningWorkspaceOperationCorrelation,
    },
    StageSimplePlanningDraft {
        correlation: PlanningWorkspaceOperationCorrelation,
    },
    StagePlanningEditor {
        correlation: PlanningWorkspaceOperationCorrelation,
    },
    MutatePlanningEditor {
        correlation: PlanningWorkspaceOperationCorrelation,
        request: Box<PlanningEditorMutationRequest>,
    },
    LoadSimplePlanningEditor {
        correlation: PlanningWorkspaceOperationCorrelation,
    },
    PromoteSimplePlanningDraft {
        correlation: PlanningWorkspaceOperationCorrelation,
    },
    ExecuteQueueMutation {
        correlation: QueueMutationCorrelation,
    },
    PrepareManualPrompt(Box<ManualPromptRequest>),
    CancelManualPromptPreparation {
        correlation: crate::domain::planning::ManualPromptCorrelation,
    },
    SubmitTurn {
        correlation: TurnSubmissionCorrelation,
        request: Box<TurnSubmissionRequest>,
    },
    RequestStopAllSessions {
        correlation: StopRequestCorrelation,
        attempt: StopRequestAttempt,
    },
    // 전체 정지 뒤에 시작한 턴 하나만 멈춘다 (#2304). 완료는 `AfterTurnStarted` 정지 시도의 완료이다.
    InterruptTurn {
        correlation: StopRequestCorrelation,
        thread_id: String,
        turn_id: String,
    },
    InvalidateStopRequest {
        correlation: StopRequestCorrelation,
    },
    SteerTurn {
        correlation: TurnSteerCorrelation,
        request: ConversationTurnSteerRequest,
    },
    SubmitApprovalDecision {
        correlation: ApprovalDecisionCorrelation,
    },
    PersistApprovalReview {
        correlation: ApprovalReviewPersistenceCorrelation,
    },
    PersistConversationPreferences {
        correlation: ConversationPreferencePersistenceCorrelation,
    },
    SetupGithubReviewPolling {
        correlation: GithubReviewPollingSetupCorrelation,
        request: GithubReviewPollingSetupRequest,
    },
    PollGithubReview {
        setup_correlation: GithubReviewPollingSetupCorrelation,
        correlation: GithubReviewPollCorrelation,
        previous_state: Option<GithubPullRequestPollState>,
    },
    EvaluatePostTurn {
        correlation: PostTurnEvaluationCorrelation,
        request: Box<PostTurnRequest>,
    },
}

impl CoreEffect {
    /*
     * 그 판단의 기록이 저장된 뒤에만 나가는 효과이다 (#3934). 모델이 같은 일을 두 번 받으면 되돌릴 수 없으므로, 강제
     * 종료 뒤의 재전송과 되돌린 프롬프트를 기록으로 가려야 한다. 준비의 취소는 준비보다 먼저 나가면 안 되어 함께 기다린다.
     */
    pub(crate) fn waits_for_its_record(&self) -> bool {
        matches!(
            self,
            Self::PrepareManualPrompt(_)
                | Self::CancelManualPromptPreparation { .. }
                | Self::SubmitTurn { .. }
                | Self::SteerTurn { .. }
        )
    }
}
