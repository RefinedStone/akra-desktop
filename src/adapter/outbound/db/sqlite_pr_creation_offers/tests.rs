use std::sync::{Arc, Barrier};

use super::*;
use crate::domain::pr_creation_offer::{
    CommandOutcome, ObservedCommand, PrFlowReview, PrPollEvidence, WorktreeHead,
};

fn temp_runtime() -> PathBuf {
    let dir = crate::test_utils::platform_safe_temp_dir()
        .join(format!("pr-offers-{:x}", rand::random::<u128>()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn head() -> WorktreeHead {
    WorktreeHead {
        worktree_id: "/repo".into(),
        repository: "acme/project".into(),
        branch: "feature/one".into(),
        commit_sha: "a".repeat(40),
    }
}

fn offer(number: u64, now: u64) -> PrCreationOffer {
    let command = ObservedCommand {
        argv: vec!["gh".into(), "pr".into(), "create".into()],
        exit_code: Some(0),
        pr_url: format!("https://github.com/acme/project/pull/{number}"),
        thread_id: "thread".into(),
        item_id: "item".into(),
        cwd: "/repo".into(),
        started_at: 100,
        completed_at: 110,
    };
    let poll = poll(number);
    PrCreationOffer::open(command.observation(head()).unwrap(), &poll, now).unwrap()
}

fn poll(number: u64) -> PrPollEvidence {
    PrPollEvidence {
        pr: PrIdentity::new("acme/project", number).unwrap(),
        head_repository: "acme/project".into(),
        head_branch: "feature/one".into(),
        head_sha: "a".repeat(40),
        base_branch: "dev".into(),
        created_at: 105,
        observed_at: 112,
        open: true,
    }
}

fn register(
    offer: &mut PrCreationOffer,
) -> Option<crate::domain::pr_creation_offer::RegistrationIntent> {
    let intent = offer.accept(&head(), &poll(42), 113).ok()?;
    offer.record_outcome(&intent, CommandOutcome::Registered);
    Some(intent)
}

#[test]
fn replay_keeps_one_row_and_reopen_restores_state() {
    let runtime = temp_runtime();
    let journal = SqlitePrCreationOffers::new(runtime.clone());
    assert!(journal.pending().unwrap().is_empty());
    assert!(!journal.exists(), "a read must not create the file");
    assert!(journal.insert_new(&offer(42, 112)).unwrap());
    assert!(!journal.insert_new(&offer(42, 112)).unwrap());

    let reopened = SqlitePrCreationOffers::new(runtime);
    let pending = reopened.pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].revision, 1);
    assert_eq!(pending[0].offer, offer(42, 112));
    let pr = PrIdentity::new("ACME/Project", 42).unwrap();
    assert_eq!(reopened.load(&pr).unwrap().unwrap().revision, 1);
}

#[test]
fn two_connections_race_and_exactly_one_registers() {
    let runtime = temp_runtime();
    SqlitePrCreationOffers::new(runtime.clone())
        .insert_new(&offer(42, 112))
        .unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let racers = (0..2)
        .map(|_| {
            let runtime = runtime.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let journal = SqlitePrCreationOffers::new(runtime);
                let pr = PrIdentity::new("acme/project", 42).unwrap();
                barrier.wait();
                journal
                    .decide_and_register(&pr, 1, 113, &mut register)
                    .unwrap()
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|racer| racer.join().unwrap())
        .collect::<Vec<_>>();
    let applied = racers
        .iter()
        .filter(|commit| {
            matches!(
                commit,
                PrCreationOfferCommit::Applied {
                    registered: true,
                    ..
                }
            )
        })
        .count();
    assert_eq!(applied, 1, "{racers:?}");
    assert!(racers.contains(&PrCreationOfferCommit::Superseded));
    let journal = SqlitePrCreationOffers::new(runtime);
    assert_eq!(journal.registrations().unwrap(), 1);
    let pr = PrIdentity::new("acme/project", 42).unwrap();
    let stored = journal.load(&pr).unwrap().unwrap();
    assert_eq!(stored.revision, 2);
    assert_eq!(
        stored.offer.status,
        OfferStatus::Finished(CommandOutcome::Registered)
    );
    assert!(journal.pending().unwrap().is_empty());
}

#[test]
fn expiry_is_recorded_once_and_only_after_the_deadline() {
    let journal = SqlitePrCreationOffers::new(temp_runtime());
    journal.insert_new(&offer(1, 112)).unwrap();
    journal.insert_new(&offer(2, 200)).unwrap();
    assert!(journal.expire_due(711).unwrap().is_empty());
    let expired = journal.expire_due(712).unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].offer.pr().number(), 1);
    assert_eq!(expired[0].offer.status, OfferStatus::Expired);
    assert_eq!(expired[0].revision, 2);
    assert!(journal.expire_due(712).unwrap().is_empty());
    let pr = PrIdentity::new("acme/project", 1).unwrap();
    assert_eq!(
        journal
            .decide_and_register(&pr, 1, 713, &mut register)
            .unwrap(),
        PrCreationOfferCommit::Superseded,
        "an old revision cannot decide an expired offer"
    );
    assert_eq!(journal.pending().unwrap().len(), 1);
}

#[test]
fn a_registration_claims_its_review_once_across_connections() {
    let runtime = temp_runtime();
    let journal = SqlitePrCreationOffers::new(runtime.clone());
    journal.insert_new(&offer(42, 112)).unwrap();
    let pr = PrIdentity::new("acme/project", 42).unwrap();
    journal
        .decide_and_register(&pr, 1, 113, &mut register)
        .unwrap();
    assert_eq!(journal.unreviewed().unwrap().len(), 1);
    let reopened = SqlitePrCreationOffers::new(runtime);
    assert!(reopened.claim_review(&pr, PrFlowReview::Started).unwrap());
    assert!(!journal.claim_review(&pr, PrFlowReview::ReviewOff).unwrap());
    assert!(journal.unreviewed().unwrap().is_empty());
}

#[test]
fn only_an_evidence_changed_row_reopens_with_a_new_revision_and_deadline() {
    let journal = SqlitePrCreationOffers::new(temp_runtime());
    journal.insert_new(&offer(42, 112)).unwrap();
    assert_eq!(
        journal.reopen_changed(&offer(42, 200)).unwrap(),
        None,
        "pending"
    );
    let pr = PrIdentity::new("acme/project", 42).unwrap();
    journal
        .decide_and_register(&pr, 1, 113, &mut |offer| {
            offer.invalidate(113);
            None
        })
        .unwrap();
    assert_eq!(journal.reopen_changed(&offer(42, 200)).unwrap(), Some(3));
    assert!(
        journal.expire_due(712).unwrap().is_empty(),
        "the new deadline is stored"
    );
    assert_eq!(journal.expire_due(800).unwrap().len(), 1);
}
