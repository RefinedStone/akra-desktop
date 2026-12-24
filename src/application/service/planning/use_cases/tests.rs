use super::test_support::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::inbound::planning_task_tool_port::PlanningTaskToolRequest;
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::PlanningServices;
use crate::application::service::planning::task_tool::PlanningTaskToolListRequest;
use crate::application::service::planning::worker::orchestration::{
    PlanningOfficialCompletionRefreshRequest, PlanningQueueRefreshMode, PlanningQueueRefreshRequest,
};
use crate::domain::planning::{PlanningResetRequest, PlanningResetTarget, RESULT_OUTPUT_FILE_PATH};
use anyhow::Result;
use std::sync::{Arc, Mutex};

#[test]
fn a_routed_reset_goes_to_the_route_once_and_reports_the_fixed_paths_of_its_target() {
    // plan 18 K4-9a: an entrance does not run the reset. The repository kernel runs it.
    use crate::application::port::outbound::planning_reset_route_port::{
        PlanningResetRouteOutcome, PlanningResetRoutePort,
    };
    use crate::domain::planning::{PlanningResetRequest, PlanningResetTarget};

    struct Route {
        sent: Mutex<Vec<PlanningResetTarget>>,
        answer: Result<PlanningResetRouteOutcome, &'static str>,
    }
    impl Default for Route {
        fn default() -> Self {
            Self {
                sent: Mutex::default(),
                answer: Ok(PlanningResetRouteOutcome::Done),
            }
        }
    }
    impl PlanningResetRoutePort for Route {
        fn reset_workspace(
            &self,
            _: &str,
            target: PlanningResetTarget,
        ) -> anyhow::Result<PlanningResetRouteOutcome> {
            self.sent.lock().unwrap().push(target);
            self.answer.map_err(|failure| anyhow::anyhow!(failure))
        }
    }
    // The workspace has no planning files. A direct reset would fail; the routed one does not touch it.
    let workspace = TempPlanningWorkspace::new("planning-use-cases-routed-reset");
    let direct = planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
    assert!(!direct.workspace.routes_reset_to_kernel());
    let route = Arc::new(Route::default());
    let routed = direct.workspace.clone().with_reset_route(route.clone());
    assert!(routed.routes_reset_to_kernel());

    // An unconfirmed destructive reset is refused before it reaches the kernel, with the direct text.
    let refused = routed
        .reset_workspace(
            workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::All, false),
        )
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "reset all needs explicit confirmation; nothing was changed"
    );
    assert!(route.sent.lock().unwrap().is_empty());

    // A queue reset needs no confirmation at an entrance.
    let queue = routed
        .reset_workspace(
            workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Queue, false),
        )
        .expect("the route ran the reset");
    assert_eq!(queue.target, PlanningResetTarget::Queue);
    assert!(queue.rewritten_paths.is_empty() && queue.removed_paths.is_empty());
    let all = routed
        .reset_workspace(
            workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::All, true),
        )
        .expect("the route ran the reset");
    assert_eq!(
        all,
        crate::application::service::planning::repair::reset::reset_result(
            PlanningResetTarget::All
        )
    );
    assert_eq!(all.rewritten_paths.len(), 2);
    assert!(!all.removed_paths.is_empty());
    assert_eq!(
        *route.sent.lock().unwrap(),
        [PlanningResetTarget::Queue, PlanningResetTarget::All]
    );

    // The cause that the kernel gave is the error of the entrance.
    let failing = direct.workspace.clone().with_reset_route(Arc::new(Route {
        answer: Err("live tasks block the reset"),
        ..Route::default()
    }));
    assert_eq!(
        failing
            .reset_workspace(
                workspace.path_str(),
                PlanningResetRequest::new(PlanningResetTarget::Queue, false),
            )
            .unwrap_err()
            .to_string(),
        "live tasks block the reset"
    );

    // A folder that cannot have a repository kernel: the reset runs directly, as before the route.
    // This folder has no planning files, so the direct reset answers with its own error.
    let no_kernel = direct.workspace.clone().with_reset_route(Arc::new(Route {
        answer: Ok(PlanningResetRouteOutcome::NoRepositoryKernel),
        ..Route::default()
    }));
    let direct_error = no_kernel
        .reset_workspace(
            workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Queue, false),
        )
        .unwrap_err()
        .to_string();
    assert!(
        direct_error.contains("initialize planning first"),
        "{direct_error}"
    );
}

#[test]
fn workspace_use_cases_delegate_init_editor_directions_and_reset_paths() {
    let workspace = TempPlanningWorkspace::new("planning-use-cases-workspace");
    let planning = planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));

    assert!(
        !planning
            .workspace
            .has_planning_workspace(workspace.path_str())
            .expect("fresh workspace probe should succeed")
    );
    assert!(
        !planning
            .workspace
            .has_planning_candidate_workspace(workspace.path_str())
            .expect("fresh candidate probe should succeed")
    );

    let init = planning
        .workspace
        .initialize_simple_workspace(workspace.path_str())
        .expect("simple initialization should create accepted planning files");
    assert!(
        init.created_paths
            .iter()
            .any(|path| path == RESULT_OUTPUT_FILE_PATH)
    );
    assert!(workspace.path().join(RESULT_OUTPUT_FILE_PATH).is_file());
    assert!(
        planning
            .workspace
            .has_planning_workspace(workspace.path_str())
            .expect("initialized workspace probe should succeed")
    );
    assert!(
        planning
            .workspace
            .has_planning_candidate_workspace(workspace.path_str())
            .expect("initialized candidate probe should succeed")
    );

    let doctor = planning.workspace.inspect_workspace(workspace.path_str());
    assert_ne!(
        doctor.planning_state(),
        super::super::repair::doctor::PlanningDoctorState::Absent
    );

    let summary = planning
        .workspace
        .load_summary(workspace.path_str())
        .expect("directions summary should load through workspace facade");
    assert!(summary.parse_error.is_none());
    assert!(
        summary
            .directions
            .iter()
            .any(|direction| direction.id == "general-workstream")
    );

    let review = planning
        .workspace
        .load_queue_idle_review_context(workspace.path_str())
        .expect("queue-idle review context should load through workspace facade");
    assert!(review.prompt_markdown.is_some());

    let simple_stage = planning
        .workspace
        .stage_simple_mode_draft(workspace.path_str())
        .expect("simple draft should stage through workspace facade");
    assert!(simple_stage.staged_file_count > 0);
    let simple_session = planning
        .workspace
        .load_manual_editor_session(workspace.path_str(), &simple_stage.draft_name)
        .expect("staged simple draft should load through workspace facade");
    assert_eq!(simple_session.source_planning_revision, None);
    assert!(
        simple_session
            .editable_files
            .iter()
            .any(|file| file.active_path == RESULT_OUTPUT_FILE_PATH)
    );
    let simple_promote = planning
        .workspace
        .promote_staged_draft(workspace.path_str(), &simple_stage.draft_name)
        .expect("staged simple draft should promote through workspace facade");
    assert!(simple_promote.promoted_file_count > 0);

    let manual_session = planning
        .workspace
        .stage_manual_editor_session(workspace.path_str())
        .expect("manual editor session should stage through workspace facade");
    assert_eq!(manual_session.source_planning_revision, None);
    let save = planning
        .workspace
        .save_draft_editor_files(
            workspace.path_str(),
            &manual_session.draft_name,
            &manual_session.editable_files,
        )
        .expect("manual editor save should delegate through workspace facade");
    assert_eq!(save.draft_name, manual_session.draft_name);
    let manual_promote = planning
        .workspace
        .promote_draft_editor_files(
            workspace.path_str(),
            &manual_session.draft_name,
            &manual_session.editable_files,
        )
        .expect("manual editor promotion should return validation outcome");
    assert_eq!(manual_promote.promoted_file_count, 0);

    let repository = NoopPlanningTaskRepositoryPort;
    let direction_before_rejected_staging = repository
        .load_direction_authority_snapshot(workspace.path_str())
        .expect("direction authority should load before rejected staging")
        .expect("direction authority should exist before rejected staging");
    let detail_error = planning
        .workspace
        .stage_detail_doc_editor_session(workspace.path_str(), "general-workstream")
        .expect_err("direct detail editor should fail closed");
    assert!(
        detail_error
            .to_string()
            .contains("atomic workspace authority")
    );
    let prompt_error = planning
        .workspace
        .stage_queue_idle_prompt_editor_session(workspace.path_str())
        .expect_err("direct queue-idle editor should fail closed");
    assert!(
        prompt_error
            .to_string()
            .contains("atomic workspace authority")
    );
    assert_eq!(
        repository
            .load_direction_authority_snapshot(workspace.path_str())
            .expect("direction authority should load after rejected staging")
            .expect("direction authority should remain after rejected staging"),
        direction_before_rejected_staging,
        "capability rejection must happen before direction mapping or revision mutation"
    );

    let reset = planning
        .workspace
        .reset_workspace(
            workspace.path_str(),
            PlanningResetRequest::new(PlanningResetTarget::Queue, false),
        )
        .expect("queue reset should delegate through workspace facade");
    assert_eq!(reset.target, PlanningResetTarget::Queue);
}

#[test]
fn git_workspace_use_cases_delegate_revision_bound_maintenance_editors() {
    let workspace = TempPlanningWorkspace::new("planning-use-cases-git-maintenance");
    let output = crate::test_utils::git_command()
        .args(["init", "-q", workspace.path_str()])
        .output()
        .expect("git fixture initialization should run");
    assert!(output.status.success());
    let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
        FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
    );
    let planning = PlanningServices::from_ports(
        workspace_port,
        sqlite.clone(),
        sqlite,
        Arc::new(NoopPlanningWorkerPort),
    );
    planning
        .workspace
        .initialize_simple_workspace(workspace.path_str())
        .expect("Git planning workspace should initialize");

    let detail_session = planning
        .workspace
        .stage_detail_doc_editor_session(workspace.path_str(), "general-workstream")
        .expect("detail doc editor should stage through directions facade");
    let expected_detail_path =
        crate::application::service::planning::default_direction_detail_doc_path(
            "general-workstream",
        );
    assert!(
        detail_session
            .editable_files
            .iter()
            .any(|file| file.active_path == expected_detail_path)
    );
    assert_eq!(
        detail_session.source_planning_revision,
        Some(
            planning
                .queue
                .load_authority_snapshot(workspace.path_str())
                .expect("detail editor revision should remain readable")
                .planning_revision
        )
    );
    let projection = planning
        .runtime
        .load_runtime_projection_or_invalid(workspace.path_str());
    assert_ne!(
        projection.workspace_status(),
        crate::domain::planning::RuntimeWorkspaceStatus::Invalid,
        "a draft must not change the accepted planning data"
    );

    let mut edited_files = detail_session.editable_files.clone();
    edited_files[0].body = "# Detail\n".to_string();
    let promoted = planning
        .workspace
        .promote_draft_editor_files_at_revision(
            workspace.path_str(),
            &detail_session.draft_name,
            &edited_files,
            detail_session
                .source_planning_revision
                .expect("detail editor should report its revision"),
        )
        .expect("detail draft should promote");
    assert_eq!(promoted.promoted_file_count, 1);
    let directions = SqlitePlanningAuthorityAdapter::new()
        .load_direction_authority_snapshot(workspace.path_str())
        .expect("direction authority should load")
        .expect("direction authority should exist")
        .directions;
    assert_eq!(
        directions.directions[0].detail_doc_path,
        expected_detail_path
    );
    assert_ne!(
        planning
            .runtime
            .load_runtime_projection_or_invalid(workspace.path_str())
            .workspace_status(),
        crate::domain::planning::RuntimeWorkspaceStatus::Invalid,
        "promotion must store the document together with its path"
    );

    let prompt_session = planning
        .workspace
        .stage_queue_idle_prompt_editor_session(workspace.path_str())
        .expect("queue-idle prompt editor should stage through directions facade");
    assert!(
        prompt_session
            .editable_files
            .iter()
            .any(|file| file.active_path.contains("queue-idle"))
    );
    assert_eq!(
        prompt_session.source_planning_revision,
        Some(
            planning
                .queue
                .load_authority_snapshot(workspace.path_str())
                .expect("prompt editor revision should remain readable")
                .planning_revision
        )
    );
}

#[test]
fn task_tool_and_prompt_wrappers_delegate_through_public_use_cases() {
    let workspace = TempPlanningWorkspace::new("planning-use-cases-task-tool");
    let planning = planning_services(Arc::new(FilesystemPlanningWorkspaceAdapter::new()));
    planning
        .workspace
        .initialize_simple_workspace(workspace.path_str())
        .expect("task tool fixture should have accepted authority");

    assert!(planning.task_tool.contract_json().contains("list_tasks"));
    let response = planning
        .task_tool
        .run(
            workspace.path_str(),
            PlanningTaskToolRequest::ListTasks(PlanningTaskToolListRequest {
                version: 1,
                status: Vec::new(),
                limit: Some(5),
            }),
        )
        .expect("list_tasks should run through task tool facade");
    assert!(response.ok);
    assert_eq!(response.operation, "list_tasks");

    let handoff = sample_handoff();
    let refresh_prompt =
        planning
            .worker
            .render_refresh_queue_prompt(&PlanningQueueRefreshRequest {
                workspace_directory: workspace.path_str(),
                parent_thread_id: Some("thread-1"),
                completed_turn_id: "turn-1",
                latest_user_message: Some("user request"),
                latest_main_reply: "main reply",
                previous_handoff_task: Some(&handoff),
                mode: PlanningQueueRefreshMode::FromLatestMainReply,
            });
    assert!(refresh_prompt.contains("main reply"));

    let contract = sample_official_completion_contract();
    let official_prompt = planning.worker.render_official_completion_refresh_prompt(
        &PlanningOfficialCompletionRefreshRequest {
            workspace_directory: workspace.path_str(),
            parent_thread_id: Some("thread-1"),
            latest_user_message: Some("user request"),
            latest_main_reply: "official reply",
            previous_handoff_task: Some(&handoff),
            contract: &contract,
        },
    );
    assert!(official_prompt.contains("official reply"));
}
