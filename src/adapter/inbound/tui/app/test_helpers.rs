use std::sync::Arc;

use anyhow::Result;

use super::{ConversationState, NativeTuiApp, NativeTuiParallelModeBinding};
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::interactive_turn_runtime_port::InteractiveTurnRuntimePort;
use crate::application::port::outbound::review_center_repository_port::ReviewCenterRepositoryPort;
use crate::application::port::outbound::session_catalog_port::SessionCatalogPort;
use crate::application::port::outbound::startup_probe_port::{
    AppServerStartupContext, StartupProbePort,
};
use crate::application::service::conversation_service::ConversationService;
use crate::application::service::parallel_mode::control_plane::ParallelModeControlPlaneComposition;
use crate::application::service::planning::{PlanningRuntimeProjection, PlanningServices};
use crate::application::service::review_center::ReviewCenterReadService;
use crate::application::service::session_service::SessionService;
use crate::application::service::startup_service::StartupService;
use crate::domain::conversation::ConversationSnapshot;
use crate::domain::planning::{
    PriorityQueueProjection, PriorityQueueSkippedTask, PriorityQueueTask, TaskStatus,
};
use crate::domain::recent_sessions::{RecentSessions, SessionCatalog, SessionCatalogRequest};
use crate::domain::terminal_bridge_attachment::TerminalBridgeAttachmentProfile;

pub(crate) use crate::test_utils::kernel_services::{
    test_parallel_mode_control_plane_composition,
    test_parallel_mode_control_plane_composition_with_worker, test_parallel_mode_service,
    test_parallel_mode_service_with_authority, test_planning_services,
    test_planning_services_with_task_repository,
};

/*
 * TUI tests need realistic planning and parallel-mode snapshots without booting the full app-server
 * workflow. These helpers create domain/application objects rather than handwritten display strings,
 * so shell rendering, conversation model, and overlay tests exercise the same projection code that
 * production uses after planning services reduce queue state.
 */
pub(crate) fn sample_queue_head() -> PriorityQueueTask {
    /*
     * The sample head is deliberately "ready" and high priority. Many footer and queue assertions
     * look for the actionable queue-head path, so this fixture keeps the happy-path queue vocabulary
     * stable while still carrying direction and rank metadata used by detail panels.
     */
    PriorityQueueTask {
        rank: 1,
        task_id: "task-1".to_string(),
        direction_id: "general-workstream".to_string(),
        direction_title: "General workstream".to_string(),
        task_title: "Implement shell planning status".to_string(),
        status: TaskStatus::Ready,
        combined_priority: 10,
        updated_at: "2026-04-10T00:00:00Z".to_string(),
        rank_reasons: vec!["status=ready".to_string()],
    }
}

pub(crate) fn sample_planning_runtime_projection(
    prompt_fragment: &str,
    queue_summary: &str,
) -> PlanningRuntimeProjection {
    /*
     * This snapshot models the normal ready queue: a head task, another active task, and one blocked
     * task that should appear only in skipped/diagnostic surfaces. Tests can vary prompt and summary
     * copy while preserving a queue shape rich enough for footer, overlay, and shell-tail projections.
     */
    let queue_head = sample_queue_head();
    PlanningRuntimeProjection::ready_with_queue_projection(
        prompt_fragment.to_string(),
        queue_summary.to_string(),
        None,
        Some(queue_head.clone()),
        PriorityQueueProjection {
            next_task: Some(queue_head.clone()),
            active_tasks: vec![
                queue_head,
                PriorityQueueTask {
                    rank: 2,
                    task_id: "task-2".to_string(),
                    direction_id: "general-workstream".to_string(),
                    direction_title: "General workstream".to_string(),
                    task_title: "Trim legacy shell code".to_string(),
                    status: TaskStatus::Ready,
                    combined_priority: 8,
                    updated_at: "2026-04-10T01:00:00Z".to_string(),
                    rank_reasons: vec!["status=ready".to_string()],
                },
            ],
            proposed_tasks: Vec::new(),
            skipped_tasks: vec![PriorityQueueSkippedTask {
                task_id: "task-blocked-1".to_string(),
                task_title: "Follow blocked review thread".to_string(),
                direction_id: "general-workstream".to_string(),
                status: TaskStatus::Blocked,
                reason: "blocked by tasks: task-2(in_progress)".to_string(),
            }],
        },
    )
}

#[derive(Default)]
struct TestAppServerPort {
    approval_resolution_error: Option<String>,
}

impl StartupProbePort for TestAppServerPort {
    fn load_startup_context(&self) -> Result<AppServerStartupContext> {
        Ok(AppServerStartupContext {
            attachment_profile: TerminalBridgeAttachmentProfile::codex_app_server(),
            initialize_detail: "ok".to_string(),
            account_detail: "ok".to_string(),
            account_ok: true,
            warnings: Vec::new(),
        })
    }
}

impl SessionCatalogPort for TestAppServerPort {
    fn load_session_catalog(&self, _request: SessionCatalogRequest) -> Result<SessionCatalog> {
        Ok(RecentSessions {
            items: Vec::new(),
            warnings: Vec::new(),
            next_cursor: None,
        }
        .into())
    }
}

impl InteractiveTurnRuntimePort for TestAppServerPort {
    fn runtime_control_truth(
        &self,
    ) -> crate::domain::conversation::ConversationRuntimeControlTruth {
        crate::domain::conversation::ConversationRuntimeControlTruth::codex_app_server()
    }

    fn load_conversation_snapshot(&self, thread_id: &str) -> Result<ConversationSnapshot> {
        Ok(ConversationSnapshot {
            thread_id: thread_id.to_string(),
            title: "Loaded thread".to_string(),
            cwd: "/tmp/root".to_string(),
            messages: Vec::new(),
            warnings: Vec::new(),
            runtime_notices: Vec::new(),
            item_lifecycle: Default::default(),
        })
    }

    fn request_stop_all_sessions(&self) -> Result<()> {
        Ok(())
    }

    fn resolve_approval_request(
        &self,
        _approval_id: &str,
        _decision: crate::domain::conversation::ConversationApprovalDecision,
    ) -> Result<()> {
        match &self.approval_resolution_error {
            Some(error) => Err(anyhow::anyhow!(error.clone())),
            None => Ok(()),
        }
    }

    fn run_new_thread_stream(
        &self,
        cwd: &str,
        _prompt: &str,
        _image_paths: &[String],
        _options: crate::domain::conversation::ConversationTurnOptions,
        event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> Result<crate::domain::turn_terminal::ConversationTurnTerminalReceipt> {
        crate::application::port::conversation_stream::emit_confirmed_test_terminal_receipt(
            &event_sender,
            "test-thread",
            cwd,
        )
    }

    fn run_turn_stream(
        &self,
        thread_id: &str,
        _prompt: &str,
        _image_paths: &[String],
        _options: crate::domain::conversation::ConversationTurnOptions,
        event_sender: crate::application::port::conversation_stream::ConversationStreamSender,
    ) -> Result<crate::domain::turn_terminal::ConversationTurnTerminalReceipt> {
        crate::application::port::conversation_stream::emit_confirmed_test_terminal_receipt(
            &event_sender,
            thread_id,
            "/tmp/test-workspace",
        )
    }
}

pub(super) fn test_native_tui_app() -> NativeTuiApp {
    test_native_tui_app_with_services().0
}

pub(super) fn test_native_tui_app_with_services() -> (NativeTuiApp, PlanningServices) {
    let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
    let services = planning.clone();
    let app = test_native_tui_app_with_planning_and_review_center_repository(
        planning,
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        None,
    );
    (app, services)
}

pub(super) fn test_native_tui_app_with_planning(
    planning: PlanningServices,
) -> (NativeTuiApp, PlanningServices) {
    let services = planning.clone();
    let app = test_native_tui_app_with_planning_and_review_center_repository(
        planning,
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        None,
    );
    (app, services)
}

pub(super) fn test_native_tui_app_with_approval_resolution_error(
    error: impl Into<String>,
) -> NativeTuiApp {
    let planning = test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
    test_native_tui_app_with_planning_review_center_and_app_server(
        planning,
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        None,
        Arc::new(TestAppServerPort {
            approval_resolution_error: Some(error.into()),
        }),
    )
}

pub(super) fn test_native_tui_app_with_parallel_mode_composition(
    composition: ParallelModeControlPlaneComposition,
) -> NativeTuiApp {
    test_native_tui_app_with_parallel_mode_binding(
        NativeTuiParallelModeBinding::from_composition(composition),
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        None,
        Arc::new(TestAppServerPort::default()),
    )
}

pub(super) fn test_native_tui_app_with_session_catalog_port(
    session_catalog_port: Arc<dyn SessionCatalogPort>,
) -> NativeTuiApp {
    test_native_tui_app_with_planning_and_review_center_repository(
        test_planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new())),
        Arc::new(SqlitePlanningAuthorityAdapter::new()),
        Some(session_catalog_port),
    )
}

fn test_native_tui_app_with_planning_and_review_center_repository(
    planning: PlanningServices,
    review_center_repository: Arc<dyn ReviewCenterRepositoryPort>,
    session_catalog_port: Option<Arc<dyn SessionCatalogPort>>,
) -> NativeTuiApp {
    test_native_tui_app_with_planning_review_center_and_app_server(
        planning,
        review_center_repository,
        session_catalog_port,
        Arc::new(TestAppServerPort::default()),
    )
}

fn test_native_tui_app_with_planning_review_center_and_app_server(
    planning: PlanningServices,
    review_center_repository: Arc<dyn ReviewCenterRepositoryPort>,
    session_catalog_port: Option<Arc<dyn SessionCatalogPort>>,
    app_server_port: Arc<TestAppServerPort>,
) -> NativeTuiApp {
    test_native_tui_app_with_parallel_mode_binding(
        NativeTuiParallelModeBinding::from_composition(
            test_parallel_mode_control_plane_composition(planning),
        ),
        review_center_repository,
        session_catalog_port,
        app_server_port,
    )
}

fn test_native_tui_app_with_parallel_mode_binding(
    parallel_mode_binding: NativeTuiParallelModeBinding,
    review_center_repository: Arc<dyn ReviewCenterRepositoryPort>,
    session_catalog_port: Option<Arc<dyn SessionCatalogPort>>,
    app_server_port: Arc<TestAppServerPort>,
) -> NativeTuiApp {
    /*
     * Build the same production-shaped service graph used by TUI fixtures, with app-server IO
     * pinned to deterministic responses. Tests can then seed NativeTuiApp state directly while
     * still exercising reducer and lifecycle wiring through the real constructor.
     */
    let conversation_service =
        ConversationService::new(app_server_port.clone()).with_review_center_read_service(
            ReviewCenterReadService::new("/tmp/root", review_center_repository),
        );
    let session_catalog_port = session_catalog_port.unwrap_or_else(|| app_server_port.clone());
    let mut app = NativeTuiApp::new(
        StartupService::new(app_server_port.clone()),
        SessionService::new(session_catalog_port),
        conversation_service,
        parallel_mode_binding,
    );
    app.shell.show_startup_visual = false;
    let ConversationState::Ready(conversation) = &mut app.conversation.lifecycle.conversation_state
    else {
        panic!("test app should start with a ready draft conversation");
    };
    conversation.cwd = "/tmp/root".to_string();
    conversation.draft_workspace_directory = "/tmp/root".to_string();
    app.refresh_ready_conversation_planning_runtime_projection();
    app.sync_ready_conversation_planning_runtime_projection(
        PlanningRuntimeProjection::uninitialized(),
    );
    app
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_server_port_fixture_covers_startup_catalog_and_stream_contracts() {
        let app_server_port = TestAppServerPort::default();

        let startup = app_server_port
            .load_startup_context()
            .expect("startup fixture should load");
        assert!(startup.account_ok);
        assert_eq!(startup.initialize_detail, "ok");

        let catalog = app_server_port
            .load_session_catalog(SessionCatalogRequest::for_workspace(10, "/tmp/root"))
            .expect("session catalog fixture should load");
        assert!(
            catalog
                .recent_sessions()
                .expect("ready catalog")
                .items
                .is_empty()
        );

        assert_eq!(
            app_server_port.runtime_control_truth(),
            crate::domain::conversation::ConversationRuntimeControlTruth::codex_app_server()
        );

        let snapshot = app_server_port
            .load_conversation_snapshot("thread-1")
            .expect("conversation fixture should load");
        assert_eq!(snapshot.thread_id, "thread-1");
        assert_eq!(snapshot.cwd, "/tmp/root");

        app_server_port
            .request_stop_all_sessions()
            .expect("stop fixture should succeed");
        let (event_sender, _event_receiver) =
            crate::application::port::conversation_stream::conversation_stream_channel();
        app_server_port
            .run_new_thread_stream(
                "/tmp/root",
                "prompt",
                &[],
                crate::domain::conversation::ConversationTurnOptions::default(),
                event_sender.clone(),
            )
            .expect("new thread stream fixture should succeed");
        app_server_port
            .run_turn_stream(
                "thread-1",
                "prompt",
                &[],
                crate::domain::conversation::ConversationTurnOptions::default(),
                event_sender,
            )
            .expect("turn stream fixture should succeed");
    }

    #[test]
    fn native_tui_app_fixture_normalizes_draft_workspace_and_planning_projection() {
        let app = test_native_tui_app();

        let ConversationState::Ready(conversation) = &app.conversation.lifecycle.conversation_state
        else {
            panic!("fixture should start with ready draft conversation");
        };
        assert_eq!(conversation.cwd, "/tmp/root");
        assert_eq!(conversation.draft_workspace_directory, "/tmp/root");
        assert!(!app.shell.show_startup_visual);
    }
}
