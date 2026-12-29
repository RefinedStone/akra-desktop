//! C4's receipt-to-review seam. Only a current, persisted, CI-passed build
//! can enter. Production does not install this connection until C3 is decided.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result};

use super::AkraWorkHost;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::service::akra_work::{
    SpecialistService,
    look::current,
    review::{ReviewOutcome, ReviewPolicy, ReviewRequest, ReviewService},
};
use crate::domain::akra_work::attempt::{
    Attempt, AttemptState, PullRef, Receipt, ReceiptResult, ReceiptTarget,
};
use crate::domain::akra_work::next::{Next, Progress, next};
use crate::domain::akra_work::{Work, WorkStage};
use crate::domain::github_review::GithubPullRequestTarget;

const REVIEW_TIMEOUT: Duration = Duration::from_secs(300);

/// Trusted composition only, never a client request or a message from a dot.
/// The ledger and GitHub reader remain the host's existing ones.
pub struct ReviewConnection {
    pub bot: Arc<dyn AkraWorkBotPort>,
    pub settings: Arc<dyn EngineSettingsPort>,
    pub policy: ReviewPolicy,
}

struct ObservedBuild {
    work: Work,
    builder: Attempt,
    receipt: Receipt,
    pull: PullRef,
}

impl AkraWorkHost {
    pub(super) fn review_observed(&self, work_id: &str, attempt_id: &str) {
        match self.review_current(work_id, attempt_id) {
            Ok(Some(outcome)) => {
                tracing::debug!(%work_id, %attempt_id, ?outcome, "akra review decision");
                self.changes.send_replace(());
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%work_id, %attempt_id, %error, "akra review did not finish")
            }
        }
    }

    /// Startup catches the persist-Done / start-review gap once. Neither a
    /// timer loop nor a new dot send is introduced, and the review ledger CAS
    /// owns deduplication and uncertain merge dispatches.
    pub(super) fn recover_reviews(&self) {
        if !self.review.as_ref().is_some_and(|r| r.policy.enabled) {
            return;
        }
        self.reading
            .store(true, std::sync::atomic::Ordering::Release);
        let result = self.recover_current_reviews();
        self.reading
            .store(false, std::sync::atomic::Ordering::Release);
        if let Err(error) = result {
            tracing::warn!(%error, "akra review recovery did not finish");
        }
    }

    fn recover_current_reviews(&self) -> Result<()> {
        let works = self.store.works()?;
        for attempt in self.store.attempts(None)? {
            if attempt.state == AttemptState::Passed
                && works.iter().any(|work| current(work, &attempt))
            {
                self.review_observed(&attempt.work_id, &attempt.id);
            }
        }
        Ok(())
    }

    fn review_current(&self, work_id: &str, attempt_id: &str) -> Result<Option<ReviewOutcome>> {
        let Some(connection) = self.review.as_ref().filter(|r| r.policy.enabled) else {
            return Ok(None);
        };
        let Some(ObservedBuild {
            work,
            builder,
            receipt,
            pull,
        }) = self.review_input(work_id, attempt_id)?
        else {
            return Ok(None);
        };
        let target_receipt = ReceiptTarget::Pull { pull: pull.clone() };
        if next(
            &work,
            &builder,
            Some(&receipt),
            &Progress {
                now: (self.now)(),
                target: Some(&target_receipt),
                ..Default::default()
            },
        ) != Next::Review(target_receipt)
        {
            return Ok(Some(ReviewOutcome::Next(Next::AskPerson)));
        }
        let allowed = || self.review_authority(&work, &builder, &pull);
        if !allowed() {
            return Ok(Some(ReviewOutcome::Next(Next::AskPerson)));
        }
        let github = self.look.pull_port(&work)?;
        let target = GithubPullRequestTarget::new(&work.project, pull.number);
        let service = ReviewService {
            specialist: SpecialistService {
                ledger: self.store.as_ref(),
                bot: connection.bot.as_ref(),
            },
            github: github.as_ref(),
            settings: connection.settings.as_ref(),
            policy: &connection.policy,
        };
        // No fix, handoff, next chunk, or final integrated review is dispatched here.
        Ok(Some(service.run_guarded(
            ReviewRequest {
                work_id,
                builder_id: attempt_id,
                target: &target,
                pull_fixes: 0,
            },
            &AtomicBool::new(false),
            REVIEW_TIMEOUT,
            || (self.now)(),
            allowed,
        )?))
    }

    fn review_input(&self, work_id: &str, attempt_id: &str) -> Result<Option<ObservedBuild>> {
        let Some(work) = self.store.work(work_id)? else {
            return Ok(None);
        };
        let Some(builder) =
            self.store.attempts(Some(work_id))?.into_iter().find(|a| {
                a.id == attempt_id && current(&work, a) && a.state == AttemptState::Passed
            })
        else {
            return Ok(None);
        };
        let Some(receipt) = self
            .store
            .receipts(work_id)?
            .into_iter()
            .rev()
            .find(|r| r.attempt_id == attempt_id)
        else {
            return Ok(None);
        };
        let Some(ReceiptTarget::Pull { pull }) = receipt.target.as_ref() else {
            return Ok(None);
        };
        if receipt.result != ReceiptResult::Done
            || receipt.revision != builder.revision
            || builder.linked.as_ref().map(|link| &link.pull) != Some(pull)
        {
            return Ok(None);
        }
        let pull = pull.clone();
        Ok(Some(ObservedBuild {
            work,
            builder,
            receipt,
            pull,
        }))
    }

    /// Every external review/merge action uses a current ledger binding and a
    /// fresh canonical workspace -> GitHub node ID / trusted branch resolution.
    /// No PR text, stored path, or client can grant authority by itself.
    fn review_authority(&self, original: &Work, builder: &Attempt, pull: &PullRef) -> bool {
        let check = || -> Result<bool> {
            let Some(ObservedBuild {
                work,
                builder: current,
                pull: observed_pull,
                ..
            }) = self.review_input(&original.id, &builder.id)?
            else {
                return Ok(false);
            };
            let Some(repo) = work.repository.as_ref() else {
                return Ok(false);
            };
            let Some(thrown) = current.throw.as_ref() else {
                return Ok(false);
            };
            if work.stage != WorkStage::Doing
                || work.project != original.project
                || work.repository != original.repository
                || current.revision != builder.revision
                || &observed_pull != pull
                || repo.id != pull.repository_id
                || self.look.account().as_deref() != Some(thrown.account.as_str())
            {
                return Ok(false);
            }
            let connection = self.review.as_ref().context("akra_review_disabled")?;
            if connection.policy.development_branch.as_deref() != Some(repo.base_branch.as_str())
                && connection.policy.integration_branch.as_deref()
                    != Some(repo.base_branch.as_str())
            {
                return Ok(false);
            }
            let (project, resolved) = (self.repository)(&repo.workspace)?;
            // The resolution may block on GitHub; recheck the active binding
            // after it returns, instead of granting authority to an older work.
            Ok(project == work.project
                && resolved == *repo
                && self.look.account().as_deref() == Some(thrown.account.as_str())
                && self
                    .review_input(&original.id, &builder.id)?
                    .is_some_and(|latest| {
                        latest.work.stage == WorkStage::Doing
                            && latest.work.repository == work.repository
                            && latest.work.project == work.project
                            && latest.builder.revision == current.revision
                            && latest.pull == observed_pull
                    }))
        };
        check().unwrap_or(false)
    }
}
