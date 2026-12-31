//! Pure facts for PR decisions. Callers map provider results here without erasing unknowns.
//! No transport, clock, credential, or repository access belongs in this module.
use super::attempt::{Attempt, MessageKind, PullRef, Role};
use super::engine::Engine;
use super::{Chunk, ChunkState, Work, WorkStage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullState {
    Open,
    Draft,
    Closed,
    Merged,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullFacts {
    pub pull: PullRef,
    pub base_branch: Option<String>,
    /// Missing/deleted head repository is unknown, never proof of a non-fork.
    pub head_repository_id: Option<String>,
    /// Epoch milliseconds; callers must not round the attempt backwards to fit a PR.
    pub opened_at: Option<i64>,
    pub state: PullState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullAssignment {
    pub pull: PullRef,
    pub attempt_id: String,
}

/// The complete ledger, not a repository-filtered or partially loaded page.
#[derive(Clone, Copy, Debug)]
pub enum PullAssignments<'a> {
    Complete(&'a [PullAssignment]),
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct PullContext<'a> {
    pub work: &'a Work,
    pub attempt: &'a Attempt,
    pub pull: &'a PullFacts,
    pub assignments: PullAssignments<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullContextRejection {
    InvalidIdentity,
    WorkNotActive,
    WrongWork,
    NotBuildAttempt,
    UnsupportedEngine,
    AttemptClosed,
    ChunkUnknown,
    ChunkNotActive,
    CurrentAttemptUnknown,
    NotCurrentAttempt,
    RevisionChanged,
    RepositoryUnknown,
    RepositoryMismatch,
    BaseUnknown,
    BaseMismatch,
    OpenedAtUnknown,
    ThrowUnknown,
    ThrowTimeUnknown,
    OpenedBeforeAttempt,
    HeadRepositoryUnknown,
    ForkNotSupported,
    PullStateUnknown,
    PullNotOpen,
    AssignmentsUnknown,
    InvalidAssignment,
    LinkedToOtherAttempt,
    AttemptAlreadyLinked,
}

pub(super) fn has_text(value: &str) -> bool {
    !value.trim().is_empty()
}

pub(super) fn valid_pull(pull: &PullRef) -> bool {
    has_text(&pull.repository_id) && pull.number > 0 && has_text(&pull.head_sha)
}

pub(super) fn same_pull(left: &PullRef, right: &PullRef) -> bool {
    left.repository_id == right.repository_id && left.number == right.number
}

pub(super) fn validate_context<'a>(
    context: &PullContext<'a>,
) -> Result<&'a Chunk, PullContextRejection> {
    use PullContextRejection as Reject;
    let PullContext {
        work,
        attempt,
        pull,
        assignments,
    } = context;
    if !has_text(&work.id) || !has_text(&attempt.id) || !valid_pull(&pull.pull) {
        return Err(Reject::InvalidIdentity);
    }
    if matches!(work.stage, WorkStage::Done | WorkStage::Stopped) {
        return Err(Reject::WorkNotActive);
    }
    if attempt.work_id != work.id {
        return Err(Reject::WrongWork);
    }
    if attempt.role != Role::Build {
        return Err(Reject::NotBuildAttempt);
    }
    if !attempt.engine.traits().ready || !attempt.engine.traits().ships {
        return Err(Reject::UnsupportedEngine);
    }
    if attempt.state.is_closed() {
        return Err(Reject::AttemptClosed);
    }
    let chunk = attempt
        .chunk_id
        .as_ref()
        .filter(|id| has_text(id))
        .and_then(|id| work.chunks.iter().find(|chunk| &chunk.id == id))
        .ok_or(Reject::ChunkUnknown)?;
    if !matches!(
        chunk.state,
        ChunkState::Building | ChunkState::Checking | ChunkState::Fixing
    ) {
        return Err(Reject::ChunkNotActive);
    }
    let current = chunk
        .attempt_id
        .as_deref()
        .filter(|id| has_text(id))
        .ok_or(Reject::CurrentAttemptUnknown)?;
    if current != attempt.id {
        return Err(Reject::NotCurrentAttempt);
    }
    // An unrelated plan edit does not invalidate this chunk (A1's revision contract).
    if chunk.revision != attempt.revision {
        return Err(Reject::RevisionChanged);
    }
    let repository = work
        .repository
        .as_ref()
        .filter(|repository| has_text(&repository.id.0))
        .ok_or(Reject::RepositoryUnknown)?;
    if repository.id.0 != pull.pull.repository_id {
        return Err(Reject::RepositoryMismatch);
    }
    let base = pull
        .base_branch
        .as_deref()
        .filter(|base| has_text(base))
        .ok_or(Reject::BaseUnknown)?;
    if !has_text(&repository.base_branch.0) {
        return Err(Reject::BaseUnknown);
    }
    if repository.base_branch.0 != base {
        return Err(Reject::BaseMismatch);
    }
    let opened_at = pull.opened_at.ok_or(Reject::OpenedAtUnknown)?;
    if opened_at < opening_bound(attempt)? {
        return Err(Reject::OpenedBeforeAttempt);
    }
    let head_repository = pull
        .head_repository_id
        .as_deref()
        .filter(|id| has_text(id))
        .ok_or(Reject::HeadRepositoryUnknown)?;
    if head_repository != repository.id.0 {
        return Err(Reject::ForkNotSupported);
    }
    match pull.state {
        PullState::Unknown => return Err(Reject::PullStateUnknown),
        PullState::Closed | PullState::Merged => return Err(Reject::PullNotOpen),
        PullState::Open | PullState::Draft => {}
    }
    let PullAssignments::Complete(assignments) = assignments else {
        return Err(Reject::AssignmentsUnknown);
    };
    for assignment in *assignments {
        if !valid_pull(&assignment.pull) || !has_text(&assignment.attempt_id) {
            return Err(Reject::InvalidAssignment);
        }
        if same_pull(&assignment.pull, &pull.pull) && assignment.attempt_id != attempt.id {
            return Err(Reject::LinkedToOtherAttempt);
        }
    }
    if attempt
        .linked
        .as_ref()
        .is_some_and(|linked| !same_pull(&linked.pull, &pull.pull))
    {
        return Err(Reject::AttemptAlreadyLinked);
    }
    Ok(chunk)
}

fn opening_bound(attempt: &Attempt) -> Result<i64, PullContextRejection> {
    use PullContextRejection as Reject;
    if attempt.engine != Engine::Dot {
        return Ok(attempt.started_at);
    }
    let thrown = attempt.throw.as_ref().ok_or(Reject::ThrowUnknown)?;
    let mut first_messages = thrown
        .messages
        .iter()
        .filter(|message| message.kind == MessageKind::First);
    let first = first_messages.next().ok_or(Reject::ThrowTimeUnknown)?;
    if first_messages.next().is_some() {
        return Err(Reject::ThrowTimeUnknown);
    }
    let sent = first
        .sent
        .as_ref()
        .filter(|sent| sent.service_time && has_text(&sent.message_id))
        .ok_or(Reject::ThrowTimeUnknown)?;
    // sent.at is a service timestamp; started_at belongs to this PC.
    Ok(sent.at)
}
