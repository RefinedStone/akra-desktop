/*
 * directions supporting_files helper는 direction authority 자체가 아니라 그 authority가 참조하는 보조
 * markdown 파일을 다룬다. direction detail doc과 queue-idle prompt는 worker prompt와 validation에서
 * 함께 읽히므로, authoring/admin draft 흐름이 같은 path mutation 규칙을 쓰도록 이 작은 service helper에 모아 둔다.
 */
use std::collections::BTreeSet;

use anyhow::{Result, anyhow};

use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
use crate::application::service::planning::shared::planning_paths::is_valid_planning_markdown_path;
use crate::domain::planning::{
    DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH, DirectionCatalogDocument, DirectionDefinition,
    PLANNING_DIRECTION_DOCS_DIRECTORY, PLANNING_PROMPTS_DIRECTORY,
    default_direction_detail_doc_path,
};

// TOML/string field에서 공백뿐인 값을 "없음"으로 다루는 공통 guard다.
pub(super) fn trimmed_non_empty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

/*
 * detail doc 생성/repair는 markdown 파일만 만드는 것으로 끝나지 않는다. direction catalog의 해당
 * direction에도 새 path를 기록해야 validation, runtime prompt fragment, admin overview가 같은 supporting
 * file을 찾을 수 있다.
 */
pub(super) fn set_direction_detail_doc_path(
    directions: &mut DirectionCatalogDocument,
    direction_id: &str,
    detail_doc_path: &str,
) -> Result<()> {
    let Some(direction) = directions
        .directions
        .iter_mut()
        .find(|direction| direction.id.trim() == direction_id.trim())
    else {
        return Err(anyhow!("unknown direction id: {}", direction_id.trim()));
    };
    direction.detail_doc_path = detail_doc_path.to_string();
    Ok(())
}

/*
 * queue-idle prompt path는 direction별 값이 아니라 catalog-level queue_idle 설정이다. authoring init,
 * reset, directions maintenance가 이 setter를 거치면 queue-idle review prompt 위치가 validation과
 * runtime prompt assembly에서 같은 source of truth로 읽힌다.
 */
pub(super) fn set_queue_idle_prompt_path(
    directions: &mut DirectionCatalogDocument,
    prompt_path: &str,
) {
    directions.queue_idle.prompt_path = prompt_path.to_string();
}

/// direction의 detail doc 편집기가 여는 path이다.
pub(crate) fn detail_doc_editor_path(
    workspace: &dyn PlanningWorkspacePort,
    workspace_dir: &str,
    direction: &DirectionDefinition,
) -> String {
    usable_configured_path(
        workspace,
        workspace_dir,
        &direction.detail_doc_path,
        PLANNING_DIRECTION_DOCS_DIRECTORY,
    )
    .unwrap_or_else(|| default_direction_detail_doc_path(direction.id.trim()))
}

/// queue-idle prompt 편집기가 여는 path이다.
pub(crate) fn queue_idle_prompt_editor_path(
    workspace: &dyn PlanningWorkspacePort,
    workspace_dir: &str,
    directions: &DirectionCatalogDocument,
) -> String {
    usable_configured_path(
        workspace,
        workspace_dir,
        &directions.queue_idle.prompt_path,
        PLANNING_PROMPTS_DIRECTORY,
    )
    .unwrap_or_else(|| DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string())
}

// valid configured path는 file이 없어도 보존한다. invalid하거나 읽기가 실패하는 path만 기본 path로 바꾼다.
fn usable_configured_path(
    workspace: &dyn PlanningWorkspacePort,
    workspace_dir: &str,
    configured_path: &str,
    required_prefix: &str,
) -> Option<String> {
    trimmed_non_empty(configured_path)
        .filter(|path| is_valid_planning_markdown_path(path, required_prefix))
        .filter(|path| {
            workspace
                .load_optional_planning_file(workspace_dir, path)
                .is_ok()
        })
        .map(str::to_string)
}

/// 편집한 문서의 path를 catalog에 적는다. draft를 만들 때는 authority를 바꾸지 않으므로, validation과 promotion이
/// 이 함수로 문서와 path를 함께 본다.
pub(crate) fn map_edited_documents(
    workspace: &dyn PlanningWorkspacePort,
    workspace_dir: &str,
    directions: &mut DirectionCatalogDocument,
    edited_active_paths: &BTreeSet<String>,
) {
    let prompt_path = queue_idle_prompt_editor_path(workspace, workspace_dir, directions);
    if edited_active_paths.contains(&prompt_path) {
        directions.queue_idle.prompt_path = prompt_path;
    }
    for direction in &mut directions.directions {
        let detail_doc_path = detail_doc_editor_path(workspace, workspace_dir, direction);
        if edited_active_paths.contains(&detail_doc_path) {
            direction.detail_doc_path = detail_doc_path;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{set_direction_detail_doc_path, set_queue_idle_prompt_path, trimmed_non_empty};
    use crate::domain::planning::{
        DirectionCatalogDocument, DirectionDefinition, DirectionState, PLANNING_FORMAT_VERSION,
        QueueIdleConfig,
    };

    fn directions() -> DirectionCatalogDocument {
        DirectionCatalogDocument {
            version: PLANNING_FORMAT_VERSION,
            queue_idle: QueueIdleConfig::default(),
            directions: vec![DirectionDefinition {
                id: "general-workstream".to_string(),
                title: "General".to_string(),
                summary: "General planning work.".to_string(),
                success_criteria: vec!["done".to_string()],
                scope_hints: Vec::new(),
                detail_doc_path: String::new(),
                state: DirectionState::Active,
            }],
        }
    }

    #[test]
    fn supporting_file_helpers_trim_update_and_report_unknown_direction() {
        assert_eq!(trimmed_non_empty(" detail.md "), Some("detail.md"));
        assert_eq!(trimmed_non_empty(" \n\t "), None);

        let mut directions = directions();
        set_queue_idle_prompt_path(&mut directions, "prompts/queue-idle.md");
        assert_eq!(
            directions.queue_idle.prompt_path,
            "prompts/queue-idle.md".to_string()
        );

        let error = set_direction_detail_doc_path(
            &mut directions,
            "missing-workstream",
            "directions/missing.md",
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "unknown direction id: missing-workstream"
        );

        set_direction_detail_doc_path(
            &mut directions,
            " general-workstream ",
            "directions/general.md",
        )
        .expect("known direction should update");
        assert_eq!(
            directions.directions[0].detail_doc_path,
            "directions/general.md".to_string()
        );
    }
}
