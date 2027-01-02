use super::production::{delegation_route, delegation_runtime, delegation_store};
use crate::adapter::outbound::openai_review::ReviewCall;
use crate::application::port::outbound::delegation_store_port::DelegationStorePort;
use crate::application::port::outbound::pr_review_port::{
    DefensivePrReviewBackend, PrReviewModelCall, ReviewInput, ReviewProgress,
};
use crate::application::service::delegation::DelegationCoordinator;
use crate::domain::delegation::policy::{OPENAI_TEXT, Route};
use crate::domain::github_review::GithubPullRequestTarget;
use anyhow::{Context, Result, ensure};
use std::sync::Arc;

pub(super) struct RoutedPrReview {
    workspace: String,
    repository: String,
}

impl RoutedPrReview {
    pub(super) fn new(workspace: &str, repository: &str) -> Self {
        Self {
            workspace: workspace.into(),
            repository: repository.into(),
        }
    }
}

impl DefensivePrReviewBackend for RoutedPrReview {
    fn configured(&self) -> bool {
        delegation_route(&self.workspace, "pr_review")
            .is_ok_and(|r| r.backends.iter().any(|b| b.kind == OPENAI_TEXT))
            && crate::adapter::outbound::openai_review::has_key(&self.repository)
    }
    fn resumes_durable_job(&self) -> bool {
        true
    }

    fn comments_allowed(&self) -> bool {
        delegation_route(&self.workspace, "pr_review").is_ok_and(|r| r.pr_comments_allowed)
    }

    fn review(
        &self,
        target: &GithubPullRequestTarget,
        head: &str,
        input: ReviewInput,
    ) -> Result<ReviewProgress> {
        ensure!(
            target.repository.eq_ignore_ascii_case(&self.repository),
            "PR review repository mismatch"
        );
        let route = delegation_route(&self.workspace, "pr_review")?;
        ensure!(
            route.backends.iter().any(|b| b.kind == OPENAI_TEXT),
            "isolated review backend unavailable"
        );
        let call = ReviewCall::new(&self.repository, &input)?;
        let runtime = delegation_runtime(&self.workspace)?;
        let journal = crate::adapter::outbound::db::sqlite_pr_review_journal::ReviewJournal::new(
            runtime.clone(),
        );
        let store = delegation_store(runtime, false).context("delegation store unavailable")?;
        DelegationCoordinator::cancel_superseded_reviews(&store, target, |old_head| {
            journal.result(target, old_head)
        })?;
        drive_review(store, route, target, head, &call)
    }
}

fn drive_review(
    store: Arc<dyn DelegationStorePort>,
    route: Route,
    target: &GithubPullRequestTarget,
    head: &str,
    call: &dyn PrReviewModelCall,
) -> Result<ReviewProgress> {
    let coordinator = DelegationCoordinator::new(|| chrono::Utc::now().timestamp_millis());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(coordinator.drive_review(&store, route, target, head, call))
}

#[cfg(test)]
mod tests;
