//! 가짜 kernel 과 가짜 dot, 실제 SQLite 장부로 넘기기를 시험한다. 실제 계정과 kernel 은 부르지 않는다.
use akra_domain::domain::akra_work::attempt::*;
use akra_domain::domain::akra_work::engine::{Engine, EngineSettings};
use akra_domain::domain::akra_work::{ChunkState, Said, Work, WorkRepository, WorkStage};
use akra_domain::domain::handed_work::HandedWorkFailure;
use akra_outbound::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use akra_ports::application::port::outbound::akra_work_kernel_port::*;
use akra_ports::application::port::outbound::akra_work_store_port::*;
use akra_ports::application::port::outbound::dots_port::*;
use akra_services::application::service::akra_work::dot_throw::DotThrowService;
use akra_services::application::service::akra_work::hand_over::*;
use anyhow::{Result, bail};
use serde_json::Value;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

const NOW: i64 = 1_798_510_000_000;
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const CODEX_ID: &str = "a-dot/codex";

fn pull(number: u64, head: &str) -> PullRef {
    PullRef {
        repository_id: "repo-sample-1".into(),
        number,
        head_sha: head.into(),
    }
}

/// 다음 저장 앞에 다른 쓰기가 끼어들 수 있는 실제 장부이다.
struct Ledger {
    db: SqliteAkraWorkStore,
    other_write: AtomicBool,
}

impl AkraWorkStorePort for Ledger {
    fn say(&self, said: &Said) -> Result<u64, AkraWorkStoreError> {
        self.db.say(said)
    }
    fn said(&self, after: u64) -> Result<Vec<Said>, AkraWorkStoreError> {
        self.db.said(after)
    }
    fn works(&self) -> Result<Vec<Work>, AkraWorkStoreError> {
        self.db.works()
    }
    fn work(&self, id: &str) -> Result<Option<Work>, AkraWorkStoreError> {
        self.db.work(id)
    }
    fn attempts(&self, work_id: Option<&str>) -> Result<Vec<Attempt>, AkraWorkStoreError> {
        self.db.attempts(work_id)
    }
    fn receipts(&self, work_id: &str) -> Result<Vec<Receipt>, AkraWorkStoreError> {
        self.db.receipts(work_id)
    }
    fn save(&self, work: &mut Work, change: WorkChange<'_>) -> Result<(), AkraWorkStoreError> {
        if self.other_write.swap(false, SeqCst) {
            let mut other = self.db.work("w-1")?.unwrap();
            other.goal = "다른 쓰기".into();
            self.db.save(&mut other, WorkChange::default())?;
        }
        self.db.save(work, change)
    }
}

struct Settings(Mutex<EngineSettings>);

impl EngineSettingsPort for Settings {
    fn load(&self) -> EngineSettings {
        self.0.lock().unwrap().clone()
    }
    fn save(&self, _: &EngineSettings) -> Result<()> {
        unreachable!()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Job {
    id: String,
    title: String,
    task: String,
    start: Option<String>,
}

#[derive(Clone, Copy)]
enum OnCall {
    Accept,
    Refuse,
    /// 받지 않았고, 답도 없다.
    Lose,
    CrashBefore,
    CrashAfter,
}

struct Kernel {
    on_call: Mutex<OnCall>,
    calls: Mutex<Vec<String>>,
    /// 시도 id 마다 하나이다.
    jobs: Mutex<Vec<Job>>,
    /// 받은 작업의 지금이다. 없으면 읽지 못한다.
    work: Mutex<Option<KernelWork>>,
}

impl AkraWorkKernelPort for Kernel {
    fn hand_over(&self, request: AkraWorkHandOver<'_>) -> HandOverOutcome {
        assert_eq!(request.repository.base_branch, "dev");
        self.calls.lock().unwrap().push(request.attempt_id.into());
        let on_call = *self.on_call.lock().unwrap();
        match on_call {
            OnCall::Refuse => {
                return HandOverOutcome::Refused {
                    reason: "base_branch_mismatch".into(),
                    message: "another branch".into(),
                };
            }
            OnCall::Lose => {
                return HandOverOutcome::Unknown {
                    detail: "no answer".into(),
                };
            }
            OnCall::CrashBefore => resume_unwind(Box::new("crash")),
            OnCall::Accept | OnCall::CrashAfter => {}
        }
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.iter().all(|job| job.id != request.attempt_id) {
            jobs.push(Job {
                id: request.attempt_id.into(),
                title: request.title.into(),
                task: request.task.into(),
                start: request.start_commit_sha.map(str::to_owned),
            });
        }
        drop(jobs);
        if matches!(on_call, OnCall::CrashAfter) {
            resume_unwind(Box::new("crash"));
        }
        HandOverOutcome::Accepted
    }

    fn look(&self, _: &WorkRepository, attempt_id: &str) -> Result<KernelWork> {
        let Some(work) = self.work.lock().unwrap().clone() else {
            bail!("the kernel did not answer");
        };
        let known = self.jobs.lock().unwrap().iter().any(|j| j.id == attempt_id);
        Ok(if known { work } else { KernelWork::NotKnown })
    }
}

#[derive(Default)]
struct Dots(Mutex<Vec<String>>);

impl DotsPort for Dots {
    fn list_dots(&self) -> Result<Vec<DotSummary>> {
        unreachable!()
    }
    fn room_messages(&self, _: &str) -> Result<DotRoomMessages> {
        bail!("the room is not read in this test")
    }
    fn watch_room(&self, _: &str, _: DotLiveListener) -> Result<Box<dyn Send>> {
        unreachable!()
    }
    fn send_room_message(&self, _: &str, _: &str) -> Result<()> {
        unreachable!()
    }
    fn send_room_request(&self, _: &str, text: &str, _: &str, _: &str) -> Result<DotSendReceipt> {
        self.0.lock().unwrap().push(text.into());
        Ok(DotSendReceipt {
            message_id: "msg-stop".into(),
            request_id_echoed: true,
            created_at: None,
        })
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
    ledger: Arc<Ledger>,
    settings: Arc<Settings>,
    kernel: Kernel,
    dots: Arc<Dots>,
    clock: Arc<AtomicI64>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl World {
    /// `c-write` 를 dot 의 열린 시도 `a-dot` 이 만들고 있다. `c-show` 는 시도가 없다.
    fn new(edit: impl FnOnce(&mut Work, &mut Attempt)) -> Self {
        let home = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("hand-over-{:x}", rand::random::<u64>()));
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/akra_work_contract_v1.json")).unwrap();
        let mut work: Work = serde_json::from_value(
            fixture["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
        )
        .unwrap();
        work.version = 0;
        work.chunks[1].attempt_id = Some("a-dot".into());
        let mut dot: Attempt =
            serde_json::from_value(fixture["ledger"]["attempts"][2].clone()).unwrap();
        dot.id = "a-dot".into();
        dot.work_id = "w-1".into();
        dot.chunk_id = Some("c-write".into());
        dot.role = Role::Build;
        dot.candidates = vec![Candidate {
            pull: pull(77, &"e".repeat(40)),
            base_branch: "dev".into(),
            from_fork: true,
            opened_at: NOW - 5,
            seen_at: NOW - 4,
        }];
        dot.linked = Some(LinkedPull {
            pull: pull(42, HEAD),
            linked_by: LinkedBy::Reply,
        });
        edit(&mut work, &mut dot);
        let ledger = Ledger {
            db: SqliteAkraWorkStore::open(&home).unwrap(),
            other_write: AtomicBool::new(false),
        };
        let change = WorkChange {
            attempts: &[dot],
            ..WorkChange::default()
        };
        ledger.save(&mut work, change).unwrap();
        Self {
            home,
            ledger: Arc::new(ledger),
            settings: Arc::new(Settings(Mutex::new(EngineSettings {
                on: vec![Engine::Dot, Engine::Codex],
                dot_id: Some("dot-1".into()),
                plan: None,
            }))),
            kernel: Kernel {
                on_call: Mutex::new(OnCall::Accept),
                calls: Mutex::default(),
                jobs: Mutex::default(),
                work: Mutex::new(Some(KernelWork::Running)),
            },
            dots: Arc::default(),
            clock: Arc::new(AtomicI64::new(NOW)),
        }
    }

    /// 부를 때마다 service 를 새로 만든다: 다시 켜진 것과 같다.
    fn with<T>(&self, call: impl FnOnce(&HandOverService<'_>) -> T) -> T {
        let clock = self.clock.clone();
        let dots = DotThrowService::new(
            self.ledger.clone(),
            self.settings.clone(),
            self.dots.clone(),
            Box::new(|| Some("sample-account-digest".into())),
            Box::new(move || clock.load(SeqCst)),
        );
        call(&HandOverService {
            ledger: &*self.ledger,
            settings: &*self.settings,
            kernel: &self.kernel,
            dots: &dots,
        })
    }

    fn start(&self, chunk: &str) -> Result<HandOver, HandOverError> {
        self.with(|service| service.start("w-1", chunk, NOW))
    }

    fn look(&self, chunk: &str) -> Result<HandOver, HandOverError> {
        self.with(|service| service.look("w-1", chunk))
    }

    fn crash(&self, on_call: OnCall) {
        self.on_call(on_call);
        assert!(catch_unwind(AssertUnwindSafe(|| self.start("c-write"))).is_err());
        self.on_call(OnCall::Accept);
    }

    fn on_call(&self, on_call: OnCall) {
        *self.kernel.on_call.lock().unwrap() = on_call;
    }

    fn kernel_has(&self, work: KernelWork) {
        *self.kernel.work.lock().unwrap() = Some(work);
    }

    fn turn_on(&self, on: &[Engine]) {
        self.settings.0.lock().unwrap().on = on.to_vec();
    }

    fn work(&self) -> Work {
        self.ledger.work("w-1").unwrap().unwrap()
    }

    fn attempt(&self, id: &str) -> Attempt {
        self.attempts().into_iter().find(|a| a.id == id).unwrap()
    }

    fn attempts(&self) -> Vec<Attempt> {
        self.ledger.attempts(None).unwrap()
    }

    fn jobs(&self) -> Vec<Job> {
        self.kernel.jobs.lock().unwrap().clone()
    }

    fn calls(&self) -> usize {
        self.kernel.calls.lock().unwrap().len()
    }

    fn told(&self) -> usize {
        self.dots.0.lock().unwrap().len()
    }
}

fn going(handed: Result<HandOver, HandOverError>) -> Attempt {
    match handed.unwrap() {
        HandOver::Going(attempt) => attempt,
        other => panic!("{other:?}"),
    }
}

fn failed(handed: Result<HandOver, HandOverError>) -> Receipt {
    match handed.unwrap() {
        HandOver::Failed(receipt) => receipt,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_open_dot_attempt_moves_to_one_codex_attempt_at_the_linked_head() {
    let world = World::new(|_, _| {});
    let before = world.work();
    let attempt = going(world.start("c-write"));

    assert_eq!(attempt.id, CODEX_ID);
    assert_eq!(attempt.state, AttemptState::Thrown);
    assert_eq!((attempt.engine, attempt.role), (Engine::Codex, Role::Build));
    assert_eq!(attempt.revision, before.chunks[1].revision);
    assert_eq!(attempt, world.attempt(CODEX_ID));
    let dot = world.attempt("a-dot");
    assert_eq!(dot.state, AttemptState::Moved);
    assert_eq!(dot.linked.unwrap().pull, pull(42, HEAD));
    let work = world.work();
    assert_eq!(work.chunks[1].attempt_id.as_deref(), Some(CODEX_ID));
    assert_eq!(work.chunks[1].pull, None);
    assert_eq!(work.chunks[1].state, ChunkState::Building);
    assert_eq!(work.budget.sends_left, before.budget.sends_left - 1);

    let jobs = world.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].title, before.chunks[1].title);
    assert_eq!(jobs[0].start.as_deref(), Some(HEAD));
    for part in [
        "체험을 마친 사람이 후기를 쓰는 화면을 만든다",
        "- 누가 쓰나: 체험을 마친 사람만\n",
        "- 별점: 넣지 않음 (잠긴 결정: ",
        "예약을 취소한 사람도 쓸 수 있어서 고칩니다",
    ] {
        assert!(jobs[0].task.contains(part), "{part} / {}", jobs[0].task);
    }
    assert!(!jobs[0].task.contains("받지 않음"), "지킬 결정만 넣는다");

    // 다시 불러도 그대로이다.
    assert_eq!(going(world.start("c-write")), attempt);
    assert_eq!((world.calls(), world.attempts().len()), (1, 2));
}

#[test]
fn a_candidate_is_never_the_start_commit() {
    let world = World::new(|_, dot| dot.linked = None);
    going(world.start("c-write"));
    assert_eq!(world.attempt("a-dot").candidates.len(), 1);
    assert_eq!(world.jobs()[0].start, None);
    assert!(!world.jobs()[0].task.contains("앞의 시도"));
}

#[test]
fn a_chunk_without_a_dot_ends_as_a_linked_pull_by_codex_alone() {
    let world = World::new(|_, _| {});
    world.turn_on(&[Engine::Codex]);
    let started = going(world.start("c-show"));
    assert_eq!(started.id, "c-show/1/codex");
    assert_eq!(world.jobs()[0].start, None);

    // 읽지 못하거나 아직 도는 것은 아무것도 바꾸지 않는다.
    let work = world.work();
    *world.kernel.work.lock().unwrap() = None;
    assert!(matches!(
        world.look("c-show"),
        Err(HandOverError::Kernel(_))
    ));
    for running in [KernelWork::Waiting, KernelWork::Running] {
        world.kernel_has(running);
        assert_eq!(going(world.look("c-show")), started);
    }
    assert_eq!(world.work(), work);

    for head in [HEAD, &"c".repeat(40)] {
        world.kernel_has(KernelWork::Pull(pull(50, head)));
        let linked = going(world.look("c-show"));
        assert_eq!(linked.state, AttemptState::Looking);
        assert_eq!(
            linked.linked,
            Some(LinkedPull {
                pull: pull(50, head),
                linked_by: LinkedBy::Delivery
            })
        );
        assert_eq!(world.work().chunks[2].pull, Some(pull(50, head)));
    }
    let work = world.work();
    going(world.look("c-show"));
    assert_eq!(world.work(), work, "같은 PR 은 다시 적지 않는다");
    assert_eq!(world.ledger.receipts("w-1").unwrap(), []);
    assert_eq!(world.told(), 0);
    assert_eq!(world.attempt("a-dot").state, AttemptState::Looking);
}

#[test]
fn a_dot_that_was_not_reached_is_replaced_and_not_told_to_stop() {
    let world = World::new(|_, dot| {
        dot.state = AttemptState::Failed;
        dot.linked = None;
        dot.throw.as_mut().unwrap().messages[0].sent = None;
    });
    assert_eq!(going(world.start("c-write")).id, CODEX_ID);
    assert_eq!(world.attempt("a-dot").state, AttemptState::Failed);
    assert_eq!(world.told(), 0);

    // 보낸 뒤에 닫힌 시도는 넘기지 않는다.
    for state in [
        AttemptState::Failed,
        AttemptState::Moved,
        AttemptState::Dropped,
    ] {
        let world = World::new(|_, dot| dot.state = state);
        let refused = world.start("c-write");
        assert!(matches!(refused, Err(HandOverError::OtherAttempt)));
        assert_eq!((world.calls(), world.attempts().len()), (0, 1));
    }
}

#[test]
fn a_changed_decision_hands_the_same_chunk_over_again() {
    let world = World::new(|_, _| {});
    let mut old = going(world.start("c-show"));
    let mut work = world.work();
    // `listen` 의 `retire_chunks` 가 하는 것과 같다.
    old.state = AttemptState::Dropped;
    work.chunks[2].state = ChunkState::Waiting;
    work.chunks[2].attempt_id = None;
    work.chunks[2].revision = 3;
    let change = WorkChange {
        attempts: &[old],
        ..WorkChange::default()
    };
    world.ledger.save(&mut work, change).unwrap();

    assert_eq!(going(world.start("c-show")).id, "c-show/3/codex");
    assert_eq!(world.jobs().len(), 2);
}

#[test]
fn a_crash_on_either_side_of_the_kernel_call_makes_one_job() {
    for crash in [OnCall::CrashBefore, OnCall::CrashAfter] {
        let world = World::new(|_, _| {});
        let budget = world.work().budget.sends_left;
        world.crash(crash);
        assert_eq!(world.attempt(CODEX_ID).state, AttemptState::Sending);
        assert_eq!(world.attempt("a-dot").state, AttemptState::Moved);

        let attempt = going(world.start("c-write"));
        assert_eq!(attempt.state, AttemptState::Thrown);
        let jobs = world.jobs();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].start.as_deref(), Some(HEAD), "다시 보내도 같은 곳");
        assert_eq!(world.attempts().len(), 2);
        assert_eq!(world.work().budget.sends_left, budget - 1);
    }
}

#[test]
fn an_unknown_answer_resends_the_same_id_until_the_kernel_accepts() {
    let world = World::new(|work, _| work.budget.sends_left = 1);
    world.on_call(OnCall::Lose);
    let unknown = HandOver::Unknown {
        detail: "no answer".into(),
    };
    assert_eq!(world.start("c-write").unwrap(), unknown);
    assert_eq!(world.look("c-write").unwrap(), unknown);
    assert_eq!(world.attempt(CODEX_ID).state, AttemptState::Sending);

    world.on_call(OnCall::Accept);
    let accepted = going(world.look("c-write"));
    assert_eq!(accepted.state, AttemptState::Thrown);
    assert_eq!(*world.kernel.calls.lock().unwrap(), [CODEX_ID; 3]);
    assert_eq!((world.jobs().len(), world.attempts().len()), (1, 2));
    assert_eq!(world.work().budget.sends_left, 0);
    assert_eq!(world.ledger.receipts("w-1").unwrap(), []);
}

#[test]
fn a_refusal_and_a_failed_run_close_the_attempt_with_one_receipt() {
    let refused = World::new(|_, _| {});
    refused.on_call(OnCall::Refuse);
    let receipt = failed(refused.start("c-write"));
    assert!(receipt.line.contains("base_branch_mismatch"));
    assert_eq!(failed(refused.start("c-write")), receipt);
    assert_eq!(refused.calls(), 1);

    let ran = World::new(|_, _| {});
    going(ran.start("c-write"));
    ran.kernel_has(KernelWork::Failed(HandedWorkFailure::NoPullRequest));
    let lost = failed(ran.look("c-write"));
    assert_eq!(failed(ran.look("c-write")), lost);

    for (world, receipt) in [(refused, receipt), (ran, lost)] {
        assert_eq!(receipt.result, ReceiptResult::Failed);
        assert_eq!(receipt.touches, ["c-write"]);
        assert_eq!(world.attempt(CODEX_ID).state, AttemptState::Failed);
        assert_eq!(world.ledger.receipts("w-1").unwrap(), [receipt]);
    }
}

#[test]
fn a_refused_hand_over_writes_nothing_and_calls_nobody() {
    type Edit = fn(&mut Work, &mut Attempt);
    type Expected = fn(&HandOverError) -> bool;
    let cases: [(Edit, Expected); 9] = [
        (
            |w, _| w.repository = None,
            |e| matches!(e, HandOverError::Missing("repository")),
        ),
        (
            |w, _| w.budget.sends_left = 0,
            |e| matches!(e, HandOverError::BudgetSpent),
        ),
        (
            |w, _| w.budget.until = NOW,
            |e| matches!(e, HandOverError::BudgetSpent),
        ),
        (
            |w, _| w.stage = WorkStage::Stopped,
            |e| matches!(e, HandOverError::WorkEnded),
        ),
        (
            |w, _| w.stage = WorkStage::Done,
            |e| matches!(e, HandOverError::WorkEnded),
        ),
        (
            |w, _| w.chunks[1].state = ChunkState::Merged,
            |e| matches!(e, HandOverError::WorkEnded),
        ),
        (
            |w, _| w.chunks[1].state = ChunkState::Dropped,
            |e| matches!(e, HandOverError::WorkEnded),
        ),
        (
            |w, _| w.decisions[0].answer = None,
            |e| matches!(e, HandOverError::Undecided),
        ),
        (
            |w, _| w.chunks[1].title = "별점 없이 쓰는 화면".into(),
            |e| matches!(e, HandOverError::LockedTitle),
        ),
    ];
    for (index, (edit, expected)) in cases.into_iter().enumerate() {
        let world = World::new(edit);
        let before = (world.work(), world.attempts());
        assert!(expected(&world.start("c-write").unwrap_err()), "{index}");
        assert_eq!((world.work(), world.attempts()), before, "{index}");
        assert_eq!((world.calls(), world.told()), (0, 0), "{index}");
    }
}

#[test]
fn codex_off_stops_a_new_hand_over_and_a_resend() {
    let world = World::new(|_, _| {});
    world.turn_on(&[Engine::Dot]);
    let before = (world.work(), world.attempts());
    let off = |handed| matches!(handed, Err(HandOverError::CodexOff));
    assert!(off(world.start("c-write")));
    assert_eq!((world.work(), world.attempts()), before);

    world.turn_on(&[Engine::Dot, Engine::Codex]);
    world.on_call(OnCall::Lose);
    world.start("c-write").unwrap();
    world.turn_on(&[Engine::Dot]);
    assert!(off(world.start("c-write")) && off(world.look("c-write")));
    assert_eq!(world.calls(), 1);
    assert_eq!(world.attempt(CODEX_ID).state, AttemptState::Sending);
}

#[test]
fn another_write_in_between_is_read_again_and_kept() {
    let world = World::new(|_, _| {});
    let budget = world.work().budget.sends_left;
    world.ledger.other_write.store(true, SeqCst);
    going(world.start("c-write"));
    world.kernel_has(KernelWork::Pull(pull(50, HEAD)));
    assert_eq!(world.work().goal, "다른 쓰기");
    assert_eq!(world.work().budget.sends_left, budget - 1);

    let mut work = world.work();
    work.goal = "앞의 글".into();
    world.ledger.save(&mut work, WorkChange::default()).unwrap();
    world.ledger.other_write.store(true, SeqCst);
    going(world.look("c-write"));
    let work = world.work();
    assert_eq!(work.goal, "다른 쓰기");
    assert_eq!(work.chunks[1].pull, Some(pull(50, HEAD)));
    assert_eq!((world.jobs().len(), world.attempts().len()), (1, 2));
}

#[test]
fn a_late_result_of_the_dot_changes_neither_the_chunk_nor_the_codex_attempt() {
    let world = World::new(|_, _| {});
    going(world.start("c-write"));
    world.kernel_has(KernelWork::Pull(pull(50, HEAD)));
    let codex = going(world.look("c-write"));
    let chunk = world.work().chunks[1].clone();

    let late = pull(42, &"f".repeat(40));
    let mut relinked = world.attempt("a-dot");
    relinked.linked.as_mut().unwrap().pull = late.clone();
    let mut reopened = world.attempt("a-dot");
    reopened.state = AttemptState::Looking;
    for changed in [relinked, reopened] {
        let mut work = world.work();
        work.chunks[1].pull = Some(late.clone());
        let change = WorkChange {
            attempts: &[changed],
            ..WorkChange::default()
        };
        let refused = world.ledger.save(&mut work, change);
        assert!(matches!(refused, Err(AkraWorkStoreError::AttemptClosed)));
    }

    // 늦은 후보는 기록만 된다.
    let mut dot = world.attempt("a-dot");
    dot.candidates.push(Candidate {
        pull: late,
        ..dot.candidates[0].clone()
    });
    let change = WorkChange {
        attempts: std::slice::from_ref(&dot),
        ..WorkChange::default()
    };
    world.ledger.save(&mut world.work(), change).unwrap();
    assert_eq!(going(world.look("c-write")), codex);
    assert_eq!(going(world.start("c-write")), codex);
    assert_eq!(world.work().chunks[1], chunk);
    assert_eq!(world.attempt("a-dot"), dot);
    assert_eq!(world.jobs().len(), 1);
}

#[test]
fn the_dot_is_told_to_stop_once_and_a_refusal_does_not_stop_codex() {
    let world = World::new(|_, dot| {
        let sent = &mut dot.throw.as_mut().unwrap().messages[0].sent;
        sent.as_mut().unwrap().at = NOW - 10;
    });
    assert_eq!(going(world.start("c-write")).state, AttemptState::Thrown);
    assert_eq!(world.told(), 0, "앞의 말에서 1분이 지나지 않았다");

    world.clock.fetch_add(60_000, SeqCst);
    for _ in 0..2 {
        going(world.look("c-write"));
        going(world.start("c-write"));
        world.clock.fetch_add(60_000, SeqCst);
    }
    assert_eq!(world.told(), 1);
    assert!(world.dots.0.lock().unwrap()[0].contains("그만하셔도 됩니다"));
    assert_eq!(world.jobs().len(), 1);
}
