//! Plan 66: pure, durable watch of an adopted completion check.
//! Store separately from Work/Receipt: neither historical completion nor old JSON is rewritten.
//! One row per (target, check.id); storage must enforce uniqueness and atomic version CAS.
//! Ports must resolve source generations, consent and fresh GitHub facts at each boundary, and
//! persist reservations before I/O. A reservation is never proof of delivery or permission to resend.
use serde::{Deserialize, Serialize};

use super::Budget;
use super::attempt::PullRef;
use super::pull_merge::MergePermit;
use super::repository::{BaseBranch, GithubRepositoryId};
use super::speech::ProjectKey;
use crate::domain::project_context::SourceKind;

const MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WatchTarget {
    pub project: ProjectKey,
    pub repository_id: GithubRepositoryId,
    pub branch: BaseBranch,
    pub goal_id: String,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionVersion {
    pub id: String,
    pub version: u64,
}

/// Explicitly adopted by the original successful verification, not merely read or lent.
/// The immutable origin and its version are distinct from the approved current lookup address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdoptedSource {
    pub project: ProjectKey,
    pub kind: SourceKind,
    pub origin_ref: String,
    pub origin_version: String,
    pub tracking_ref: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdoptedCheck {
    pub id: String,
    pub method_version: String,
    pub passed_commit: String,
    pub passed_evidence: String,
    pub passed_at: i64,
    pub decision: DecisionVersion,
    pub sources: Vec<AdoptedSource>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepairMode {
    #[default]
    Notify,
    /// Only an explicit grant scoped to this watch, never inherited from engine settings.
    Automatic,
}

/// All actions are scoped to the watch target and original decision. Epoch milliseconds.
/// The single balance counts reservations for rechecks, fixes, independent reviews and merge intents.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WatchPolicy {
    pub version: u64,
    pub read: bool,
    pub recheck: bool,
    pub until: i64,
    pub calls: u32,
    #[serde(default)]
    pub repair: RepairMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchAccess {
    pub target: WatchTarget,
    pub decision: DecisionVersion,
    pub policy_version: u64,
    /// Only currently readable, unlocked, non-forgotten exact generations, including
    /// originating projects of derived evidence (resolved by the caller).
    pub readable_projects: Vec<ProjectKey>,
    pub enabled: bool,
    pub cycle_enabled: bool,
    /// Freshly authorized executor identities. No implicit fallback.
    pub allowed_dots: Vec<String>,
    pub current_head: Option<String>,
    /// Fresh versions for the adopted tracking addresses, supplied by the source authority.
    pub current_sources: Vec<ObservedSource>,
    pub now: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceVersion {
    Present(String),
    Missing,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObservedSource {
    pub project: ProjectKey,
    pub kind: SourceKind,
    pub tracking_ref: String,
    /// Actual current location (e.g. after a rename), never substitutes for the adopted identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_ref: Option<String>,
    pub version: SourceVersion,
}

/// A complete snapshot of precisely the adopted sources, not an arbitrary reference event.
/// sequence is a durable monotonically increasing observation cursor in the caller's ledger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub target: WatchTarget,
    pub sequence: u64,
    pub head: Option<String>,
    pub sources: Vec<ObservedSource>,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecheckTicket {
    pub target: WatchTarget,
    pub check_id: String,
    pub method_version: String,
    pub decision: DecisionVersion,
    pub policy_version: u64,
    pub observation: Observation,
    pub request_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckOutcome {
    Passed,
    ReproducedFailure,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecheckResult {
    pub ticket: RecheckTicket,
    pub outcome: CheckOutcome,
    pub evidence: String,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatchState {
    Passed,
    Pending,
    ReproducedFailure,
    Unknown,
    Replaced,
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Approval {
    pub target: WatchTarget,
    pub check_id: String,
    pub problem_id: u64,
    pub decision: DecisionVersion,
    pub policy_version: u64,
    pub until: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepairState {
    Reserved,
    AwaitingConfirmation,
    Sent,
    Received,
    PullReady,
    ReviewReserved,
    Reviewed,
    MergeReserved,
    Merged,
    Restored,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewReservation {
    pub target: WatchTarget,
    pub check_id: String,
    pub repair_request_id: String,
    pub request_id: String,
    pub reviewer: String,
    pub pull: PullRef,
    pub base_sha: String,
    pub observation_sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeReservation {
    pub target: WatchTarget,
    pub check_id: String,
    pub repair_request_id: String,
    pub pull: PullRef,
    pub base_sha: String,
    pub verification_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Repair {
    pub state: RepairState,
    pub request_id: String,
    pub builder: String,
    /// Immutable initial reservation time. A later re-confirm changes only
    /// the repair basis. Older rows without proof cannot claim restoration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved_at: Option<i64>,
    pub basis: Observation,
    pub sent_receipt: Option<String>,
    pub received_receipt: Option<String>,
    pub pull: Option<PullRef>,
    pub pull_sequence: u64,
    pub review: Option<ReviewReservation>,
    pub review_evidence: Option<String>,
    pub merge: Option<MergeReservation>,
    pub merged_commit: Option<String>,
    pub recovery_check: Option<RecheckResult>,
    pub stop_reason: Option<String>,
    /// An approval is consumed when reserved, but its expiry still fences subsequent actions.
    pub until: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Problem {
    pub id: u64,
    pub first_failure: RecheckResult,
    pub resolution: Option<RecheckResult>,
    pub deferred: bool,
    pub approval: Option<Approval>,
    pub repair: Option<Repair>,
}

/// Private fields prevent normal callers bypassing transition checks. Deserialization is for
/// trusted durable records only, not for granting authority from an external response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Watch {
    target: WatchTarget,
    check: AdoptedCheck,
    policy: WatchPolicy,
    version: u64,
    budget: Budget,
    state: WatchState,
    observation: Option<Observation>,
    pending: Option<RecheckTicket>,
    results: Vec<RecheckResult>,
    problem: Option<Problem>,
    history: Vec<Problem>,
    used_requests: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEvent {
    Observe(Observation),
    ReserveRecheck {
        request_id: String,
    },
    Rechecked(RecheckResult),
    Defer {
        problem_id: u64,
    },
    ApproveOnce(Approval),
    /// Keep the existing Work attempt, without issuing a new dispatch or extending the grant.
    Reconfirm {
        request_id: String,
    },
    ReserveRepair {
        problem_id: u64,
        request_id: String,
        builder: String,
    },
    Sent {
        request_id: String,
        receipt: String,
    },
    Received {
        request_id: String,
        receipt: String,
    },
    LinkPull {
        request_id: String,
        pull: PullRef,
        branch: BaseBranch,
        sequence: u64,
    },
    ReserveReview {
        request_id: String,
        reviewer: String,
        pull: PullRef,
    },
    Reviewed {
        reservation: ReviewReservation,
        passed: bool,
        evidence: String,
    },
    /// Produced ONLY by the existing pull_merge policy against current independent review,
    /// exact artifact, complete required checks, change risk and repository permissions.
    ReserveMerge(MergePermit),
    Merged {
        reservation: MergeReservation,
        commit: String,
    },
    Stop {
        request_id: String,
        reason: String,
    },
    /// Caller must supply the changed live access snapshot (not a stale approval).
    Invalidate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchError {
    Invalid,
    Stale,
    Forbidden,
    Duplicate,
    WrongState,
    Exhausted,
}

type Result<T> = std::result::Result<T, WatchError>;

impl Watch {
    pub fn new(target: WatchTarget, check: AdoptedCheck, policy: WatchPolicy) -> Result<Self> {
        if !text(&target.project.id)
            || !text(&target.repository_id.0)
            || !text(&target.branch.0)
            || !text(&target.goal_id)
            || !text(&check.id)
            || !text(&check.method_version)
            || !text(&check.passed_commit)
            || !text(&check.passed_evidence)
            || !text(&check.decision.id)
            || check.sources.is_empty()
            || check.sources.iter().enumerate().any(|(i, s)| {
                !text(&s.project.id)
                    || !text(&s.origin_ref)
                    || !text(&s.origin_version)
                    || !text(&s.tracking_ref)
                    || check.sources[..i].iter().any(|p| {
                        p.project == s.project
                            && p.kind == s.kind
                            && p.tracking_ref == s.tracking_ref
                    })
            })
        {
            return Err(WatchError::Invalid);
        }
        Ok(Self {
            target,
            check,
            version: 0,
            budget: Budget {
                sends_left: policy.calls,
                until: policy.until,
            },
            policy,
            state: WatchState::Passed,
            observation: None,
            pending: None,
            results: Vec::new(),
            problem: None,
            history: Vec::new(),
            used_requests: Vec::new(),
        })
    }

    pub fn target(&self) -> &WatchTarget {
        &self.target
    }
    pub fn check(&self) -> &AdoptedCheck {
        &self.check
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn state(&self) -> WatchState {
        self.state
    }
    pub fn budget(&self) -> &Budget {
        &self.budget
    }
    pub fn observation(&self) -> Option<&Observation> {
        self.observation.as_ref()
    }
    pub fn pending(&self) -> Option<&RecheckTicket> {
        self.pending.as_ref()
    }
    pub fn last_result(&self) -> Option<&RecheckResult> {
        self.results.last()
    }
    pub fn results(&self) -> &[RecheckResult] {
        &self.results
    }
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }
    pub fn history(&self) -> &[Problem] {
        &self.history
    }

    /// Projection and effect callers must check live access before consulting private records.
    /// Forgetting must physically erase the row and its derived records in the storage layer.
    pub fn visible(&self, access: &WatchAccess) -> bool {
        !matches!(self.state, WatchState::Replaced | WatchState::Revoked) && self.authorized(access)
    }

    /// Fresh projection: a historical pass is not a current observation after seven days.
    pub fn current_state(&self, access: &WatchAccess) -> Option<WatchState> {
        if !self.visible(access) {
            return None;
        }
        if let Some(o) = &self.observation {
            if o.head != access.current_head
                || !same_sources(&o.sources, &access.current_sources)
                || !fresh(o.at, access.now)
            {
                return Some(WatchState::Unknown);
            }
        } else if access.current_head.as_deref() != Some(&self.check.passed_commit)
            || !fresh(self.check.passed_at, access.now)
            || !self.original_sources(&access.current_sources)
        {
            return Some(WatchState::Unknown);
        }
        if matches!(
            self.state,
            WatchState::Passed | WatchState::ReproducedFailure
        ) && self.last_result().is_some_and(|r| !fresh(r.at, access.now))
        {
            return Some(WatchState::Unknown);
        }
        Some(self.state)
    }

    /// This tests current authority, not whether the request has already left the process.
    /// Only the winner of the persisted reservation CAS may dispatch; on restart reconcile
    /// request_id/PR first, never dispatch merely because this returns true.
    pub fn may_dispatch(
        &self,
        access: &WatchAccess,
        expected_version: u64,
        request_id: &str,
    ) -> bool {
        if self.version != expected_version || !self.visible(access) {
            return false;
        }
        if let Some(ticket) = &self.pending
            && ticket.request_id == request_id
        {
            return self.policy.recheck
                && self
                    .current_observation(access)
                    .is_ok_and(|o| same_basis(o, &ticket.observation));
        }
        let Some(r) = self.problem.as_ref().and_then(|p| p.repair.as_ref()) else {
            return false;
        };
        if !access.cycle_enabled
            || access.now >= r.until
            || !access.allowed_dots.contains(&r.builder)
            || self.require_failure(access).is_err()
        {
            return false;
        }
        match r.state {
            RepairState::Reserved => {
                r.request_id == request_id
                    && self
                        .current_observation(access)
                        .is_ok_and(|o| same_basis(o, &r.basis))
            }
            RepairState::ReviewReserved => r.review.as_ref().is_some_and(|v| {
                v.request_id == request_id
                    && access.allowed_dots.contains(&v.reviewer)
                    && access.current_head.as_deref() == Some(&v.base_sha)
            }),
            _ => false,
        }
    }

    /// Existing pull_merge policy must be recomputed at actual dispatch. A merge reservation
    /// is an intent for reconciliation after a crash, not a reusable merge command.
    pub fn may_merge(
        &self,
        access: &WatchAccess,
        expected_version: u64,
        permit: &MergePermit,
    ) -> bool {
        self.version == expected_version
            && self.visible(access)
            && access.cycle_enabled
            && self.require_failure(access).is_ok()
            && permit.base_branch == self.target.branch.0
            && access.current_head.as_deref() == Some(&permit.base_sha)
            && self
                .problem
                .as_ref()
                .and_then(|p| p.repair.as_ref())
                .is_some_and(|r| {
                    r.state == RepairState::MergeReserved
                        && access.now < r.until
                        && access.allowed_dots.contains(&r.builder)
                        && r.review
                            .as_ref()
                            .is_some_and(|v| access.allowed_dots.contains(&v.reviewer))
                        && r.merge.as_ref().is_some_and(|m| {
                            m.pull == permit.pull
                                && m.base_sha == permit.base_sha
                                && m.verification_sha == permit.verification_sha
                        })
                })
    }

    fn original_sources(&self, sources: &[ObservedSource]) -> bool {
        sources.len() == self.check.sources.len()
            && self.check.sources.iter().all(|s| {
                sources.iter().any(|o| {
                    o.project == s.project
                        && o.kind == s.kind
                        && o.tracking_ref == s.tracking_ref
                        && o.version == SourceVersion::Present(s.origin_version.clone())
                })
            })
    }

    fn authorized(&self, access: &WatchAccess) -> bool {
        self.policy.read
            && access.enabled
            && access.now < self.policy.until
            && access.target == self.target
            && access.decision == self.check.decision
            && access.policy_version == self.policy.version
            && access.readable_projects.contains(&self.target.project)
            && self
                .check
                .sources
                .iter()
                .all(|s| access.readable_projects.contains(&s.project))
    }

    /// The caller persists this whole update with expected_version CAS before performing effects.
    /// Any rejection leaves the old snapshot unchanged (including its budget).
    pub fn apply(
        &mut self,
        expected_version: u64,
        access: &WatchAccess,
        event: WatchEvent,
    ) -> Result<()> {
        if self.version != expected_version {
            return Err(WatchError::Stale);
        }
        if matches!(self.state, WatchState::Revoked | WatchState::Replaced) {
            return Err(WatchError::WrongState);
        }
        let mut next = self.clone();
        if matches!(event, WatchEvent::Invalidate) {
            next.invalidate(access)?;
        } else {
            if !self.authorized(access) {
                return Err(WatchError::Forbidden);
            }
            next.transition(access, event)?;
        }
        next.version = self.version.checked_add(1).ok_or(WatchError::Exhausted)?;
        *self = next;
        Ok(())
    }

    fn invalidate(&mut self, access: &WatchAccess) -> Result<()> {
        // Different project ids/repositories are not an authority to retire this record.
        if access.target.project.id != self.target.project.id
            || access.target.repository_id != self.target.repository_id
            || access.target.goal_id != self.target.goal_id
        {
            return Err(WatchError::Forbidden);
        }
        if access.policy_version < self.policy.version
            || access.target.project.generation < self.target.project.generation
            || access.target.revision < self.target.revision
            || (access.decision.id == self.check.decision.id
                && access.decision.version < self.check.decision.version)
        {
            return Err(WatchError::Stale);
        }
        if self.authorized(access) {
            return Err(WatchError::Invalid);
        }
        self.state = if access.target.project == self.target.project
            && (access.target.revision > self.target.revision
                || access.decision != self.check.decision)
        {
            WatchState::Replaced
        } else {
            WatchState::Revoked
        };
        self.pending = None;
        self.stop_repair("watch invalidated");
        Ok(())
    }

    fn transition(&mut self, access: &WatchAccess, event: WatchEvent) -> Result<()> {
        match event {
            WatchEvent::Observe(observation) => self.observe(access, observation),
            WatchEvent::ReserveRecheck { request_id } => self.reserve_recheck(access, request_id),
            WatchEvent::Rechecked(result) => self.rechecked(access, result),
            WatchEvent::Defer { problem_id } => {
                let p = self.problem_mut(problem_id)?;
                if p.repair.is_some() {
                    return Err(WatchError::WrongState);
                }
                p.deferred = true;
                p.approval = None;
                Ok(())
            }
            WatchEvent::Reconfirm { request_id } => {
                self.require_failure(access)?;
                let basis = self.current_observation(access)?.clone();
                let repair = self.repair_mut()?;
                if repair.state != RepairState::AwaitingConfirmation
                    || repair.request_id != request_id
                    || !access.cycle_enabled
                    || !access.allowed_dots.contains(&repair.builder)
                    || repair.until <= access.now
                {
                    return Err(WatchError::Forbidden);
                }
                repair.basis = basis;
                repair.state = RepairState::Reserved;
                Ok(())
            }
            WatchEvent::ApproveOnce(approval) => {
                self.require_failure(access)?;
                if approval.target != self.target
                    || approval.check_id != self.check.id
                    || approval.decision != self.check.decision
                    || approval.policy_version != self.policy.version
                    || approval.until <= access.now
                    || approval.until > self.policy.until
                {
                    return Err(WatchError::Forbidden);
                }
                let p = self.problem_mut(approval.problem_id)?;
                if p.repair.is_some() {
                    return Err(WatchError::WrongState);
                }
                p.deferred = false;
                p.approval = Some(approval);
                Ok(())
            }
            WatchEvent::ReserveRepair {
                problem_id,
                request_id,
                builder,
            } => self.reserve_repair(access, problem_id, request_id, builder),
            WatchEvent::Sent {
                request_id,
                receipt,
            } => {
                let r = self.receipt(&request_id, RepairState::Reserved, &receipt)?;
                r.sent_receipt = Some(receipt);
                r.state = RepairState::Sent;
                Ok(())
            }
            WatchEvent::Received {
                request_id,
                receipt,
            } => {
                let r = self.receipt(&request_id, RepairState::Sent, &receipt)?;
                r.received_receipt = Some(receipt);
                r.state = RepairState::Received;
                Ok(())
            }
            WatchEvent::LinkPull {
                request_id,
                pull,
                branch,
                sequence,
            } => self.link_pull(request_id, pull, branch, sequence),
            WatchEvent::ReserveReview {
                request_id,
                reviewer,
                pull,
            } => self.reserve_review(access, request_id, reviewer, pull),
            WatchEvent::Reviewed {
                reservation,
                passed,
                evidence,
            } => self.reviewed(access, reservation, passed, evidence),
            WatchEvent::ReserveMerge(permit) => self.reserve_merge(access, permit),
            WatchEvent::Merged {
                reservation,
                commit,
            } => self.merged(access, reservation, commit),
            WatchEvent::Stop { request_id, reason } => {
                if !text(&reason) || self.repair_mut()?.request_id != request_id {
                    return Err(WatchError::Invalid);
                }
                self.stop_repair(&reason);
                Ok(())
            }
            WatchEvent::Invalidate => Err(WatchError::Invalid),
        }
    }

    pub fn needs_refresh(&self, now: i64) -> bool {
        self.observation
            .as_ref()
            .is_some_and(|old| !fresh(old.at, now))
            || (matches!(
                self.state,
                WatchState::Passed | WatchState::ReproducedFailure
            ) && self
                .last_result()
                .is_some_and(|result| !fresh(result.at, now)))
    }

    fn observe(&mut self, access: &WatchAccess, observation: Observation) -> Result<()> {
        if observation.target != self.target
            || observation.head != access.current_head
            || observation.at > access.now
            || observation.sequence == 0
            || self
                .observation
                .as_ref()
                .is_some_and(|old| observation.sequence <= old.sequence || observation.at < old.at)
        {
            return Err(WatchError::Stale);
        }
        if observation.sources.len() != self.check.sources.len()
            || !self.check.sources.iter().all(|s| {
                observation
                    .sources
                    .iter()
                    .filter(|o| {
                        o.project == s.project
                            && o.kind == s.kind
                            && o.tracking_ref == s.tracking_ref
                    })
                    .count()
                    == 1
            })
        {
            return Err(WatchError::Invalid);
        }
        if !same_sources(&observation.sources, &access.current_sources) {
            return Err(WatchError::Stale);
        }
        let same = self
            .observation
            .as_ref()
            .is_some_and(|old| same_basis(old, &observation));
        let was_stale = self.needs_refresh(access.now);
        let known = observation.head.as_ref().is_some_and(|h| text(h))
            && observation.sources.iter().all(|s| match &s.version {
                SourceVersion::Present(v) => text(v),
                SourceVersion::Missing => true,
                SourceVersion::Unknown => false,
            })
            && fresh(observation.at, access.now);
        let original = self.observation.is_none()
            && observation.head.as_deref() == Some(&self.check.passed_commit)
            && self.original_sources(&observation.sources)
            && fresh(self.check.passed_at, access.now);
        if !same
            && let Ok(r) = self.repair_mut()
            && r.state == RepairState::Reserved
            && r.basis.head != observation.head
        {
            r.state = RepairState::AwaitingConfirmation;
        }
        self.observation = Some(observation);
        if (!same || !known)
            && let Ok(r) = self.repair_mut()
            && matches!(r.state, RepairState::ReviewReserved | RepairState::Reviewed)
        {
            r.review = None;
            r.review_evidence = None;
            r.state = RepairState::PullReady;
        }
        if !known {
            self.pending = None;
            self.state = WatchState::Unknown;
        } else if (!same || was_stale) && !original {
            self.pending = None;
            self.state = WatchState::Pending;
        }
        Ok(())
    }

    fn reserve_recheck(&mut self, access: &WatchAccess, request_id: String) -> Result<()> {
        if !self.policy.recheck || self.state != WatchState::Pending || self.pending.is_some() {
            return Err(WatchError::WrongState);
        }
        let observation = self.current_observation(access)?.clone();
        self.reserve(access, &request_id)?;
        self.pending = Some(RecheckTicket {
            target: self.target.clone(),
            check_id: self.check.id.clone(),
            method_version: self.check.method_version.clone(),
            decision: self.check.decision.clone(),
            policy_version: self.policy.version,
            observation,
            request_id,
        });
        Ok(())
    }

    fn rechecked(&mut self, access: &WatchAccess, result: RecheckResult) -> Result<()> {
        let observed = self.current_observation(access)?;
        if self.pending.as_ref() != Some(&result.ticket)
            || !same_basis(observed, &result.ticket.observation)
            || result.at < result.ticket.observation.at
            || !fresh(result.at, access.now)
            || !text(&result.evidence)
        {
            return Err(WatchError::Stale);
        }
        self.pending = None;
        self.results.push(result.clone());
        self.state = match result.outcome {
            CheckOutcome::Passed => WatchState::Passed,
            CheckOutcome::ReproducedFailure => WatchState::ReproducedFailure,
            CheckOutcome::Unknown => WatchState::Unknown,
        };
        let merged = self
            .problem
            .as_ref()
            .and_then(|p| p.repair.as_ref())
            .filter(|r| r.state == RepairState::Merged)
            .and_then(|r| r.merged_commit.clone());
        if let Some(commit) = merged {
            self.repair_mut()?.recovery_check = Some(result.clone());
            if result.outcome == CheckOutcome::Passed
                && result.ticket.observation.head.as_deref() == Some(&commit)
            {
                self.repair_mut()?.state = RepairState::Restored;
            } else {
                self.stop_repair("merged result not verified by the original check");
            }
        }
        match result.outcome {
            CheckOutcome::Passed => {
                self.stop_repair("condition now passes without verified repair");
                if let Some(mut p) = self.problem.take() {
                    p.resolution = Some(result);
                    self.history.push(p);
                }
            }
            CheckOutcome::ReproducedFailure if self.problem.is_none() => {
                self.problem = Some(Problem {
                    id: result.ticket.observation.sequence,
                    first_failure: result,
                    resolution: None,
                    deferred: false,
                    approval: None,
                    repair: None,
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn current_observation(&self, access: &WatchAccess) -> Result<&Observation> {
        self.observation
            .as_ref()
            .filter(|o| {
                o.head.as_ref().is_some_and(|h| text(h))
                    && o.head == access.current_head
                    && same_sources(&o.sources, &access.current_sources)
                    && o.sources.iter().all(|s| match &s.version {
                        SourceVersion::Present(v) => text(v),
                        SourceVersion::Missing => true,
                        SourceVersion::Unknown => false,
                    })
                    && fresh(o.at, access.now)
            })
            .ok_or(WatchError::Stale)
    }

    fn require_failure(&self, access: &WatchAccess) -> Result<()> {
        let o = self.current_observation(access)?;
        if self.state != WatchState::ReproducedFailure
            || !self
                .last_result()
                .is_some_and(|r| same_basis(&r.ticket.observation, o) && fresh(r.at, access.now))
        {
            return Err(WatchError::WrongState);
        }
        Ok(())
    }

    fn reserve(&mut self, access: &WatchAccess, id: &str) -> Result<()> {
        if !text(id) {
            return Err(WatchError::Invalid);
        }
        if self.used_requests.iter().any(|used| used == id) {
            return Err(WatchError::Duplicate);
        }
        if !self.budget.reserve_send(access.now) {
            return Err(WatchError::Exhausted);
        }
        self.used_requests.push(id.to_owned());
        Ok(())
    }

    fn problem_mut(&mut self, id: u64) -> Result<&mut Problem> {
        self.problem
            .as_mut()
            .filter(|p| p.id == id)
            .ok_or(WatchError::Stale)
    }

    fn repair_mut(&mut self) -> Result<&mut Repair> {
        self.problem
            .as_mut()
            .and_then(|p| p.repair.as_mut())
            .ok_or(WatchError::WrongState)
    }

    fn reserve_repair(
        &mut self,
        access: &WatchAccess,
        problem_id: u64,
        request_id: String,
        builder: String,
    ) -> Result<()> {
        self.require_failure(access)?;
        if !access.cycle_enabled || !text(&builder) || !access.allowed_dots.contains(&builder) {
            return Err(WatchError::Forbidden);
        }
        let basis = self.current_observation(access)?.clone();
        let automatic = self.policy.repair == RepairMode::Automatic;
        let until = self.policy.until;
        let p = self.problem_mut(problem_id)?;
        if p.deferred || p.repair.is_some() {
            return Err(WatchError::WrongState);
        }
        let until = if automatic {
            until
        } else {
            p.approval
                .as_ref()
                .filter(|a| a.until > access.now)
                .ok_or(WatchError::Forbidden)?
                .until
        };
        self.reserve(access, &request_id)?;
        let p = self.problem_mut(problem_id)?;
        p.approval = None;
        p.repair = Some(Repair {
            state: RepairState::Reserved,
            request_id,
            builder,
            reserved_at: Some(access.now),
            basis,
            sent_receipt: None,
            received_receipt: None,
            pull: None,
            pull_sequence: 0,
            review: None,
            review_evidence: None,
            merge: None,
            merged_commit: None,
            recovery_check: None,
            stop_reason: None,
            until,
        });
        Ok(())
    }

    fn receipt(&mut self, id: &str, state: RepairState, receipt: &str) -> Result<&mut Repair> {
        let r = self.repair_mut()?;
        if r.request_id != id || r.state != state || !text(receipt) {
            return Err(WatchError::Stale);
        }
        Ok(r)
    }

    fn link_pull(
        &mut self,
        id: String,
        pull: PullRef,
        branch: BaseBranch,
        sequence: u64,
    ) -> Result<()> {
        if branch != self.target.branch
            || pull.repository_id != self.target.repository_id.0
            || pull.number == 0
            || !text(&pull.head_sha)
        {
            return Err(WatchError::Invalid);
        }
        let r = self.repair_mut()?;
        if r.request_id != id
            || sequence <= r.pull_sequence
            || !matches!(
                r.state,
                RepairState::Received
                    | RepairState::PullReady
                    | RepairState::ReviewReserved
                    | RepairState::Reviewed
            )
            || r.pull.as_ref().is_some_and(|p| p.number != pull.number)
        {
            return Err(WatchError::Stale);
        }
        r.pull_sequence = sequence;
        if r.pull.as_ref() == Some(&pull) {
            return Ok(());
        }
        r.pull = Some(pull);
        r.review = None;
        r.review_evidence = None;
        r.state = RepairState::PullReady;
        Ok(())
    }

    fn reserve_review(
        &mut self,
        access: &WatchAccess,
        request_id: String,
        reviewer: String,
        pull: PullRef,
    ) -> Result<()> {
        self.require_failure(access)?;
        let basis = self.current_observation(access)?.clone();
        let r = self.repair_mut()?;
        if !access.cycle_enabled
            || access.now >= r.until
            || !access.allowed_dots.contains(&r.builder)
            || !text(&reviewer)
            || reviewer == r.builder
            || !access.allowed_dots.contains(&reviewer)
        {
            return Err(WatchError::Forbidden);
        }
        if r.state != RepairState::PullReady || r.pull.as_ref() != Some(&pull) {
            return Err(WatchError::Stale);
        }
        self.reserve(access, &request_id)?;
        let target = self.target.clone();
        let check_id = self.check.id.clone();
        let r = self.repair_mut()?;
        r.review = Some(ReviewReservation {
            target,
            check_id,
            repair_request_id: r.request_id.clone(),
            request_id,
            reviewer,
            pull,
            base_sha: basis.head.ok_or(WatchError::Stale)?,
            observation_sequence: basis.sequence,
        });
        r.state = RepairState::ReviewReserved;
        Ok(())
    }

    fn reviewed(
        &mut self,
        access: &WatchAccess,
        reservation: ReviewReservation,
        passed: bool,
        evidence: String,
    ) -> Result<()> {
        self.require_failure(access)?;
        if access.current_head.as_deref() != Some(&reservation.base_sha)
            || !access.allowed_dots.contains(&reservation.reviewer)
        {
            return Err(WatchError::Stale);
        }
        let r = self.repair_mut()?;
        if access.now >= r.until
            || !access.allowed_dots.contains(&r.builder)
            || r.state != RepairState::ReviewReserved
            || r.review.as_ref() != Some(&reservation)
            || !text(&evidence)
        {
            return Err(WatchError::Stale);
        }
        r.review_evidence = Some(evidence);
        if passed {
            r.state = RepairState::Reviewed;
        } else {
            self.stop_repair("independent review failed");
        }
        Ok(())
    }

    fn reserve_merge(&mut self, access: &WatchAccess, permit: MergePermit) -> Result<()> {
        self.require_failure(access)?;
        if permit.base_branch != self.target.branch.0
            || access.current_head.as_deref() != Some(&permit.base_sha)
            || !text(&permit.verification_sha)
        {
            return Err(WatchError::Stale);
        }
        let r = self.repair_mut()?;
        if !access.cycle_enabled
            || access.now >= r.until
            || !access.allowed_dots.contains(&r.builder)
            || !r.review.as_ref().is_some_and(|v| {
                access.allowed_dots.contains(&v.reviewer) && v.base_sha == permit.base_sha
            })
        {
            return Err(WatchError::Forbidden);
        }
        if r.state != RepairState::Reviewed || r.pull.as_ref() != Some(&permit.pull) {
            return Err(WatchError::Stale);
        }
        let target = self.target.clone();
        let check_id = self.check.id.clone();
        if !self.budget.reserve_send(access.now) {
            return Err(WatchError::Exhausted);
        }
        let r = self.repair_mut()?;
        r.merge = Some(MergeReservation {
            target,
            check_id,
            repair_request_id: r.request_id.clone(),
            pull: permit.pull,
            base_sha: permit.base_sha,
            verification_sha: permit.verification_sha,
        });
        r.state = RepairState::MergeReserved;
        Ok(())
    }

    fn merged(
        &mut self,
        access: &WatchAccess,
        reservation: MergeReservation,
        commit: String,
    ) -> Result<()> {
        let r = self.repair_mut()?;
        if r.state != RepairState::MergeReserved
            || r.merge.as_ref() != Some(&reservation)
            || !text(&commit)
            || commit == reservation.base_sha
            || access.current_head.as_deref() != Some(&commit)
        {
            return Err(WatchError::Stale);
        }
        r.merged_commit = Some(commit);
        r.state = RepairState::Merged;
        self.pending = None;
        self.state = WatchState::Pending;
        Ok(())
    }

    fn stop_repair(&mut self, reason: &str) {
        if let Ok(r) = self.repair_mut()
            && !matches!(r.state, RepairState::Stopped | RepairState::Restored)
        {
            r.state = RepairState::Stopped;
            r.stop_reason = Some(reason.to_owned());
        }
    }
}

fn text(value: &str) -> bool {
    !value.trim().is_empty()
}

fn fresh(at: i64, now: i64) -> bool {
    now.checked_sub(at)
        .is_some_and(|age| (0..MAX_AGE_MS).contains(&age))
}

fn same_sources(left: &[ObservedSource], right: &[ObservedSource]) -> bool {
    left.len() == right.len()
        && left.iter().all(|s| right.contains(s))
        && right.iter().all(|s| left.contains(s))
}

fn same_basis(left: &Observation, right: &Observation) -> bool {
    left.target == right.target
        && left.head == right.head
        && same_sources(&left.sources, &right.sources)
}

#[cfg(test)]
mod tests;
