use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
use crate::application::port::outbound::pr_creation_offer_port::{
    PrCreationOfferChange, StoredPrCreationOffer,
};

/// 저장소의 규칙(키 하나, 판 확인, 등록 하나, 리뷰 시작 한 번)을 메모리로 흉내 낸다.
#[derive(Default)]
struct Journal {
    rows: Mutex<BTreeMap<PrIdentity, StoredPrCreationOffer>>,
    registrations: Mutex<Vec<(PrIdentity, Option<PrFlowReview>)>>,
}

impl Journal {
    fn registered(&self) -> usize {
        self.registrations.lock().unwrap().len()
    }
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

    fn reopen_changed(&self, offer: &PrCreationOffer) -> Result<Option<u64>> {
        let mut rows = self.rows.lock().unwrap();
        let Some(row) = rows.get_mut(offer.pr()) else {
            return Ok(None);
        };
        if !row.offer.reopen_with(offer.clone()) {
            return Ok(None);
        }
        row.revision += 1;
        Ok(Some(row.revision))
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
        let registered = intent.is_some() && !registrations.iter().any(|(known, _)| known == pr);
        if registered {
            registrations.push((pr.clone(), None));
        }
        Ok(PrCreationOfferCommit::Applied {
            stored: Box::new(row.clone()),
            registered,
        })
    }

    fn unreviewed(&self) -> Result<Vec<StoredPrCreationOffer>> {
        let rows = self.rows.lock().unwrap();
        Ok(self
            .registrations
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, review)| review.is_none())
            .filter_map(|(pr, _)| rows.get(pr).cloned())
            .collect())
    }

    fn claim_review(&self, pr: &PrIdentity, review: PrFlowReview) -> Result<bool> {
        let mut registrations = self.registrations.lock().unwrap();
        let Some(entry) = registrations
            .iter_mut()
            .find(|(known, claimed)| known == pr && claimed.is_none())
        else {
            return Ok(false);
        };
        entry.1 = Some(review);
        Ok(true)
    }
}

#[derive(Default)]
struct Evidence {
    head_sha: Mutex<String>,
    pr_missing: Mutex<bool>,
    read_fails: Mutex<bool>,
}

/// 하위 폴더는 같은 작업 트리이다. `/elsewhere` 는 다른 작업 트리이다.
fn worktree_of(path: &str) -> Option<&'static str> {
    if path == "/repo" || path.starts_with("/repo/") {
        return Some("/repo");
    }
    (path == "/elsewhere").then_some("/elsewhere")
}

impl PrCreationEvidencePort for Evidence {
    fn worktree_head(&self, path: &str) -> Result<Option<WorktreeHead>> {
        Ok(worktree_of(path).map(|worktree| WorktreeHead {
            worktree_id: worktree.into(),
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
        anyhow::ensure!(!*self.read_fails.lock().unwrap(), "GitHub read timed out");
        if *self.pr_missing.lock().unwrap() {
            return Ok(None);
        }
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
    fn review_enabled(&self, _worktree: &str, _pr: &PrIdentity) -> Result<bool> {
        Ok(!self.off)
    }

    fn start_review(&self, _worktree: &str, pr: &PrIdentity) {
        self.calls.lock().unwrap().push(pr.clone());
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
    let evidence = Arc::new(Evidence::default());
    *evidence.head_sha.lock().unwrap() = "a".repeat(40);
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
    let now = fixture.clock.load(Ordering::SeqCst);
    let (observation, poll) = PrCreationOfferService::correlate(
        fixture.evidence.as_ref(),
        "/repo",
        &command(number),
        now,
    )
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
        .decide("acme/project", 42, revision, decision, None)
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
fn a_command_outside_the_conversation_worktree_or_without_pr_url_is_not_evidence() {
    let fixture = fixture();
    let elsewhere = ObservedCommand {
        cwd: "/elsewhere".into(),
        ..command(42)
    };
    let unknown = ObservedCommand {
        cwd: "/tmp/not-a-worktree".into(),
        ..command(42)
    };
    let prose = ObservedCommand {
        pr_url: "Created https://github.com/acme/project/pull/42".into(),
        ..command(42)
    };
    for command in [elsewhere, unknown, prose] {
        assert!(
            PrCreationOfferService::correlate(fixture.evidence.as_ref(), "/repo", &command, 112)
                .unwrap()
                .is_none(),
            "{command:?}"
        );
    }
    // 같은 작업 트리의 하위 폴더는 같은 대화의 증거이다.
    let subfolder = ObservedCommand {
        cwd: "/repo/sub".into(),
        ..command(42)
    };
    assert!(
        PrCreationOfferService::correlate(fixture.evidence.as_ref(), "/repo", &subfolder, 112)
            .unwrap()
            .is_some()
    );
    // 대화 폴더가 다른 작업 트리이면 같은 명령도 증거가 아니다.
    assert!(
        PrCreationOfferService::correlate(
            fixture.evidence.as_ref(),
            "/elsewhere",
            &command(42),
            112
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn double_register_registers_and_reviews_once_and_answers_the_real_state() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    let first = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(first.resolution, PrCreationOfferResolution::Registered);
    assert_eq!(first.review, Some(PrFlowReview::Started));
    assert!(first.changed);
    for revision in [1, 2] {
        let again = decide(&fixture, revision, OfferDecision::Accept).unwrap();
        assert_eq!(again.resolution, PrCreationOfferResolution::Registered);
        assert!(
            !again.changed,
            "a finished offer answers its state unchanged"
        );
    }
    assert_eq!(fixture.journal.registered(), 1);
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
    assert!(
        fixture.journal.unreviewed().unwrap().is_empty(),
        "review off is recorded"
    );
}

#[test]
fn ignore_then_register_answers_ignored_and_stays_terminal() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    let ignored = decide(&fixture, 1, OfferDecision::IgnoreOnce).unwrap();
    assert_eq!(ignored.resolution, PrCreationOfferResolution::Ignored);
    assert_eq!(ignored.review, None);
    let other_window = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(other_window.resolution, PrCreationOfferResolution::Ignored);
    assert!(!other_window.changed);
    assert_eq!(fixture.journal.registered(), 0);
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
    let late = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(late.resolution, PrCreationOfferResolution::Expired);
    assert!(!late.changed);
}

#[test]
fn a_stale_revision_of_a_pending_offer_is_superseded() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    assert!(is_superseded(decide(&fixture, 7, OfferDecision::Accept)));
    assert!(is_superseded(fixture.service.decide(
        "acme/project",
        99,
        1,
        OfferDecision::Accept,
        None
    )));
    assert_eq!(fixture.journal.pending().unwrap()[0].revision, 1);
}

#[test]
fn a_new_pushed_commit_revalidates_and_a_second_register_registers_the_new_head() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    *fixture.evidence.head_sha.lock().unwrap() = "b".repeat(40);
    let revalidated = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(
        revalidated.resolution,
        PrCreationOfferResolution::Revalidated
    );
    assert_eq!(revalidated.revision, 2);
    assert_eq!(revalidated.head_sha, "b".repeat(40));
    assert_eq!(revalidated.review, None);
    assert_eq!(
        fixture.journal.registered(),
        0,
        "revalidation never registers"
    );
    assert!(is_superseded(decide(&fixture, 1, OfferDecision::Accept)));
    let registered = decide(&fixture, 2, OfferDecision::Accept).unwrap();
    assert_eq!(registered.resolution, PrCreationOfferResolution::Registered);
    assert_eq!(fixture.journal.registered(), 1);
}

#[test]
fn a_closed_pr_closes_the_offer_and_a_later_observation_reopens_it() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    *fixture.evidence.pr_missing.lock().unwrap() = true;
    let resolved = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(
        resolved.resolution,
        PrCreationOfferResolution::EvidenceChanged
    );
    assert_eq!(fixture.journal.registered(), 0);
    assert!(fixture.review.calls.lock().unwrap().is_empty());
    *fixture.evidence.pr_missing.lock().unwrap() = false;
    let reopened = observe(&fixture, 42).unwrap();
    assert_eq!(reopened.revision, 3);
    assert_eq!(fixture.journal.pending().unwrap().len(), 1);
}

#[test]
fn a_failed_read_changes_nothing_and_a_retry_registers() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    *fixture.evidence.read_fails.lock().unwrap() = true;
    assert!(decide(&fixture, 1, OfferDecision::Accept).is_err());
    assert_eq!(fixture.journal.pending().unwrap()[0].revision, 1);
    *fixture.evidence.read_fails.lock().unwrap() = false;
    let retried = decide(&fixture, 1, OfferDecision::Accept).unwrap();
    assert_eq!(retried.resolution, PrCreationOfferResolution::Registered);
}

#[test]
fn evidence_read_before_the_decision_is_used_without_reading_again() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    let evidence = fixture
        .service
        .read_decision_evidence("acme/project", 42)
        .unwrap();
    assert_eq!(evidence.review, PrFlowReview::Started);
    // 미리 읽은 뒤에 읽기가 실패해도 결정은 미리 읽은 값을 쓴다.
    *fixture.evidence.read_fails.lock().unwrap() = true;
    let resolved = fixture
        .service
        .decide("acme/project", 42, 1, OfferDecision::Accept, Some(evidence))
        .unwrap();
    assert_eq!(resolved.resolution, PrCreationOfferResolution::Registered);
}

#[test]
fn a_registration_without_a_review_start_recovers_once() {
    let fixture = fixture();
    observe(&fixture, 42).unwrap();
    let pr = PrIdentity::new("acme/project", 42).unwrap();
    // 등록 거래 뒤, 리뷰 시작을 적기 전에 멈춘 상태를 만든다.
    let head = fixture.evidence.worktree_head("/repo").unwrap().unwrap();
    let poll = fixture
        .evidence
        .read_pull_request("/repo", &pr, 113)
        .unwrap()
        .unwrap();
    fixture
        .journal
        .decide_and_register(&pr, 1, 113, &mut |offer| {
            let intent = offer.accept(&head, &poll, 113).ok()?;
            offer.record_outcome(&intent, CommandOutcome::Registered);
            Some(intent)
        })
        .unwrap();
    let recovered = fixture.service.recover_reviews().unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        recovered[0].resolution,
        PrCreationOfferResolution::Registered
    );
    assert_eq!(recovered[0].review, Some(PrFlowReview::Started));
    assert!(fixture.service.recover_reviews().unwrap().is_empty());
    assert_eq!(fixture.review.calls.lock().unwrap().len(), 1);
}

#[test]
fn service_clock_rounds_up_like_observation_timestamps() {
    assert_eq!(
        super::ceil_unix_seconds(std::time::Duration::from_millis(805_709)),
        806
    );
    assert_eq!(
        super::ceil_unix_seconds(std::time::Duration::from_secs(806)),
        806
    );
    assert_eq!(
        super::ceil_unix_seconds(std::time::Duration::from_nanos(1)),
        1
    );
    assert_eq!(super::ceil_unix_seconds(std::time::Duration::MAX), u64::MAX);
}
