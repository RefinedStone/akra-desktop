//! Host entry-point tests: real ledger and settings, fake Dot/GitHub/Codex only.
use super::*;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStorePort, WorkChange};
use crate::domain::akra_work::attempt::Role;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

#[derive(Default)]
pub(super) struct FakeReviewBot {
    calls: AtomicUsize,
    /// Change the actual workspace mapping while the model's answer is in flight.
    change_repository: Mutex<Option<Arc<AtomicBool>>>,
}
impl AkraWorkBotPort for FakeReviewBot {
    fn read(&self, request: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(request.data.contains("+new"));
        if let Some(changed) = self.change_repository.lock().unwrap().take() {
            changed.store(true, Ordering::SeqCst);
        }
        Ok(json!({"result":"pass","line":"검토 통과","artifact":{"findings":[]}}).to_string())
    }
}

impl World {
    fn enable_review(&mut self) {
        self.review_enabled = true;
        self.github.allow_merge.store(true, Ordering::SeqCst);
        let mut settings = self.settings.load();
        settings.on.push(Engine::Codex);
        self.settings.save(&settings).unwrap();
        self.restart();
    }

    fn ledger(&self) -> SqliteAkraWorkStore {
        SqliteAkraWorkStore::open(&work_directory(&self.home.0)).unwrap()
    }

    async fn linked_pr(&self) {
        self.throw("w-1").await.unwrap();
        self.clock.fetch_add(2 * MINUTE, Ordering::SeqCst);
        self.pull(42);
        self.reply("#42", "msg-1");
    }

    async fn observe_pull(&self) -> ThrowRecord {
        ask(self.host(), DOTS_LOOK_METHOD, json!({"id":"w-1"}))
            .await
            .unwrap()
    }

    fn review_calls(&self) -> usize {
        self.bot.calls.load(Ordering::SeqCst)
    }

    fn assert_no_review(&self) {
        assert_eq!(self.review_calls(), 0);
        assert!(self.github.merges.lock().unwrap().is_empty());
        assert!(
            self.ledger()
                .attempts(Some("w-1"))
                .unwrap()
                .iter()
                .all(|a| a.role != Role::Review)
        );
        assert_eq!(self.dots.sends(), 1);
    }
}

#[tokio::test]
async fn disabled_host_still_observes_without_a_review_or_merge() {
    let world = World::new();
    // Codex on alone is not authorization to enable the autonomous review seam.
    let mut settings = world.settings.load();
    settings.on.push(Engine::Codex);
    world.settings.save(&settings).unwrap();
    world.linked_pr().await;
    assert_eq!(
        world.observe_pull().await.receipts.last().unwrap().result,
        ReceiptResult::Done
    );
    world.assert_no_review();
}

#[tokio::test]
async fn observed_done_enters_the_existing_review_service_with_the_exact_link() {
    let mut world = World::new();
    world.enable_review();
    world.linked_pr().await;
    let before = world
        .ledger()
        .work("w-1")
        .unwrap()
        .unwrap()
        .budget
        .sends_left;
    let looked = world.observe_pull().await;
    assert_eq!(looked.receipts.last().unwrap().result, ReceiptResult::Done);
    assert_eq!(world.review_calls(), 1);
    let requests = world.github.merges.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.target.number, 42);
    assert_eq!(
        request.expected_head_sha,
        GithubCommitSha::new("a".repeat(40))
    );
    assert_eq!(request.expected_base_branch, "develop");
    assert_eq!(
        request.expected_base,
        Some(("repo-sample-1".into(), GithubCommitSha::new("b".repeat(40))))
    );
    assert_eq!(request.method, GithubMergeMethod::Rebase);
    drop(requests);
    assert_eq!(
        world.github.pulls.lock().unwrap()[0].state,
        GithubPrMergeState::Merged
    );
    let ledger = world.ledger();
    assert_eq!(
        ledger.work("w-1").unwrap().unwrap().budget.sends_left,
        before - 1
    );
    assert_eq!(
        ledger
            .receipts("w-1")
            .unwrap()
            .iter()
            .filter(|r| r.result == ReceiptResult::Pass)
            .count(),
        1
    );
    assert_eq!(world.dots.sends(), 1);
    // Neither a merge acknowledgement nor a review receipt starts another chunk here.
    assert_eq!(ledger.attempts(Some("w-1")).unwrap().len(), 2);
    assert_eq!(
        ledger.work("w-1").unwrap().unwrap().stage,
        crate::domain::akra_work::WorkStage::Doing
    );
}

#[tokio::test]
async fn mapping_changes_or_unreadable_mapping_stop_dispatch() {
    for kind in 0..4 {
        let mut world = World::new();
        world.enable_review();
        world.linked_pr().await;
        match kind {
            0 => world.repository_changed.store(true, Ordering::SeqCst),
            1 => world.branch_changed.store(true, Ordering::SeqCst),
            2 => world.workspace_changed.store(true, Ordering::SeqCst),
            _ => world.repository_down.store(true, Ordering::SeqCst),
        }
        assert_eq!(
            world.observe_pull().await.receipts.last().unwrap().result,
            ReceiptResult::Done
        );
        world.assert_no_review();
    }
}

#[tokio::test]
async fn changed_workspace_during_review_cannot_merge() {
    let mut world = World::new();
    world.enable_review();
    world.linked_pr().await;
    *world.bot.change_repository.lock().unwrap() = Some(world.repository_changed.clone());
    world.observe_pull().await;
    assert_eq!(world.review_calls(), 1);
    assert!(world.github.merges.lock().unwrap().is_empty());
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn failed_ci_or_budget_or_disabled_codex_never_calls_the_review_bot() {
    for kind in 0..3 {
        let mut world = World::new();
        world.enable_review();
        world.linked_pr().await;
        match kind {
            0 => {
                world.github.pulls.lock().unwrap()[0]
                    .required_checks
                    .as_mut()
                    .unwrap()
                    .checks[0]
                    .status = GithubRequiredCheckStatus::Failed;
            }
            1 => {
                let ledger = world.ledger();
                let mut work = ledger.work("w-1").unwrap().unwrap();
                work.budget.sends_left = 0;
                ledger.save(&mut work, WorkChange::default()).unwrap();
            }
            _ => world.turn_dot(true), // Codex disabled, Dot still on.
        }
        world.observe_pull().await;
        world.assert_no_review();
    }
}

async fn wait_for_merge(world: &World, count: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if world.github.merges.lock().unwrap().len() == count
                && !world.host().has_pending_work()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

fn review_state(world: &World) -> AttemptState {
    world
        .ledger()
        .attempts(Some("w-1"))
        .unwrap()
        .into_iter()
        .find(|a| a.role == Role::Review)
        .unwrap()
        .state
}

#[tokio::test]
async fn restart_recovers_persisted_done_without_replaying_confirmed_or_uncertain_merge() {
    for outcome in [
        GithubPullRequestMergeOutcome::Merged {
            merge_sha: GithubCommitSha::new("c".repeat(40)),
        },
        GithubPullRequestMergeOutcome::Unknown,
    ] {
        let mut world = World::new();
        world.linked_pr().await;
        world.observe_pull().await; // persisted Done, no review installed/enabled
        world.enable_review();
        *world.github.merge_outcome.lock().unwrap() = Some(outcome.clone());
        world.host().start_observing();
        wait_for_merge(&world, 1).await;
        let expected = if matches!(outcome, GithubPullRequestMergeOutcome::Merged { .. }) {
            GithubPrMergeState::Merged
        } else {
            GithubPrMergeState::Open
        };
        assert_eq!(world.github.pulls.lock().unwrap()[0].state, expected);
        assert_eq!(review_state(&world), AttemptState::Looking);
        world.restart();
        world.host().start_observing();
        world.observe_pull().await;
        assert_eq!(world.review_calls(), 1);
        assert_eq!(world.github.merges.lock().unwrap().len(), 1);
        assert_eq!(review_state(&world), AttemptState::Looking);
        assert_eq!(world.dots.sends(), 1);
    }
}

#[tokio::test]
async fn a_definite_merge_refusal_reuses_the_same_review_after_restart() {
    let mut world = World::new();
    world.enable_review();
    world.linked_pr().await;
    let before = world
        .ledger()
        .work("w-1")
        .unwrap()
        .unwrap()
        .budget
        .sends_left;
    *world.github.merge_outcome.lock().unwrap() =
        Some(GithubPullRequestMergeOutcome::BlockedByRules);
    world.observe_pull().await;
    assert_eq!(world.review_calls(), 1);
    assert_eq!(world.github.merges.lock().unwrap().len(), 1);
    assert_eq!(review_state(&world), AttemptState::Passed);
    assert_eq!(
        world.github.pulls.lock().unwrap()[0].state,
        GithubPrMergeState::Open
    );
    *world.github.merge_outcome.lock().unwrap() = Some(GithubPullRequestMergeOutcome::Merged {
        merge_sha: GithubCommitSha::new("c".repeat(40)),
    });
    world.restart();
    world.host().start_observing();
    wait_for_merge(&world, 2).await;
    assert_eq!(world.review_calls(), 1);
    assert_eq!(review_state(&world), AttemptState::Looking);
    assert_eq!(
        world.github.pulls.lock().unwrap()[0].state,
        GithubPrMergeState::Merged
    );
    assert_eq!(
        world
            .ledger()
            .work("w-1")
            .unwrap()
            .unwrap()
            .budget
            .sends_left,
        before - 1
    );
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn completed_room_event_enters_review_without_an_extra_dot_send() {
    let mut world = World::new();
    world.enable_review();
    world.throw("w-1").await.unwrap();
    world.host().start_observing();
    world.wait_for_watch().await;
    world.clock.fetch_add(2 * MINUTE, Ordering::SeqCst);
    world.pull(42);
    world.reply("#42", "msg-1");
    let mut live = DotLiveState::connected("room-1");
    live.finished_turn_started_at = Some(START);
    world.live(live);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if world.github.merges.lock().unwrap().len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(world.review_calls(), 1);
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn a_persisted_done_does_not_authorize_review_after_ci_or_head_changes() {
    for head_changed in [false, true] {
        let mut world = World::new();
        world.linked_pr().await;
        world.observe_pull().await;
        {
            let mut pulls = world.github.pulls.lock().unwrap();
            let pull = &mut pulls[0];
            if head_changed {
                pull.pull_request.head_sha = GithubCommitSha::new("d".repeat(40));
            } else {
                pull.required_checks.as_mut().unwrap().checks[0].status =
                    GithubRequiredCheckStatus::Pending;
            }
        }
        let reads = world.github.reads.load(Ordering::SeqCst);
        world.enable_review();
        world.host().start_observing();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if world.github.reads.load(Ordering::SeqCst) > reads
                    && !world.host().has_pending_work()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        world.assert_no_review();
    }
}

#[tokio::test]
async fn persisted_done_from_another_account_is_not_authority() {
    let mut world = World::new();
    world.linked_pr().await;
    world.observe_pull().await;
    world.account_changed.store(true, Ordering::SeqCst);
    world.enable_review();
    world.host().start_observing();
    // A person wake is deterministic, and is not permitted to use the old account.
    world.observe_pull().await;
    world.assert_no_review();
}

#[tokio::test]
async fn missed_deadline_observes_and_reviews_once_after_restart() {
    let mut world = World::new();
    world.enable_review();
    world.linked_pr().await;
    world.clock.fetch_add(46 * MINUTE, Ordering::SeqCst);
    world.restart();
    world.host().start_observing();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if world.github.merges.lock().unwrap().len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(world.review_calls(), 1);
    assert_eq!(world.dots.sends(), 1);
    assert_eq!(
        world.throws().await[0]
            .attempt
            .observation
            .as_ref()
            .unwrap()
            .deadlines_seen,
        3
    );
}
