use super::*;
use crate::application::port::inbound::goal_host_port::GoalConfirmation;
pub(super) fn apply(
    service: &GoalService,
    book: &mut Book,
    executor: &mut dyn GoalExecutorPort,
    command: &GoalChange,
    now: i64,
) -> Result<()> {
    use GoalOperation::*;
    let action = &command.operation;
    if let Handoff(to) = action {
        return super::handoff::prepare(
            book,
            executor,
            service.verifier.as_ref(),
            command,
            to,
            now,
        );
    }
    let index = book
        .goals
        .iter()
        .position(|g| command.id == g.id)
        .ok_or_else(|| anyhow!("목표를 찾을 수 없습니다."))?;
    let gate = project_gate(&book.goals, &book.goals[index]);
    let g = &mut book.goals[index];
    if matches!(action, Approve)
        && g.approved
        && g.plan_version > 0
        && command.revision == g.plan_version
    {
        return Ok(());
    }
    ensure!(
        command.revision == g.revision,
        "다른 창에서 변경됐습니다. 최신 상태를 확인하세요."
    );
    if g.approved
        && let Some(reason) = gate.hold_reason()
    {
        if matches!(action, Resume | Confirm(_) | Rework { .. } | LinkPr(_)) {
            anyhow::bail!(reason);
        }
        if matches!(action, Check)
            && (g.pull.is_some() || g.phase == Phase::Verify && g.active.is_none())
        {
            return Ok(());
        }
    }
    if let Capacity(change) = action {
        backend_matches(executor, g)?;
        let room = executor.room(&g.thread_id)?;
        ensure!(
            !room.remote && room.host == g.host && room.cwd == g.scope && room.target == g.target,
            "기존 방과 호스트를 확인하세요"
        );
        return executor.configure_capacity(&g.thread_id, change);
    }
    if let LinkPr(link) = action {
        return super::pull::link(executor, g, link, now);
    }
    // A coordinator request is not `active`, so the stop below cannot reach it (#3744).
    if matches!(action, Stop | Cancel { .. }) && super::coordinate::sent(g) {
        super::coordinate::withdraw(executor, g, now);
        if matches!(action, Stop) {
            return Ok(());
        }
    }
    let human_answer = matches!(action, Answer(_)) && g.human_boundary_pending();
    ensure!(
        !g.human_boundary_pending() || !matches!(action, Confirm(_) | Rework { .. } | Resume),
        "원본 응답과 외부 실행 종료 확인 뒤 질문에 직접 답하세요."
    );
    if matches!(action, Confirm(_) | Rework { .. } | Resume | Answer(_))
        && matches!(g.phase, Phase::Blocked | Phase::Verify)
        && pr_evidence_required(g)
        && !human_answer
    {
        anyhow::bail!("먼저 PR을 연결해 확인하세요");
    }
    if g.pull.is_some() {
        if matches!(action, Check) && g.phase == Phase::Blocked {
            super::pull::reconcile(service, executor, g, now);
            return Ok(());
        }
        ensure!(
            human_answer || matches!(action, Cancel { .. } | Auto(_)),
            "연결된 PR 검증 중 · 전송 중단"
        );
    }
    ensure!(
        !g.handoff_pending() || matches!(action, Check | Cancel { .. }),
        "새 대화의 실행권을 먼저 확인하세요."
    );
    ensure!(
        !matches!(action, Cancel { .. })
            || !g
                .handoff
                .as_ref()
                .is_some_and(|handoff| handoff.stage == RoomHandoffStage::Attaching),
        "대상 대화의 연결 확인이 진행 중입니다."
    );
    use Phase::*;
    ensure!(
        !g.opening_room || matches!(action, Check | Cancel { .. } | Auto(_) | AutoHandoff(_)),
        "새 대화 생성 확인 중"
    );
    if matches!(action, Confirm(_) | Rework { .. } | Cancel { .. }) && g.execution.is_some() {
        ensure!(
            super::reconciliation::may_continue(executor, g),
            "기존 호스트 실행 확인 필요"
        );
    }
    if matches!(action, Confirm(GoalConfirmation::UnavailableFiles)) {
        ensure!(
            !g.process_unconfirmed,
            "동일한 방에서 외부 실행이 종료됐음을 먼저 확인하세요."
        );
    }
    if g.process_unconfirmed
        && g.active.is_none()
        && matches!(action, Confirm(_) | Rework { .. } | Cancel { .. })
    {
        let room = executor.room(&g.thread_id)?;
        ensure!(
            matches!(
                action,
                Confirm(GoalConfirmation::Explicit)
                    | Cancel { confirmed: true }
                    | Rework { confirmed: true }
            ) && !room.busy
                && room.last == g.last
                && room.target == g.target,
            "동일한 방에서 외부 실행이 종료됐음을 먼저 확인하세요."
        );
        g.process_unconfirmed = false;
    }
    g.preserve_failed_verification();
    match action {
        Answer(reply) => {
            ensure!(
                decision_question(g).is_some(),
                "현재 단계의 질문과 답변을 확인하세요."
            );
            // A stopped coordinator may have finished after the stop. Pin
            // the validated room cursor so the next dispatch sees that turn.
            let last = answer_room_ready(executor, g, now)?;
            super::coordinate::advance_cursor(executor, g, last, now);
            g.awaiting_decision = false;
            let guidance = match &g.guidance {
                Some(prior) => format!("{prior}\n{reply}"),
                None => reply.to_owned(),
            };
            ensure!(
                guidance.len() <= 16000,
                "이 목표의 답변 기록 한도를 초과했습니다."
            );
            g.guidance = Some(guidance);
            g.resumes = 0;
            g.repairs = 0;
            g.verification = None;
            if human_answer && (pr_evidence_required(g) || g.pull.is_some()) {
                if let Some(binding) = g.pull.as_mut() {
                    binding.next_check_at = now;
                }
                g.change(Blocked, "사용자 답변 반영 · PR 완료 증거 확인 대기", now);
            } else {
                g.change(Queued, "사용자 답변 반영 · 현재 단계 재개 대기", now);
            }
        }
        RetryNotSent => retry_unsent(g, executor, now)?,
        ConfirmProcesses if g.phase == Uncertain && g.process_unconfirmed && g.active.is_some() => {
            ensure!(
                g.approved
                    && !g.stop_requested
                    && !g.pending_evidence
                    && g.verification.is_none()
                    && g.host_evidence == HostEvidence::Legacy
                    && g.recovery.is_some_and(|s| s.state == RecoveryState::Ended),
                "종료된 요청의 외부 실행을 먼저 확인하세요."
            );
            let key = g.active.as_deref().expect("active request");
            let sample = executor.sample(&g.thread_id, key, now);
            let Outcome::Complete {
                answer,
                exact: true,
            } = sample.state
            else {
                anyhow::bail!("원본 종료 응답이 필요합니다.");
            };
            ensure!(
                !sample.activity.available
                    && !sample.activity.running
                    && !sample.activity.pending
                    && !sample.activity.approval
                    && !sample.activity.terminal_write_failed
                    && g.current_report(&answer)
                        .is_some_and(|r| r.processes_finished),
                "기존 실행과 종료 기록을 다시 확인하세요."
            );
            // Work on a copy until all target, last-turn and host checks succeed.
            let mut candidate = g.clone();
            candidate.last = candidate.active.take();
            candidate.report = Some(answer.chars().take(2048).collect());
            service.recheck_processes(
                executor,
                &mut candidate,
                now,
                verify::ProcessCheck::Manual,
            )?;
            *g = candidate;
        }
        ConfirmProcesses | Check
            if g.phase == Verify
                && (g.process_unconfirmed || g.human_boundary_pending())
                && g.active.is_none()
                && !g.pending_evidence
                && g.verification.is_none() =>
        {
            let manual = matches!(action, ConfirmProcesses);
            service.recheck_processes(
                executor,
                g,
                now,
                if manual {
                    verify::ProcessCheck::Manual
                } else {
                    verify::ProcessCheck::Observe
                },
            )?;
        }
        Check => {
            let _ = executor.room(&g.thread_id)?;
            g.recheck_completion(now);
        }
        Edit { tasks, reason } if super::plan::can_edit(g) => {
            super::plan::edit(g, tasks, reason.as_deref(), now)?
        }
        Approve if g.phase == Review => super::plan::approve(g, now, "계획 승인 · 실행 순서 대기")?,
        AutoHandoff(enabled) if !matches!(g.phase, Done | Cancelled) && !g.handoff_used => {
            g.auto_handoff = *enabled;
            g.revision += 1;
            g.record_event(
                EventKind::Status,
                if g.auto_handoff {
                    "새 대화 자동 인계 1회 허용"
                } else {
                    "새 대화 자동 인계 해제"
                },
                now,
            );
        }
        Auto(enabled) if !matches!(g.phase, Done | Cancelled) => {
            g.auto = *enabled;
            g.revision += 1;
            let note = if g.auto {
                "완전 자동화 켬"
            } else {
                "완전 자동화 끔"
            };
            g.record_event(EventKind::Status, note, now);
            // An invalid draft stays in review. The person edits it, and the next approval is theirs.
            if g.auto && g.phase == Review {
                let _ = super::plan::approve(g, now, "완전 자동화 · 계획 자동 승인");
            }
        }
        Pause if matches!(g.phase, Queued | Running | Planning) => {
            if let Some(status) = &mut g.recovery {
                status.state = RecoveryState::AwaitingUser;
                status.next_action = RecoveryAction::Confirm;
                status.next_check_at = None;
            }
            g.change(Paused, "사용자 일시정지 · 진행 중 요청은 유지", now)
        }
        Resume if g.phase == Paused => {
            let phase = if g.active.is_none() {
                Queued
            } else if g.approved {
                Running
            } else {
                Planning
            };
            if g.budget_spent(now) {
                g.renew_budget(now);
            }
            g.change(phase, "사용자 재개", now);
        }
        Resume if g.phase == Blocked && g.active.is_none() && decision_question(g).is_none() => {
            let fallback = executor
                .model_fallback(&g.thread_id)
                .filter(|backend| g.approved && *backend != g.backend);
            if g.approved && g.pending_evidence && g.verification.is_none() {
                ensure!(
                    super::reconciliation::may_continue(executor, g),
                    "기존 호스트 실행 확인 필요"
                );
                g.change(Verify, "이전 실행 종료 확인 · 완료 조건 검증", now);
                service.recheck_pending_evidence(executor, g, now)?;
            } else if let Some(fallback) = fallback {
                // A person accepts the page's model for the rest of the goal.
                g.record_event(
                    EventKind::Status,
                    &format!("사용자 확인 · 모델 대체 · {fallback}"),
                    now,
                );
                g.backend = fallback;
                g.change(Queued, "모델 대체 확인 · 현재 단계 재시도 대기", now)
            } else if g.auto && g.pending_continuation().is_some() {
                // The follow-up is checked again right before it is sent.
                g.change(Queued, "사용자 재개 · 이어가기 재확인", now)
            } else if g.approved {
                g.change(Verify, "남은 조건을 확인한 뒤 보완을 요청하세요", now)
            } else {
                g.change(Review, "계획 검토 대기", now)
            }
        }
        Stop if g.active.is_some()
            && (matches!(g.phase, Running | Planning | Paused)
                || g.phase == Uncertain && g.recovery.is_some_and(|status| status.can_stop)) =>
        {
            g.stop_requested = true;
            g.change(Stopping, "중지 요청 기록", now);
        }
        Confirm(confirmation) if g.phase == Verify && g.active.is_none() => {
            let completion = match confirmation {
                GoalConfirmation::UnavailableFiles => StepCompletion::UserConfirmedUnavailableFiles,
                GoalConfirmation::Judgment | GoalConfirmation::Explicit => {
                    StepCompletion::UserConfirmed
                }
            };
            ensure!(
                g.can_finish_step(completion),
                "검증이 끝나거나 미충족 조건을 보완한 뒤 확인하세요."
            );
            let room = if completion == StepCompletion::UserConfirmedUnavailableFiles {
                let Some(room) = service.recheck_unavailable_files(executor, g, now)? else {
                    return Ok(());
                };
                room
            } else {
                let room = executor.room(&g.thread_id)?;
                ensure!(
                    super::changes::recheck_limit(service.verifier.as_ref(), g, &room),
                    "검증 뒤에 파일이 바뀌었습니다. 상태를 다시 확인하세요."
                );
                room
            };
            super::handoff::finish_step(service.verifier.as_ref(), g, &room, completion, now);
        }
        Rework { .. } if g.phase == Verify && g.active.is_none() => {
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
        Cancel { confirmed }
            if matches!(
                g.phase,
                Uncertain | Blocked | Stopped | Paused | Queued | Review | Verify
            ) =>
        {
            if g.active.is_some() {
                ensure!(
                    g.phase == Uncertain && *confirmed && !executor.room(&g.thread_id)?.busy,
                    "진행 중인 요청을 먼저 중지하세요."
                );
            }
            g.active = None;
            g.process_unconfirmed = false;
            g.opening_room = false;
            g.recovery = None;
            g.change(Cancelled, "사용자 취소", now);
        }
        Approve
        | Resume
        | Confirm(_)
        | Rework { .. }
        | Stop
        | Cancel { .. }
        | Pause
        | Auto(_)
        | AutoHandoff(_)
        | Edit { .. }
        | ConfirmProcesses
        | LinkPr(_)
        | Capacity(_)
        | Handoff(_) => anyhow::bail!("현재 상태에서는 이 작업을 수행할 수 없습니다."),
    }
    Ok(())
}

/// The step ended and the same room, account, host and backend can continue it.
fn answer_room_ready(
    executor: &dyn GoalExecutorPort,
    g: &Goal,
    now: i64,
) -> Result<Option<String>> {
    backend_matches(executor, g)?;
    let room = executor.room(&g.thread_id)?;
    ensure!(
        !room.busy
            && (room.last == g.last || super::coordinate::terminal_cursor(executor, g, &room, now))
            && room.target == g.target
            && room.host == g.host
            && room.cwd == g.scope
            && room.backend == g.backend
            && super::reconciliation::may_continue(executor, g),
        "기존 실행 종료와 대화, 계정, 호스트를 확인하세요."
    );
    Ok(room.last)
}

fn pr_evidence_required(g: &Goal) -> bool {
    g.tasks.get(g.index).is_some_and(Task::requires_pull)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CoordinatorAnswer {
    pub id: String,
    pub revision: u64,
    pub plan_version: u64,
    pub task_id: Option<String>,
    pub answer: String,
}

/// Applies the first valid coordinator answer to the current question (#3743). The question is
/// pinned by revision, plan version and step; a later or stale answer finds no question.
pub(super) fn advise(
    book: &mut Book,
    executor: &mut dyn GoalExecutorPort,
    p: &CoordinatorAnswer,
    now: i64,
) -> Result<()> {
    let g = book
        .goals
        .iter_mut()
        .find(|g| p.id == g.id)
        .ok_or_else(|| anyhow!("목표를 찾을 수 없습니다."))?;
    let answer = p.answer.trim();
    let question = decision_question(g);
    let task_id = g.tasks.get(g.index).map(|task| task.id.clone());
    ensure!(
        question.is_some()
            && g.auto
            && !g.needs_user()
            && super::coordinate::current(g).is_none_or(|c| {
                c.state == CoordinationState::Answered && c.revision == g.revision
            })
            && p.revision == g.revision
            && p.plan_version == g.plan_version
            && p.task_id == task_id
            && !answer.is_empty()
            && answer.chars().count() <= 1000,
        "현재 질문의 목표 버전과 단계가 아닙니다."
    );
    let last = answer_room_ready(executor, g, now)?;
    super::coordinate::advance_cursor(executor, g, last, now);
    ensure!(
        g.advice.len() < 32,
        "이 목표의 조정 AI 답변 한도를 초과했습니다."
    );
    g.advice.push(Advice {
        task_id: task_id.unwrap_or_default(),
        plan_version: g.plan_version,
        question: question.unwrap_or_default(),
        answer: answer.to_owned(),
        at: now,
    });
    g.awaiting_decision = false;
    g.resumes = 0;
    g.repairs = 0;
    g.verification = None;
    g.change(
        Phase::Queued,
        "조정 AI 판단 반영 · 현재 단계 재개 대기",
        now,
    );
    Ok(())
}

pub(super) fn decision_question(g: &Goal) -> Option<String> {
    if g.phase != Phase::Blocked
        || !g.approved
        || g.holds_slot()
        || g.stop_requested
        || g.pending_evidence
        || g.last.is_none()
        || g.process_unconfirmed
        || g.pending_continuation().is_some()
        || ((g.pull.is_some() || pr_evidence_required(g)) && !g.human_boundary_pending())
    {
        return None;
    }
    // Older goals kept the question only in the exhausted continuation checkpoint.
    if !g.awaiting_decision
        && !matches!(
            g.reason.as_str(),
            "자동 이어가기 후 미완료 · 사용자 확인 필요"
                | "자동 이어가기 한도 도달 · 미완료 조건을 확인하세요"
        )
    {
        return None;
    }
    g.checkpoint_field("question")
        .or_else(|| g.checkpoint_field("remainingCondition"))
        .or_else(|| g.report.clone())
        .map(|s| s.chars().take(1000).collect())
}

// A positive no-send receipt is not an uncertain delivery. Keep the approved
// plan and task index; only a new explicit user action may allocate a new key.
// Continuation/repair attempts need re-verification, not this path.
pub(super) fn can_retry_not_sent(g: &Goal) -> bool {
    g.phase == Phase::Uncertain
        && g.active.is_some()
        && (if g.approved {
            g.last.is_some()
                && g.target
                    .as_ref()
                    .is_some_and(|target| target.conversation_id.is_some())
        } else {
            g.tasks.is_empty() && g.index == 0
        })
        && !g.stop_requested
        && !g.process_unconfirmed
        && !g.pending_evidence
        && !g.handoff_pending()
        && g.resumes == 0
        && g.repairs == 0
        && (if g.approved {
            g.tasks.get(g.index).is_some_and(|task| {
                !g.continuations
                    .iter()
                    .any(|attempt| attempt.task_id == task.id)
            })
        } else {
            g.continuations.is_empty()
        })
        && g.recovery.is_some_and(|status| {
            matches!(
                status.state,
                RecoveryState::NotSent
                    | RecoveryState::LoginRequired
                    | RecoveryState::AccountMismatch
                    | RecoveryState::AccountUnverified
            )
        })
}

/// Queues the current step again after a proven no-send receipt.
pub(super) fn retry_unsent(g: &mut Goal, executor: &dyn GoalExecutorPort, now: i64) -> Result<()> {
    ensure!(
        can_retry_not_sent(g),
        "확정 미전송 단계만 다시 요청할 수 있습니다."
    );
    super::backend_matches(executor, g)?;
    executor.goal_support()?;
    let active = g
        .active
        .as_deref()
        .ok_or_else(|| anyhow!("기존 요청 없음"))?;
    let room = executor.room(&g.thread_id)?;
    ensure!(
        !room.busy
            && room.last.as_deref() == Some(active)
            && room.target == g.target
            && room.host == g.host
            && room.cwd == g.scope
            && room.backend == g.backend,
        "기존 대화·계정·호스트 또는 최근 요청이 변경됐습니다."
    );
    let receipt = executor.sample(&g.thread_id, active, now);
    ensure!(
        receipt.state == Outcome::NotSent
            && g.execution
                .as_ref()
                .is_none_or(|intent| executor.host_evidence(intent) != HostEvidence::Active)
            && !receipt.activity.pending
            && !receipt.activity.running
            && !receipt.activity.approval
            && !receipt.activity.terminal_write_failed,
        "기존 요청의 미전송을 확정할 수 없습니다."
    );
    // A positive no-send receipt has no submitted work to reconcile.
    g.settle_unsent();
    g.host_evidence = HostEvidence::Legacy;
    g.recovery = None;
    g.change(
        Phase::Queued,
        if g.approved {
            "확정 미전송 · 승인된 현재 단계 재시도 대기"
        } else {
            "확정 미전송 · 기존 목표의 계획 재요청 대기"
        },
        now,
    );
    Ok(())
}
