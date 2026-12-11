use super::*;
use crate::domain::goal_orchestration::{model::*, next_action};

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

impl GoalService {
    pub(super) fn verify_step(&self, g: &mut Goal, room: &Room, now: i64, incomplete: bool) {
        let task = &g.tasks[g.index];
        let evidence = self
            .verifier
            .verify(room, task, g.report.as_deref().unwrap_or_default());
        let current = self.verifier.artifact_digest(room, task);
        g.artifact_change = Some(match (g.artifact_baseline.as_ref(), current.as_ref()) {
            (Some(before), Some(after)) if before != after => ArtifactChange::Changed,
            (Some(_), Some(_)) => ArtifactChange::Unchanged,
            _ => ArtifactChange::Unavailable,
        });
        let result = match &evidence {
            Evidence::Pass if !incomplete => VerificationResult::Passed,
            Evidence::Fail(_) if incomplete => VerificationResult::Incomplete,
            Evidence::Fail(_) => VerificationResult::Failed,
            _ => VerificationResult::Unavailable,
        };
        let rechecking = g.pending_evidence;
        g.pending_evidence = !incomplete && evidence == Evidence::Pending;
        if rechecking && matches!(evidence, Evidence::Fail(_)) {
            g.change(Phase::Verify, "미충족 기준 확인 · 직접 보완 요청 필요", now);
            return;
        }
        match after_verification(g, room, now, result) {
            Some(GoalAction::Complete) => g.finish_step(now),
            Some(GoalAction::RecordIntent(IntentKind::Resume)) => {
                g.resumes += 1;
                if let Some(recovery) = &mut g.recovery {
                    recovery.state = RecoveryState::EndedIncomplete;
                    recovery.next_action = RecoveryAction::Continue;
                    recovery.next_check_at = None;
                }
                g.change(Phase::Queued, "미완료 조건 확인 · 이어가기 1회 예약", now);
            }
            Some(GoalAction::RecordIntent(IntentKind::Repair)) => {
                if let Evidence::Fail(missing) = evidence {
                    g.report = Some(format!("미충족 기준만 보완하세요. {missing}"));
                    g.repairs += 1;
                    g.change(Phase::Queued, "미충족 조건 1회 보완 예약", now);
                }
            }
            _ if incomplete => g.change(Phase::Blocked, "미완료 근거와 기존 실행 확인 필요", now),
            _ if g.pending_evidence => {
                g.change(Phase::Verify, "검증 자료 대기 · 상태 재확인 필요", now)
            }
            _ => g.change(
                Phase::Verify,
                "검증 결과와 완료 기준을 직접 확인하세요",
                now,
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
        automatic_resume_used: g.resumes > 0,
        repair_authorized: g.repairs == 0 && !g.pending_evidence,
    }))
}
