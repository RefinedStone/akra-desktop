use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{Result, anyhow};

use crate::application::port::inbound::planning_workspace_maintenance_port::PlanningWorkspaceResetResult;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityActiveDocumentMutation, PlanningAuthorityDocumentCommit, PlanningAuthorityPort,
};
#[cfg(any(test, feature = "test-support"))]
use crate::application::port::outbound::planning_task_repository_port::PlanningAuthoritySnapshotCommit;
use crate::application::port::outbound::planning_task_repository_port::{
    PlanningTaskAuthorityCommitResult, PlanningTaskRepositoryPort,
    load_consistent_planning_authority_snapshots,
};
use crate::application::port::outbound::planning_workspace_port::{
    PlanningWorkspaceLoadRecord, PlanningWorkspacePort,
};
use crate::application::service::planning::authoring::bootstrap::{
    PlanningBootstrapArtifacts, PlanningBootstrapMode, PlanningBootstrapService,
};
use crate::application::service::planning::runtime::validation::PlanningValidationService;
use crate::application::service::planning::shared::authority_mutation_guard::with_authority_mutation_guard;
use crate::domain::planning::PriorityQueueService;
use crate::domain::planning::{
    DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH, PLANNING_DIRECTION_DOCS_DIRECTORY,
    PLANNING_DRAFTS_DIRECTORY, PLANNING_PROMPTS_DIRECTORY, PLANNING_REJECTED_DIRECTORY,
    RESULT_OUTPUT_FILE_PATH,
};
use crate::domain::planning::{DirectionCatalogDocument, TaskAuthorityDocument, TaskStatus};
use crate::domain::planning::{PlanningResetRequest, PlanningResetTarget};

/*
 * Reset은 operator가 명시적으로 선택하는 planning authority의 파괴적 복구 경로다.
 * worker mutation prompt를 거치지 않고 bootstrap에서 만든 새 authority를 일반 planning이 쓰는
 * workspace/repository port로 직접 기록한다. 그래야 reset 이후 runtime projection도 동일한
 * 단일 source of truth에서 다시 읽힌다.
 */

// directions reset은 기존 task를 보존하면서 direction authority와 prompt/detail 산출물을 교체한다.
pub const RESET_DIRECTIONS_REMOVED_PATHS: &[&str] = &[
    PLANNING_DIRECTION_DOCS_DIRECTORY,
    PLANNING_PROMPTS_DIRECTORY,
];

// full reset은 generated draft/rejection도 지워 오래된 planning 상태가 bootstrap 뒤에 남지 않게 한다.
const RESET_ALL_GENERATED_ARTIFACT_PATHS: &[&str] =
    &[PLANNING_DRAFTS_DIRECTORY, PLANNING_REJECTED_DIRECTORY];

#[derive(Clone)]
/*
 * reset service는 두 outbound boundary를 조율한다.
 * `PlanningWorkspacePort`는 active scaffold 파일을 쓰거나 지우고,
 * `PlanningTaskRepositoryPort`는 검증 뒤 accepted DB authority snapshot과 queue projection을 commit한다.
 */
pub struct PlanningResetService {
    planning_workspace_port: Arc<dyn PlanningWorkspacePort>,
    planning_bootstrap_service: PlanningBootstrapService,
    planning_task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
    planning_authority_port: Arc<dyn PlanningAuthorityPort>,
    planning_validation_service: PlanningValidationService,
    priority_queue_service: PriorityQueueService,
}
impl PlanningResetService {
    // production constructor는 file authority와 DB authority 표면을 모두 다시 쓸 collaborator를 받는다.
    pub fn with_task_repository(
        planning_workspace_port: Arc<dyn PlanningWorkspacePort>,
        planning_bootstrap_service: PlanningBootstrapService,
        planning_task_repository_port: Arc<dyn PlanningTaskRepositoryPort>,
        planning_authority_port: Arc<dyn PlanningAuthorityPort>,
        planning_validation_service: PlanningValidationService,
        priority_queue_service: PriorityQueueService,
    ) -> Self {
        Self {
            planning_workspace_port,
            planning_bootstrap_service,
            planning_task_repository_port,
            planning_authority_port,
            planning_validation_service,
            priority_queue_service,
        }
    }

    /*
     * 선택된 파괴 범위에 맞춰 기존 planning workspace를 reset한다.
     * bootstrap 산출물은 항상 Simple mode로 생성해 queue/directions/all reset이 같은 기준
     * direction catalog, 기본 queue-idle prompt, 빈 task authority를 공유하게 한다.
     */
    pub fn reset_workspace(
        &self,
        workspace_dir: &str,
        request: PlanningResetRequest,
    ) -> Result<PlanningWorkspaceResetResult> {
        require_confirmed_reset(request)?;
        let target = request.target;
        let bootstrap = self
            .planning_bootstrap_service
            .build_artifacts_for_mode(PlanningBootstrapMode::Simple);
        with_authority_mutation_guard(
            self.planning_authority_port.as_ref(),
            workspace_dir,
            &format!("reset planning {}", target.label()),
            |owner_token| {
                let workspace = self.load_existing_workspace(workspace_dir)?;
                match target {
                    PlanningResetTarget::Queue => {
                        self.reset_queue(workspace_dir, &workspace, &bootstrap, owner_token)
                    }
                    PlanningResetTarget::Directions => {
                        self.ensure_directions_reset_is_safe(workspace_dir)?;
                        self.reset_directions(workspace_dir, &workspace, &bootstrap, owner_token)
                    }
                    PlanningResetTarget::All => {
                        self.reset_all(workspace_dir, &bootstrap, owner_token)
                    }
                }
            },
        )
    }

    // reset은 완전히 없는 workspace를 암묵적으로 초기화하지 않는다. bootstrap 생성은 init/doctor 책임이다.
    fn load_existing_workspace(&self, workspace_dir: &str) -> Result<PlanningWorkspaceLoadRecord> {
        let workspace = self
            .planning_workspace_port
            .load_planning_workspace_files(workspace_dir)?;
        if workspace.has_any_files() {
            Ok(workspace)
        } else {
            Err(anyhow!(
                "planning workspace is unavailable; initialize planning first"
            ))
        }
    }

    /*
     * queue reset은 task authority를 bootstrap의 빈 큐로 되돌린다.
     * direction 파일과 prompt는 건드리지 않으므로, commit helper는 교체 task authority를 받기 전에
     * 기존 direction DB snapshot과 result-output markdown을 재사용해 검증해야 한다.
     */
    fn reset_queue(
        &self,
        workspace_dir: &str,
        workspace: &PlanningWorkspaceLoadRecord,
        bootstrap: &PlanningBootstrapArtifacts,
        authority_mutation_owner_token: &str,
    ) -> Result<PlanningWorkspaceResetResult> {
        self.commit_task_authority_from_document(
            workspace_dir,
            None,
            &bootstrap.task_authority,
            workspace.result_output_markdown.as_deref(),
            &[],
            authority_mutation_owner_token,
        )?;
        Ok(reset_result(PlanningResetTarget::Queue))
    }

    /*
     * live task가 있으면 directions reset을 막는다.
     * 진행 중인 작업 아래에서 direction authority만 교체하면 task/direction 관계가 고아가 될 수 있다.
     * direction과 task queue를 함께 버리려는 경우에는 operator가 reset all을 선택해야 한다.
     */
    fn ensure_directions_reset_is_safe(&self, workspace_dir: &str) -> Result<()> {
        let task_authority = self
            .planning_task_repository_port
            .load_task_authority_snapshot(workspace_dir)?
            .map(|snapshot| snapshot.task_authority)
            .unwrap_or_else(|| TaskAuthorityDocument {
                version: crate::domain::planning::TASK_AUTHORITY_FORMAT_VERSION,
                tasks: Vec::new(),
            });
        let live_tasks = task_authority
            .tasks
            .iter()
            .filter(|task| !matches!(task.status, TaskStatus::Done | TaskStatus::Cancelled))
            .map(|task| format!("{}({})", task.id.trim(), task.status.label()))
            .collect::<Vec<_>>();
        if live_tasks.is_empty() {
            return Ok(());
        }
        let live_task_summary = live_tasks
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let extra_count = live_tasks.len().saturating_sub(3);
        let suffix = if extra_count == 0 {
            String::new()
        } else {
            format!(" (+{extra_count} more)")
        };
        Err(anyhow!(
            "planning directions reset is blocked by live tasks: {live_task_summary}{suffix}; use reset all to replace the full workspace instead"
        ))
    }

    /*
     * directions reset은 direction catalog와 보조 prompt/detail 파일을 새로 만들고, 기존 task authority를
     * 새 direction 기준으로 다시 commit한다. 이 검증 단계가 reset된 direction catalog와 맞지 않는
     * task를 repository snapshot이 받아들이지 못하게 하는 마지막 가드다.
     */
    fn reset_directions(
        &self,
        workspace_dir: &str,
        workspace: &PlanningWorkspaceLoadRecord,
        bootstrap: &PlanningBootstrapArtifacts,
        authority_mutation_owner_token: &str,
    ) -> Result<PlanningWorkspaceResetResult> {
        let mut task_authority = self
            .planning_task_repository_port
            .load_task_authority_snapshot(workspace_dir)?
            .map(|snapshot| snapshot.task_authority)
            .unwrap_or_else(|| bootstrap.task_authority.clone());
        let retained_direction_ids = bootstrap
            .directions
            .directions
            .iter()
            .map(|direction| direction.id.as_str())
            .collect::<BTreeSet<_>>();
        task_authority
            .tasks
            .retain(|task| retained_direction_ids.contains(task.direction_id.as_str()));
        let repo_scoped_atomic_documents = self.repo_scoped_atomic_documents(workspace_dir);
        let active_document_mutations =
            reset_active_document_mutations(PlanningResetTarget::Directions, bootstrap);
        if !repo_scoped_atomic_documents {
            self.require_direct_filesystem_reset_fallback_for_tests()?;
            self.reset_directions_side_artifacts(workspace_dir, bootstrap)?;
        }
        self.commit_task_authority_from_document(
            workspace_dir,
            Some(&bootstrap.directions),
            &task_authority,
            workspace.result_output_markdown.as_deref(),
            if repo_scoped_atomic_documents {
                &active_document_mutations
            } else {
                &[]
            },
            authority_mutation_owner_token,
        )?;
        Ok(reset_result(PlanningResetTarget::Directions))
    }

    /*
     * full reset은 active scaffold, direction authority, task authority, generated planning cache를 모두 교체한다.
     * `result-output.md`를 다시 쓰는 유일한 target이기도 하다. queue/directions reset은 operator-facing
     * 현재 planning instruction 문서를 지우면 안 되기 때문이다.
     */
    fn reset_all(
        &self,
        workspace_dir: &str,
        bootstrap: &PlanningBootstrapArtifacts,
        authority_mutation_owner_token: &str,
    ) -> Result<PlanningWorkspaceResetResult> {
        let repo_scoped_atomic_documents = self.repo_scoped_atomic_documents(workspace_dir);
        let active_document_mutations =
            reset_active_document_mutations(PlanningResetTarget::All, bootstrap);
        if !repo_scoped_atomic_documents {
            self.require_direct_filesystem_reset_fallback_for_tests()?;
            self.reset_all_generated_artifacts(workspace_dir)?;
            self.reset_directions_side_artifacts(workspace_dir, bootstrap)?;
            self.planning_workspace_port
                .replace_planning_workspace_file(
                    workspace_dir,
                    RESULT_OUTPUT_FILE_PATH,
                    Some(&bootstrap.result_output_markdown),
                )?;
        }
        self.commit_task_authority_from_document(
            workspace_dir,
            Some(&bootstrap.directions),
            &bootstrap.task_authority,
            Some(&bootstrap.result_output_markdown),
            if repo_scoped_atomic_documents {
                &active_document_mutations
            } else {
                &[]
            },
            authority_mutation_owner_token,
        )?;
        Ok(reset_result(PlanningResetTarget::All))
    }

    // 새 bootstrap 상태를 쓰기 전에 generated 산출물을 지워 오래된 draft/rejection이 되살아나지 않게 한다.
    fn reset_all_generated_artifacts(&self, workspace_dir: &str) -> Result<()> {
        for path in RESET_ALL_GENERATED_ARTIFACT_PATHS {
            self.planning_workspace_port
                .remove_planning_workspace_entry(workspace_dir, path)?;
        }
        Ok(())
    }

    /*
     * direction side 산출물은 direction authority를 보조하는 file-backed 자료다.
     * direct-filesystem fallback만 이 helper를 사용한다. Repo-scoped mode는
     * active-document mutations를 authority transaction 안에서 처리한다.
     */
    fn reset_directions_side_artifacts(
        &self,
        workspace_dir: &str,
        bootstrap: &PlanningBootstrapArtifacts,
    ) -> Result<()> {
        for path in RESET_DIRECTIONS_REMOVED_PATHS {
            self.planning_workspace_port
                .remove_planning_workspace_entry(workspace_dir, path)?;
        }
        for supplemental_file in &bootstrap.supplemental_files {
            self.planning_workspace_port
                .replace_planning_workspace_file(
                    workspace_dir,
                    &supplemental_file.active_path,
                    Some(&supplemental_file.body),
                )?;
        }
        Ok(())
    }

    /*
     * 전체 planning runtime 계약을 검증할 context가 충분할 때만 task authority를 commit한다.
     * directions나 result-output이 없으면 active workspace authority로 증명할 수 없는 queue projection을
     * 삭제로 낮추지 않고 실패 처리한다.
     */
    fn commit_task_authority_from_document(
        &self,
        workspace_dir: &str,
        directions: Option<&DirectionCatalogDocument>,
        task_authority: &TaskAuthorityDocument,
        result_output_markdown: Option<&str>,
        active_document_mutations: &[PlanningAuthorityActiveDocumentMutation<'_>],
        authority_mutation_owner_token: &str,
    ) -> Result<()> {
        let loaded_directions;
        let directions = match directions {
            Some(directions) => Some(directions),
            None => {
                loaded_directions = self
                    .planning_task_repository_port
                    .load_direction_authority_snapshot(workspace_dir)?
                    .map(|snapshot| snapshot.directions);
                loaded_directions.as_ref()
            }
        };
        let (Some(directions), Some(result_output_markdown)) = (directions, result_output_markdown)
        else {
            return Err(anyhow!(
                "planning reset requires complete direction and result-output authority"
            ));
        };
        if !crate::domain::planning::task_authority_format_version_supported(task_authority.version)
        {
            anyhow::bail!(
                "unsupported task authority version {}",
                task_authority.version
            );
        }
        let mut task_authority = task_authority.clone();
        task_authority.version = crate::domain::planning::TASK_AUTHORITY_FORMAT_VERSION;
        let task_authority_json = serde_json::to_string(&task_authority)?;
        let validation_result = self.planning_validation_service.validate_workspace_files(
            crate::domain::planning::PlanningWorkspaceFiles {
                directions,
                task_authority_json: &task_authority_json,
                result_output_markdown,
            },
        );
        if !validation_result.is_valid() {
            return Err(anyhow!(
                "planning reset failed validation: {}",
                validation_result
                    .report
                    .issues
                    .iter()
                    .map(|issue| issue.message.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }

        // validation은 승인된 direction/task 문서를 다시 parse하므로, commit에는 normalized domain 값을 사용한다.
        let directions = validation_result
            .directions
            .as_ref()
            .ok_or_else(|| anyhow!("valid reset workspace did not include directions"))?;
        let task_authority = validation_result
            .task_authority
            .as_ref()
            .ok_or_else(|| anyhow!("valid reset workspace did not include task-authority"))?;
        let queue_projection = self
            .priority_queue_service
            .build_projection(directions, task_authority)
            .map_err(|error| anyhow!("valid reset queue build failed: {error}"))?;
        self.commit_complete_reset_authority(
            workspace_dir,
            CompleteResetAuthorityRewrite {
                directions,
                task_authority,
                queue_projection: &queue_projection,
                result_output_markdown,
                active_document_mutations,
            },
            authority_mutation_owner_token,
        )
    }

    fn commit_complete_reset_authority(
        &self,
        workspace_dir: &str,
        rewrite: CompleteResetAuthorityRewrite<'_>,
        authority_mutation_owner_token: &str,
    ) -> Result<()> {
        let (observed_planning_revision, previous_task_ids) =
            self.load_authority_rewrite_baseline(workspace_dir)?;
        let retained_task_ids = rewrite
            .task_authority
            .tasks
            .iter()
            .map(|task| task.id.trim())
            .collect::<BTreeSet<_>>();
        let retired_task_ids = previous_task_ids
            .into_iter()
            .filter(|task_id| !retained_task_ids.contains(task_id.as_str()))
            .collect::<Vec<_>>();
        let result = if self
            .planning_authority_port
            .supports_atomic_planning_authority_documents()
        {
            self.planning_authority_port
                .commit_planning_authority_documents(
                    workspace_dir,
                    PlanningAuthorityDocumentCommit {
                        observed_planning_revision,
                        directions: rewrite.directions,
                        task_authority: rewrite.task_authority,
                        queue_projection: rewrite.queue_projection,
                        result_output_markdown: Some(rewrite.result_output_markdown),
                        active_document_mutations: rewrite.active_document_mutations,
                        retired_task_ids: &retired_task_ids,
                        authority_mutation_owner_token: Some(authority_mutation_owner_token),
                    },
                )?
        } else {
            #[cfg(any(test, feature = "test-support"))]
            {
                if !self
                    .planning_authority_port
                    .allows_non_atomic_planning_authority_rewrite_for_tests()
                {
                    return Err(anyhow!(
                        "planning authority adapter does not support atomic document rewrites"
                    ));
                }
                self.planning_task_repository_port
                    .commit_planning_authority_snapshot(
                        workspace_dir,
                        PlanningAuthoritySnapshotCommit {
                            observed_planning_revision,
                            directions: rewrite.directions,
                            task_authority: rewrite.task_authority,
                            queue_projection: rewrite.queue_projection,
                        },
                    )?
            }
            #[cfg(not(any(test, feature = "test-support")))]
            {
                return Err(anyhow!(
                    "planning authority adapter does not support atomic document rewrites"
                ));
            }
        };
        match result {
            PlanningTaskAuthorityCommitResult::Committed { .. } => Ok(()),
            PlanningTaskAuthorityCommitResult::Conflict {
                observed_planning_revision,
                current_planning_revision,
            } => Err(anyhow!(
                "planning authority changed during reset (observed revision {observed_planning_revision}, current revision {current_planning_revision}); reload and retry"
            )),
        }
    }

    fn load_authority_rewrite_baseline(
        &self,
        workspace_dir: &str,
    ) -> Result<(Option<i64>, Vec<String>)> {
        if let Some(snapshot) = self
            .planning_authority_port
            .load_planning_authority_documents(workspace_dir)?
        {
            return Ok((
                Some(snapshot.planning_revision),
                snapshot
                    .task_authority
                    .tasks
                    .into_iter()
                    .map(|task| task.id)
                    .collect(),
            ));
        }
        let (directions, tasks) = load_consistent_planning_authority_snapshots(
            self.planning_task_repository_port.as_ref(),
            workspace_dir,
        )?;
        match (directions, tasks) {
            (Some(_), Some(tasks)) => Ok((
                Some(tasks.planning_revision),
                tasks
                    .task_authority
                    .tasks
                    .into_iter()
                    .map(|task| task.id)
                    .collect(),
            )),
            (None, None) => Ok((None, Vec::new())),
            _ => Err(anyhow!(
                "planning authority is incomplete; repair it before reset"
            )),
        }
    }

    fn repo_scoped_atomic_documents(&self, workspace_dir: &str) -> bool {
        self.planning_workspace_port
            .uses_repo_scoped_authority(workspace_dir)
            && self
                .planning_authority_port
                .supports_atomic_planning_authority_documents()
    }

    fn require_direct_filesystem_reset_fallback_for_tests(&self) -> Result<()> {
        #[cfg(any(test, feature = "test-support"))]
        {
            if self
                .planning_authority_port
                .allows_non_atomic_planning_authority_rewrite_for_tests()
            {
                return Ok(());
            }
        }
        Err(anyhow!(
            "destructive planning reset requires a repo-scoped atomic authority store"
        ))
    }
}

struct CompleteResetAuthorityRewrite<'a> {
    directions: &'a DirectionCatalogDocument,
    task_authority: &'a TaskAuthorityDocument,
    queue_projection: &'a crate::domain::planning::PriorityQueueProjection,
    result_output_markdown: &'a str,
    active_document_mutations: &'a [PlanningAuthorityActiveDocumentMutation<'a>],
}

fn reset_active_document_mutations<'a>(
    target: PlanningResetTarget,
    bootstrap: &'a PlanningBootstrapArtifacts,
) -> Vec<PlanningAuthorityActiveDocumentMutation<'a>> {
    let mut mutations = Vec::new();
    if matches!(
        target,
        PlanningResetTarget::Directions | PlanningResetTarget::All
    ) {
        mutations.extend(RESET_DIRECTIONS_REMOVED_PATHS.iter().map(|relative_path| {
            PlanningAuthorityActiveDocumentMutation::RemoveEntry { relative_path }
        }));
        mutations.extend(bootstrap.supplemental_files.iter().map(|file| {
            PlanningAuthorityActiveDocumentMutation::Replace {
                relative_path: file.active_path.as_str(),
                body: file.body.as_str(),
            }
        }));
    }
    if target == PlanningResetTarget::All {
        mutations.push(PlanningAuthorityActiveDocumentMutation::ClearStagedDrafts);
        mutations.extend(
            RESET_ALL_GENERATED_ARTIFACT_PATHS
                .iter()
                .map(
                    |relative_path| PlanningAuthorityActiveDocumentMutation::RemoveEntry {
                        relative_path,
                    },
                ),
        );
    }
    mutations
}

/*
 * 확인 규칙은 모든 입구가 공유한다 (plan 18 K-D1). 어느 입구가 확인을 빠뜨려도 아무것도 지우지 않는다. 초기화를
 * 커널에 맡기는 입구도 보내기 전에 이 규칙을 쓴다 (plan 18 K4-9a).
 */
pub(crate) fn require_confirmed_reset(request: PlanningResetRequest) -> Result<()> {
    if request.is_allowed() {
        return Ok(());
    }
    Err(anyhow!(
        "reset {} needs explicit confirmation; nothing was changed",
        request.target.label()
    ))
}

/*
 * 초기화가 다시 쓰는 파일과 지우는 항목이다. 대상마다 정해져 있다. 그래서 초기화를 커널에 맡긴 입구도 커널의 답
 * 없이 같은 목록을 보인다 (plan 18 K4-9a). 목록을 적는 곳은 여기 하나이다.
 */
pub fn reset_result(target: PlanningResetTarget) -> PlanningWorkspaceResetResult {
    let (rewritten_paths, removed_paths) = match target {
        PlanningResetTarget::Queue => (Vec::new(), Vec::new()),
        PlanningResetTarget::Directions => (
            vec![DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string()],
            removed_path_strings(RESET_DIRECTIONS_REMOVED_PATHS),
        ),
        PlanningResetTarget::All => (
            vec![
                RESULT_OUTPUT_FILE_PATH.to_string(),
                DEFAULT_QUEUE_IDLE_PROMPT_FILE_PATH.to_string(),
            ],
            reset_all_removed_path_strings(),
        ),
    };
    PlanningWorkspaceResetResult {
        target,
        rewritten_paths,
        removed_paths,
    }
}

// full-reset report에 쓰려고 direction-side 제거 목록과 generated-artifact 제거 목록을 합친다.
pub fn reset_all_removed_path_strings() -> Vec<String> {
    RESET_DIRECTIONS_REMOVED_PATHS
        .iter()
        .chain(RESET_ALL_GENERATED_ARTIFACT_PATHS.iter())
        .map(|path| (*path).to_string())
        .collect()
}

// static reset path slice를 노출하지 않고 owned report data로 변환한다.
pub fn removed_path_strings(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|path| (*path).to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // reset caller가 공개 enum matching으로 연결된 동안 target variant가 사라지지 않게 고정한다.
    fn reset_target_values_still_exist() {
        assert!(matches!(
            PlanningResetTarget::Queue,
            PlanningResetTarget::Queue
        ));
        assert!(matches!(
            PlanningResetTarget::Directions,
            PlanningResetTarget::Directions
        ));
        assert!(matches!(PlanningResetTarget::All, PlanningResetTarget::All));
    }

    #[test]
    fn reset_target_labels_match_command_vocabulary() {
        assert_eq!(PlanningResetTarget::Queue.label(), "queue");
        assert_eq!(PlanningResetTarget::Directions.label(), "directions");
        assert_eq!(PlanningResetTarget::All.label(), "all");
    }
}
