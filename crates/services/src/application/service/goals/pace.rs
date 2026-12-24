//! When the goal host looks again (#3928). A finished stage goes on at once. A request on its way is observed
//! every `OBSERVE_MS`, because tool receipts and host capacity send no event. So is a process that can still end.
//! A stored deadline waits for its time. Everything else waits for a wake-up, and a lost wake-up costs
//! `SAFETY_MS` at most.
use super::*;
use std::time::Duration;

const OBSERVE_MS: i64 = 2_000;
const SAFETY_MS: i64 = 30_000;

/// How long the host can wait after a step that changed `before` into `after`.
pub(super) fn after_step(before: &Book, after: &Book, now: i64) -> Duration {
    // A new request can only be observed, so it does not go on at once. The end of its turn wakes the host.
    let in_flight = after
        .goals
        .iter()
        .any(|g| g.active.is_some() || coordinate::sent(g));
    if !in_flight
        && !before
            .goals
            .iter()
            .map(stage)
            .eq(after.goals.iter().map(stage))
    {
        return Duration::ZERO;
    }
    next_look(after, now)
}

/// The deadline is a time to look, not a permission: `tick` checks the stored time and the budget again.
pub(super) fn next_look(book: &Book, now: i64) -> Duration {
    let slot_is_free = !book.goals.iter().any(Goal::holds_slot);
    let next = book
        .goals
        .iter()
        .filter_map(|g| {
            let may_send = slot_is_free && project_gate(&book.goals, g) != ProjectGate::Wait;
            next_check_at(g, may_send, now)
        })
        .min()
        .unwrap_or(i64::MAX);
    let wait = next.saturating_sub(now).clamp(OBSERVE_MS, SAFETY_MS);
    Duration::from_millis(wait.unsigned_abs())
}

/// What the next step of a goal depends on. Counters and observations are not a stage.
fn stage(g: &Goal) -> impl PartialEq + '_ {
    (
        (g.phase, g.index, g.plan_version, g.active.as_deref()),
        (g.opening_room, g.process_unconfirmed, g.pending_evidence),
        g.handoff.as_ref().map(|handoff| handoff.stage),
        g.coordination.as_ref().map(|request| request.state),
        g.verification.as_ref().map(|record| record.status),
    )
}

/// The same order as `GoalService::tick`. `None`: only a person, another goal or a wake-up moves this goal.
fn next_check_at(g: &Goal, may_send: bool, now: i64) -> Option<i64> {
    let observe = Some(now.saturating_add(OBSERVE_MS));
    if g.opening_room || coordinate::sent(g) {
        return observe;
    }
    if g.handoff_pending() {
        let held = g
            .handoff
            .as_ref()
            .is_some_and(|handoff| handoff.stage == RoomHandoffStage::Unconfirmed);
        return if held { None } else { observe };
    }
    if g.active.is_some() {
        return match g.phase {
            Phase::Paused => None,
            // The budget is used up: only a person checks this request again.
            _ if g.probe_after == Some(i64::MAX) && !g.stop_requested => None,
            _ => observe,
        };
    }
    match g.phase {
        Phase::Blocked if coordinate::may_start(g) => observe,
        Phase::Blocked => g.pull.as_ref().map(|pull| pull.next_check_at),
        Phase::Verify if g.pending_evidence => g
            .verification
            .as_ref()
            .and_then(|record| record.next_check_at),
        Phase::Verify if confirms_step(g) || rechecks_processes(g) => observe,
        Phase::Queued if g.process_unconfirmed => g.probe_after.or(observe),
        Phase::Queued if may_send => observe,
        _ => None,
    }
}
