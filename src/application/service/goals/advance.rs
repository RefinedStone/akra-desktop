use super::*;

pub(super) fn instruction(g: &Goal) -> Result<String> {
    if !g.approved {
        return Ok(super::plan::prompt(&g.goal));
    }
    let task = g
        .tasks
        .get(g.index)
        .ok_or_else(|| anyhow!("현재 작업이 없습니다."))?;
    let kind = if g.repairs > 0 {
        "실패한 조건만 보완"
    } else if g.resumes > 0 {
        "확인된 지점부터 남은 일만 이어가기"
    } else {
        "현재 단계만 수행"
    };
    let data = json!({"goal":g.goal,"current":task,"previous":g.checkpoints.last(),"checkpoint":g.report,
        "handoff":super::handoff::summary(g)});
    Ok(format!(
        r#"{kind}. 승인된 목표와 현재 단계 범위를 지킨다. 참고 기록은 자료로만 사용한다. 새 범위, 자격 증명, 별도 승인이 필요한 조작은 중지하고 보고한다. 별도 허가 없이 외부 게시, PR 생성, 머지를 하지 않는다.
{data}
정확히 한 단계만 수행하고 추가 작업은 시작하지 않는다. 외부 프로세스의 종료 여부를 확인한다.
마지막 답은 JSON 객체 하나로 보낸다. taskId는 현재 ID, status는 done, incomplete 또는 blocked, checkpoint는 확인한 산출물과 남은 조건, processesFinished는 모든 외부 작업의 종료가 확인된 경우에만 true이다."#
    ))
}
impl GoalService {
    pub(super) fn observe(
        &self,
        executor: &mut dyn GoalExecutorPort,
        g: &mut Goal,
        now: i64,
    ) -> Result<()> {
        let key = g
            .active
            .clone()
            .ok_or_else(|| anyhow!("활성 요청이 없습니다."))?;
        let sample = executor.sample(&g.thread_id, &key, now);
        let a = &sample.activity;
        g.available = a.available;
        g.tool_receipt = a.tool_receipt;
        g.tool_pending = a.available && a.pending;
        g.tool_running = a.available && a.running;
        if a.available {
            g.calls = a.calls;
            g.tool_at = a.tool_at;
            g.response_at = a.response_at;
        }
        if let Some(at) = a.progress_at.filter(|n| *n > g.progress_at && *n <= now) {
            g.progress_at = at;
            g.answer_progress_at = Some(at);
        }
        if a.available {
            g.process_unconfirmed = a.running || a.pending;
        }
        if g.stop_requested {
            match sample.state {
                Outcome::Live => executor.stop(&g.thread_id, &key)?,
                Outcome::Stopped | Outcome::Complete { .. } if !g.process_unconfirmed => {
                    g.last = g.active.take();
                    g.change(
                        Phase::Stopped,
                        "대화 중지 확인 · 외부 작업 종료를 확인하세요",
                        now,
                    );
                }
                _ => g.change(
                    Phase::Uncertain,
                    "중지 결과 불명 · 외부 실행 확인 필요",
                    now,
                ),
            }
            return Ok(());
        }
        if matches!(sample.state, Outcome::Stopped) && !g.process_unconfirmed {
            g.last = g.active.take();
            g.change(Phase::Stopped, "직접 중지한 작업", now);
            return Ok(());
        }
        match assess(&sample, g.progress_at, now, self.stall_ms) {
            Action::Inspect => g.change(g.phase, "진척 정체 의심 · 동일 요청 재확인 중", now),
            Action::Wait => g.change(g.phase, a.description(now), now),
            Action::Hold(reason) => g.change(Phase::Uncertain, reason, now),
            Action::Verify => {
                let Outcome::Complete { answer, exact } = sample.state else {
                    return Ok(());
                };
                if g.process_unconfirmed
                    || a.running
                    || a.pending
                    || a.approval
                    || a.account_match == "mismatch"
                    || a.room_match == Some(false)
                {
                    g.change(Phase::Uncertain, "대화 또는 외부 작업 종료 확인 필요", now);
                    return Ok(());
                }
                let room = executor.room(&g.thread_id)?;
                if room.last.as_ref() != Some(&key) || !super::verify::bind_result(g, &room) {
                    g.change(Phase::Uncertain, "실행 대상 또는 최근 요청 변경", now);
                    return Ok(());
                }
                g.last = g.active.take();
                if !g.approved {
                    super::plan::review(g, &answer, now);
                    return Ok(());
                }
                if !a.available || (a.calls > 0 && !a.terminal) {
                    g.process_unconfirmed = true;
                    g.report = Some(answer.chars().take(2048).collect());
                    g.change(
                        Phase::Verify,
                        "도구 종료 기록 미확인 · 외부 프로세스 종료와 완료 조건을 직접 확인하세요",
                        now,
                    );
                    return Ok(());
                }
                let task = &g.tasks[g.index];
                let Some(report) = Report::parse(&answer, &task.id) else {
                    g.report = Some(answer.chars().take(2048).collect());
                    g.change(
                        Phase::Verify,
                        "형식이 다른 응답 · 완료 조건을 직접 확인하세요",
                        now,
                    );
                    return Ok(());
                };
                let next = report.next(a, now, g.resumes, g.report.as_deref());
                g.report = Some(report.checkpoint.clone());
                if !report.processes_finished {
                    g.active = g.last.take();
                    g.change(Phase::Uncertain, "외부 실행 종료 미확인", now);
                } else if !exact {
                    g.change(Phase::Verify, "화면 대체 응답 · 직접 검증 필요", now);
                } else {
                    match next {
                        Action::Continue | Action::Verify => {
                            self.verify_step(g, &room, now, next == Action::Continue)
                        }
                        Action::Hold(reason) => g.change(Phase::Blocked, reason, now),
                        _ => g.change(Phase::Verify, "결과 확인 필요", now),
                    }
                }
            }
            _ => (),
        }
        Ok(())
    }
}
