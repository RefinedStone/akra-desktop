use super::*;
use std::collections::HashSet;

const UNREADABLE: &str = "계획 형식 또는 실행 권한을 확인하세요.";

pub(super) fn prompt(goal: &str, auto: bool, verified: bool, can_limit_changes: bool) -> String {
    let person = if verified {
        "사람만 확인할 수 있는 기준은 자동으로 통과하지 않으며 그 단계에서 사용자를 기다린다. 파일로 확인할 수 있는 결과는 file: 또는 contains: 기준으로 쓴다. "
    } else {
        ""
    };
    let limits = if can_limit_changes {
        "저장소 파일을 바꾸는 단계에는 바꿔도 되는 경로를 changes-only:경로,경로 기준 하나로 쓴다. 폴더를 쓰면 그 아래 파일을 모두 포함한다. 시험과 생성 파일의 경로도 넣는다. 호스트가 단계 전후의 파일을 비교해 다른 경로가 바뀌었거나 바뀐 파일이 없으면 통과시키지 않는다. 파일을 바꾸지 않는 단계에는 쓰지 않는다. "
    } else {
        ""
    };
    let policy = if auto {
        "목표에 명시된 작업과 전달 방식은 이미 위임됐다. 승인 재확인만을 위한 단계를 만들지 않는다. 기존 결과와 신규 작업의 완료 조건을 구분한다. 기존 결과는 현재 대상에서 실질 요건과 필수 검증을 확인한다. 과거에도 적용하라는 명시가 없는 절차와 방식은 신규 작업에만 요구한다. 예를 들어 기존 머지는 반영 근거로 확인하고 새 PR에 지정한 머지 방식을 적용한다. 실패 시 대안을 포함한다. 반복 대상은 단계 수 한도 안에서 대상별 또는 묶음별로 완료 조건을 명시하고 이미 끝난 단계로 돌아가는 계획을 만들지 않는다. 실제 선행 관계만 dependsOn에 넣고 독립 작업은 분리한다. 단계 외부의 권한은 추정하지 않는다."
    } else {
        ""
    };
    format!(
        r#"기획만 수행한다. 명령, 도구 실행, 파일 변경, 외부 게시는 금지한다. 아래 목표를 승인 전에 검토할 순차 작업으로 나눈다. 최대 32단계다. 각 작업에 고유 ID와 작업 범위, 산출물, 검증 가능한 완료 기준을 쓴다. 선행 작업은 앞에 있는 ID만 참조한다. 승인 범위나 실행 권한을 확대하지 않는다. 완료 기준은 로컬 파일 존재라면 file:상대경로, 내용은 contains:상대경로:문자열을 쓴다. 다른 기준은 사용자가 확인할 수 있게 명시한다. {person}{limits}{policy} 마지막 답은 JSON 배열로만 작성한다.
[{{"id":"T1","title":"작업명","dependsOn":[],"scope":"작업할 범위","deliverables":["확인할 산출물"],"acceptanceCriteria":["완료 조건"]}}]
목표 데이터 {}"#,
        json!(goal)
    )
}
pub(super) fn create(
    book: &mut Book,
    executor: &mut dyn GoalExecutorPort,
    p: &GoalPlan,
    now: i64,
) -> Result<bool> {
    let id = p.request_id.as_str();
    let thread = p.thread_id.as_str();
    let backend = executor.goal_backend();
    ensure!(
        p.backend_id
            .as_deref()
            .is_none_or(|selected| selected == backend.id),
        "선택한 실행 백엔드에 연결되어 있지 않습니다."
    );
    let goal = p.goal.trim();
    ensure!(
        valid_id(id) && !goal.is_empty() && goal.len() <= 16000,
        "요청 ID 또는 목표를 확인하세요."
    );
    let project = project_link(book, id, p.project.as_ref())?;
    let options = (p.auto, p.coordinate);
    let verified = p.verified;
    if let Some(old) = book.goals.iter().find(|g| g.id == id) {
        ensure!(
            old.goal == goal
                && old.project == project
                && old.verified == verified
                && old
                    .initial_options
                    .is_none_or(|original| original == options)
                && old.backend_id.as_deref().is_none_or(|id| id == backend.id)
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
    let room = executor.plan_room(thread)?;
    let mut goal = Goal::create(id.into(), goal.into(), room, now);
    goal.backend_id = Some(backend.id.into());
    goal.initial_options = Some(options);
    (goal.auto, goal.coordinate) = options;
    goal.verified = verified;
    goal.project = project;
    book.goals.push(goal);
    Ok(true)
}

/// `project: {id, after}`. A prerequisite must be an existing goal of the same project.
fn project_link(
    book: &Book,
    id: &str,
    project: Option<&ProjectLink>,
) -> Result<Option<ProjectLink>> {
    let Some(link) = project else {
        return Ok(None);
    };
    ensure!(
        valid_id(&link.id) && link.after.len() <= 32,
        "프로젝트 정보를 확인하세요."
    );
    for prerequisite in &link.after {
        ensure!(
            prerequisite != id
                && book.goals.iter().any(|g| {
                    &g.id == prerequisite && g.project.as_ref().is_some_and(|p| p.id == link.id)
                }),
            "같은 프로젝트의 선행 목표를 찾을 수 없습니다."
        );
    }
    Ok(Some(link.clone()))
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
        let mut limits = t.criteria().filter_map(|criterion| match criterion {
            GoalCriterion::ChangesOnly(paths) => Some(paths),
            _ => None,
        });
        ensure!(
            limits.next().is_none_or(|paths| paths.is_some()) && limits.next().is_none(),
            "허용 경로를 확인하세요. 저장소 안의 상대 경로를 쉼표로 나눠 기준 하나에 쓰세요."
        );
        ensure!(
            t.scope.len() <= 2048
                && t.deliverables.len() <= 12
                && t.deliverables
                    .iter()
                    .all(|value| !value.trim().is_empty() && value.len() <= 1024),
            "작업 범위와 산출물을 확인하세요."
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

fn validate_review_plan(tasks: &[Task], completed: usize) -> Result<()> {
    validate(tasks)?;
    // Old completed steps remain readable. A new approval cannot authorize a malformed check.
    ensure!(
        tasks
            .iter()
            .skip(completed)
            .all(|task| task.criteria().all(|c| c.policy().valid)),
        "단계마다 완료 기준을 입력하세요."
    );
    ensure!(
        tasks
            .get(completed..)
            .is_some_and(|remaining| remaining
                .iter()
                .all(|task| !task.scope.trim().is_empty() && !task.deliverables.is_empty())),
        "단계마다 작업 범위와 산출물을 입력하세요."
    );
    Ok(())
}

pub(super) fn can_edit(goal: &Goal) -> bool {
    goal.phase == Phase::Review
        || (goal.approved
            && goal.deferred.is_none()
            && goal.phase == Phase::Paused
            && !goal.holds_slot()
            && !goal.stop_requested
            && !goal.pending_evidence
            && goal.resumes == 0
            && goal.repairs == 0)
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
    let tasks = serde_json::from_str::<Vec<Task>>(strip_fence(answer));
    let refusal = match &tasks {
        Ok(tasks) => validate_review_plan(tasks, 0).map_err(|error| error.to_string()),
        Err(_) => Err(UNREADABLE.to_owned()),
    };
    if g.auto
        && g.plan_refusal.is_none()
        && let Err(reason) = refusal
    {
        g.change_with_event(
            Phase::Queued,
            &format!("계획을 승인할 수 없음 · 다시 작성 1회 요청 · {reason}"),
            now,
            EventKind::Followup,
        );
        g.plan_refusal = Some(reason);
        return;
    }
    match tasks {
        Ok(tasks) => match validate_review_plan(&tasks, 0) {
            Ok(()) => {
                g.tasks = tasks;
                if !g.auto || approve(g, now, "완전 자동화 · 계획 자동 승인").is_err() {
                    g.change(Phase::Review, "계획 검토와 최초 승인 대기", now);
                }
            }
            Err(error) => {
                // Duplicate IDs cannot be rendered as row identities. Keep every other
                // parsed draft editable, including its invalid dependency list.
                if (1..=32).contains(&tasks.len())
                    && tasks
                        .iter()
                        .map(|task| &task.id)
                        .collect::<HashSet<_>>()
                        .len()
                        == tasks.len()
                    && tasks.iter().all(|task| valid_id(&task.id))
                {
                    g.tasks = tasks;
                    g.change(Phase::Review, &error.to_string(), now);
                } else {
                    invalid_draft(g, answer, &error.to_string(), now);
                }
            }
        },
        Err(_) => invalid_draft(g, answer, UNREADABLE, now),
    }
}

fn invalid_draft(goal: &mut Goal, answer: &str, reason: &str, now: i64) {
    goal.tasks = vec![Task {
        id: "T1".into(),
        ..Task::default()
    }];
    goal.report = Some(answer.chars().take(2048).collect());
    goal.change(Phase::Review, reason, now);
}

pub(super) fn edit(goal: &mut Goal, tasks: &[Task], reason: Option<&str>, now: i64) -> Result<()> {
    validate_review_plan(tasks, goal.index)?;
    let verified = goal
        .tasks
        .get(..goal.index)
        .ok_or_else(|| anyhow!("완료한 단계 기록을 확인하세요."))?;
    ensure!(
        tasks.len() > goal.index && Some(verified) == tasks.get(..goal.index),
        "완료한 단계는 그대로 유지하세요."
    );
    if goal.tasks == tasks {
        return Ok(());
    }
    let reason = reason
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("사용자가 작업 계획을 수정했습니다.");
    ensure!(
        reason.len() <= 1024,
        "계획 변경 이유는 1024바이트 이내로 입력하세요."
    );
    if goal.plan_before_edit.is_none() {
        goal.plan_before_edit = Some(goal.tasks.clone());
    }
    goal.tasks = tasks.to_vec();
    goal.guidance = None;
    goal.plan_change_reason = Some(reason.to_owned());
    goal.report = None;
    goal.verification = None;
    goal.approved = false;
    let revision = goal.revision;
    goal.change(Phase::Review, "계획 수정 · 새 버전 승인 대기", now);
    if goal.revision == revision {
        goal.revision += 1;
    }
    Ok(())
}

pub(super) fn approve(goal: &mut Goal, now: i64, reason: &str) -> Result<()> {
    validate_review_plan(&goal.tasks, goal.index)?;
    goal.plan_version = goal.revision;
    goal.approved = true;
    goal.plan_before_edit = None;
    goal.renew_budget(now);
    goal.change(Phase::Queued, reason, now);
    Ok(())
}

#[test]
fn plan40_plan_rejects_ambiguous_or_unverifiable_steps() {
    let first = Task {
        id: "A".into(),
        title: "first".into(),
        depends_on: vec![],
        acceptance_criteria: vec!["file:one".into()],
        ..Task::default()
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
