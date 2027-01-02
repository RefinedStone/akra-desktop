//! Plan 65 §4.2. Decisions only. The host records an intent and reserves a send
//! before each call. Only the separate merge policy may authorize a GitHub write.
use super::attempt::{
    Attempt, PullRef, RECEIPT_LINE_MAX_CHARS, Receipt, ReceiptResult, ReceiptTarget, Role,
};
use super::engine::Engine;
use super::{Chunk, ChunkState, Work, WorkStage};
use crate::domain::delegation::Delivery;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Ignore,
    Wait,
    AskPerson,
    Call(Role),
    RetryFresh(Role),
    /// D2 §6. Close the dot attempt and check that Codex is enabled before
    /// reserving its replacement. Never run the default dot-first picker here.
    HandoffToCodex(Role),
    BuildSmall,
    Build(Vec<String>),
    Review(ReceiptTarget),
    CheckMerge(PullRef),
    Resplit(Vec<String>),
    AddRepair,
    VerifyWork,
    /// D2 §6 owns nudges, clarification and handoff of a throw.
    FollowThrow(ReceiptResult),
}

/// Inputs read from the ledger and repository, never taken from the new receipt.
#[derive(Default)]
pub struct Progress<'a> {
    pub now: i64,
    /// What the host asked this attempt to inspect, refreshed before deciding.
    pub target: Option<&'a ReceiptTarget>,
    pub public_research: bool,
    pub retried: bool,
    /// A missing acknowledgement is not proof of non-delivery.
    pub dot_delivery: Option<Delivery>,
    pub plan_fixes: u32,
    pub pull_fixes: u32,
    pub consecutive_unchanged: u32,
}

fn current_chunk<'a>(work: &'a Work, attempt: &Attempt) -> Option<&'a Chunk> {
    let id = attempt.chunk_id.as_ref()?;
    work.chunks.iter().find(|chunk| {
        chunk.id == *id && !matches!(chunk.state, ChunkState::Merged | ChunkState::Dropped)
    })
}

fn current(work: &Work, attempt: &Attempt, progress: &Progress<'_>) -> bool {
    if attempt.work_id != work.id
        || attempt.state.is_closed()
        || matches!(work.stage, WorkStage::Done | WorkStage::Stopped)
    {
        return false;
    }
    let chunk = current_chunk(work, attempt);
    if attempt.chunk_id.is_some() && chunk.is_none() {
        return false;
    }
    // Plan and split may themselves produce the current plan in the same
    // ledger write as the receipt. Its input revision still names the attempt.
    let produced_plan = matches!(attempt.role, Role::Plan | Role::Split)
        && matches!(progress.target, Some(ReceiptTarget::Plan { .. }))
        && attempt.revision.checked_add(1) == Some(work.revision);
    if !produced_plan && attempt.revision != chunk.map_or(work.revision, |c| c.revision) {
        return false;
    }
    if attempt.role == Role::Build
        && chunk.is_none_or(|c| c.attempt_id.as_ref() != Some(&attempt.id))
    {
        return false;
    }
    match progress.target {
        Some(ReceiptTarget::Plan { revision }) => chunk.is_none() && work.revision == *revision,
        Some(ReceiptTarget::Pull { pull }) => {
            chunk.is_some_and(|c| c.pull.as_ref() == Some(pull))
                && work
                    .repository
                    .as_ref()
                    .is_some_and(|repo| repo.id.0 == pull.repository_id)
                && attempt
                    .linked
                    .as_ref()
                    .is_none_or(|linked| linked.pull == *pull)
        }
        Some(ReceiptTarget::Integrated { sha, .. }) => {
            chunk.is_none()
                && !sha.trim().is_empty()
                && work.stage == WorkStage::Checking
                && all_merged(work)
        }
        None => attempt.role != Role::Review,
    }
}

fn all_merged(work: &Work) -> bool {
    work.chunks.iter().any(|c| c.state == ChunkState::Merged)
        && work
            .chunks
            .iter()
            .all(|c| matches!(c.state, ChunkState::Dropped | ChunkState::Merged))
}

fn ready_chunks(work: &Work) -> Next {
    let ids: Vec<_> = work
        .chunks
        .iter()
        .filter(|chunk| {
            chunk.state == ChunkState::Waiting
                && chunk.needs.iter().all(|id| {
                    work.chunks
                        .iter()
                        .any(|c| c.id == *id && c.state == ChunkState::Merged)
                })
        })
        .take(work.budget.sends_left as usize)
        .map(|chunk| chunk.id.clone())
        .collect();
    if !ids.is_empty() {
        return Next::Build(ids);
    }
    // Split validates the DAG. Even if an edit leaves an orphan or a cycle,
    // never wait forever with no running chunk to release a dependency.
    if work.chunks.iter().any(|c| {
        matches!(
            c.state,
            ChunkState::Building | ChunkState::Checking | ChunkState::Fixing
        )
    }) {
        Next::Wait
    } else {
        Next::AskPerson
    }
}

/// Only call this after observing the merge in the ledger. A passing review
/// alone never unlocks dependents or selects a development branch SHA.
pub fn after_merge(work: &Work, sha: &str, now: i64) -> Next {
    if matches!(work.stage, WorkStage::Stopped | WorkStage::Done) {
        return Next::Ignore;
    }
    if !work.budget.can_send(now) {
        return Next::AskPerson;
    }
    if all_merged(work) {
        if sha.trim().is_empty() {
            return Next::Wait;
        }
        return Next::Review(ReceiptTarget::Integrated {
            sha: sha.into(),
            repair_proof: None,
        });
    }
    ready_chunks(work)
}

fn review(work: &Work, result: ReceiptResult, progress: &Progress<'_>) -> Next {
    use ReceiptResult::{Fix, Pass, Resplit};
    match (progress.target, result) {
        (Some(ReceiptTarget::Plan { .. }), Pass) => ready_chunks(work),
        (Some(ReceiptTarget::Plan { .. }), Fix) if progress.plan_fixes == 0 => {
            Next::Call(Role::Plan)
        }
        (Some(ReceiptTarget::Pull { pull }), Pass) => Next::CheckMerge(pull.clone()),
        (Some(ReceiptTarget::Pull { .. }), Resplit) => remaining(work),
        (Some(ReceiptTarget::Integrated { .. }), Pass) => Next::VerifyWork,
        (Some(ReceiptTarget::Integrated { .. }), Fix) => Next::AddRepair,
        (Some(ReceiptTarget::Plan { .. }), Fix) => Next::AskPerson,
        _ => retry(Role::Review, progress),
    }
}

fn remaining(work: &Work) -> Next {
    Next::Resplit(
        work.chunks
            .iter()
            .filter(|c| !matches!(c.state, ChunkState::Merged | ChunkState::Dropped))
            .map(|c| c.id.clone())
            .collect(),
    )
}

fn retry(role: Role, progress: &Progress<'_>) -> Next {
    if progress.retried {
        Next::AskPerson
    } else {
        Next::RetryFresh(role)
    }
}

/// A missing receipt means this attempt returned malformed output. The host
/// supplies the current attempt and independently observed target, even then.
pub fn next(
    work: &Work,
    attempt: &Attempt,
    receipt: Option<&Receipt>,
    progress: &Progress<'_>,
) -> Next {
    use ReceiptResult::*;
    if !current(work, attempt, progress)
        || receipt.is_some_and(|r| {
            r.attempt_id != attempt.id
                || r.revision != attempt.revision
                || r.target.as_ref() != progress.target
        })
    {
        return Next::Ignore;
    }
    if !work.budget.can_send(progress.now) || progress.consecutive_unchanged >= 2 {
        return Next::AskPerson;
    }
    let Some(receipt) = receipt else {
        return retry(attempt.role, progress);
    };
    if receipt.line.trim().is_empty() || receipt.line.chars().count() > RECEIPT_LINE_MAX_CHARS {
        return retry(attempt.role, progress);
    }
    match (attempt.role, receipt.result) {
        (_, Pending | Uncertain) => Next::Wait,
        (Role::Build | Role::Research, Failed) if attempt.engine == Engine::Dot => {
            match progress.dot_delivery {
                Some(Delivery::NotSent) => Next::HandoffToCodex(attempt.role),
                Some(Delivery::Accepted | Delivery::Observed) => retry(attempt.role, progress),
                _ => Next::FollowThrow(Failed),
            }
        }
        (_, Failed) => retry(attempt.role, progress),
        (Role::Plan, Ready) => Next::Call(Role::Split),
        (Role::Plan, Facts) => Next::Call(if progress.public_research {
            Role::Research
        } else {
            Role::Explore
        }),
        (Role::Plan | Role::Build, Person) => Next::AskPerson,
        (Role::Plan, Small) => Next::BuildSmall,
        (Role::Split, Ready) => {
            let count = work
                .chunks
                .iter()
                .filter(|c| !matches!(c.state, ChunkState::Merged | ChunkState::Dropped))
                .count();
            match count {
                0 => retry(attempt.role, progress),
                1..=3 => ready_chunks(work),
                _ => Next::Review(ReceiptTarget::Plan {
                    revision: work.revision,
                }),
            }
        }
        (Role::Split | Role::Build, Gap) => Next::Call(Role::Plan),
        (Role::Build, Done) => match progress.target {
            Some(target @ ReceiptTarget::Pull { .. }) => Next::Review(target.clone()),
            _ => Next::Ignore,
        },
        (Role::Review, Fix) if matches!(progress.target, Some(ReceiptTarget::Pull { .. })) => {
            if progress.pull_fixes >= 2 {
                remaining(work)
            } else if let Some(id) = &attempt.chunk_id {
                Next::Build(vec![id.clone()])
            } else {
                Next::Ignore
            }
        }
        (Role::Review, result) => review(work, result, progress),
        (Role::Research, Done) if attempt.engine == Engine::Dot => Next::Call(Role::Read),
        (Role::Explore | Role::Research | Role::Read, Done) => Next::Call(Role::Plan),
        (Role::Build | Role::Research, result @ (Unlinked | NoPull | Asked | Quiet | Fix))
            if attempt.engine == Engine::Dot =>
        {
            Next::FollowThrow(result)
        }
        _ => retry(attempt.role, progress),
    }
}

#[cfg(test)]
mod tests;
