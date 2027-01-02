//! One linked PR, one isolated review, then a fresh B2 decision. No polling,
//! dot sends or automatic recovery of a merge with an unknown outcome.
pub mod facts;
mod repair_merge;
mod risk_patch;
mod risk_paths;
pub use risk_patch::PatchMatch;

use super::{SpecialistInput, SpecialistRequest, SpecialistService};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, EngineSettingsPort, WatchMergeRefusalReason, WorkChange,
};
use crate::application::port::outbound::github_pull_request_port::{
    GithubMergeMethod, GithubPullRequestMergeOutcome as Outcome, GithubPullRequestMergeRequest,
    GithubPullRequestObservation as Observation, GithubPullRequestPort,
};
use crate::domain::akra_work::attempt::{
    Attempt, AttemptState, PullRef, Receipt, ReceiptResult, ReceiptTarget, RepairIntegrationProof,
    Role,
};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::next::{Next, Progress, next};
use crate::domain::akra_work::pull_facts::{PullAssignment, PullAssignments, PullContext};
use crate::domain::akra_work::pull_merge::{
    MergeTargetKind, PullMergeDecision as Decision, PullMergeRejection, PullReview,
    decide_pull_merge,
};
use crate::domain::akra_work::{Work, WorkStage};
use crate::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};
use anyhow::{Context, Result, ensure};
use facts::{is_complete, merge_facts_with_match, pull_facts};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Default)]
pub struct ReviewPolicy {
    /// Trusted host configuration, never supplied by a builder or a PR.
    pub enabled: bool,
    pub development_branch: Option<String>,
    pub integration_branch: Option<String>,
}

impl ReviewPolicy {
    fn kind(&self, base: &str) -> MergeTargetKind {
        if matches!(base, "main" | "master" | "prerelease") {
            return MergeTargetKind::Other;
        }
        if self.development_branch.as_deref() == Some(base) {
            MergeTargetKind::Development
        } else if self.integration_branch.as_deref() == Some(base) {
            MergeTargetKind::Integration
        } else {
            MergeTargetKind::Other
        }
    }
}

pub struct ReviewService<'a> {
    pub specialist: SpecialistService<'a>,
    pub github: &'a dyn GithubPullRequestPort,
    pub settings: &'a dyn EngineSettingsPort,
    pub policy: &'a ReviewPolicy,
}

pub struct ReviewRequest<'a> {
    pub work_id: &'a str,
    pub builder_id: &'a str,
    pub target: &'a GithubPullRequestTarget,
    pub pull_fixes: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReviewOutcome {
    Next(Next),
    Blocked(Decision),
    CheckPatch(PatchMatch),
    Merge(Outcome),
    VerifiedRepairMerge {
        merge_sha: GithubCommitSha,
        proof: RepairIntegrationProof,
    },
}

impl ReviewOutcome {
    fn blocked(decision: Decision, patch: Option<PatchMatch>) -> Self {
        match (decision, patch) {
            (Decision::NeedsPerson(_), Some(found)) => Self::CheckPatch(found),
            (decision, _) => Self::Blocked(decision),
        }
    }
}

struct ReviewExecution<'a> {
    cancel: &'a AtomicBool,
    now: &'a dyn Fn() -> i64,
    /// The host's repository and account check.
    authority: &'a dyn Fn() -> bool,
}

struct Current {
    work: Work,
    builder: Attempt,
    attempts: Vec<Attempt>,
}

impl Current {
    fn review_key(&self, input: &SpecialistInput<'_>, read: &Observation) -> Result<String> {
        // A restart can reuse a receipt only for the identical review input.
        let prompt = super::prompt::prepare(&self.work, &self.builder, input, &[])?;
        let key = serde_json::to_vec(&(
            prompt.instructions,
            prompt.data,
            super::answer::schema(input),
            self.builder.revision,
            &read.pull_request.base_branch,
        ))?;
        Ok(format!("{:x}", Sha256::digest(key)))
    }

    fn decision(
        &self,
        read: &Observation,
        kind: MergeTargetKind,
        review: Option<PullReview>,
    ) -> (Decision, Option<PatchMatch>) {
        let assignments: Vec<_> = self
            .attempts
            .iter()
            .filter_map(|a| {
                a.linked.as_ref().map(|l| PullAssignment {
                    attempt_id: a.id.clone(),
                    pull: l.pull.clone(),
                })
            })
            .collect();
        let (facts, patch) = merge_facts_with_match(read, review, kind);
        let decision = decide_pull_merge(
            &PullContext {
                work: &self.work,
                attempt: &self.builder,
                pull: &pull_facts(read),
                assignments: PullAssignments::Complete(&assignments),
            },
            &facts,
        );
        (decision, patch)
    }
}

impl ReviewService<'_> {
    fn current(&self, request: &ReviewRequest<'_>) -> Result<Current> {
        let ledger = self.specialist.ledger;
        let work = ledger.work(request.work_id)?.context("akra_work_missing")?;
        let attempts = ledger.attempts(None)?;
        let builder = attempts
            .iter()
            .find(|a| a.id == request.builder_id)
            .context("akra_builder_missing")?
            .clone();
        Ok(Current {
            work,
            builder,
            attempts,
        })
    }

    fn allowed(
        &self,
        work: &Work,
        now: i64,
        cancel: &AtomicBool,
        authority: &impl Fn() -> bool,
    ) -> bool {
        self.policy.enabled
            && !cancel.load(Ordering::Relaxed)
            && work.stage == WorkStage::Doing
            && work.budget.can_send(now)
            && authority()
            && self.settings.load().allows(Engine::Codex, None)
    }

    /// The resident host rechecks its workspace/repository authority before each external action.
    pub fn run_guarded(
        &self,
        request: ReviewRequest<'_>,
        cancel: &AtomicBool,
        timeout: Duration,
        now: impl Fn() -> i64,
        authority: impl Fn() -> bool,
    ) -> Result<ReviewOutcome> {
        self.run_inner(
            request,
            timeout,
            ReviewExecution {
                cancel,
                now: &now,
                authority: &authority,
            },
        )
    }

    pub(super) fn blocked_repair(&self, work: &Work, builder: &Attempt) -> Option<Outcome> {
        repair_merge::recorded_refusal(self.specialist.ledger, work, builder)
    }

    fn run_inner(
        &self,
        request: ReviewRequest<'_>,
        timeout: Duration,
        execution: ReviewExecution<'_>,
    ) -> Result<ReviewOutcome> {
        let now = execution.now;
        let cancel = execution.cancel;
        let authority = execution.authority;
        let mut current = self.current(&request)?;
        if !self.allowed(&current.work, now(), cancel, &authority) {
            return Ok(ReviewOutcome::Next(Next::AskPerson));
        }
        if let Some(refusal) = self.blocked_repair(&current.work, &current.builder) {
            return Ok(ReviewOutcome::Merge(refusal));
        }
        let read = self.github.read(request.target)?;
        let kind = self.policy.kind(&read.pull_request.base_branch);
        let (preflight, patch) = current.decision(&read, kind, None);
        // B2 checks ownership, provenance, draft and target before review.
        if preflight != Decision::Rejected(PullMergeRejection::ReviewUnknown) {
            return Ok(ReviewOutcome::blocked(preflight, patch));
        }
        let pull = pull_facts(&read).pull;
        ensure!(request.target.number == pull.number, "akra_pull_changed");
        // Done was a durable observation, not perpetual proof. Revalidate all
        // material facts before reserving a new model read (never use this
        // simulated pass as merge authorization).
        let (ready, patch) = current.decision(
            &read,
            kind,
            Some(PullReview {
                pull: pull.clone(),
                passed: Some(true),
            }),
        );
        if !matches!(ready, Decision::Allowed(_)) {
            return Ok(ReviewOutcome::blocked(ready, patch));
        }
        let files = read.changed_files.as_ref().map_err(Clone::clone)?;
        if !is_complete(files)
            || !super::host::guard::within_scope(&current.work, self.specialist.dots, &read)
        {
            return Ok(ReviewOutcome::Next(Next::AskPerson));
        }
        // Delimit file names as data even when a path contains newlines.
        let diff = serde_json::to_string(
            &files
                .iter()
                .map(|f| (&f.path, &f.previous_path, &f.patch))
                .collect::<Vec<_>>(),
        )?;
        let input = SpecialistInput::ReviewPull {
            pull: &pull,
            body: read.body.as_deref().unwrap_or_default(),
            diff: &diff,
        };
        let binding = current.review_key(&input, &read)?;
        // 검토한 뒤에 풀면 넣는 글이 다르다. 무엇을 빼고 검토했는지 남긴다.
        let without = super::cycle::unclean(&current.work)?.without();
        let first = format!("{}/review/{binding}{without}", request.builder_id);
        let retried = current
            .attempts
            .iter()
            .any(|a| a.id == first && a.state == AttemptState::Failed);
        let mut id = if retried {
            format!("{first}/retry")
        } else {
            first
        };
        if current.attempts.iter().any(|a| {
            a.work_id == current.work.id
                && a.chunk_id == current.builder.chunk_id
                && a.role == Role::Review
                && a.state == AttemptState::Looking
        }) {
            return Ok(ReviewOutcome::Next(Next::Wait));
        }
        // A Dot can request changes, but cannot authorize its own integration.
        // A separate reservation keeps the same head binding and a fresh Codex slot.
        if current.attempts.iter().any(|a| {
            a.id == id
                && a.engine == Engine::Dot
                && a.role == Role::Review
                && a.state == AttemptState::Passed
        }) && self
            .specialist
            .ledger
            .receipts(request.work_id)?
            .iter()
            .any(|r| r.attempt_id == id && r.result == ReceiptResult::Pass)
        {
            id.push_str("/independent");
        }
        let retried = retried || id.ends_with("/independent");
        let previous = current.attempts.iter().find(|a| a.id == id);
        let prepaid = previous.is_some_and(|a| a.state == AttemptState::Deferred);
        let receipt = if let Some(existing) = previous.filter(|_| !prepaid) {
            // No call may be repeated under its original ID. If the host
            // died after reservation, retire the abandoned read after its
            // deadline. A late writer can no longer commit over this CAS.
            if existing.role == Role::Review
                && existing.chunk_id == current.builder.chunk_id
                && matches!(existing.state, AttemptState::Sending | AttemptState::Thrown)
                && now().saturating_sub(existing.started_at)
                    > i64::try_from(timeout.as_millis()).unwrap_or(i64::MAX)
            {
                let mut expired = existing.clone();
                expired.state = AttemptState::Failed;
                self.specialist.ledger.save(
                    &mut current.work,
                    WorkChange {
                        attempts: &[expired],
                        ..Default::default()
                    },
                )?;
                return Ok(ReviewOutcome::Next(if retried {
                    Next::AskPerson
                } else {
                    Next::RetryFresh(Role::Review)
                }));
            }
            if existing.state == AttemptState::Failed {
                return Ok(ReviewOutcome::Next(Next::AskPerson));
            }
            if existing.state != AttemptState::Passed
                || existing.role != Role::Review
                || existing.chunk_id != current.builder.chunk_id
            {
                return Ok(ReviewOutcome::Next(Next::Wait));
            }
            self.specialist
                .ledger
                .receipts(request.work_id)?
                .into_iter()
                .find(|r| r.attempt_id == id)
                .context("akra_receipt_missing")?
        } else {
            let at = now();
            if !self.allowed(&current.work, at, cancel, &authority)
                || (!prepaid && !current.work.budget.reserve_send(at))
            {
                return Ok(ReviewOutcome::Next(Next::AskPerson));
            }
            if !self.reserve(&mut current, &id, at, cancel, &authority)? {
                return Ok(ReviewOutcome::Next(Next::AskPerson));
            }
            match self.specialist.run(
                SpecialistRequest {
                    settings: self.settings,
                    work_id: request.work_id,
                    attempt_id: &id,
                    input,
                    models: &[],
                },
                cancel,
                timeout,
            ) {
                Ok(receipt) => {
                    super::cycle::admission::released(self.specialist.ledger)?;
                    receipt
                }
                Err(error) => {
                    if error.is::<super::DispatchDeferred>() {
                        return Err(error);
                    }
                    return self.failed_review(
                        &request,
                        &id,
                        ReceiptTarget::Pull { pull },
                        retried,
                        now(),
                        error,
                    );
                }
            }
        };
        if !authority() {
            return Ok(ReviewOutcome::Next(Next::AskPerson));
        }
        let fresh = self.github.read(request.target)?;
        let current = self.current(&request)?;
        let input = SpecialistInput::ReviewPull {
            pull: &pull,
            body: read.body.as_deref().unwrap_or_default(),
            diff: &diff,
        };
        // A moving base refreshes merge facts, not the head-bound review. The
        // fresh B2 decision checks test-merge parents; the adapter checks the
        // same base tip again immediately before dispatch.
        if read.body != fresh.body
            || read.changed_files != fresh.changed_files
            || !super::host::guard::within_scope(&current.work, self.specialist.dots, &fresh)
            || current.review_key(&input, &read).ok().as_ref() != Some(&binding)
        {
            return Ok(ReviewOutcome::Next(Next::AskPerson));
        }
        self.after_review(&request, current, &fresh, &receipt, &execution)
    }

    fn reserve(
        &self,
        current: &mut Current,
        id: &str,
        at: i64,
        cancel: &AtomicBool,
        authority: &impl Fn() -> bool,
    ) -> Result<bool> {
        let mut attempt = Attempt {
            id: id.to_owned(),
            work_id: current.work.id.clone(),
            chunk_id: current.builder.chunk_id.clone(),
            role: Role::Review,
            engine: Engine::Codex,
            model: None,
            revision: current.builder.revision,
            started_at: at,
            state: AttemptState::Sending,
            throw: None,
            candidates: vec![],
            granted_projects: None,
            linked: None,
            observation: None,
            findings: vec![],
        };
        super::cycle::admission::save(
            self.specialist.ledger,
            &mut current.work,
            WorkChange {
                attempts: std::slice::from_ref(&attempt),
                ..Default::default()
            },
        )?;
        if !authority()
            || !self.settings.load().allows(Engine::Codex, None)
            || cancel.load(Ordering::Relaxed)
        {
            attempt.state = AttemptState::Failed;
            self.specialist.ledger.save(
                &mut current.work,
                WorkChange {
                    attempts: &[attempt],
                    ..Default::default()
                },
            )?;
            return Ok(false);
        }
        Ok(true)
    }

    fn failed_review(
        &self,
        request: &ReviewRequest<'_>,
        id: &str,
        target: ReceiptTarget,
        retried: bool,
        now: i64,
        error: anyhow::Error,
    ) -> Result<ReviewOutcome> {
        // Only the owner of this failed call may retire it. A
        // concurrent observer of Thrown must keep waiting.
        let mut latest = self.current(request)?;
        let Some(failed) = latest.attempts.iter_mut().find(|a| {
            a.id == id && matches!(a.state, AttemptState::Sending | AttemptState::Thrown)
        }) else {
            return Err(error);
        };
        if self
            .specialist
            .ledger
            .receipts(request.work_id)?
            .iter()
            .any(|r| r.attempt_id == id)
        {
            return Err(error);
        }

        let action = next(
            &latest.work,
            failed,
            None,
            &Progress {
                now,
                target: Some(&target),
                retried,
                ..Default::default()
            },
        );
        failed.state = AttemptState::Failed;
        self.specialist.ledger.save(
            &mut latest.work,
            WorkChange {
                attempts: std::slice::from_ref(failed),
                ..Default::default()
            },
        )?;
        Ok(ReviewOutcome::Next(action))
    }

    /// Only the live owner of a *definitely unmerged* intent may release it.
    /// Read the latest Work so unrelated edits are not lost; the CAS
    /// also protects each read of the attempt and receipt below.
    fn release_refused_merge(
        &self,
        reserved: &Current,
        review: &Attempt,
        receipt: &Receipt,
    ) -> Result<bool> {
        let ledger = self.specialist.ledger;
        let before = &reserved.work;
        let Some(chunk) = before
            .chunks
            .iter()
            .find(|chunk| Some(&chunk.id) == reserved.builder.chunk_id.as_ref())
        else {
            return Ok(false);
        };
        for _ in 0..3 {
            let Some(mut latest) = ledger.work(&before.id)? else {
                return Ok(false);
            };
            if latest.version < before.version
                || latest.stage != WorkStage::Doing
                || latest.project != before.project
                || latest.project_id != before.project_id
                || latest.repository != before.repository
                || latest.goal != before.goal
                || latest.check != before.check
                || latest.revision != before.revision
                || latest.decisions != before.decisions
                || !latest.chunks.iter().any(|current| {
                    current.id == chunk.id
                        && current.revision == chunk.revision
                        && current.state == chunk.state
                        && current.attempt_id == chunk.attempt_id
                        && current.pull == chunk.pull
                })
            {
                return Ok(false);
            }
            let attempts = ledger.attempts(Some(&before.id))?;
            if !attempts.iter().any(|attempt| attempt == review)
                || !attempts.iter().any(|builder| {
                    builder.id == reserved.builder.id
                        && builder.work_id == reserved.builder.work_id
                        && builder.chunk_id == reserved.builder.chunk_id
                        && builder.role == reserved.builder.role
                        && builder.engine == reserved.builder.engine
                        && builder.revision == reserved.builder.revision
                        && builder.started_at == reserved.builder.started_at
                        && builder.state == reserved.builder.state
                        && builder.throw == reserved.builder.throw
                        && builder.linked == reserved.builder.linked
                })
                || ledger
                    .receipts(&before.id)?
                    .iter()
                    .rev()
                    .find(|found| found.attempt_id == review.id)
                    != Some(receipt)
            {
                return Ok(false);
            }
            let mut released = review.clone();
            released.state = AttemptState::Passed;
            match ledger.save(
                &mut latest,
                WorkChange {
                    attempts: &[released],
                    ..Default::default()
                },
            ) {
                Ok(()) => return Ok(true),
                Err(AkraWorkStoreError::Stale) => continue,
                Err(AkraWorkStoreError::AttemptClosed) => return Ok(false),
                Err(error) => return Err(error.into()),
            }
        }
        Err(AkraWorkStoreError::Stale.into())
    }

    fn after_review(
        &self,
        request: &ReviewRequest<'_>,
        mut current: Current,
        fresh: &Observation,
        receipt: &Receipt,
        execution: &ReviewExecution<'_>,
    ) -> Result<ReviewOutcome> {
        let now = execution.now;
        let cancel = execution.cancel;
        let authority = execution.authority;
        let Some(mut review) = current
            .attempts
            .iter()
            .find(|a| {
                a.id == receipt.attempt_id
                    && a.state == AttemptState::Passed
                    && a.role == Role::Review
            })
            .cloned()
        else {
            return Ok(ReviewOutcome::Next(Next::Ignore));
        };
        let target = ReceiptTarget::Pull {
            pull: pull_facts(fresh).pull,
        };
        let action = next(
            &current.work,
            &review,
            Some(receipt),
            &Progress {
                target: Some(&target),
                pull_fixes: request.pull_fixes,
                now: now(),
                ..Default::default()
            },
        );
        let Next::CheckMerge(pull) = action else {
            return Ok(ReviewOutcome::Next(action));
        };
        if review.engine == Engine::Dot {
            return Ok(ReviewOutcome::Next(Next::RetryFresh(Role::Review)));
        }
        let (decision, patch) = current.decision(
            fresh,
            self.policy.kind(&fresh.pull_request.base_branch),
            Some(PullReview {
                pull,
                passed: Some(receipt.result == ReceiptResult::Pass),
            }),
        );
        let Decision::Allowed(permit) = decision else {
            return Ok(ReviewOutcome::blocked(decision, patch));
        };
        if !self.allowed(&current.work, now(), cancel, &authority) {
            return Ok(ReviewOutcome::Next(Next::AskPerson));
        }
        let route = repair_merge::route(
            self.specialist.ledger,
            &current.work,
            &current.builder,
            &permit,
        );
        if route == repair_merge::Route::Denied {
            return Ok(ReviewOutcome::Next(Next::AskPerson));
        }
        // Claim the single merge dispatch with CAS. After a crash or lost
        // acknowledgement only observation can settle this intent.
        review.state = AttemptState::Looking;
        self.specialist.ledger.save(
            &mut current.work,
            WorkChange {
                attempts: std::slice::from_ref(&review),
                ..Default::default()
            },
        )?;
        // A person can stop the work while the merge reservation is being
        // recorded. Do not use the pre-stop copy as dispatch authority.
        let allowed = self.allowed(&current.work, now(), cancel, &authority);
        match self.specialist.ledger.work(request.work_id) {
            Ok(Some(latest)) if latest.stage != WorkStage::Stopped => {}
            Ok(_) => return Ok(ReviewOutcome::Next(Next::Ignore)),
            Err(error) => {
                // No GitHub merge call has been attempted. Do not leave a
                // definitely unsent intent looking like a lost merge reply.
                tracing::warn!(%error, "merge reservation preflight read failed before dispatch");
                self.release_refused_merge(&current, &review, receipt)?;
                return Ok(ReviewOutcome::Next(Next::Ignore));
            }
        }
        let still_current = || {
            // The GitHub adapter may spend time checking remote facts after
            // the reservation. Recheck live authority at its final send boundary.
            if repair_merge::route(
                self.specialist.ledger,
                &current.work,
                &current.builder,
                &permit,
            ) != route
                || !super::host::guard::within_scope(&current.work, self.specialist.dots, fresh)
                || !self.allowed(&current.work, now(), cancel, &authority)
            {
                return false;
            }
            // The authority and scope checks may themselves take time or
            // update the ledger. Read the work and deadline after them.
            let active = self
                .specialist
                .ledger
                .work(request.work_id)
                .is_ok_and(|work| {
                    work.is_some_and(|w| {
                        w.version == current.work.version
                            && w.stage == WorkStage::Doing
                            && w.budget.can_send(now())
                    })
                });
            active && !cancel.load(Ordering::Acquire)
        };
        let repair_merge = (route == repair_merge::Route::ExactRepair).then(|| {
            (
                permit.pull.clone(),
                permit.base_sha.clone(),
                review.id.clone(),
            )
        });
        let mut result = if allowed && !cancel.load(Ordering::Acquire) {
            Some(repair_merge::dispatch(
                self.github,
                route,
                &GithubPullRequestMergeRequest {
                    target: request.target.clone(),
                    expected_head_sha: GithubCommitSha::new(&permit.pull.head_sha),
                    expected_base_branch: permit.base_branch.clone(),
                    expected_base: Some((
                        permit.pull.repository_id.clone(),
                        GithubCommitSha::new(&permit.base_sha),
                    )),
                    method: GithubMergeMethod::Rebase,
                },
                &still_current,
            ))
        } else {
            None
        };
        if route == repair_merge::Route::ExactRepair
            && let Some(outcome) = &result
            && !matches!(
                outcome,
                Ok(Outcome::Unknown
                    | Outcome::Merged { .. }
                    | Outcome::Reconciled { .. }
                    | Outcome::AlreadyMerged { .. })
            )
        {
            let reason = if matches!(outcome, Ok(Outcome::AtomicBaseUnsupported)) {
                WatchMergeRefusalReason::Unsupported
            } else {
                WatchMergeRefusalReason::Blocked
            };
            if !repair_merge::persist_refusal(
                self.specialist.ledger,
                &current.work,
                &current.builder,
                &review,
                &permit,
                reason,
            )? {
                return Ok(ReviewOutcome::Next(Next::Wait));
            }
            // This precise repair must now be handled by a person. Keep the
            // independent PASS receipt; do not reserve review/merge again.
            result = Some(Ok(if reason == WatchMergeRefusalReason::Unsupported {
                Outcome::AtomicBaseUnsupported
            } else {
                Outcome::BlockedByRules
            }));
        }
        // The port distinguishes a definite non-merge (including Err) from
        // a lost response. Only the former permits a fresh B2 check.
        if !matches!(
            result,
            Some(Ok(Outcome::Unknown
                | Outcome::Merged { .. }
                | Outcome::Reconciled { .. }
                | Outcome::AlreadyMerged { .. }))
        ) && (!self.release_refused_merge(&current, &review, receipt)?
            || cancel.load(Ordering::Acquire))
        {
            return Ok(ReviewOutcome::Next(Next::Ignore));
        }
        match result {
            Some(outcome) => Ok(confirmed_merge_outcome(outcome?, repair_merge, now())),
            None => Ok(ReviewOutcome::Next(Next::AskPerson)),
        }
    }
}

/// Only a direct acknowledgement from the atomic repair operation binds
/// both the exact permitted repair head and base to this merge request.
/// Reconciliation remains a normal merged Work outcome.
fn confirmed_merge_outcome(
    outcome: Outcome,
    repair: Option<(PullRef, String, String)>,
    confirmed_at: i64,
) -> ReviewOutcome {
    match (outcome, repair) {
        (Outcome::Merged { merge_sha }, Some((pull, base_sha, review_attempt_id))) => {
            ReviewOutcome::VerifiedRepairMerge {
                merge_sha,
                proof: RepairIntegrationProof {
                    atomic_base: true,
                    pull,
                    base_sha,
                    review_attempt_id,
                    confirmed_at,
                },
            }
        }
        (outcome, _) => ReviewOutcome::Merge(outcome),
    }
}

#[cfg(test)]
mod repair_merge_proof_tests {
    use super::*;

    #[test]
    fn only_direct_repair_acknowledgement_carries_attribution() {
        let pull = PullRef {
            repository_id: "R_1".into(),
            number: 8,
            head_sha: "a".repeat(40),
        };
        let base = "b".repeat(40);
        let reviewed = "review-1".to_string();
        let merge_sha = GithubCommitSha::new("c".repeat(40));
        let repair = || Some((pull.clone(), base.clone(), reviewed.clone()));
        assert_eq!(
            confirmed_merge_outcome(
                Outcome::Merged {
                    merge_sha: merge_sha.clone()
                },
                repair(),
                9
            ),
            ReviewOutcome::VerifiedRepairMerge {
                merge_sha: merge_sha.clone(),
                proof: RepairIntegrationProof {
                    atomic_base: true,
                    pull: pull.clone(),
                    base_sha: base.clone(),
                    review_attempt_id: reviewed.clone(),
                    confirmed_at: 9
                }
            }
        );
        let direct = Outcome::Merged {
            merge_sha: merge_sha.clone(),
        };
        assert_eq!(
            confirmed_merge_outcome(direct.clone(), None, 9),
            ReviewOutcome::Merge(direct)
        );
        for outcome in [
            Outcome::Reconciled {
                merge_sha: merge_sha.clone(),
            },
            Outcome::AlreadyMerged {
                head_sha: GithubCommitSha::new("d".repeat(40)),
                merge_sha: merge_sha.clone(),
            },
            Outcome::Unknown,
        ] {
            assert_eq!(
                confirmed_merge_outcome(outcome.clone(), repair(), 9),
                ReviewOutcome::Merge(outcome)
            );
        }
    }
}
