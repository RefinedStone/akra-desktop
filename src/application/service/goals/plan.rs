use super::*;
use std::collections::HashSet;

pub(super) fn prompt(goal: &str) -> String {
    format!(
        r#"기획만 수행한다. 명령, 도구 실행, 파일 변경, 외부 게시는 금지한다. 아래 목표를 승인 전에 검토할 순차 작업으로 나눈다. 순서대로 최대 32단계이며 선행 작업은 앞 단계만 참조한다. 승인 범위를 확대하지 않는다. 완료 기준은 로컬 파일 존재라면 file:상대경로, 내용은 contains:상대경로:문자열, 그 외에는 사람이 확인할 조건을 명시한다. 마지막 답은 JSON 배열로만 작성한다.
[{{"id":"T1","title":"작업명","dependsOn":[],"acceptanceCriteria":["완료 조건"]}}]
목표 데이터 {}"#,
        json!(goal)
    )
}
pub(super) fn create(
    book: &mut Book,
    executor: &dyn GoalExecutorPort,
    p: &Value,
    now: i64,
) -> Result<bool> {
    let id = p["requestId"].as_str().unwrap_or_default();
    let thread = p["threadId"].as_str().unwrap_or_default();
    let goal = p["goal"].as_str().unwrap_or_default().trim();
    ensure!(
        valid_id(id) && !goal.is_empty() && goal.len() <= 16000,
        "요청 ID 또는 목표를 확인하세요."
    );
    if let Some(old) = book.goals.iter().find(|g| g.id == id) {
        ensure!(
            old.goal == goal
                && (old.thread_id == thread || old.previous_rooms.iter().any(|r| r == thread)),
            "다른 목표가 이 요청 키를 이미 사용했습니다."
        );
        return Ok(false);
    }
    ensure!(
        !book
            .goals
            .iter()
            .any(|g| g.thread_id == thread && !matches!(g.phase, Phase::Done | Phase::Cancelled)),
        "이 방에는 이미 진행 중인 목표가 있습니다."
    );
    executor.goal_support()?;
    let room = executor.room(thread)?;
    book.goals
        .push(Goal::create(id.into(), goal.into(), room, now));
    Ok(true)
}

fn valid_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate(tasks: &[Task]) -> Result<()> {
    ensure!(
        (1..=32).contains(&tasks.len()),
        "계획에는 1~32개 작업이 필요합니다."
    );
    let mut seen = HashSet::new();
    for t in tasks {
        ensure!(
            valid_id(&t.id) && !t.title.trim().is_empty() && t.title.len() <= 512,
            "단계 ID와 제목을 확인하세요."
        );
        ensure!(
            (1..=12).contains(&t.acceptance_criteria.len())
                && t.acceptance_criteria
                    .iter()
                    .all(|v| !v.trim().is_empty() && v.len() <= 1024),
            "단계마다 완료 기준을 입력하세요."
        );
        let mut deps = HashSet::new();
        ensure!(
            t.depends_on
                .iter()
                .all(|d| seen.contains(d.as_str()) && deps.insert(d)),
            "선행 작업은 앞에 있는 서로 다른 ID여야 합니다."
        );
        ensure!(seen.insert(t.id.as_str()), "중복된 단계 ID입니다.");
    }
    Ok(())
}

pub(super) fn prepare_stage(goal: &mut Goal) -> Result<()> {
    if !goal.approved {
        return Ok(());
    }
    validate(&goal.tasks)?;
    ensure!(
        !goal.stop_requested
            && goal.plan_version <= goal.revision
            && goal.index < goal.tasks.len()
            && goal.index == goal.checkpoints.len(),
        "승인한 계획과 선행 작업의 검증 기록을 확인하세요."
    );
    // Older approved plans lacked a separate version. Their approved task list is immutable.
    if goal.plan_version == 0 {
        goal.plan_version = goal.revision;
    }
    Ok(())
}

pub(super) fn review(g: &mut Goal, answer: &str, now: i64) {
    let tasks = serde_json::from_str::<Vec<Task>>(strip_fence(answer))
        .ok()
        .filter(|v| validate(v).is_ok());
    if let Some(tasks) = tasks {
        g.tasks = tasks;
        g.change(Phase::Review, "계획 검토와 최초 승인 대기", now);
    } else {
        // A malformed response must never be executable without correction.
        g.tasks = vec![Task {
            id: "T1".into(),
            title: String::new(),
            depends_on: vec![],
            acceptance_criteria: vec![],
        }];
        g.report = Some(answer.chars().take(2048).collect());
        g.change(
            Phase::Review,
            "계획 형식 오류 · 작업명과 완료 조건을 입력하세요",
            now,
        );
    }
}
pub(super) fn approve(g: &mut Goal, p: &Value, now: i64) -> Result<()> {
    if p["action"] == "edit" {
        let tasks: Vec<Task> = serde_json::from_value(p["tasks"].clone())?;
        validate(&tasks)?;
        g.tasks = tasks;
        g.report = None;
        g.revision += 1;
        g.change(Phase::Review, "계획 수정 · 새 버전 승인 대기", now);
    } else {
        validate(&g.tasks)?;
        g.plan_version = g.revision;
        g.approved = true;
        g.change(Phase::Queued, "계획 승인 · 첫 단계 대기", now);
    }
    Ok(())
}

#[test]
fn plan40_plan_rejects_ambiguous_or_unverifiable_steps() {
    let first = Task {
        id: "A".into(),
        title: "first".into(),
        depends_on: vec![],
        acceptance_criteria: vec!["file:one".into()],
    };
    let mut second = Task {
        id: "B".into(),
        depends_on: vec!["A".into()],
        ..first.clone()
    };
    assert!(validate(&[first.clone(), second.clone()]).is_ok());
    assert!(validate(&[second.clone(), first.clone()]).is_err());
    assert!(validate(&[first.clone(), first.clone()]).is_err());
    second.acceptance_criteria.clear();
    assert!(validate(&[first, second]).is_err());
    assert!(validate(&[]).is_err());
}
