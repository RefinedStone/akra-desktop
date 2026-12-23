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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{
        PlanningAdminDirectionDeleteRequest, PlanningAdminDirectionMutationRequest,
        PlanningAdminTaskDeleteRequest, PlanningAdminTaskMutationRequest,
        task_command_from_request,
    };
    use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
    use crate::adapter::outbound::filesystem::FilesystemPlanningWorkspaceAdapter;
    use crate::application::port::outbound::planning_authority_port::{
        PlanningAuthorityDistributorQueueRecord, PlanningAuthorityPort,
    };
    use crate::application::port::outbound::planning_task_repository_port::PlanningTaskRepositoryPort;
    use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
    use crate::application::port::outbound::planning_workspace_port::PlanningWorkspacePort;
    use crate::application::service::planning::PlanningServices;
    use crate::application::service::planning::task_mutation::PlanningTaskMutationCommand;
    use crate::domain::parallel_mode::{
        ParallelModeQueueItemState, ParallelModeSlotLeaseSnapshot, ParallelModeSlotLeaseState,
    };
    use crate::domain::planning::{
        DirectionCatalogDocument, DirectionDefinition, DirectionState, OriginSessionKind,
        PLANNING_FORMAT_VERSION, QueueIdleConfig, QueueIdlePolicy, TaskActor,
        TaskAuthorityDocument, TaskDefinition, TaskMutationProvenance, TaskStatus,
    };

    #[test]
    fn admin_acceptance_preserves_omission_rejects_stale_clear_and_records_user_changes() {
        let fixture = TestAdminFixture::new_repo_scoped("admin-acceptance-patch");
        let criteria = vec![acceptance_criterion("The command succeeds.")];
        let created = fixture
            .facade
            .upsert_task(acceptance_request(
                "",
                "Agreed task",
                Some(criteria.clone()),
            ))
            .expect("operator criteria should be accepted");
        let task_id = created
            .management
            .tasks
            .iter()
            .find(|task| task.title == "Agreed task")
            .expect("created task")
            .id
            .clone();
        let original = acceptance_task(&fixture, &task_id);
        assert_eq!(original.acceptance, criteria);
        assert_eq!(original.acceptance_revision, 1);
        assert_eq!(original.created_by, TaskActor::User);

        let stale_clear = editing(
            &fixture,
            acceptance_request(&task_id, "Stale title", Some(Vec::new())),
        );
        fixture
            .facade
            .upsert_task(editing(
                &fixture,
                acceptance_request(&task_id, "Renamed task", None),
            ))
            .expect("legacy edit must preserve criteria");
        let preserved = acceptance_task(&fixture, &task_id);
        assert_eq!(preserved.acceptance, criteria);
        assert_eq!(preserved.acceptance_revision, 1);
        let revision = current_revision(&fixture);
        let stale = fixture
            .facade
            .upsert_task(stale_clear)
            .expect_err("stale clear must fail");
        assert!(stale.to_string().contains("planning changed"));
        assert_eq!(acceptance_task(&fixture, &task_id), preserved);
        assert_eq!(current_revision(&fixture), revision);

        fixture
            .facade
            .upsert_task(editing(
                &fixture,
                acceptance_request(&task_id, "Renamed task", Some(Vec::new())),
            ))
            .expect("fresh explicit clear must succeed");
        let cleared = acceptance_task(&fixture, &task_id);
        assert!(cleared.acceptance.is_empty());
        assert_eq!(cleared.acceptance_revision, 2);
        assert_eq!(cleared.last_updated_by, TaskActor::User);
    }

    #[test]
    fn admin_acceptance_changes_cannot_bypass_active_task_ownership() {
        let fixture = TestAdminFixture::new_repo_scoped("admin-acceptance-active");
        let created = fixture
            .facade
            .upsert_task(acceptance_request(
                "",
                "Active acceptance",
                Some(vec![acceptance_criterion("Original result.")]),
            ))
            .expect("task must be created before runtime ownership");
        let task_id = created
            .management
            .tasks
            .iter()
            .find(|task| task.title == "Active acceptance")
            .expect("created task")
            .id
            .clone();
        fixture
            .authority_port
            .upsert_runtime_slot_lease(
                &fixture.workspace.path,
                &slot_lease("slot-1", &task_id, ParallelModeSlotLeaseState::Running),
            )
            .expect("running lease");
        let original = acceptance_task(&fixture, &task_id);
        let revision = current_revision(&fixture);
        let change = editing(
            &fixture,
            acceptance_request(
                &task_id,
                "Active acceptance",
                Some(vec![acceptance_criterion("Changed result.")]),
            ),
        );
        let failure = fixture
            .facade
            .upsert_task(change.clone())
            .expect_err("active criteria edit must fail");
        assert!(failure.to_string().contains("is running"));
        assert_eq!(acceptance_task(&fixture, &task_id), original);
        assert_eq!(current_revision(&fixture), revision);
        fixture
            .authority_port
            .remove_runtime_slot_lease(&fixture.workspace.path, "slot-1")
            .expect("release running lease");
        fixture
            .facade
            .upsert_task(editing(&fixture, change))
            .expect("criteria edit becomes available after runtime cleanup");
        assert_eq!(acceptance_task(&fixture, &task_id).acceptance_revision, 2);
    }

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

    fn acceptance_criterion(scenario: &str) -> crate::domain::planning::TaskAcceptanceCriterion {
        crate::domain::planning::TaskAcceptanceCriterion {
            id: "observable-result".into(),
            scenario: scenario.into(),
            channel: crate::domain::planning::TaskAcceptanceChannel::Command,
            essential: true,
            verification_recipe: None,
        }
    }

    fn acceptance_request(
        id: &str,
        title: &str,
        acceptance: Option<Vec<crate::domain::planning::TaskAcceptanceCriterion>>,
    ) -> PlanningAdminTaskMutationRequest {
        let mut request: PlanningAdminTaskMutationRequest =
            serde_json::from_value(serde_json::json!({"id": id, "title": title})).unwrap();
        request.acceptance = acceptance;
        request
    }

    fn acceptance_task(fixture: &TestAdminFixture, task_id: &str) -> TaskDefinition {
        SqlitePlanningAuthorityAdapter::new()
            .load_task_authority_snapshot(&fixture.workspace.path)
            .unwrap()
            .expect("task authority must exist")
            .task_authority
            .tasks
            .into_iter()
            .find(|task| task.id == task_id)
            .expect("task must remain in authority")
    }

    #[test]
    fn direction_crud_reports_notice_and_refreshed_management_view() {
        let fixture = TestAdminFixture::new("admin-crud-direction");

        let added = fixture
            .facade
            .upsert_direction(direction_request(
                "",
                "Release Planning",
                "active",
                "Initial release direction",
            ))
            .expect("new direction should be added through facade");
        let updated = fixture
            .facade
            .upsert_direction(editing_direction(
                &fixture,
                direction_request(
                    "dir-release-planning",
                    "Release Execution",
                    "paused",
                    "Updated release direction",
                ),
            ))
            .expect("existing direction should be updated through facade");
        let retained = fixture
            .facade
            .delete_direction(direction_delete_request(&fixture, "general-workstream"))
            .expect("default direction delete should be retained");
        let deleted = fixture
            .facade
            .delete_direction(direction_delete_request(&fixture, "dir-release-planning"))
            .expect("non-default direction should be deleted");

        assert_eq!(added.notice, "direction `dir-release-planning` added");
        assert!(
            added
                .management
                .directions
                .iter()
                .any(|direction| direction.id == "dir-release-planning")
        );
        assert_eq!(updated.notice, "direction `dir-release-planning` updated");
        assert!(updated.management.directions.iter().any(|direction| {
            direction.id == "dir-release-planning"
                && direction.title == "Release Execution"
                && direction.state == "paused"
        }));
        assert_eq!(
            retained.notice,
            "default direction `general-workstream` is retained"
        );
        assert_eq!(
            deleted.notice,
            "direction `dir-release-planning` deleted with 0 child tasks"
        );
        assert!(
            !deleted
                .management
                .directions
                .iter()
                .any(|direction| direction.id == "dir-release-planning")
        );
    }

    #[test]
    fn task_crud_create_and_update_round_trips_through_management_view() {
        let fixture = TestAdminFixture::new("admin-crud-task-upsert");
        let added = fixture
            .facade
            .upsert_task(task_request(
                "",
                "",
                "Ship admin task bridge",
                "Create through admin",
                "ready",
                "70",
                "5",
                "operator priority",
                "",
                "",
            ))
            .expect("task create should commit through shared mutation service");
        let task_id = added
            .management
            .tasks
            .iter()
            .find(|task| task.title == "Ship admin task bridge")
            .expect("created task should be visible")
            .id
            .clone();
        let updated = fixture
            .facade
            .upsert_task(editing(
                &fixture,
                task_request(
                    &task_id,
                    "general-workstream",
                    "Updated admin task",
                    "Updated through admin",
                    "awaiting_user",
                    "65",
                    "-2",
                    "operator update",
                    "",
                    "",
                ),
            ))
            .expect("task update should commit through shared mutation service");
        let reloaded_task = updated
            .management
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .expect("updated task should remain visible");

        assert_eq!(added.notice, format!("task `{task_id}` added"));
        assert_eq!(updated.notice, format!("task `{task_id}` updated"));
        assert_eq!(reloaded_task.title, "Updated admin task");
        assert_eq!(reloaded_task.description, "Updated through admin");
        assert_eq!(reloaded_task.status, "awaiting_user");
        assert_eq!(reloaded_task.base_priority, 65);
        assert_eq!(reloaded_task.dynamic_priority_delta, -2);
        assert_eq!(reloaded_task.priority_reason, "operator update");
    }

    #[test]
    fn admin_task_update_refuses_a_stale_form_and_keeps_the_newer_change() {
        let fixture = TestAdminFixture::new("admin-crud-stale-form");
        let added = fixture
            .facade
            .upsert_task(task_request(
                "",
                "",
                "Stale form task",
                "Original",
                "ready",
                "50",
                "0",
                "original",
                "",
                "",
            ))
            .expect("task create should commit");
        let task_id = added
            .management
            .tasks
            .iter()
            .find(|task| task.title == "Stale form task")
            .expect("created task should be visible")
            .id
            .clone();
        let edit = |title: &str| {
            task_request(
                &task_id,
                "general-workstream",
                title,
                title,
                "ready",
                "50",
                "0",
                "edit",
                "",
                "",
            )
        };

        // 폼을 연 뒤, 저장하기 전에 다른 쓰기(작업자)가 같은 작업을 바꾼다.
        let opened_form = editing(&fixture, edit("Edited from a stale form"));
        fixture
            .facade
            .upsert_task(editing(&fixture, edit("Changed by the worker")))
            .expect("the newer write should commit");

        let stale = fixture
            .facade
            .upsert_task(opened_form)
            .expect_err("a stale form must not overwrite the newer write");
        assert!(stale.to_string().contains("reload it and retry"), "{stale}");
        let missing = fixture
            .facade
            .upsert_task(edit("No revision"))
            .expect_err("an update without the observed revision must be refused");
        assert!(
            missing.to_string().contains("expected_planning_revision"),
            "{missing}"
        );

        let task = fixture
            .facade
            .load_management_view()
            .expect("management view should load")
            .tasks
            .into_iter()
            .find(|task| task.id == task_id)
            .expect("task should remain visible");
        assert_eq!(task.title, "Changed by the worker");
    }

    #[test]
    fn admin_task_and_direction_edits_serialize_against_runtime_ownership() {
        let fixture = TestAdminFixture::new("admin-crud-runtime-edit-guard");
        let added = fixture
            .facade
            .upsert_task(task_request(
                "",
                "general-workstream",
                "Guarded task",
                "Original",
                "ready",
                "50",
                "0",
                "original",
                "",
                "",
            ))
            .expect("inactive task creation should be allowed");
        let task_id = added
            .management
            .tasks
            .iter()
            .find(|task| task.title == "Guarded task")
            .expect("created guarded task should be visible")
            .id
            .clone();
        let task_ids = vec![task_id.clone()];

        fixture
            .authority_port
            .acquire_admin_task_mutation_guard(&fixture.workspace.path, &task_ids, "operator-first")
            .expect("operator-first guard should acquire");
        let late_projection = fixture
            .authority_port
            .upsert_runtime_slot_lease(
                &fixture.workspace.path,
                &slot_lease("slot-1", &task_id, ParallelModeSlotLeaseState::Running),
            )
            .expect_err("late runtime projection must lose to the admin guard");
        assert!(late_projection.to_string().contains("admin mutation guard"));
        fixture
            .authority_port
            .release_admin_task_mutation_guard(&fixture.workspace.path, &task_ids, "operator-first")
            .expect("operator-first guard should release");

        fixture
            .facade
            .upsert_direction(direction_request(
                "",
                "Runtime owned",
                "active",
                "Runtime-owned",
            ))
            .expect("runtime-owned direction should be created before the lease");
        fixture
            .facade
            .upsert_task(editing(
                &fixture,
                task_request(
                    &task_id,
                    "dir-runtime-owned",
                    "Guarded task",
                    "Original",
                    "ready",
                    "50",
                    "0",
                    "original",
                    "",
                    "",
                ),
            ))
            .expect("task should move to the runtime-owned direction before the lease");

        fixture
            .authority_port
            .upsert_runtime_slot_lease(
                &fixture.workspace.path,
                &slot_lease("slot-1", &task_id, ParallelModeSlotLeaseState::Running),
            )
            .expect("runtime-first lease should persist");
        let task_error = fixture
            .facade
            .upsert_task(editing(
                &fixture,
                task_request(
                    &task_id,
                    "dir-runtime-owned",
                    "Changed while running",
                    "Changed",
                    "cancelled",
                    "1",
                    "0",
                    "changed",
                    "",
                    "",
                ),
            ))
            .expect_err("active task edit must fail closed");
        assert!(task_error.to_string().contains("slot `slot-1` is running"));
        let direction_error = fixture
            .facade
            .upsert_direction(editing_direction(
                &fixture,
                direction_request(
                    "dir-runtime-owned",
                    "Changed direction while running",
                    "paused",
                    "Changed",
                ),
            ))
            .expect_err("active child direction edit must fail closed");
        assert!(
            direction_error
                .to_string()
                .contains("slot slot-1 is running")
        );
        let direction_delete_error = fixture
            .facade
            .delete_direction(direction_delete_request(&fixture, "dir-runtime-owned"))
            .expect_err("active child direction delete must fail closed");
        assert!(
            direction_delete_error
                .to_string()
                .contains("slot slot-1 is running")
        );

        fixture
            .authority_port
            .remove_runtime_slot_lease(&fixture.workspace.path, "slot-1")
            .expect("runtime lease should clear");
        fixture
            .facade
            .upsert_task(editing(
                &fixture,
                task_request(
                    &task_id,
                    "dir-runtime-owned",
                    "Changed after cleanup",
                    "Changed",
                    "awaiting_user",
                    "1",
                    "0",
                    "changed",
                    "",
                    "",
                ),
            ))
            .expect("inactive task edit should be allowed");
        fixture
            .facade
            .upsert_direction(editing_direction(
                &fixture,
                direction_request(
                    "dir-runtime-owned",
                    "Changed direction after cleanup",
                    "active",
                    "Changed",
                ),
            ))
            .expect("inactive child direction edit should be allowed");
    }

    #[test]
    fn admin_task_upsert_and_delete_wait_for_official_refresh_ownership() {
        let fixture = TestAdminFixture::new("admin-crud-official-refresh-guard");
        let added = fixture
            .facade
            .upsert_task(task_request(
                "",
                "general-workstream",
                "Refresh-owned task",
                "Original",
                "ready",
                "50",
                "0",
                "original",
                "",
                "",
            ))
            .expect("task should exist before official refresh ownership");
        let task_id = added
            .management
            .tasks
            .iter()
            .find(|task| task.title == "Refresh-owned task")
            .expect("created task should be visible")
            .id
            .clone();
        let refresh_order = fixture
            .authority_port
            .reserve_next_official_refresh_order(&fixture.workspace.path)
            .expect("refresh order should reserve");
        assert_eq!(
            fixture
                .authority_port
                .acquire_official_refresh_claim(
                    &fixture.workspace.path,
                    refresh_order,
                    "official-owner",
                )
                .expect("official refresh claim should acquire"),
            crate::application::port::outbound::planning_authority_port::PlanningAuthorityOfficialRefreshClaimStatus::Acquired
        );

        let update_error = fixture
            .facade
            .upsert_task(editing(
                &fixture,
                task_request(
                    &task_id,
                    "general-workstream",
                    "Changed during refresh",
                    "Changed",
                    "ready",
                    "50",
                    "0",
                    "changed",
                    "",
                    "",
                ),
            ))
            .expect_err("official refresh must block task updates");
        assert!(update_error.to_string().contains("official-refresh"));
        let delete_error = fixture
            .facade
            .delete_task(delete_request(&fixture.facade, task_id.clone()))
            .expect_err("official refresh must block task deletion");
        assert!(delete_error.to_string().contains("official-refresh"));

        fixture
            .authority_port
            .release_official_refresh_claim(
                &fixture.workspace.path,
                refresh_order,
                "official-owner",
            )
            .expect("official refresh claim should release");
        fixture
            .facade
            .delete_task(delete_request(&fixture.facade, task_id))
            .expect("task deletion should proceed after refresh release");
    }

    #[test]
    fn task_delete_preserves_authority_and_runtime_while_task_is_running() {
        let fixture = TestAdminFixture::new("admin-crud-task-delete");
        let mut documents = fixture
            .facade
            .load_operator_planning_documents()
            .expect("seeded documents should load");
        documents.directions = direction_catalog(vec![direction("general-workstream")]);
        documents.task_authority = TaskAuthorityDocument {
            version: PLANNING_FORMAT_VERSION,
            tasks: vec![
                task(
                    "kept-dependency-task",
                    "general-workstream",
                    vec!["deleted-task"],
                    Vec::new(),
                ),
                task(
                    "kept-blocked-task",
                    "general-workstream",
                    Vec::new(),
                    vec!["deleted-task"],
                ),
                task("deleted-task", "general-workstream", Vec::new(), Vec::new()),
            ],
        };
        fixture
            .facade
            .commit_operator_planning_documents(documents)
            .expect("fixture documents should commit");
        fixture
            .authority_port
            .upsert_runtime_slot_lease(
                &fixture.workspace.path,
                &slot_lease(
                    "slot-1",
                    "deleted-task",
                    ParallelModeSlotLeaseState::Running,
                ),
            )
            .expect("runtime slot lease should persist");
        fixture
            .authority_port
            .upsert_runtime_distributor_queue_record(
                &fixture.workspace.path,
                &queue_record(
                    "queue-1",
                    "deleted-task",
                    ParallelModeQueueItemState::Queued,
                ),
            )
            .expect("runtime queue record should persist");

        let error = fixture
            .facade
            .delete_task(delete_request(&fixture.facade, "deleted-task".to_string()))
            .expect_err("running task delete must be rejected");
        let management = fixture
            .facade
            .load_management_view()
            .expect("authority should remain readable after rejected delete");
        let kept_task = management
            .tasks
            .iter()
            .find(|task| task.id == "kept-dependency-task")
            .expect("dependency task should remain");
        let blocked_task = management
            .tasks
            .iter()
            .find(|task| task.id == "kept-blocked-task")
            .expect("blocked task should remain");
        let runtime = fixture
            .authority_port
            .load_runtime_projections(&fixture.workspace.path)
            .expect("runtime projection should reload after cleanup");

        assert!(
            management
                .tasks
                .iter()
                .any(|task| task.id == "deleted-task")
        );
        assert_eq!(kept_task.depends_on_text, "deleted-task");
        assert_eq!(blocked_task.blocked_by_text, "deleted-task");
        assert!(error.to_string().contains("slot `slot-1` is running"));
        assert_eq!(runtime.slot_leases.len(), 1);
        assert_eq!(runtime.distributor_queue_records.len(), 1);
    }

    #[test]
    fn task_delete_cleans_terminal_runtime_residue_atomically() {
        let fixture = TestAdminFixture::new("admin-crud-terminal-task-delete");
        let mut documents = fixture
            .facade
            .load_operator_planning_documents()
            .expect("seeded documents should load");
        documents.directions = direction_catalog(vec![direction("general-workstream")]);
        documents.task_authority = TaskAuthorityDocument {
            version: PLANNING_FORMAT_VERSION,
            tasks: vec![task(
                "deleted-task",
                "general-workstream",
                Vec::new(),
                Vec::new(),
            )],
        };
        fixture
            .facade
            .commit_operator_planning_documents(documents)
            .expect("fixture documents should commit");
        fixture
            .authority_port
            .upsert_runtime_distributor_queue_record(
                &fixture.workspace.path,
                &queue_record(
                    "queue-terminal",
                    "deleted-task",
                    ParallelModeQueueItemState::Queued,
                ),
            )
            .expect("active queue record should persist");
        assert!(
            fixture
                .authority_port
                .try_acquire_distributor_queue_claim(
                    &fixture.workspace.path,
                    "queue-terminal",
                    "terminal-owner",
                )
                .expect("active queue claim should acquire")
        );
        fixture
            .authority_port
            .upsert_runtime_distributor_queue_record(
                &fixture.workspace.path,
                &queue_record(
                    "queue-terminal",
                    "deleted-task",
                    ParallelModeQueueItemState::Done,
                ),
            )
            .expect("queue record should reach a terminal state");

        let outcome = fixture
            .facade
            .delete_task(delete_request(&fixture.facade, "deleted-task".to_string()))
            .expect("terminal-only task should delete");
        let runtime = fixture
            .authority_port
            .load_runtime_projections(&fixture.workspace.path)
            .expect("runtime projection should reload");

        assert_eq!(outcome.notice, "task `deleted-task` deleted");
        assert!(outcome.management.tasks.is_empty());
        assert!(runtime.distributor_queue_records.is_empty());
        assert!(
            !fixture
                .authority_port
                .renew_distributor_queue_claim(
                    &fixture.workspace.path,
                    "queue-terminal",
                    "terminal-owner",
                )
                .expect("late claim renewal should fail closed")
        );
        assert!(
            !fixture
                .authority_port
                .try_acquire_distributor_queue_claim(
                    &fixture.workspace.path,
                    "queue-terminal",
                    "late-owner",
                )
                .expect("late claim acquisition should fail closed")
        );
        let replay_error = fixture
            .authority_port
            .upsert_runtime_distributor_queue_record(
                &fixture.workspace.path,
                &queue_record(
                    "queue-replayed",
                    "deleted-task",
                    ParallelModeQueueItemState::Done,
                ),
            )
            .expect_err("retired task projection replay must fail");
        assert!(replay_error.to_string().contains("retired planning task"));
    }

    #[test]
    fn task_delete_rejects_blank_and_missing_ids() {
        let fixture = TestAdminFixture::new("admin-crud-task-delete-errors");

        let blank = fixture
            .facade
            .delete_task(delete_request(&fixture.facade, " ".to_string()))
            .expect_err("blank task id should fail");
        let missing = fixture
            .facade
            .delete_task(delete_request(&fixture.facade, "missing-task".to_string()))
            .expect_err("missing task id should fail");

        assert_eq!(blank.to_string(), "task id is required");
        assert_eq!(missing.to_string(), "task `missing-task` was not found");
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

    // 지우기는 화면이 읽은 revision 을 보낸다 (plan 18 K4-9d).
    fn delete_request(
        facade: &crate::application::service::planning::PlanningAdminFacadeService,
        id: impl Into<String>,
    ) -> PlanningAdminTaskDeleteRequest {
        PlanningAdminTaskDeleteRequest {
            id: id.into(),
            expected_planning_revision: facade
                .load_management_view()
                .expect("management view should load")
                .planning_revision
                .to_string(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn task_request(
        id: &str,
        direction_id: &str,
        title: &str,
        description: &str,
        status: &str,
        base_priority: &str,
        dynamic_priority_delta: &str,
        priority_reason: &str,
        depends_on_text: &str,
        blocked_by_text: &str,
    ) -> PlanningAdminTaskMutationRequest {
        PlanningAdminTaskMutationRequest {
            id: id.to_string(),
            direction_id: direction_id.to_string(),
            title: title.to_string(),
            description: description.to_string(),
            acceptance: None,
            status: status.to_string(),
            base_priority: base_priority.to_string(),
            dynamic_priority_delta: dynamic_priority_delta.to_string(),
            priority_reason: priority_reason.to_string(),
            depends_on_text: depends_on_text.to_string(),
            blocked_by_text: blocked_by_text.to_string(),
            expected_planning_revision: String::new(),
        }
    }

    // 수정 요청에 지금 보이는 planning revision 을 넣는다. admin 폼이 하는 일과 같다.
    fn editing(
        fixture: &TestAdminFixture,
        mut request: PlanningAdminTaskMutationRequest,
    ) -> PlanningAdminTaskMutationRequest {
        request.expected_planning_revision = fixture
            .facade
            .load_management_view()
            .expect("management view should load")
            .planning_revision
            .to_string();
        request
    }

    fn direction_request(
        id: &str,
        title: &str,
        state: &str,
        summary: &str,
    ) -> PlanningAdminDirectionMutationRequest {
        PlanningAdminDirectionMutationRequest {
            id: id.to_string(),
            title: title.to_string(),
            summary: summary.to_string(),
            success_criteria_text: "done".to_string(),
            scope_hints_text: "scope".to_string(),
            detail_doc_path: String::new(),
            state: state.to_string(),
            expected_planning_revision: String::new(),
        }
    }

    // 고치기와 지우기는 화면이 읽은 revision 을 보낸다 (plan 18 K4-9d-3).
    fn editing_direction(
        fixture: &TestAdminFixture,
        mut request: PlanningAdminDirectionMutationRequest,
    ) -> PlanningAdminDirectionMutationRequest {
        request.expected_planning_revision = current_revision(fixture);
        request
    }

    fn direction_delete_request(
        fixture: &TestAdminFixture,
        id: &str,
    ) -> PlanningAdminDirectionDeleteRequest {
        PlanningAdminDirectionDeleteRequest {
            id: id.to_string(),
            expected_planning_revision: current_revision(fixture),
        }
    }

    fn current_revision(fixture: &TestAdminFixture) -> String {
        fixture
            .facade
            .load_management_view()
            .expect("management view should load")
            .planning_revision
            .to_string()
    }

    fn direction_catalog(directions: Vec<DirectionDefinition>) -> DirectionCatalogDocument {
        DirectionCatalogDocument {
            version: PLANNING_FORMAT_VERSION,
            queue_idle: QueueIdleConfig {
                policy: QueueIdlePolicy::Stop,
                prompt_path: String::new(),
            },
            directions,
        }
    }

    fn direction(id: &str) -> DirectionDefinition {
        DirectionDefinition {
            id: id.to_string(),
            title: format!("Direction {id}"),
            summary: format!("Summary for {id}"),
            success_criteria: vec!["done".to_string()],
            scope_hints: Vec::new(),
            detail_doc_path: String::new(),
            state: DirectionState::Active,
        }
    }

    fn task(
        id: &str,
        direction_id: &str,
        depends_on: Vec<&str>,
        blocked_by: Vec<&str>,
    ) -> TaskDefinition {
        TaskDefinition {
            id: id.to_string(),
            direction_id: direction_id.to_string(),
            direction_relation_note: "relates to the direction".to_string(),
            title: format!("Task {id}"),
            description: "Do the task".to_string(),
            acceptance: Vec::new(),
            acceptance_revision: 0,
            status: TaskStatus::Ready,
            base_priority: 10,
            dynamic_priority_delta: 0,
            priority_reason: String::new(),
            depends_on: depends_on.into_iter().map(str::to_string).collect(),
            blocked_by: blocked_by.into_iter().map(str::to_string).collect(),
            created_by: TaskActor::User,
            last_updated_by: TaskActor::User,
            source_turn_id: None,
            provenance: TaskMutationProvenance::new(OriginSessionKind::System),
            updated_at: "2026-05-12T00:00:00Z".to_string(),
        }
    }

    fn slot_lease(
        slot_id: &str,
        task_id: &str,
        state: ParallelModeSlotLeaseState,
    ) -> ParallelModeSlotLeaseSnapshot {
        ParallelModeSlotLeaseSnapshot::new(
            slot_id,
            task_id,
            format!("Task {task_id}"),
            "agent-1",
            format!("akra-agent/{slot_id}/{task_id}"),
            "/tmp/worktree",
            state,
            "2026-05-12T00:00:00+00:00",
            Some("2026-05-12T00:01:00+00:00".to_string()),
        )
    }

    fn queue_record(
        queue_item_id: &str,
        task_id: &str,
        queue_state: ParallelModeQueueItemState,
    ) -> PlanningAuthorityDistributorQueueRecord {
        PlanningAuthorityDistributorQueueRecord {
            evidence_binding: None,
            evidence_observations: Vec::new(),
            evidence_wait: None,
            link_reference: None,
            queue_item_id: queue_item_id.to_string(),
            queue_order_key: 1,
            session_key: "slot-1@2026-05-12T00:00:00+00:00".to_string(),
            slot_id: "slot-1".to_string(),
            agent_id: "agent-1".to_string(),
            task_id: task_id.to_string(),
            task_title: format!("Task {task_id}"),
            delivery_target: None,
            source_branch: "prerelease".to_string(),
            source_base_commit_sha: "base".to_string(),
            source_commit_sha: "source".to_string(),
            branch_name: format!("akra-agent/slot-1/{task_id}"),
            worktree_path: "/tmp/worktree".to_string(),
            commit_sha: "commit".to_string(),
            original_commit_sha: None,
            planning_refresh_state: "complete".to_string(),
            integration_state: "queued".to_string(),
            integration_base_commit_sha: None,
            integration_commit_sha: None,
            conflict_files: Vec::new(),
            recovery_note: None,
            validation_summary: "validation unavailable".to_string(),
            authority_refresh_outcome: "not refreshed".to_string(),
            github_capabilities: None,
            pull_request_number: None,
            pull_request_url: None,
            queue_state,
            integration_note: "queued".to_string(),
            enqueued_at: "2026-05-12T00:00:00+00:00".to_string(),
            updated_at: "2026-05-12T00:00:00+00:00".to_string(),
            retry_attempts: 0,
            retry_not_before: None,
        }
    }

    struct TestAdminFixture {
        workspace: TempPlanningWorkspace,
        facade: crate::application::service::planning::PlanningAdminFacadeService,
        authority_port: Arc<dyn PlanningAuthorityPort>,
    }

    impl TestAdminFixture {
        fn new(prefix: &str) -> Self {
            let workspace = TempPlanningWorkspace::new(prefix);
            let workspace_port: Arc<dyn PlanningWorkspacePort> =
                Arc::new(FilesystemPlanningWorkspaceAdapter::new());
            Self::from_workspace(
                workspace,
                workspace_port,
                Arc::new(SqlitePlanningAuthorityAdapter::new()),
            )
        }

        fn new_repo_scoped(prefix: &str) -> Self {
            let workspace = TempPlanningWorkspace::new_git(prefix);
            let sqlite = Arc::new(SqlitePlanningAuthorityAdapter::new());
            // 운영 composition과 같은 저장소 경계를 사용해 Windows에서도 direct filesystem을 거치지 않는다.
            let workspace_port: Arc<dyn PlanningWorkspacePort> = Arc::new(
                FilesystemPlanningWorkspaceAdapter::with_repo_scoped_store(sqlite.clone()),
            );
            Self::from_workspace(workspace, workspace_port, sqlite)
        }

        fn from_workspace(
            workspace: TempPlanningWorkspace,
            workspace_port: Arc<dyn PlanningWorkspacePort>,
            sqlite: Arc<SqlitePlanningAuthorityAdapter>,
        ) -> Self {
            let authority_port: Arc<dyn PlanningAuthorityPort> = sqlite.clone();
            let task_repository_port: Arc<dyn PlanningTaskRepositoryPort> = sqlite;
            let planning = PlanningServices::from_ports(
                workspace_port.clone(),
                authority_port.clone(),
                task_repository_port.clone(),
                Arc::new(NoopPlanningWorkerPort),
            );
            let facade =
                crate::application::service::planning::PlanningAdminFacadeService::from_planning_with_authority(
                    workspace.path.clone(),
                    planning,
                    workspace_port,
                    authority_port.clone(),
                    task_repository_port,
                );
            Self {
                workspace,
                facade,
                authority_port,
            }
        }
    }

    struct TempPlanningWorkspace {
        path: String,
    }

    impl TempPlanningWorkspace {
        fn new(prefix: &str) -> Self {
            crate::test_utils::install_test_runtime_roots();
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
            let output = crate::test_utils::git_command()
                .args(["init", "-q", workspace.path.as_str()])
                .output()
                .expect("git fixture initialization should run");
            assert!(
                output.status.success(),
                "git fixture initialization failed: {}",
                String::from_utf8_lossy(&output.stderr),
            );
            workspace
        }
    }

    impl Drop for TempPlanningWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
