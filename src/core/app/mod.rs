/*
 * The app module owns core-facing contracts. Inbound adapters send AppCommand
 * through CoreInput, then read AppEvent/AppSnapshot without depending on TUI
 * state or terminal framework types.
 */
pub mod approval;
pub mod command;
mod command_operation;
mod controller;
pub mod conversation;
mod conversation_preferences;
mod conversation_runtime;
mod conversation_turn_reducer;
pub mod directions;
pub mod effect;
pub mod event;
pub mod github_review_poll;
mod github_review_reducer;
pub mod manual_prompt;
mod planning_reducer;
pub mod planning_runtime;
pub mod planning_workspace;
mod post_turn_state;
pub use post_turn_state::{PostTurnHostStep, PostTurnRouteWork};
// 호스트가 꺼내 가는 판단 사건이다 (plan 19 Q3-2). runtime driver 는 domain 을 직접 부르지 않는다.
pub use crate::domain::kernel_event::KernelEvent;
pub mod projection;
pub mod queue;
mod read_model_reducer;
pub mod request;
pub mod review_center;
pub mod session;
mod session_reducer;
pub mod snapshot;
pub mod startup;
mod startup_reducer;
pub mod turn_interrupt;
pub mod turn_steer;
pub mod turn_stream;
pub mod turn_submission;

pub use approval::{
    ApprovalDecisionAdmission, ApprovalDecisionCorrelation, ApprovalReviewPersistenceCorrelation,
};
pub use command::AppCommand;
pub use command::AutoFollowTurnSubmission;
pub(in crate::core) use controller::CoreController;
pub use controller::CoreDispatchOutcome;
pub use conversation::{
    ConversationReadySnapshot, ConversationSnapshot, ConversationState,
    ConversationThreadReviewSnapshot,
};
pub use conversation_preferences::{
    ConversationPreferencePersistenceCorrelation, ConversationPreferencePersistenceRequest,
    ConversationPreferencePersistenceResult, ConversationPreferenceThreadTarget,
};
pub use conversation_runtime::{
    ActiveTurnPhase, ActiveTurnSnapshot, ApprovalAuthorityPhase, ApprovalAuthoritySnapshot,
    AutoFollowAuthoritySnapshot, AutoFollowPhase, ConversationRuntimeSnapshot,
    PostTurnAuthoritySnapshot, PostTurnRouteResolution, ThreadActivitySummary,
};
pub use directions::{
    DirectionsMaintenanceDirectionSnapshot, DirectionsMaintenanceSummarySnapshot,
    DirectionsSupportingFileStatus,
};
pub use effect::CoreEffect;
pub use event::{AppEvent, CoreEffectCompletion, CoreInput, SessionRenameAcceptedSnapshot};
pub(crate) use github_review_poll::github_review_polling_target_is_valid;
pub use github_review_poll::{
    GithubReviewPollCorrelation, GithubReviewPollingSettings, GithubReviewPollingSetupCorrelation,
    GithubReviewPollingSetupMode, GithubReviewPollingSetupRequest, GithubReviewPollingSetupResult,
};
pub(crate) use manual_prompt::ManualPromptHandoff;
pub use manual_prompt::{
    ManualPromptPreparationAdmission, ManualPromptPreparationIntent, ThreadPromptAdmission,
    ThreadPromptOutcome, ThreadPromptPreparationFailure, ThreadPromptSubmission,
};
pub use planning_runtime::{
    PlanningDoctorSnapshot, PlanningDoctorSnapshotState, PlanningRuntimeRefreshSnapshot,
};
pub use planning_workspace::{
    PlanningEditorFileSnapshot, PlanningEditorMutationAction, PlanningEditorMutationIdentity,
    PlanningEditorMutationRequest, PlanningEditorMutationResult, PlanningEditorMutationTarget,
    PlanningEditorSessionIdentity, PlanningEditorSessionSnapshot, PlanningEditorStageSnapshot,
    PlanningEditorStageTarget, PlanningSimpleDraftPromotionSnapshot,
    PlanningSimpleDraftStageSnapshot, PlanningWorkspaceOperationAdmission,
    PlanningWorkspaceOperationCorrelation, PlanningWorkspaceOperationIntent,
    PlanningWorkspaceOperationKind, PlanningWorkspaceResetIntent, PlanningWorkspaceResetSnapshot,
    PlanningWorkspaceResetTarget,
};
pub use projection::{
    ParallelModeProjection, PlanningParallelProjection, RevisionedPlanningParallelProjection,
};
pub use queue::{
    QueueAuthorityLoadError, QueueAuthoritySnapshot, QueueMutationCommitSnapshot,
    QueueMutationCorrelation, QueueMutationIntent, QueueMutationKind, QueueMutationResult,
    QueueMutationTarget,
};
pub use request::{
    ConversationLoadCorrelation, DirectionsMaintenanceLoadCorrelation, ParallelPeekLoadCorrelation,
    PlanningRuntimeRefreshCorrelation, PostTurnEvaluationCorrelation,
    QueueAuthorityLoadCorrelation, ReviewCenterLoadCorrelation, SESSION_CATALOG_PAGE_SIZE,
    SessionCatalogLoadCorrelation, SessionCatalogLoadIntent, SessionCatalogLoadMode,
    SessionRenameAdmission, SessionRenameCorrelation, StartupCheckCorrelation,
};
pub use review_center::{
    ReviewCenterHistoryEntrySnapshot, ReviewCenterInboxItemSnapshot, ReviewCenterSnapshot,
};
pub use session::{SessionCatalogReadySnapshot, SessionCatalogSnapshot, SessionCatalogState};
pub use snapshot::AppSnapshot;
pub use startup::{
    StartupAttachmentSnapshot, StartupDiagnosticSnapshot, StartupReadySnapshot, StartupSnapshot,
    StartupState,
};
pub use turn_interrupt::{StopRequestAdmission, StopRequestAttempt, StopRequestCorrelation};
pub use turn_steer::{TurnSteerAdmission, TurnSteerCorrelation};
pub(in crate::core) use turn_stream::TurnStreamState;
#[cfg(test)]
pub(crate) use turn_stream::TurnStreamTestHarness;
pub use turn_stream::{
    TurnStreamEvent, TurnStreamProgressiveActivityUpdate, TurnStreamRuntimeEnvelopeRejection,
    TurnStreamSnapshot, TurnStreamStartRejection, TurnStreamTerminalSnapshot, TurnStreamUpdate,
};
pub use turn_submission::{
    AUTO_FOLLOW_MODE_LABEL, CorePromptOrigin, TurnConcurrencyPolicy, TurnSubmissionAdmission,
    TurnSubmissionCorrelation, TurnSubmissionRequest,
};
