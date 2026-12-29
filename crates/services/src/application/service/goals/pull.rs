//! An explicit binding changes the step into a read-only reconciliation.
//! Neither provider errors nor missing requirements authorize another write.
use super::*;
use crate::application::port::outbound::goal_port::VerifyGoalAttempt;

pub(super) fn link(
    executor: &dyn GoalExecutorPort,
    g: &mut Goal,
    params: &Value,
    now: i64,
) -> Result<()> {
    ensure!(
        params["confirmed"] == true
            && g.approved
            && !g.stop_requested
            && !g.handoff_pending()
            && !g.opening_room
            && (g.phase != Phase::Verify || !g.human_boundary_pending())
            && matches!(
                g.phase,
                Phase::Queued | Phase::Verify | Phase::Blocked | Phase::Uncertain
            ),
        "PR 검증 대상 단계를 확인하세요"
    );
    let link: PullLink = serde_json::from_value(params["link"].clone())?;
    let task = g
        .tasks
        .get(g.index)
        .ok_or_else(|| anyhow!("현재 단계 없음"))?;
    ensure!(
        link.valid_for(task),
        "저장소·PR·브랜치·head SHA와 완료 조건 번호를 확인하세요"
    );
    backend_matches(executor, g)?;
    let room = executor.room(&g.thread_id)?;
    ensure!(
        !room.remote
            && !room.busy
            && room.target == g.target
            && room.cwd == g.scope
            && room.host == g.host
            && room.last.as_ref() == g.active.as_ref().or(g.last.as_ref()),
        "기존 요청과 작업공간 확인 필요"
    );
    ensure!(
        super::reconciliation::may_continue(executor, g) && !g.process_unconfirmed,
        "호스트 실행 종료 확인 필요"
    );
    let task_id = task.id.clone();
    if let Some(key) = &g.active {
        let sample = executor.sample(&g.thread_id, key, now);
        ensure!(
            !matches!(&sample.state, Outcome::Complete { answer, .. }
                if g.current_report(answer).is_some_and(|r| r.needs_user())),
            "종료된 요청을 확인한 뒤 사람에게 전달된 질문에 답하세요."
        );
        ensure!(
            matches!(
                sample.state,
                Outcome::Failed
                    | Outcome::Missing
                    | Outcome::DriverMissing
                    | Outcome::Complete { exact: true, .. }
                    | Outcome::NotSent
            ) && !sample.activity.running
                && !sample.activity.pending
                && !sample.activity.approval
                && sample.activity.account_match != AccountMatch::Mismatch
                && sample.activity.room_match != Some(false)
                && !sample.activity.terminal_write_failed,
            "기존 요청 종료 확인 필요"
        );
        if sample.state == Outcome::NotSent {
            g.settle_unsent();
        } else {
            g.last = g.active.take();
        }
    }
    if let Some(old) = g.pull.take() {
        if old.link == link {
            g.pull = Some(old);
            return Ok(());
        }
        g.push_pull_history(old);
    }
    g.pull = Some(GoalPull {
        link,
        task_id,
        plan_version: g.plan_version,
        attempt: g.sequence,
        linked_at: now,
        receipt: None,
        next_check_at: now,
    });
    g.pending_evidence = false;
    g.verification = None;
    g.recovery = None;
    g.revision += 1;
    g.record_event(
        EventKind::Verification,
        "사용자가 PR과 완료 조건 연결 · 추가 전송 중단",
        now,
    );
    if !g.human_boundary_pending() {
        g.change(Phase::Blocked, "GitHub 원본 확인 대기", now);
    }
    Ok(())
}

fn host_start(executor: &dyn GoalExecutorPort, g: &Goal, now: i64) -> Option<i64> {
    let task = g.tasks.get(g.index)?;
    let intent = g.last_step_execution()?;
    if !task
        .acceptance_criteria
        .iter()
        .any(|text| CriterionSource::for_criterion(text) == CriterionSource::HostVerification)
    {
        return None;
    }
    let sample = executor.sample(&intent.thread, &intent.request, now);
    let Outcome::Complete {
        answer,
        exact: true,
    } = sample.state
    else {
        return None;
    };
    let a = sample.activity;
    if a.running
        || a.pending
        || a.approval
        || a.terminal_write_failed
        || a.identity_unconfirmed
        || a.account_match != AccountMatch::Match
        || a.room_match != Some(true)
        || !g.current_report(&answer)?.processes_finished
    {
        return None;
    }
    a.send_started_at.filter(|at| *at > 0 && *at <= now)
}

pub(super) fn reconcile(
    service: &GoalService,
    executor: &dyn GoalExecutorPort,
    g: &mut Goal,
    now: i64,
) {
    if backend_matches(executor, g).is_err() {
        if let Some(b) = g.pull.as_mut() {
            b.next_check_at = now.saturating_add(30_000)
        }
        return;
    }
    let human_pending = g.human_boundary_pending();
    let Some(binding) = g.pull.as_mut() else {
        return;
    };
    binding.next_check_at = now.saturating_add(30_000);
    let Some(task) = g.tasks.get(g.index) else {
        return;
    };
    if human_pending
        || g.stop_requested
        || g.active.is_some()
        || g.process_unconfirmed
        || task.id != binding.task_id
        || binding.plan_version != g.plan_version
        || binding.attempt != g.sequence
    {
        return;
    }
    if !binding.link.valid_for(task) {
        g.change(
            Phase::Blocked,
            "저장소·PR·브랜치·head SHA와 완료 조건 번호를 확인하세요",
            now,
        );
        return;
    }
    let Ok(room) = executor.room(&g.thread_id) else {
        return;
    };
    if room.remote
        || room.busy
        || room.target != g.target
        || room.last != g.last
        || room.cwd != g.scope
        || room.host != g.host
    {
        return;
    }
    let Some(reader) = &service.pulls else { return };
    let status = reader.observe(&room, binding, &g.id);
    let receipt = match status {
        PullObservation::Loading => {
            binding.next_check_at = now.saturating_add(2000);
            return;
        }
        PullObservation::Open => {
            g.change(Phase::Blocked, "PR 열림 · 머지 결과 확인 대기", now);
            return;
        }
        PullObservation::Closed => {
            g.change(Phase::Blocked, "머지 없이 닫힌 PR · 연결 확인 필요", now);
            return;
        }
        PullObservation::Unavailable => {
            g.change(
                Phase::Blocked,
                "GitHub 권한 또는 PR 대상 확인 필요 · 재전송 보류",
                now,
            );
            return;
        }
        PullObservation::Merged(receipt) => receipt,
    };
    if receipt.observed_at < binding.linked_at
        || receipt.observed_at > now
        || binding.receipt.as_ref().is_some_and(|r| {
            r.observed_at > receipt.observed_at || r.merge_commit != receipt.merge_commit
        })
    {
        return;
    }
    let link = binding.link.clone();
    binding.receipt = Some(receipt.clone());
    let changes = super::changes::check(service.verifier.as_ref(), task, g.changes.as_ref(), &room);
    let facts = service.verifier.verify(
        &room,
        task,
        VerifyGoalAttempt {
            request_id: g.last.as_deref().unwrap_or(&g.id),
            plan_version: g.plan_version,
            send_started_at: host_start(executor, g, now),
            expected_source: g
                .verification
                .as_ref()
                .and_then(|record| record.source.as_ref()),
            now,
            accept_user_review: false,
            changes: changes.clone(),
        },
        "",
    );
    let criteria = receipt.criteria(&link, task, &facts.criteria);
    let status = if criteria
        .iter()
        .any(|row| row.status == CriterionStatus::Failed)
    {
        CriterionStatus::Failed
    } else if criteria
        .iter()
        .any(|row| row.status == CriterionStatus::Pending)
    {
        CriterionStatus::Pending
    } else if criteria
        .iter()
        .all(|row| row.status == CriterionStatus::Passed)
    {
        CriterionStatus::Passed
    } else {
        CriterionStatus::Unavailable
    };
    let passed = status == CriterionStatus::Passed;
    let next_check_at = (!passed).then(|| now.saturating_add(300_000));
    if let (Some(at), Some(binding)) = (next_check_at, &mut g.pull) {
        binding.next_check_at = at;
    }
    let needs_review = link.review_index.is_some() && !receipt.approved_before_merge();
    g.verification = Some(GoalVerificationRecord {
        unresolved_failures: vec![],
        plan_version: g.plan_version,
        task_id: task.id.clone(),
        attempt: g.sequence,
        status,
        criteria,
        source: facts.source,
        artifact_digest: service.verifier.artifact_digest(&room, task),
        next_check_at,
    });
    if let Evidence::Fail(reason) = changes
        && g.events
            .iter()
            .rfind(|e| e.kind == EventKind::Verification)
            .is_none_or(|e| e.message != reason)
    {
        g.record_event(EventKind::Verification, &reason, now);
    }
    if passed && super::reconciliation::may_continue(executor, g) {
        g.report = Some(format!(
            "GitHub {}#{} · {} → {} · {}",
            link.repository, link.number, link.head, link.base, receipt.merge_commit
        ));
        super::handoff::finish_step(
            service.verifier.as_ref(),
            g,
            &room,
            StepCompletion::MergedPull,
            now,
        );
    } else {
        g.change(
            Phase::Blocked,
            if needs_review {
                "머지 확인 · 같은 변경의 독립 승인 미확인"
            } else {
                "머지 확인 · 남은 완료 조건 확인 필요"
            },
            now,
        );
    }
}
