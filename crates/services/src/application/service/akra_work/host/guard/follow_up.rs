//! A reservation belongs to one problem. A later passing check can retire its
//! active link, but never acts as evidence that a remote worker has finished.
use super::*;
use crate::domain::akra_work::attempt::{Attempt, AttemptState, MessageKind, Receipt};

#[cfg(test)]
mod tests;

pub(super) fn current(row: &Row) -> bool {
    row.follow_up.as_ref().is_some_and(|id| {
        row.watch
            .problem()
            .and_then(|p| p.repair.as_ref())
            .is_some_and(|repair| &repair.request_id == id)
    })
}

/// A pass for an old problem is separate from attribution of an actual repair.
pub(super) fn external_pass(row: &Row, access: &WatchAccess) -> bool {
    row.watch.current_state(access) == Some(WatchState::Passed)
        && row.watch.history().last().is_some_and(|problem| {
            problem.repair.is_some()
                && problem.resolution.as_ref().is_some_and(|result| {
                    result.outcome == CheckOutcome::Passed
                        && result.ticket.observation.head == access.current_head
                        && result.ticket.observation.sources == access.current_sources
                })
        })
}

/// A row's active pointer is only retired after the exact problem was resolved
/// and the old Work is durably settled. Never infer that from the JSON pass,
/// from a stopped work, or from an unobserved Dot's logical Dropped state.
pub(super) fn release(
    work: &Work,
    row: &mut Row,
    access: &WatchAccess,
    attempts: &[Attempt],
    receipts: &[Receipt],
) -> bool {
    let Some(integrated) = terminal(work, row, access, attempts, receipts) else {
        return false;
    };
    row.follow_up = None;
    // A failed or unsent/dropped repair does not carry an automatic grant
    // forward. A new incident may require a fresh explicit approval.
    if row.failed || !integrated {
        row.failed = false;
        row.repairs_left = 0;
        row.deadline = 0;
        row.dot = None;
    }
    true
}

fn terminal(
    work: &Work,
    row: &Row,
    access: &WatchAccess,
    attempts: &[Attempt],
    receipts: &[Receipt],
) -> Option<bool> {
    if work.stage != WorkStage::Done
        || row.work_id != work.id
        || target(work).ok().as_ref() != Some(row.watch.target())
        || decision(work) != row.watch.check().decision
        || has_relocated(row)
        || !matches!(
            row.watch.current_state(access),
            Some(WatchState::Passed | WatchState::ReproducedFailure)
        )
        || !work
            .chunks
            .iter()
            .all(|c| matches!(c.state, ChunkState::Merged | ChunkState::Dropped))
        || !attempts
            .iter()
            .all(|a| a.work_id == work.id && settled(work, a, receipts))
    {
        return None;
    }
    let id = row.follow_up.as_ref()?;
    let archived = resolved(row, access, id)?;
    let repair = archived.repair.as_ref()?;
    let mut chunks = work.chunks.iter().filter(|c| &c.id == id);
    let chunk = chunks.next()?;
    if chunks.next().is_some()
        || chunk.revision != work.revision
        || work.chunks.iter().rev().find(|c| c.id.contains(PREFIX)) != Some(chunk)
    {
        return None;
    }
    let related = attempts.iter().filter(|a| a.chunk_id.as_ref() == Some(id));
    match chunk.state {
        ChunkState::Merged => {
            let builder = integrated_builder(work, chunk, repair, attempts, receipts)?;
            // A second builder on the old chunk must be known not to have sent.
            if !related
                .filter(|a| a.role == Role::Build && a.id != builder.id)
                .all(not_dispatched)
            {
                return None;
            }
            Some(true)
        }
        ChunkState::Dropped
            if chunk.pull.is_none()
                && chunk.attempt_id.as_ref().is_none_or(|attempt_id| {
                    attempts.iter().any(|a| {
                        &a.id == attempt_id && a.chunk_id.as_ref() == Some(id) && not_dispatched(a)
                    })
                })
                && related.clone().all(not_dispatched) =>
        {
            Some(false)
        }
        _ => None,
    }
}

fn resolved<'a>(row: &'a Row, access: &WatchAccess, id: &str) -> Option<&'a Problem> {
    let mut matching = row
        .watch
        .history()
        .iter()
        .filter(|p| p.repair.as_ref().is_some_and(|r| r.request_id == id));
    let p = matching.next()?;
    let repair = p.repair.as_ref()?;
    let resolution = p.resolution.as_ref()?;
    let check = row.watch.check();
    let valid_ticket = |result: &RecheckResult| {
        result.ticket.target == *row.watch.target()
            && result.ticket.check_id == check.id
            && result.ticket.method_version == check.method_version
            && result.ticket.decision == check.decision
            && result.ticket.policy_version == access.policy_version
            && result.ticket.observation.target == *row.watch.target()
            && result
                .ticket
                .observation
                .head
                .as_ref()
                .is_some_and(|sha| is_git_commit_id(sha) && sha == &result.evidence)
    };
    if matching.next().is_some()
        || row
            .watch
            .problem()
            .is_some_and(|current| current.id == p.id || current.repair.is_some())
        || p.first_failure.outcome != CheckOutcome::ReproducedFailure
        || !valid_ticket(&p.first_failure)
        || p.id != p.first_failure.ticket.observation.sequence
        || resolution.outcome != CheckOutcome::Passed
        || !valid_ticket(resolution)
        || resolution.ticket.observation.sequence <= repair.basis.sequence
        || !row.watch.results().contains(resolution)
        || repair.basis.target != *row.watch.target()
        || !row.watch.results().iter().any(|result| {
            valid_ticket(result)
                && result.outcome == CheckOutcome::ReproducedFailure
                && result.ticket.observation == repair.basis
        })
    {
        return None;
    }
    // The generic stop is recorded by the domain when a check passes. An
    // explicit stop/invalidated repair is not an invitation to resume work.
    match repair.state {
        RepairState::Stopped
            if repair.stop_reason.as_deref()
                == Some("condition now passes without verified repair") =>
        {
            Some(p)
        }
        RepairState::Restored if repair.recovery_check.as_ref() == Some(resolution) => Some(p),
        _ => None,
    }
}

fn settled(work: &Work, attempt: &Attempt, receipts: &[Receipt]) -> bool {
    if !(attempt.state.is_closed() || attempt.state == AttemptState::Passed)
        || attempt
            .throw
            .as_ref()
            .is_some_and(|t| t.messages.iter().any(|m| m.sent.is_some() == m.not_sent))
    {
        return false;
    }
    if attempt.role != Role::Build {
        return true;
    }
    // A PR discovered or sent by another builder may still be outstanding.
    // Completion here requires integration or affirmative non-dispatch evidence.
    if attempt.state == AttemptState::Passed || attempt.linked.is_some() {
        return work.chunks.iter().any(|chunk| {
            chunk.state == ChunkState::Merged
                && chunk.attempt_id.as_ref() == Some(&attempt.id)
                && attempt.chunk_id.as_ref() == Some(&chunk.id)
                && attempt.linked.as_ref().map(|l| &l.pull) == chunk.pull.as_ref()
                && completed_receipt(chunk, attempt, receipts)
        });
    }
    // A logical closure of a sent builder is not proof the Dot ended.
    not_dispatched(attempt)
}

fn not_dispatched(attempt: &Attempt) -> bool {
    attempt.state.is_closed()
        && attempt.role == Role::Build
        && attempt.engine == Engine::Dot
        && attempt.linked.is_none()
        && attempt.candidates.is_empty()
        && attempt.throw.as_ref().is_some_and(|t| {
            t.messages.iter().any(|m| m.kind == MessageKind::First)
                && t.messages.iter().all(|m| m.not_sent && m.sent.is_none())
        })
}

fn integrated_builder<'a>(
    work: &Work,
    chunk: &Chunk,
    repair: &Repair,
    attempts: &'a [Attempt],
    receipts: &[Receipt],
) -> Option<&'a Attempt> {
    let id = chunk.attempt_id.as_ref()?;
    let pull = chunk.pull.as_ref()?;
    let mut same = attempts.iter().filter(|a| &a.id == id);
    let a = same.next()?;
    if same.next().is_some()
        || a.work_id != work.id
        || a.chunk_id.as_ref() != Some(&chunk.id)
        || a.revision != chunk.revision
        || a.role != Role::Build
        || a.engine != Engine::Dot
        || a.state != AttemptState::Passed
        || a.started_at < repair.reserved_at?
        || a.started_at >= repair.until
        || a.linked.as_ref().map(|linked| &linked.pull) != Some(pull)
        || pull.repository_id != work.repository.as_ref()?.id.0
        || !is_git_commit_id(&pull.head_sha)
        || !a.throw.as_ref().is_some_and(|t| {
            t.dot_id == repair.builder
                && t.messages
                    .iter()
                    .any(|m| m.kind == MessageKind::First && m.sent.is_some() && !m.not_sent)
                && !t.messages.iter().any(|m| m.kind == MessageKind::Stop)
        })
    {
        return None;
    }
    completed_receipt(chunk, a, receipts).then_some(a)
}

fn completed_receipt(chunk: &Chunk, a: &Attempt, receipts: &[Receipt]) -> bool {
    receipts.iter().rev().find(|r| r.attempt_id == a.id).is_some_and(|receipt| receipt.revision == a.revision
        && receipt.result == ReceiptResult::Done
        && receipt.touches.as_slice() == [chunk.id.as_str()]
        && matches!(&receipt.target, Some(ReceiptTarget::Integrated { sha, .. }) if is_git_commit_id(sha)))
}
