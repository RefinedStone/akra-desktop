//! Provenance plus every context check is required to attach a PR (#4440, D2 section 5).
use sha2::{Digest, Sha256};

use super::attempt::{Attempt, LinkedBy, LinkedPull, MessageKind, PullRef};
use super::engine::Engine;
use super::pull_facts::{PullContext, PullContextRejection, has_text, validate_context};

/// The branch a throw asks for. The attempt id alone gives it, so it is unique and never read from a reply.
pub fn work_branch(attempt_id: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(attempt_id));
    format!("akra/{}", &digest[..12])
}

/// `None`: the first message did not ask for a branch. Attempts from before the rule stay candidates.
pub fn asked_branch(attempt: &Attempt) -> Option<String> {
    let branch = work_branch(&attempt.id);
    let mut messages = attempt.throw.iter().flat_map(|throw| &throw.messages);
    messages
        .any(|message| message.kind == MessageKind::First && message.text.contains(&branch))
        .then_some(branch)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullProvenance {
    /// The provider reports that this dot reply contains this exact PR and answers this sent message.
    Reply {
        pull: PullRef,
        dot_id: String,
        room_id: String,
        reply_to: String,
        replied_at: i64,
    },
    /// GitHub reports this head branch. The caller saw no other PR of the repository with the same name.
    Branch { pull: PullRef, head_branch: String },
    /// Explicit confirmation, scoped to this attempt and chunk revision.
    Person {
        pull: PullRef,
        attempt_id: String,
        revision: u64,
    },
    /// The kernel's delivery receipt, never a dot's claim of delivery.
    Delivery {
        pull: PullRef,
        attempt_id: String,
        revision: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkQuestionState {
    NotAsked,
    Asked,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateNext {
    AskOnce,
    AwaitEvidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullLinkRejection {
    Context(PullContextRejection),
    QuestionHistoryUnknown,
    ProvenancePullMismatch,
    ReplyNotFromDotAttempt,
    ThrowUnknown,
    ReplySourceMismatch,
    ReplyNotToThisThrow,
    ReplyPredatesMessage,
    BranchNotAsked,
    ConfirmationAttemptMismatch,
    ConfirmationRevisionMismatch,
    DeliveryNotFromCodex,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullLinkDecision {
    Linked(LinkedPull),
    /// Even a singleton candidate remains unlinked. Caller persists Asked before dispatching a question.
    Candidate {
        reason: CandidateReason,
        next: CandidateNext,
    },
    Rejected(PullLinkRejection),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateReason {
    MissingProvenance,
}

pub fn decide_pull_link(
    context: &PullContext<'_>,
    provenance: Option<&PullProvenance>,
    question: LinkQuestionState,
) -> PullLinkDecision {
    if let Err(reason) = validate_context(context) {
        return PullLinkDecision::Rejected(PullLinkRejection::Context(reason));
    }
    let Some(provenance) = provenance else {
        let next = match question {
            LinkQuestionState::NotAsked => CandidateNext::AskOnce,
            LinkQuestionState::Asked => CandidateNext::AwaitEvidence,
            LinkQuestionState::Unknown => {
                return PullLinkDecision::Rejected(PullLinkRejection::QuestionHistoryUnknown);
            }
        };
        return PullLinkDecision::Candidate {
            reason: CandidateReason::MissingProvenance,
            next,
        };
    };
    match validate_provenance(context, provenance) {
        Ok(linked_by) => PullLinkDecision::Linked(LinkedPull {
            pull: context.pull.pull.clone(),
            linked_by,
        }),
        Err(reason) => PullLinkDecision::Rejected(reason),
    }
}

fn validate_provenance(
    context: &PullContext<'_>,
    provenance: &PullProvenance,
) -> Result<LinkedBy, PullLinkRejection> {
    use PullLinkRejection as Reject;
    let pull = match provenance {
        PullProvenance::Reply { pull, .. }
        | PullProvenance::Branch { pull, .. }
        | PullProvenance::Person { pull, .. }
        | PullProvenance::Delivery { pull, .. } => pull,
    };
    if pull != &context.pull.pull {
        return Err(Reject::ProvenancePullMismatch);
    }
    match provenance {
        PullProvenance::Reply {
            dot_id,
            room_id,
            reply_to,
            replied_at,
            ..
        } => {
            if context.attempt.engine != Engine::Dot {
                return Err(Reject::ReplyNotFromDotAttempt);
            }
            let thrown = context.attempt.throw.as_ref().ok_or(Reject::ThrowUnknown)?;
            if !has_text(dot_id)
                || !has_text(room_id)
                || dot_id != &thrown.dot_id
                || room_id != &thrown.room_id
            {
                return Err(Reject::ReplySourceMismatch);
            }
            let sent = thrown
                .messages
                .iter()
                .filter(|message| message.kind != MessageKind::Stop)
                .filter_map(|message| message.sent.as_ref())
                .find(|sent| {
                    sent.service_time && has_text(reply_to) && &sent.message_id == reply_to
                })
                .ok_or(Reject::ReplyNotToThisThrow)?;
            if *replied_at < sent.at {
                return Err(Reject::ReplyPredatesMessage);
            }
            Ok(LinkedBy::Reply)
        }
        PullProvenance::Branch { head_branch, .. } => {
            if asked_branch(context.attempt).as_ref() != Some(head_branch) {
                return Err(Reject::BranchNotAsked);
            }
            Ok(LinkedBy::Branch)
        }
        PullProvenance::Person {
            attempt_id,
            revision,
            ..
        }
        | PullProvenance::Delivery {
            attempt_id,
            revision,
            ..
        } => {
            if matches!(provenance, PullProvenance::Delivery { .. })
                && context.attempt.engine != Engine::Codex
            {
                return Err(Reject::DeliveryNotFromCodex);
            }
            if attempt_id != &context.attempt.id {
                return Err(Reject::ConfirmationAttemptMismatch);
            }
            if *revision != context.attempt.revision {
                return Err(Reject::ConfirmationRevisionMismatch);
            }
            Ok(if matches!(provenance, PullProvenance::Person { .. }) {
                LinkedBy::Person
            } else {
                LinkedBy::Delivery
            })
        }
    }
}

#[cfg(test)]
#[path = "pull_link_tests.rs"]
mod tests;
