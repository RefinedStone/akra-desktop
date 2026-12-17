//! I0: measurement of a fixed, synthetic cohort, not a completion authority.
//! IDs are run-local ordinals. Do not put prompts, receipts or paths here.
use std::collections::BTreeMap;

mod payload;
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Work {
    pub goal: u64,
    pub plan: u64,
    pub task: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Ticket {
    pub work: Work,
    pub attempt: u64,
    pub request: u64,
    pub room: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Role {
    Plan,
    Implement,
    Observe,
    Verify,
    Review,
    Recover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Model {
    Instant,
    Codex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Usage {
    pub input: u64,
    pub cached_input: u64, // subset of input
    pub output: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    NoExecution,
    Approval,
    Identity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Assigned,
    Accepted,
    Started,
    Poll,
    Changed(u64),
    Answer,
    Exited,
    Verified {
        revision: u64,
        passed: bool,
    },
    Held(Hold),
    View,
    Followup,
    Turn {
        role: Role,
        requested: Model,
        observed: Option<Model>,
        usage: Option<Usage>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sample {
    pub ticket: Ticket,
    pub seq: u64,
    pub ms: u64,
    pub event: Event,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Measures {
    pub attempts: u64,
    pub starts: u64,
    pub unproven_prior_executions: u64,
    pub polls: u64,
    pub changes: u64,
    pub recoveries: u64,
    pub failed_checks: u64,
    pub views: u64,
    pub followups: u64,
    pub elapsed_ms: u64,
    pub first_success_ms: Option<u64>,
    pub hold: Option<Hold>,
    pub rejected: u64,
    // None means routing or usage was not measured; never infer it from a request.
    pub turns: BTreeMap<(Role, Model, Option<Model>), Vec<Option<Usage>>>,
    verified: bool,
    verified_attempt_has_instant_turn: bool,
}

impl Measures {
    pub fn successful(&self) -> bool {
        self.verified && self.hold.is_none()
    }

    pub fn autonomous(&self) -> bool {
        self.successful()
            && self.rejected == 0
            && self.followups == 0
            && self.unproven_prior_executions == 0
            && self.verified_attempt_has_instant_turn
            && self.turns.keys().all(|(_, request, actual)| {
                *request == Model::Instant && *actual == Some(Model::Instant)
            })
    }
}

#[derive(Default)]
struct Attempt {
    ticket: Option<Ticket>,
    accepted: bool,
    active: u64,
    started: bool,
    revision: Option<u64>,
    has_instant_turn: bool,
}

/// One fold per planned task, including tasks still on hold. Source sequence is
/// stable across restarts; a conflicting replay is corrupt, not a second event.
pub(crate) fn measure(work: Work, samples: &[Sample]) -> Measures {
    use Event::*;
    let mut rows = BTreeMap::new();
    for row in samples.iter().filter(|row| row.ticket.work == work) {
        if let Some(old) = rows.insert(row.seq, row) {
            assert_eq!(old, row, "conflicting event identity");
        }
    }
    let mut metrics = Measures::default();
    let mut current = Attempt::default();
    let mut start = None;
    let mut repair = None;
    for row in rows.into_values() {
        if row.event == Assigned
            && current
                .ticket
                .is_none_or(|prior| prior.attempt < row.ticket.attempt && current.active == 0)
        {
            // An executed attempt without a matching observed Instant turn
            // is unknown, not evidence that nobody else supplied model input.
            if current.started && !current.has_instant_turn {
                metrics.unproven_prior_executions += 1;
            }
            metrics.attempts += 1;
            metrics.hold = None;
            metrics.verified = false;
            current = Attempt {
                ticket: Some(row.ticket),
                ..Attempt::default()
            };
            start.get_or_insert(row.ms);
        }
        if current.ticket != Some(row.ticket) {
            metrics.rejected += 1;
            continue;
        }
        metrics.elapsed_ms = row.ms - start.expect("assignment");
        match row.event {
            Assigned => {}
            Accepted => current.accepted = true,
            Started if current.accepted => {
                current.started = true;
                current.active += 1;
                metrics.starts += 1;
                metrics.verified = false;
            }
            Exited if current.active > 0 => current.active -= 1,
            Changed(revision) if current.active > 0 => {
                metrics.changes += 1;
                current.revision = Some(revision);
                metrics.verified = false;
            }
            Verified { revision, passed }
                if current.started && current.active == 0 && current.revision == Some(revision) =>
            {
                metrics.verified = passed;
                // Earlier attempts can veto autonomy, but cannot prove this
                // attempt used Instant. Evidence after verification is too late.
                metrics.verified_attempt_has_instant_turn = passed && current.has_instant_turn;
                if passed {
                    if let Some(failed_revision) = repair.take()
                        && failed_revision != revision
                        && metrics.autonomous()
                    {
                        metrics.recoveries += 1;
                    }
                    metrics.first_success_ms.get_or_insert(metrics.elapsed_ms);
                } else {
                    repair = Some(revision);
                    metrics.failed_checks += 1;
                }
            }
            Held(reason) => metrics.hold = Some(reason),
            Poll => metrics.polls += 1,
            Answer => {} // neither host exit nor verification
            View => metrics.views += 1,
            Followup => metrics.followups += 1,
            Turn {
                role,
                requested,
                observed,
                usage,
            } => {
                current.has_instant_turn |=
                    requested == Model::Instant && observed == Some(Model::Instant);
                metrics
                    .turns
                    .entry((role, requested, observed))
                    .or_default()
                    .push(usage);
            }
            _ => metrics.rejected += 1,
        }
    }
    metrics
}
