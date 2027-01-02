use super::*;
use crate::application::port::outbound::goal_port::VerifyGoalAttempt;
use crate::domain::delegation::AccountMatch;
use crate::domain::goal_orchestration::{model::*, next_action, verified_action};

// Mapping is learned once on the first turn, including after an explicit handoff.
// Later observations must match the entire saved target.
pub(super) fn bind_result(g: &mut Goal, room: &Room) -> bool {
    let Some(target) = room.target.as_ref() else {
        return false;
    };
    if g.thread_id != target.thread_id
        || g.backend != room.backend
        || g.host != room.host
        || g.scope != room.cwd
        || target.conversation_id.is_none()
    {
        return false;
    }
    if let Some(previous) = g.target.as_ref() {
        let mut expected = previous.clone();
        if expected.conversation_id.is_none() {
            expected.conversation_id = target.conversation_id.clone();
        }
        if &expected != target {
            return false;
        }
    }
    g.target = Some(target.clone());
    true
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ProcessCheck {
    Observe,
    Manual,
    Automatic,
}

pub(super) fn terminal_receipt(a: &Activity, now: i64) -> bool {
    a.available
        && a.calls > 0
        && a.terminal
        && !a.terminal_write_failed
        && a.account_match == AccountMatch::Match
        && !a.identity_unconfirmed
        && a.marker_is_fresh(now)
}

pub(super) const ORIGINAL_PENDING: &str =
    "외부 작업 종료 · 원본 응답 확인 전 목표 보류 (상태 재확인 또는 취소)";

/// Proof of external termination releases the global slot, not the goal.
pub(super) fn confirmed_provisional_end(a: &Activity, now: i64) -> bool {
    !a.running
        && !a.pending
        && !a.approval
        && !a.terminal_write_failed
        && !a.identity_unconfirmed
        && a.account_match == AccountMatch::Match
        && a.room_match == Some(true)
        && a.marker_is_fresh(now)
        && (terminal_receipt(a, now)
            || (a.calls == 0 && a.tool_receipt.state == ToolReceiptState::NoToolHost))
}

fn matches_recheck_room(g: &Goal, room: &Room) -> bool {
    !g.stop_requested
        && !room.busy
        && room.last == g.last
        && g.target.is_some()
        && room.target == g.target
        && room.host == g.host
        && room.backend == g.backend
        && room.cwd == g.scope
}

// A slow verifier releases the executor between reads. Use the same settled-room
// validation before and after it, then finish with the final validated observation.
fn settled_manual_file_room(
    executor: &dyn GoalExecutorPort,
    g: &Goal,
    now: i64,
) -> Result<(Room, Option<i64>)> {
    let room = executor.room(&g.thread_id)?;
    backend_matches(executor, g)?;
    ensure!(
        matches_recheck_room(g, &room) && room.thread_id == g.thread_id,
        "실행 대상 변경"
    );
    ensure!(
        super::reconciliation::may_continue(executor, g),
        "호스트 종료 증거가 필요합니다."
    );
    let key = g
        .last
        .as_deref()
        .ok_or_else(|| anyhow!("이전 실행 미확인"))?;
    let sample = executor.sample(&g.thread_id, key, now);
    let a = &sample.activity;
    let report = match sample.state {
        Outcome::Complete {
            answer,
            exact: true,
        } => g.current_report(&answer),
        _ => None,
    };
    ensure!(
        report.is_some_and(|report| report.status == "done"
            && report.processes_finished
            && Some(report.checkpoint.as_str()) == g.report.as_deref())
            && !a.running
            && !a.pending
            && !a.approval
            && !a.terminal_write_failed
            && !a.identity_unconfirmed
            && a.account_match != AccountMatch::Mismatch
            && a.room_match != Some(false),
        "동일 요청의 종료와 도구 상태 재확인 필요"
    );
    Ok((room, a.send_started_at))
}

impl GoalService {
    pub(super) fn recheck_processes(
        &self,
        executor: &dyn GoalExecutorPort,
        g: &mut Goal,
        now: i64,
        check: ProcessCheck,
    ) -> Result<()> {
        backend_matches(executor, g)?;
        let room = executor.room(&g.thread_id)?;
        let key = g
            .last
            .as_deref()
            .ok_or_else(|| anyhow!("이전 실행 미확인"))?;
        ensure!(matches_recheck_room(g, &room), "실행 대상 변경");
        ensure!(
            super::reconciliation::may_continue(executor, g),
            "호스트 종료 증거가 필요합니다."
        );
        let sample = executor.sample(&g.thread_id, key, now);
        let a = &sample.activity;
        let Outcome::Complete { answer, exact } = sample.state else {
            anyhow::bail!("기존 요청의 종료 응답을 확인할 수 없습니다.");
        };
        if !exact {
            if g.human_boundary_pending() {
                ensure!(
                    g.current_report(&answer).is_some_and(|r| r.needs_user() && g.report.as_ref() == Some(&r.checkpoint)),
                    "같은 요청의 원본 종료 응답이 필요합니다."
                );
                // The operator can attest the external work ended without
                // treating screen text as an original answer or a decision.
                let user_confirmed_end = check == ProcessCheck::Manual
                    && !a.running
                    && !a.pending
                    && !a.approval
                    && !a.terminal_write_failed
                    && !a.identity_unconfirmed
                    && a.account_match != AccountMatch::Mismatch
                    && a.room_match != Some(false);
                if confirmed_provisional_end(a, now) || user_confirmed_end {
                    g.process_unconfirmed = false;
                }
                if !g.process_unconfirmed {
                    g.change(Phase::Verify, ORIGINAL_PENDING, now);
                    return Ok(());
                }
            }
            ensure!(
                check == ProcessCheck::Automatic,
                "원본 종료 응답을 확인할 수 없습니다."
            );
            let reason = if g.resumes >= g.followup_limit() {
                "자동 이어가기 한도 도달 · 화면 응답만 있어 종료를 검증할 수 없습니다. 미완료 조건을 확인하세요"
            } else {
                "자동 실행 대기 · 화면 응답만 있어 종료를 검증할 수 없습니다. 원본 대화와 외부 작업 종료를 확인하세요"
            };
            g.change(Phase::Verify, reason, now);
            return Ok(());
        }
        let saved_answer = answer.chars().take(2048).collect::<String>();
        let report = g.current_report(&answer);
        let same_report = if g.needs_user() {
            // Compare the bounded checkpoint parsed from the original, not
            // the truncated display preview or a downgraded screen response.
            report
                .as_ref()
                .is_some_and(|r| r.needs_user() && g.report.as_ref() == Some(&r.checkpoint))
        } else {
            g.report.as_ref() == Some(&saved_answer)
        };
        ensure!(
            !a.running
                && !a.pending
                && !a.approval
                && !a.terminal_write_failed
                && a.account_match != AccountMatch::Mismatch
                && a.room_match != Some(false)
                && same_report,
            "같은 요청의 응답과 외부 실행 상태를 확인하세요."
        );
        let Some(report) = report.filter(|r| {
            matches!(r.status.as_str(), "done" | "incomplete" | "blocked")
                && (r.processes_finished || (g.auto && r.status != "done"))
        }) else {
            if check != ProcessCheck::Automatic {
                anyhow::bail!("현재 단계의 종료 보고를 확인할 수 없습니다.");
            }
            let reason = if g.resumes >= g.followup_limit() {
                "자동 이어가기 한도 도달 · 현재 단계의 종료 보고가 유효하지 않습니다. 응답과 외부 작업 종료를 확인하세요"
            } else {
                "자동 실행 대기 · 현재 단계의 종료 보고가 유효하지 않습니다. 응답과 외부 작업 종료를 확인하세요"
            };
            g.change(Phase::Verify, reason, now);
            return Ok(());
        };
        g.available = a.available;
        g.tool_receipt = a.tool_receipt;
        if a.available {
            g.calls = a.calls;
            g.tool_at = a.tool_at;
            g.response_at = a.response_at;
        }
        // A negative report needs independent termination evidence. It never proves task completion.
        let note = match check {
            ProcessCheck::Manual => "사용자가 외부 실행 종료를 확인함 · 단계 검증 필요",
            _ if terminal_receipt(a, now)
                || (report.needs_user() && confirmed_provisional_end(a, now)) =>
            {
                "도구 종료 기록 확인 · 단계 검증 필요"
            }
            ProcessCheck::Automatic
                if g.host_evidence == HostEvidence::Legacy
                    && report.processes_finished
                    && !report.needs_user() =>
            {
                "완전 자동화 · 응답의 외부 실행 종료 보고로 확인 · 단계 검증"
            }
            _ => {
                let reason = if g.auto {
                    "자동 실행 대기 · 외부 작업 종료 미확인 · Tunnel 연결과 작업 종료를 확인한 뒤 보완 요청을 누르세요"
                } else {
                    "도구 종료 기록 미확인 · 외부 실행 종료를 직접 확인하세요"
                };
                g.change(Phase::Verify, reason, now);
                return Ok(());
            }
        };
        g.tool_pending = false;
        g.tool_running = false;
        g.process_unconfirmed = false;
        g.report = Some(report.checkpoint);
        g.record_decision();
        if report.status == "blocked" {
            g.hold_for_decision(now);
            return Ok(());
        }
        g.change(Phase::Verify, note, now);
        let incomplete = report.status != "done" || !report.processes_finished;
        if g.auto && check != ProcessCheck::Manual {
            self.verify_step(g, &room, now, incomplete, a.send_started_at, true);
        } else if g
            .tasks
            .get(g.index)
            .is_some_and(|task| !task.only_user_review())
            && let Some(evidence) =
                self.record_verification(g, &room, now, incomplete, a.send_started_at)
        {
            // Confirming termination authorizes an initial check, not approval or a repair.
            let reason = match evidence {
                Evidence::Pending => "검증 자료 대기 · 상태 재확인 필요",
                Evidence::Fail(_) => "미충족 기준 확인 · 직접 보완 요청 필요",
                _ => "검증 결과와 완료 기준을 직접 확인하세요",
            };
            g.change_with_event(Phase::Verify, reason, now, EventKind::Verification);
        }
        Ok(())
    }

    pub(super) fn recheck_pending_evidence(
        &self,
        executor: &dyn GoalExecutorPort,
        g: &mut Goal,
        now: i64,
    ) -> Result<()> {
        backend_matches(executor, g)?;
        let room = executor.room(&g.thread_id)?;
        let key = g
            .last
            .as_deref()
            .ok_or_else(|| anyhow!("이전 실행 미확인"))?;
        ensure!(matches_recheck_room(g, &room), "실행 대상 변경");
        ensure!(
            match &g.verification {
                Some(record) => record.matches_step(g),
                None => g.last_step_execution().is_some(),
            },
            "검증 대상 단계 변경"
        );
        // Re-read the exact durable completion. A recorded external check proves that
        // the tool termination was already observed before the verification started.
        let sample = executor.sample(&g.thread_id, key, now);
        let a = &sample.activity;
        g.process_unconfirmed |= a.running || a.pending;
        let terminated = if a.available {
            a.calls == 0 || a.terminal
        } else {
            !g.process_unconfirmed
                && g.verification.as_ref().is_some_and(|record| {
                    record.criteria.iter().any(|criterion| {
                        matches!(
                            criterion.source,
                            CriterionSource::GithubCheck | CriterionSource::HostVerification
                        )
                    })
                })
        };
        let terminal_report = match sample.state {
            Outcome::Complete {
                answer,
                exact: true,
            } => g.current_report(&answer).filter(|report| {
                matches!(report.status.as_str(), "done" | "incomplete")
                    && (report.processes_finished
                        || (g.auto && report.status == "incomplete" && terminal_receipt(a, now)))
                    && Some(report.checkpoint.as_str()) == g.report.as_deref()
            }),
            _ => None,
        };
        if let Some(report) = terminal_report
            && terminated
            && !a.running
            && !a.pending
            && !a.approval
            && a.account_match != AccountMatch::Mismatch
            && a.room_match != Some(false)
        {
            g.process_unconfirmed = false;
            self.verify_step(
                g,
                &room,
                now,
                report.status == "incomplete",
                a.send_started_at,
                false,
            );
        } else {
            g.change(
                Phase::Verify,
                "동일 요청의 종료와 도구 상태 재확인 필요",
                now,
            );
        }
        Ok(())
    }

    /// Re-read the same settled attempt before recording a user's exception.
    /// A changed observation is shown for a new decision, never silently accepted.
    pub(super) fn recheck_unavailable_files(
        &self,
        executor: &dyn GoalExecutorPort,
        g: &mut Goal,
        now: i64,
    ) -> Result<Option<Room>> {
        let (room, send_started_at) = settled_manual_file_room(executor, g, now)?;
        let previous = g
            .verification
            .clone()
            .ok_or_else(|| anyhow!("검증 대상 단계 변경"))?;
        self.record_verification(g, &room, now, false, send_started_at);
        let unchanged = g.verification.as_ref().is_some_and(|current| {
            current.status == previous.status
                && current.criteria == previous.criteria
                && current.source == previous.source
        });
        if unchanged && g.can_finish_step(StepCompletion::UserConfirmedUnavailableFiles) {
            ensure!(
                super::changes::recheck_limit(self.verifier.as_ref(), g, &room),
                "검증 뒤에 파일이 바뀌었습니다. 상태를 다시 확인하세요."
            );
            let (final_room, final_started_at) = settled_manual_file_room(executor, g, now)?;
            ensure!(final_started_at == send_started_at, "실행 대상 변경");
            return Ok(Some(final_room));
        }
        g.change_with_event(
            Phase::Verify,
            "검증 결과와 완료 기준을 직접 확인하세요",
            now,
            EventKind::Verification,
        );
        Ok(None)
    }

    fn record_verification(
        &self,
        g: &mut Goal,
        room: &Room,
        now: i64,
        incomplete: bool,
        send_started_at: Option<i64>,
    ) -> Option<Evidence> {
        g.preserve_failed_verification();
        let request_id = g.last.as_deref()?;
        let task = g.tasks.get(g.index)?;
        let changes = super::changes::check(self.verifier.as_ref(), task, g.changes.as_ref(), room);
        let facts = self.verifier.verify(
            room,
            task,
            VerifyGoalAttempt {
                request_id,
                plan_version: g.plan_version,
                send_started_at,
                expected_source: g
                    .verification
                    .as_ref()
                    .and_then(|record| record.source.as_ref()),
                now,
                accept_user_review: g.accepts_user_review(),
                changes: changes.clone(),
            },
            g.report.as_deref().unwrap_or_default(),
        );
        let evidence = facts.result;
        let current = self.verifier.artifact_digest(room, task);
        let mut unresolved_failures = std::collections::BTreeSet::new();
        if let Some(known) = g
            .verification_failures
            .as_ref()
            .filter(|known| known.plan_version == g.plan_version && known.task_id == task.id)
        {
            unresolved_failures.extend(known.criteria.iter().copied());
        }
        for row in &facts.criteria {
            match row.status {
                CriterionStatus::Failed => {
                    unresolved_failures.insert(row.index);
                }
                CriterionStatus::Passed => {
                    unresolved_failures.remove(&row.index);
                }
                _ => {}
            }
        }
        g.verification_failures = (!unresolved_failures.is_empty()).then(|| VerificationFailures {
            plan_version: g.plan_version,
            task_id: task.id.clone(),
            criteria: unresolved_failures.iter().copied().collect(),
        });
        g.verification = Some(GoalVerificationRecord {
            unresolved_failures: unresolved_failures.into_iter().collect(),
            plan_version: g.plan_version,
            task_id: task.id.clone(),
            attempt: g.sequence,
            // An answer that reports unfinished work never leaves a passed record behind,
            // even when every criterion passes, as person-checked ones do in full automation.
            status: if incomplete && evidence == Evidence::Pass {
                CriterionStatus::Unavailable
            } else {
                CriterionStatus::from(&evidence)
            },
            criteria: facts.criteria,
            source: facts.source,
            artifact_digest: current.clone(),
            next_check_at: facts.next_check_at,
        });
        g.artifact_change = Some(match (g.artifact_baseline.as_ref(), current.as_ref()) {
            (Some(before), Some(after)) if before != after => ArtifactChange::Changed,
            (Some(_), Some(_)) => ArtifactChange::Unchanged,
            _ => ArtifactChange::Unavailable,
        });
        if let (Evidence::Fail(_), Evidence::Fail(reason)) = (&evidence, &changes) {
            g.record_event(EventKind::Verification, reason, now);
        }
        if g.tasks[g.index].requires_pull() {
            g.pending_evidence = false;
            g.change(Phase::Blocked, "PR 연결 필요 · 자동 보완 중단", now);
            return None;
        }
        g.pending_evidence = evidence == Evidence::Pending;
        Some(evidence)
    }

    pub(super) fn verify_step(
        &self,
        g: &mut Goal,
        room: &Room,
        now: i64,
        incomplete: bool,
        send_started_at: Option<i64>,
        // The request's end was already confirmed for this attempt. An old page observation
        // then cannot hold a finished step, as in a recheck.
        confirmed_end: bool,
    ) {
        let rechecking = g.pending_evidence
            || g.verification
                .as_ref()
                .is_some_and(|record| record.attempt == g.sequence);
        let Some(evidence) = self.record_verification(g, room, now, incomplete, send_started_at)
        else {
            return;
        };
        let result = match &evidence {
            Evidence::Pass if !incomplete => VerificationResult::Passed,
            Evidence::Fail(_) if incomplete => VerificationResult::Incomplete,
            // Full automation passes person-checked criteria, but the answer itself says unfinished.
            Evidence::Pass if g.auto => VerificationResult::Incomplete,
            Evidence::Fail(_) => VerificationResult::Failed,
            _ => VerificationResult::Unavailable,
        };
        let repeated = match &evidence {
            Evidence::Fail(reason) if result == VerificationResult::Failed => {
                super::changes::repeats_failure(self.verifier.as_ref(), g, room, reason)
            }
            _ => false,
        };
        let artifact_changed = g.artifact_change == Some(ArtifactChange::Changed);
        // Only a confirmed end or a completed report under recheck can proceed
        // without a new page marker. Rechecking unfinished work is not enough.
        let action = if confirmed_end || (rechecking && !incomplete) {
            Some(verified_action(
                result,
                g.resumes >= g.followup_limit(),
                g.repairs < g.followup_limit() && !g.pending_evidence,
            ))
        } else {
            after_verification(g, room, now, result)
        };
        let passed = matches!(action, Some(GoalAction::Complete));
        if let Some(attempt) = g.current_continuation() {
            if artifact_changed || passed {
                attempt.verified_progress_at.get_or_insert(now);
            }
            let verification = match result {
                VerificationResult::Passed if passed => ContinuationVerification::Passed,
                VerificationResult::Incomplete | VerificationResult::Failed => {
                    ContinuationVerification::Incomplete
                }
                _ => ContinuationVerification::Unconfirmed,
            };
            attempt.record_verification(verification, now);
        }
        match action {
            Some(GoalAction::Complete) => {
                super::handoff::finish_step(
                    self.verifier.as_ref(),
                    g,
                    room,
                    StepCompletion::Verified,
                    now,
                );
            }
            Some(GoalAction::RecordIntent(IntentKind::Resume)) => {
                let remaining = match evidence {
                    Evidence::Fail(remaining) => remaining,
                    _ if g.auto && g.host_evidence == HostEvidence::Legacy => {
                        g.report.clone().unwrap_or_default()
                    }
                    _ if g.auto => {
                        g.change(Phase::Verify, "남은 조건 미확인 · 자동 이어가기 보류", now);
                        return;
                    }
                    _ => return,
                };
                g.continuations.push(Continuation {
                    task_id: g.tasks[g.index].id.clone(),
                    sequence: None,
                    remaining: Some(remaining.chars().take(2048).collect()),
                    intent_at: now,
                    send_started_at: None,
                    received_at: None,
                    response_started_at: None,
                    verified_progress_at: None,
                    verification: None,
                });
                g.resumes += 1;
                if let Some(recovery) = &mut g.recovery {
                    recovery.state = RecoveryState::EndedIncomplete;
                    recovery.next_action = RecoveryAction::Continue;
                    recovery.next_check_at = None;
                }
                g.change_with_event(
                    Phase::Queued,
                    "미완료 조건 확인 · 이어가기 1회 예약",
                    now,
                    EventKind::Followup,
                );
            }
            Some(GoalAction::RecordIntent(IntentKind::Repair)) if !repeated => {
                if let Evidence::Fail(missing) = evidence {
                    g.report = Some(format!("미충족 기준만 보완하세요. {missing}"));
                    g.repairs += 1;
                    g.change_with_event(
                        Phase::Queued,
                        "미충족 조건 1회 보완 예약",
                        now,
                        EventKind::Followup,
                    );
                }
            }
            _ if g.pending_evidence => g.change_with_event(
                Phase::Verify,
                "검증 자료 대기 · 상태 재확인 필요",
                now,
                EventKind::Verification,
            ),
            _ if incomplete && g.auto && g.resumes >= g.followup_limit() => g.change(
                Phase::Blocked,
                "자동 이어가기 한도 도달 · 미완료 조건을 확인하세요",
                now,
            ),
            _ if incomplete => g.change(Phase::Blocked, "미완료 근거와 기존 실행 확인 필요", now),
            _ if repeated => g.change_with_event(
                Phase::Verify,
                "보완 뒤에도 같은 실패 · 바뀐 파일 없음 · 원인을 확인하고 직접 보완 요청 필요",
                now,
                EventKind::Verification,
            ),
            _ if result == VerificationResult::Failed => g.change_with_event(
                Phase::Verify,
                "미충족 기준 확인 · 직접 보완 요청 필요",
                now,
                EventKind::Verification,
            ),
            _ => g.change_with_event(
                Phase::Verify,
                "검증 결과와 완료 기준을 직접 확인하세요",
                now,
                EventKind::Verification,
            ),
        }
    }
}

// The terminal turn and host evidence were both read synchronously in this observation.
// Page/draft freshness for continuation is checked separately and again at dispatch.
fn after_verification(
    g: &Goal,
    room: &Room,
    now: i64,
    result: VerificationResult,
) -> Option<GoalAction> {
    let key = g.last.clone()?;
    let task = GoalTaskKey {
        workspace_id: g.scope.clone(),
        goal_id: g.id.clone(),
        plan_version: g.plan_version,
        task_id: g.tasks.get(g.index)?.id.clone(),
    };
    let binding = ExecutionBinding {
        task: task.clone(),
        attempt_id: format!("{}-{}", g.id, g.sequence),
        request_id: key.clone(),
        target: g.target.clone()?,
        turn_id: Some(key),
    };
    let now_ms = u64::try_from(now).ok()?;
    let observed_at_ms = u64::try_from(g.recovery?.marker_observed_at?).ok()?;
    let observation = ExecutionObservation {
        binding: ExecutionBinding {
            target: room.target.clone()?,
            turn_id: room.last.clone(),
            ..binding.clone()
        },
        revision: g.revision,
        observed_at_ms,
        state: ExecutionState::Ended,
        page: PageState::Ready,
    };
    let verification = TaskVerification {
        binding: observation.binding.clone(),
        result,
    };
    Some(next_action(&PolicyInput {
        task: &task,
        control: if g.stop_requested {
            GoalControl::Stopped
        } else {
            GoalControl::Running
        },
        state: TaskState::DispatchClaimed {
            binding: &binding,
            observed_through: g.revision.saturating_sub(1),
        },
        observation: Some(&observation),
        minimum_observation_revision: g.revision,
        verification: Some(&verification),
        now_ms,
        observation_max_age_ms: PAGE_MAX_AGE_MS as u64,
        page_recoveries_remaining: 0,
        automatic_resume_used: g.resumes >= g.followup_limit(),
        repair_authorized: g.repairs < g.followup_limit() && !g.pending_evidence,
    }))
}
