use super::*;
use crate::domain::delegation::AccountMatch;
use crate::domain::goal_orchestration::model::ExecutionTarget;

pub(super) fn open(
    executor: &mut dyn GoalExecutorPort,
    verifier: &dyn GoalVerifierPort,
    g: &mut Goal,
    now: i64,
) -> Result<()> {
    ensure!(
        g.approved
            && g.auto
            && g.auto_handoff
            && g.handoff_used
            && g.phase == Phase::Blocked
            && !g.stop_requested
            && g.active.is_none()
            && !g.process_unconfirmed
            && !g.human_boundary_pending()
            && !g.handoff_pending(),
        "자동 인계 권한 없음"
    );
    backend_matches(executor, g)?;
    let room = executor.room(&g.thread_id)?;
    ensure!(
        !room.busy
            && room.last == g.last
            && room.target == g.target
            && g.target.is_some()
            && room.cwd == g.scope
            && room.host == g.host
            && room.backend == g.backend,
        "기존 실행 환경 변경"
    );
    validate_termination(executor, g, now)?;
    validate_artifacts(verifier, g, &room)?;
    let key = g.last.as_deref().ok_or_else(|| anyhow!("기존 요청 없음"))?;
    ensure!(
        executor.room_exhausted(&g.thread_id, key),
        "대화 한도 미확인"
    );
    // Creation is idempotent by source request. A crash before the following
    // save repeats the lookup against the same durable client request binding.
    let to = executor.open_successor(&g.thread_id, key)?;
    ensure!(
        to != g.thread_id && !g.previous_rooms.contains(&to),
        "기존 대화 재사용 불가"
    );
    validate_rooms(executor, g, &to)?;
    g.handoff = Some(RoomHandoff {
        from: g.thread_id.clone(),
        to,
        stage: RoomHandoffStage::Prepared,
        requested_at: now,
        first_attempt: None,
        received_at: None,
        verified_at: None,
    });
    g.change_with_event(
        Phase::Blocked,
        "새 대화 생성 확인 · 계정 연결 대기",
        now,
        EventKind::Followup,
    );
    Ok(())
}

pub(super) fn prepare(
    book: &mut Book,
    executor: &dyn GoalExecutorPort,
    verifier: &dyn GoalVerifierPort,
    p: &Value,
    now: i64,
) -> Result<()> {
    let to = p["threadId"].as_str().unwrap_or_default();
    ensure!(
        p["confirmed"] == true
            && !to.is_empty()
            && !book.goals.iter().any(|g| g.thread_id == to
                || g.previous_rooms.iter().any(|t| t == to)
                || g.handoff.as_ref().is_some_and(|handoff| handoff.to == to)),
        "기존 실행 종료와 새 대화를 확인하세요."
    );
    ensure!(
        !book.goals.iter().any(|g| p["id"] != g.id && g.holds_slot()),
        "다른 목표가 실행 중입니다."
    );
    let g = book
        .goals
        .iter_mut()
        .find(|g| p["id"] == g.id && p["revision"] == g.revision)
        .ok_or_else(|| anyhow!("목표나 버전이 변경됐습니다."))?;
    ensure!(
        g.approved
            && commands::decision_question(g).is_none()
            && !g.human_boundary_pending()
            && !g.opening_room
            && !g.handoff_pending()
            && g.active.is_none()
            && g.pull.is_none()
            && matches!(g.phase, Phase::Stopped | Phase::Blocked),
        "인계할 수 없는 상태입니다."
    );
    let room = validate_rooms(executor, g, to)?;
    validate_termination(executor, g, now)?;
    validate_artifacts(verifier, g, &room)?;
    g.terminal_evidence_key = g.last.clone();
    g.handoff = Some(RoomHandoff {
        from: g.thread_id.clone(),
        to: to.to_owned(),
        stage: RoomHandoffStage::Prepared,
        requested_at: now,
        first_attempt: None,
        received_at: None,
        verified_at: None,
    });
    g.process_unconfirmed = false;
    g.change_with_event(
        Phase::Blocked,
        "인계 요청 저장 · 대상 방 확인 대기",
        now,
        EventKind::Followup,
    );
    Ok(())
}

fn destination(g: &Goal, to: &str) -> Result<ExecutionTarget> {
    let mut target = g
        .target
        .clone()
        .ok_or_else(|| anyhow!("기존 실행 계정 미확인"))?;
    target.thread_id = to.to_owned();
    target.conversation_id = None;
    Ok(target)
}

fn validate_rooms(executor: &dyn GoalExecutorPort, g: &Goal, to: &str) -> Result<Room> {
    backend_matches(executor, g)?;
    executor.goal_support()?;
    let old = executor.room(&g.thread_id)?;
    let new = executor.room(to)?;
    let expected = destination(g, to)?;
    ensure!(
        old.last == g.last
            && old.target == g.target
            && new.last.is_none()
            && new.target.as_ref().is_none_or(|target| target == &expected)
            && old.remote == new.remote
            && [&old, &new]
                .iter()
                .all(|r| !r.busy && r.host == g.host && r.backend == g.backend && r.cwd == g.scope),
        "빈 방과 기존 실행 환경을 확인하세요."
    );
    Ok(new)
}

fn validate_termination(executor: &dyn GoalExecutorPort, g: &Goal, now: i64) -> Result<()> {
    let key = g
        .last
        .as_deref()
        .ok_or_else(|| anyhow!("이전 실행 미확인"))?;
    ensure!(
        super::reconciliation::may_continue(executor, g),
        "기존 호스트 실행 확인 필요"
    );
    let prior = executor.sample(&g.thread_id, key, now);
    let a = prior.activity;
    let unsent = prior.state == Outcome::NotSent
        && !a.terminal_write_failed
        && a.retry_at.is_none()
        && !a.identity_unconfirmed;
    let host_terminated = if a.available {
        a.calls == 0 || a.terminal
    } else {
        // The prior observation is usable only for this stored terminal request.
        g.terminal_evidence_key.as_deref() == Some(key)
    };
    ensure!(
        (unsent
            || matches!(
                prior.state,
                Outcome::Stopped | Outcome::Complete { exact: true, .. }
            ) && host_terminated)
            && !a.running
            && !a.pending
            && !a.approval
            && a.account_match != AccountMatch::Mismatch
            && a.room_match != Some(false),
        "이전 실행의 종료를 확인하지 못했습니다."
    );
    Ok(())
}

/// Finishes the step and accepts what it changed in the artifacts of earlier verified steps, but
/// only while their file criteria still pass. A broken artifact keeps its old digest, so a handoff
/// is refused.
pub(super) fn finish_step(
    verifier: &dyn GoalVerifierPort,
    g: &mut Goal,
    room: &Room,
    completion: StepCompletion,
    now: i64,
) {
    let (earlier, index) = (g.verified_steps.len(), g.index);
    g.finish_step(completion, now);
    if g.index == index {
        return;
    }
    for record in &mut g.verified_steps[..earlier] {
        if record.artifact_digest.is_some()
            && let Some(task) = g.tasks.iter().find(|task| task.id == record.task_id)
            && verifier.artifact_criteria_pass(room, task)
            && let Some(current) = verifier.artifact_digest(room, task)
        {
            record.artifact_digest = Some(current);
        }
    }
}

fn validate_artifacts(verifier: &dyn GoalVerifierPort, g: &Goal, room: &Room) -> Result<()> {
    for record in &g.verified_steps {
        if let Some(expected) = &record.artifact_digest {
            let task = g.tasks[..g.index.min(g.tasks.len())]
                .iter()
                .find(|task| task.id == record.task_id)
                .ok_or_else(|| anyhow!("검증한 작업 범위가 바뀌었습니다."))?;
            ensure!(
                verifier.artifact_digest(room, task).as_ref() == Some(expected),
                "완료한 작업의 산출물이 변경됐습니다."
            );
        }
    }
    Ok(())
}

pub(super) fn begin(
    executor: &dyn GoalExecutorPort,
    verifier: &dyn GoalVerifierPort,
    g: &mut Goal,
    now: i64,
) -> Result<()> {
    let to = &g
        .handoff
        .as_ref()
        .ok_or_else(|| anyhow!("인계 요청 없음"))?
        .to;
    let new = validate_rooms(executor, g, to)?;
    validate_termination(executor, g, now)?;
    validate_artifacts(verifier, g, &new)?;
    g.handoff.as_mut().expect("validated handoff").stage = RoomHandoffStage::Attaching;
    g.change(
        Phase::Blocked,
        "기존 요청 종료 확인 · 대상 방 연결 확인 중",
        now,
    );
    Ok(())
}

pub(super) fn reconcile(
    executor: &dyn GoalExecutorPort,
    verifier: &dyn GoalVerifierPort,
    g: &mut Goal,
    now: i64,
) {
    let Some(handoff) = &g.handoff else { return };
    let to = handoff.to.clone();
    let result = validate_rooms(executor, g, &to).and_then(|room| {
        validate_termination(executor, g, now)?;
        validate_artifacts(verifier, g, &room)?;
        room.target
            .ok_or_else(|| anyhow!("대상 방의 실행 계정 미확인"))
    });
    let Ok(target) = result else {
        hold(g, now);
        return;
    };
    g.previous_rooms
        .push(std::mem::replace(&mut g.thread_id, to));
    g.last = None;
    g.terminal_evidence_key = None;
    g.stop_requested = false;
    g.target = Some(target);
    g.handoff.as_mut().expect("validated handoff").stage = RoomHandoffStage::Ready;
    g.change_with_event(
        Phase::Queued,
        "같은 계정으로 실행권 이전 · 요청 수신 대기",
        now,
        EventKind::Followup,
    );
}

pub(super) fn hold(g: &mut Goal, now: i64) {
    if let Some(handoff) = &mut g.handoff {
        handoff.stage = RoomHandoffStage::Unconfirmed;
    }
    g.change(
        Phase::Blocked,
        "이전 실행 종료와 산출물, 새 방의 계정 연결을 확인하세요",
        now,
    );
}

pub(super) fn summary(g: &Goal) -> Option<Value> {
    if g.previous_rooms.is_empty() || g.last.is_some() {
        return None;
    }
    let done = g
        .tasks
        .iter()
        .zip(&g.checkpoints)
        .map(|(t, c)| {
            let proof = g.verified_steps.iter().find(|proof| proof.task_id == t.id);
            let tree = proof
                .and_then(|proof| proof.source.as_ref())
                .map(|source| &source.tree);
            let mut completed = json!({"id":t.id,"verified":c.chars().take(512).collect::<String>(),
                "planVersion": proof.map(|p| p.plan_version), "verifiedTree": tree});
            if let Some(confirmation) = proof.and_then(|proof| proof.user_confirmation.as_ref()) {
                let checkpoint = completed
                    .as_object_mut()
                    .and_then(|value| value.remove("verified"));
                completed["checkpoint"] = json!(checkpoint);
                completed["userConfirmedFiles"] = json!({
                    "confirmedAt": confirmation.confirmed_at,
                    "criteria": confirmation.criteria,
                    "machineStatus": "unavailable",
                });
            }
            completed
        })
        .collect::<Vec<_>>();
    Some(json!({
        "planVersion": g.plan_version,
        "completed": done, "verification": g.verification, "resumesUsed": g.resumes,
        "probesUsed":g.probes,"reconnectsUsed":g.reconnects,
        "taskId":g.tasks.get(g.index).map(|t|&t.id),
        "repairsUsed": g.repairs, "approved": g.approved, "publicationAllowed": false,
    }))
}
