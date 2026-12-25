//! Never derive a replay permit from an empty queue or a Chat answer.
use super::*;

/// A used-up budget slows the read-only checks down (#3735). It never permits a send.
const SLOW_CHECK_MS: i64 = 10 * 60 * 1000;

fn next_probe_at(g: &Goal, now: i64) -> i64 {
    now.saturating_add(if g.probes_spent() {
        SLOW_CHECK_MS
    } else {
        (2_000_i64 << g.probes.saturating_sub(1).min(5)).min(60_000)
    })
}

fn state(executor: &dyn GoalExecutorPort, g: &Goal) -> HostEvidence {
    let Some(intent) = &g.execution else {
        return HostEvidence::Legacy;
    };
    match executor.host_evidence(intent) {
        HostEvidence::Legacy if g.host_evidence != HostEvidence::Legacy => HostEvidence::Unknown,
        evidence => evidence,
    }
}

pub(super) fn may_continue(executor: &dyn GoalExecutorPort, g: &Goal) -> bool {
    matches!(
        state(executor, g),
        HostEvidence::Legacy | HostEvidence::Settled
    ) || (!g.send_recorded
        && g.recovery
            .is_some_and(|r| r.state == RecoveryState::NotSent)
        && state(executor, g) != HostEvidence::Active)
}

pub(super) fn recheck_queue(executor: &dyn GoalExecutorPort, g: &mut Goal, now: i64) {
    g.host_evidence = state(executor, g);
    if g.host_evidence == HostEvidence::Settled && !g.stop_requested {
        g.process_unconfirmed = false;
        g.probe_after = None;
        g.change(
            Phase::Queued,
            "호스트 종료 확인 · 기존 요청 재검증 대기",
            now,
        );
    } else {
        g.probes = g.probes.saturating_add(1);
        g.probe_after = Some(next_probe_at(g, now));
        g.change(
            Phase::Queued,
            "이전 호스트 실행 종료 미확인 · 추가 전송 보류",
            now,
        );
    }
}

pub(super) fn overlay(executor: &dyn GoalExecutorPort, g: &mut Goal, sample: &mut Sample) {
    g.host_evidence = state(executor, g);
    let a = &mut sample.activity;
    match g.host_evidence {
        HostEvidence::Active => {
            a.running = true;
            a.available = true;
            a.terminal = false;
        }
        HostEvidence::Unknown if !matches!(sample.state, Outcome::NotSent) => {
            a.pending = true;
            a.available = true;
            a.terminal = false;
        }
        HostEvidence::Settled if !a.running && !a.pending && !a.terminal_write_failed => {
            a.available = true;
            a.terminal = true;
            a.calls = a.calls.max(1);
        }
        _ => {}
    }
}

// Budgets belong to the step. A new service, attempt or room cannot reset them.
pub(super) fn wait(g: &mut Goal, sample: &Sample, now: i64) -> bool {
    use RecoveryState::*;
    if g.host_evidence == HostEvidence::Legacy || g.stop_requested {
        return false;
    }
    let Some(mut status) = g.recovery else {
        return false;
    };
    if matches!(
        status.state,
        AwaitingApproval
            | AwaitingUser
            | TargetMismatch
            | AccountMismatch
            | AccountUnverified
            | LoginRequired
            | RateLimited
    ) || (matches!(sample.state, Outcome::NotSent) && g.host_evidence != HostEvidence::Active)
    {
        g.probe_after = None;
        return false;
    }
    let active = g.host_evidence == HostEvidence::Active;
    let transport = matches!(
        status.state,
        TunnelOffline
            | PageDisconnected
            | DeliveryUnknown
            | AwaitingFreshObservation
            | Stalled
            | ExecutionUnknown
    );
    let unresolved = g.host_evidence == HostEvidence::Unknown
        && (!matches!(sample.state, Outcome::Live)
            || transport
            || now.saturating_sub(g.progress_at) >= STALL_MS);
    if !active && !unresolved && !transport {
        g.probe_after = None;
        return false;
    }
    if transport && !active {
        g.reconnects = g.reconnects.saturating_add(1)
    }
    g.probes = g.probes.saturating_add(1);
    let exhausted = g.probes_spent();
    let after = next_probe_at(g, now);
    g.probe_after = Some(after);
    status.state = if active {
        ToolsActive
    } else if unresolved {
        ExecutionUnknown
    } else {
        status.state
    };
    status.next_action = if exhausted && !active {
        RecoveryAction::Confirm
    } else {
        RecoveryAction::Observe
    };
    status.next_check_at = Some(after);
    g.recovery = Some(status);
    let reason = if active {
        "호스트 점유 중 · 기존 실행만 조회"
    } else if exhausted {
        "조회 예산 소진 · 기존 실행만 드물게 조회"
    } else if unresolved {
        "호스트 종료 증거 없음 · 재전송 보류"
    } else {
        "기존 요청 연결 확인 중 · 재전송 보류"
    };
    g.change(
        if active {
            Phase::Running
        } else {
            Phase::Uncertain
        },
        reason,
        now,
    );
    true
}
