use anyhow::Result;

use super::kernel_skill;
use super::protocol::TurnInputItem;

/*
 * 이 module은 planning worker 에게 주는 queue mutation skill 이다. worker prompt가 plain text만 받으면 task queue
 * mutation JSON 계약을 잊기 쉬우므로, turn payload 앞에 `type=skill` item을 추가해 evaluator 전용 지침을 protocol
 * 레벨에서 고정한다.
 *
 * 글은 프로그램 안에 있다. 그래서 어떤 설치본에서도 빠지지 않는다. Codex 는 skill 을 파일로만 받으므로 AKRA_HOME 에
 * 같은 글을 쓰고 그 경로를 준다. Claude 는 글을 그대로 받는다.
 */
const PLANNING_QUEUE_MUTATION_SKILL_NAME: &str = "akra-planning-queue-mutation";
pub(super) const PLANNING_QUEUE_MUTATION_SKILL: &str = include_str!(
    "../../../../../../assets/app-server/skills/akra-planning-queue-mutation/SKILL.md"
);

/*
 * planning worker prompt 앞에 이 item이 들어가야 worker가 post-turn evaluator 역할과
 * PlanningTaskMutationService JSON contract를 먼저 읽은 뒤 자연어 prompt를 해석한다.
 */
pub(super) fn queue_mutation_skill_input() -> Result<TurnInputItem> {
    let path = kernel_skill::install(
        &crate::runtime_roots::akra_home()?.join("planning-skills"),
        PLANNING_QUEUE_MUTATION_SKILL_NAME,
        PLANNING_QUEUE_MUTATION_SKILL,
    )?;
    Ok(TurnInputItem::skill(
        PLANNING_QUEUE_MUTATION_SKILL_NAME,
        path.to_string_lossy(),
    ))
}

#[cfg(test)]
mod tests {
    use super::{PLANNING_QUEUE_MUTATION_SKILL, queue_mutation_skill_input};

    /*
     * serialized payload test는 app-server가 기대하는 `type/name/path` shape를 고정한다.
     * adapter가 protocol helper를 통하지 않거나 skill name/path 상수가 drift하면 이 테스트가 먼저 잡는다.
     */
    #[test]
    fn queue_mutation_skill_is_a_file_with_the_text_of_the_program() {
        crate::test_utils::install_test_runtime_roots();
        let input = queue_mutation_skill_input().expect("skill should install");
        let serialized = serde_json::to_value(input).expect("skill input should serialize");

        assert_eq!(serialized["type"], "skill");
        assert_eq!(serialized["name"], "akra-planning-queue-mutation");
        let path = std::path::Path::new(serialized["path"].as_str().unwrap());
        assert!(path.ends_with("planning-skills/akra-planning-queue-mutation/SKILL.md"));
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            PLANNING_QUEUE_MUTATION_SKILL
        );
    }

    /*
     * worker prompt가 이 skill에 의존하므로 문서가 단순 TODO extractor나 completion authority로
     * 변질되면 안 된다. evaluator 역할과 mutation service contract의 핵심 문구를 확인한다.
     */
    #[test]
    fn queue_mutation_skill_documents_evaluator_contract() {
        let skill = PLANNING_QUEUE_MUTATION_SKILL;

        assert!(skill.contains("post-turn planning evaluator"));
        assert!(skill.contains("not as a TODO extractor"));
        assert!(skill.contains("not completion authority"));
        assert!(skill.contains("PlanningTaskMutationService"));
        assert!(skill.contains("planning_task_commands"));
        // #2802: a tool update carries the revision that list_tasks returned.
        assert!(skill.contains("`committed_planning_revision`"));
        assert!(skill.contains("`expected_planning_revision`"));
    }
}
