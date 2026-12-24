use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use anyhow::{Context, Result, anyhow, bail};
use rand::RngCore;

use super::direction_mutation::{
    PlanningAdminDirectionMutationCommand, PlanningAdminDirectionMutationOutcome,
    PlanningAdminDirectionMutationService,
};
use super::documents::{
    default_direction_id, direction_fields_from_request, normalized_required_id,
    remove_task_references,
};
use super::projection::map_management_view;
use super::{
    PlanningAdminCrudOutcome, PlanningAdminDirectionDeleteRequest,
    PlanningAdminDirectionMutationRequest, PlanningAdminFacadeService, PlanningAdminManagementView,
    PlanningAdminTaskDeleteRequest, PlanningAdminTaskMutationRequest,
};
use crate::application::port::inbound::stored_command_port::{
    StoredCommand, StoredDirectionFields, StoredTaskFields,
};
use crate::application::service::planning::task_mutation::{
    PlanningTaskCreateInput, PlanningTaskMutationCommand, PlanningTaskMutationRequest,
    PlanningTaskMutationSource, PlanningTaskUpdateInput,
};
use crate::domain::planning::{
    OriginSessionKind, PlanningMutationRefusal, TaskMutationProvenance, TaskStatus,
};

const ADMIN_NEW_TASK_MUTATION_SCOPE: &str = "__admin-new-task__";

/// 사용자의 작업 변경 하나의 결과이다: 바뀐 작업과 변경 뒤의 planning revision 이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningOperatorTaskChange {
    pub task_id: String,
    pub planning_revision: i64,
}

/// 사용자의 방향 만들기 또는 고치기 하나의 결과이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningOperatorDirectionChange {
    pub direction_id: String,
    pub planning_revision: i64,
}

/// 사용자의 방향 지우기 하나의 결과이다. `default_retained` 가 참이면 기본 방향이라서 지우지 않았다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningOperatorDirectionDeletion {
    pub direction_id: String,
    pub removed_task_count: usize,
    pub default_retained: bool,
    pub planning_revision: i64,
}

/*
 * admin CRUD는 operator-facing mutation bridge다. direction 변경은 direction catalog와 task cascade를 함께
 * 다루는 전용 document service로 위임하고, task upsert는 shared PlanningTaskMutationService 명령으로 변환한다.
 * 이 구조 덕분에 admin form edit도 runtime/model task command와 같은 default 적용, queue rebuild, validation
 * path를 통과한다. 예외는 task delete뿐인데, 이것은 operator maintenance 전용으로 직접 document를 정리한다.
 */
impl PlanningAdminFacadeService {
    pub fn load_management_view(&self) -> Result<PlanningAdminManagementView> {
        // management view는 매 mutation 후 accepted authority에서 다시 읽는다. 방금 처리한 in-memory command 결과를
        // 재사용하지 않는 이유는 commit boundary의 repair/default/validation이 실제 저장된 모양을 바꿀 수 있기 때문이다.
        let documents = self.load_operator_planning_documents()?;
        let planning_revision = documents
            .observed_planning_revision
            .ok_or_else(|| anyhow!("planning revision is unavailable"))?;
        Ok(map_management_view(
            &documents.directions,
            &documents.task_authority,
            default_direction_id(&documents.directions)?,
            planning_revision,
        ))
    }
    pub fn upsert_direction(
        &self,
        request: PlanningAdminDirectionMutationRequest,
    ) -> Result<PlanningAdminCrudOutcome> {
        // direction 변경은 catalog document semantics가 강하므로 task mutation service를 거치지 않는다. 전용
        // direction mutation service가 id 생성, default 보장, dependent cleanup 정책을 담당하고 facade는 refreshed
        // management view와 notice만 조립한다.
        match Self::stored_direction_command(request)? {
            StoredCommand::CreateDirection { direction } => {
                let change = self.create_operator_direction(direction)?;
                self.direction_upsert_outcome(&change.direction_id, false)
            }
            StoredCommand::UpdateDirection {
                direction_id,
                direction,
                expected_planning_revision,
            } => {
                let change = self.update_operator_direction(
                    &direction_id,
                    direction,
                    expected_planning_revision,
                )?;
                self.direction_upsert_outcome(&change.direction_id, true)
            }
            other => bail!("a direction form made the command {:?}", other.kind()),
        }
    }
    pub fn delete_direction(
        &self,
        request: PlanningAdminDirectionDeleteRequest,
    ) -> Result<PlanningAdminCrudOutcome> {
        let (direction_id, expected_planning_revision) = direction_delete_from_request(&request)?;
        let deletion = self.delete_operator_direction(direction_id, expected_planning_revision)?;
        self.direction_delete_outcome(
            &deletion.direction_id,
            deletion.removed_task_count,
            deletion.default_retained,
        )
    }

    /*
     * 끝난 방향 변경의 화면 결과이다: 알림 글과 다시 읽은 관리 화면의 값. 직접 실행한 변경과 커널 명령으로 간
     * 변경(plan 18 K4-9d-3)이 같은 결과를 만든다.
     */
    pub fn direction_upsert_outcome(
        &self,
        direction_id: &str,
        updated: bool,
    ) -> Result<PlanningAdminCrudOutcome> {
        Ok(PlanningAdminCrudOutcome {
            notice: if updated {
                format!("direction `{direction_id}` updated")
            } else {
                format!("direction `{direction_id}` added")
            },
            management: self.load_management_view()?,
        })
    }

    pub fn direction_delete_outcome(
        &self,
        direction_id: &str,
        removed_task_count: usize,
        default_retained: bool,
    ) -> Result<PlanningAdminCrudOutcome> {
        // default direction delete는 실제 삭제가 아니라 retained outcome으로 보고한다. blank task creation fallback과
        // bootstrap repair anchor라서 operator가 삭제를 눌러도 service가 다시 보장하고 no-op에 가까운 notice를 돌려준다.
        Ok(PlanningAdminCrudOutcome {
            notice: if default_retained {
                format!("default direction `{direction_id}` is retained")
            } else {
                format!("direction `{direction_id}` deleted with {removed_task_count} child tasks")
            },
            management: self.load_management_view()?,
        })
    }

    /*
     * 사용자의 방향 변경 셋이다. admin 의 폼과 저장 명령(`create_direction`, `update_direction`,
     * `delete_direction`, plan 18 K4-9d-3)이 같은 길을 쓴다. 화면의 값을 만들지 않고 변경의 결과만 돌려준다.
     */
    pub fn create_operator_direction(
        &self,
        fields: StoredDirectionFields,
    ) -> Result<PlanningOperatorDirectionChange> {
        let outcome = self.apply_operator_direction_command(
            "create planning direction",
            PlanningAdminDirectionMutationCommand::Create(fields),
        )?;
        Ok(PlanningOperatorDirectionChange {
            direction_id: outcome.direction_id,
            planning_revision: outcome.planning_revision,
        })
    }

    pub fn update_operator_direction(
        &self,
        direction_id: &str,
        fields: StoredDirectionFields,
        expected_planning_revision: i64,
    ) -> Result<PlanningOperatorDirectionChange> {
        let outcome = self.apply_operator_direction_command(
            "update planning direction",
            PlanningAdminDirectionMutationCommand::Update {
                direction_id: direction_id.to_string(),
                fields,
                expected_planning_revision,
            },
        )?;
        Ok(PlanningOperatorDirectionChange {
            direction_id: outcome.direction_id,
            planning_revision: outcome.planning_revision,
        })
    }

    pub fn delete_operator_direction(
        &self,
        direction_id: &str,
        expected_planning_revision: i64,
    ) -> Result<PlanningOperatorDirectionDeletion> {
        let outcome = self.apply_operator_direction_command(
            "delete planning direction",
            PlanningAdminDirectionMutationCommand::Delete {
                direction_id: direction_id.to_string(),
                expected_planning_revision,
            },
        )?;
        Ok(PlanningOperatorDirectionDeletion {
            direction_id: outcome.direction_id,
            removed_task_count: outcome.removed_task_count,
            default_retained: !outcome.deleted,
            planning_revision: outcome.planning_revision,
        })
    }

    fn apply_operator_direction_command(
        &self,
        action: &str,
        command: PlanningAdminDirectionMutationCommand,
    ) -> Result<PlanningAdminDirectionMutationOutcome> {
        self.ensure_default_authority()?;
        self.with_admin_authority_mutation_guard(action, |owner_token| {
            PlanningAdminDirectionMutationService::new(self)
                .apply_with_authority_guard(command, owner_token)
        })
    }
    pub fn upsert_task(
        &self,
        request: PlanningAdminTaskMutationRequest,
    ) -> Result<PlanningAdminCrudOutcome> {
        // task form submit은 document를 직접 고치지 않고 common mutation service로 들어간다. admin/operator 입력도
        // worker/runtime/model command와 같은 priority 계산과 queue projection commit 규칙을 공유해야 하기 때문이다.
        let command = task_command_from_request(request)?;
        let updated = matches!(command, PlanningTaskMutationCommand::UpdateTask(_));
        let PlanningOperatorTaskChange { task_id, .. } =
            self.apply_operator_task_command(command)?;
        self.task_upsert_outcome(&task_id, updated)
    }
    pub fn delete_task(
        &self,
        request: PlanningAdminTaskDeleteRequest,
    ) -> Result<PlanningAdminCrudOutcome> {
        let (task_id, expected_planning_revision) = task_delete_from_request(&request)?;
        self.delete_operator_task(task_id, Some(expected_planning_revision))?;
        self.task_delete_outcome(task_id)
    }

    /*
     * 끝난 작업 변경의 화면 결과이다: 알림 글과 다시 읽은 관리 화면의 값. 직접 실행한 변경과 커널 명령으로 간
     * 변경(plan 18 K4-9d)이 같은 결과를 만든다.
     */
    pub fn task_upsert_outcome(
        &self,
        task_id: &str,
        updated: bool,
    ) -> Result<PlanningAdminCrudOutcome> {
        Ok(PlanningAdminCrudOutcome {
            notice: if updated {
                format!("task `{task_id}` updated")
            } else {
                format!("task `{task_id}` added")
            },
            management: self.load_management_view()?,
        })
    }

    pub fn task_delete_outcome(&self, task_id: &str) -> Result<PlanningAdminCrudOutcome> {
        Ok(PlanningAdminCrudOutcome {
            notice: format!("task `{task_id}` deleted"),
            management: self.load_management_view()?,
        })
    }

    /*
     * 사용자의 작업 만들기 또는 고치기 하나를 실행한다. admin 의 폼과 저장 명령(`create_task`, `update_task`,
     * plan 18 K4-9d)이 같은 길을 쓴다. 화면의 값을 만들지 않고 변경의 결과만 돌려준다.
     */
    pub fn apply_operator_task_command(
        &self,
        command: PlanningTaskMutationCommand,
    ) -> Result<PlanningOperatorTaskChange> {
        // task form submit은 document를 직접 고치지 않고 common mutation service로 들어간다. admin/operator 입력도
        // worker/runtime/model command와 같은 priority 계산과 queue projection commit 규칙을 공유해야 하기 때문이다.
        self.ensure_default_authority()?;
        let guarded_task_ids = vec![match &command {
            PlanningTaskMutationCommand::UpdateTask(input) => input.task_id.trim().to_string(),
            _ => ADMIN_NEW_TASK_MUTATION_SCOPE.to_string(),
        }];
        let commit = self.with_admin_task_mutation_guard(&guarded_task_ids, || {
            self.task_mutation_service
                .apply_commands(PlanningTaskMutationRequest {
                    workspace_directory: self.workspace_dir.clone(),
                    // admin UI에서 온 명시적 operator edit이므로 source는 User다. model-generated command와 구분해야
                    // audit/debug에서 사람이 바꾼 task와 자동 추출 task를 나눠 볼 수 있다.
                    source: PlanningTaskMutationSource::User,
                    legacy_source_turn_id: None,
                    provenance: TaskMutationProvenance::new(OriginSessionKind::System),
                    commands: vec![command],
                })
        })?;
        let task_id = commit.committed_task_ids.first().cloned().ok_or_else(|| {
            anyhow!("planning task mutation completed without returning a task id")
        })?;
        Ok(PlanningOperatorTaskChange {
            task_id,
            planning_revision: commit.committed_planning_revision,
        })
    }

    /*
     * 작업 하나를 지운다. `expected_planning_revision` 이 있으면 지금의 revision 과 견주고, 다르면 아무것도 지우지
     * 않는다 (저장 명령 `delete_task`, plan 18 K4-9d). 없는 호출은 admin 의 지금 폼이다. 지운 뒤의 revision 을
     * 돌려준다.
     */
    pub fn delete_operator_task(
        &self,
        task_id: &str,
        expected_planning_revision: Option<i64>,
    ) -> Result<i64> {
        // admin delete는 명시적 operator maintenance action이다. worker/runtime task command는 여전히 task를 삭제할 수
        // 없고 `cancelled`로 이동해야 한다. 그래서 delete만 shared mutation service 바깥의 admin-only path로 남긴다.
        self.ensure_default_authority()?;
        let task_id = normalized_required_id(task_id, "task id")?;
        self.with_admin_task_mutation_guard(&[task_id.to_string()], || {
            let mut documents = self.load_operator_planning_documents()?;
            if let (Some(expected), Some(current)) =
                (expected_planning_revision, documents.observed_planning_revision)
                && expected != current
            {
                return Err(PlanningMutationRefusal::revision_stale(format!(
                    "planning changed after task `{task_id}` was opened (revision {expected} -> {current}); reload it and retry"
                ), current)
                .into());
            }
            let original_count = documents.task_authority.tasks.len();
            // 직접 삭제는 이 operator path로 제한된다. 삭제 후 dangling dependency/blocker reference를 남기면 queue
            // validation과 rank reason이 없는 task를 가리키게 되므로 commit 전에 graph reference를 함께 정리한다.
            documents
                .task_authority
                .tasks
                .retain(|task| task.id.trim() != task_id);
            if documents.task_authority.tasks.len() == original_count {
                bail!("task `{task_id}` was not found");
            }
            remove_task_references(
                &mut documents.task_authority,
                &BTreeSet::from([task_id.to_string()]),
            );
            // 이 저장이 만든 revision 이다. 다시 읽지 않는다: guard 는 이 작업만 잡으므로 다른 작업의 변경이 끼어들 수 있다.
            self.commit_operator_planning_documents_for_revision(documents)
        })
    }

    fn with_admin_task_mutation_guard<T>(
        &self,
        task_ids: &[String],
        operation: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let mut random = [0_u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut random);
        let owner_token = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        self.planning_authority_port
            .acquire_admin_task_mutation_guard(
                self.workspace_dir.as_str(),
                task_ids,
                &owner_token,
            )?;
        let outcome = catch_unwind(AssertUnwindSafe(operation));
        let release = self
            .planning_authority_port
            .release_admin_task_mutation_guard(self.workspace_dir.as_str(), task_ids, &owner_token);
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(panic) => resume_unwind(panic),
        };
        match (outcome, release) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), Ok(())) => Err(error),
            (Ok(_), Err(release_error)) => Err(release_error.context(
                "admin mutation committed but its runtime exclusion guard could not be released",
            )),
            (Err(error), Err(release_error)) => Err(anyhow!(
                "admin mutation failed: {error:#}; runtime exclusion guard release also failed: {release_error:#}"
            )),
        }
    }

    fn with_admin_authority_mutation_guard<T>(
        &self,
        action: &str,
        operation: impl FnOnce(&str) -> Result<T>,
    ) -> Result<T> {
        let mut random = [0_u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut random);
        let owner_token = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        self.planning_authority_port
            .acquire_admin_authority_mutation_guard(
                self.workspace_dir.as_str(),
                &owner_token,
                action,
            )?;
        let outcome = catch_unwind(AssertUnwindSafe(|| operation(&owner_token)));
        let release = self
            .planning_authority_port
            .release_admin_authority_mutation_guard(self.workspace_dir.as_str(), &owner_token);
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(panic) => resume_unwind(panic),
        };
        match (outcome, release) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), Ok(())) => Err(error),
            (Ok(_), Err(release_error)) => Err(release_error.context(
                "admin authority mutation committed but its exclusion guard could not be released",
            )),
            (Err(error), Err(release_error)) => Err(anyhow!(
                "admin authority mutation failed: {error:#}; exclusion guard release also failed: {release_error:#}"
            )),
        }
    }
}

/*
 * admin 의 작업 폼을 저장 명령으로 바꾼다 (plan 18 K4-9d). 입구의 조립이 이 값을 커널 명령으로 보낸다. 폼의 뜻은
 * 직접 실행과 같다: 같은 parser 를 지난다.
 */
impl PlanningAdminFacadeService {
    pub fn stored_task_command(request: PlanningAdminTaskMutationRequest) -> Result<StoredCommand> {
        Ok(match task_command_from_request(request)? {
            PlanningTaskMutationCommand::CreateTask(input) => StoredCommand::CreateTask {
                task: StoredTaskFields {
                    direction_id: input.direction_id,
                    title: input.title,
                    description: input.description,
                    acceptance: input.acceptance,
                    status: input.status,
                    base_priority: input.base_priority,
                    dynamic_priority_delta: input.dynamic_priority_delta,
                    priority_reason: input.priority_reason,
                    depends_on: input.depends_on,
                    blocked_by: input.blocked_by,
                },
            },
            PlanningTaskMutationCommand::UpdateTask(input) => StoredCommand::UpdateTask {
                expected_planning_revision: input
                    .expected_planning_revision
                    .context("an admin task update has no expected planning revision")?,
                task_id: input.task_id,
                task: StoredTaskFields {
                    direction_id: input.direction_id,
                    title: input.title.context("an admin task update has no title")?,
                    description: input.description,
                    acceptance: input.acceptance,
                    status: input.status,
                    base_priority: input.base_priority,
                    dynamic_priority_delta: input.dynamic_priority_delta,
                    priority_reason: input.priority_reason,
                    depends_on: input.depends_on.unwrap_or_default(),
                    blocked_by: input.blocked_by.unwrap_or_default(),
                },
            },
        })
    }

    /*
     * admin 의 방향 폼을 저장 명령으로 바꾼다. blank id 는 만들기이고 nonblank id 는 고치기이다. 고치기는 폼이 열린 뒤
     * 다른 쓰기가 있었는지 확인할 값이 없으면 하지 않는다 (plan 18 K4-9d-3).
     */
    pub fn stored_direction_command(
        request: PlanningAdminDirectionMutationRequest,
    ) -> Result<StoredCommand> {
        if request.id.trim().is_empty() {
            return Ok(StoredCommand::CreateDirection {
                direction: direction_fields_from_request(request)?,
            });
        }
        let direction_id = normalized_required_id(&request.id, "direction id")?.to_string();
        let expected_planning_revision = expected_planning_revision(
            &request.expected_planning_revision,
            "update a direction (a request with an id is an update); reload the direction",
        )?;
        Ok(StoredCommand::UpdateDirection {
            direction_id,
            direction: direction_fields_from_request(request)?,
            expected_planning_revision,
        })
    }

    /// admin 의 방향 지우기를 저장 명령으로 바꾼다.
    pub fn stored_direction_delete_command(
        request: &PlanningAdminDirectionDeleteRequest,
    ) -> Result<StoredCommand> {
        let (direction_id, expected_planning_revision) = direction_delete_from_request(request)?;
        Ok(StoredCommand::DeleteDirection {
            direction_id: direction_id.to_string(),
            expected_planning_revision,
        })
    }

    /// admin 의 작업 지우기를 저장 명령으로 바꾼다.
    pub fn stored_task_delete_command(
        request: &PlanningAdminTaskDeleteRequest,
    ) -> Result<StoredCommand> {
        let (task_id, expected_planning_revision) = task_delete_from_request(request)?;
        Ok(StoredCommand::DeleteTask {
            task_id: task_id.to_string(),
            expected_planning_revision,
        })
    }
}

fn direction_delete_from_request(
    request: &PlanningAdminDirectionDeleteRequest,
) -> Result<(&str, i64)> {
    let direction_id = normalized_required_id(&request.id, "direction id")?;
    let expected_planning_revision = expected_planning_revision(
        &request.expected_planning_revision,
        "delete a direction; reload the direction",
    )?;
    Ok((direction_id, expected_planning_revision))
}

fn expected_planning_revision(raw: &str, action: &str) -> Result<i64> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| anyhow!("expected_planning_revision is required to {action} and retry"))
}

// 지우기도 폼이 열린 뒤 다른 쓰기가 있었는지 확인할 값이 없으면 하지 않는다 (plan 18 K4-9d).
fn task_delete_from_request(request: &PlanningAdminTaskDeleteRequest) -> Result<(&str, i64)> {
    let task_id = normalized_required_id(&request.id, "task id")?;
    let expected_planning_revision = request
        .expected_planning_revision
        .trim()
        .parse::<i64>()
        .map_err(|_| {
            anyhow!(
                "expected_planning_revision is required to delete a task; reload the task and retry"
            )
        })?;
    Ok((task_id, expected_planning_revision))
}

fn task_command_from_request(
    request: PlanningAdminTaskMutationRequest,
) -> Result<PlanningTaskMutationCommand> {
    // blank id는 create, nonblank id는 update다. admin form은 숫자/status/reference를 모두 text field로 보내므로,
    // 이 mapper가 browser payload를 typed task mutation command로 낮추는 좁은 parser boundary다.
    let task_id = request.id.trim().to_string();
    if task_id.is_empty() {
        return Ok(PlanningTaskMutationCommand::CreateTask(
            PlanningTaskCreateInput {
                direction_id: optional_id(request.direction_id, "direction id")?,
                direction_relation_note: None,
                title: required_text(&request.title, "task title")?.to_string(),
                description: optional_text(request.description),
                acceptance: request.acceptance,
                status: optional_task_status(&request.status)?,
                base_priority: optional_i32(&request.base_priority, "base priority")?,
                dynamic_priority_delta: optional_i32(
                    &request.dynamic_priority_delta,
                    "dynamic priority delta",
                )?,
                priority_reason: optional_text(request.priority_reason),
                depends_on: split_references(&request.depends_on_text),
                blocked_by: split_references(&request.blocked_by_text),
            },
        ));
    }

    // update는 priority_reason에 Some(empty_string), reference에는 Some(empty_vec)를 허용한다. create에서는 blank가
    // default를 뜻하지만, update에서는 operator가 기존 값을 명시적으로 비우는 행위여야 하기 때문이다.
    // id 를 먼저 검사한다. 그다음 폼이 열린 뒤 다른 쓰기가 있었는지 확인할 값이 없으면 수정하지 않는다
    // (plan 18 K-D2).
    let task_id = normalized_required_id(&task_id, "task id")?.to_string();
    let expected_planning_revision = request
        .expected_planning_revision
        .trim()
        .parse::<i64>()
        .map_err(|_| {
            anyhow!(
                "expected_planning_revision is required to update a task; reload the task and retry"
            )
        })?;
    Ok(PlanningTaskMutationCommand::UpdateTask(
        PlanningTaskUpdateInput {
            expected_planning_revision: Some(expected_planning_revision),
            task_id,
            direction_id: optional_id(request.direction_id, "direction id")?,
            direction_relation_note: None,
            title: Some(required_text(&request.title, "task title")?.to_string()),
            description: optional_text(request.description),
            acceptance: request.acceptance,
            status: optional_task_status(&request.status)?,
            base_priority: optional_i32(&request.base_priority, "base priority")?,
            dynamic_priority_delta: optional_i32(
                &request.dynamic_priority_delta,
                "dynamic priority delta",
            )?,
            priority_reason: Some(request.priority_reason.trim().to_string()),
            depends_on: Some(split_references(&request.depends_on_text)),
            blocked_by: Some(split_references(&request.blocked_by_text)),
        },
    ))
}

fn optional_id(value: String, label: &str) -> Result<Option<String>> {
    // optional id는 blank일 수 있지만, 값이 있으면 graph reference와 route parameter로 안전해야 한다. 이 함수가
    // normalized_required_id를 재사용해 admin task form과 direction document helper가 같은 id 규칙을 공유한다.
    let value = value.trim();
    if value.is_empty() {
        Ok(None)
    } else {
        Ok(Some(normalized_required_id(value, label)?.to_string()))
    }
}

fn required_text<'a>(value: &'a str, label: &str) -> Result<&'a str> {
    let value = value.trim();
    if value.is_empty() {
        bail!("{label} is required");
    }
    Ok(value)
}

fn optional_text(value: String) -> Option<String> {
    // create input에서 None은 common mutation default를 호출한다는 뜻이다. blank string을 그대로 넣으면 "비어 있는
    // description"과 "default를 적용할 description 없음"을 구분할 수 없어진다.
    let value = value.trim().to_string();
    if value.is_empty() { None } else { Some(value) }
}

fn optional_task_status(raw: &str) -> Result<Option<TaskStatus>> {
    // status string은 admin management view가 렌더링한 label과 맞물린다. projection과 parser가 같은 label set을
    // 공유해야 form round-trip 중 status가 domain enum으로 안정적으로 돌아온다.
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(Some(match raw.to_ascii_lowercase().as_str() {
        "ready" => TaskStatus::Ready,
        "blocked" => TaskStatus::Blocked,
        "in_progress" => TaskStatus::InProgress,
        "done" => TaskStatus::Done,
        "cancelled" => TaskStatus::Cancelled,
        "awaiting_user" => TaskStatus::AwaitingUser,
        "proposed" => TaskStatus::Proposed,
        other => bail!("unknown task status `{other}`"),
    }))
}

fn optional_i32(raw: &str, label: &str) -> Result<Option<i32>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    raw.parse::<i32>()
        .map(Some)
        .map_err(|error| anyhow::anyhow!("{label} must be an integer: {error}"))
}

fn split_references(raw: &str) -> Vec<String> {
    // reference field는 빠른 편집을 위해 comma list와 textarea line을 모두 허용한다. parser는 순서를 보존하면서
    // blank item만 제거해 dependency list가 operator가 적은 순서대로 mutation service에 전달되게 한다.
    raw.split([',', '\n'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests {
    use super::test_support::*;

    use super::{PlanningAdminTaskMutationRequest, task_command_from_request};

    use crate::application::service::planning::task_mutation::PlanningTaskMutationCommand;

    use crate::domain::planning::TaskStatus;

    #[test]
    fn admin_stored_commands_keep_nullable_acceptance_and_reject_host_revision() {
        use crate::application::port::inbound::stored_command_port::StoredCommand;
        use crate::application::service::planning::PlanningAdminFacadeService;
        use serde_json::json;

        for id in ["", "task-1"] {
            for (value, expected) in [
                (
                    json!({"id": id, "title": "Task", "expected_planning_revision": "7"}),
                    None,
                ),
                (
                    json!({"id": id, "title": "Task", "expected_planning_revision": "7", "acceptance": null}),
                    None,
                ),
                (
                    json!({"id": id, "title": "Task", "expected_planning_revision": "7", "acceptance": []}),
                    Some(Vec::new()),
                ),
                (
                    json!({"id": id, "title": "Task", "expected_planning_revision": "7",
                    "acceptance": [acceptance_criterion("Expected result.")]}),
                    Some(vec![acceptance_criterion("Expected result.")]),
                ),
            ] {
                let request: PlanningAdminTaskMutationRequest =
                    serde_json::from_value(value).unwrap();
                let command = PlanningAdminFacadeService::stored_task_command(request).unwrap();
                match command {
                    StoredCommand::CreateTask { task } => assert_eq!(task.acceptance, expected),
                    StoredCommand::UpdateTask {
                        task,
                        expected_planning_revision,
                        ..
                    } => {
                        assert_eq!(task.acceptance, expected);
                        assert_eq!(expected_planning_revision, 7);
                    }
                    _ => panic!("expected a task mutation"),
                }
            }
        }
        let invalid_revision = json!({"title": "Task", "acceptance_revision": 42});
        assert!(
            serde_json::from_value::<PlanningAdminTaskMutationRequest>(invalid_revision).is_err()
        );
        let nested_revision = json!({"title": "Task", "acceptance": [{
            "id": "a", "scenario": "Result", "channel": "command", "essential": true,
            "acceptance_revision": 42
        }]});
        assert!(
            serde_json::from_value::<PlanningAdminTaskMutationRequest>(nested_revision).is_err()
        );
        let missing_revision = acceptance_request("task-1", "Task", Some(Vec::new()));
        assert!(PlanningAdminFacadeService::stored_task_command(missing_revision).is_err());
    }

    #[test]
    fn admin_task_create_maps_blank_fields_to_common_defaults() {
        // create에서 blank admin field는 absent로 남아야 한다. direction fallback, priority default 같은 공통
        // 생성 규칙은 admin parser가 아니라 shared mutation service에 중앙화되어 있다.
        let command = task_command_from_request(PlanningAdminTaskMutationRequest {
            id: String::new(),
            direction_id: String::new(),
            title: "Ship admin task bridge".to_string(),
            description: String::new(),
            acceptance: None,
            status: String::new(),
            base_priority: String::new(),
            dynamic_priority_delta: String::new(),
            priority_reason: String::new(),
            depends_on_text: "task-a, task-b\n task-c".to_string(),
            blocked_by_text: String::new(),
            expected_planning_revision: String::new(),
        })
        .expect("admin request should map to common create command");
        let PlanningTaskMutationCommand::CreateTask(input) = command else {
            panic!("expected create command");
        };
        assert_eq!(input.direction_id, None);
        assert_eq!(input.description, None);
        assert_eq!(input.status, None);
        assert_eq!(input.base_priority, None);
        assert_eq!(input.dynamic_priority_delta, None);
        assert_eq!(input.depends_on, vec!["task-a", "task-b", "task-c"]);
    }

    #[test]
    fn admin_task_update_maps_to_common_update_command() {
        // update는 model-oriented command extraction path를 거치지 않지만 같은 UpdateTask command로 내려간다.
        // admin edit가 title/status/priority/reference를 명시 값으로 교체할 수 있어야 하기 때문이다.
        let command = task_command_from_request(PlanningAdminTaskMutationRequest {
            id: "task-1".to_string(),
            direction_id: "general-workstream".to_string(),
            title: "Updated task".to_string(),
            description: "Updated description".to_string(),
            acceptance: None,
            status: "blocked".to_string(),
            base_priority: "90".to_string(),
            dynamic_priority_delta: "-5".to_string(),
            priority_reason: "waiting for review".to_string(),
            depends_on_text: "task-a".to_string(),
            blocked_by_text: "task-b".to_string(),
            expected_planning_revision: "7".to_string(),
        })
        .expect("admin request should map to common update command");
        let PlanningTaskMutationCommand::UpdateTask(input) = command else {
            panic!("expected update command");
        };
        assert_eq!(input.task_id, "task-1");
        assert_eq!(input.direction_id.as_deref(), Some("general-workstream"));
        assert_eq!(input.title.as_deref(), Some("Updated task"));
        assert_eq!(input.description.as_deref(), Some("Updated description"));
        assert_eq!(input.status, Some(TaskStatus::Blocked));
        assert_eq!(input.base_priority, Some(90));
        assert_eq!(input.dynamic_priority_delta, Some(-5));
        assert_eq!(input.priority_reason.as_deref(), Some("waiting for review"));
        assert_eq!(input.depends_on, Some(vec!["task-a".to_string()]));
        assert_eq!(input.blocked_by, Some(vec!["task-b".to_string()]));
    }

    #[test]
    fn admin_task_parser_rejects_invalid_text_status_numbers_and_ids() {
        let blank_title = task_command_from_request(task_request(
            "",
            "",
            " ",
            "description",
            "",
            "",
            "",
            "",
            "",
            "",
        ))
        .expect_err("blank create title should fail");
        let bad_status = task_command_from_request(task_request(
            "",
            "",
            "Task",
            "description",
            "unknown",
            "",
            "",
            "",
            "",
            "",
        ))
        .expect_err("unknown status should fail");
        let bad_priority = task_command_from_request(task_request(
            "",
            "",
            "Task",
            "description",
            "",
            "high",
            "",
            "",
            "",
            "",
        ))
        .expect_err("non-integer priority should fail");
        let bad_direction = task_command_from_request(task_request(
            "",
            "bad direction",
            "Task",
            "description",
            "",
            "",
            "",
            "",
            "",
            "",
        ))
        .expect_err("invalid direction id should fail");
        let bad_task_id = task_command_from_request(task_request(
            "bad/task",
            "",
            "Task",
            "description",
            "",
            "",
            "",
            "",
            "",
            "",
        ))
        .expect_err("invalid update task id should fail");

        assert_eq!(blank_title.to_string(), "task title is required");
        assert_eq!(bad_status.to_string(), "unknown task status `unknown`");
        assert!(
            bad_priority
                .to_string()
                .starts_with("base priority must be an integer:")
        );
        assert_eq!(
            bad_direction.to_string(),
            "direction id `bad direction` must not contain whitespace or path separators"
        );
        assert_eq!(
            bad_task_id.to_string(),
            "task id `bad/task` must not contain whitespace or path separators"
        );
    }
}
