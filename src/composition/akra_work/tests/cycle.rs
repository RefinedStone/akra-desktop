//! 호스트가 부르는 순환이다: 실제 `AkraWorkHost` 와 SQLite 장부와 보기, 가짜 dot, kernel, GitHub, 검토 봇이다. 영수증을 손으로
//! 넣지 않는다. 멈춘 시계 (`start_paused`) 로 실제 마감과 예산의 시각을 기다린다.
use std::time::Duration;

use super::*;
use crate::application::port::inbound::akra_work_host_port::WORK_SAY_METHOD;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::port::outbound::akra_work_store_port::WorkChange;
use crate::domain::akra_work::attempt::{Attempt, Receipt};
use crate::domain::akra_work::{Budget, Chunk, ChunkState, Work, WorkStage};

type DuringReview = Box<dyn FnOnce() + Send>;

/// 늘 통과라고 답하는 검토 봇이다.
#[derive(Default)]
pub(super) struct FakeReviewBot {
    calls: AtomicUsize,
    /// 다음 검토를 하는 사이에 일어나는 일이다.
    during: Mutex<Option<DuringReview>>,
    /// dot 의 말을 다음에 읽은 결과이다. 없으면 물음이 없다.
    pub(super) understood: Mutex<Option<Value>>,
    old_codex: Mutex<Option<String>>,
}

impl AkraWorkBotPort for FakeReviewBot {
    fn old_codex(&self) -> Option<String> {
        self.old_codex.lock().unwrap().clone()
    }

    fn read(&self, request: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        if request.data.contains("\"said\"") {
            let done = || json!({"result": "done", "line": "없음", "artifact": {"decisions": []}});
            let understood = self.understood.lock().unwrap().take();
            return Ok(understood.unwrap_or_else(done).to_string());
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(request.data.contains("+new"));
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        Ok(
            json!({"result": "pass", "line": "검토 통과", "artifact": {"findings": []}})
                .to_string(),
        )
    }
}

/// 조각마다 id 와 먼저 끝나야 하는 것이다.
pub(super) fn work(id: &str, chunks: &[(&str, &[&str])]) -> Work {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let mut work: Work = serde_json::from_value(
        fixture["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
    )
    .unwrap();
    let sample = work.chunks[0].clone();
    work.id = id.into();
    work.version = 0;
    work.project = "sample/booking".into();
    work.repository = Some(WorkRepository {
        id: "repo-sample-1".into(),
        workspace: "/work/sample-booking".into(),
        base_branch: "develop".into(),
    });
    work.stage = WorkStage::Doing;
    work.questions.clear();
    work.sheet.clear();
    work.chunks = chunks
        .iter()
        .map(|(id, needs)| Chunk {
            id: (*id).into(),
            title: format!("{id} 을 만든다"),
            task: format!("{id} 의 할 일"),
            needs: needs.iter().map(|id| (*id).into()).collect(),
            state: ChunkState::Waiting,
            note: None,
            attempt_id: None,
            pull: None,
            model: None,
            ..sample.clone()
        })
        .collect();
    work.budget = Budget {
        sends_left: 30,
        until: START + 24 * 60 * MINUTE,
    };
    work
}

/// 조각 없는 시도 하나이다.
pub(super) fn attempt() -> Attempt {
    serde_json::from_value(
        json!({"id": "", "workId": "", "chunkId": null, "role": "plan",
        "engine": "codex", "model": null, "revision": 1, "startedAt": START, "state": "passed",
        "throw": null, "candidates": [], "linked": null, "findings": []}),
    )
    .unwrap()
}

pub(super) fn split_receipt(attempt: &Attempt) -> Receipt {
    serde_json::from_value(
        json!({"attemptId": attempt.id, "result": "ready", "line": "나눔",
        "refs": [], "touches": [], "target": {"kind": "plan", "revision": 1}, "revision": 1}),
    )
    .unwrap()
}

fn pull_ref(number: u64) -> PullRef {
    PullRef {
        repository_id: "repo-sample-1".into(),
        number,
        head_sha: "a".repeat(40),
    }
}

/// 멈춘 시계에서 1초씩 간다.
pub(super) async fn until(what: impl Fn() -> bool) {
    let waiting = async {
        while !what() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let day = Duration::from_secs(24 * 60 * 60);
    tokio::time::timeout(day, waiting).await.unwrap();
}

/// 실제 시계로 기다린다.
pub(super) async fn soon(what: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !what() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

pub(super) async fn minutes(count: u64) {
    tokio::time::sleep(Duration::from_secs(60 * count)).await;
}

impl World {
    /// 순환을 켜고 일을 장부에 둔다. 아직 돌지 않는다.
    pub(super) fn cycling(works: Vec<Work>) -> Self {
        let mut world = Self::new();
        let mut settings = world.settings.load();
        settings.on = vec![Engine::Dot, Engine::Codex];
        world.settings.save(&settings).unwrap();
        for mut work in works {
            world
                .ledger()
                .save(&mut work, WorkChange::default())
                .unwrap();
        }
        world.github.allow_merge.store(true, Ordering::SeqCst);
        world.cycle_on = true;
        world.restart();
        world
    }

    /// 장부의 시계가 멈춘 시계를 따라간다.
    pub(super) fn start(&self) {
        let clock = self.clock.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                clock.fetch_add(1_000, Ordering::SeqCst);
            }
        });
        self.host().start_observing();
    }

    pub(super) async fn reopen(&mut self) {
        self.stop().await;
        self.restart();
        self.host().start_observing();
    }

    pub(super) fn ledger(&self) -> SqliteAkraWorkStore {
        SqliteAkraWorkStore::open(&work_directory(&self.home.0)).unwrap()
    }

    pub(super) fn work_of(&self, id: &str) -> Work {
        self.ledger().work(id).unwrap().unwrap()
    }

    fn questions(&self) -> Vec<String> {
        let questions = self.work_of("w-1").questions;
        questions
            .into_iter()
            .map(|question| question.text)
            .collect()
    }

    pub(super) fn is_done(&self, id: &str) -> bool {
        self.work_of(id).stage == WorkStage::Done
    }

    fn reviews(&self) -> usize {
        self.bot.calls.load(Ordering::SeqCst)
    }

    pub(super) fn merged(&self) -> Vec<(u64, String)> {
        let merges = self.github.merges.lock().unwrap();
        merges
            .iter()
            .map(|merge| {
                assert_eq!(merge.expected_base_branch, "develop");
                (merge.target.number, merge.expected_head_sha.as_str().into())
            })
            .collect()
    }

    /// Akra 가 방에 마지막으로 한 말의 id 와 글이다.
    pub(super) fn last_said(&self) -> (String, String) {
        let room = self.dots.room.lock().unwrap();
        let said = room.iter().rev().find(|message| !message.from_dot);
        let said = said.unwrap();
        (said.id.clone(), said.text.clone())
    }

    /// dot 이 마지막 말에 PR 로 답한다.
    pub(super) fn answer_with(&self, number: u64) {
        self.pull(number);
        self.reply(&format!("#{number}"), &self.last_said().0);
    }

    fn checks(&self, number: u64, status: GithubRequiredCheckStatus) {
        edit_pull(&self.github, number, |pull| {
            pull.required_checks.as_mut().unwrap().checks[0].status = status;
        });
    }

    async fn say(&self) {
        let words = json!({"text": "이어서 해 줘", "workspace": null});
        ask::<Value>(self.host(), WORK_SAY_METHOD, words)
            .await
            .unwrap();
    }

    /// 밖으로 나간 것이 하나도 없다.
    pub(super) fn assert_nothing_went_out(&self) {
        assert_eq!(self.dots.sends(), 0);
        assert_eq!(self.reviews(), 0);
        assert!(self.kernel.jobs.lock().unwrap().is_empty());
        assert!(self.merged().is_empty());
    }
}

fn edit_pull(
    github: &FakeGithub,
    number: u64,
    edit: impl FnOnce(&mut GithubPullRequestObservation),
) {
    let mut pulls = github.pulls.lock().unwrap();
    let pull = pulls
        .iter_mut()
        .find(|pull| pull.pull_request.number == number);
    edit(pull.unwrap());
}

/// 새 커밋이고 그 CI 는 통과했다.
fn push(github: &FakeGithub, number: u64, letter: &str) -> String {
    let sha = letter.repeat(40);
    edit_pull(github, number, |pull| {
        pull.pull_request.head_sha = GithubCommitSha::new(&sha);
        let checks = pull.required_checks.as_mut().unwrap();
        checks.sha = GithubCommitSha::new(&sha);
        checks.checks[0].status = GithubRequiredCheckStatus::Passed;
    });
    sha
}

/// 던지기 → PR → 검토 → 합치기 → 다음 조각 → CI 실패와 고치기 → 전체 검토 → 끝. 사람은 아무 말도 하지 않는다.
#[tokio::test(start_paused = true)]
async fn two_chunks_go_to_the_end_without_a_person_even_when_the_gateway_restarts() {
    for restarts in [false, true] {
        let chunks: &[(&str, &[&str])] = &[("c-1", &[]), ("c-2", &["c-1"])];
        let mut world = World::cycling(vec![work("w-1", chunks)]);
        world.start();
        until(|| world.dots.sends() == 1).await;
        assert!(world.last_said().1.contains("c-1 의 할 일"));
        if restarts {
            world.reopen().await;
        }
        minutes(2).await;
        world.answer_with(41);
        until(|| world.merged().len() == 1).await;
        if restarts {
            world.reopen().await;
        }
        until(|| world.dots.sends() == 2).await;
        assert!(world.last_said().1.contains("c-2 의 할 일"));
        minutes(2).await;
        world.answer_with(42);
        world.checks(42, GithubRequiredCheckStatus::Failed);
        until(|| world.dots.sends() == 3).await;
        assert!(world.last_said().1.contains("PR #42, CI 실패: CI"));
        if restarts {
            world.reopen().await;
        }
        let fixed = push(&world.github, 42, "d");
        until(|| world.is_done("w-1")).await;
        if restarts {
            world.reopen().await;
        }
        minutes(120).await;

        assert_eq!(world.merged(), [(41, "a".repeat(40)), (42, fixed)]);
        assert_eq!(world.reviews(), 3, "조각마다 하나와 전체 하나이다");
        assert_eq!(world.dots.sends(), 3);
        assert!(world.kernel.jobs.lock().unwrap().is_empty());
        assert!(world.questions().is_empty());
        assert!(world.ledger().said(0).unwrap().is_empty());
        assert!(!world.host().has_pending_work());
    }
}

/// 답이 없는 dot 에게서 마지막 마감 뒤에 넘긴다. Codex 가 연 PR 도 실제 보기가 영수증을 적는다.
#[tokio::test(start_paused = true)]
async fn a_silent_dot_loses_the_chunk_to_codex_and_the_work_still_ends() {
    let chunks: &[(&str, &[&str])] = &[("c-1", &[]), ("c-2", &["c-1"])];
    let mut world = World::cycling(vec![work("w-1", chunks)]);
    world.start();
    until(|| world.kernel.jobs.lock().unwrap().len() == 1).await;
    assert!(world.clock.load(Ordering::SeqCst) >= START + 45 * MINUTE);
    assert_eq!(world.dots.sends(), 3, "첫 말, 묻기 하나, 멈추라는 말이다");
    world.reopen().await;
    minutes(7).await;
    world.pull(50);
    world.checks(50, GithubRequiredCheckStatus::Pending);
    *world.kernel.pull.lock().unwrap() = Some(pull_ref(50));
    // 가장 먼 마감보다 오래 걸린 CI 이다.
    minutes(70).await;
    assert_eq!(world.reviews(), 0);
    world.checks(50, GithubRequiredCheckStatus::Passed);
    until(|| world.merged().len() == 1).await;

    until(|| world.dots.sends() == 4).await;
    world.answer_with(42);
    until(|| world.is_done("w-1")).await;
    let head = "a".repeat(40);
    assert_eq!(world.merged(), [(50, head.clone()), (42, head)]);
    assert_eq!(world.kernel.jobs.lock().unwrap().len(), 1);
    assert_eq!(world.reviews(), 3);
    assert!(world.questions().is_empty());
}

/// 보기는 다시 보내지 않는다. 볼 때마다 새 영수증이 없어도 순환을 불러야 넘긴 일이 멈추지 않는다.
#[tokio::test(start_paused = true)]
async fn a_handed_attempt_that_the_kernel_lost_is_sent_again_once_after_a_deadline() {
    let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    let mut settings = world.settings.load();
    settings.on = vec![Engine::Codex];
    world.settings.save(&settings).unwrap();
    world.start();
    until(|| world.kernel.jobs.lock().unwrap().len() == 1).await;
    minutes(1).await;
    // 두 번째에는 영수증이 앞과 같아서 새로 적지 않는다.
    for lost in 1..=2 {
        *world.kernel.known.lock().unwrap() = None;
        minutes(3).await;
        assert_eq!(world.kernel.jobs.lock().unwrap().len(), lost);
        minutes(12).await;
        let jobs = world.kernel.jobs.lock().unwrap().clone();
        assert_eq!(jobs, vec![jobs[0].clone(); lost + 1], "같은 시도이다");
    }
    world.pull(50);
    *world.kernel.pull.lock().unwrap() = Some(pull_ref(50));
    until(|| world.is_done("w-1")).await;
    assert_eq!(world.dots.sends(), 0);
    assert!(world.questions().is_empty());
}

/// 보는 쪽의 마지막 마감이 지난 뒤에 dot 이 커밋을 올렸다. 방의 사건도 없다.
#[tokio::test(start_paused = true)]
async fn a_commit_after_the_last_deadline_is_seen_reviewed_and_merged() {
    for during_review in [false, true] {
        let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
        world.start();
        until(|| world.dots.sends() == 1).await;
        minutes(40).await;
        let first = world.ledger().attempts(Some("w-1")).unwrap()[0].clone();
        world.pull(41);
        world.reply(
            "#41",
            &first.throw.unwrap().messages[0]
                .sent
                .clone()
                .unwrap()
                .message_id,
        );
        let github = world.github.clone();
        if during_review {
            let commit = move || {
                push(&github, 41, "d");
            };
            *world.bot.during.lock().unwrap() = Some(Box::new(commit));
        } else {
            world.checks(41, GithubRequiredCheckStatus::Pending);
            minutes(20).await;
            assert_eq!(world.reviews(), 0);
            push(&github, 41, "d");
        }
        until(|| world.is_done("w-1")).await;
        assert_eq!(world.merged(), [(41, "d".repeat(40))]);
        assert_eq!(world.reviews(), if during_review { 3 } else { 2 });
        assert!(world.questions().is_empty());
        assert!(world.kernel.jobs.lock().unwrap().is_empty());
    }
}

/// 볼 때마다 기한을 새로 세면 끝나지 않는 CI 를 말없이 계속 기다린다.
#[tokio::test(start_paused = true)]
async fn a_check_that_never_ends_is_told_45_minutes_after_its_commit_was_seen() {
    let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    world.start();
    until(|| world.dots.sends() == 1).await;
    world.answer_with(41);
    world.checks(41, GithubRequiredCheckStatus::Pending);
    // 첫 마감 (5분) 에 보고 나서 dot 이 새 커밋을 올렸다. 셋째 마감 (45분) 에 그것을 처음 본다.
    minutes(20).await;
    push(&world.github, 41, "d");
    world.checks(41, GithubRequiredCheckStatus::Pending);
    until(|| !world.questions().is_empty()).await;
    let minute = (world.clock.load(Ordering::SeqCst) - START) / MINUTE;
    assert!((90..=95).contains(&minute), "{minute}");
    assert!(world.questions()[0].contains("결과를 확인하지 못했습니다"));
    assert_eq!(world.reviews(), 0);
}

/// 앞의 조각은 사람을 기다린다. 뒤의 조각은 이미 다 되었고 깨울 사건이 없다.
#[tokio::test(start_paused = true)]
async fn a_question_about_one_chunk_does_not_stop_an_independent_one() {
    let mut world = World::cycling(vec![work("w-1", &[("c-1", &[]), ("c-2", &[])])]);
    world.start();
    for (sends, number) in [(1, 41), (2, 42)] {
        until(|| world.dots.sends() == sends).await;
        world.answer_with(number);
    }
    edit_pull(&world.github, 41, |pull| {
        pull.changed_files.as_mut().unwrap()[0].path = ".github/workflows/ci.yml".into();
    });
    world.cycle_on = false;
    world.reopen().await;
    let passed = |attempt: &Attempt| attempt.state == AttemptState::Passed;
    until(|| world.ledger().attempts(None).unwrap().iter().all(passed)).await;
    assert_eq!(world.reviews(), 0);
    world.cycle_on = true;
    world.reopen().await;
    minutes(5).await;
    assert_eq!(world.merged(), [(42, "a".repeat(40))]);
    assert_eq!(world.questions().len(), 1);
    assert!(world.questions()[0].contains("PR #41: CI 설정과 관련된 파일 경로가 있습니다"));
}

/// 닫지 않으면 열린 던지기의 세 자리 가운데 하나를 계속 쓴다.
#[tokio::test(start_paused = true)]
async fn a_stopped_work_gives_its_place_back_without_github() {
    let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    world.start();
    until(|| world.dots.sends() == 1).await;
    minutes(1).await;
    world.github_down.store(true, Ordering::SeqCst);
    let mut stopped = world.work_of("w-1");
    stopped.stage = WorkStage::Stopped;
    let ledger = world.ledger();
    ledger.save(&mut stopped, WorkChange::default()).unwrap();
    world.say().await;
    minutes(1).await;
    let state = ledger.attempts(Some("w-1")).unwrap()[0].state;
    assert_eq!(state, AttemptState::Dropped);
    assert!(world.questions().is_empty());
}

/// 아직 시도가 없는 일은 보는 쪽도, 사람의 말도 깨우지 않는다.
#[tokio::test(start_paused = true)]
async fn a_ledger_that_cannot_be_read_at_the_start_is_read_again() {
    let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    // 열린 장부의 파일은 Windows 에서 옮길 수 없다. 모르는 판의 장부도 읽지 못한다.
    let file = work_directory(&world.home.0).join("akra-work.db");
    let ledger = rusqlite::Connection::open(file).unwrap();
    let version = ledger.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0));
    let version = version.unwrap();
    let mark = |version| ledger.pragma_update(None, "user_version", version);
    mark(version + 1).unwrap();
    world.start();
    tokio::time::sleep(Duration::from_secs(90)).await;
    assert_eq!(world.dots.sends(), 0);
    mark(version).unwrap();
    minutes(4).await;
    assert_eq!(world.dots.sends(), 1);
}

/// 꺼져 있는 동안 끝난 예산은 켜질 때 적는다. 그래서 이 시각은 유휴 종료를 막지 않는다.
#[tokio::test(start_paused = true)]
async fn a_budget_that_ended_while_the_gateway_was_off_is_told_at_the_start() {
    let mut short = work("w-1", &[("c-1", &[])]);
    short.budget.until = START + 60 * MINUTE;
    let mut world = World::cycling(vec![short]);
    world.repository_changed.store(true, Ordering::SeqCst);
    world.start();
    until(|| !world.questions().is_empty()).await;
    minutes(1).await;
    assert!(!world.host().has_pending_work());
    world.stop().await;
    minutes(120).await;
    world.restart();
    world.host().start_observing();
    until(|| {
        world
            .questions()
            .iter()
            .any(|it| it.contains("시간이 끝나"))
    })
    .await;
    world.assert_nothing_went_out();
}

#[tokio::test(start_paused = true)]
async fn the_end_of_the_budget_is_told_at_its_time() {
    let mut short = work("w-1", &[("c-1", &[])]);
    short.budget.until = START + 30 * MINUTE;
    let world = World::cycling(vec![short]);
    world.start();
    until(|| !world.questions().is_empty()).await;
    // 이 시각에는 보는 쪽의 마감이 없다.
    let late = world.clock.load(Ordering::SeqCst) - (START + 30 * MINUTE);
    assert!((0..10_000).contains(&late), "{late}");
    minutes(120).await;
    assert_eq!(world.questions().len(), 1);
    assert!(world.kernel.jobs.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_cycle_that_is_off_calls_nothing() {
    let mut world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    assert!(!cycle_enabled(&world.home.0), "기본은 꺼짐이다");
    std::fs::write(work_directory(&world.home.0).join("cycle-enabled"), "").unwrap();
    assert!(cycle_enabled(&world.home.0));

    world.cycle_on = false;
    world.restart();
    let before = world.work_of("w-1");
    world.start();
    world.say().await;
    minutes(180).await;
    world.assert_nothing_went_out();
    assert_eq!(world.work_of("w-1"), before);
    assert!(!world.host().has_pending_work());
}

/// 검토할 봇을 부를 수 없으면 새로 만들지도 않는다. 사람에게 실패를 묻지 않고, 올린 뒤의 말이 이어 한다.
#[tokio::test(start_paused = true)]
async fn a_cycle_waits_for_a_newer_codex_without_a_failure() {
    let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    *world.bot.old_codex.lock().unwrap() = Some("0.144.0".into());
    let before = world.work_of("w-1");
    world.start();
    minutes(60).await;
    world.assert_nothing_went_out();
    assert_eq!(world.work_of("w-1"), before);

    *world.bot.old_codex.lock().unwrap() = None;
    world.say().await;
    until(|| world.dots.sends() == 1).await;
}

/// 듣는 봇이다. 답하지 못하고 센다.
#[derive(Default)]
struct OfflineEar(AtomicUsize);

impl AkraWorkBotPort for OfflineEar {
    fn read(&self, _: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        bail!("offline")
    }
}

/// 말은 듣기와 순환을 모두 깨운다. 읽지 못한 설정은 모두 꺼짐이므로 어느 쪽도 밖으로 부르지 않는다. 듣기는 실제 스레드이므로
/// 시계를 멈추지 않는다.
#[tokio::test]
async fn speech_wakes_the_listener_and_the_cycle_unless_the_settings_are_unreadable() {
    let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    let file = work_directory(&world.home.0).join("engine-settings.db");
    let saved = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"corrupt").unwrap();
    let ear = Arc::new(OfflineEar::default());
    world.host().start_observing();
    world
        .host()
        .start_listening(ear.clone(), world.settings.clone());
    world.say().await;
    soon(|| !world.questions().is_empty()).await;
    soon(|| !world.host().has_pending_work()).await;
    world.assert_nothing_went_out();
    assert_eq!(ear.0.load(Ordering::SeqCst), 0);

    std::fs::write(&file, saved).unwrap();
    world.say().await;
    soon(|| ear.0.load(Ordering::SeqCst) == 1 && world.dots.sends() == 1).await;
}

#[tokio::test(start_paused = true)]
async fn a_work_that_a_person_threw_is_only_observed() {
    let world = World::cycling(Vec::new());
    world.start();
    world.throw("w-1").await.unwrap();
    world.answer_with(41);
    minutes(180).await;
    let thrown = world.throws().await.remove(0);
    assert_eq!(thrown.attempt.state, AttemptState::Passed);
    assert_eq!(thrown.receipts.last().unwrap().result, ReceiptResult::Done);
    assert_eq!(world.dots.sends(), 1);
    assert_eq!(world.reviews(), 0);
    assert!(world.merged().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_changed_folder_or_account_stops_the_throw_and_the_merge() {
    for kind in 0..4 {
        for during_review in [false, true] {
            let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
            let changed = [
                &world.repository_changed,
                &world.branch_changed,
                &world.workspace_changed,
                &world.account_changed,
            ][kind]
                .clone();
            if during_review {
                let changed = changed.clone();
                let change = move || changed.store(true, Ordering::SeqCst);
                *world.bot.during.lock().unwrap() = Some(Box::new(change));
            } else if kind == 3 {
                // 던지기 전에는 계정을 정하지 않는다.
                continue;
            } else {
                changed.store(true, Ordering::SeqCst);
            }
            world.start();
            if during_review {
                until(|| world.dots.sends() == 1).await;
                world.answer_with(41);
            }
            until(|| !world.questions().is_empty()).await;
            minutes(120).await;
            assert!(world.questions()[0].contains("바뀌어 멈췄습니다"));
            assert!(world.merged().is_empty());
            if !during_review {
                world.assert_nothing_went_out();
                continue;
            }
            // 되돌리고 말하면 같은 검토로 잇는다.
            changed.store(false, Ordering::SeqCst);
            world.say().await;
            until(|| world.is_done("w-1")).await;
            assert_eq!(world.reviews(), 2);
            assert_eq!(world.merged().len(), 1);
            assert!(world.questions().is_empty());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_cannot_be_read_is_tried_a_few_times_and_told_once() {
    let world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    world.repository_down.store(true, Ordering::SeqCst);
    world.start();
    until(|| !world.questions().is_empty()).await;
    assert!(world.questions()[0].contains("읽지 못해"));
    minutes(10 * 60).await;
    assert_eq!(world.questions().len(), 1);
    assert_eq!(world.repository_reads.load(Ordering::SeqCst), 13);
    assert!(!world.host().has_pending_work());
    world.assert_nothing_went_out();

    world.repository_down.store(false, Ordering::SeqCst);
    world.say().await;
    until(|| world.dots.sends() == 1 && world.questions().is_empty()).await;
}

#[tokio::test(start_paused = true)]
async fn an_unknown_merge_is_not_sent_again_after_a_restart() {
    let mut world = World::cycling(vec![work("w-1", &[("c-1", &[])])]);
    *world.github.merge_outcome.lock().unwrap() = Some(GithubPullRequestMergeOutcome::Unknown);
    world.start();
    until(|| world.dots.sends() == 1).await;
    world.answer_with(41);
    until(|| world.merged().len() == 1).await;
    world.reopen().await;
    until(|| !world.questions().is_empty()).await;
    assert_eq!(world.merged().len(), 1);
    assert_eq!(world.reviews(), 1);

    // 실제로는 합쳐졌다.
    edit_pull(&world.github, 41, |pull| {
        pull.state = GithubPrMergeState::Merged;
        pull.merge_sha = Some(GithubCommitSha::new("e".repeat(40)));
    });
    world.say().await;
    until(|| world.is_done("w-1")).await;
    assert_eq!(world.merged().len(), 1);
}

/// 실제 시계이다: 검토 하나가 답하지 않는 동안 멈춘 시계는 가지 않는다.
#[tokio::test]
async fn a_long_review_blocks_neither_the_looks_nor_another_work() {
    let works = vec![work("w-1", &[("c-1", &[])]), work("w-2", &[("d-1", &[])])];
    let world = World::cycling(works);
    let (answer, answered) = std::sync::mpsc::channel::<()>();
    let wait = move || {
        let _ = answered.recv_timeout(Duration::from_secs(30));
    };
    *world.bot.during.lock().unwrap() = Some(Box::new(wait));
    world.host().start_observing();
    for (sends, number) in [(1, 41), (2, 42)] {
        soon(|| world.dots.sends() == sends).await;
        world.answer_with(number);
        world.clock.fetch_add(MINUTE, Ordering::SeqCst);
        world.say().await;
    }
    world.wait_for_watch().await;
    let mut live = DotLiveState::connected("room-1");
    live.finished_turn_started_at = Some(world.clock.load(Ordering::SeqCst));
    world.live(live);
    let done = || {
        let ids = ["w-1", "w-2"].into_iter();
        ids.filter(|id| world.is_done(id)).count()
    };
    soon(|| done() == 1).await;
    // 도는 일을 다시 불러도 검토는 하나이다.
    world.say().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(world.reviews(), 3);
    assert!(world.host().has_pending_work());
    answer.send(()).unwrap();
    soon(|| done() == 2).await;
    assert_eq!(world.reviews(), 4);
    assert_eq!(world.merged().len(), 2);
}
