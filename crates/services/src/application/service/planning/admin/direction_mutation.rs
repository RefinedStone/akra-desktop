// Direction 삭제는 해당 direction에 매달린 task id를 모은 뒤 다른 task의 dependency/done references에서도 제거해야 한다.
// BTreeSet을 쓰면 결과가 안정된 순서라 테스트와 audit log가 흔들리지 않는다.
use std::collections::BTreeSet;

// Admin mutation은 operator 입력 검증 실패와 persistence 실패를 호출자에게 그대로 전달해야 하므로 anyhow Result를
// 사용하고, 도메인 규칙 위반은 bail!로 즉시 중단한다.
use anyhow::{Result, bail};

// Documents helper들은 방향의 정규화, default direction 보장, task cross-reference 정리를 담당한다.
// mutation service는 high-level orchestration만 맡는다.
use super::PlanningAdminFacadeService;
use super::documents::{
    DEFAULT_DIRECTION_ID, PlanningOperatorPlanningDocuments, direction_definition,
    ensure_default_direction, new_direction_id, normalized_required_id, remove_task_references,
};
use crate::application::port::inbound::stored_command_port::StoredDirectionFields;
// Task authority document는 direction 삭제 시 같이 정리되는 source of truth다.
use crate::domain::planning::{PlanningMutationRefusal, TaskAuthorityDocument};

// 만들기는 보낸 revision 이 없다. 읽기와 저장 사이에 다른 쓰기가 끼면 이 횟수까지 다시 한다.
const CREATE_ATTEMPTS: usize = 3;

// PlanningAdminDirectionMutationService는 direction catalog와 task authority를 함께 수정하는 admin use-case service다.
// facade를 통해 파일/DB boundary를 숨기고 문서 단위 mutation만 표현한다.
pub struct PlanningAdminDirectionMutationService<'a> {
    // load/commit, validation context, workspace path를 가진 상위 admin facade다.
    facade: &'a PlanningAdminFacadeService,
}

/*
 * 방향의 변경은 셋이다 (plan 18 K4-9d-3). admin 의 폼과 저장 명령(`create_direction`, `update_direction`,
 * `delete_direction`)이 같은 명령을 쓴다. 고치기와 지우기는 보낸 쪽이 읽은 revision 을 가진다: 지금의 revision 과
 * 다르면 아무것도 바꾸지 않는다.
 */
#[derive(Debug, Clone)]
pub enum PlanningAdminDirectionMutationCommand {
    Create(StoredDirectionFields),
    Update {
        direction_id: String,
        fields: StoredDirectionFields,
        expected_planning_revision: i64,
    },
    Delete {
        direction_id: String,
        expected_planning_revision: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
// Mutation outcome은 admin API/CLI가 사용자에게 "무엇이 바뀌었는지"를 보고하는 DTO다. direction 자체의
// 생성/갱신/삭제뿐 아니라 cascade로 제거된 task 수까지 담는다.
pub struct PlanningAdminDirectionMutationOutcome {
    // mutation 대상 direction id다.
    pub direction_id: String,
    // 고치기이면 true, 만들기이면 false다.
    pub updated: bool,
    // delete가 실제 direction을 제거했는지 여부다. default direction 보호 경로는 false다.
    pub deleted: bool,
    // direction 삭제 때문에 task authority에서 제거된 task 개수다.
    pub removed_task_count: usize,
    // direction 삭제 때문에 task authority에서 제거된 task id 목록이다.
    pub removed_task_ids: BTreeSet<String>,
    // 이 변경의 저장이 만든 planning revision 이다.
    pub planning_revision: i64,
}

impl<'a> PlanningAdminDirectionMutationService<'a> {
    pub fn new(facade: &'a PlanningAdminFacadeService) -> Self {
        // service는 facade를 소유하지 않고 borrow만 한다. 한 admin request 처리 흐름 안에서 다른 admin services와
        // 같은 facade boundary를 공유하기 위해서다.
        Self { facade }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn apply(
        &self,
        command: PlanningAdminDirectionMutationCommand,
    ) -> Result<PlanningAdminDirectionMutationOutcome> {
        self.apply_inner(command, None)
    }

    pub(super) fn apply_with_authority_guard(
        &self,
        command: PlanningAdminDirectionMutationCommand,
        authority_mutation_owner_token: &str,
    ) -> Result<PlanningAdminDirectionMutationOutcome> {
        self.apply_inner(command, Some(authority_mutation_owner_token))
    }

    fn apply_inner(
        &self,
        command: PlanningAdminDirectionMutationCommand,
        authority_mutation_owner_token: Option<&str>,
    ) -> Result<PlanningAdminDirectionMutationOutcome> {
        match command {
            PlanningAdminDirectionMutationCommand::Create(fields) => {
                self.create(fields, authority_mutation_owner_token)
            }
            PlanningAdminDirectionMutationCommand::Update {
                direction_id,
                fields,
                expected_planning_revision,
            } => self.update(
                &direction_id,
                fields,
                expected_planning_revision,
                authority_mutation_owner_token,
            ),
            PlanningAdminDirectionMutationCommand::Delete {
                direction_id,
                expected_planning_revision,
            } => self.delete(
                &direction_id,
                expected_planning_revision,
                authority_mutation_owner_token,
            ),
        }
    }

    /*
     * 새 방향을 catalog 끝에 더한다. id 는 제목에서 만든다. 저장은 읽은 revision 과 견주므로, 읽기와 저장 사이에 다른
     * 쓰기가 끼면 저장소가 거절한다. 그때는 다시 읽고 다시 한다. 계속 끼면 잠김으로 거절한다: 아무것도 저장하지
     * 않았으므로 다시 보내면 된다.
     */
    fn create(
        &self,
        fields: StoredDirectionFields,
        authority_mutation_owner_token: Option<&str>,
    ) -> Result<PlanningAdminDirectionMutationOutcome> {
        for _ in 0..CREATE_ATTEMPTS {
            let mut documents = self.facade.load_operator_planning_documents()?;
            let direction_id = new_direction_id(&fields.title, &documents.directions)?;
            documents
                .directions
                .directions
                .push(direction_definition(&direction_id, fields.clone())?);
            match self.commit_documents(documents, authority_mutation_owner_token) {
                Ok(planning_revision) => {
                    return Ok(PlanningAdminDirectionMutationOutcome {
                        direction_id,
                        updated: false,
                        deleted: false,
                        removed_task_count: 0,
                        removed_task_ids: BTreeSet::new(),
                        planning_revision,
                    });
                }
                Err(error) => match PlanningMutationRefusal::find_in(&error) {
                    Some(PlanningMutationRefusal::RevisionStale { .. }) => {}
                    _ => return Err(error),
                },
            }
        }
        Err(PlanningMutationRefusal::locked(
            "planning data kept changing while the direction was added; nothing was changed; retry",
        )
        .into())
    }

    // 있는 방향 하나를 통째로 바꾼다. 없는 id 는 만들지 않는다: 오타가 새 방향이 되지 않게 한다.
    fn update(
        &self,
        direction_id: &str,
        fields: StoredDirectionFields,
        expected_planning_revision: i64,
        authority_mutation_owner_token: Option<&str>,
    ) -> Result<PlanningAdminDirectionMutationOutcome> {
        let direction = direction_definition(direction_id, fields)?;
        let direction_id = direction.id.clone();
        // direction catalog와 task authority를 같은 document snapshot으로 읽는다. 고치기는 direction catalog만
        // 바꾸지만 commit 단위는 operator planning documents 전체다.
        let mut documents = self.facade.load_operator_planning_documents()?;
        ensure_expected_revision(
            &direction_id,
            expected_planning_revision,
            documents.observed_planning_revision,
        )?;
        // trim 비교는 문서에 남은 주변 공백 때문에 같은 direction을 놓치는 일을 막는다.
        let Some(existing) = documents
            .directions
            .directions
            .iter_mut()
            .find(|existing| existing.id.trim() == direction_id)
        else {
            bail!("direction `{direction_id}` was not found");
        };
        *existing = direction;
        let planning_revision = self.commit_documents(documents, authority_mutation_owner_token)?;
        Ok(PlanningAdminDirectionMutationOutcome {
            direction_id,
            updated: true,
            deleted: false,
            removed_task_count: 0,
            removed_task_ids: BTreeSet::new(),
            planning_revision,
        })
    }

    fn delete(
        &self,
        direction_id: &str,
        expected_planning_revision: i64,
        authority_mutation_owner_token: Option<&str>,
    ) -> Result<PlanningAdminDirectionMutationOutcome> {
        // blank id는 admin command contract 위반이므로 문서를 읽기 전에 실패시킨다.
        let direction_id = normalized_required_id(direction_id, "direction id")?.to_string();
        // 삭제는 direction catalog와 task authority를 함께 갱신해야 하므로 전체 planning documents를 로드한다.
        let mut documents = self.facade.load_operator_planning_documents()?;
        ensure_expected_revision(
            &direction_id,
            expected_planning_revision,
            documents.observed_planning_revision,
        )?;
        // default direction은 workspace bootstrap과 queue validation의 안전망이라 삭제하지 않는다. 대신 누락되어
        // 있다면 다시 보장하고 no-op outcome을 반환한다.
        if direction_id == DEFAULT_DIRECTION_ID {
            ensure_default_direction(&mut documents.directions)?;
            let planning_revision =
                self.commit_documents(documents, authority_mutation_owner_token)?;
            return Ok(PlanningAdminDirectionMutationOutcome {
                direction_id,
                updated: false,
                deleted: false,
                removed_task_count: 0,
                removed_task_ids: BTreeSet::new(),
                planning_revision,
            });
        }

        // retain 전후 개수를 비교해 실제로 삭제된 direction이 있었는지 확인한다.
        let original_count = documents.directions.directions.len();
        documents
            .directions
            .directions
            .retain(|direction| direction.id.trim() != direction_id);
        // 없는 direction 삭제를 성공으로 처리하면 operator가 오타를 놓치므로 명시적으로 실패한다.
        if documents.directions.directions.len() == original_count {
            bail!("direction `{direction_id}` was not found");
        }

        // direction을 삭제하면 그 direction에 속한 task도 authority에서 제거한다. 제거된 task id는 아래에서 다른
        // task들의 references를 정리하는 입력이 된다.
        let removed_task_ids =
            remove_tasks_for_direction(&mut documents.task_authority, &direction_id);
        // task 삭제 뒤 dangling dependency/done references를 남기지 않도록 task graph를 한 번 더 정리한다.
        remove_task_references(&mut documents.task_authority, &removed_task_ids);

        // outcome에 cascade 규모를 보고해 admin caller가 삭제 영향 범위를 알 수 있게 한다.
        let removed_task_count = removed_task_ids.len();
        // 삭제 후에도 direction catalog에는 항상 default direction이 남아야 한다.
        ensure_default_direction(&mut documents.directions)?;
        let planning_revision = self.commit_documents(documents, authority_mutation_owner_token)?;

        Ok(PlanningAdminDirectionMutationOutcome {
            direction_id,
            updated: false,
            deleted: true,
            removed_task_count,
            removed_task_ids,
            planning_revision,
        })
    }

    fn commit_documents(
        &self,
        documents: PlanningOperatorPlanningDocuments,
        authority_mutation_owner_token: Option<&str>,
    ) -> Result<i64> {
        match authority_mutation_owner_token {
            Some(owner_token) => self
                .facade
                .commit_operator_planning_documents_with_guard(documents, owner_token),
            None => self
                .facade
                .commit_operator_planning_documents_for_revision(documents),
        }
    }
}

// 폼이나 명령을 만든 뒤에 다른 쓰기가 있었으면 바꾸지 않는다 (plan 18 K4-9d).
fn ensure_expected_revision(
    direction_id: &str,
    expected: i64,
    observed: Option<i64>,
) -> Result<()> {
    match observed {
        Some(current) if current != expected => Err(PlanningMutationRefusal::revision_stale(
            format!(
                "planning changed after direction `{direction_id}` was opened (revision {expected} -> {current}); reload it and retry"
            ),
            current,
        )
        .into()),
        _ => Ok(()),
    }
}

fn remove_tasks_for_direction(
    // direction 삭제와 함께 수정될 task authority document다.
    task_authority: &mut TaskAuthorityDocument,
    // 삭제된 direction id다.
    direction_id: &str,
) -> BTreeSet<String> {
    // 제거된 task id를 모아야 이후 cross-reference cleanup이 정확한 대상만 지울 수 있다.
    let mut removed_task_ids = BTreeSet::new();
    // retain은 task authority 목록을 in-place로 줄인다. 삭제 대상 task를 발견하면 id를 기록하고 false를 반환해
    // 목록에서 제거한다.
    task_authority.tasks.retain(|task| {
        // 문서에 공백이 남아 있어도 같은 direction으로 취급하기 위해 trim 비교를 사용한다.
        if task.direction_id.trim() == direction_id {
            removed_task_ids.insert(task.id.trim().to_string());
            return false;
        }
        true
    });
    removed_task_ids
}
