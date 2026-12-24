//! Watcher-only review input. Pollers may release expired reservations, never replay a POST.

use super::*;
use crate::application::port::outbound::pr_review_port::{ReviewOutput, ReviewProgress};
use crate::domain::github_review::GithubPullRequestTarget;
use crate::domain::pr_review::ReviewRecord;
use sha2::{Digest, Sha256};

impl DelegationCoordinator {
    /// Only a matching PR journal entry can revoke this watcher's earlier revision.
    pub(crate) fn cancel_superseded_reviews(
        store: &DelegationStore,
        target: &GithubPullRequestTarget,
        record: impl Fn(&str) -> Result<Option<ReviewRecord>>,
    ) -> Result<()> {
        let prefix = format!(
            "{}:{}:",
            target.repository.to_ascii_lowercase(),
            target.number
        );
        for job in store.active()? {
            if job.route.requires_defensive_isolation
                && job.view.caller == "pr_review"
                && let Some(old_head) = job.instruction.strip_prefix(&prefix)
                && matches!(record(old_head)?, Some(ReviewRecord::Cancelled))
            {
                store.cancel(&job.view.id)?;
            }
        }
        Ok(())
    }

    pub(crate) async fn drive_review(
        &self,
        store: &DelegationStore,
        route: Route,
        target: &GithubPullRequestTarget,
        head: &str,
        call: &dyn PrReviewModelCall,
    ) -> Result<ReviewProgress> {
        // Source data and credentials live only in this watcher call. Store a stable
        // revision identity to recover the same job after a poller or kernel restart.
        let revision = format!(
            "{}:{}:{}",
            target.repository.to_ascii_lowercase(),
            target.number,
            head
        );
        let key = format!("pr_review:{:x}", Sha256::digest(revision.as_bytes()));

        self.expire_pr_reviews(store).await?;
        let job = store.submit_with_route(&key, &revision, "pr_review", Ok(route))?;
        // Only the exact submitted job may see this revision's input.
        if !job.state.terminal()
            && let Some(active) = store.active()?.into_iter().find(|j| j.view.id == job.id)
        {
            anyhow::ensure!(
                active.route.requires_defensive_isolation,
                "invalid review route"
            );
            self.advance(store, active, Source::Watcher(call)).await?;
        }
        let job = store.find(&job.id)?.context("review delegation missing")?;
        match job.state {
            State::Succeeded => Ok(ReviewProgress::Complete(ReviewOutput {
                backend: job
                    .attempts
                    .last()
                    .context("review attempt missing")?
                    .backend
                    .clone(),
                json: store.result(&job.id)?.context("review result missing")?,
            })),
            State::Failed
                if job.attempts.last().and_then(|a| a.reason) == Some(EndReason::ResultInvalid) =>
            {
                Ok(ReviewProgress::ResultInvalid)
            }
            State::Failed | State::Expired | State::Cancelled | State::AwaitingHuman => {
                anyhow::bail!("review delegation did not complete")
            }
            _ => Ok(ReviewProgress::Pending),
        }
    }

    /// The watcher can run without a gateway session. Release expired review claims
    /// before admitting work, including claims left behind by a stopped watcher.
    async fn expire_pr_reviews(&self, store: &DelegationStore) -> Result<()> {
        let now = (self.now)();
        for job in store.active()? {
            if watcher_route(&job.route)
                && matches!(
                    next_action(&job.view, job.stop_pending, now),
                    NextAction::Expire | NextAction::Stop
                )
            {
                self.advance(store, job, Source::Sweep).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn complete_review(
        &self,
        store: &DelegationStore,
        old: Delegation,
        route: &Route,
        review: &dyn PrReviewModelCall,
        model: &str,
        timeout: Duration,
    ) -> Result<()> {
        let answer = {
            let post = review.complete(model, timeout);
            tokio::pin!(post);
            loop {
                tokio::select! {
                    response = &mut post => break Some(response),
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {
                        if store.find(&old.id)?.is_none_or(|job| job.state.terminal()) { break None; }
                    }
                }
            }
        };
        let Some(answer) = answer else {
            store.take_stop(&old.id)?;
            return Ok(());
        };
        let mut next = old.clone();
        let mut result = None;
        let at = (self.now)();
        let reason = match answer {
            Ok(text) => {
                next.apply_observation(Delivery::Observed, Phase::Complete);
                next.state = State::Succeeded;
                result = Some(text);
                None
            }
            Err(reason) => {
                let delivery = match reason {
                    EndReason::Unavailable => Delivery::NotSent,
                    EndReason::Unknown => Delivery::Uncertain,
                    _ => Delivery::Observed,
                };
                next.delivery = delivery;
                next.apply_observation(delivery, Phase::Failed);
                next.reason = Some(format!(
                    "review_{}",
                    serde_json::to_value(reason)?.as_str().unwrap_or("failed")
                ));
                if route.fall_back_on.contains(&reason)
                    && can_fall_back(route.effect, delivery, true, false)
                {
                    next.state = State::Queued;
                }
                Some(reason)
            }
        };
        if let Some(a) = next.attempts.last_mut() {
            a.reason = reason;
            a.record(Evidence {
                source: EvidenceSource::Coordinator,
                at,
                delivery: next.delivery,
                phase: next.phase,
            });
        }
        if next.state == State::Queued {
            next.delivery = Delivery::NotSent;
            next.phase = Phase::Unknown;
        }
        if old.deadline.is_some_and(|d| at >= d) {
            next.state = State::Expired;
            next.reason = Some("deadline_exceeded".into());
            result = None;
        }
        let id = old.id.clone();
        if !save(store, old, next, result).await? {
            store.take_stop(&id)?;
        }

        Ok(())
    }
}
