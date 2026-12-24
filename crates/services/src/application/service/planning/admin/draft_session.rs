use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow};
use chrono::Utc;

use super::facade::PlanningAdminDraftStageMetadata;
use super::projection::{map_queue_preview, map_validation_report};
use super::{
    PlanningAdminDraftFileView, PlanningAdminDraftKind, PlanningAdminDraftLoadRequest,
    PlanningAdminDraftMutationRequest, PlanningAdminFacadeService, PlanningAdminFileKey,
    PlanningAdminQueuePreview, PlanningAdminSessionView, PlanningAdminValidationView,
};
use crate::application::port::inbound::planning_admin_port::PlanningAdminDraftPromotionOutcome;
use crate::application::port::inbound::stored_command_port::StoredCommand;
use crate::application::port::outbound::planning_workspace_port::{
    PlanningDraftFileRecord, PlanningDraftLoadRecord,
};
#[cfg(test)]
use crate::application::service::planning::DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH;
use crate::application::service::planning::authoring::directions::supporting_files::{
    detail_doc_editor_path, map_edited_documents, queue_idle_prompt_editor_path,
};
use crate::application::service::planning::{
    PlanningDraftEditorFile, PlanningDraftPromoteResult, PlanningDraftSaveResult,
    RESULT_OUTPUT_FILE_PATH, validate_planning_draft_name,
};
use crate::domain::planning::{
    DirectionCatalogDocument, PlanningFileKind, PlanningMutationRefusal, PlanningWorkspaceFiles,
};

/*
 * draft session은 admin editor의 isolation layer다. operator가 result-output, queue-idle prompt, direction
 * detail을 고치는 동안 active planning file은 그대로 두고 staged copy만 수정한다. 이 파일의 핵심 책임은
 * "어떤 active path가 어떤 editor surface에 보이는가", "staged content와 current authority를 어떻게 합쳐
 * validation하는가", "promote 전에 queue preview를 얼마나 신뢰할 수 있는가"를 한 경계에서 유지하는 것이다.
 */
impl PlanningAdminFacadeService {
    pub fn create_draft_session(
        &self,
        kind: PlanningAdminDraftKind,
        direction_id: Option<&str>,
    ) -> Result<PlanningAdminSessionView> {
        if kind == PlanningAdminDraftKind::DirectionDetail && direction_id.is_none() {
            return Err(anyhow!("direction detail drafts require direction_id"));
        }
        self.require_atomic_draft_editor()?;
        // draft kind마다 staging source가 다르다. full planning은 현재 accepted support files를 모아 수동 editor
        // draft를 만들고, queue-idle/detail draft는 workspace use case가 알고 있는 전용 staging workflow를 호출한다.
        // facade는 workflow 선택 뒤 공통 session view를 다시 로드해 모든 draft kind가 같은 응답 구조를 갖게 한다.
        let (draft_name, source_planning_revision, editable_active_paths) = match kind {
            PlanningAdminDraftKind::FullPlanning => {
                let (draft_name, source_planning_revision) =
                    self.stage_active_manual_editor_draft()?;
                (
                    draft_name,
                    source_planning_revision,
                    BTreeSet::from([RESULT_OUTPUT_FILE_PATH.to_string()]),
                )
            }
            PlanningAdminDraftKind::QueueIdlePrompt => {
                let session = self
                    .planning
                    .workspace
                    .stage_queue_idle_prompt_editor_session(self.workspace_dir.as_str())?;
                let editable_active_paths = session
                    .editable_files
                    .iter()
                    .map(|file| file.active_path.clone())
                    .collect();
                (
                    session.draft_name,
                    session.source_planning_revision.ok_or_else(|| {
                        anyhow!("queue-idle prompt draft source revision is unavailable")
                    })?,
                    editable_active_paths,
                )
            }
            PlanningAdminDraftKind::DirectionDetail => {
                let session = self.planning.workspace.stage_detail_doc_editor_session(
                    self.workspace_dir.as_str(),
                    direction_id
                        .ok_or_else(|| anyhow!("direction detail drafts require direction_id"))?,
                )?;
                let editable_active_paths = session
                    .editable_files
                    .iter()
                    .map(|file| file.active_path.clone())
                    .collect();
                (
                    session.draft_name,
                    session.source_planning_revision.ok_or_else(|| {
                        anyhow!("direction detail draft source revision is unavailable")
                    })?,
                    editable_active_paths,
                )
            }
        };
        self.remember_draft_stage_metadata(
            &draft_name,
            kind,
            direction_id,
            source_planning_revision,
            editable_active_paths,
        )?;
        self.load_draft_session(PlanningAdminDraftLoadRequest {
            draft_name,
            kind,
            direction_id: direction_id.map(str::to_string),
        })
    }
    fn require_atomic_draft_editor(&self) -> Result<()> {
        if self
            .planning_workspace_port
            .uses_repo_scoped_authority(self.workspace_dir.as_str())
            && self
                .planning_authority_port
                .supports_atomic_planning_authority_documents()
        {
            return Ok(());
        }
        Err(anyhow!(
            "planning maintenance editors require the atomic workspace authority"
        ))
    }
    pub fn load_draft_session(
        &self,
        request: PlanningAdminDraftLoadRequest,
    ) -> Result<PlanningAdminSessionView> {
        ensure_valid_draft_name(&request.draft_name)?;
        // draft load도 default authority를 먼저 보장한다. editor가 단순히 staged file을 여는 작업처럼 보여도
        // session view에는 validation과 queue preview가 포함되므로 half-initialized workspace를 기준으로 계산하면 안 된다.
        self.ensure_default_authority()?;
        let loaded = self
            .planning_workspace_port
            .load_planning_draft_files(self.workspace_dir.as_str(), &request.draft_name)?;
        self.build_session_view(request.kind, request.direction_id, loaded)
    }
    pub fn save_draft(
        &self,
        request: PlanningAdminDraftMutationRequest,
    ) -> Result<(PlanningDraftSaveResult, PlanningAdminSessionView)> {
        ensure_valid_draft_name(&request.draft_name)?;
        // save는 현재 editor surface에 보이는 file만 저장한다. draft directory 안에 다른 staged artifact가 있더라도
        // specialized editor가 숨겨진 파일을 body 없음으로 덮어쓰지 않게 visible-file resolution을 먼저 수행한다.
        let visible_files = self.resolve_mutated_visible_files(&request)?;
        let result = self.planning.workspace.save_draft_editor_files(
            self.workspace_dir.as_str(),
            &request.draft_name,
            &visible_files,
        )?;
        let session = self.load_draft_session(PlanningAdminDraftLoadRequest {
            draft_name: request.draft_name,
            kind: request.kind,
            direction_id: request.direction_id,
        })?;
        Ok((result, session))
    }
    pub fn promote_draft(
        &self,
        request: PlanningAdminDraftMutationRequest,
    ) -> Result<(PlanningDraftPromoteResult, PlanningAdminSessionView)> {
        ensure_valid_draft_name(&request.draft_name)?;
        let metadata = self.require_draft_stage_metadata(
            &request.draft_name,
            request.kind,
            request.direction_id.as_deref(),
        )?;
        // promote도 save와 같은 visible-file resolution을 사용한다. 저장과 승격이 서로 다른 file selection 정책을
        // 가지면 "저장은 되었지만 promote 때 다른 파일이 반영되는" 위험이 생기므로 두 경로를 같은 helper에 묶는다.
        let visible_files = self.resolve_mutated_visible_files(&request)?;
        let source_planning_revision = metadata.source_planning_revision;
        let result = self
            .planning
            .workspace
            .promote_draft_editor_files_at_revision(
                self.workspace_dir.as_str(),
                &request.draft_name,
                &visible_files,
                source_planning_revision,
            )?;
        if let Some(committed_planning_revision) = result.committed_planning_revision {
            self.advance_draft_stage_revision(
                &request.draft_name,
                source_planning_revision,
                committed_planning_revision,
            )?;
        }
        let session = self.load_draft_session(PlanningAdminDraftLoadRequest {
            draft_name: request.draft_name,
            kind: request.kind,
            direction_id: request.direction_id,
        })?;
        Ok((result, session))
    }
    /*
     * 커널 명령으로 가는 승격의 앞 절반이다 (plan 18 K4-9d-5). admin 의 메모리에서 초안을 만든 때의 revision 을 찾고,
     * 화면의 글을 초안에 저장하고, 보낼 명령을 만든다. 초안의 저장은 편집이므로 직접 한다 (설계 §3.4).
     */
    pub fn stored_draft_promote_command(
        &self,
        request: &PlanningAdminDraftMutationRequest,
    ) -> Result<StoredCommand> {
        ensure_valid_draft_name(&request.draft_name)?;
        let metadata = self.require_draft_stage_metadata(
            &request.draft_name,
            request.kind,
            request.direction_id.as_deref(),
        )?;
        let visible_files = self.resolve_mutated_visible_files(request)?;
        self.planning.workspace.save_draft_editor_files(
            self.workspace_dir.as_str(),
            &request.draft_name,
            &visible_files,
        )?;
        Ok(StoredCommand::PromoteDraft {
            draft_name: request.draft_name.clone(),
            kind: request.kind,
            direction_id: request.direction_id.clone(),
            expected_planning_revision: metadata.source_planning_revision,
        })
    }

    /*
     * 저장 명령 `promote_draft` 의 실행이다. 실행기는 admin 의 메모리를 볼 수 없으므로 초안의 종류와 revision 을 입력으로
     * 받는다 (Q-9d-3). 저장된 초안의 글을 그대로 올린다. 낡은 revision 은 `planning_revision_stale` 로 거절된다.
     */
    pub fn promote_operator_draft(
        &self,
        draft_name: &str,
        kind: PlanningAdminDraftKind,
        direction_id: Option<&str>,
        expected_planning_revision: i64,
    ) -> Result<PlanningDraftPromoteResult> {
        // 파일을 고르려면 지금의 방향 목록을 읽는다. 그 방향이 그 사이에 지워졌을 수 있으므로 revision 을 먼저 견준다.
        if let Some(current) = self
            .load_operator_planning_documents()?
            .observed_planning_revision
            && current != expected_planning_revision
        {
            return Err(PlanningMutationRefusal::revision_stale(
                format!(
                    "planning authority changed from revision {expected_planning_revision} to {current}; reload and retry"
                ),
                current,
            )
            .into());
        }
        let request = PlanningAdminDraftMutationRequest {
            draft_name: draft_name.to_string(),
            kind,
            direction_id: direction_id.map(str::to_string),
            files: Vec::new(),
        };
        let visible_files = self.resolve_mutated_visible_files(&request)?;
        self.planning
            .workspace
            .promote_draft_editor_files_at_revision(
                self.workspace_dir.as_str(),
                draft_name,
                &visible_files,
                expected_planning_revision,
            )
    }

    /// 커널 명령으로 간 승격의 뒤 절반이다. admin 의 메모리를 새 revision 으로 옮기고 초안 화면을 다시 읽는다.
    pub fn draft_promotion_outcome(
        &self,
        request: PlanningAdminDraftMutationRequest,
        expected_planning_revision: i64,
        promoted_file_count: usize,
        is_valid: bool,
        planning_revision: Option<i64>,
    ) -> Result<PlanningAdminDraftPromotionOutcome> {
        if let Some(planning_revision) = planning_revision {
            self.advance_draft_stage_revision(
                &request.draft_name,
                expected_planning_revision,
                planning_revision,
            )?;
        }
        Ok(PlanningAdminDraftPromotionOutcome {
            promoted_file_count,
            is_valid,
            session: self.load_draft_session(PlanningAdminDraftLoadRequest {
                draft_name: request.draft_name,
                kind: request.kind,
                direction_id: request.direction_id,
            })?,
        })
    }

    fn remember_draft_stage_metadata(
        &self,
        draft_name: &str,
        kind: PlanningAdminDraftKind,
        direction_id: Option<&str>,
        source_planning_revision: i64,
        editable_active_paths: BTreeSet<String>,
    ) -> Result<()> {
        let metadata = PlanningAdminDraftStageMetadata {
            kind,
            direction_id: direction_id.map(str::to_string),
            source_planning_revision,
            editable_active_paths,
        };
        self.draft_stage_metadata
            .lock()
            .map_err(|_| anyhow!("admin draft metadata store is unavailable"))?
            .insert(draft_name.to_string(), metadata);
        Ok(())
    }
    fn require_draft_stage_metadata(
        &self,
        draft_name: &str,
        kind: PlanningAdminDraftKind,
        direction_id: Option<&str>,
    ) -> Result<PlanningAdminDraftStageMetadata> {
        let metadata = self.load_draft_stage_metadata(draft_name)?.ok_or_else(|| {
            anyhow!("admin draft metadata is unavailable for `{draft_name}`; create a new draft")
        })?;
        Self::ensure_draft_stage_identity(&metadata, kind, direction_id)?;
        Ok(metadata)
    }
    fn load_draft_stage_metadata(
        &self,
        draft_name: &str,
    ) -> Result<Option<PlanningAdminDraftStageMetadata>> {
        Ok(self
            .draft_stage_metadata
            .lock()
            .map_err(|_| anyhow!("admin draft metadata store is unavailable"))?
            .get(draft_name)
            .cloned())
    }
    fn ensure_draft_stage_identity(
        metadata: &PlanningAdminDraftStageMetadata,
        kind: PlanningAdminDraftKind,
        direction_id: Option<&str>,
    ) -> Result<()> {
        if metadata.kind != kind || metadata.direction_id.as_deref() != direction_id {
            return Err(anyhow!(
                "admin draft identity does not match its server-side stage metadata; create a new draft"
            ));
        }
        Ok(())
    }
    fn resolve_editable_active_paths(
        &self,
        draft_name: &str,
        kind: PlanningAdminDraftKind,
        direction_id: Option<&str>,
    ) -> Result<BTreeSet<String>> {
        if let Some(metadata) = self.load_draft_stage_metadata(draft_name)? {
            Self::ensure_draft_stage_identity(&metadata, kind, direction_id)?;
            return Ok(metadata.editable_active_paths);
        }
        match kind {
            PlanningAdminDraftKind::FullPlanning => {
                Ok(BTreeSet::from([RESULT_OUTPUT_FILE_PATH.to_string()]))
            }
            PlanningAdminDraftKind::QueueIdlePrompt => {
                let directions = self.load_current_direction_catalog()?;
                Ok(BTreeSet::from([queue_idle_prompt_editor_path(
                    self.planning_workspace_port.as_ref(),
                    self.workspace_dir.as_str(),
                    &directions,
                )]))
            }
            PlanningAdminDraftKind::DirectionDetail => {
                let direction_id = direction_id
                    .ok_or_else(|| anyhow!("direction detail drafts require direction_id"))?
                    .trim();
                let directions = self.load_current_direction_catalog()?;
                let direction = directions
                    .directions
                    .iter()
                    .find(|direction| direction.id.trim() == direction_id)
                    .ok_or_else(|| anyhow!("unknown direction id: {direction_id}"))?;
                Ok(BTreeSet::from([detail_doc_editor_path(
                    self.planning_workspace_port.as_ref(),
                    self.workspace_dir.as_str(),
                    direction,
                )]))
            }
        }
    }
    fn load_current_direction_catalog(&self) -> Result<DirectionCatalogDocument> {
        self.planning_task_repository_port
            .load_direction_authority_snapshot(self.workspace_dir.as_str())?
            .map(|snapshot| snapshot.directions)
            .ok_or_else(|| anyhow!("default planning authority seed did not provide directions"))
    }
    fn advance_draft_stage_revision(
        &self,
        draft_name: &str,
        source_planning_revision: i64,
        committed_planning_revision: i64,
    ) -> Result<()> {
        let mut metadata_by_draft = self
            .draft_stage_metadata
            .lock()
            .map_err(|_| anyhow!("admin draft metadata store is unavailable"))?;
        let metadata = metadata_by_draft.get_mut(draft_name).ok_or_else(|| {
            anyhow!("admin draft metadata is unavailable for `{draft_name}`; create a new draft")
        })?;
        if metadata.source_planning_revision != source_planning_revision {
            return Err(anyhow!(
                "admin draft source planning revision changed while promotion completed; reload and retry"
            ));
        }
        metadata.source_planning_revision = committed_planning_revision;
        Ok(())
    }
    pub(super) fn resolve_mutated_visible_files(
        &self,
        request: &PlanningAdminDraftMutationRequest,
    ) -> Result<Vec<PlanningDraftEditorFile>> {
        ensure_valid_draft_name(&request.draft_name)?;
        // posted editor body와 storage의 staged record를 병합한다. request는 key/body만 알고 있고 active/staged path
        // pairing은 workspace storage가 authority이므로, path는 loaded record에서 보존하고 body만 request 값으로 교체한다.
        let loaded = self
            .planning_workspace_port
            .load_planning_draft_files(self.workspace_dir.as_str(), &request.draft_name)?;
        let editable_active_paths = self.resolve_editable_active_paths(
            &request.draft_name,
            request.kind,
            request.direction_id.as_deref(),
        )?;
        let update_map = request
            .files
            .iter()
            .map(|update| (update.key, update.body.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut files = Vec::with_capacity(loaded.staged_files.len());
        for file in loaded.staged_files {
            if !editable_active_paths.contains(&file.active_path) {
                continue;
            }
            let key = file_key_for_kind(request.kind);
            files.push(PlanningDraftEditorFile {
                active_path: file.active_path,
                staged_path: file.staged_path,
                body: update_map.get(&key).cloned().unwrap_or(file.body),
            });
        }
        Ok(files)
    }
    pub fn build_session_view(
        &self,
        kind: PlanningAdminDraftKind,
        direction_id: Option<String>,
        loaded: PlanningDraftLoadRecord,
    ) -> Result<PlanningAdminSessionView> {
        // session rendering은 staged files를 selected surface에 맞게 filter한 뒤, 같은 staged content로 계산한
        // validation/queue preview를 붙인다. editor가 보고 있는 body와 validation이 서로 다른 source에서 나오면
        // promote 전 판단이 불가능해진다.
        let editable_active_paths =
            self.resolve_editable_active_paths(&loaded.draft_name, kind, direction_id.as_deref())?;
        let validation = self.validate_loaded_draft(&loaded, &editable_active_paths)?;
        let files = loaded
            .staged_files
            .into_iter()
            .filter(|file| editable_active_paths.contains(&file.active_path))
            .map(|file| {
                let key = file_key_for_kind(kind);
                PlanningAdminDraftFileView {
                    key,
                    label: key.label().to_string(),
                    active_path: file.active_path,
                    editor_language: key.editor_language().to_string(),
                    body: file.body,
                }
            })
            .collect::<Vec<_>>();
        Ok(PlanningAdminSessionView {
            kind,
            direction_id,
            draft_name: loaded.draft_name,
            draft_directory: loaded.draft_directory,
            editor_heading: kind.editor_heading().to_string(),
            return_path: kind.return_path().to_string(),
            files,
            validation: validation.validation,
            queue_preview: validation.queue_preview,
        })
    }
    fn validate_loaded_draft(
        &self,
        loaded: &PlanningDraftLoadRecord,
        editable_active_paths: &BTreeSet<String>,
    ) -> Result<PlanningAdminDraftValidationSnapshot> {
        // validation은 staged edit와 current authority를 합성한다. direction/task authority는 DB snapshot이 원천이고,
        // result_output은 staged body가 있으면 그것을 우선한다. 이 조합 덕분에 prompt/detail만 편집하는 draft도
        // 전체 planning workspace 관점의 validation 결과를 받을 수 있다.
        let staged_files = loaded
            .staged_files
            .iter()
            .map(|file| (file.active_path.as_str(), file.body.as_str()))
            .collect::<BTreeMap<_, _>>();
        let mut directions = self.load_current_direction_catalog()?;
        map_edited_documents(
            self.planning_workspace_port.as_ref(),
            self.workspace_dir.as_str(),
            &mut directions,
            editable_active_paths,
        );
        let task_authority_json = self
            .planning_task_repository_port
            .load_task_authority_snapshot(self.workspace_dir.as_str())?
            .map(|snapshot| serde_json::to_string(&snapshot.task_authority))
            .transpose()?
            .unwrap_or_else(|| "{\"version\":1,\"tasks\":[]}".to_string());
        let result_output_markdown = self.load_effective_draft_body(
            &staged_files,
            RESULT_OUTPUT_FILE_PATH,
            PlanningFileKind::ResultOutput,
        )?;
        let mut result =
            self.planning_validation_service
                .validate_workspace_files(PlanningWorkspaceFiles {
                    directions: &directions,
                    task_authority_json: &task_authority_json,
                    result_output_markdown: &result_output_markdown,
                });
        if let Some(directions) = result.directions.as_ref() {
            // supporting file validation은 staged file을 먼저 보고, 없을 때 active workspace file로 fallback한다.
            // draft가 detail document를 새로 만들거나 고치는 중이면 active file만 검사해서는 promote 전에 오류가
            // 사라졌는지 확인할 수 없다.
            self.planning_validation_service
                .validate_direction_supporting_files(
                    directions,
                    |path| {
                        staged_files.contains_key(path)
                            || self
                                .planning_workspace_port
                                .load_optional_planning_file(self.workspace_dir.as_str(), path)
                                .ok()
                                .flatten()
                                .is_some()
                    },
                    &mut result.report,
                );
        }
        let queue_preview = if result.report.is_valid() {
            // queue preview는 intentionally best-effort다. validation이 실패한 draft에서는 queue build 오류를 덧씌우지
            // 않고 validation issue를 먼저 보여준다. 유효한 draft에서만 projection을 시도해 promote 후 queue 모습을
            // 참고 정보로 제공한다.
            match (result.directions.as_ref(), result.task_authority.as_ref()) {
                (Some(directions), Some(task_authority)) => self
                    .priority_queue_service
                    .build_projection(directions, task_authority)
                    .ok()
                    .map(|projection| map_queue_preview(&projection)),
                _ => None,
            }
        } else {
            None
        };
        Ok(PlanningAdminDraftValidationSnapshot {
            validation: map_validation_report(&result.report),
            queue_preview,
        })
    }
    fn load_effective_draft_body<'a>(
        &self,
        staged_files: &BTreeMap<&'a str, &'a str>,
        path: &'static str,
        file_kind: PlanningFileKind,
    ) -> Result<String> {
        // core file은 staged content를 우선하지만 없으면 active workspace content로 fallback한다. queue-idle/detail처럼
        // 좁은 editor도 result-output을 포함한 전체 workspace validation을 받아야 하기 때문이다.
        if let Some(body) = staged_files.get(path) {
            return Ok((*body).to_string());
        }
        self.planning_workspace_port
            .load_optional_planning_file(self.workspace_dir.as_str(), path)?
            .ok_or_else(|| missing_core_draft_file_error(path, file_kind))
    }
    pub fn stage_active_manual_editor_draft(&self) -> Result<(String, i64)> {
        // full planning draft는 result_output과 direction authority가 현재 참조하는 supporting prompt/detail file을
        // 함께 stage한다. manual editor가 accepted planning context 전체를 한 draft에서 점검할 수 있게 하는 경로다.
        self.ensure_default_authority()?;
        let direction_snapshot = self
            .planning_task_repository_port
            .load_direction_authority_snapshot(self.workspace_dir.as_str())?
            .ok_or_else(|| anyhow!("default planning authority seed did not provide directions"))?;
        let source_planning_revision = direction_snapshot.planning_revision;
        let directions = direction_snapshot.directions;
        let result_output_markdown = self
            .planning_workspace_port
            .load_optional_planning_file(self.workspace_dir.as_str(), RESULT_OUTPUT_FILE_PATH)?
            .ok_or_else(|| {
                anyhow!("default planning authority seed did not provide result output")
            })?;
        let mut files = vec![PlanningDraftFileRecord {
            active_path: RESULT_OUTPUT_FILE_PATH.to_string(),
            body: result_output_markdown,
        }];
        let supporting_paths = collect_direction_supporting_paths(&directions);
        for path in supporting_paths {
            // 참조는 되어 있지만 아직 active file이 없는 supporting path는 stage하지 않는다. validation 단계에서 missing
            // issue로 보고되며, draft directory에 빈 파일을 몰래 만들어 accepted state와 다른 의미를 부여하지 않는다.
            if let Some(body) = self
                .planning_workspace_port
                .load_optional_planning_file(self.workspace_dir.as_str(), &path)?
            {
                files.push(PlanningDraftFileRecord {
                    active_path: path,
                    body,
                });
            }
        }
        let now = Utc::now();
        let draft_name = format!(
            "admin-{}Z-{:09}",
            now.format("%Y%m%dT%H%M%S"),
            now.timestamp_subsec_nanos()
        );
        self.planning_workspace_port.stage_planning_draft_files(
            self.workspace_dir.as_str(),
            &draft_name,
            &files,
        )?;
        Ok((draft_name, source_planning_revision))
    }
}

#[derive(Debug, Clone)]
pub(super) struct PlanningAdminDraftValidationSnapshot {
    // validation은 admin surface용 DTO다. domain validation report를 직접 들고 있지 않아 session response가
    // projection 계층의 stable string contract를 따른다.
    validation: PlanningAdminValidationView,
    // queue_preview는 draft가 valid할 때만 채워지는 보조 예측이다. None은 queue 계산 실패 또는 invalid draft를
    // 모두 표현하므로 caller는 validation을 우선 표시해야 한다.
    queue_preview: Option<PlanningAdminQueuePreview>,
}

fn collect_direction_supporting_paths(directions: &DirectionCatalogDocument) -> Vec<String> {
    // authority가 참조하는 supporting file path를 중복 없이 정렬된 순서로 모은다. 같은 prompt/detail file을 여러
    // direction이 공유해도 draft에는 한 번만 들어가고, stage order가 안정적이라 diff와 test fixture가 흔들리지 않는다.
    let mut paths = BTreeSet::new();
    let prompt_path = directions.queue_idle.prompt_path.trim();
    if !prompt_path.is_empty() {
        paths.insert(prompt_path.to_string());
    }
    for direction in &directions.directions {
        let detail_doc_path = direction.detail_doc_path.trim();
        if !detail_doc_path.is_empty() {
            paths.insert(detail_doc_path.to_string());
        }
    }

    paths.into_iter().collect()
}

fn missing_core_draft_file_error(path: &'static str, file_kind: PlanningFileKind) -> anyhow::Error {
    // core draft file missing은 validation issue가 아니라 session construction 실패다. result_output 같은 핵심 문서가
    // staged에도 active workspace에도 없으면 editor가 보여 줄 기준 content가 없기 때문이다.
    anyhow!(
        "draft is missing required {} content at {}",
        match file_kind {
            PlanningFileKind::Directions => "directions",
            PlanningFileKind::TaskAuthority => "task authority",
            PlanningFileKind::ResultOutput => "result output",
        },
        path
    )
}

fn ensure_valid_draft_name(draft_name: &str) -> Result<()> {
    validate_planning_draft_name(draft_name)
        .map_err(|error| anyhow!("invalid planning draft name `{draft_name}`: {error}"))
}

fn file_key_for_kind(kind: PlanningAdminDraftKind) -> PlanningAdminFileKey {
    match kind {
        PlanningAdminDraftKind::FullPlanning => PlanningAdminFileKey::ResultOutput,
        PlanningAdminDraftKind::QueueIdlePrompt => PlanningAdminFileKey::QueueIdlePrompt,
        PlanningAdminDraftKind::DirectionDetail => PlanningAdminFileKey::DirectionDetail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::domain::planning::{
        DirectionDefinition, DirectionState, PLANNING_FORMAT_VERSION, QueueIdleConfig,
        QueueIdlePolicy,
    };

    #[test]
    fn draft_kind_maps_to_its_editor_file_key() {
        assert_eq!(
            file_key_for_kind(PlanningAdminDraftKind::FullPlanning),
            PlanningAdminFileKey::ResultOutput
        );
        assert_eq!(
            file_key_for_kind(PlanningAdminDraftKind::QueueIdlePrompt),
            PlanningAdminFileKey::QueueIdlePrompt
        );
        assert_eq!(
            file_key_for_kind(PlanningAdminDraftKind::DirectionDetail),
            PlanningAdminFileKey::DirectionDetail
        );
    }

    #[test]
    fn supporting_path_collection_deduplicates_and_sorts_authority_references() {
        let directions = direction_catalog_with_supporting_paths();

        assert_eq!(
            collect_direction_supporting_paths(&directions),
            vec![
                DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string(),
                "directions/general.md".to_string(),
                "directions/release.md".to_string(),
            ]
        );
    }

    #[test]
    fn supporting_path_collection_ignores_blank_authority_references() {
        let mut directions = direction_catalog_with_supporting_paths();
        directions.queue_idle.prompt_path = "   ".to_string();
        directions.directions[0].detail_doc_path = "\t".to_string();
        directions.directions[1].detail_doc_path = " directions/release.md ".to_string();
        directions.directions.truncate(2);

        assert_eq!(
            collect_direction_supporting_paths(&directions),
            vec!["directions/release.md".to_string()]
        );
    }

    #[test]
    fn missing_core_draft_file_error_labels_all_core_file_kinds() {
        assert_eq!(
            missing_core_draft_file_error("directions.json", PlanningFileKind::Directions)
                .to_string(),
            "draft is missing required directions content at directions.json"
        );
        assert_eq!(
            missing_core_draft_file_error("task-authority.json", PlanningFileKind::TaskAuthority)
                .to_string(),
            "draft is missing required task authority content at task-authority.json"
        );
        assert_eq!(
            missing_core_draft_file_error(RESULT_OUTPUT_FILE_PATH, PlanningFileKind::ResultOutput)
                .to_string(),
            format!(
                "draft is missing required result output content at {}",
                RESULT_OUTPUT_FILE_PATH
            )
        );
    }

    fn direction_catalog_with_supporting_paths() -> DirectionCatalogDocument {
        DirectionCatalogDocument {
            version: PLANNING_FORMAT_VERSION,
            queue_idle: QueueIdleConfig {
                policy: QueueIdlePolicy::ReviewAndEnqueue,
                prompt_path: DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string(),
            },
            directions: vec![
                DirectionDefinition {
                    id: "general-workstream".to_string(),
                    title: "General".to_string(),
                    summary: "General work".to_string(),
                    success_criteria: vec!["Done".to_string()],
                    scope_hints: Vec::new(),
                    detail_doc_path: "directions/general.md".to_string(),
                    state: DirectionState::Active,
                },
                DirectionDefinition {
                    id: "release".to_string(),
                    title: "Release".to_string(),
                    summary: "Release work".to_string(),
                    success_criteria: vec!["Shipped".to_string()],
                    scope_hints: Vec::new(),
                    detail_doc_path: "directions/release.md".to_string(),
                    state: DirectionState::Active,
                },
                DirectionDefinition {
                    id: "duplicate".to_string(),
                    title: "Duplicate".to_string(),
                    summary: "Duplicate detail path".to_string(),
                    success_criteria: vec!["Done".to_string()],
                    scope_hints: Vec::new(),
                    detail_doc_path: "directions/general.md".to_string(),
                    state: DirectionState::Paused,
                },
            ],
        }
    }
}
