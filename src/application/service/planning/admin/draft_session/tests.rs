use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_authority_port::{
    NoopPlanningAuthorityPort, PlanningAuthorityPort,
};
use crate::application::port::outbound::planning_task_repository_port::{
    NoopPlanningTaskRepositoryPort, PlanningDirectionAuthorityCommit,
    PlanningTaskAuthorityCommitResult, PlanningTaskRepositoryPort,
};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::planning_workspace_port::{
    PlanningDraftLoadFileRecord, PlanningDraftLoadRecord, PlanningWorkspacePort,
};
use crate::application::service::planning::admin::facade::PlanningAdminFacadeService;
use crate::application::service::planning::admin::{
    PlanningAdminDraftFileUpdate, PlanningAdminDraftKind, PlanningAdminDraftLoadRequest,
    PlanningAdminDraftMutationRequest, PlanningAdminFileKey,
};
use crate::application::service::planning::{PLANNING_DIRECTION_DOCS_DIRECTORY, PlanningServices};
use crate::domain::planning::{
    DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH, DirectionDefinition, DirectionState,
    RESULT_OUTPUT_FILE_PATH,
};
use std::fs;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn create_full_planning_draft_stages_active_result_output_with_validation() {
    let fixture = TestAdminFixture::new_sqlite("admin-full-draft");

    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::FullPlanning, None)
        .expect("full planning draft should open");

    assert_eq!(session.kind, PlanningAdminDraftKind::FullPlanning);
    assert_eq!(session.editor_heading, "Full Planning Draft");
    assert_eq!(session.return_path, "/admin");
    assert_eq!(session.files.len(), 1);
    assert_eq!(session.files[0].key, PlanningAdminFileKey::ResultOutput);
    assert_eq!(session.files[0].editor_language, "markdown");
    assert!(session.files[0].body.contains("# Result Output Prompt"));
    assert!(session.validation.is_valid);
    assert_eq!(session.validation.error_count, 0);
    assert!(session.queue_preview.is_some());
}

#[test]
fn direct_workspace_rejects_all_admin_draft_staging_before_mutation() {
    let fixture = TestAdminFixture::new("admin-direct-draft-guard");

    for (kind, direction_id) in [
        (PlanningAdminDraftKind::FullPlanning, None),
        (PlanningAdminDraftKind::QueueIdlePrompt, None),
        (
            PlanningAdminDraftKind::DirectionDetail,
            Some("general-workstream"),
        ),
    ] {
        let error = fixture
            .facade
            .create_draft_session(kind, direction_id)
            .expect_err("direct workspace draft staging should fail closed");
        assert_eq!(
            error.to_string(),
            "planning maintenance editors require the atomic workspace authority"
        );
    }

    assert!(
        fixture
            .task_repository_port
            .load_direction_authority_snapshot(&fixture.workspace.path)
            .expect("direction authority should remain readable")
            .is_none()
    );
    assert!(
        fixture
            .task_repository_port
            .load_task_authority_snapshot(&fixture.workspace.path)
            .expect("task authority should remain readable")
            .is_none()
    );
    assert_eq!(
        fs::read_dir(&fixture.workspace.path)
            .expect("workspace should remain readable")
            .count(),
        0
    );
}

#[test]
fn full_planning_draft_skips_missing_supporting_paths_without_empty_staged_files() {
    let fixture = TestAdminFixture::new_sqlite("admin-full-draft-missing-support");
    fixture
        .facade
        .ensure_default_authority()
        .expect("authority seed should be available before custom directions");
    let mut directions = fixture
        .task_repository_port
        .load_direction_authority_snapshot(&fixture.workspace.path)
        .expect("direction authority should load")
        .expect("default direction authority should be seeded")
        .directions;
    directions.directions.push(DirectionDefinition {
        id: "missing-support".to_string(),
        title: "Missing support".to_string(),
        summary: "References a detail doc that is not present yet.".to_string(),
        success_criteria: vec!["Missing detail is reported by validation.".to_string()],
        scope_hints: Vec::new(),
        detail_doc_path: "directions/missing.md".to_string(),
        state: DirectionState::Active,
    });
    fixture
        .task_repository_port
        .commit_direction_authority_snapshot(
            &fixture.workspace.path,
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: None,
                directions: &directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("custom direction authority should commit");

    let (draft_name, _) = fixture
        .facade
        .stage_active_manual_editor_draft()
        .expect("full draft staging should skip missing supporting files");
    let loaded = fixture
        .workspace_port
        .load_planning_draft_files(&fixture.workspace.path, &draft_name)
        .expect("staged draft should load");

    assert!(
        loaded
            .staged_files
            .iter()
            .any(|file| file.active_path == RESULT_OUTPUT_FILE_PATH)
    );
    assert!(
        loaded
            .staged_files
            .iter()
            .all(|file| file.active_path != "directions/missing.md")
    );
}

#[test]
fn full_planning_draft_promote_updates_visible_result_output_and_keeps_hidden_prompt() {
    let fixture = TestAdminFixture::new_sqlite("admin-full-draft-promote");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::FullPlanning, None)
        .expect("full planning draft should open");
    let original_queue_idle_prompt = fixture
        .workspace_port
        .load_optional_planning_file(&fixture.workspace.path, DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH)
        .expect("active queue-idle prompt should load")
        .expect("queue-idle prompt should be seeded");
    let edited_result_output =
        "# Result Output Prompt\n\n- Promoted full planning result contract.\n";

    let (promote_result, promoted_session) = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
            files: vec![
                PlanningAdminDraftFileUpdate {
                    key: PlanningAdminFileKey::ResultOutput,
                    body: edited_result_output.to_string(),
                },
                PlanningAdminDraftFileUpdate {
                    key: PlanningAdminFileKey::QueueIdlePrompt,
                    body:
                        "# Ignored Hidden Prompt\n\nThis body must not replace the hidden prompt."
                            .to_string(),
                },
            ],
        })
        .expect("full planning draft promotion should succeed");

    assert_eq!(promote_result.draft_name, session.draft_name);
    assert_eq!(promote_result.promoted_file_count, 1);
    assert!(promote_result.validation_report.is_valid());
    assert_eq!(promoted_session.files.len(), 1);
    assert_eq!(promoted_session.files[0].body, edited_result_output);
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH)
            .expect("active result output should load")
            .expect("result output should be promoted"),
        edited_result_output
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(
                &fixture.workspace.path,
                DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH
            )
            .expect("active queue-idle prompt should load")
            .expect("queue-idle prompt should remain promoted from staged context"),
        original_queue_idle_prompt
    );
}

#[test]
fn full_planning_draft_promote_rejects_stale_authority_before_active_write() {
    let fixture = TestAdminFixture::new_sqlite("admin-full-draft-stale-revision");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::FullPlanning, None)
        .expect("full planning draft should open");
    let original_result_output = fixture
        .workspace_port
        .load_optional_planning_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH)
        .expect("active result output should load");
    let (source_revision, concurrent_revision) =
        commit_concurrent_direction_change(&fixture, "concurrent full planning change");

    let error = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name,
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
            files: vec![PlanningAdminDraftFileUpdate {
                key: PlanningAdminFileKey::ResultOutput,
                body: "# Result Output\n\nMust not replace newer planning state.\n".to_string(),
            }],
        })
        .expect_err("stale full planning draft should not promote");

    assert_eq!(
        error.to_string(),
        format!(
            "planning authority changed from revision {source_revision} to {concurrent_revision}; reload and retry"
        )
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH)
            .expect("active result output should remain readable"),
        original_result_output
    );
}

#[test]
fn full_planning_draft_rejects_revision_drift_and_preserves_hidden_support_file() {
    let fixture = TestAdminFixture::new_sqlite("admin-full-draft-hidden-drift");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::FullPlanning, None)
        .expect("full planning draft should open");
    let source_revision = fixture
        .task_repository_port
        .load_task_authority_snapshot(&fixture.workspace.path)
        .expect("task authority should load")
        .expect("task authority should exist")
        .planning_revision;
    let original_result_output = fixture
        .workspace_port
        .load_optional_planning_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH)
        .expect("active result output should load");
    let concurrent_prompt = "# Queue Review\n\nPreserve this concurrent prompt.\n";
    fixture
        .workspace_port
        .replace_planning_workspace_file(
            &fixture.workspace.path,
            DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH,
            Some(concurrent_prompt),
        )
        .expect("concurrent prompt edit should succeed");
    let concurrent_revision = fixture
        .task_repository_port
        .load_task_authority_snapshot(&fixture.workspace.path)
        .expect("task authority should load")
        .expect("task authority should exist")
        .planning_revision;

    let error = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name,
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
            files: session
                .files
                .into_iter()
                .map(|file| PlanningAdminDraftFileUpdate {
                    key: file.key,
                    body: file.body,
                })
                .collect(),
        })
        .expect_err("hidden supporting-file drift should block promotion");

    assert_eq!(
        error.to_string(),
        format!(
            "planning authority changed from revision {source_revision} to {concurrent_revision}; reload and retry"
        )
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(
                &fixture.workspace.path,
                DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH,
            )
            .expect("active prompt should remain readable")
            .as_deref(),
        Some(concurrent_prompt)
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH)
            .expect("active result output should remain readable"),
        original_result_output
    );
}

#[test]
fn specialized_draft_creation_requires_direction_id_for_detail_editor() {
    let fixture = TestAdminFixture::new("admin-detail-draft-missing-id");

    let error = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::DirectionDetail, None)
        .expect_err("detail draft without direction id should fail");

    assert_eq!(
        error.to_string(),
        "direction detail drafts require direction_id"
    );
}

#[test]
fn draft_session_rejects_malformed_draft_names_before_workspace_access() {
    let fixture = TestAdminFixture::new("admin-invalid-draft-name");

    let load_error = fixture
        .facade
        .load_draft_session(PlanningAdminDraftLoadRequest {
            draft_name: "../outside".to_string(),
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
        })
        .expect_err("malformed load draft name should fail");
    assert!(
        load_error
            .to_string()
            .contains("invalid planning draft name `../outside`")
    );

    let save_error = fixture
        .facade
        .save_draft(PlanningAdminDraftMutationRequest {
            draft_name: "bad:name".to_string(),
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
            files: Vec::new(),
        })
        .expect_err("malformed save draft name should fail");
    assert!(
        save_error
            .to_string()
            .contains("invalid planning draft name `bad:name`")
    );
}

#[test]
fn queue_idle_draft_save_updates_visible_file_and_keeps_hidden_context() {
    let fixture = TestAdminFixture::new_sqlite("admin-queue-idle-save");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::QueueIdlePrompt, None)
        .expect("queue-idle draft should open");

    let (save_result, saved_session) = fixture
        .facade
        .save_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::QueueIdlePrompt,
            direction_id: None,
            files: vec![
                PlanningAdminDraftFileUpdate {
                    key: PlanningAdminFileKey::ResultOutput,
                    body: "ignored hidden result body".to_string(),
                },
                PlanningAdminDraftFileUpdate {
                    key: PlanningAdminFileKey::QueueIdlePrompt,
                    body: "# Queue Review\n\nUse the latest answer only.".to_string(),
                },
            ],
        })
        .expect("queue-idle draft save should succeed");

    assert_eq!(save_result.draft_name, session.draft_name);
    assert!(save_result.validation_report.is_valid());
    assert_eq!(saved_session.files.len(), 1);
    assert_eq!(
        saved_session.files[0].key,
        PlanningAdminFileKey::QueueIdlePrompt
    );
    assert_eq!(
        saved_session.files[0].body,
        "# Queue Review\n\nUse the latest answer only."
    );

    let loaded = fixture
        .workspace_port
        .load_planning_draft_files(&fixture.workspace.path, &saved_session.draft_name)
        .expect("saved draft should remain loadable");
    let result_output = loaded
        .staged_files
        .iter()
        .find(|file| file.active_path == RESULT_OUTPUT_FILE_PATH)
        .expect("hidden result output should remain staged");
    assert_ne!(result_output.body, "ignored hidden result body");
}

#[test]
fn direction_detail_draft_only_saves_and_promotes_the_selected_staged_document() {
    let fixture = TestAdminFixture::new_sqlite("admin-direction-detail-draft");
    fixture
        .facade
        .ensure_default_authority()
        .expect("authority should be seeded before adding another direction");
    let mut direction_snapshot = fixture
        .task_repository_port
        .load_direction_authority_snapshot(&fixture.workspace.path)
        .expect("direction authority should load")
        .expect("direction authority should exist");
    let observed_planning_revision = direction_snapshot.planning_revision;
    let secondary_path = format!("{PLANNING_DIRECTION_DOCS_DIRECTORY}/secondary.md");
    direction_snapshot
        .directions
        .directions
        .push(DirectionDefinition {
            id: "secondary-workstream".to_string(),
            title: "Secondary".to_string(),
            summary: "Secondary work".to_string(),
            success_criteria: vec!["Secondary work is done".to_string()],
            scope_hints: Vec::new(),
            detail_doc_path: secondary_path.clone(),
            state: DirectionState::Active,
        });
    fixture
        .task_repository_port
        .commit_direction_authority_snapshot(
            &fixture.workspace.path,
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: Some(observed_planning_revision),
                directions: &direction_snapshot.directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("secondary direction should commit");
    let secondary_body = "# Secondary Direction\n\nKeep this staged context unchanged.\n";
    fixture
        .workspace_port
        .replace_planning_workspace_file(
            &fixture.workspace.path,
            &secondary_path,
            Some(secondary_body),
        )
        .expect("secondary direction document should be stored");

    let session = fixture
        .facade
        .create_draft_session(
            PlanningAdminDraftKind::DirectionDetail,
            Some("general-workstream"),
        )
        .expect("direction detail draft should open for seeded direction");

    assert_eq!(session.kind, PlanningAdminDraftKind::DirectionDetail);
    assert_eq!(session.direction_id.as_deref(), Some("general-workstream"));
    assert_eq!(session.files.len(), 1);
    assert_eq!(session.files[0].key, PlanningAdminFileKey::DirectionDetail);
    let selected_path = session.files[0].active_path.clone();
    assert_ne!(selected_path, secondary_path);
    assert!(session.validation.is_valid);

    let staged = fixture
        .workspace_port
        .load_planning_draft_files(&fixture.workspace.path, &session.draft_name)
        .expect("direction draft should load");
    assert!(
        staged
            .staged_files
            .iter()
            .any(|file| file.active_path == secondary_path && file.body == secondary_body)
    );
    assert!(
        staged
            .staged_files
            .iter()
            .filter(|file| file
                .active_path
                .starts_with(PLANNING_DIRECTION_DOCS_DIRECTORY))
            .count()
            >= 2
    );

    let restarted_facade = PlanningAdminFacadeService::from_planning_with_authority(
        fixture.workspace.path.clone(),
        fixture.facade.planning.clone(),
        fixture.workspace_port.clone(),
        fixture.facade.planning_authority_port.clone(),
        fixture.task_repository_port.clone(),
    );
    let reloaded = restarted_facade
        .load_draft_session(PlanningAdminDraftLoadRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::DirectionDetail,
            direction_id: Some("general-workstream".to_string()),
        })
        .expect("metadata-free reload should use the selected authoritative detail path");
    assert_eq!(reloaded.files.len(), 1);
    assert_eq!(reloaded.files[0].active_path, selected_path);

    let selected_body = "# General Direction\n\nOnly this document should change.\n";
    let (_, saved) = restarted_facade
        .save_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::DirectionDetail,
            direction_id: Some("general-workstream".to_string()),
            files: vec![PlanningAdminDraftFileUpdate {
                key: PlanningAdminFileKey::DirectionDetail,
                body: selected_body.to_string(),
            }],
        })
        .expect("metadata-free save should update only the selected detail document");
    let saved_staged = fixture
        .workspace_port
        .load_planning_draft_files(&fixture.workspace.path, &session.draft_name)
        .expect("saved direction draft should load");
    assert!(
        saved_staged
            .staged_files
            .iter()
            .any(|file| file.active_path == secondary_path && file.body == secondary_body)
    );

    let (promote_result, _) = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name,
            kind: PlanningAdminDraftKind::DirectionDetail,
            direction_id: Some("general-workstream".to_string()),
            files: saved
                .files
                .into_iter()
                .map(|file| PlanningAdminDraftFileUpdate {
                    key: file.key,
                    body: file.body,
                })
                .collect(),
        })
        .expect("selected direction detail should promote");
    assert_eq!(promote_result.promoted_file_count, 1);
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(&fixture.workspace.path, &selected_path)
            .expect("selected direction detail should load")
            .as_deref(),
        Some(selected_body)
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(&fixture.workspace.path, &secondary_path)
            .expect("secondary direction detail should load")
            .as_deref(),
        Some(secondary_body)
    );
}

#[test]
fn queue_idle_prompt_promote_rejects_stale_server_side_source_revision() {
    let fixture = TestAdminFixture::new_sqlite("admin-queue-idle-stale-revision");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::QueueIdlePrompt, None)
        .expect("queue-idle draft should open");
    let original_prompt = fixture
        .workspace_port
        .load_optional_planning_file(&fixture.workspace.path, DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH)
        .expect("active queue-idle prompt should load");
    let (source_revision, concurrent_revision) =
        commit_concurrent_direction_change(&fixture, "concurrent queue-idle change");

    let error = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name,
            kind: PlanningAdminDraftKind::QueueIdlePrompt,
            direction_id: None,
            files: vec![PlanningAdminDraftFileUpdate {
                key: PlanningAdminFileKey::QueueIdlePrompt,
                body: "# Queue Review\n\nMust not replace newer planning state.\n".to_string(),
            }],
        })
        .expect_err("stale queue-idle draft should not promote");

    assert_eq!(
        error.to_string(),
        format!(
            "planning authority changed from revision {source_revision} to {concurrent_revision}; reload and retry"
        )
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(
                &fixture.workspace.path,
                DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH,
            )
            .expect("active queue-idle prompt should remain readable"),
        original_prompt
    );
    assert_eq!(
        fixture
            .task_repository_port
            .load_direction_authority_snapshot(&fixture.workspace.path)
            .expect("direction authority should load")
            .expect("direction authority should remain present")
            .directions
            .directions[0]
            .summary,
        "concurrent queue-idle change"
    );
}

#[test]
fn direction_detail_promote_rejects_stale_server_side_source_revision() {
    let fixture = TestAdminFixture::new_sqlite("admin-direction-detail-stale-revision");
    let session = fixture
        .facade
        .create_draft_session(
            PlanningAdminDraftKind::DirectionDetail,
            Some("general-workstream"),
        )
        .expect("direction detail draft should open");
    let detail_path = session.files[0].active_path.clone();
    let original_detail = fixture
        .workspace_port
        .load_optional_planning_file(&fixture.workspace.path, &detail_path)
        .expect("active direction detail should load");
    let (source_revision, concurrent_revision) =
        commit_concurrent_direction_change(&fixture, "concurrent direction-detail change");

    let error = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name,
            kind: PlanningAdminDraftKind::DirectionDetail,
            direction_id: Some("general-workstream".to_string()),
            files: vec![PlanningAdminDraftFileUpdate {
                key: PlanningAdminFileKey::DirectionDetail,
                body: "# Direction Detail\n\nMust not replace newer planning state.\n".to_string(),
            }],
        })
        .expect_err("stale direction detail draft should not promote");

    assert_eq!(
        error.to_string(),
        format!(
            "planning authority changed from revision {source_revision} to {concurrent_revision}; reload and retry"
        )
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(&fixture.workspace.path, &detail_path)
            .expect("active direction detail should remain readable"),
        original_detail
    );
    assert_eq!(
        fixture
            .task_repository_port
            .load_direction_authority_snapshot(&fixture.workspace.path)
            .expect("direction authority should load")
            .expect("direction authority should remain present")
            .directions
            .directions[0]
            .summary,
        "concurrent direction-detail change"
    );
}

#[test]
fn specialized_promote_advances_server_revision_for_the_next_edit() {
    let fixture = TestAdminFixture::new_sqlite("admin-specialized-repeated-promote");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::QueueIdlePrompt, None)
        .expect("queue-idle draft should open");
    let draft_name = session.draft_name.clone();
    let source_revision = fixture
        .task_repository_port
        .load_task_authority_snapshot(&fixture.workspace.path)
        .expect("task authority should load")
        .expect("task authority should exist")
        .planning_revision;
    let mut first_files = session
        .files
        .into_iter()
        .map(|file| PlanningAdminDraftFileUpdate {
            key: file.key,
            body: file.body,
        })
        .collect::<Vec<_>>();
    first_files[0].body = "# Queue Review\n\nAdvance the atomic authority revision.\n".to_string();

    let (first_result, first_session) = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: draft_name.clone(),
            kind: PlanningAdminDraftKind::QueueIdlePrompt,
            direction_id: None,
            files: first_files,
        })
        .expect("first specialized promotion should succeed");
    let first_revision = first_result
        .committed_planning_revision
        .expect("successful promotion should report its committed revision");
    assert!(first_revision > source_revision);

    let (second_result, _) = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name,
            kind: PlanningAdminDraftKind::QueueIdlePrompt,
            direction_id: None,
            files: first_session
                .files
                .into_iter()
                .map(|file| PlanningAdminDraftFileUpdate {
                    key: file.key,
                    body: file.body,
                })
                .collect(),
        })
        .expect("next specialized promotion should use the advanced server revision");

    assert!(
        second_result
            .committed_planning_revision
            .is_some_and(|revision| revision >= first_revision)
    );
}

#[test]
fn specialized_promote_rejects_client_kind_that_bypasses_server_metadata() {
    let fixture = TestAdminFixture::new_sqlite("admin-specialized-metadata-required");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::QueueIdlePrompt, None)
        .expect("queue-idle draft should open");
    let original_result_output = fixture
        .workspace_port
        .load_optional_planning_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH)
        .expect("active result output should load");

    let error = fixture
        .facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name,
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
            files: vec![PlanningAdminDraftFileUpdate {
                key: PlanningAdminFileKey::ResultOutput,
                body: "# Result Output\n\nMust not bypass specialized draft guard.\n".to_string(),
            }],
        })
        .expect_err("client-provided draft kind must not bypass server metadata");

    assert_eq!(
        error.to_string(),
        "admin draft identity does not match its server-side stage metadata; create a new draft"
    );
    assert_eq!(
        fixture
            .workspace_port
            .load_optional_planning_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH)
            .expect("active result output should remain readable"),
        original_result_output
    );
}

#[test]
fn full_planning_draft_remains_readable_but_fails_closed_after_metadata_is_lost() {
    let fixture = TestAdminFixture::new_sqlite("admin-full-planning-metadata-lost");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::FullPlanning, None)
        .expect("full planning draft should open");
    let restarted_facade = PlanningAdminFacadeService::from_planning_with_authority(
        fixture.workspace.path.clone(),
        fixture.facade.planning.clone(),
        fixture.workspace_port.clone(),
        fixture.facade.planning_authority_port.clone(),
        fixture.task_repository_port.clone(),
    );

    let loaded = restarted_facade
        .load_draft_session(PlanningAdminDraftLoadRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
        })
        .expect("full planning draft should remain readable after restart");
    let (_, saved) = restarted_facade
        .save_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
            files: loaded
                .files
                .into_iter()
                .map(|file| PlanningAdminDraftFileUpdate {
                    key: file.key,
                    body: file.body,
                })
                .collect(),
        })
        .expect("full planning draft should remain saveable after restart");
    let error = restarted_facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::FullPlanning,
            direction_id: None,
            files: saved
                .files
                .into_iter()
                .map(|file| PlanningAdminDraftFileUpdate {
                    key: file.key,
                    body: file.body,
                })
                .collect(),
        })
        .expect_err("full planning draft without server metadata must fail closed");

    assert_eq!(
        error.to_string(),
        format!(
            "admin draft metadata is unavailable for `{}`; create a new draft",
            session.draft_name
        )
    );
}

#[test]
fn specialized_promote_fails_closed_after_server_metadata_is_lost() {
    let fixture = TestAdminFixture::new_sqlite("admin-specialized-metadata-lost");
    let session = fixture
        .facade
        .create_draft_session(PlanningAdminDraftKind::QueueIdlePrompt, None)
        .expect("queue-idle draft should open");
    let restarted_facade = PlanningAdminFacadeService::from_planning_with_authority(
        fixture.workspace.path.clone(),
        fixture.facade.planning.clone(),
        fixture.workspace_port.clone(),
        fixture.facade.planning_authority_port.clone(),
        fixture.task_repository_port.clone(),
    );
    let loaded = restarted_facade
        .load_draft_session(PlanningAdminDraftLoadRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::QueueIdlePrompt,
            direction_id: None,
        })
        .expect("specialized draft should remain readable after metadata loss");
    let (_, saved) = restarted_facade
        .save_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::QueueIdlePrompt,
            direction_id: None,
            files: loaded
                .files
                .into_iter()
                .map(|file| PlanningAdminDraftFileUpdate {
                    key: file.key,
                    body: file.body,
                })
                .collect(),
        })
        .expect("specialized draft should remain saveable after metadata loss");

    let error = restarted_facade
        .promote_draft(PlanningAdminDraftMutationRequest {
            draft_name: session.draft_name.clone(),
            kind: PlanningAdminDraftKind::QueueIdlePrompt,
            direction_id: None,
            files: saved
                .files
                .into_iter()
                .map(|file| PlanningAdminDraftFileUpdate {
                    key: file.key,
                    body: file.body,
                })
                .collect(),
        })
        .expect_err("specialized draft without server metadata must fail closed");

    assert_eq!(
        error.to_string(),
        format!(
            "admin draft metadata is unavailable for `{}`; create a new draft",
            session.draft_name
        )
    );
}

#[test]
fn invalid_session_view_suppresses_queue_preview_and_keeps_editor_body_visible() {
    let fixture = TestAdminFixture::new("admin-invalid-session-view");
    fixture
        .facade
        .ensure_default_authority()
        .expect("authority seed should be available before draft validation");
    let loaded = PlanningDraftLoadRecord {
        draft_name: "invalid-result-output-draft".to_string(),
        draft_directory: "drafts/invalid-result-output-draft".to_string(),
        staged_files: vec![PlanningDraftLoadFileRecord {
            active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
            staged_path: "drafts/invalid-result-output-draft/result-output.md".to_string(),
            body: "not a heading".to_string(),
        }],
    };

    let session = fixture
        .facade
        .build_session_view(PlanningAdminDraftKind::FullPlanning, None, loaded)
        .expect("invalid draft should still build a session view");

    assert_eq!(session.files.len(), 1);
    assert_eq!(session.files[0].body, "not a heading");
    assert!(!session.validation.is_valid);
    assert!(session.validation.error_count > 0);
    assert!(session.queue_preview.is_none());
}

#[test]
fn session_view_requires_effective_result_output_for_validation() {
    let fixture = TestAdminFixture::new("admin-missing-result-output");
    fixture
        .facade
        .ensure_default_authority()
        .expect("authority seed should be available before draft validation");
    fixture
        .workspace_port
        .replace_planning_workspace_file(&fixture.workspace.path, RESULT_OUTPUT_FILE_PATH, None)
        .expect("active result output should be removable for missing-core test");
    let loaded = PlanningDraftLoadRecord {
        draft_name: "draft-without-result-output".to_string(),
        draft_directory: "drafts/draft-without-result-output".to_string(),
        staged_files: Vec::new(),
    };

    let error = fixture
        .facade
        .build_session_view(PlanningAdminDraftKind::FullPlanning, None, loaded)
        .expect_err("session without result output should fail");

    assert_eq!(
        error.to_string(),
        format!(
            "draft is missing required result output content at {}",
            RESULT_OUTPUT_FILE_PATH
        )
    );
}

fn commit_concurrent_direction_change(fixture: &TestAdminFixture, summary: &str) -> (i64, i64) {
    let mut snapshot = fixture
        .task_repository_port
        .load_direction_authority_snapshot(&fixture.workspace.path)
        .expect("direction authority should load")
        .expect("direction authority should be present");
    let source_revision = snapshot.planning_revision;
    snapshot.directions.directions[0].summary = summary.to_string();
    let concurrent_revision = match fixture
        .task_repository_port
        .commit_direction_authority_snapshot(
            &fixture.workspace.path,
            PlanningDirectionAuthorityCommit {
                observed_planning_revision: Some(source_revision),
                directions: &snapshot.directions,
                authority_mutation_owner_token: None,
            },
        )
        .expect("concurrent direction mutation should commit")
    {
        PlanningTaskAuthorityCommitResult::Committed {
            planning_revision, ..
        } => planning_revision,
        conflict => panic!("unexpected concurrent direction conflict: {conflict:?}"),
    };
    (source_revision, concurrent_revision)
}

struct TestAdminFixture {
    workspace: TempPlanningWorkspace,
    facade: PlanningAdminFacadeService,
    workspace_port: Arc<dyn PlanningWorkspacePort>,
    task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
}

impl TestAdminFixture {
    fn new(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new(prefix);
        let workspace_port: Arc<dyn PlanningWorkspacePort> =
            Arc::new(FilesystemPlanningWorkspaceAdapter::new());
        let authority_port = Arc::new(NoopPlanningAuthorityPort::default());
        let task_repository_port = Arc::new(NoopPlanningTaskRepositoryPort);
        let planning = PlanningServices::from_ports(
            workspace_port.clone(),
            authority_port.clone(),
            task_repository_port.clone(),
            Arc::new(NoopPlanningWorkerPort),
        );
        let facade = PlanningAdminFacadeService::from_planning_with_authority(
            workspace.path.clone(),
            planning,
            workspace_port.clone(),
            authority_port,
            task_repository_port.clone(),
        );
        Self {
            workspace,
            facade,
            workspace_port,
            task_repository_port,
        }
    }

    fn new_sqlite(prefix: &str) -> Self {
        let workspace = TempPlanningWorkspace::new_git(prefix);
        let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
        let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
            FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
        );
        let authority_port: Arc<dyn PlanningAuthorityPort> = sqlite.clone();
        let task_repository_port: Arc<dyn PlanningTaskRepositoryPort> = sqlite;
        let planning = PlanningServices::from_ports(
            workspace_port.clone(),
            authority_port.clone(),
            task_repository_port.clone(),
            Arc::new(NoopPlanningWorkerPort),
        );
        let facade = PlanningAdminFacadeService::from_planning_with_authority(
            workspace.path.clone(),
            planning,
            workspace_port.clone(),
            authority_port,
            task_repository_port.clone(),
        );
        Self {
            workspace,
            facade,
            workspace_port,
            task_repository_port,
        }
    }
}

struct TempPlanningWorkspace {
    path: String,
}

impl TempPlanningWorkspace {
    fn new(prefix: &str) -> Self {
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"));
        fs::create_dir_all(&path).expect("temp planning workspace should be created");
        Self {
            path: path.display().to_string(),
        }
    }

    fn new_git(prefix: &str) -> Self {
        let workspace = Self::new(prefix);
        let status = crate::test_utils::git_command()
            .args(["init", "--quiet", workspace.path.as_str()])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");
        workspace
    }
}

impl Drop for TempPlanningWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
