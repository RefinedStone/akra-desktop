use super::*;
use crate::domain::delegation::AccountMatch;

// Transfer only the execution right. The destination must prove account identity again before sending.
pub(super) fn transfer(
    book: &mut Book,
    executor: &mut dyn GoalExecutorPort,
    p: &Value,
    now: i64,
) -> Result<()> {
    let to = p["threadId"].as_str().unwrap_or_default();
    ensure!(
        p["confirmed"] == true
            && !to.is_empty()
            && !book
                .goals
                .iter()
                .any(|g| g.thread_id == to || g.previous_rooms.iter().any(|t| t == to)),
        "기존 실행 종료와 새 대화를 확인하세요."
    );
    let g = book
        .goals
        .iter_mut()
        .find(|g| p["id"] == g.id && p["revision"] == g.revision)
        .ok_or_else(|| anyhow!("목표나 버전이 변경됐습니다."))?;
    ensure!(
        g.approved && g.active.is_none() && matches!(g.phase, Phase::Stopped | Phase::Blocked),
        "인계할 수 없는 상태입니다."
    );
    let key = g
        .last
        .as_deref()
        .ok_or_else(|| anyhow!("이전 실행 미확인"))?;
    let old = executor.room(&g.thread_id)?;
    let new = executor.room(to)?;
    ensure!(
        old.last == g.last
            && new.last.is_none()
            && old.remote == new.remote
            && [&old, &new]
                .iter()
                .all(|r| !r.busy && r.host == g.host && r.backend == g.backend && r.cwd == g.scope),
        "빈 방과 기존 실행 환경을 확인하세요."
    );
    let prior = executor.sample(&g.thread_id, key, now);
    let a = prior.activity;
    ensure!(
        matches!(
            prior.state,
            Outcome::Stopped | Outcome::Complete { exact: true, .. }
        ) && !a.running
            && !a.pending
            && !a.approval
            && a.account_match != AccountMatch::Mismatch
            && a.room_match != Some(false),
        "이전 실행의 종료를 확인하지 못했습니다."
    );
    executor.transfer(&g.thread_id, to)?;
    g.previous_rooms
        .push(std::mem::replace(&mut g.thread_id, to.into()));
    g.last = None;
    g.stop_requested = false;
    g.target = executor.room(to)?.target;
    g.change(
        Phase::Queued,
        "같은 계정으로 인계 대기 · 전송 및 진척 미확인",
        now,
    );
    Ok(())
}

pub(super) fn summary(g: &Goal) -> Option<Value> {
    if g.previous_rooms.is_empty() || g.last.is_some() {
        return None;
    }
    let done = g
        .tasks
        .iter()
        .zip(&g.checkpoints)
        .map(|(t, c)| json!({"id":t.id,"verified":c.chars().take(512).collect::<String>()}))
        .collect::<Vec<_>>();
    Some(
        json!({"completed":done,"resumesUsed":g.resumes,"repairsUsed":g.repairs,"approved":g.approved}),
    )
}
