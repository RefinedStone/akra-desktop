use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
use crate::application::port::outbound::pr_creation_offer_port::{
    PrCreationOfferChange, StoredPrCreationOffer,
};

/// 저장소의 규칙(키 하나, 판 확인, 등록 하나)을 메모리로 흉내 낸다.
#[derive(Default)]
struct Journal {
    rows: Mutex<BTreeMap<PrIdentity, StoredPrCreationOffer>>,
    registrations: Mutex<Vec<PrIdentity>>,
}

impl PrCreationOfferJournalPort for Journal {
    fn insert_new(&self, offer: &PrCreationOffer) -> Result<bool> {
        let mut rows = self.rows.lock().unwrap();
        if rows.contains_key(offer.pr()) {
            return Ok(false);
        }
        rows.insert(
            offer.pr().clone(),
            StoredPrCreationOffer {
                offer: offer.clone(),
                revision: 1,
            },
        );
        Ok(true)
    }

    fn load(&self, pr: &PrIdentity) -> Result<Option<StoredPrCreationOffer>> {
        Ok(self.rows.lock().unwrap().get(pr).cloned())
    }

    fn pending(&self) -> Result<Vec<StoredPrCreationOffer>> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .values()
            .filter(|row| row.offer.status == OfferStatus::Pending)
            .cloned()
            .collect())
    }

    fn expire_due(&self, now: u64) -> Result<Vec<StoredPrCreationOffer>> {
        let mut expired = Vec::new();
        for row in self.rows.lock().unwrap().values_mut() {
            if row.offer.expire_if_due(now) {
                row.revision += 1;
                expired.push(row.clone());
            }
        }
        Ok(expired)
    }

    fn decide_and_register(
        &self,
        pr: &PrIdentity,
        expected_revision: u64,
        _now: u64,
        change: PrCreationOfferChange<'_>,
    ) -> Result<PrCreationOfferCommit> {
        let mut rows = self.rows.lock().unwrap();
        let Some(row) = rows
            .get_mut(pr)
            .filter(|row| row.revision == expected_revision)
        else {
            return Ok(PrCreationOfferCommit::Superseded);
        };
        let intent = change(&mut row.offer);
        row.revision += 1;
        let mut registrations = self.registrations.lock().unwrap();
        let registered = intent.is_some() && !registrations.contains(pr);
        if registered {
            registrations.push(pr.clone());
        }
        Ok(PrCreationOfferCommit::Applied {
            stored: row.clone(),
            registered,
        })
    }
}

struct Evidence {
    head_sha: Mutex<String>,
}

impl PrCreationEvidencePort for Evidence {
    fn worktree_head(&self, worktree: &str) -> Result<Option<WorktreeHead>> {
        Ok((worktree == "/repo").then(|| WorktreeHead {
            worktree_id: "/repo".into(),
            repository: "acme/project".into(),
            branch: "feature/one".into(),
            commit_sha: self.head_sha.lock().unwrap().clone(),
        }))
    }

    fn read_pull_request(
        &self,
        _worktree: &str,
        pr: &PrIdentity,
        now: u64,
    ) -> Result<Option<PrPollEvidence>> {
        Ok(Some(PrPollEvidence {
            pr: pr.clone(),
            head_repository: "acme/project".into(),
            head_branch: "feature/one".into(),
            head_sha: self.head_sha.lock().unwrap().clone(),
            base_branch: "dev".into(),
            created_at: 105,
            observed_at: now,
            open: true,
        }))
    }
}

#[derive(Default)]
struct Review {
    calls: Mutex<Vec<PrIdentity>>,
    off: bool,
}

impl PrFlowReviewPort for Review {
    fn start_review(&self, _worktree: &str, pr: &PrIdentity) -> Result<PrFlowReview> {
        if self.off {
            return Ok(PrFlowReview::ReviewOff);
        }
        self.calls.lock().unwrap().push(pr.clone());
        Ok(PrFlowReview::Started)
    }
}

struct Fixture {
    service: PrCreationOfferService,
    journal: Arc<Journal>,
    evidence: Arc<Evidence>,
    review: Arc<Review>,
    clock: Arc<AtomicU64>,
}

fn fixture_with(review: Review) -> Fixture {
    let journal = Arc::new(Journal::default());
    let evidence = Arc::new(Evidence {
        head_sha: Mutex::new("a".repeat(40)),
    });
    let review = Arc::new(review);
    let clock = Arc::new(AtomicU64::new(112));
    let time = clock.clone();
    let service = PrCreationOfferService::new(journal.clone(), evidence.clone(), review.clone())
        .with_clock(move || time.load(Ordering::SeqCst));
    Fixture {
        service,
        journal,
        evidence,
        review,
        clock,
    }
}

fn fixture() -> Fixture {
    fixture_with(Review::default())
}

fn command(number: u64) -> ObservedCommand {
    ObservedCommand {
        argv: vec!["gh".into(), "pr".into(), "create".into()],
        exit_code: Some(0),
        pr_url: format!("https://github.com/acme/project/pull/{number}"),
        thread_id: "thread".into(),
        item_id: format!("item-{number}"),
        cwd: "/repo".into(),
        started_at: 100,
        completed_at: 110,
    }
}

fn observe(fixture: &Fixture, number: u64) -> Option<PrCreationOffered> {
    let (observation, poll) =
        PrCreationOfferService::correlate(fixture.evidence.as_ref(), &command(number), 112)
            .unwrap()
            .unwrap();
    fixture.service.observe(observation, &poll).unwrap()
}

fn decide(
    fixture: &Fixture,
    revision: u64,
    decision: OfferDecision,
) -> Result<PrCreationOfferResolved> {
    fixture
        .service
        .decide("acme/project", 42, revision, decision)
}

fn is_superseded(result: Result<PrCreationOfferResolved>) -> bool {
    result.is_err_and(|error| {
        error
            .downcast_ref::<StoredCommandRejection>()
            .is_some_and(|rejection| rejection.reason == ReasonCode::DecisionSuperseded)
    })
}

#[test]
fn replayed_observation_keeps_one_offer() {
    let fixture = fixture();
    let offered = observe(&fixture, 42).unwrap();
    assert_eq!(offered.revision, 1);
    assert_eq!(offered.thread_id, "thread");
    assert_eq!(
        offered.expires_at,
        112 + crate::domain::pr_creation_offer::OFFER_TTL
    );
    assert_eq!(observe(&fixture, 42), None);
    assert_eq!(fixture.journal.pending().unwrap().len(), 1);
}

#[test]
fn a_command_without_worktree_or_pr_url_is_not_evidence() {
    let fixture = fixture();
    let elsewhere = ObservedCommand {
        cwd: "/elsewhere".into(),
        ..command(42)
    };
    let prose = ObservedCommand {
        pr_url: "Created https://github.com/acme/project/pull/42".into(),
        ..command(42)
    };
    for command in [elsewhere, prose] {
        assert!(
            PrCreationOfferService::correlate(fixture.evidence.as_ref(), &command, 112)
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn double_register_registers_and_reviews_once() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    let first = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(first.resolution, PrCreationOfferResolution::Registered);
    assert_eq!(first.review, Some(PrFlowReview::Started));
    assert!(is_superseded(decide(&fixture, 1, OfferDecision::Accept)));
    assert!(is_superseded(decide(&fixture, 2, OfferDecision::Accept)));
    assert_eq!(fixture.journal.registrations.lock().unwrap().len(), 1);
    assert_eq!(fixture.review.calls.lock().unwrap().len(), 1);
}

#[test]
fn review_off_registers_without_reviewing() {
    let fixture = fixture_with(Review {
        off: true,
        ..Review::default()
    });
    observe(&fixture, 42).unwrap();
    let resolved = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(resolved.resolution, PrCreationOfferResolution::Registered);
    assert_eq!(resolved.review, Some(PrFlowReview::ReviewOff));
    assert!(fixture.review.calls.lock().unwrap().is_empty());
}

#[test]
fn ignore_then_register_is_already_decided() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    let ignored = decide(&fixture, 1, OfferDecision::IgnoreOnce).unwrap();
    assert_eq!(ignored.resolution, PrCreationOfferResolution::Ignored);
    assert_eq!(ignored.review, None);
    assert!(is_superseded(decide(&fixture, 2, OfferDecision::Accept)));
    assert!(fixture.journal.registrations.lock().unwrap().is_empty());
    assert_eq!(
        observe(&fixture, 42),
        None,
        "ignore is terminal for this PR"
    );
}

#[test]
fn expiry_is_recorded_once() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    assert!(fixture.service.expire().unwrap().is_empty());
    fixture.clock.store(712, Ordering::SeqCst);
    let expired = fixture.service.expire().unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].resolution, PrCreationOfferResolution::Expired);
    assert!(fixture.service.expire().unwrap().is_empty());
    assert!(is_superseded(decide(&fixture, 1, OfferDecision::Accept)));
}

#[test]
fn a_changed_head_closes_the_offer_as_evidence_changed() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    *fixture.evidence.head_sha.lock().unwrap() = "b".repeat(40);
    let resolved = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(
        resolved.resolution,
        PrCreationOfferResolution::EvidenceChanged
    );
    assert!(fixture.journal.registrations.lock().unwrap().is_empty());
    assert!(fixture.review.calls.lock().unwrap().is_empty());
}
