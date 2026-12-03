use crate::adapter::inbound::tui::shell_chrome::{
    ExitConfirmationState, SessionCatalogSelectionPolicy, SessionState, ShellChromeEffect,
    ShellChromeEvent, ShellChromeReduction, ShellChromeState, ShellOverlay, ShellOverlayExitMode,
    ShellOverlayTransition, StartupState, reduce_shell_chrome,
};
use crate::adapter::inbound::tui::supersession_mud::SupersessionMudUiState;
use crate::core::app::{
    PlanningRuntimeRefreshCorrelation, ThreadActivitySummary, TurnSteerCorrelation,
};
use crate::core::native_client_port::NativeClientPort;
use crate::domain::conversation::{
    ConversationMessage, ConversationMessageKind, ConversationReasoningEffort,
    ConversationTurnOptions, ConversationTurnSteerRequest,
};
use crate::domain::planning::{
    ManualPromptCorrelation, PlanningWorkerPanelState, TaskHandoff as PlanningTaskHandoff,
};
use crossterm::event::{self, KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender};

use crate::composition::clipboard_image_probe::ClipboardImageProbeTrigger;

type SharedTranscriptCardDigests = std::sync::Arc<[[u8; 32]]>;

/*
 * This module is the native TUI state and module root. Production service
 * wiring lives in crate::composition::production; this file keeps shared
 * constants, UI state, and sibling module wiring for reducers, presentation
 * builders, runtime bridges, and renderers under app/.
 */

// These defaults define the shell's bounded presentation surface: session lists
// are paged, transcript history is capped, auto-follow is disabled until the
// operator explicitly supplies a positive budget, and fullscreen panels stay short
// enough to keep the prompt visible.
const SESSION_PAGE_SIZE: usize = crate::core::app::SESSION_CATALOG_PAGE_SIZE;
const DISABLED_AUTO_FOLLOW_MAX_TURNS_TOKEN: &str = "off";
const INFINITE_AUTO_FOLLOW_MAX_TURNS: usize = usize::MAX;
const INFINITE_AUTO_FOLLOW_MAX_TURNS_TOKEN: &str = "infinite";
const MIN_TRANSCRIPT_PANEL_HEIGHT: u16 = 12;
const MAX_SHELL_TAIL_HEIGHT: u16 = 10;
const STARTUP_VISUAL_ENV_VAR: &str = "AKRA_SHOW_STARTUP_VISUAL";

/*
 * The #[path] list is deliberately flat: each child file owns one reducer,
 * presentation contract, runtime adapter, or UI state machine, but all of them
 * compile as one app module so they can share NativeTuiApp internals without
 * turning every cross-slice field into a public API.
 */
#[path = "app/app_runtime.rs"]
mod app_runtime;
#[path = "app/auto_follow/mod.rs"]
mod auto_follow;
#[path = "app/auto_follow_controls.rs"]
mod auto_follow_controls;
#[path = "app/auto_follow_overlay_ui.rs"]
mod auto_follow_overlay_ui;
#[path = "app/conversation/mod.rs"]
mod conversation;
#[path = "app/conversation_input.rs"]
mod conversation_input;
#[path = "app/conversation_intents.rs"]
mod conversation_intents;
#[path = "app/conversation_lifecycle.rs"]
mod conversation_lifecycle;
#[path = "app/conversation_model.rs"]
mod conversation_model;
#[path = "app/conversation_runtime.rs"]
mod conversation_runtime;
#[path = "app/directions_maintenance_ui.rs"]
mod directions_maintenance_ui;
#[path = "app/fullscreen_frame_model.rs"]
mod fullscreen_frame_model;
#[path = "app/fullscreen_terminal_adapter.rs"]
mod fullscreen_terminal_adapter;
#[path = "app/github_polling.rs"]
mod github_polling;
#[path = "app/inline_shell_commands.rs"]
mod inline_shell_commands;
#[path = "app/language.rs"]
mod language;
#[path = "app/model_selection_overlay_ui.rs"]
mod model_selection_overlay_ui;
#[path = "app/parallel_mode.rs"]
mod parallel_mode;
#[path = "app/parallel_mode_shell_command.rs"]
mod parallel_mode_shell_command;
#[path = "app/parallel_mode/panel_controller.rs"]
mod parallel_panel_controller;
#[path = "app/parallel_peek.rs"]
mod parallel_peek;
#[path = "app/parallel_peek_overlay_ui.rs"]
mod parallel_peek_overlay_ui;
#[path = "app/parallel_mode/presentation_bridge.rs"]
mod parallel_presentation_bridge;
#[path = "app/parallel_stream_view.rs"]
mod parallel_stream_view;
#[path = "app/parallel_supervisor_events.rs"]
mod parallel_supervisor_events;
#[path = "app/pasted_image_path.rs"]
mod pasted_image_path;
#[path = "app/planning/mod.rs"]
mod planning;
#[path = "app/planning_draft_editor_ui.rs"]
mod planning_draft_editor_ui;
#[path = "app/planning_init_overlay_ui.rs"]
mod planning_init_overlay_ui;
#[path = "app/planning_overlay_shell_command.rs"]
mod planning_overlay_shell_command;
#[path = "app/planning_reset_shell_command.rs"]
mod planning_reset_shell_command;
#[path = "app/planning_runtime_refresh_ui.rs"]
mod planning_runtime_refresh_ui;
#[path = "app/planning_shell_command.rs"]
mod planning_shell_command;
#[path = "app/planning_worker_debug_preview.rs"]
mod planning_worker_debug_preview;
#[path = "app/planning_worker_panel_projection.rs"]
mod planning_worker_panel_projection;
#[path = "app/planning_workspace_operation_ui.rs"]
mod planning_workspace_operation_ui;
#[path = "app/post_turn_continuation.rs"]
mod post_turn_continuation;
#[path = "app/progressive_activity_overlay_ui.rs"]
mod progressive_activity_overlay_ui;
#[path = "app/queue_overlay_controller.rs"]
mod queue_overlay_controller;
#[path = "app/queue_overlay_ui.rs"]
mod queue_overlay_ui;
#[path = "app/ratatui_frontend.rs"]
mod ratatui_frontend;
#[path = "app/reviews_overlay_ui.rs"]
mod reviews_overlay_ui;
#[path = "app/session_overlay_screen_model.rs"]
mod session_overlay_screen_model;
#[path = "app/session_overlay_ui.rs"]
mod session_overlay_ui;
#[path = "app/session_shell_controller.rs"]
mod session_shell_controller;
#[path = "app/shell_controller.rs"]
mod shell_controller;
#[path = "app/shell_entrypoint.rs"]
mod shell_entrypoint;
#[path = "app/shell_frontend.rs"]
mod shell_frontend;
#[path = "app/shell_layout.rs"]
mod shell_layout;
#[path = "app/shell_presentation.rs"]
mod shell_presentation;
#[path = "app/shell_rendering.rs"]
mod shell_rendering;
#[path = "app/shell_runtime.rs"]
mod shell_runtime;
#[path = "app/terminal_interaction_ui.rs"]
mod terminal_interaction_ui;
#[cfg(test)]
#[path = "app/test_helpers.rs"]
pub(crate) mod test_helpers;
#[path = "app/theme.rs"]
mod theme;
#[path = "app/transcript_viewport_ui.rs"]
mod transcript_viewport_ui;
#[path = "app/turn_submission_runtime.rs"]
mod turn_submission_runtime;
#[path = "app/view_selection_overlay_ui.rs"]
mod view_selection_overlay_ui;
#[path = "app/work_center_overlay_ui.rs"]
mod work_center_overlay_ui;

// Re-exports below are the narrow surface area sibling modules expect from this
// app module root. Keeping them here makes the dependency graph explicit: app
// slices consume reducer events/effects and presentation types without reaching
// around to unrelated files.
use app_runtime::BackgroundMessage;
#[cfg(test)]
pub(super) use app_runtime::NativeTuiParallelModeBinding;
use auto_follow_controls::{AutoFollowControlEvent, max_auto_turns_command};
use auto_follow_overlay_ui::{
    AutoFollowOverlayUiEvent, AutoFollowOverlayUiState, reduce_auto_follow_overlay_ui,
};
use conversation_input::{
    ConversationComposerEffect, ConversationComposerEvent, ConversationInputEvent,
    InputCursorMovement, reduce_conversation_input,
};
use conversation_intents::{
    ConversationIntentEffect, ConversationIntentEvent, ConversationIntentMode,
    ConversationIntentState, reduce_conversation_intents,
};
use conversation_lifecycle::{
    ConversationLifecycleEffect, ConversationLifecycleEvent, ConversationLifecycleState,
    reduce_conversation_lifecycle,
};
#[allow(unused_imports)]
pub(super) use conversation_model::{
    AutoFollowSkipReason, AutoFollowSnapshotPresentation, ConversationComposerState,
    ConversationInputState, ConversationState, ConversationViewModel, ProgressiveActivityCard,
    ProgressiveActivityCardKey, ProgressiveActivityCardKind, ProgressiveActivityCardOutcome,
    ProgressiveActivityCardSource, ProgressiveActivityDetailKind, ProgressiveActivityExpandState,
    ProgressiveActivityWaitKind, ProgressiveActivityWaitStatus, filter_cards_by_kind,
    normalize_max_auto_turns_candidate,
};
use conversation_runtime::{
    ConversationRuntimeEffect, ConversationRuntimeEvent,
    reduce_conversation_runtime_with_transition,
};
use directions_maintenance_ui::{
    DetailDocConfirmChoice, DirectionsMaintenanceOverlayStep, DirectionsMaintenanceOverlayUiState,
    DirectionsMaintenanceProjectionKind, DirectionsMaintenanceScreenModel,
};
use github_polling::{GithubReviewPollingBootstrap, GithubReviewPollingState};
use inline_shell_commands::{
    InlineShellCommand, InlineShellCommandAvailability, InlineShellCommandAvailabilityReason,
    InlineShellCommandCapabilityContext, InlineShellCommandCapabilitySet, InlineShellCommandInput,
    InlineShellCommandStartupReadiness, is_turn_option_clear_argument,
};
use language::{LANGUAGE_SELECTION_OPTIONS, LanguageSelectionOverlayUiState, TuiLanguage};
use model_selection_overlay_ui::{
    MODEL_SELECTION_MODEL_OPTIONS, ModelSelectionModelOption, ModelSelectionOverlayUiState,
    ModelSelectionStep, configured_model_index, model_selection_effort_option,
    model_selection_label_at, model_selection_option_at,
};
use parallel_panel_controller::{
    ParallelPanelStateController, ParallelPanelUiEvent, ParallelPanelUiState,
};
use parallel_peek_overlay_ui::{ParallelPeekOverlayStep, ParallelPeekOverlayUiState};
use parallel_supervisor_events::{PARALLEL_SUPERVISOR_OPERATOR_ACTOR, ParallelEventStreamState};
use planning::PlanningWorkerVisibility;
use planning_draft_editor_ui::PlanningDraftEditorUiState;
use planning_init_overlay_ui::{
    PlanningInitDetailSelection, PlanningInitModeSelection, PlanningInitOverlayStep,
    PlanningInitOverlayUiState, PlanningInitRuntimeRefreshIntent, PlanningInitSimpleReviewState,
};
use planning_runtime_refresh_ui::{
    PlanningRuntimeRefreshOperation, PlanningRuntimeRefreshUiCompletion,
    PlanningRuntimeRefreshUiState,
};
use planning_worker_panel_projection::CorePlanningWorkerPanelProjection;
use planning_workspace_operation_ui::{
    PlanningWorkspaceOperationUiSettlement, PlanningWorkspaceOperationUiState,
};
use progressive_activity_overlay_ui::{
    ProgressiveActivityCardHitArea, ProgressiveActivityDiffContinuation,
    ProgressiveActivityDiffCursor, ProgressiveActivityDiffLineKind,
    ProgressiveActivityOverlayUiState, ProgressiveActivityPageCursor,
    parse_progressive_activity_card_filter, parse_progressive_activity_detail_kind,
};
pub(in crate::adapter::inbound::tui::app) use session_overlay_screen_model::{
    SessionBrowserScreenModel, SessionOverlayCatalogScreenModel, SessionOverlayScreenModel,
};
use session_overlay_ui::SessionOverlayUiState;
pub(super) use shell_controller::ShellActionAvailability;
pub use shell_entrypoint::run;
use shell_frontend::ShellFrontendMode;
#[cfg(test)]
use shell_presentation::build_planning_init_overlay_view;
use terminal_interaction_ui::TerminalUiEffect;
use theme::AkraTheme;
use transcript_viewport_ui::{
    TranscriptCardHitArea, TranscriptRenderedRow, TranscriptSelectionFinish,
    TranscriptViewportFrame, TranscriptViewportUiState,
};
use view_selection_overlay_ui::{
    ConversationViewMode, VIEW_SELECTION_MODE_OPTIONS, ViewSelectionOverlayUiState,
};
use work_center_overlay_ui::{WorkCenterOverlayUiState, WorkCenterSection};

// Auto-follow submission carries more than a generated prompt: it records the
// turn that produced the handoff, the transcript line shown to the operator, any
// debug detail. Planning handoff authority stays in Core and is read from the
// exact post-turn snapshot when parallel-mode leasing needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AutoFollowSubmitContext {
    source: crate::core::app::PostTurnEvaluationCorrelation,
    completed_turn_id: String,
    mode_label: String,
    transcript_text: String,
    debug_detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ManualIntakeSubmitContext {
    transcript_text: String,
    handoff_task: Option<PlanningTaskHandoff>,
    parallel_mode_enabled_at_submission: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingManualPromptPreparation {
    correlation: ManualPromptCorrelation,
    source_input_buffer: String,
    transcript_text: String,
    parallel_mode_enabled_at_submission: bool,
    delivery: ManualPromptDelivery,
    parent_thread_id: Option<String>,
    parent_turn_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingResumedSessionPlanningRefresh {
    correlation: PlanningRuntimeRefreshCorrelation,
    thread_id: String,
    status_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManualPromptDelivery {
    StartTurn,
    QueueOnly,
}

#[derive(Debug, Clone)]
struct TurnSteerUiIntent {
    input_revision: u64,
    source_input_buffer: String,
    request: ConversationTurnSteerRequest,
}

#[derive(Debug, Clone)]
struct PendingTurnSteerUiIntent {
    correlation: TurnSteerCorrelation,
    intent: TurnSteerUiIntent,
}

// Prompt origin is captured at submission time so later stream handling can
// distinguish a manual turn from a reducer-scheduled continuation without
// inferring intent from prompt text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PromptOrigin {
    Manual,
    ManualIntake(Box<ManualIntakeSubmitContext>),
    AutoFollow(Box<AutoFollowSubmitContext>),
}

/*
 * NativeTuiApp is the host boundary, not a flat bag of feature state. Keeping
 * the four slices explicit makes a field access name the feature authority it
 * is crossing and prevents a new renderer/controller from casually adding a
 * second semantic state field to the root aggregate.
 */
struct NativeTuiShellState {
    chrome: ShellChromeState,
    startup_diagnostics_scroll_offset: usize,
    work_center_overlay_ui_state: WorkCenterOverlayUiState,
    supersession_mud_ui_state: SupersessionMudUiState,
    parallel_peek_overlay_ui_state: ParallelPeekOverlayUiState,
    progressive_activity_overlay_ui_state: ProgressiveActivityOverlayUiState,
    transcript_viewport_ui_state: TranscriptViewportUiState,
    help_scroll_offset: usize,
    reviews_overlay_ui_state: reviews_overlay_ui::ReviewsOverlayUiState,
    parallel_event_stream: ParallelEventStreamState,
    session_overlay_ui_state: SessionOverlayUiState,
    tui_language: TuiLanguage,
    language_selection_overlay_ui_state: LanguageSelectionOverlayUiState,
    model_selection_overlay_ui_state: ModelSelectionOverlayUiState,
    view_selection_overlay_ui_state: ViewSelectionOverlayUiState,
    show_startup_visual: bool,
}

struct NativeTuiConversationState {
    lifecycle: ConversationLifecycleState,
    pending_manual_prompt_preparation: Option<PendingManualPromptPreparation>,
    prompt_input_revision: u64,
    turn_steer_confirmation: Option<TurnSteerUiIntent>,
    pending_turn_steer: Option<PendingTurnSteerUiIntent>,
    // Monotonic identity for the app-owned transcript document. A new draft or
    // different loaded session advances it; assigning the first provider thread
    // id to an existing draft does not.
    transcript_document_revision: u64,
    // The last authoritative transcript identity survives Loading/Failed so a
    // deferred or failed load cannot make the viewport adopt another document.
    transcript_document_thread_id: Option<String>,
    // The process-local default for the next newly-created thread. Existing
    // threads may deliberately carry app-server defaults or their own saved
    // values, so this must not be overwritten while restoring a session.
    next_new_thread_turn_options: ConversationTurnOptions,
    turn_options: ConversationTurnOptions,
    conversation_view_mode: ConversationViewMode,
    auto_follow_overlay_ui_state: AutoFollowOverlayUiState,
    // Core 가 알린, 보지 않는 thread 중 일이 남은 것의 요약이다 (plan 18 K2-4).
    thread_activity: Vec<ThreadActivitySummary>,
}

struct NativeTuiPlanningState {
    planning_ui_intent_revision: u64,
    pending_resumed_session_planning_refresh: Option<PendingResumedSessionPlanningRefresh>,
    queue_overlay_ui_state: queue_overlay_ui::QueueOverlayUiState,
    queue_mutation_ui_state: queue_overlay_ui::QueueMutationUiState,
    directions_maintenance_overlay_ui_state: DirectionsMaintenanceOverlayUiState,
    planning_init_overlay_ui_state: PlanningInitOverlayUiState,
    planning_runtime_refresh_ui_state: PlanningRuntimeRefreshUiState,
    planning_workspace_operation_ui_state: PlanningWorkspaceOperationUiState,
    planning_draft_editor_ui_state: PlanningDraftEditorUiState,
    planning_worker_panel_state: CorePlanningWorkerPanelProjection,
    planning_worker_visibility: PlanningWorkerVisibility,
}

struct NativeTuiRuntimeState {
    client_runtime: Box<dyn NativeClientPort>,
    github_review_polling_state: GithubReviewPollingState,
    clipboard_image_probe_trigger: Arc<dyn ClipboardImageProbeTrigger>,
    tx: SyncSender<BackgroundMessage>,
    rx: Receiver<BackgroundMessage>,
}

struct NativeTuiApp {
    shell: NativeTuiShellState,
    conversation: NativeTuiConversationState,
    planning: NativeTuiPlanningState,
    runtime: NativeTuiRuntimeState,
}

// The startup visual is opt-out because it is useful in an attached TUI, but it can pollute
// automated captures. Falsey values affect only the visual, never startup checks or shell readiness.
fn startup_visual_enabled_from_environment() -> bool {
    if let Some(config) = crate::configuration::current_process_config() {
        return config.config.tui.show_startup_visual;
    }
    startup_visual_enabled_from_value(std::env::var(STARTUP_VISUAL_ENV_VAR).ok().as_deref())
}
fn startup_visual_enabled_from_value(value: Option<&str>) -> bool {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return true;
    };

    !matches!(
        value.to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

#[cfg(test)]
mod startup_visual_env_tests {
    use super::{PlanningWorkerVisibility, startup_visual_enabled_from_value};
    #[test]
    fn startup_visual_defaults_to_enabled() {
        assert!(startup_visual_enabled_from_value(None));
        assert!(startup_visual_enabled_from_value(Some("")));
        assert!(startup_visual_enabled_from_value(Some("true")));
        assert!(startup_visual_enabled_from_value(Some("1")));
        assert!(startup_visual_enabled_from_value(Some("yes")));
    }
    #[test]
    fn startup_visual_turns_off_for_falsey_values() {
        assert!(!startup_visual_enabled_from_value(Some("false")));
        assert!(!startup_visual_enabled_from_value(Some("0")));
        assert!(!startup_visual_enabled_from_value(Some("off")));
        assert!(!startup_visual_enabled_from_value(Some("no")));
    }
    #[test]
    fn planning_worker_visibility_defaults_to_normal() {
        assert_eq!(
            PlanningWorkerVisibility::from_env_value(None),
            PlanningWorkerVisibility::Normal
        );
        assert_eq!(
            PlanningWorkerVisibility::from_env_value(Some("")),
            PlanningWorkerVisibility::Normal
        );
        assert_eq!(
            PlanningWorkerVisibility::from_env_value(Some("normal")),
            PlanningWorkerVisibility::Normal
        );
    }
    #[test]
    fn planning_worker_visibility_supports_debug_values() {
        assert_eq!(
            PlanningWorkerVisibility::from_env_value(Some("debug")),
            PlanningWorkerVisibility::Debug
        );
        assert_eq!(
            PlanningWorkerVisibility::from_env_value(Some("TRUE")),
            PlanningWorkerVisibility::Debug
        );
        assert_eq!(
            PlanningWorkerVisibility::from_env_value(Some("verbose")),
            PlanningWorkerVisibility::Debug
        );
    }
}
