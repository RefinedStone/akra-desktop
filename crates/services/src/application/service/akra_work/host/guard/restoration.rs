//! Project recovery from the current check and the existing Work ledger, never
//! from the existence of a historical repair request alone.
use super::*;
use crate::domain::akra_work::attempt::{Attempt, AttemptState, MessageKind, Receipt};
use crate::domain::git_graph::is_git_commit_id;

pub(super) fn verified(
    work: &Work,
    row: &Row,
    access: &WatchAccess,
    attempts: &[Attempt],
    receipts: &[Receipt],
) -> bool {
    proof(work, row, access, attempts, receipts).is_some()
}

fn proof(
    work: &Work,
    row: &Row,
    access: &WatchAccess,
    attempts: &[Attempt],
    receipts: &[Receipt],
) -> Option<()> {
    if row.failed
        || has_relocated(row)
        || work.stage != WorkStage::Done
        || row.watch.current_state(access) != Some(WatchState::Passed)
        || row.watch.problem().is_some()
    {
        return None;
    }
    let adopted_target = row.watch.target();
    let check = row.watch.check();
    let sha = access.current_head.as_deref()?;
    if !is_git_commit_id(sha)
        || row.last_commit != sha
        || row.work_id != work.id
        || target(work).ok().as_ref() != Some(adopted_target)
        || decision(work) != check.decision
        || check.id != format!("{}#{}", row.path, row.pointer)
        || check.method_version != "json-pointer-v1"
        || !matches!(check.sources.as_slice(), [source] if source.project == adopted_target.project
            && source.kind == SourceKind::File && source.origin_ref == row.path
            && source.tracking_ref == row.path && source.origin_version == check.passed_commit)
        || !matches!(access.current_sources.as_slice(), [source] if source.project == adopted_target.project
            && source.kind == SourceKind::File && source.tracking_ref == row.path
            && source.resolved_ref.is_none()
            && source.version == SourceVersion::Present(sha.to_owned()))
    {
        return None;
    }
    // Match the current original check, and the resolution of the latest
    // problem (not an older successful attempt against a different HEAD).
    let problem = row.watch.history().last()?;
    let repair = problem.repair.as_ref()?;
    let reserved_at = repair.reserved_at?;
    let resolution = problem.resolution.as_ref()?;
    let current = row.watch.last_result()?;
    let failed_head = repair
        .basis
        .head
        .as_deref()
        .filter(|sha| is_git_commit_id(sha))?;
    let check_result = |result: &RecheckResult| {
        result.ticket.target == *adopted_target
            && result.ticket.check_id == check.id
            && result.ticket.method_version == check.method_version
            && result.ticket.decision == check.decision
            && result.ticket.policy_version == access.policy_version
    };
    let same_pass = |result: &RecheckResult| {
        check_result(result)
            && result.outcome == CheckOutcome::Passed
            && result.evidence == sha
            && result.ticket.observation.target == *adopted_target
            && result.ticket.observation.head.as_deref() == Some(sha)
            && result.ticket.observation.sources == access.current_sources
    };
    if !same_pass(current)
        || !same_pass(resolution)
        || Some(&current.ticket.observation) != row.watch.observation()
        || resolution.at > current.at
        || resolution.ticket.observation.sequence > current.ticket.observation.sequence
        || problem.first_failure.outcome != CheckOutcome::ReproducedFailure
        || !check_result(&problem.first_failure)
        || problem.id != problem.first_failure.ticket.observation.sequence
        || repair.basis.target != *adopted_target
        || repair.basis.sequence < problem.first_failure.ticket.observation.sequence
        || repair.basis.sequence >= resolution.ticket.observation.sequence
        || repair.basis.at > resolution.at
        || reserved_at < problem.first_failure.at
        || reserved_at >= repair.until
        || reserved_at > resolution.at
        || failed_head == sha
        || !row.watch.results().iter().any(|result| {
            check_result(result)
                && result.outcome == CheckOutcome::ReproducedFailure
                && result.evidence == failed_head
                && result.ticket.observation == repair.basis
        })
    {
        return None;
    }
    // The current host records repair progress in Work/Attempt/Receipt,
    // not the pure watch's intermediate repair events. A generic stop from
    // rechecking the now-passing condition is not evidence of a repair;
    // it only allows us to consult the independently persisted Work evidence.
    // An explicit stop, failed reservation or stale domain merge never qualifies.
    let compatible = match repair.state {
        RepairState::Stopped => {
            repair.stop_reason.as_deref() == Some("condition now passes without verified repair")
        }
        RepairState::Restored => {
            repair.merged_commit.as_deref() == Some(sha)
                && repair.recovery_check.as_ref() == Some(resolution)
        }
        _ => false,
    };
    if !compatible
        || row
            .follow_up
            .as_ref()
            .is_some_and(|id| id != &repair.request_id)
    {
        return None;
    }
    let mut chunks = work
        .chunks
        .iter()
        .filter(|chunk| chunk.id == repair.request_id);
    let chunk = chunks.next()?;
    if chunks.next().is_some()
        || chunk.state != ChunkState::Merged
        || chunk.revision != work.revision
        || work.chunks.iter().rev().find(|c| c.id.contains(PREFIX)) != Some(chunk)
    {
        return None;
    }
    let builder = unique_attempt(attempts, chunk.attempt_id.as_deref()?)?;
    let pull = chunk.pull.as_ref()?;
    if builder.work_id != work.id
        || builder.chunk_id.as_ref() != Some(&chunk.id)
        || builder.revision != chunk.revision
        || builder.role != Role::Build
        || builder.engine != Engine::Dot
        || builder.state != AttemptState::Passed
        || builder.started_at < reserved_at
        || builder.started_at > resolution.at
        || builder.started_at >= repair.until
        || builder.linked.as_ref().map(|linked| &linked.pull) != Some(pull)
        || pull.repository_id != adopted_target.repository_id.0
        || !is_git_commit_id(&pull.head_sha)
        || !builder.throw.as_ref().is_some_and(|throw| {
            throw.dot_id == repair.builder
                && throw.messages.iter().any(|message| {
                    message.kind == MessageKind::First
                        && message.sent.is_some()
                        && !message.not_sent
                })
                && !throw
                    .messages
                    .iter()
                    .any(|message| message.kind == MessageKind::Stop)
        })
    {
        return None;
    }
    let (merged_index, merged) = latest_receipt(receipts, builder)?;
    if merged.result != ReceiptResult::Done
        || merged.touches.as_slice() != [chunk.id.as_str()]
        || !matches!(&merged.target, Some(ReceiptTarget::Integrated { sha: integrated, .. }) if integrated == sha)
    {
        return None;
    }

    let Some(ReceiptTarget::Integrated {
        repair_proof: Some(merge_proof),
        ..
    }) = &merged.target
    else {
        return None;
    };
    if !merge_proof.atomic_base
        || merge_proof.pull != *pull
        || merge_proof.base_sha != failed_head
        || merge_proof.confirmed_at < repair.basis.at
        || merge_proof.confirmed_at >= repair.until
        || merge_proof.confirmed_at > access.now
    {
        return None;
    }

    // A Codex review of the exact linked PR must precede the builder's
    // integrated receipt; a whole-work review of that same integrated SHA
    // must follow it. Receipt ordering is the durable ledger sequence.
    let review_prefix = format!("{}/review/", builder.id);
    let reviewer = latest_attempt(attempts, |attempt| {
        attempt.work_id == work.id
            && attempt.chunk_id.as_ref() == Some(&chunk.id)
            && attempt.revision == chunk.revision
            && attempt.role == Role::Review
            && attempt.engine == Engine::Codex
            && attempt.id.starts_with(&review_prefix)
    })?;
    let (reviewed_index, reviewed) = latest_receipt(receipts, reviewer)?;
    if reviewer.state != AttemptState::Passed
        || reviewer.started_at < builder.started_at
        || reviewer.started_at > resolution.at
        || reviewer.started_at > merge_proof.confirmed_at
        || reviewer.id != merge_proof.review_attempt_id
        || reviewed_index >= merged_index
        || reviewed.result != ReceiptResult::Pass
        || !matches!(&reviewed.target, Some(ReceiptTarget::Pull { pull: reviewed }) if reviewed == pull)
    {
        return None;
    }

    let whole = latest_attempt(attempts, |attempt| {
        attempt.work_id == work.id
            && attempt.chunk_id.is_none()
            && attempt.revision == work.revision
            && attempt.role == Role::Review
            && attempt.engine == Engine::Codex
    })?;
    let (whole_index, integrated) = latest_receipt(receipts, whole)?;
    if whole.state != AttemptState::Passed
        || whole.started_at < merge_proof.confirmed_at
        || whole.started_at >= repair.until
        || whole_index <= merged_index
        || integrated.result != ReceiptResult::Pass
        || !matches!(&integrated.target, Some(ReceiptTarget::Integrated { sha: integrated, repair_proof: None }) if integrated == sha)
    {
        return None;
    }
    Some(())
}

fn unique_attempt<'a>(attempts: &'a [Attempt], id: &str) -> Option<&'a Attempt> {
    let mut matching = attempts.iter().filter(|attempt| attempt.id == id);
    let attempt = matching.next()?;
    matching.next().is_none().then_some(attempt)
}

fn latest_attempt(attempts: &[Attempt], matches: impl Fn(&Attempt) -> bool) -> Option<&Attempt> {
    let latest = attempts
        .iter()
        .filter(|a| matches(a))
        .max_by_key(|a| a.started_at)?;
    if attempts
        .iter()
        .filter(|a| matches(a) && a.started_at == latest.started_at)
        .count()
        != 1
    {
        return None;
    }
    unique_attempt(attempts, &latest.id)
}

fn latest_receipt<'a>(receipts: &'a [Receipt], attempt: &Attempt) -> Option<(usize, &'a Receipt)> {
    receipts
        .iter()
        .enumerate()
        .rev()
        .find(|(_, receipt)| receipt.attempt_id == attempt.id)
        .filter(|(_, receipt)| receipt.revision == attempt.revision)
}
