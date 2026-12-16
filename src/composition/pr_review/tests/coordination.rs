use super::*;
use futures_util::future::BoxFuture;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

struct Fixture(std::path::PathBuf);

impl Fixture {
    fn new() -> Self {
        let dir = crate::test_utils::platform_safe_temp_dir()
            .join(format!("review-coordinator-{:x}", rand::random::<u128>()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Model<F>(F);
impl<F> PrReviewModelCall for Model<F>
where
    F: Fn(Duration) -> Result<String, EndReason> + Send + Sync,
{
    fn complete<'a>(
        &'a self,
        model: &'a str,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<String, EndReason>> {
        assert_eq!(model, "codex-fixture");
        Box::pin(async move { (self.0)(timeout) })
    }
}

#[tokio::test]
async fn unknown_post_is_not_replayed_after_restart_or_a_lost_ledger() {
    let dir = Fixture::new();
    let store = fresh_ledger(&dir.0);
    let target = GithubPullRequestTarget::new("Acme/Synthetic", 5);
    let calls = AtomicUsize::new(0);
    let model = Model(|_| {
        calls.fetch_add(1, Ordering::SeqCst);
        Err(EndReason::Unknown)
    });
    let coordinator = DelegationCoordinator::new(|| 0);
    assert!(
        coordinator
            .drive_review(&store, fixture_route(), &target, "head-a", &model)
            .await
            .is_err()
    );
    let original = store.active().unwrap().pop().unwrap();
    assert_eq!(original.instruction, "acme/synthetic:5:head-a");
    let revision = "acme/synthetic:5:head-a";
    let key = format!("pr_review:{:x}", Sha256::digest(revision.as_bytes()));
    let same = store
        .submit_with_route(&key, revision, "pr_review", Ok(fixture_route()))
        .unwrap();
    assert_eq!(same.id, original.view.id);
    assert_eq!(original.view.state, State::AwaitingHuman);
    assert!(original.view.outcome_unknown);
    assert_eq!(original.view.delivery, Delivery::Uncertain);
    let reopened = delegation_store(dir.0.clone(), true).unwrap();
    let target = GithubPullRequestTarget::new("acme/synthetic", 5);
    let resumed = DelegationCoordinator::new(|| 1);
    assert!(
        resumed
            .drive_review(&reopened, fixture_route(), &target, "head-a", &model)
            .await
            .is_err()
    );
    assert_eq!(reopened.active().unwrap()[0].view, original.view);
    assert_eq!(reopened.list().unwrap().len(), 1);

    let file = dir.0.join("delegations.sqlite3");
    std::fs::rename(&file, dir.0.join("lost.sqlite3")).unwrap();
    assert!(
        resumed
            .drive_review(&reopened, fixture_route(), &target, "head-a", &model)
            .await
            .is_err()
    );
    assert!(
        !file.exists(),
        "a detached watcher must not replace the lost ledger"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn expiry_precedes_budget_admission_and_never_advances_an_unrelated_job() {
    let dir = Fixture::new();
    let store = fresh_ledger(&dir.0);
    let other = store.submit("manual", "fixture", "manual").unwrap();
    let mut route = fixture_route();
    route.max_started_per_day = 3;
    route.max_running = 2;
    let due = store
        .submit_with_route(
            "due",
            "acme/synthetic:3:old",
            "pr_review",
            Ok(route.clone()),
        )
        .unwrap();
    let mut expired = due.clone();
    expired.deadline = Some(due.created_at);
    assert!(store.update(&due, &mut expired, None, false).unwrap());
    let coordinator = DelegationCoordinator::new(move || due.created_at);
    let target = GithubPullRequestTarget::new("acme/synthetic", 5);
    let model = Model(|timeout: Duration| {
        assert!(!timeout.is_zero());
        assert_eq!(
            store.find(&expired.id).unwrap().unwrap().state,
            State::Expired
        );
        assert_eq!(store.find(&other.id).unwrap().unwrap(), other);
        Ok("result".to_owned())
    });
    let result = coordinator
        .drive_review(&store, route, &target, "new", &model)
        .await
        .unwrap();
    assert!(matches!(result, ReviewProgress::Complete(output) if output.json == "result"));
    assert_eq!(store.active().unwrap().len(), 1);
    assert_eq!(store.active().unwrap()[0].view, other);
}

#[tokio::test]
async fn completion_cannot_overwrite_a_cancellation_or_cross_the_deadline() {
    for expected in [State::Cancelled, State::Expired] {
        let dir = Fixture::new();
        let store = fresh_ledger(&dir.0);
        let now = Arc::new(AtomicI64::new(0));
        let clock = now.clone();
        let coordinator = DelegationCoordinator::new(move || clock.load(Ordering::SeqCst));
        let target = GithubPullRequestTarget::new("acme/synthetic", 5);
        let model = Model(|timeout: Duration| {
            let claim = store.active().unwrap().pop().unwrap().view;
            assert_eq!(claim.state, State::Dispatching);
            let deadline = claim.deadline.unwrap();
            assert_eq!(timeout.as_millis(), deadline as u128);
            if expected == State::Cancelled {
                store.cancel(&claim.id).unwrap();
            } else {
                now.store(deadline, Ordering::SeqCst);
            }
            Ok("too late".to_owned())
        });
        assert!(
            coordinator
                .drive_review(&store, fixture_route(), &target, "head", &model)
                .await
                .is_err()
        );
        let job = store.list().unwrap().pop().unwrap();
        assert_eq!(job.state, expected);
        assert!(store.result(&job.id).unwrap().is_none());
        assert!(store.active().unwrap().is_empty());
    }
}

#[tokio::test]
async fn orphaned_post_stays_pending_and_cancelled_capacity_is_released_only_at_deadline() {
    struct InFlight(tokio::sync::Notify);
    impl PrReviewModelCall for InFlight {
        fn complete<'a>(
            &'a self,
            _: &'a str,
            _: Duration,
        ) -> BoxFuture<'a, Result<String, EndReason>> {
            Box::pin(async {
                self.0.notify_one();
                std::future::pending().await
            })
        }
    }

    let dir = Fixture::new();
    let store = fresh_ledger(&dir.0);
    let target = GithubPullRequestTarget::new("acme/synthetic", 5);
    let in_flight = InFlight(tokio::sync::Notify::new());
    // Dropping just this future models the watcher vanishing after a durable claim.
    {
        let coordinator = DelegationCoordinator::new(|| 0);
        tokio::select! {
            result = coordinator.drive_review(&store, fixture_route(), &target, "lost", &in_flight) =>
                panic!("watcher ended before the model: {:?}", result.err()),
            started = tokio::time::timeout(Duration::from_secs(5), in_flight.0.notified()) => started.unwrap(),
        }
    }
    let reopened = delegation_store(dir.0.clone(), true).unwrap();
    let pending = reopened.active().unwrap().pop().unwrap().view;
    assert_eq!(pending.state, State::Dispatching);
    assert!(pending.outcome_unknown);
    let deadline = pending.deadline.unwrap();
    let reject =
        Model(|_| -> Result<String, EndReason> { panic!("never replay an ambiguous POST") });
    let before = DelegationCoordinator::new(move || deadline - 1);
    assert!(matches!(
        before
            .drive_review(&reopened, fixture_route(), &target, "lost", &reject)
            .await
            .unwrap(),
        ReviewProgress::Pending
    ));
    reopened.cancel(&pending.id).unwrap();
    assert!(
        before
            .drive_review(&reopened, fixture_route(), &target, "lost", &reject)
            .await
            .is_err()
    );
    assert!(reopened.active().unwrap()[0].stop_pending);
    let due = DelegationCoordinator::new(move || deadline);
    assert!(
        due.drive_review(&reopened, fixture_route(), &target, "lost", &reject)
            .await
            .is_err()
    );
    assert!(reopened.active().unwrap().is_empty());
    assert_eq!(
        reopened.find(&pending.id).unwrap().unwrap().state,
        State::Cancelled
    );
}

#[test]
fn only_a_cancelled_revision_of_this_pr_loses_its_claim() {
    use crate::domain::pr_review::ReviewRecord;

    let dir = Fixture::new();
    let store = fresh_ledger(&dir.0);
    let mut route = fixture_route();
    route.max_running = 5;
    route.max_started_per_day = 5;
    for (key, instruction, caller) in [
        ("old", "acme/test:1:old", "pr_review"),
        ("latest", "acme/test:1:latest", "pr_review"),
        ("other-pr", "acme/test:11:old", "pr_review"),
        ("other-repo", "other/test:1:old", "pr_review"),
        ("other-caller", "acme/test:1:old", "manual"),
    ] {
        store
            .submit_with_route(key, instruction, caller, Ok(route.clone()))
            .unwrap();
    }
    let target = GithubPullRequestTarget::new("ACME/Test", 1);
    DelegationCoordinator::cancel_superseded_reviews(&store, &target, |head| {
        Ok((head == "old").then_some(ReviewRecord::Cancelled))
    })
    .unwrap();
    let active = store.active().unwrap();
    assert_eq!(active.len(), 4);
    assert!(active.iter().all(|job| job.view.state == State::Queued
        && !(job.instruction == "acme/test:1:old" && job.view.caller == "pr_review")));
    assert_eq!(
        store
            .list()
            .unwrap()
            .iter()
            .filter(|view| view.state == State::Cancelled)
            .count(),
        1
    );
}
