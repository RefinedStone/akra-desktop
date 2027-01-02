//! 가짜 kernel 과 가짜 GitHub, 실제 SQLite 장부로 Codex 의 PR 을 본다. 실제 계정과 kernel 은 부르지 않는다.
use akra_domain::domain::akra_work::attempt::*;
use akra_domain::domain::akra_work::engine::{Engine, EngineSettings};
use akra_domain::domain::akra_work::{Work, WorkRepository, WorkStage};
use akra_domain::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};
use akra_domain::domain::handed_work::HandedWorkFailure;
use akra_outbound::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use akra_ports::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
use akra_ports::application::port::outbound::akra_work_kernel_port::*;
use akra_ports::application::port::outbound::akra_work_store_port::*;
use akra_ports::application::port::outbound::dots_port::*;
use akra_ports::application::port::outbound::github_pr_validation_port::{
    GithubPrMergeState as State, GithubPrValidationError,
};
use akra_ports::application::port::outbound::github_pull_request_port::*;
use akra_services::application::service::akra_work::dot_throw::DotThrowService;
use akra_services::application::service::akra_work::hand_over::{
    HandOver, HandOverError, HandOverService,
};
use akra_services::application::service::akra_work::host::AkraWorkHost;
use akra_services::application::service::akra_work::look::*;
use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const START: i64 = 1_798_510_000_000;
const MINUTE: i64 = 60_000;
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const NEW_HEAD: &str = "dddddddddddddddddddddddddddddddddddddddd";
const MERGE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const BASE: &str = "ffffffffffffffffffffffffffffffffffffffff";
const ATTEMPT: &str = "a-1/codex";
const REPOSITORY: &str = "sample/booking";

use GithubRequiredCheckStatus::{Failed, Passed, Pending};

fn pull(head: &str) -> PullRef {
    PullRef {
        repository_id: "repo-sample-1".into(),
        number: 50,
        head_sha: head.into(),
    }
}

fn observed(head: &str, check: GithubRequiredCheckStatus) -> GithubPullRequestObservation {
    let sha = GithubCommitSha::new(head);
    GithubPullRequestObservation {
        pull_request: GithubPullRequest {
            repository_id: "repo-sample-1".into(),
            number: 50,
            url: "https://github.com/sample/booking/pull/50".into(),
            base_branch: "dev".into(),
            head_repository_id: Some("repo-sample-1".into()),
            head_branch: "work/42".into(),
            head_sha: sha.clone(),
            opened_at: DateTime::from_timestamp_millis(START + MINUTE).unwrap(),
        },
        state: State::Open,
        merge_sha: None,
        body: None,
        draft: Some(false),
        mergeable_state: "clean".into(),
        base_sha: Some(GithubCommitSha::new(BASE)),
        can_push: Some(true),
        test_merge: None,
        changed_files: Ok(vec![]),
        required_checks: Ok(GithubRequiredChecks {
            sha,
            checks: vec![GithubRequiredCheck {
                name: "CI".into(),
                status: check,
            }],
        }),
    }
}

type DuringRead = Box<dyn FnOnce() + Send>;

/// kernel 과 GitHub 이다. 없는 답은 읽지 못한 것이다.
#[derive(Default)]
struct Outside {
    kernel: Mutex<Option<KernelWork>>,
    pull: Mutex<Option<GithubPullRequestObservation>>,
    during_read: Mutex<Option<DuringRead>>,
    during_kernel_read: Mutex<Option<DuringRead>>,
    hand_overs: AtomicUsize,
    kernel_reads: AtomicUsize,
    pull_reads: AtomicUsize,
}

impl AkraWorkKernelPort for Outside {
    fn hand_over(&self, _: AkraWorkHandOver<'_>) -> HandOverOutcome {
        self.hand_overs.fetch_add(1, SeqCst);
        HandOverOutcome::Accepted
    }
    fn look(&self, _: &WorkRepository, attempt_id: &str) -> Result<KernelWork> {
        assert_eq!(attempt_id, ATTEMPT);
        self.kernel_reads.fetch_add(1, SeqCst);
        if let Some(write) = self.during_kernel_read.lock().unwrap().take() {
            write();
        }
        match self.kernel.lock().unwrap().clone() {
            Some(work) => Ok(work),
            None => bail!("the kernel did not answer"),
        }
    }
}

impl GithubPullRequestPort for Outside {
    fn find_opened_since(
        &self,
        _: &str,
        _: DateTime<Utc>,
    ) -> Result<GithubPullRequestListing, GithubPrValidationError> {
        panic!("the kernel names the pull request")
    }
    fn read(
        &self,
        target: &GithubPullRequestTarget,
    ) -> Result<GithubPullRequestObservation, GithubPrValidationError> {
        assert_eq!(*target, GithubPullRequestTarget::new(REPOSITORY, 50));
        self.pull_reads.fetch_add(1, SeqCst);
        if let Some(write) = self.during_read.lock().unwrap().take() {
            write();
        }
        let pull = self.pull.lock().unwrap().clone();
        pull.ok_or_else(|| GithubPrValidationError::retryable("no answer"))
    }
    fn merge(
        &self,
        _: &GithubPullRequestMergeRequest,
    ) -> Result<GithubPullRequestMergeOutcome, GithubPrValidationError> {
        panic!("an observation does not merge")
    }
}

struct Settings;

impl EngineSettingsPort for Settings {
    fn load(&self) -> EngineSettings {
        EngineSettings::default()
    }
    fn save(&self, _: &EngineSettings) -> Result<()> {
        unreachable!()
    }
}

/// Codex 의 시도를 보는 동안 dot 은 부르지 않는다.
struct NoDots;

impl DotsPort for NoDots {
    fn list_dots(&self) -> Result<Vec<DotSummary>> {
        unreachable!()
    }
    fn room_messages(&self, _: &str) -> Result<DotRoomMessages> {
        unreachable!()
    }
    fn watch_room(&self, _: &str, _: DotLiveListener) -> Result<Box<dyn Send>> {
        unreachable!()
    }
    fn send_room_message(&self, _: &str, _: &str) -> Result<()> {
        unreachable!()
    }
    fn send_room_request(&self, _: &str, _: &str, _: &str, _: &str) -> Result<DotSendReceipt> {
        unreachable!()
    }
    fn room_messages_after(&self, _: &str, _: &str) -> Result<DotMessagePage> {
        unreachable!()
    }
    fn activity_topics(&self, _: &str, _: Option<&str>) -> Result<DotActivityTopicPage> {
        unreachable!()
    }
    fn activity_items(&self, _: &str, _: &str) -> Result<Vec<DotActivityItem>> {
        unreachable!()
    }
}

struct World {
    home: std::path::PathBuf,
    ledger: Arc<SqliteAkraWorkStore>,
    outside: Arc<Outside>,
    clock: Arc<AtomicI64>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl World {
    /// `c-write` 를 Codex 의 시도가 만들고 있고, kernel 은 PR #50 을 열었다.
    fn new() -> Self {
        let home = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("codex-look-{:x}", rand::random::<u64>()));
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/akra_work_contract_v1.json")).unwrap();
        let mut work: Work = serde_json::from_value(
            fixture["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
        )
        .unwrap();
        work.version = 0;
        work.project = REPOSITORY.into();
        work.chunks[1].attempt_id = Some(ATTEMPT.into());
        let attempt = Attempt {
            id: ATTEMPT.into(),
            work_id: "w-1".into(),
            chunk_id: Some("c-write".into()),
            role: Role::Build,
            engine: Engine::Codex,
            model: None,
            revision: work.chunks[1].revision,
            started_at: START,
            state: AttemptState::Thrown,
            throw: None,
            candidates: vec![],
            granted_projects: None,
            model_failure: None,
            linked: None,
            findings: vec![],
            observation: None,
        };
        let ledger = Arc::new(SqliteAkraWorkStore::open(&home).unwrap());
        let change = WorkChange {
            attempts: &[attempt],
            ..WorkChange::default()
        };
        ledger.save(&mut work, change).unwrap();
        let outside = Outside::default();
        *outside.kernel.lock().unwrap() = Some(KernelWork::Pull(pull(HEAD)));
        Self {
            home,
            ledger,
            outside: Arc::new(outside),
            clock: Arc::new(AtomicI64::new(START + 5 * MINUTE)),
        }
    }

    /// 부를 때마다 새로 만든다: 다시 켜진 것과 같다.
    fn service(&self) -> (Arc<DotThrowService>, LookService) {
        let now = |clock: &Arc<AtomicI64>| {
            let clock = clock.clone();
            Box::new(move || clock.load(SeqCst)) as Box<dyn Fn() -> i64 + Send + Sync>
        };
        let dots = Arc::new(NoDots);
        let throws = Arc::new(DotThrowService::new(
            self.ledger.clone(),
            Arc::new(Settings),
            dots.clone(),
            Box::new(|| None),
            now(&self.clock),
        ));
        let github = self.outside.clone();
        let look = LookService::new(
            self.ledger.clone(),
            dots,
            Box::new(move |_| Ok(github.clone())),
            throws.clone(),
            Box::new(|| None),
            now(&self.clock),
        );
        (throws, look)
    }

    fn look(&self, wake: LookWake) -> Result<Option<Receipt>> {
        let look = self.service().1;
        look.with_codex(Arc::new(Settings), self.outside.clone())
            .look("w-1", ATTEMPT, REPOSITORY, wake)
    }

    /// PR 이 이어질 때까지 순환이 부르는 것이다.
    fn cycle_looks(&self) -> Result<HandOver, HandOverError> {
        let service = HandOverService {
            cancel: &std::sync::atomic::AtomicBool::new(false),
            ledger: self.ledger.as_ref(),
            settings: &Settings,
            kernel: self.outside.as_ref(),
            dots: &self.service().0,
        };
        service.look("w-1", "c-write", self.clock.load(SeqCst))
    }

    fn host(&self, codex: bool) -> Arc<AkraWorkHost> {
        let (throws, mut look) = self.service();
        if codex {
            look = look.with_codex(Arc::new(Settings), self.outside.clone());
        }
        let clock = self.clock.clone();
        AkraWorkHost::new(
            self.ledger.clone(),
            throws,
            look,
            Box::new(|_| bail!("nothing is thrown")),
            Box::new(move || clock.load(SeqCst)),
            None,
        )
    }

    fn github_has(&self, pull: GithubPullRequestObservation) {
        *self.outside.pull.lock().unwrap() = Some(pull);
    }

    fn pass_minutes(&self, minutes: i64) {
        self.clock.fetch_add(minutes * MINUTE, SeqCst);
    }

    fn attempt(&self) -> Attempt {
        let attempts = self.ledger.attempts(Some("w-1")).unwrap();
        attempts.into_iter().find(|it| it.id == ATTEMPT).unwrap()
    }

    fn receipts(&self) -> Vec<Receipt> {
        self.ledger.receipts("w-1").unwrap()
    }

    fn next_deadline(&self) -> Option<i64> {
        next_deadline(&self.attempt(), 0).map(|at| (at - self.clock.load(SeqCst)) / MINUTE)
    }

    /// 시도와 조각이 함께 가리키는 커밋이다.
    fn head(&self) -> String {
        let linked = self.attempt().linked.unwrap();
        let work = self.ledger.work("w-1").unwrap().unwrap();
        assert_eq!(work.chunks[1].pull.as_ref(), Some(&linked.pull));
        assert_eq!(linked.linked_by, LinkedBy::Delivery);
        linked.pull.head_sha
    }
}

#[test]
fn each_state_of_the_pull_request_is_written_once() {
    let on_pull = || ReceiptTarget::Pull { pull: pull(HEAD) };
    let with = |edit: fn(&mut GithubPullRequestObservation)| {
        let mut pull = observed(HEAD, Passed);
        edit(&mut pull);
        pull
    };
    let merged = with(|it| {
        it.state = State::Merged;
        it.merge_sha = Some(GithubCommitSha::new(MERGE));
    });
    let cases = [
        (observed(HEAD, Pending), ReceiptResult::Pending, on_pull()),
        (observed(HEAD, Passed), ReceiptResult::Done, on_pull()),
        (observed(HEAD, Failed), ReceiptResult::Fix, on_pull()),
        (
            with(|it| it.required_checks = Err(GithubPrValidationError::retryable("no answer"))),
            ReceiptResult::Uncertain,
            on_pull(),
        ),
        (
            with(|it| it.state = State::Closed),
            ReceiptResult::Person,
            on_pull(),
        ),
        // 합친 커밋은 순환이 적는다.
        (merged.clone(), ReceiptResult::Pending, on_pull()),
        // 다른 브랜치에 합친 것은 이 일의 개발 브랜치에 없다.
        (
            GithubPullRequestObservation {
                pull_request: GithubPullRequest {
                    base_branch: "release".into(),
                    ..merged.pull_request.clone()
                },
                ..merged
            },
            ReceiptResult::Person,
            on_pull(),
        ),
    ];
    for (pull, result, target) in cases {
        let world = World::new();
        world.github_has(pull);
        let receipt = world.look(LookWake::Person).unwrap().unwrap();
        assert_eq!((receipt.result, &receipt.target), (result, &Some(target)));
        assert_eq!(world.head(), HEAD);
        let state = if result == ReceiptResult::Done {
            AttemptState::Passed
        } else {
            AttemptState::Looking
        };
        assert_eq!(world.attempt().state, state, "{}", receipt.line);

        // 같은 것을 다시 보면 더 적지 않는다. 이은 뒤에는 kernel 에 묻지 않는다.
        assert_eq!(world.look(LookWake::Person).unwrap(), None);
        assert_eq!(world.receipts(), [receipt]);
        assert_eq!(world.outside.kernel_reads.load(SeqCst), 1);
        assert_eq!(world.outside.pull_reads.load(SeqCst), 2);
    }
}

#[test]
fn a_new_commit_is_followed_with_new_deadlines() {
    let world = World::new();
    world.github_has(observed(HEAD, Pending));
    world.look(LookWake::Deadline).unwrap().unwrap();
    assert_eq!(world.next_deadline(), Some(5));
    world.pass_minutes(5);
    assert_eq!(world.look(LookWake::Deadline).unwrap(), None);
    assert_eq!(world.next_deadline(), Some(5));
    assert_eq!(world.look(LookWake::Deadline).unwrap(), None);
    assert_eq!(world.outside.pull_reads.load(SeqCst), 2, "not due");

    world.pass_minutes(5);
    world.github_has(observed(HEAD, Passed));
    world.look(LookWake::Deadline).unwrap().unwrap();
    assert_eq!(world.attempt().state, AttemptState::Passed);

    world.github_has(observed(NEW_HEAD, Pending));
    let receipt = world.look(LookWake::Person).unwrap().unwrap();
    let target = ReceiptTarget::Pull {
        pull: pull(NEW_HEAD),
    };
    assert_eq!(receipt.target, Some(target));
    assert_eq!(world.head(), NEW_HEAD);
    assert_eq!(world.attempt().state, AttemptState::Looking);
    assert_eq!(world.next_deadline(), Some(5));
    assert_eq!(world.receipts().len(), 3);
}

#[test]
fn a_read_that_fails_is_not_a_failure_of_the_work() {
    let world = World::new();
    *world.outside.kernel.lock().unwrap() = None;
    assert!(world.look(LookWake::Deadline).is_err());
    assert_eq!(world.attempt().state, AttemptState::Thrown);

    *world.outside.kernel.lock().unwrap() = Some(KernelWork::Pull(pull(HEAD)));
    assert!(world.look(LookWake::Deadline).is_err());
    assert_eq!(world.head(), HEAD);
    // 같은 번호의 다른 저장소의 PR 은 이 PR 을 읽은 것이 아니다.
    let mut other = observed(NEW_HEAD, Failed);
    other.pull_request.repository_id = "repo-sample-2".into();
    world.github_has(other);
    assert!(world.look(LookWake::Deadline).is_err());
    assert_eq!(world.head(), HEAD);
    assert_eq!(world.attempt().state, AttemptState::Looking);
    assert_eq!(world.receipts(), []);

    world.github_has(observed(HEAD, Passed));
    let receipt = world.look(LookWake::Deadline).unwrap().unwrap();
    assert_eq!(receipt.result, ReceiptResult::Done);
}

/// 정한 수만 다시 본다. 끝은 장부에서 보이고, 다음 마감은 새로 센다.
#[test]
fn a_deadline_that_stays_unread_ends_with_an_unknown_receipt() {
    let world = World::new();
    *world.outside.kernel.lock().unwrap() = None;
    let state = |world: &World| {
        let state = world.attempt().observation.unwrap();
        (state.deadlines_seen, state.unread_looks)
    };
    for looks in 1..=3 {
        assert!(world.look(LookWake::Deadline).is_err());
        assert!(world.look(LookWake::Person).is_err());
        assert_eq!(state(&world), (0, looks));
    }
    assert_eq!(world.receipts(), []);
    let receipt = world.look(LookWake::Deadline).unwrap().unwrap();
    assert_eq!(receipt.result, ReceiptResult::Uncertain);
    assert_eq!(receipt.target, None);
    assert_eq!(state(&world), (1, 0));
    assert!(world.attempt().state != AttemptState::Failed);

    world.pass_minutes(10);
    assert!(world.look(LookWake::Deadline).is_err());
    *world.outside.kernel.lock().unwrap() = Some(KernelWork::Pull(pull(HEAD)));
    world.github_has(observed(HEAD, Passed));
    let receipt = world.look(LookWake::Deadline).unwrap().unwrap();
    assert_eq!(receipt.result, ReceiptResult::Done);
    assert_eq!(state(&world), (0, 0));
}

/// 순환은 kernel 을 5분마다 읽어 PR 을 잇기만 한다. 마감을 다 쓴 뒤에 이은 PR 도 바로 보고 영수증을 적는다: 그것이 있어야
/// 검토나 고치기로 간다.
#[test]
fn a_pull_request_that_the_cycle_links_gets_its_receipt_at_once() {
    for (checks, result) in [
        (Passed, ReceiptResult::Done),
        (Failed, ReceiptResult::Fix),
        (Pending, ReceiptResult::Pending),
    ] {
        let world = World::new();
        *world.outside.kernel.lock().unwrap() = Some(KernelWork::Running);
        world.pass_minutes(70);
        assert_eq!(world.look(LookWake::Deadline).unwrap(), None);
        assert_eq!(world.next_deadline(), None);

        *world.outside.kernel.lock().unwrap() = Some(KernelWork::Pull(pull(HEAD)));
        assert!(matches!(world.cycle_looks(), Ok(HandOver::Going(it)) if it.linked.is_some()));
        assert_eq!(world.head(), HEAD);
        assert_eq!(world.receipts(), []);

        world.github_has(observed(HEAD, checks));
        let receipt = world.look(LookWake::Deadline).unwrap().unwrap();
        assert_eq!(receipt.result, result);
        assert_eq!(
            receipt.target,
            Some(ReceiptTarget::Pull { pull: pull(HEAD) })
        );
        assert_eq!(world.receipts(), [receipt]);
        assert_eq!(world.next_deadline(), Some(5));
    }
}

/// 읽지 못한 영수증이 앞에 있어도 순환은 실패한 까닭을 받는다.
#[test]
fn a_failure_after_an_unknown_receipt_is_still_a_failure() {
    let world = World::new();
    *world.outside.kernel.lock().unwrap() = None;
    for _ in 0..3 {
        assert!(world.look(LookWake::Deadline).is_err());
    }
    world.look(LookWake::Deadline).unwrap().unwrap();
    let failed = KernelWork::Failed(HandedWorkFailure::RunFailed);
    *world.outside.kernel.lock().unwrap() = Some(failed);
    for _ in 0..2 {
        assert!(matches!(
            world.cycle_looks(),
            Ok(HandOver::Failed(receipt)) if receipt.result == ReceiptResult::Failed
        ));
    }
}

#[test]
fn a_run_without_a_pull_request_waits_or_ends() {
    let world = World::new();
    for work in [KernelWork::Waiting, KernelWork::Running] {
        *world.outside.kernel.lock().unwrap() = Some(work);
        assert_eq!(world.look(LookWake::Deadline).unwrap(), None);
        assert_eq!(world.next_deadline(), Some(5));
        world.pass_minutes(5);
    }
    assert_eq!(world.receipts(), []);
    assert_eq!(world.attempt().state, AttemptState::Thrown);

    let failed = KernelWork::Failed(HandedWorkFailure::RunFailed);
    *world.outside.kernel.lock().unwrap() = Some(failed);
    let receipt = world.look(LookWake::Deadline).unwrap().unwrap();
    assert_eq!(receipt.result, ReceiptResult::Failed);
    assert_eq!(world.attempt().state, AttemptState::Failed);
    assert_eq!(world.next_deadline(), None);
    assert_eq!(world.look(LookWake::Person).unwrap(), None);
    assert_eq!(world.receipts(), [receipt]);
    assert_eq!(world.outside.pull_reads.load(SeqCst), 0);
}

/// 기다리는 사이에 잠겨 kernel 이 시작하지 않은 일은 실패가 아니다 (#4704). 보는 것은 적지 않고, 순환이 새 시도로 다시 맡긴다.
#[test]
fn only_the_cycle_prepares_work_again_that_was_locked_while_it_waited() {
    let world = World::new();
    let refused = KernelWork::Failed(HandedWorkFailure::ProjectLocked);
    *world.outside.kernel.lock().unwrap() = Some(refused);
    assert_eq!(world.look(LookWake::Person).unwrap(), None);
    assert_eq!(world.look(LookWake::Deadline).unwrap(), None);
    assert_eq!(world.receipts(), []);
    assert_eq!(world.attempt().state, AttemptState::Thrown);
    assert_eq!(world.outside.hand_overs.load(SeqCst), 0);

    let Ok(HandOver::Going(again)) = world.cycle_looks() else {
        panic!("the cycle hands the work over again");
    };
    assert_ne!(again.id, ATTEMPT);
    assert_eq!(world.attempt().state, AttemptState::Moved);
    assert_eq!(world.outside.hand_overs.load(SeqCst), 1);
    assert_eq!(world.receipts(), []);
}

/// kernel 이 모르는 시도이다. 보는 것은 보내지 않는다. 순환이 부르는 `look` 만 같은 id 로 다시 보낸다.
#[test]
fn only_the_cycle_sends_an_attempt_that_the_kernel_does_not_know() {
    let world = World::new();
    *world.outside.kernel.lock().unwrap() = Some(KernelWork::NotKnown);
    assert!(world.look(LookWake::Person).is_err());
    for _ in 0..3 {
        assert!(world.look(LookWake::Deadline).is_err());
    }
    let receipt = world.look(LookWake::Deadline).unwrap().unwrap();
    assert_eq!(receipt.result, ReceiptResult::Uncertain);
    assert_eq!(world.attempt().state, AttemptState::Thrown);
    assert_eq!(world.outside.hand_overs.load(SeqCst), 0);

    assert!(matches!(world.cycle_looks(), Ok(HandOver::Going(_))));
    assert_eq!(world.outside.hand_overs.load(SeqCst), 1);
}

/// kernel 이 늦게 "모른다" 고 답하는 사이에 사람이 멈췄거나 조각이 다른 시도로 갔다.
#[test]
fn a_late_unknown_never_sends_a_stopped_or_replaced_attempt() {
    for replaced in [false, true] {
        for by_cycle in [false, true] {
            let world = World::new();
            *world.outside.kernel.lock().unwrap() = Some(KernelWork::NotKnown);
            let ledger = world.ledger.clone();
            let mut old = world.attempt();
            *world.outside.during_kernel_read.lock().unwrap() = Some(Box::new(move || {
                let mut work = ledger.work("w-1").unwrap().unwrap();
                if !replaced {
                    work.stage = WorkStage::Stopped;
                    ledger.save(&mut work, WorkChange::default()).unwrap();
                    return;
                }
                let new = Attempt {
                    id: "a-2/codex".into(),
                    ..old.clone()
                };
                work.chunks[1].attempt_id = Some(new.id.clone());
                old.state = AttemptState::Moved;
                let change = WorkChange {
                    attempts: &[old, new],
                    ..WorkChange::default()
                };
                ledger.save(&mut work, change).unwrap();
            }));
            if by_cycle {
                let refused = world.cycle_looks().unwrap_err();
                assert!(matches!(
                    (replaced, refused),
                    (false, HandOverError::WorkEnded) | (true, HandOverError::OtherAttempt)
                ));
            } else {
                // 다음에 볼 때는 지금 시도가 아니므로 보지 않는다.
                assert!(world.look(LookWake::Deadline).is_ok_and(|it| it.is_none()));
            }
            assert_eq!(world.outside.hand_overs.load(SeqCst), 0);
            assert_eq!(world.receipts(), []);
        }
    }
}

/// 새 커밋의 CI 를 읽지 못하면 호스트가 1초, 2초, 4초 뒤에 다시 본다. 새 커밋의 5분은 그 뒤에 센다.
#[tokio::test]
async fn a_new_commit_with_unknown_checks_is_read_again_in_seconds() {
    let world = World::new();
    world.github_has(observed(HEAD, Pending));
    world.look(LookWake::Deadline).unwrap().unwrap();
    world.pass_minutes(5);
    world.github_has(observed(NEW_HEAD, GithubRequiredCheckStatus::Unknown));
    let due = world.clock.load(SeqCst);

    let host = world.host(true);
    host.start_observing();
    for (looks, after) in [(1, 1_000), (2, 3_000), (3, 7_000)] {
        tokio::time::timeout(Duration::from_secs(10), async {
            while world.attempt().observation.unwrap().unread_looks != looks {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(world.head(), NEW_HEAD);
        assert_eq!(next_deadline(&world.attempt(), 0), Some(due));
        if looks == 3 {
            world.github_has(observed(NEW_HEAD, Pending));
        }
        world.clock.store(due + after, SeqCst);
    }
    tokio::time::timeout(Duration::from_secs(10), async {
        while next_deadline(&world.attempt(), 0) != Some(due + 7_000 + 5 * MINUTE) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let results: Vec<_> = world.receipts().iter().map(|it| it.result).collect();
    let (pending, unknown) = (ReceiptResult::Pending, ReceiptResult::Uncertain);
    assert_eq!(results, [pending, unknown, pending]);
    assert_eq!(world.outside.pull_reads.load(SeqCst), 5);
}

#[test]
fn a_chunk_that_moved_during_the_read_is_not_written() {
    let world = World::new();
    world.github_has(observed(NEW_HEAD, Passed));
    let ledger = world.ledger.clone();
    let mut moved = world.attempt();
    *world.outside.during_read.lock().unwrap() = Some(Box::new(move || {
        let mut work = ledger.work("w-1").unwrap().unwrap();
        moved.linked = Some(LinkedPull {
            pull: pull(HEAD),
            linked_by: LinkedBy::Delivery,
        });
        moved.state = AttemptState::Moved;
        let change = WorkChange {
            attempts: &[moved],
            ..WorkChange::default()
        };
        ledger.save(&mut work, change).unwrap();
    }));
    assert_eq!(world.look(LookWake::Deadline).unwrap(), None);
    assert_eq!(world.head(), HEAD);
    assert_eq!(world.receipts(), []);
}

#[tokio::test]
async fn a_restart_looks_once_for_the_deadlines_that_passed() {
    let world = World::new();
    world.pass_minutes(24 * 60);
    world.github_has(observed(HEAD, Passed));
    // kernel 을 잇지 않은 호스트는 Codex 의 시도를 기다리지도 보지도 않는다.
    assert!(!world.host(false).has_pending_work());

    let host = world.host(true);
    assert!(host.has_pending_work());
    host.start_observing();
    tokio::time::timeout(Duration::from_secs(10), async {
        while world.receipts().is_empty() || host.has_pending_work() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    drop(host);

    let host = world.host(true);
    host.start_observing();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(world.receipts().len(), 1);
    assert_eq!(world.outside.pull_reads.load(SeqCst), 1);
}
