//! No live GitHub, dot account or Codex. Exercise the real SQLite CAS.
use akra_domain::domain::akra_work::{
    Work,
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
    akra_work_store_port::{AkraWorkStorePort, EngineSettingsPort, WorkChange},
    github_pr_validation_port::{GithubPrMergeState, GithubPrValidationError as Error},
    github_pull_request_port::*,
};
use akra_services::application::service::akra_work::{
    SpecialistService,
    review::{ReviewOutcome, ReviewPolicy, ReviewRequest, ReviewService, facts::merge_facts},
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TEST: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn clean() -> GithubPullRequestObservation {
    GithubPullRequestObservation {
        pull_request: GithubPullRequest {
            repository_id: "repo-sample-1".into(),
            number: 42,
            url: String::new(),
            base_branch: "dev".into(),
            head_repository_id: Some("repo-sample-1".into()),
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
struct Fake {
    calls: AtomicUsize,
    malformed: AtomicBool,
    refused: AtomicBool,
    reads: AtomicUsize,
    sent: Mutex<Vec<GithubPullRequestMergeRequest>>,
    change: fn(&mut GithubPullRequestObservation),
    fix: bool,
}

impl GithubPullRequestPort for Fake {
    fn find_opened_since(
        &self,
        _: &str,
        _: DateTime<Utc>,
    ) -> Result<GithubPullRequestListing, Error> {
        unreachable!()
    }
    fn read(&self, _: &Target) -> Result<GithubPullRequestObservation, Error> {
        let mut observed = clean();
        if self.reads.fetch_add(1, Ordering::Relaxed) > 0 {
            (self.change)(&mut observed);
        }
        Ok(observed)
    }
    fn merge(
        &self,
        r: &GithubPullRequestMergeRequest,
    ) -> Result<GithubPullRequestMergeOutcome, Error> {
        if self.refused.swap(false, Ordering::Relaxed) {
            return Ok(GithubPullRequestMergeOutcome::BlockedByRules);
        }
        self.sent.lock().unwrap().push(r.clone());
        Ok(GithubPullRequestMergeOutcome::Unknown)
    }
}

impl EngineSettingsPort for Fake {
    fn load(&self) -> EngineSettings {
        EngineSettings::default()
    }
    fn save(&self, _: &EngineSettings) -> anyhow::Result<()> {
        unreachable!()
    }
}

impl AkraWorkBotPort for Fake {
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
        assert!(
            r.data.contains("본문") && r.data.contains("docs/review.md") && r.data.contains("+new")
        );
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
    test: impl FnOnce(&Fake, &SqliteAkraWorkStore),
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
        calls: AtomicUsize::new(0),
        malformed: AtomicBool::new(false),
        refused: AtomicBool::new(false),
        reads: AtomicUsize::new(0),
        sent: Mutex::default(),
        change,
        fix,
    };
    test(&fake, &db);
    drop(db);
    std::fs::remove_dir_all(home).unwrap();
}

fn run(fake: &Fake, db: &SqliteAkraWorkStore, enabled: bool) -> ReviewOutcome {
    let policy = ReviewPolicy {
        enabled,
        development_branch: Some("dev".into()),
        integration_branch: None,
    };
    ReviewService {
        specialist: SpecialistService {
            bot: fake,
            ledger: db,
        },
        github: fake,
        settings: fake,
        policy: &policy,
    }
    .run(
        ReviewRequest {
            work_id: "w-1",
            builder_id: "a-2",
            target: &Target::new("acme/widgets", 42),
            pull_fixes: 0,
        },
        &AtomicBool::new(false),
        Duration::from_secs(2),
        || 10,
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
fn changed_head_wrong_parents_missing_facts_or_a_denial_never_dispatch() {
    let changes: [fn(&mut GithubPullRequestObservation); 11] = [
        |r| r.pull_request.head_sha = Sha::new(TEST),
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
fn positive_prose_evidence_is_required_even_after_a_passing_review() {
    let risk = |read: &GithubPullRequestObservation| {
        merge_facts(read, None, MergeTargetKind::Development).changes
    };
    let mut read = clean();
    assert_eq!(risk(&read), ChangeRisk::Ordinary);
    read.changed_files.as_mut().unwrap()[0].path = "src/check.rs".into();
    assert_eq!(risk(&read), ChangeRisk::Unknown);
    read = clean();
    read.changed_files.as_mut().unwrap()[0].patch = Some("@@ -1 +1 @@\n-before\n+<script>".into());
    assert_eq!(risk(&read), ChangeRisk::Unknown);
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
