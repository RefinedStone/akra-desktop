//! #3744. A blocked question goes once to the coordinator role on the goal's approved backend.
//! The request is saved before the send and is only read again after a restart. A valid answer
//! resumes the step once through `commands::advise`; anything else leaves the question to a person.
use super::*;

/// A sent request without an observable turn after this time no longer holds the slot.
const MISSING_TIMEOUT_MS: i64 = 10 * 60 * 1000;
/// A coordinator turn that is still live after this time is stopped and left to a person.
const LIVE_TIMEOUT_MS: i64 = 30 * 60 * 1000;
const REQUESTED: &str = "조정 AI에 질문 전달";

/// Older journals kept the coordinator state across worker turns. A durable
/// new send intent, not a settings revision, proves this is a new question.
pub(super) fn current(g: &Goal) -> Option<&Coordination> {
    let c = g.coordination.as_ref()?;
    if c.state != CoordinationState::Sent && g.last.as_deref() != Some(c.key.as_str()) {
        let requested = g
            .events
            .iter()
            .rposition(|e| e.at == c.at && e.message == REQUESTED);
        let newer_worker = g.events.iter().enumerate().any(|(i, e)| {
            e.kind == EventKind::Send && requested.map_or(e.at > c.at, |request| i > request)
        });
        if newer_worker {
            return None;
        }
    }
    Some(c)
}

fn expected_cursor(g: &Goal, room: &Room) -> bool {
    !room.remote
        && room.target == g.target
        && room.host == g.host
        && room.cwd == g.scope
        && room.backend == g.backend
        && current(g).is_some_and(|c| {
            c.state != CoordinationState::Sent && room.last.as_deref() == Some(c.key.as_str())
        })
}

pub(super) fn pending_cursor(
    executor: &dyn GoalExecutorPort,
    g: &Goal,
    room: &Room,
    now: i64,
) -> bool {
    if !expected_cursor(g, room) {
        return false;
    }
    let sample = executor.sample(
        &g.thread_id,
        room.last.as_deref().expect("bound cursor"),
        now,
    );
    !matches!(
        sample.state,
        Outcome::Conflict(_) | Outcome::Failed | Outcome::NotSent
    ) && !sample.activity.terminal_write_failed
        && sample.activity.account_match != AccountMatch::Mismatch
        && sample.activity.room_match != Some(false)
        && !terminal_receipt(&sample)
}

fn terminal_receipt(sample: &Sample) -> bool {
    matches!(
        sample.state,
        Outcome::Stopped | Outcome::NotSent | Outcome::Complete { exact: true, .. }
    ) && !sample.activity.running
        && !sample.activity.pending
        && !sample.activity.approval
        && !sample.activity.terminal_write_failed
        && !sample.activity.identity_unconfirmed
        && sample.activity.account_match != AccountMatch::Mismatch
        && sample.activity.room_match != Some(false)
}

/// Only a terminal receipt for this goal's known coordination request may
/// advance its room cursor. A changed room or an unknown turn never does.
pub(super) fn terminal_cursor(
    executor: &dyn GoalExecutorPort,
    g: &Goal,
    room: &Room,
    now: i64,
) -> bool {
    if !expected_cursor(g, room) {
        return false;
    }
    let sample = executor.sample(
        &g.thread_id,
        room.last.as_deref().expect("bound cursor"),
        now,
    );
    terminal_receipt(&sample)
}

/// Moves the goal to the last turn of its room. A coordinator request that was never sent is the
/// last turn too, and it uses no budget.
pub(super) fn advance_cursor(
    executor: &dyn GoalExecutorPort,
    g: &mut Goal,
    last: Option<String>,
    now: i64,
) {
    if last == g.last {
        return;
    }
    let unsent = last
        .as_deref()
        .is_some_and(|key| executor.sample(&g.thread_id, key, now).state == Outcome::NotSent);
    if let Some(budget) = g.budget.as_mut().filter(|_| unsent) {
        budget.last_request += 1;
    }
    g.last = last;
}

/// True while a coordinator request holds the slot.
pub(super) fn sent(g: &Goal) -> bool {
    g.coordination
        .as_ref()
        .is_some_and(|c| c.state == CoordinationState::Sent)
}

/// Ends an open coordinator request on a user stop or cancel, or after `LIVE_TIMEOUT_MS`. The
/// stop is best effort: the question stays for a person, and a late turn becomes an allowed last
/// turn (`commands::answer_room_ready`).
pub(super) fn withdraw(executor: &mut dyn GoalExecutorPort, g: &mut Goal, now: i64) {
    let Some(request) = g.coordination.as_mut() else {
        return;
    };
    request.state = CoordinationState::Failed;
    let key = request.key.clone();
    let _ = executor.stop(&g.thread_id, &key);
    g.record_event(
        EventKind::Status,
        "조정 AI 요청 중지 · 사용자 결정 필요",
        now,
    );
}

/// The goal has a question that the coordinator can still answer. `pace` uses the same rule.
pub(super) fn may_start(g: &Goal, now: i64) -> bool {
    g.auto
        && !g.budget_spent(now)
        && g.coordinate
        && g.coordinations < COORDINATION_LIMIT
        && current(g).is_none()
        && !g.needs_user()
        && commands::decision_question(g).is_some()
}

/// Starts one coordinator request. The caller saves the book before it calls `send`.
pub(super) fn start(
    executor: &dyn GoalExecutorPort,
    g: &mut Goal,
    now: i64,
) -> Option<(Room, String)> {
    if !may_start(g, now) {
        return None;
    }
    let question = commands::decision_question(g)?;
    backend_matches(executor, g).ok()?;
    let room = executor.room(&g.thread_id).ok()?;
    if room.busy || room.last != g.last || room.cwd != g.scope || room.target != g.target {
        return None;
    }
    let key = format!("goal-coordination-{}-{}", g.id, g.revision);
    g.coordinations += 1;
    // This request has no `sequence` of its own, so it takes one from the step requests.
    if let Some(budget) = &mut g.budget {
        budget.last_request -= 1;
    }
    g.coordination = Some(Coordination {
        key: key.clone(),
        revision: g.revision,
        state: CoordinationState::Sent,
        at: now,
    });
    g.record_event(EventKind::Status, REQUESTED, now);
    Some((room, prompt(g, &question)))
}

fn prompt(g: &Goal, question: &str) -> String {
    let mut data = json!({"goal": g.goal, "question": question});
    if let Some(task) = g.tasks.get(g.index) {
        data["current"] = json!(task);
    }
    if let Some(guidance) = &g.guidance {
        data["guidance"] = json!(guidance);
    }
    format!(
        r#"프로젝트 조정 역할이다. 명령, 도구 실행, 파일 변경, 외부 게시는 금지한다. 담당 작업이 아래 question을 남기고 멈췄다. goal과 사용자가 직접 입력한 guidance가 위임 범위다. 범위 안에서 정할 수 있으면 선택과 이유를 짧게 답한다. 새 권한, 새 범위, 복구할 수 없는 손실 위험, 머지·게시처럼 위임되지 않은 조작, 사용자만 아는 정보가 필요하면 답하지 않고 사용자에게 넘긴다. 이 답은 권한을 추가하지 않는다.
{data}
마지막 답은 JSON 객체 하나로 보낸다. 범위 안이면 {{"answer":"선택과 이유"}}, 사용자 결정이 필요하면 {{"needsUser":true,"reason":"이유"}}이다."#
    )
}

/// Reads the open request once. Returns true when the goal changed.
pub(super) fn observe(
    book: &mut Book,
    index: usize,
    executor: &mut dyn GoalExecutorPort,
    now: i64,
) -> bool {
    let g = &book.goals[index];
    let Some(request) = g.coordination.clone() else {
        return false;
    };
    let sample = executor.sample(&g.thread_id, &request.key, now);
    // Only a turn that ran is the last turn of the room. A request that never ran leaves `last`.
    let ran = matches!(
        sample.state,
        Outcome::Complete { .. } | Outcome::Failed | Outcome::Stopped
    );
    let state = match sample.state {
        Outcome::Live if now - request.at < LIVE_TIMEOUT_MS => return false,
        Outcome::Live => {
            withdraw(executor, &mut book.goals[index], now);
            return true;
        }
        Outcome::Missing if now - request.at < MISSING_TIMEOUT_MS => return false,
        Outcome::Complete {
            exact: true,
            answer,
        } => answer_state(book, index, executor, &answer, now),
        _ => CoordinationState::Failed,
    };
    let g = &mut book.goals[index];
    if ran {
        g.last = Some(request.key.clone());
    }
    if let Some(coordination) = &mut g.coordination {
        coordination.state = state;
    }
    let message = match state {
        CoordinationState::Answered => "조정 AI 답변 확인",
        CoordinationState::Escalated => "조정 AI · 사용자 결정 필요",
        _ => "조정 AI 답변 없음 · 사용자 결정 필요",
    };
    g.record_event(EventKind::Status, message, now);
    true
}

fn answer_state(
    book: &mut Book,
    index: usize,
    executor: &mut dyn GoalExecutorPort,
    answer: &str,
    now: i64,
) -> CoordinationState {
    let reply = serde_json::from_str::<Value>(answer.trim()).unwrap_or_default();
    let Some(text) = reply["answer"]
        .as_str()
        .filter(|_| reply.get("needsUser").is_none_or(|value| value == false))
    else {
        return CoordinationState::Escalated;
    };
    let g = &mut book.goals[index];
    let Some(request) = g.coordination.as_mut() else {
        return CoordinationState::Failed;
    };
    // The request ended: it no longer holds the slot, and it is the last turn of the room.
    request.state = CoordinationState::Answered;
    let (key, revision) = (request.key.clone(), request.revision);
    g.last = Some(key);
    let params = commands::CoordinatorAnswer {
        id: g.id.clone(),
        revision,
        plan_version: g.plan_version,
        task_id: g.tasks.get(g.index).map(|task| task.id.clone()),
        answer: text.to_owned(),
    };
    let before = book.clone();
    // The question may be gone: answered by a person, cancelled, stopped or replanned.
    if commands::advise(book, executor, &params, now).is_err() {
        *book = before;
        return CoordinationState::Failed;
    }
    CoordinationState::Answered
}
