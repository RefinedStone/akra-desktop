use super::{
    PlanningTaskIntakeDraft, PlanningTaskIntakeRequest, PlanningTaskIntakeValidationError,
};
use crate::domain::planning::{
    DirectionCatalogDocument, PlanningActiveDirectionPolicy, PlanningActiveDirectionSelectionError,
    PlanningTaskIdPolicy, TaskActor, TaskStatus,
};
use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};

const DEFAULT_RUNTIME_TASK_PRIORITY: i32 = 80;
const TASK_TITLE_LIMIT: usize = 72;

#[derive(Debug, Clone, Copy)]
pub struct PlanningTaskIntakeGenerationRequest<'a> {
    pub intake_request: &'a PlanningTaskIntakeRequest,
    pub directions: &'a DirectionCatalogDocument,
    // 생성 시각은 호출자가 소유한다. 그래야 preview 계층이 ID 충돌을 보고했을 때
    // 재시도마다 시간 기반 ID가 흔들리지 않고, 확인된 충돌 suffix만 바뀐다.
    pub generated_at: DateTime<Utc>,
    pub collision_suffix: Option<u32>,
}

// 초안 생성기는 런타임 intake가 mutation preview 계층에 들어가기 직전의 마지막
// 결정적 변환 지점이다. 여기서는 사용자 프롬프트와 방향 카탈로그만 보고 태스크
// 후보를 만들고, 카탈로그 revision 검증이나 ID 충돌 판정은 preview 경계에 남긴다.
#[derive(Debug, Clone, Default)]
pub struct LocalPromptTaskDraftGenerator;

impl LocalPromptTaskDraftGenerator {
    pub fn new() -> Self {
        Self
    }

    pub fn generate(
        &self,
        generation: &PlanningTaskIntakeGenerationRequest<'_>,
    ) -> Result<PlanningTaskIntakeDraft> {
        let intake_request = generation.intake_request;
        let normalized_prompt = normalize_prompt(&intake_request.raw_prompt);
        let direction = PlanningActiveDirectionPolicy::new()
            .select_direction(
                intake_request.requested_direction_id.as_deref(),
                generation.directions,
            )
            .map_err(map_direction_selection_error)
            .map_err(PlanningTaskIntakeValidationError::into_anyhow)?;
        let task_id = build_task_id(
            TaskActor::User,
            generation.generated_at,
            &normalized_prompt,
            generation.collision_suffix,
        );
        let updated_at = generation
            .generated_at
            .to_rfc3339_opts(SecondsFormat::Secs, true);

        // runtime intake로 태어난 태스크는 의도적으로 Ready, User 소유, 무의존 상태로
        // 시작한다. 이후 planning worker가 의존성과 우선순위를 다듬을 수 있지만, 이 경로는
        // 원문 프롬프트를 source description으로 보존하고 목록용 title만 정규화한다.
        Ok(PlanningTaskIntakeDraft {
            task: crate::domain::planning::TaskDefinition {
                acceptance: Vec::new(),
                acceptance_revision: 0,
                id: task_id,
                direction_id: direction.id.trim().to_string(),
                direction_relation_note: format!(
                    "User runtime intake task for direction {}.",
                    direction.id.trim()
                ),
                title: build_task_title(&normalized_prompt),
                description: format!("User prompt:\n\n{}", intake_request.raw_prompt.trim()),
                status: TaskStatus::Ready,
                base_priority: DEFAULT_RUNTIME_TASK_PRIORITY,
                dynamic_priority_delta: 0,
                priority_reason: "User requested this task through runtime intake.".to_string(),
                depends_on: Vec::new(),
                blocked_by: Vec::new(),
                created_by: TaskActor::User,
                last_updated_by: TaskActor::User,
                source_turn_id: intake_request.legacy_source_turn_id.clone(),
                provenance: intake_request.provenance.clone(),
                updated_at,
            },
            direction_title: direction.title.trim().to_string(),
            normalized_prompt,
            generated_at: generation.generated_at,
            collision_suffix: generation.collision_suffix,
        })
    }
}

pub(super) fn normalize_prompt(prompt: &str) -> String {
    // 의미 요약이 아니라 공백만 접는 안정화 단계다. title, hash, preview 표시가 줄바꿈
    // 위치에 따라 달라지지 않도록 같은 사용자 문장을 같은 문자열로 투영한다.
    prompt.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn map_direction_selection_error(
    error: PlanningActiveDirectionSelectionError,
) -> PlanningTaskIntakeValidationError {
    match error {
        PlanningActiveDirectionSelectionError::InvalidDirectionId { direction_id } => {
            PlanningTaskIntakeValidationError::new(
                "invalid_direction",
                format!(
                    "Requested direction `{direction_id}` must not contain whitespace or path separators."
                ),
            )
        }
        PlanningActiveDirectionSelectionError::UnknownDirection { direction_id } => {
            PlanningTaskIntakeValidationError::new(
                "unknown_direction",
                format!("Requested direction `{direction_id}` does not exist."),
            )
        }
        PlanningActiveDirectionSelectionError::InactiveDirection { direction_id } => {
            PlanningTaskIntakeValidationError::new(
                "inactive_direction",
                format!(
                    "Requested direction `{direction_id}` is not active; select an active direction or configure one in the planning controls first."
                ),
            )
        }
        PlanningActiveDirectionSelectionError::NoActiveDirection => {
            PlanningTaskIntakeValidationError::new(
                "no_active_direction",
                "Task intake requires an active planning direction; select an active direction or configure one in the planning controls first.",
            )
        }
    }
}

fn build_task_title(normalized_prompt: &str) -> String {
    // 목록 title은 첫 문장 단위로 자르고, 공백뿐인 입력은 고정 fallback으로 대체한다.
    // 글자 수 기준 제한을 적용해 TUI session/task 목록 폭을 입력 길이에 종속시키지 않는다.
    let mut title = normalized_prompt
        .split(['.', '!', '?'])
        .next()
        .unwrap_or(normalized_prompt)
        .trim()
        .to_string();
    if title.is_empty() {
        title = "User requested runtime task".to_string();
    }
    if title.chars().count() <= TASK_TITLE_LIMIT {
        return title;
    }
    let mut compact = title
        .chars()
        .take(TASK_TITLE_LIMIT.saturating_sub(3))
        .collect::<String>();
    compact.push_str("...");
    compact
}

fn build_task_id(
    actor: TaskActor,
    generated_at: DateTime<Utc>,
    normalized_prompt: &str,
    collision_suffix: Option<u32>,
) -> String {
    // timestamp와 prompt hash를 결합한 deterministic id shape는 domain policy가 소유한다.
    PlanningTaskIdPolicy::new().build_task_id(
        actor,
        generated_at,
        normalized_prompt,
        collision_suffix,
    )
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::{LocalPromptTaskDraftGenerator, PlanningTaskIntakeGenerationRequest};
    use crate::application::service::planning::runtime::intake::tests::{directions, request};
    use crate::domain::planning::{TaskActor, TaskStatus};

    #[test]
    fn local_generator_sets_runtime_task_defaults_and_prefers_general_workstream() {
        let request = request("Ship the runtime intake UI\nwith preview");
        let generated_at = Utc.with_ymd_and_hms(2026, 4, 24, 1, 2, 3).unwrap();

        let draft = LocalPromptTaskDraftGenerator::new()
            .generate(&PlanningTaskIntakeGenerationRequest {
                intake_request: &request,
                directions: &directions(),
                generated_at,
                collision_suffix: None,
            })
            .expect("draft should generate");

        assert_eq!(draft.task.direction_id, "general-workstream");
        assert_eq!(draft.task.status, TaskStatus::Ready);
        assert_eq!(draft.task.created_by, TaskActor::User);
        assert_eq!(draft.task.last_updated_by, TaskActor::User);
        assert_eq!(draft.task.base_priority, 80);
        assert_eq!(draft.task.dynamic_priority_delta, 0);
        assert!(draft.task.depends_on.is_empty());
        assert!(draft.task.blocked_by.is_empty());
        assert_eq!(draft.task.source_turn_id.as_deref(), Some("turn-1"));
        assert!(draft.task.id.starts_with("task-user-20260424T010203Z-"));
        assert_eq!(draft.task.title, "Ship the runtime intake UI with preview");
        assert!(
            draft
                .task
                .description
                .contains("Ship the runtime intake UI")
        );
    }
}
