//! No live GitHub, dot account or Codex. Exercise the real SQLite CAS.
use akra_domain::domain::akra_work::{
    Said, Work, WorkStage,
    attempt::*,
    engine::{Engine, EngineSettings},
    next::Next,
    pull_merge::*,
};
use akra_domain::domain::github_review::{
    GithubCommitSha as Sha, GithubPullRequestTarget as Target,
};
use akra_outbound::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use akra_ports::application::port::outbound::{
    akra_work_bot_port::{AkraWorkBotPort, AkraWorkBotRequest},
    akra_work_store_port::{
        AkraWorkStoreError, AkraWorkStorePort, EngineSettingsPort, ManyProjectStore, StoreResult,
        WorkChange,
    },
    github_pr_validation_port::{GithubPrMergeState, GithubPrValidationError as Error},
    github_pull_request_port::*,
};
use akra_services::application::service::akra_work::{
    SpecialistService,
    review::{ReviewOutcome, ReviewPolicy, ReviewRequest, ReviewService, facts::merge_facts},
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
};
use std::time::Duration;

const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TEST: &str = "cccccccccccccccccccccccccccccccccccccccc";
const NEW_BASE: &str = "dddddddddddddddddddddddddddddddddddddddd";
const NEW_TEST: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const MERGED: &str = "ffffffffffffffffffffffffffffffffffffffff";

fn clean() -> GithubPullRequestObservation {
    GithubPullRequestObservation {
        pull_request: GithubPullRequest {
            repository_id: "repo-sample-1".into(),
            number: 42,
            url: String::new(),
            base_branch: "dev".into(),
            head_repository_id: Some("repo-sample-1".into()),
            head_branch: "work/42".into(),
            head_sha: Sha::new(HEAD),
            opened_at: DateTime::from_timestamp(100, 0).unwrap(),
        },
        state: GithubPrMergeState::Open,
        merge_sha: None,
        body: Some("본문".into()),
        draft: Some(false),
        mergeable_state: "clean".into(),
        base_sha: Some(Sha::new(BASE)),
        can_push: Some(true),
        test_merge: Some(GithubTestMerge {
            sha: Sha::new(TEST),
            parents: [Sha::new(BASE), Sha::new(HEAD)],
        }),
        changed_files: Ok(vec![GithubChangedFile {
            path: "docs/review.md".into(),
            previous_path: None,
            patch: Some("@@ -1 +1 @@\n-old\n+new".into()),
        }]),
        required_checks: Ok(GithubRequiredChecks {
            sha: Sha::new(TEST),
            checks: vec![GithubRequiredCheck {
                name: "Gate".into(),
                status: GithubRequiredCheckStatus::Passed,
            }],
        }),
    }
}
#[derive(Clone, Copy, Debug)]
enum MergeBoundaryChange {
    AuthorityRevoked,
    EngineOff,
    BudgetExpired,
    BudgetExpiresWhileCheckingAuthority,
    WorkVersion,
    WorkVersionDuringRelease,
    LedgerReadFails,
    Stop,
    ReplaceBuilder,
    CloseReview,
    Cancel,
}
struct Fake<'a> {
    db: &'a SqliteAkraWorkStore,
    cancel: AtomicBool,
    change_after_send: AtomicBool,
    fail_next_work_read: AtomicBool,
    fail_first_read_after_reserve: AtomicBool,
    merge_if_calls: AtomicUsize,
    change_before_release: AtomicBool,
    authority: AtomicBool,
    expire_on_authority: AtomicBool,
    engine_off: AtomicBool,
    clock: AtomicI64,
    before_merge: Mutex<Option<MergeBoundaryChange>>,
    calls: AtomicUsize,
    malformed: AtomicBool,
    refused: AtomicBool,
    merged: AtomicBool,
    reads: AtomicUsize,
    sent: Mutex<Vec<GithubPullRequestMergeRequest>>,
    change: fn(&mut GithubPullRequestObservation),
    fix: bool,
    initial: Mutex<GithubPullRequestObservation>,
    sequence: Mutex<VecDeque<GithubPullRequestObservation>>,
}

impl Fake<'_> {
    fn change_work(&self, update: impl FnOnce(&mut Work)) {
        let mut work = self.db.work("w-1").unwrap().unwrap();
        update(&mut work);
        self.db.save(&mut work, WorkChange::default()).unwrap();
    }

    fn review(&self) -> Attempt {
        self.db
            .attempts(Some("w-1"))
            .unwrap()
            .into_iter()
            .find(|attempt| attempt.role == Role::Review)
            .unwrap()
    }
}

impl GithubPullRequestPort for Fake<'_> {
    fn find_opened_since(
        &self,
        _: &str,
        _: DateTime<Utc>,
    ) -> Result<GithubPullRequestListing, Error> {
        unreachable!()
    }
    fn read(&self, _: &Target) -> Result<GithubPullRequestObservation, Error> {
        let index = self.reads.fetch_add(1, Ordering::Relaxed);
        if let Some(observed) = self.sequence.lock().unwrap().pop_front() {
            return Ok(observed);
        }
        let mut observed = self.initial.lock().unwrap().clone();
        if index > 0 {
            (self.change)(&mut observed);
        }
        Ok(observed)
    }
    fn merge_if(
        &self,
        r: &GithubPullRequestMergeRequest,
        allowed: &dyn Fn() -> bool,
    ) -> Result<GithubPullRequestMergeOutcome, Error> {
        self.merge_if_calls.fetch_add(1, Ordering::Relaxed);
        // Model the production adapter's network checks before its final send.
        match self.before_merge.lock().unwrap().take() {
            Some(MergeBoundaryChange::AuthorityRevoked) => {
                self.authority.store(false, Ordering::Relaxed)
            }
            Some(MergeBoundaryChange::EngineOff) => self.engine_off.store(true, Ordering::Relaxed),
            Some(MergeBoundaryChange::BudgetExpired) => {
                self.clock.store(i64::MAX, Ordering::Relaxed)
            }
            Some(MergeBoundaryChange::BudgetExpiresWhileCheckingAuthority) => {
                self.expire_on_authority.store(true, Ordering::Relaxed)
            }
            Some(MergeBoundaryChange::WorkVersion) => {
                self.change_work(|work| work.budget.sends_left += 1);
            }
            Some(MergeBoundaryChange::WorkVersionDuringRelease) => {
                self.change_work(|work| work.budget.sends_left += 1);
                self.change_before_release.store(true, Ordering::Relaxed);
            }
            Some(MergeBoundaryChange::LedgerReadFails) => {
                self.fail_next_work_read.store(true, Ordering::Relaxed);
            }
            Some(MergeBoundaryChange::Stop) => {
                let mut work = self.db.work("w-1").unwrap().unwrap();
                work.stage = WorkStage::Stopped;
                let mut review = self.review();
                review.state = AttemptState::Dropped;
                self.db
                    .save(
                        &mut work,
                        WorkChange {
                            attempts: &[review],
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            Some(MergeBoundaryChange::ReplaceBuilder) => {
                self.change_work(|work| {
                    work.chunks[1].attempt_id = Some("replacement".into());
                });
            }
            Some(MergeBoundaryChange::CloseReview) => {
                let mut work = self.db.work("w-1").unwrap().unwrap();
                let mut review = self.review();
                review.state = AttemptState::Moved;
                self.db
                    .save(
                        &mut work,
                        WorkChange {
                            attempts: &[review],
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            Some(MergeBoundaryChange::Cancel) => self.cancel.store(true, Ordering::Relaxed),
            None => {}
        }
        if allowed() {
            self.merge(r)
        } else {
            Ok(GithubPullRequestMergeOutcome::BlockedByRules)
        }
    }
    fn merge(
        &self,
        r: &GithubPullRequestMergeRequest,
    ) -> Result<GithubPullRequestMergeOutcome, Error> {
        if self.refused.swap(false, Ordering::Relaxed) {
            return Ok(GithubPullRequestMergeOutcome::BlockedByRules);
        }
        self.sent.lock().unwrap().push(r.clone());
        if self.change_after_send.swap(false, Ordering::Relaxed) {
            self.change_work(|work| work.budget.sends_left += 1);
        }
        Ok(if self.merged.load(Ordering::Relaxed) {
            GithubPullRequestMergeOutcome::Merged {
                merge_sha: Sha::new(MERGED),
            }
        } else {
            GithubPullRequestMergeOutcome::Unknown
        })
    }
}

impl EngineSettingsPort for Fake<'_> {
    fn load(&self) -> EngineSettings {
        let mut settings = EngineSettings::default();
        if self.engine_off.load(Ordering::Relaxed) {
            settings.on.clear();
        }
        settings
    }
    fn save(&self, _: &EngineSettings) -> anyhow::Result<()> {
        unreachable!()
    }
}

impl AkraWorkBotPort for Fake<'_> {
    fn read(
        &self,
        r: AkraWorkBotRequest<'_>,
        _: &AtomicBool,
        _: Duration,
    ) -> anyhow::Result<String> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.malformed.load(Ordering::Relaxed) {
            return Ok("{}".into());
        }
        assert!(r.data.contains("본문") && r.data.contains("+new"));
        let (result, findings) = if self.fix {
            (
                "fix",
                json!([{"source":"docs/review.md:1","text":"다시 확인"}]),
            )
        } else {
            ("pass", json!([]))
        };
        Ok(json!({"result":result,"line":"검토","artifact":{"findings":findings}}).to_string())
    }
}

fn scenario(
    change: fn(&mut GithubPullRequestObservation),
    fix: bool,
    budget: u32,
    test: impl FnOnce(&Fake<'_>, &SqliteAkraWorkStore),
) {
    scenario_with_home(change, fix, budget, |fake, db, _| test(fake, db));
}

fn scenario_with_home(
    change: fn(&mut GithubPullRequestObservation),
    fix: bool,
    budget: u32,
    test: impl FnOnce(&Fake<'_>, &SqliteAkraWorkStore, &std::path::Path),
) {
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("review-{:x}", rand::random::<u64>()));
    let db = SqliteAkraWorkStore::open(&home).unwrap();
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/akra_work_contract_v1.json")).unwrap();
    let mut w: Work = serde_json::from_value(
        fixture["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
    )
    .unwrap();
    w.version = 0;
    w.budget.sends_left = budget;
    let mut builder: Attempt =
        serde_json::from_value(fixture["ledger"]["attempts"][1].clone()).unwrap();
    builder.id = "a-2".into();
    builder.role = Role::Build;
    builder.engine = Engine::Codex;
    builder.started_at = 1;
    builder.state = AttemptState::Looking;
    builder.linked = Some(LinkedPull {
        pull: w.chunks[1].pull.clone().unwrap(),
        linked_by: LinkedBy::Delivery,
    });
    db.save(
        &mut w,
        WorkChange {
            attempts: &[builder],
            ..Default::default()
        },
    )
    .unwrap();
    let fake = Fake {
        db: &db,
        cancel: AtomicBool::new(false),
        change_after_send: AtomicBool::new(false),
        fail_next_work_read: AtomicBool::new(false),
        fail_first_read_after_reserve: AtomicBool::new(false),
        merge_if_calls: AtomicUsize::new(0),
        change_before_release: AtomicBool::new(false),
        authority: AtomicBool::new(true),
        expire_on_authority: AtomicBool::new(false),
        engine_off: AtomicBool::new(false),
        clock: AtomicI64::new(10),
        before_merge: Mutex::default(),
        calls: AtomicUsize::new(0),
        malformed: AtomicBool::new(false),
        refused: AtomicBool::new(false),
        merged: AtomicBool::new(false),
        reads: AtomicUsize::new(0),
        sent: Mutex::default(),
        change,
        fix,
        initial: Mutex::new(clean()),
        sequence: Mutex::default(),
    };
    test(&fake, &db, &home);
    drop(fake);
    drop(db);
    std::fs::remove_dir_all(home).unwrap();
}

// Inject a transient read fault and a real concurrent SQLite write without
// replacing the production CAS with a permissive in-memory fake.
struct FaultyLedger<'a> {
    db: &'a SqliteAkraWorkStore,
    fail_next_work_read: &'a AtomicBool,
    fail_first_read_after_reserve: &'a AtomicBool,
    change_before_release: &'a AtomicBool,
}

impl AkraWorkStorePort for FaultyLedger<'_> {
    fn many(&self) -> Option<&dyn ManyProjectStore> {
        self.db.many()
    }
    fn say(&self, said: &Said) -> StoreResult<u64> {
        self.db.say(said)
    }
    fn said(&self, after: u64) -> StoreResult<Vec<Said>> {
        self.db.said(after)
    }
    fn works(&self) -> StoreResult<Vec<Work>> {
        self.db.works()
    }
    fn work(&self, id: &str) -> StoreResult<Option<Work>> {
        if self.fail_next_work_read.swap(false, Ordering::Relaxed) {
            return Err(AkraWorkStoreError::Storage(anyhow::anyhow!(
                "synthetic transient read failure"
            )));
        }
        self.db.work(id)
    }
    fn attempts(&self, work_id: Option<&str>) -> StoreResult<Vec<Attempt>> {
        self.db.attempts(work_id)
    }
    fn receipts(&self, work_id: &str) -> StoreResult<Vec<Receipt>> {
        self.db.receipts(work_id)
    }
    fn save(&self, work: &mut Work, change: WorkChange<'_>) -> StoreResult<()> {
        if change
            .attempts
            .iter()
            .any(|a| a.role == Role::Review && a.state == AttemptState::Passed)
            && self.change_before_release.swap(false, Ordering::Relaxed)
        {
            let mut latest = self.db.work(&work.id)?.unwrap();
            latest.budget.sends_left += 1;
            self.db.save(&mut latest, WorkChange::default())?;
        }
        self.db.save(work, change)?;
        if change
            .attempts
            .iter()
            .any(|a| a.role == Role::Review && a.state == AttemptState::Looking)
            && self
                .fail_first_read_after_reserve
                .swap(false, Ordering::Relaxed)
        {
            self.fail_next_work_read.store(true, Ordering::Relaxed);
        }
        Ok(())
    }
    fn save_and_say(&self, work: &mut Work, attempts: &[Attempt], said: &Said) -> StoreResult<u64> {
        self.db.save_and_say(work, attempts, said)
    }
}

fn run(fake: &Fake<'_>, db: &SqliteAkraWorkStore, enabled: bool) -> ReviewOutcome {
    let ledger = FaultyLedger {
        db,
        fail_next_work_read: &fake.fail_next_work_read,
        fail_first_read_after_reserve: &fake.fail_first_read_after_reserve,
        change_before_release: &fake.change_before_release,
    };
    let policy = ReviewPolicy {
        enabled,
        development_branch: Some("dev".into()),
        integration_branch: None,
    };
    ReviewService {
        specialist: SpecialistService {
            dots: None,
            check_project: None,
            bot: fake,
            ledger: &ledger,
        },
        github: fake,
        settings: fake,
        policy: &policy,
    }
    .run_guarded(
        ReviewRequest {
            work_id: "w-1",
            builder_id: "a-2",
            target: &Target::new("acme/widgets", 42),
            pull_fixes: 0,
        },
        &fake.cancel,
        Duration::from_secs(2),
        || fake.clock.load(Ordering::Relaxed),
        || {
            if fake.expire_on_authority.swap(false, Ordering::Relaxed) {
                fake.clock.store(i64::MAX, Ordering::Relaxed);
            }
            fake.authority.load(Ordering::Relaxed)
        },
    )
    .unwrap()
}

#[test]
fn only_a_current_pass_can_dispatch_and_a_lost_answer_is_not_replayed() {
    scenario(
        |_| {},
        false,
        4,
        |f, db| {
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
            );
            assert_eq!(run(f, db, true), ReviewOutcome::Next(Next::Wait));
            let sent = f.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(
                sent[0].expected_base,
                Some(("repo-sample-1".into(), Sha::new(BASE)))
            );
            assert_eq!(sent[0].expected_head_sha, Sha::new(HEAD));
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
            assert_eq!(db.works().unwrap()[0].budget.sends_left, 3);
            assert_eq!(db.receipts("w-1").unwrap().len(), 1);
        },
    );
}

#[test]
fn lost_authority_engine_off_or_expiry_at_the_merge_send_boundary_never_dispatches() {
    for change in [
        MergeBoundaryChange::AuthorityRevoked,
        MergeBoundaryChange::EngineOff,
        MergeBoundaryChange::BudgetExpired,
        MergeBoundaryChange::BudgetExpiresWhileCheckingAuthority,
    ] {
        scenario(
            |_| {},
            false,
            4,
            |f, db| {
                *f.before_merge.lock().unwrap() = Some(change);
                assert_eq!(
                    run(f, db, true),
                    ReviewOutcome::Merge(GithubPullRequestMergeOutcome::BlockedByRules),
                    "{change:?}"
                );
                assert!(f.sent.lock().unwrap().is_empty(), "{change:?}");
                assert_eq!(f.calls.load(Ordering::Relaxed), 1);
                assert_eq!(db.receipts("w-1").unwrap().len(), 1);
                assert_eq!(
                    db.attempts(None)
                        .unwrap()
                        .into_iter()
                        .find(|a| a.role == Role::Review)
                        .unwrap()
                        .state,
                    AttemptState::Passed
                );
            },
        );
    }
}

#[test]
fn refused_merge_releases_only_its_own_reservation_using_the_latest_work() {
    scenario(
        |_| {},
        false,
        4,
        |f, db| {
            *f.before_merge.lock().unwrap() = Some(MergeBoundaryChange::WorkVersion);
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::BlockedByRules)
            );
            assert!(f.sent.lock().unwrap().is_empty());
            assert_eq!(f.review().state, AttemptState::Passed);
            assert_eq!(db.work("w-1").unwrap().unwrap().budget.sends_left, 4);
            assert_eq!(db.receipts("w-1").unwrap().len(), 1);
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
            );
            assert_eq!(run(f, db, true), ReviewOutcome::Next(Next::Wait));
            assert_eq!(f.sent.lock().unwrap().len(), 1);
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
        },
    );
}

#[test]
fn first_read_after_merge_reservation_failure_never_calls_the_merge_api_and_releases() {
    scenario(
        |_| {},
        false,
        4,
        |f, db| {
            f.fail_first_read_after_reserve
                .store(true, Ordering::Relaxed);
            assert_eq!(run(f, db, true), ReviewOutcome::Next(Next::Ignore));
            assert_eq!(f.merge_if_calls.load(Ordering::Relaxed), 0);
            assert!(f.sent.lock().unwrap().is_empty());
            assert_eq!(f.review().state, AttemptState::Passed);
            assert_eq!(db.receipts("w-1").unwrap().len(), 1);
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
            );
            assert_eq!(f.review().state, AttemptState::Looking);
            assert_eq!(run(f, db, true), ReviewOutcome::Next(Next::Wait));
            assert_eq!(f.merge_if_calls.load(Ordering::Relaxed), 1);
            assert_eq!(f.sent.lock().unwrap().len(), 1);
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
        },
    );
}

#[test]
fn final_read_failure_and_restore_cas_race_do_not_leave_an_unsent_merge_unknown() {
    for (change, expected_budget) in [
        (MergeBoundaryChange::LedgerReadFails, 3),
        (MergeBoundaryChange::WorkVersionDuringRelease, 5),
    ] {
        scenario(
            |_| {},
            false,
            4,
            |f, db| {
                *f.before_merge.lock().unwrap() = Some(change);
                assert_eq!(
                    run(f, db, true),
                    ReviewOutcome::Merge(GithubPullRequestMergeOutcome::BlockedByRules)
                );
                assert!(f.sent.lock().unwrap().is_empty());
                assert_eq!(f.review().state, AttemptState::Passed);
                assert_eq!(
                    db.work("w-1").unwrap().unwrap().budget.sends_left,
                    expected_budget
                );
                assert_eq!(db.receipts("w-1").unwrap().len(), 1);
            },
        );
    }
}

#[test]
fn refusal_does_not_restore_a_stopped_replaced_or_closed_reservation() {
    for (change, state) in [
        (MergeBoundaryChange::Stop, AttemptState::Dropped),
        (MergeBoundaryChange::ReplaceBuilder, AttemptState::Looking),
        (MergeBoundaryChange::CloseReview, AttemptState::Moved),
    ] {
        scenario(
            |_| {},
            false,
            4,
            |f, db| {
                *f.before_merge.lock().unwrap() = Some(change);
                assert_eq!(
                    run(f, db, true),
                    ReviewOutcome::Next(Next::Ignore),
                    "{change:?}"
                );
                assert!(f.sent.lock().unwrap().is_empty());
                assert_eq!(f.review().state, state);
                let latest = db.work("w-1").unwrap().unwrap();
                match change {
                    MergeBoundaryChange::Stop => assert_eq!(latest.stage, WorkStage::Stopped),
                    MergeBoundaryChange::ReplaceBuilder => {
                        assert_eq!(latest.chunks[1].attempt_id.as_deref(), Some("replacement"))
                    }
                    _ => {}
                }
            },
        );
    }
}

#[test]
fn cancellation_releases_a_definitely_unsent_merge_but_an_unknown_send_stays_reserved() {
    scenario(
        |_| {},
        false,
        4,
        |f, db| {
            *f.before_merge.lock().unwrap() = Some(MergeBoundaryChange::Cancel);
            assert_eq!(run(f, db, true), ReviewOutcome::Next(Next::Ignore));
            assert!(f.sent.lock().unwrap().is_empty());
            assert_eq!(f.review().state, AttemptState::Passed);
            f.cancel.store(false, Ordering::Relaxed);
            f.change_after_send.store(true, Ordering::Relaxed);
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
            );
            assert_eq!(f.review().state, AttemptState::Looking);
            assert_eq!(run(f, db, true), ReviewOutcome::Next(Next::Wait));
            assert_eq!(f.sent.lock().unwrap().len(), 1);
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
            assert_eq!(db.work("w-1").unwrap().unwrap().budget.sends_left, 4);
        },
    );
}

#[test]
fn changed_head_wrong_parents_missing_facts_or_a_denial_never_dispatch() {
    let changes: [fn(&mut GithubPullRequestObservation); 12] = [
        |r| r.pull_request.head_sha = Sha::new(TEST),
        |r| r.pull_request.base_branch = "other".into(),
        |r| r.test_merge.as_mut().unwrap().parents.swap(0, 1),
        |r| r.test_merge = None,
        |r| r.can_push = None,
        |r| r.can_push = Some(false),
        |r| r.mergeable_state = "blocked".into(),
        |r| r.base_sha = Some(Sha::new(TEST)),
        |r| {
            r.required_checks.as_mut().unwrap().checks[0].status =
                GithubRequiredCheckStatus::Pending
        },
        |r| r.changed_files = Err(Error::retryable("page")),
        |r| r.body = Some("바뀜".into()),
        |r| r.draft = None,
    ];
    for change in changes {
        scenario(change, false, 4, |f, db| {
            let result = run(f, db, true);
            assert!(!matches!(result, ReviewOutcome::Merge(_)));
            assert!(f.sent.lock().unwrap().is_empty());
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
        });
    }
}

#[test]
fn off_or_spent_never_calls_and_findings_return_the_b3_action() {
    assert!(!ReviewPolicy::default().enabled);
    for (enabled, budget) in [(false, 2), (true, 0)] {
        scenario(
            |_| {},
            false,
            budget,
            |f, db| {
                assert_eq!(run(f, db, enabled), ReviewOutcome::Next(Next::AskPerson));
                assert_eq!(f.calls.load(Ordering::Relaxed), 0);
                assert_eq!(f.reads.load(Ordering::Relaxed), 0);
            },
        );
    }
    scenario(
        |_| {},
        true,
        4,
        |f, db| {
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Next(Next::Build(vec!["c-write".into()]))
            );
            assert!(f.sent.lock().unwrap().is_empty());
        },
    );
}

#[test]
fn risk_needs_complete_pages_content_and_both_paths() {
    let risk = |read: &GithubPullRequestObservation| {
        merge_facts(read, None, MergeTargetKind::Development).changes
    };
    let mut read = clean();
    read.changed_files = Err(Error::retryable("page"));
    assert_eq!(risk(&read), ChangeRisk::Unknown);
    read = clean();
    read.changed_files.as_mut().unwrap()[0].patch = None;
    assert_eq!(risk(&read), ChangeRisk::Unknown);
    read.changed_files.as_mut().unwrap()[0].previous_path = Some(".github/workflows/ci.yml".into());
    assert_eq!(
        risk(&read),
        ChangeRisk::NeedsPerson(SensitiveChange::CiConfiguration)
    );
    read = clean();
    let file = &mut read.changed_files.as_mut().unwrap()[0];
    file.path = "package.json".into();
    file.patch = Some("+ \"postinstall\": \"run\"".into());
    assert_eq!(
        risk(&read),
        ChangeRisk::NeedsPerson(SensitiveChange::DependencyInstallScripts)
    );
}

#[test]
fn invalid_read_only_reviews_get_one_fresh_budgeted_attempt_but_merges_do_not() {
    for recover in [true, false] {
        scenario(
            |_| {},
            false,
            5,
            |f, db| {
                f.malformed.store(true, Ordering::Relaxed);
                assert_eq!(
                    run(f, db, true),
                    ReviewOutcome::Next(Next::RetryFresh(Role::Review))
                );
                f.malformed.store(!recover, Ordering::Relaxed);
                let second = run(f, db, true);
                assert_eq!(
                    second,
                    if recover {
                        ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
                    } else {
                        ReviewOutcome::Next(Next::AskPerson)
                    }
                );
                let _ = run(f, db, true);
                assert_eq!(f.calls.load(Ordering::Relaxed), 2);
                assert_eq!(db.works().unwrap()[0].budget.sends_left, 3);
                assert_eq!(f.sent.lock().unwrap().len(), usize::from(recover));
            },
        );
    }
}

#[test]
fn complete_ordinary_code_and_markup_are_not_unknown() {
    let risk = |read: &GithubPullRequestObservation| {
        merge_facts(read, None, MergeTargetKind::Development).changes
    };
    let mut read = clean();
    assert_eq!(risk(&read), ChangeRisk::Ordinary);
    read.changed_files.as_mut().unwrap()[0].path = "src/check.rs".into();
    assert_eq!(risk(&read), ChangeRisk::Ordinary);
    read = clean();
    read.changed_files.as_mut().unwrap()[0].patch = Some("@@ -1 +1 @@\n-before\n+<script>".into());
    assert_eq!(risk(&read), ChangeRisk::Ordinary);
}

#[test]
fn definite_refusal_rechecks_the_same_review_while_unknown_stays_locked() {
    scenario(
        |_| {},
        false,
        5,
        |f, db| {
            f.refused.store(true, Ordering::Relaxed);
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::BlockedByRules)
            );
            assert!(f.sent.lock().unwrap().is_empty());
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
            );
            assert_eq!(run(f, db, true), ReviewOutcome::Next(Next::Wait));
            assert_eq!(f.sent.lock().unwrap().len(), 1);
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
        },
    );
}

#[test]
fn abandoned_read_reservations_expire_into_a_bounded_fresh_attempt() {
    for state in [AttemptState::Sending, AttemptState::Thrown] {
        scenario(
            |_| {},
            false,
            5,
            |f, db| {
                f.malformed.store(true, Ordering::Relaxed);
                let _ = run(f, db, true);
                // Use an independent empty ledger to model the crash before a reply.
                let mut old = db
                    .attempts(None)
                    .unwrap()
                    .into_iter()
                    .find(|a| a.role == Role::Review)
                    .unwrap();
                old.started_at = -3000;
                old.state = state;
                scenario(
                    |_| {},
                    false,
                    4,
                    |fresh, store| {
                        let mut w = store.works().unwrap().remove(0);
                        store
                            .save(
                                &mut w,
                                WorkChange {
                                    attempts: &[old],
                                    ..Default::default()
                                },
                            )
                            .unwrap();
                        assert_eq!(
                            run(fresh, store, true),
                            ReviewOutcome::Next(Next::RetryFresh(Role::Review))
                        );
                        assert_eq!(
                            run(fresh, store, true),
                            ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
                        );
                        assert_eq!(fresh.calls.load(Ordering::Relaxed), 1);
                    },
                );
            },
        );
    }
}

#[test]
fn ordinary_rust_and_tsx_pulls_pass_review_and_ci_then_dispatch_the_exact_head() {
    for path in ["src/calculation.rs", "desktop/src/renderer/Counter.tsx"] {
        scenario(
            |_| {},
            false,
            4,
            |f, db| {
                let mut initial = f.initial.lock().unwrap();
                initial.changed_files.as_mut().unwrap()[0].path = path.into();
                initial.changed_files.as_mut().unwrap()[0].patch =
                    Some("@@ -1 +1 @@\n-old()\n+new()".into());
                drop(initial);
                f.merged.store(true, Ordering::Relaxed);
                assert_eq!(
                    run(f, db, true),
                    ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Merged {
                        merge_sha: Sha::new(MERGED)
                    })
                );
                assert_eq!(f.calls.load(Ordering::Relaxed), 1);
                assert_eq!(f.sent.lock().unwrap()[0].expected_head_sha, Sha::new(HEAD));
            },
        );
    }
}

fn advance_base(read: &mut GithubPullRequestObservation) {
    read.base_sha = Some(Sha::new(NEW_BASE));
    read.test_merge = Some(GithubTestMerge {
        sha: Sha::new(NEW_TEST),
        parents: [Sha::new(NEW_BASE), Sha::new(HEAD)],
    });
    read.required_checks.as_mut().unwrap().sha = Sha::new(NEW_TEST);
}

#[test]
fn base_move_refreshes_facts_without_another_review_even_after_a_refused_dispatch() {
    for refused in [false, true] {
        scenario(advance_base, false, 4, |f, db| {
            f.refused.store(refused, Ordering::Relaxed);
            let first = run(f, db, true);
            if refused {
                assert_eq!(
                    first,
                    ReviewOutcome::Merge(GithubPullRequestMergeOutcome::BlockedByRules)
                );
                assert!(f.sent.lock().unwrap().is_empty());
                assert_eq!(
                    run(f, db, true),
                    ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
                );
            } else {
                assert_eq!(
                    first,
                    ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
                );
            }
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
            assert_eq!(db.works().unwrap()[0].budget.sends_left, 3);
            let sent = f.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(
                sent[0].expected_base,
                Some(("repo-sample-1".into(), Sha::new(NEW_BASE)))
            );
        });
    }
}

#[test]
fn dependency_manifests_and_locks_need_a_person_without_install_keywords() {
    for path in [
        "package.json",
        "Cargo.toml",
        "Cargo.lock",
        "desktop/package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "Pipfile.lock",
        "poetry.lock",
        "uv.lock",
    ] {
        let mut read = clean();
        read.changed_files.as_mut().unwrap()[0].path = path.into();
        assert_eq!(
            merge_facts(&read, None, MergeTargetKind::Development).changes,
            ChangeRisk::NeedsPerson(SensitiveChange::DependencyInstallScripts),
            "{path}"
        );
    }
}

#[test]
fn ordinary_code_sensitive_content_and_renames_still_need_a_person() {
    for (body, reason) in [
        (
            "npm install anything",
            SensitiveChange::DependencyInstallScripts,
        ),
        ("permissions changed", SensitiveChange::Permissions),
        ("api_key changed", SensitiveChange::Secrets),
        ("workflow_dispatch", SensitiveChange::CiConfiguration),
        ("branch protection", SensitiveChange::RepositoryRules),
    ] {
        let mut read = clean();
        let file = &mut read.changed_files.as_mut().unwrap()[0];
        file.path = "src/widget.rs".into();
        file.patch = Some(format!("@@ -1 +1 @@\n-old\n+{body}"));
        assert_eq!(
            merge_facts(&read, None, MergeTargetKind::Development).changes,
            ChangeRisk::NeedsPerson(reason)
        );
    }
}

#[test]
fn standard_ci_and_dependency_paths_require_a_person_including_rename_sources() {
    use SensitiveChange::{CiConfiguration, DependencyInstallScripts};
    for (path, reason) in [
        (".circleci/config.yml", CiConfiguration),
        (".buildkite/pipeline.yml", CiConfiguration),
        (".travis.yml", CiConfiguration),
        ("azure-pipelines.yml", CiConfiguration),
        ("bitbucket-pipelines.yml", CiConfiguration),
        ("npm-shrinkwrap.json", DependencyInstallScripts),
        ("pubspec.yaml", DependencyInstallScripts),
        ("src/Widgets.csproj", DependencyInstallScripts),
        ("requirements.in", DependencyInstallScripts),
        ("go.sum", DependencyInstallScripts),
        ("Package.resolved", DependencyInstallScripts),
        (".yarnrc.yml", DependencyInstallScripts),
    ] {
        for renamed in [false, true] {
            scenario(
                |_| {},
                false,
                4,
                |f, db| {
                    let mut initial = f.initial.lock().unwrap();
                    let file = &mut initial.changed_files.as_mut().unwrap()[0];
                    if renamed {
                        file.path = "src/ordinary.rs".into();
                        file.previous_path = Some(path.into());
                    } else {
                        file.path = path.into();
                    }
                    assert_eq!(
                        merge_facts(&initial, None, MergeTargetKind::Development).changes,
                        ChangeRisk::NeedsPerson(reason),
                        "{path}, renamed={renamed}"
                    );
                    drop(initial);
                    assert_eq!(
                        run(f, db, true),
                        ReviewOutcome::Blocked(PullMergeDecision::NeedsPerson(reason))
                    );
                    assert!(
                        f.sent.lock().unwrap().is_empty(),
                        "{path}, renamed={renamed}"
                    );
                },
            );
        }
    }
}

#[test]
fn stale_test_merge_then_pending_new_ci_then_pass_reuses_the_one_review() {
    scenario(
        |_| {},
        false,
        4,
        |f, db| {
            let mut stale = clean();
            stale.base_sha = Some(Sha::new(NEW_BASE));
            let mut passed = clean();
            advance_base(&mut passed);
            let mut pending = passed.clone();
            pending.required_checks.as_mut().unwrap().checks[0].status =
                GithubRequiredCheckStatus::Pending;
            *f.sequence.lock().unwrap() =
                VecDeque::from([clean(), stale, pending, passed.clone(), passed]);
            f.merged.store(true, Ordering::Relaxed);
            for expected in [
                ReviewOutcome::Blocked(PullMergeDecision::Rejected(
                    PullMergeRejection::TestMergeBaseChanged,
                )),
                ReviewOutcome::Blocked(PullMergeDecision::Rejected(
                    PullMergeRejection::RequiredCheck {
                        name: "Gate".into(),
                        status: RequiredCheckStatus::Pending,
                    },
                )),
            ] {
                assert_eq!(run(f, db, true), expected);
                assert!(f.sent.lock().unwrap().is_empty());
                assert_eq!(f.calls.load(Ordering::Relaxed), 1);
                assert_eq!(db.works().unwrap()[0].budget.sends_left, 3);
            }
            assert_eq!(
                run(f, db, true),
                ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Merged {
                    merge_sha: Sha::new(MERGED),
                })
            );
            assert_eq!(f.calls.load(Ordering::Relaxed), 1);
            assert_eq!(db.works().unwrap()[0].budget.sends_left, 3);
            assert_eq!(db.receipts("w-1").unwrap().len(), 1);
            let sent = f.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(
                sent[0].expected_base,
                Some(("repo-sample-1".into(), Sha::new(NEW_BASE)))
            );
        },
    );
}

#[test]
fn repository_ci_policy_sources_cannot_be_merged_automatically() {
    use SensitiveChange::{CiConfiguration, DependencyInstallScripts, RepositoryRules};
    for (path, reason) in [
        ("scripts/ci-branch-rules.json", RepositoryRules),
        ("deny.toml", CiConfiguration),
        ("sonar-project.properties", CiConfiguration),
        ("scripts/ci-crate-ownership.json", CiConfiguration),
        ("scripts/ci-dev-policy.json", CiConfiguration),
        ("scripts/ci-quality-policy.json", CiConfiguration),
        ("scripts/ci-quality-gitleaks.toml", CiConfiguration),
        (
            "scripts/ci-quality-gitleaks-exceptions.json",
            CiConfiguration,
        ),
        (
            "scripts/ci-python-requirements.txt",
            DependencyInstallScripts,
        ),
    ] {
        for renamed in [false, true] {
            scenario(
                |_| {},
                false,
                4,
                |f, db| {
                    let mut initial = f.initial.lock().unwrap();
                    let file = &mut initial.changed_files.as_mut().unwrap()[0];
                    file.path = if renamed { "src/ordinary.rs" } else { path }.into();
                    file.previous_path = renamed.then(|| path.into());
                    assert_eq!(
                        merge_facts(&initial, None, MergeTargetKind::Development).changes,
                        ChangeRisk::NeedsPerson(reason),
                        "{path}, renamed={renamed}"
                    );
                    drop(initial);
                    assert_eq!(
                        run(f, db, true),
                        ReviewOutcome::Blocked(PullMergeDecision::NeedsPerson(reason))
                    );
                    assert!(f.sent.lock().unwrap().is_empty());
                },
            );
        }
    }
    let mut read = clean();
    let file = &mut read.changed_files.as_mut().unwrap()[0];
    file.path = "scripts/ci-branch-rules.json".into();
    file.patch = Some("@@ -1 +1 @@\n-\"required_review_thread_resolution\": true\n+\"required_review_thread_resolution\": false".into());
    assert_eq!(
        merge_facts(&read, None, MergeTargetKind::Development).changes,
        ChangeRisk::NeedsPerson(RepositoryRules)
    );
}

#[test]
fn ordinary_changes_still_require_an_independent_review_before_dispatch() {
    for (path, patch) in [
        (
            "desktop/src/renderer/akra/akraSurface.test.ts",
            "@@ -1 +1,2 @@\n-import { installAkraSurface } from './a'\n+import { foo, installAkraSurface } from './a'\n+new(); installAkraSurface(current)",
        ),
        (
            "desktop/test/e2e/fixtures/newWindowAccelerator.mjs",
            "@@ -0,0 +1,2 @@\n+import { spawnSync } from 'node:child_process'\n+newProbe(spawnSync(python, [fixture]))",
        ),
        (
            "src/view.ts",
            "@@ -1,4 +1,4 @@\n function render() {\n   const token = readToken(\"(\");\n-  oldView();\n+newView();\n }",
        ),
        (
            "tests/helper.rs",
            "@@ -1 +1 @@\n-Command::new(\"npm\").arg(\"test\");\n+new_cmd.add()",
        ),
        (
            "tests/helper.rs",
            "@@ -0,0 +1 @@\n+new_probe(Command::new(program));",
        ),
        (
            "src/view.spec.ts",
            "@@ -1 +1 @@\n-const p = require('child_process')\n+newView()",
        ),
        (
            "src/view.ts",
            "@@ -1,2 +1,2 @@ function setPermissions()\n let token = getSecret();\n-old()\n+newView()\n@@ -5,2 +5,2 @@\n npm install\n-render()\n+render(tokenCount(), permissionLabel())",
        ),
        (
            "src/view.ts",
            "@@ -1 +1 @@\n-installButton(old)\n+newView(prepareDraft()); installAppListener(view)",
        ),
    ] {
        scenario(
            |_| {},
            false,
            4,
            |f, db| {
                let mut initial = f.initial.lock().unwrap();
                let file = &mut initial.changed_files.as_mut().unwrap()[0];
                file.path = path.into();
                file.patch = Some(patch.into());
                assert_eq!(
                    merge_facts(&initial, None, MergeTargetKind::Development).changes,
                    ChangeRisk::Ordinary,
                    "{path}"
                );
                drop(initial);
                assert_eq!(
                    run(f, db, true),
                    ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown),
                    "{path}"
                );
                assert_eq!(f.calls.load(Ordering::Relaxed), 1);
                let sent = f.sent.lock().unwrap();
                assert_eq!(sent.len(), 1);
                assert_eq!(sent[0].expected_head_sha, Sha::new(HEAD));
            },
        );
    }
}

#[test]
fn a_context_line_name_or_test_process_never_exempts_the_rest_of_the_patch() {
    use SensitiveChange::*;
    for (path, previous, change, category) in [
        (
            "src/view.ts",
            None,
            "+// 화면 installAppView(); npm install some-package",
            DependencyInstallScripts,
        ),
        (
            "src/view.ts",
            None,
            "-installDependencies()",
            DependencyInstallScripts,
        ),
        (
            "src/view.ts",
            None,
            "+postinstall()",
            DependencyInstallScripts,
        ),
        (
            "src/view.ts",
            None,
            "+require('child_process')",
            DependencyInstallScripts,
        ),
        (
            "src/a.test.production.ts",
            None,
            "+require('child_process')",
            DependencyInstallScripts,
        ),
        (
            "src/view.test.ts",
            Some("src/view.ts"),
            "-require('child_process')",
            DependencyInstallScripts,
        ),
        (
            "src/view.ts",
            Some("src/view.test.ts"),
            "+require('child_process')",
            DependencyInstallScripts,
        ),
        (
            "tests/view.rs",
            None,
            "+Command::new(\"npm\").arg(\"install\")",
            DependencyInstallScripts,
        ),
        (
            "tests/view.rs",
            None,
            "+Command::new(\"chmod\")",
            Permissions,
        ),
        (
            "desktop/test/view.ts",
            None,
            "+import { spawn } from 'node:child_process'\n+spawn('sh',['-c','npm ci'])",
            DependencyInstallScripts,
        ),
        (
            "tests/view.rs",
            None,
            "+Command::new(\"npm\")\n+ .arg(\"ci\")",
            DependencyInstallScripts,
        ),
        (
            "desktop/test/view.ts",
            None,
            "+spawnSync('pnpm', ['add', 'tool'])",
            DependencyInstallScripts,
        ),
        ("src/view.ts", None, "-tokenCount(); getToken()", Secrets),
        (
            "src/view.ts",
            None,
            "+const x=tokenCount(); const y=GITHUB_TOKEN",
            Secrets,
        ),
        (
            "src/view.ts",
            None,
            "+permissionLabel(); setPermission(true)",
            Permissions,
        ),
        ("src/view.ts", None, "+++password", Secrets),
        ("src/view.ts", None, "---secret", Secrets),
        (
            "src/view.ts",
            None,
            "+@@ -1 +1 @@ workflow_dispatch",
            CiConfiguration,
        ),
        (
            "tests/view.rs",
            None,
            "+Command::new(tool)\n+update_ruleset()",
            RepositoryRules,
        ),
        (
            "tests/view.rs",
            Some(".github/workflows/ci.yml"),
            "+Command::new(tool)",
            CiConfiguration,
        ),
        (
            "tests/view.rs",
            Some("package.json"),
            "+Command::new(tool)",
            DependencyInstallScripts,
        ),
    ] {
        let mut read = clean();
        let file = &mut read.changed_files.as_mut().unwrap()[0];
        file.path = path.into();
        file.previous_path = previous.map(String::from);
        let old = change.lines().filter(|s| s.starts_with('-')).count() + 1;
        let new = change.lines().filter(|s| s.starts_with('+')).count() + 1;
        file.patch = Some(format!(
            "@@ -1,{old} +1,{new} @@\n let secret = getToken();\n{change}"
        ));
        assert_eq!(
            merge_facts(&read, None, MergeTargetKind::Development).changes,
            ChangeRisk::NeedsPerson(category),
            "{path} {change}"
        );
    }
}

#[test]
fn an_ordinary_first_file_cannot_hide_a_sensitive_or_unreadable_second_file() {
    let mut read = clean();
    let files = read.changed_files.as_mut().unwrap();
    files[0].path = "desktop/test/example.ts".into();
    files[0].patch = Some("@@ -0,0 +1 @@\n+import {spawn} from 'child_process'".into());
    files.push(GithubChangedFile {
        path: "src/other.ts".into(),
        previous_path: None,
        patch: None,
    });
    let risk = |read: &GithubPullRequestObservation| {
        merge_facts(read, None, MergeTargetKind::Development).changes
    };
    assert_eq!(risk(&read), ChangeRisk::Unknown);
    read.changed_files.as_mut().unwrap()[1].patch =
        Some("@@ -0,0 +1 @@\n+const password = config.value".into());
    assert_eq!(
        risk(&read),
        ChangeRisk::NeedsPerson(SensitiveChange::Secrets)
    );
}

#[test]
fn dot_pass_needs_a_separate_budgeted_review_and_cannot_override_a_fix() {
    scenario(
        |_| {},
        false,
        4,
        |seed, db| {
            let _ = run(seed, db, true);
            let mut dot = db
                .attempts(None)
                .unwrap()
                .into_iter()
                .find(|a| a.role == Role::Review)
                .unwrap();
            dot.state = AttemptState::Passed;
            dot.engine = Engine::Dot;
            let receipt = db.receipts("w-1").unwrap().remove(0);
            for (budget, fix) in [(0, false), (2, true), (2, false)] {
                scenario(
                    |_| {},
                    fix,
                    budget,
                    |f, store| {
                        let mut w = store.works().unwrap().remove(0);
                        store
                            .save(
                                &mut w,
                                WorkChange {
                                    attempts: std::slice::from_ref(&dot),
                                    receipt: Some(&receipt),
                                    ..Default::default()
                                },
                            )
                            .unwrap();
                        let outcome = run(f, store, true);
                        assert_eq!(
                            matches!(outcome, ReviewOutcome::Merge(_)),
                            budget > 0 && !fix
                        );
                        let calls = usize::from(budget > 0);
                        assert_eq!(f.calls.load(Ordering::Relaxed), calls);
                        assert_eq!(store.receipts("w-1").unwrap().len(), 1 + calls);
                        assert_eq!(
                            store.works().unwrap()[0].budget.sends_left,
                            budget - calls as u32
                        );
                    },
                )
            }
        },
    )
}

#[test]
fn malformed_unrelated_watch_never_blocks_ordinary_merge_but_target_malformed_denies() {
    use akra_domain::domain::akra_work::{speech::ProjectKey, watch::*};
    use akra_domain::domain::project_context::SourceKind;
    use akra_ports::application::port::outbound::akra_work_store_port::WatchRecord;

    for target in [false, true] {
        scenario_with_home(
            |_| {},
            false,
            5,
            |fake, db, home| {
                let mut work = db.work("w-1").unwrap().unwrap();
                if !target {
                    work.id = "unrelated-work".into();
                    work.version = 0;
                    db.save(&mut work, WorkChange::default()).unwrap();
                }
                let project = ProjectKey {
                    id: "fixture".into(),
                    generation: 1,
                };
                let row = WatchRecord {
                    work_id: work.id.clone(),
                    version: 1,
                    adoption_version: Some(work.version),
                    path: "prefs.json".into(),
                    pointer: "/flag".into(),
                    expected: json!(true),
                    watch: Watch::new(
                        WatchTarget {
                            project: project.clone(),
                            repository_id: "repo-sample-1".into(),
                            branch: "dev".into(),
                            goal_id: work.id.clone(),
                            revision: work.revision,
                        },
                        AdoptedCheck {
                            id: "prefs.json#/flag".into(),
                            method_version: "json-pointer-v1".into(),
                            passed_commit: BASE.into(),
                            passed_evidence: "fixture".into(),
                            passed_at: 1,
                            decision: DecisionVersion {
                                id: work.id.clone(),
                                version: 1,
                            },
                            sources: vec![AdoptedSource {
                                project,
                                kind: SourceKind::File,
                                origin_ref: "prefs.json".into(),
                                origin_version: BASE.into(),
                                tracking_ref: "prefs.json".into(),
                            }],
                        },
                        WatchPolicy::default(),
                    )
                    .unwrap(),
                    last_commit: BASE.into(),
                    checked_at: 1,
                    follow_up: None,
                    dot: None,
                    repairs_left: 0,
                    deadline: 10,
                    failed: false,
                    merge_refusal: None,
                    ci: None,
                };
                db.set_watch(&work, 0, Some(&row), false).unwrap();
                let raw = rusqlite::Connection::open(home.join("akra-work.db")).unwrap();
                raw.execute(
                    "UPDATE work_watch SET payload=?1 WHERE work_id=?2",
                    ["malformed", &work.id],
                )
                .unwrap();
                drop(raw);
                assert!(
                    db.watches().is_err(),
                    "a global decode cannot identify this watch"
                );
                if target {
                    assert_eq!(run(fake, db, true), ReviewOutcome::Next(Next::AskPerson));
                    assert!(fake.sent.lock().unwrap().is_empty());
                } else {
                    assert_eq!(
                        run(fake, db, true),
                        ReviewOutcome::Merge(GithubPullRequestMergeOutcome::Unknown)
                    );
                    assert_eq!(fake.sent.lock().unwrap().len(), 1);
                }
            },
        );
    }
}
