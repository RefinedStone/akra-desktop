use super::*;
pub(super) fn apply(
    book: &mut Book,
    executor: &mut dyn GoalExecutorPort,
    p: &Value,
    now: i64,
) -> Result<()> {
    let action = p["action"].as_str().unwrap_or_default();
    if action == "handoff" {
        return super::handoff::prepare(book, executor, p, now);
    }
    let g = book
        .goals
        .iter_mut()
        .find(|g| p["id"] == g.id)
        .ok_or_else(|| anyhow!("목표를 찾을 수 없습니다."))?;
    if action == "approve"
        && g.approved
        && g.plan_version > 0
        && p["revision"].as_u64() == Some(g.plan_version)
    {
        return Ok(());
    }
    ensure!(
        p["revision"].as_u64() == Some(g.revision),
        "다른 창에서 변경됐습니다. 최신 상태를 확인하세요."
    );
    ensure!(
        !g.handoff_pending() || matches!(action, "check" | "cancel"),
        "새 대화의 실행권을 먼저 확인하세요."
    );
    ensure!(
        action != "cancel"
            || !g
                .handoff
                .as_ref()
                .is_some_and(|handoff| handoff.stage == RoomHandoffStage::Attaching),
        "대상 대화의 연결 확인이 진행 중입니다."
    );
    use Phase::*;
    if g.process_unconfirmed
        && g.active.is_none()
        && matches!(action, "confirm" | "rework" | "cancel")
    {
        let room = executor.room(&g.thread_id)?;
        ensure!(
            p["confirmed"] == true && !room.busy && room.last == g.last && room.target == g.target,
            "동일한 방에서 외부 실행이 종료됐음을 먼저 확인하세요."
        );
        g.process_unconfirmed = false;
    }
    match action {
        "check" => {
            let _ = executor.room(&g.thread_id)?;
        }
        "edit" if super::plan::can_edit(g) => super::plan::edit(g, p, now)?,
        "approve" if g.phase == Review => super::plan::approve(g, now)?,
        "pause" if matches!(g.phase, Queued | Running | Planning) => {
            if let Some(status) = &mut g.recovery {
                status.state = RecoveryState::AwaitingUser;
                status.next_action = RecoveryAction::Confirm;
                status.next_check_at = None;
            }
            g.change(Paused, "사용자 일시정지 · 진행 중 요청은 유지", now)
        }
        "resume" if g.phase == Paused => {
            let phase = if g.active.is_none() {
                Queued
            } else if g.approved {
                Running
            } else {
                Planning
            };
            g.change(phase, "사용자 재개", now);
        }
        "resume" if g.phase == Blocked && g.active.is_none() => {
            if g.approved {
                g.change(Verify, "남은 조건을 확인한 뒤 보완을 요청하세요", now)
            } else {
                g.change(Review, "계획 검토 대기", now)
            }
        }
        "stop"
            if g.active.is_some()
                && (matches!(g.phase, Running | Planning | Paused)
                    || g.phase == Uncertain
                        && g.recovery.is_some_and(|status| status.can_stop)) =>
        {
            g.stop_requested = true;
            g.change(Stopping, "중지 요청 기록", now);
        }
        "confirm" if g.phase == Verify && g.active.is_none() => {
            ensure!(
                !g.pending_evidence
                    && g.verification.as_ref().is_none_or(|record| {
                        matches!(
                            record.status,
                            CriterionStatus::Passed | CriterionStatus::Unavailable
                        ) && record.criteria.iter().all(|criterion| {
                            criterion.status == CriterionStatus::Passed
                                || (criterion.status == CriterionStatus::Unavailable
                                    && criterion.source == CriterionSource::UserReview)
                        })
                    }),
                "검증이 끝나거나 미충족 조건을 보완한 뒤 확인하세요."
            );
            g.finish_step(now);
        }
        "rework" if g.phase == Verify && g.active.is_none() => {
            g.verification = None;
            if let Some(attempt) = g
                .continuations
                .last_mut()
                .filter(|attempt| attempt.sequence.is_none())
            {
                attempt.remaining = None;
            }
            g.repairs = g
                .repairs
                .checked_add(1)
                .ok_or_else(|| anyhow!("보완 횟수 초과"))?;
            g.change(Queued, "사용자 보완 요청", now);
        }
        "cancel"
            if matches!(
                g.phase,
                Uncertain | Blocked | Stopped | Paused | Queued | Review | Verify
            ) =>
        {
            if g.active.is_some() {
                ensure!(
                    g.phase == Uncertain
                        && p["confirmed"] == true
                        && !executor.room(&g.thread_id)?.busy,
                    "진행 중인 요청을 먼저 중지하세요."
                );
            }
            g.active = None;
            g.recovery = None;
            g.change(Cancelled, "사용자 취소", now);
        }
        _ => anyhow::bail!("현재 상태에서는 이 작업을 수행할 수 없습니다."),
    }
    Ok(())
}
