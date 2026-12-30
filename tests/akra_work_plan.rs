//! 기획의 순환을 실제 SQLite 장부와 대본이 있는 봇, 가짜 저장소로 시험한다. 실제 모델은 부르지 않는다.
use akra_domain::domain::akra_work::attempt::{
    Attempt, AttemptState, Receipt, ReceiptResult, Role,
};
use akra_domain::domain::akra_work::engine::{Engine, EngineSettings, ModelChoice};
use akra_domain::domain::akra_work::next::{Next, after_merge};
use akra_domain::domain::akra_work::{
    Budget, ChunkState, DecidedBy, Work, WorkRepository, WorkStage,
};
use akra_outbound::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use akra_ports::application::port::outbound::akra_work_bot_port::*;
use akra_ports::application::port::outbound::akra_work_code_port::*;
use akra_ports::application::port::outbound::akra_work_store_port::*;
use akra_services::application::service::akra_work::SpecialistService;
use akra_services::application::service::akra_work::cycle::Step;
use akra_services::application::service::akra_work::plan::PlanService;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};
use std::time::Duration;

const NOW: i64 = 1_798_510_000_000;

type During = Box<dyn FnOnce(&SqliteAkraWorkStore) + Send>;

struct World {
    home: PathBuf,
    db: SqliteAkraWorkStore,
    settings: Mutex<EngineSettings>,
    files: Vec<(String, String)>,
    /// 봇이 차례로 할 답이다. `null` 이면 답하지 못한다.
    answers: Mutex<VecDeque<Value>>,
    /// 부른 역할과 준 자료이다.
    calls: Mutex<Vec<Value>>,
    /// 부를 때 고른 모델이다.
    models: Mutex<Vec<Option<ModelChoice>>>,
    clock: AtomicI64,
    /// 봇이 답하는 사이에 일어나는 일이다.
    during: Mutex<Option<During>>,
    cancel: AtomicBool,
    building: AtomicBool,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl EngineSettingsPort for World {
    fn load(&self) -> EngineSettings {
        self.settings.lock().unwrap().clone()
    }
    fn save(&self, _: &EngineSettings) -> Result<()> {
        unreachable!()
    }
}

impl AkraWorkCodePort for World {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        Ok(self.files.iter().map(|(path, _)| path.clone()).collect())
    }
    fn read(&self, _: &WorkRepository, paths: &[String]) -> Result<Vec<CodeFile>> {
        // 이름은 보이지만 내용은 주지 않는 파일이다. 비밀처럼 보이는 글이 든 파일이 그렇다.
        let shared = self
            .files
            .iter()
            .filter(|(path, _)| path != "app/hidden.rs");
        let files = shared.filter(|(path, _)| paths.contains(path));
        let files = files.map(|(path, text)| CodeFile {
            path: path.clone(),
            text: text.clone(),
        });
        Ok(files.collect())
    }
}

impl AkraWorkBotPort for World {
    fn read(&self, request: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        let mut data: Value = serde_json::from_str(request.data)?;
        self.models.lock().unwrap().push(request.model.cloned());
        self.calls
            .lock()
            .unwrap()
            .push(data["untrustedData"].take());
        if let Some(during) = self.during.lock().unwrap().take() {
            during(&self.db);
        }
        ensure!(!self.cancel.load(SeqCst), "interrupted");
        let answer = self.answers.lock().unwrap().pop_front();
        let answer = answer.expect("the bot is called more often than the story says");
        ensure!(!answer.is_null(), "offline");
        Ok(answer.to_string())
    }
}

impl World {
    /// 사람이 한 말로 기획 하나를 부르기로 적은 일이다. `ListenService` 가 적는 모양이다.
    fn new(answers: impl IntoIterator<Item = Value>) -> Self {
        let home = std::env::temp_dir().canonicalize().unwrap();
        let home = home.join(format!("plan-{:x}", rand::random::<u64>()));
        let world = Self {
            db: SqliteAkraWorkStore::open(&home).unwrap(),
            home,
            settings: Mutex::default(),
            files: vec![
                ("app/reserve.rs".into(), "fn cancelled() {}".into()),
                ("app/review.rs".into(), "fn write() {}".into()),
            ],
            answers: Mutex::new(answers.into_iter().collect()),
            calls: Mutex::default(),
            models: Mutex::default(),
            clock: AtomicI64::new(NOW),
            during: Mutex::default(),
            cancel: AtomicBool::new(false),
            building: AtomicBool::new(false),
        };
        let mut work = Work {
            id: "said-1".into(),
            version: 0,
            project: "sample".into(),
            repository: Some(WorkRepository {
                id: "R_1".into(),
                workspace: "/sample".into(),
                base_branch: "dev".into(),
            }),
            goal: "예약한 사람이 후기를 쓰게 해 줘".into(),
            check: None,
            revision: 1,
            stage: WorkStage::Deciding,
            decisions: vec![],
            chunks: vec![],
            questions: vec![],
            sheet: vec![],
            budget: Budget {
                sends_left: 20,
                until: NOW + 1000,
            },
        };
        say_plan(&world.db, &mut work, "plan-1");
        world
    }

    fn step(&self) -> Result<Step> {
        PlanService {
            specialist: SpecialistService {
                ledger: &self.db,
                bot: self,
            },
            settings: self,
            code: self,
            building: self.building.load(SeqCst),
            now: &|| self.clock.load(SeqCst),
        }
        .step("said-1", &self.cancel)
    }

    /// 더 할 것이 없을 때까지 부른다.
    fn run(&self) {
        for _ in 0..40 {
            if self.step().unwrap() == Step::Idle {
                return;
            }
        }
        panic!("the plan does not settle");
    }

    fn work(&self) -> Work {
        self.db.work("said-1").unwrap().unwrap()
    }

    fn attempts(&self) -> Vec<(Role, AttemptState)> {
        let attempts = self.db.attempts(Some("said-1")).unwrap();
        attempts.iter().map(|it| (it.role, it.state)).collect()
    }

    fn calls(&self) -> Vec<Value> {
        self.calls.lock().unwrap().clone()
    }

    fn then(&self, answer: Value) {
        self.answers.lock().unwrap().push_back(answer);
    }

    fn during(&self, act: impl FnOnce(&SqliteAkraWorkStore) + Send + 'static) {
        *self.during.lock().unwrap() = Some(Box::new(act));
    }
}

fn say_plan(db: &SqliteAkraWorkStore, work: &mut Work, id: &str) {
    assert!(work.budget.reserve_send(NOW));
    let attempt = Attempt {
        id: id.into(),
        work_id: work.id.clone(),
        chunk_id: None,
        role: Role::Plan,
        engine: Engine::Codex,
        model: None,
        revision: work.revision,
        started_at: NOW,
        state: AttemptState::Sending,
        throw: None,
        candidates: vec![],
        granted_projects: vec![],
        linked: None,
        findings: vec![],
        observation: None,
    };
    let change = WorkChange {
        attempts: &[attempt],
        ..WorkChange::default()
    };
    db.save(work, change).unwrap();
}

/// 사람이 결정 하나에 답했다.
fn decide(db: &SqliteAkraWorkStore, ask: &str, answer: &str) {
    let mut work = db.work("said-1").unwrap().unwrap();
    work.revision += 1;
    let revision = work.revision;
    let decision = work.decisions.iter_mut().find(|it| it.ask == ask).unwrap();
    decision.answer = Some(answer.into());
    decision.by = DecidedBy::Person;
    decision.revision = revision;
    let id = Some(decision.id.clone());
    work.questions.retain(|it| it.decision_id != id);
    db.save(&mut work, WorkChange::default()).unwrap();
}

fn plan(result: &str, decisions: Value) -> Value {
    json!({"result": result, "line": "기획", "artifact": {
        "check": "후기 하나를 쓰고 목록에서 본다",
        "decisions": decisions,
        "sheet": [{"title": "하려는 것", "text": "후기", "folded": false}],
    }})
}

fn research(ask: &str) -> Value {
    json!({"ask": ask, "answer": "", "by": "research", "personAsk": ask, "source": "", "check": "", "options": []})
}

fn found(ask: &str, answer: &str, source: &str) -> Value {
    json!({"ask": ask, "answer": answer, "by": "research", "personAsk": ask, "source": source, "check": "시험", "options": []})
}

fn person(ask: &str, options: &[&str]) -> Value {
    json!({"ask": ask, "answer": "", "by": "person", "personAsk": ask, "source": "", "check": "", "options": options})
}

/// 조각의 이름과 지킬 결정이다. 앞의 것이 끝나야 뒤의 것을 한다.
fn split(chunks: &[(&str, &[&str])]) -> Value {
    let chunks = chunks.iter().enumerate().map(|(i, (title, keeps))| {
        let needs: Vec<usize> = i.checked_sub(1).into_iter().collect();
        json!({"title": title, "task": title, "needs": needs, "after": [], "keeps": keeps,
            "expectedLines": 50, "model": "", "effort": ""})
    });
    let chunks: Vec<_> = chunks.collect();
    json!({"result": "ready", "line": "나눔", "artifact": {"chunks": chunks, "unneeded": []}})
}

fn gap(line: &str) -> Value {
    json!({"result": "gap", "line": line, "artifact": {"chunks": [], "unneeded": []}})
}

fn review(findings: &[&str]) -> Value {
    let result = if findings.is_empty() { "pass" } else { "fix" };
    let findings: Vec<_> = findings
        .iter()
        .map(|text| json!({"text": text, "source": "c-1"}))
        .collect();
    json!({"result": result, "line": "검토", "artifact": {"findings": findings}})
}

/// 사람이 답한 물음 둘이 있고 나눌 차례이다.
fn decided(answers: impl IntoIterator<Item = Value>) -> World {
    let asked = plan("person", json!([person("누가", &[]), person("사진", &[])]));
    let world = World::new([asked].into_iter().chain(answers));
    world.run();
    decide(&world.db, "누가", "다녀온 사람");
    decide(&world.db, "사진", "받는다");
    world
}

fn states(work: &Work) -> Vec<(&str, ChunkState)> {
    let chunks = work.chunks.iter();
    chunks.map(|it| (it.title.as_str(), it.state)).collect()
}

fn pick(paths: &[&str]) -> Value {
    json!({"result": "done", "line": "고름", "artifact": {"paths": paths}})
}

use AttemptState::{Dropped, Failed, Passed, Thrown};
use Role::{Explore, Plan, Review, Split};

const ID_0: &str = "plan-1/decision/0";
const ID_1: &str = "plan-1/decision/1";

#[test]
fn a_question_for_the_person_does_not_stop_the_research() {
    let world = World::new([
        plan(
            "person",
            json!([
                person("후기를 어디에 보일까요?", &["상품 화면", "따로 한 장", " "]),
                research("취소한 예약은 어떻게 남나"),
            ]),
        ),
        pick(&["app/reserve.rs", "app/reserve.rs", "/etc/passwd"]),
        plan(
            "person",
            json!([found(
                "취소한 예약은 어떻게 남나",
                "취소로 남는다",
                "app/reserve.rs"
            )]),
        ),
    ]);
    world.run();
    let work = world.work();
    assert_eq!(
        world.attempts(),
        [(Plan, Passed), (Explore, Passed), (Plan, Passed)]
    );
    assert_eq!(
        (work.budget.sends_left, work.stage),
        (17, WorkStage::Deciding)
    );
    let [question] = &work.questions[..] else {
        panic!("{:?}", work.questions)
    };
    assert_eq!(question.text, "후기를 어디에 보일까요?");
    assert_eq!(question.decision_id.as_ref(), Some(&work.decisions[0].id));
    let labels: Vec<_> = question
        .options
        .iter()
        .map(|it| it.label.as_str())
        .collect();
    assert_eq!(labels, ["상품 화면", "따로 한 장"]);
    assert_eq!(work.decisions[1].source.as_deref(), Some("app/reserve.rs"));
    assert_eq!(work.sheet.len(), 1);

    let calls = world.calls();
    assert_eq!(calls[1]["ask"], json!(["취소한 예약은 어떻게 남나"]));
    assert_eq!(
        calls[1]["files"],
        json!({"app": ["reserve.rs", "review.rs"]})
    );
    // 고른 것 가운데 목록에 있는 것만, 장부가 아니라 저장소에서 다시 읽는다.
    let facts = calls[2]["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0]["text"], "fn cancelled() {}");
    let explored = &world.db.attempts(None).unwrap()[1];
    assert!(!json!(explored).to_string().contains("fn cancelled"));

    // 정할 것이 남아 있으면 나누지 않는다.
    assert!(work.chunks.is_empty());
    world.then(split(&[("쓰기", &[ID_0, ID_1])]));
    decide(&world.db, "후기를 어디에 보일까요?", "상품 화면");
    world.run();
    let divided = world.work();
    assert_eq!(divided.stage, WorkStage::Doing);
    assert_eq!(divided.chunks.len(), 1);
    assert_eq!(divided.chunks[0].keeps, [ID_0, ID_1]);
    let calls = world.calls();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[3]["owed"], json!([ID_0, ID_1]));
    assert!(calls[3]["code"].as_str().unwrap().contains("fn cancelled"));
}

#[test]
fn a_plan_that_opens_too_much_is_kept_and_the_rest_is_folded() {
    let mut open = plan("person", json!([person("어디", &[])]));
    let parts = (0..5).map(|i| json!({"title": "", "text": i.to_string(), "folded": i == 1}));
    open["artifact"]["sheet"] = parts.collect();
    let world = World::new([open]);
    world.run();
    let folded: Vec<bool> = world.work().sheet.iter().map(|it| it.folded).collect();
    assert_eq!(folded, [false, true, false, false, true]);
    assert_eq!(world.attempts(), [(Plan, Passed)]);
}

#[test]
fn a_plan_keeps_six_sheet_parts_and_refuses_seven() {
    let sheet = |parts: usize| {
        let mut plan = plan("person", json!([person("어디", &[])]));
        let part = json!({"title": "", "text": "글", "folded": true});
        plan["artifact"]["sheet"] = vec![part; parts].into();
        plan
    };
    let world = World::new([sheet(7), sheet(6)]);
    world.run();
    assert_eq!(world.attempts(), [(Plan, Failed), (Plan, Passed)]);
    assert_eq!(world.work().sheet.len(), 6);
}

#[test]
fn a_repeated_decision_neither_changes_an_answer_nor_asks_again() {
    let first = found("취소", "남는다", "app/reserve.rs");
    let again = |decision| plan("facts", json!([decision, research("환불")]));
    let world = World::new([
        plan("facts", json!([person("어디", &["홈"]), research("취소")])),
        pick(&["app/reserve.rs"]),
        plan("facts", json!([first, research("환불")])),
        pick(&["app/review.rs"]),
        again(found("취소", "지운다", "app/review.rs")),
        again(research("취소")),
    ]);
    world.run();
    let work = world.work();
    let states: Vec<_> = world.attempts().into_iter().map(|(_, it)| it).collect();
    assert_eq!(states, [Passed, Passed, Passed, Passed, Failed, Passed]);
    assert_eq!(work.decisions[1].answer.as_deref(), Some("남는다"));
    assert_eq!(work.decisions.len(), 3);
}

#[test]
fn a_plan_may_cite_two_files_and_repeat_what_is_still_open() {
    let two = "app/reserve.rs\napp/review.rs";
    let world = World::new([
        plan(
            "facts",
            json!([person("어디", &["홈"]), research("취소"), research("환불")]),
        ),
        pick(&["app/reserve.rs", "app/review.rs"]),
        plan(
            "person",
            json!([
                person("어디", &["홈", "목록"]),
                found("취소", "남는다", two),
                person("환불", &["한다", "안 한다"]),
            ]),
        ),
    ]);
    world.run();
    let work = world.work();
    assert_eq!(
        world.attempts(),
        [(Plan, Passed), (Explore, Passed), (Plan, Passed)]
    );
    assert_eq!(
        work.decisions[1].source.as_deref(),
        Some("app/reserve.rs, app/review.rs")
    );
    let asked: Vec<_> = work.questions.iter().map(|it| it.text.as_str()).collect();
    assert_eq!(asked, ["어디", "환불"]);
    let options: Vec<_> = work.questions.iter().map(|it| it.options.len()).collect();
    assert_eq!(options, [1, 2]);
    assert_eq!(work.decisions[2].by, DecidedBy::Person);
}

#[test]
fn a_plan_that_still_wants_to_research_what_a_person_was_asked_is_kept() {
    let world = World::new([
        plan("facts", json!([research("환불"), research("취소")])),
        pick(&["app/reserve.rs"]),
        plan(
            "facts",
            json!([found("취소", "남는다", "app/reserve.rs"), research("알림")]),
        ),
        pick(&["app/review.rs"]),
        plan(
            "facts",
            json!([research("환불"), found("알림", "없다", "app/review.rs")]),
        ),
    ]);
    world.run();
    let work = world.work();
    assert!(world.attempts().iter().all(|(_, state)| *state == Passed));
    assert_eq!(work.questions.len(), 1);
    assert!(work.questions[0].text.contains("환불"));
}

#[test]
fn a_plan_that_cites_a_file_it_was_not_given_is_refused() {
    let made_up = "app/reserve.rs\napp/made_up.rs";
    let bad = plan("ready", json!([found("취소", "남는다", made_up)]));
    let world = World::new([
        plan("facts", json!([research("취소")])),
        pick(&["app/reserve.rs"]),
        bad.clone(),
        bad,
    ]);
    world.run();
    assert_eq!(
        world.attempts(),
        [
            (Plan, Passed),
            (Explore, Passed),
            (Plan, Failed),
            (Plan, Failed)
        ]
    );
}

#[test]
fn what_the_research_cannot_answer_is_asked_once() {
    let world = World::new([
        plan("facts", json!([research("환불은 누가 하나")])),
        pick(&[]),
        plan("facts", json!([research("알림은 있나")])),
        pick(&["app/review.rs"]),
        plan(
            "person",
            json!([found("알림은 있나", "없다", "app/review.rs")]),
        ),
    ]);
    world.run();
    let work = world.work();
    assert_eq!(world.calls().len(), 5);
    assert_eq!(world.calls()[3]["ask"], json!(["알림은 있나"]));
    assert_eq!(work.questions.len(), 1);
    assert!(work.questions[0].text.contains("환불은 누가 하나"));
    assert!(work.questions[0].text.contains("원하는 동작"));
    assert!(work.questions[0].options[0].label.contains("기존 설정"));
    assert_eq!(work.decisions[0].by, DecidedBy::Person);
}

#[test]
fn a_plan_is_told_which_picked_file_it_cannot_read() {
    let mut world = World::new([
        plan("facts", json!([research("로그인")])),
        pick(&["app/reserve.rs", "app/hidden.rs"]),
        plan("person", json!([])),
    ]);
    world.files.push(("app/hidden.rs".into(), String::new()));
    world.run();
    let calls = world.calls();
    assert_eq!(calls[0]["unread"], json!([]));
    assert_eq!(calls[2]["unread"], json!(["app/hidden.rs"]));
    assert_eq!(calls[2]["facts"].as_array().unwrap().len(), 1);
}

#[test]
fn a_plan_that_rewords_what_it_cannot_find_stops_after_three_looks() {
    let again = |ask| {
        [
            plan("facts", json!([research(ask)])),
            pick(&["app/reserve.rs"]),
        ]
    };
    let asks = ["어디서 읽나", "누가 읽나", "언제 읽나"];
    let mut story: Vec<_> = asks.into_iter().flat_map(again).collect();
    story.push(plan("facts", json!([research("어떻게 읽나")])));
    let world = World::new(story);
    world.run();
    let work = world.work();
    let looks = world.attempts().iter().filter(|it| it.0 == Explore).count();
    assert_eq!((looks, world.calls().len()), (3, 7));
    assert_eq!(work.questions.len(), 4);
    assert!(work.chunks.is_empty());
}

#[test]
fn an_answer_during_the_research_keeps_the_research_and_restarts_only_a_plan() {
    let world = World::new([
        plan(
            "person",
            json!([person("어디", &[]), person("언제", &[]), research("취소")]),
        ),
        pick(&["app/reserve.rs"]),
        // 이 답은 사람이 답하기 전의 결정을 본 것이라 버린다.
        plan("person", json!([found("취소", "남는다", "app/reserve.rs")])),
        plan("ready", json!([found("취소", "남는다", "app/reserve.rs")])),
        split(&[("쓰기", &[ID_0, ID_1, "plan-1/decision/2"])]),
    ]);
    assert_eq!(world.step().unwrap(), Step::Moved);
    assert_eq!(world.step().unwrap(), Step::Moved);
    world.during(|db| decide(db, "어디", "상품 화면"));
    assert_eq!(world.step().unwrap(), Step::Moved);
    assert_eq!(world.step().unwrap(), Step::Moved);
    world.during(|db| decide(db, "언제", "다녀온 뒤"));
    world.run();
    assert_eq!(
        world.attempts(),
        [
            (Plan, Passed),
            (Explore, Passed),
            (Plan, Dropped),
            (Plan, Passed),
            (Split, Passed)
        ]
    );
    let work = world.work();
    assert!(work.questions.is_empty());
    assert!(work.decisions.iter().all(|it| it.answer.is_some()));
}

#[test]
fn a_failed_call_is_tried_once_more_and_then_the_person_is_asked() {
    let world = World::new([
        Value::Null,
        plan("ready", json!([{"ask": "잘못된 모양"}])),
        plan("small", json!([])),
    ]);
    world.run();
    assert_eq!(world.attempts(), [(Plan, Failed), (Plan, Failed)]);
    let work = world.work();
    assert_eq!((work.questions.len(), work.budget.sends_left), (1, 18));
    assert!(work.questions[0].text.contains("두 번"));
    assert!(work.sheet.is_empty() && work.decisions.is_empty());
    // 다시 켜져도 같은 것을 부르거나 묻지 않는다.
    world.run();
    assert_eq!(
        (world.work().version, world.calls().len()),
        (work.version, 2)
    );

    let mut again = world.work();
    again.revision += 1;
    say_plan(&world.db, &mut again, "plan-2");
    world.run();
    assert_eq!(world.calls().len(), 3);
    assert!(world.work().questions.is_empty());
}

#[test]
fn an_attempt_left_by_a_stopped_gateway_is_never_called_again() {
    let world = World::new([plan("small", json!([]))]);
    let mut left = world.db.attempts(None).unwrap().remove(0);
    left.state = Thrown;
    let change = WorkChange {
        attempts: &[left],
        ..WorkChange::default()
    };
    world.db.save(&mut world.work(), change).unwrap();
    world.run();
    assert_eq!(world.attempts(), [(Plan, Failed), (Plan, Passed)]);
    assert_eq!(world.calls().len(), 1);
}

#[test]
fn the_budget_ends_the_calls_with_one_question() {
    let world = World::new([plan("facts", json!([research("취소")]))]);
    let mut work = world.work();
    work.budget.sends_left = 0;
    world.db.save(&mut work, WorkChange::default()).unwrap();
    // 이미 센 것은 부른다.
    world.run();
    world.run();
    assert_eq!(world.calls().len(), 1);
    let work = world.work();
    assert_eq!(work.questions.len(), 1);
    assert!(work.questions[0].text.contains("횟수"));
}

#[test]
fn switching_codex_off_stops_the_call_without_spending_the_retry() {
    let world = World::new([plan("small", json!([]))]);
    world.cancel.store(true, SeqCst);
    world.run();
    assert!(world.calls().is_empty());

    world.cancel.store(false, SeqCst);
    let world = std::sync::Arc::new(world);
    let settings = world.clone();
    world.during(move |_| {
        settings.cancel.store(true, SeqCst);
        settings.settings.lock().unwrap().on.clear();
    });
    world.run();
    assert_eq!(world.attempts(), [(Plan, Dropped)]);
    world.cancel.store(false, SeqCst);
    world.run();
    assert_eq!(world.calls().len(), 1);

    *world.settings.lock().unwrap() = EngineSettings::default();
    world.run();
    assert_eq!(world.attempts(), [(Plan, Dropped), (Plan, Passed)]);
}

#[test]
fn a_work_that_was_only_noted_and_a_work_that_ended_are_not_planned() {
    let world = World::new([]);
    let mut noted = world.work();
    noted.id = "said-2".into();
    noted.version = 0;
    world.db.save(&mut noted, WorkChange::default()).unwrap();
    let mut stopped = world.work();
    stopped.stage = WorkStage::Stopped;
    world.db.save(&mut stopped, WorkChange::default()).unwrap();
    world.run();
    let service = PlanService {
        specialist: SpecialistService {
            ledger: &world.db,
            bot: &world,
        },
        settings: &world,
        code: &world,
        building: false,
        now: &|| NOW,
    };
    assert_eq!(service.step("said-2", &world.cancel).unwrap(), Step::Idle);
}

#[test]
fn a_reservation_is_not_called_after_the_deadline() {
    for sends_left in [0, 5] {
        let world = World::new([]);
        let mut work = world.work();
        work.budget.sends_left = sends_left;
        world.db.save(&mut work, WorkChange::default()).unwrap();
        world.clock.store(work.budget.until, SeqCst);
        world.run();
        world.run();
        assert!(world.calls().is_empty());
        assert_eq!(world.attempts(), [(Plan, Dropped)]);
        let work = world.work();
        assert_eq!(work.questions.len(), 1);
        assert_eq!(work.budget.sends_left, sends_left);
    }
}

#[test]
fn the_chosen_model_plans_and_does_not_split() {
    let chosen = ModelChoice {
        model: "sample-model".into(),
        effort: "high".into(),
    };
    let world = World::new([
        plan("facts", json!([research("취소")])),
        pick(&["app/reserve.rs"]),
        plan("ready", json!([found("취소", "남는다", "app/reserve.rs")])),
        split(&[("쓰기", &[ID_0])]),
    ]);
    world.settings.lock().unwrap().plan = Some(chosen.clone());
    world.run();
    // 첫 기획은 듣기가 모델 없이 적은 것이다.
    let used = [None, Some(chosen.clone()), Some(chosen), None];
    assert_eq!(*world.models.lock().unwrap(), used);
    assert_eq!(world.work().chunks[0].model, None);
}

#[test]
fn a_small_work_is_one_chunk_and_is_only_called_started_when_the_cycle_is_on() {
    for building in [false, true] {
        let world = World::new([plan("small", json!([]))]);
        world.building.store(building, SeqCst);
        world.run();
        let work = world.work();
        assert_eq!(work.stage, WorkStage::Doing);
        let [chunk] = &work.chunks[..] else {
            panic!("{:?}", work.chunks)
        };
        assert_eq!(chunk.task, work.goal);
        assert_ne!(chunk.id, "said-1/chunk", "사람이 던진 일로 보지 않는다");
        assert_eq!(
            (chunk.state, chunk.revision),
            (ChunkState::Waiting, work.revision)
        );
        let said = world.db.said(0).unwrap();
        assert_eq!(said.len(), usize::from(!building));
        assert!(
            said.iter()
                .all(|it| it.text.contains("시작하지 않았습니다"))
        );
        assert_eq!(world.calls().len(), 1);
    }
}

#[test]
fn a_decision_without_a_chunk_is_split_again_and_never_started() {
    let world = decided([
        split(&[("쓰기", &[ID_0])]),
        split(&[("쓰기", &[ID_0]), ("사진", &[ID_1])]),
    ]);
    world.run();
    assert_eq!(
        world.attempts(),
        [(Plan, Passed), (Split, Failed), (Split, Passed)]
    );
    assert_eq!(world.work().chunks.len(), 2);

    // 하지 않기로 했다는 말로 처음부터 빼지 못한다.
    let mut skipped = split(&[("쓰기", &[ID_0])]);
    skipped["artifact"]["unneeded"] = json!([ID_1]);
    let world = decided([skipped.clone(), skipped]);
    world.run();
    let work = world.work();
    assert_eq!((work.stage, work.questions.len()), (WorkStage::Deciding, 1));
    assert!(work.chunks.is_empty());
}

#[test]
fn four_chunks_are_reviewed_before_the_start() {
    let four: [(&str, &[&str]); 4] = [("하나", &[ID_0]), ("둘", &[ID_1]), ("셋", &[]), ("넷", &[])];
    let world = decided([
        split(&four),
        review(&["셋은 하나와 겹친다"]),
        plan("ready", json!([])),
        split(&four),
        review(&[]),
    ]);
    world.run();
    let work = world.work();
    assert_eq!(work.stage, WorkStage::Doing);
    let dropped = [ChunkState::Dropped; 4].into_iter();
    let kept: Vec<_> = work.chunks.iter().map(|it| it.state).collect();
    assert_eq!(
        kept,
        dropped.chain([ChunkState::Waiting; 4]).collect::<Vec<_>>()
    );
    // 돌려보낸 까닭을 기획과 쪼개기가 모두 받는다.
    let calls = world.calls();
    let why = json!(["셋은 하나와 겹친다 (c-1)"]);
    assert_eq!(
        (
            &calls[1]["returned"],
            &calls[2]["chunks"].as_array().unwrap().len()
        ),
        (&json!([]), &4)
    );
    assert_eq!((&calls[3]["returned"], &calls[4]["returned"]), (&why, &why));
    assert_eq!(calls[4]["owed"], json!([ID_0, ID_1]));

    let world = decided([
        split(&four),
        review(&["셋은 하나와 겹친다"]),
        plan("ready", json!([])),
        split(&four),
        review(&["넷이 빠졌다"]),
    ]);
    world.run();
    let work = world.work();
    assert_eq!((work.stage, work.questions.len()), (WorkStage::Deciding, 1));
    assert!(work.questions[0].text.contains("넷이 빠졌다"));
}

#[test]
fn a_gap_goes_back_to_the_plan_with_its_reason() {
    let world = decided([
        gap("알림을 보낼지 정하지 않았다"),
        plan("person", json!([person("알림", &["보낸다", "안 보낸다"])])),
    ]);
    world.run();
    let work = world.work();
    assert_eq!(work.questions.len(), 1);
    assert_eq!(
        world.calls()[2]["returned"],
        json!(["알림을 보낼지 정하지 않았다"])
    );
    assert_eq!(
        world.attempts(),
        [(Plan, Passed), (Split, Passed), (Plan, Passed)]
    );
    // 답한 뒤에도 거듭 모자라면 돌지 않고 묻는다.
    world.then(gap("언제 보낼지 모른다"));
    decide(&world.db, "알림", "보낸다");
    world.run();
    let asked = world.work().questions;
    assert_eq!(asked.len(), 1);
    assert!(asked[0].text.contains("언제 보낼지 모른다"));
}

/// 맡은 봇의 물음 뒤에 사람이 정해 바로 다시 나누었다. 그다음 기획은 물음이 아니라 쪼개기가 돌려보낸 까닭을 받는다.
#[test]
fn a_gap_after_a_question_of_the_dot_keeps_its_own_reason() {
    let world = decided([
        split(&[("쓰기", &[ID_0, ID_1])]),
        gap("언제 보낼지 모른다"),
        plan("person", json!([person("언제", &["바로"])])),
    ]);
    world.run();
    let mut work = world.work();
    let read = Attempt {
        id: "a-1/asks/dot-1".into(),
        chunk_id: Some(work.chunks[0].id.clone()),
        role: Role::Read,
        state: Passed,
        ..world.db.attempts(Some("said-1")).unwrap().remove(0)
    };
    let receipt = Receipt {
        attempt_id: read.id.clone(),
        result: ReceiptResult::Asked,
        line: "사진은 몇 장까지 받나".into(),
        ..world.db.receipts("said-1").unwrap().remove(0)
    };
    work.stage = WorkStage::Deciding;
    work.chunks[0].state = ChunkState::Dropped;
    let change = WorkChange {
        attempts: &[read],
        receipt: Some(&receipt),
        said: None,
    };
    world.db.save(&mut work, change).unwrap();
    decide(&world.db, "사진", "세 장까지");
    world.run();
    let calls = world.calls();
    let returned: Vec<_> = calls[2..].iter().map(|it| &it["returned"]).collect();
    assert_eq!(
        returned,
        [
            &json!(["맡은 봇이 물었다: 사진은 몇 장까지 받나"]),
            &json!(["언제 보낼지 모른다"])
        ]
    );
}

#[test]
fn a_review_of_an_old_split_is_split_again() {
    let four: [(&str, &[&str]); 4] = [("하나", &[ID_0]), ("둘", &[ID_1]), ("셋", &[]), ("넷", &[])];
    let world = decided([
        split(&four),
        review(&[]),
        split(&[("하나", &[ID_0]), ("둘", &[ID_1])]),
    ]);
    world.step().unwrap();
    world.step().unwrap();
    world.step().unwrap();
    // 검토하는 사이에 답이 바뀌었다. 기댄 조각은 듣기가 뺀다.
    world.during(|db| {
        decide(db, "누가", "누구나");
        let mut work = db.work("said-1").unwrap().unwrap();
        for chunk in &mut work.chunks {
            chunk.state = ChunkState::Dropped;
        }
        db.save(&mut work, WorkChange::default()).unwrap();
    });
    world.run();
    assert_eq!(
        world.attempts(),
        [
            (Plan, Passed),
            (Split, Passed),
            (Review, Dropped),
            (Split, Passed)
        ]
    );
    assert_eq!(world.work().stage, WorkStage::Doing);
}

/// 하는 중에 결정이 바뀌면 (§4.7) 기댄 조각만 다시 나누고, 합친 것에는 고치는 조각을 더한다.
#[test]
fn only_what_a_changed_decision_touches_is_split_again() {
    let world = decided([split(&[
        ("쓰기", &[ID_0]),
        ("사진", &[ID_1]),
        ("목록", &[]),
    ])]);
    world.run();
    let mut work = world.work();
    work.chunks[0].state = ChunkState::Merged;
    work.chunks[2].state = ChunkState::Building;
    let building = work.chunks[2].clone();
    world.db.save(&mut work, WorkChange::default()).unwrap();

    // 합친 것이 지키던 답이 바뀌었다.
    decide(&world.db, "누가", "누구나");
    let mut work = world.work();
    work.stage = WorkStage::Deciding;
    world.db.save(&mut work, WorkChange::default()).unwrap();
    world.then(split(&[("누구나 쓰게 고치기", &[ID_0])]));
    world.run();
    let calls = world.calls();
    assert_eq!(calls.last().unwrap()["owed"], json!([ID_0]));
    let work = world.work();
    assert_eq!(work.stage, WorkStage::Doing);
    assert_eq!(work.chunks[2], building);
    assert_eq!(
        states(&work),
        [
            ("쓰기", ChunkState::Merged),
            ("사진", ChunkState::Waiting),
            ("목록", ChunkState::Building),
            ("누구나 쓰게 고치기", ChunkState::Waiting),
        ]
    );

    // 하지 않기로 했다. 뺀 조각이 지키던 것이므로 새로 만들 것이 없다고 할 수 있다.
    decide(&world.db, "사진", "받지 않는다");
    let mut work = world.work();
    work.stage = WorkStage::Deciding;
    work.chunks[1].state = ChunkState::Dropped;
    work.chunks[1].revision = work.revision;
    world.db.save(&mut work, WorkChange::default()).unwrap();
    let mut nothing = split(&[]);
    nothing["artifact"]["unneeded"] = json!([ID_1]);
    world.then(nothing);
    world.run();
    let work = world.work();
    assert_eq!((work.stage, work.chunks.len()), (WorkStage::Doing, 4));
}

#[test]
fn a_work_with_nothing_left_to_build_asks_instead_of_waiting_forever() {
    let world = decided([split(&[("모두", &[ID_0, ID_1])])]);
    world.run();
    decide(&world.db, "사진", "받지 않는다");
    let mut work = world.work();
    work.stage = WorkStage::Deciding;
    work.chunks[0].state = ChunkState::Dropped;
    work.chunks[0].revision = work.revision;
    // 앞의 결정도 하지 않기로 한 것을 듣기가 안다.
    for decision in &mut work.decisions {
        decision.revision = work.revision;
    }
    world.db.save(&mut work, WorkChange::default()).unwrap();
    let mut nothing = split(&[]);
    nothing["artifact"]["unneeded"] = json!([ID_0, ID_1]);
    world.then(nothing);
    world.run();
    let work = world.work();
    assert_eq!((work.stage, work.questions.len()), (WorkStage::Deciding, 1));
    assert!(work.questions[0].text.contains("남지 않았습니다"));
}

#[test]
fn a_review_that_leaves_no_answer_is_called_once_more_and_then_asked() {
    let four: [(&str, &[&str]); 4] = [("하나", &[ID_0]), ("둘", &[ID_1]), ("셋", &[]), ("넷", &[])];
    let world = decided([split(&four), Value::Null, Value::Null]);
    world.run();
    let work = world.work();
    assert_eq!(world.attempts()[2..], [(Review, Failed), (Review, Failed)]);
    assert_eq!((work.stage, work.questions.len()), (WorkStage::Deciding, 1));
}

/// 예산의 마지막 호출이 실패해도 사람이 이어서 하기를 고르면 (예산이 차고 물음이 지워진다) 그 봇을 다시 부른다.
#[test]
fn a_last_call_that_failed_is_made_again_after_the_budget_is_extended() {
    let four: [(&str, &[&str]); 4] = [("하나", &[ID_0]), ("둘", &[ID_1]), ("셋", &[]), ("넷", &[])];
    let small = || plan("small", json!([]));
    let two = || split(&[("쓰기", &[ID_0, ID_1])]);
    // 두 번째 것은 이미 한 번 실패한 뒤에 예산이 끝난 것이다.
    let stories = [
        (World::new([Value::Null, small()]), 0, Plan),
        (World::new([Value::Null, Value::Null, small()]), 1, Plan),
        (decided([Value::Null, two()]), 1, Split),
        (decided([Value::Null, Value::Null, two()]), 2, Split),
        (decided([split(&four), Value::Null, review(&[])]), 2, Review),
    ];
    for (world, sends, role) in stories {
        let mut work = world.work();
        work.budget.sends_left = sends;
        world.db.save(&mut work, WorkChange::default()).unwrap();
        world.run();
        let mut work = world.work();
        assert_eq!((work.stage, work.questions.len()), (WorkStage::Deciding, 1));
        assert_eq!(work.questions[0].options[0].id, "more");
        assert_eq!(world.attempts().last(), Some(&(role, Dropped)));
        let calls = world.calls().len();
        world.run();
        assert_eq!(world.calls().len(), calls);

        work.questions.clear();
        work.budget.sends_left = 9;
        world.db.save(&mut work, WorkChange::default()).unwrap();
        world.run();
        assert_eq!(world.calls().len(), calls + 1);
        assert_eq!(world.attempts().last(), Some(&(role, Passed)));
        assert_eq!(world.work().stage, WorkStage::Doing);
    }
}

/// 남긴 조각이 먼저 끝나야 하면 새 조각이 그것을 가리키고, 합쳐지기 전에는 시작하지 않는다.
#[test]
fn a_new_chunk_waits_for_a_chunk_that_was_kept() {
    let world = decided([split(&[("쓰기", &[ID_0]), ("사진", &[ID_1])])]);
    world.run();
    decide(&world.db, "사진", "받지 않는다");
    let mut work = world.work();
    work.stage = WorkStage::Deciding;
    work.chunks[0].state = ChunkState::Building;
    work.chunks[1].state = ChunkState::Dropped;
    let kept = work.chunks[0].id.clone();
    world.db.save(&mut work, WorkChange::default()).unwrap();
    let mut again = split(&[("사진 없이", &[ID_1])]);
    again["artifact"]["chunks"][0]["after"] = json!([kept]);
    world.then(again);
    world.run();
    let mut work = world.work();
    assert_eq!(work.stage, WorkStage::Doing);
    assert_eq!(work.chunks[2].needs, [kept]);
    assert_eq!(after_merge(&work, "", NOW), Next::Wait);
    work.chunks[0].state = ChunkState::Merged;
    let ready = vec![work.chunks[2].id.clone()];
    assert_eq!(after_merge(&work, "sha", NOW), Next::Build(ready));
}

#[test]
fn a_product_question_keeps_the_researched_decision_but_hides_the_internal_name() {
    let ask = "reservation_id를 어디서 가져오나";
    let mut choice = person(ask, &["예약한 사람만", "누구나"]);
    choice["personAsk"] = json!("예약하지 않은 사람도 후기를 쓸 수 있나요?");
    let world = World::new([
        plan("facts", json!([research(ask)])),
        pick(&[]),
        plan("person", json!([choice])),
    ]);
    world.run();
    let work = world.work();
    assert_eq!(work.questions.len(), 1);
    assert_eq!(work.decisions.len(), 1);
    let q = &work.questions[0];
    assert_eq!(q.text, "예약하지 않은 사람도 후기를 쓸 수 있나요?");
    assert_eq!(q.options[0].label, "예약한 사람만");
    assert_eq!(q.decision_id.as_ref(), Some(&work.decisions[0].id));
    assert!(work.decisions[0].answer.is_none());
    assert_eq!(work.decisions[0].ask, q.text);
    assert_eq!(work.decisions[0].research_ask.as_deref(), Some(ask));
    world.then(split(&[("쓰기", &[ID_0])]));
    decide(&world.db, &q.text, &q.options[1].label);
    world.run();
    assert!(world.work().questions.is_empty());
    let calls = world.calls();
    assert_eq!(calls[3]["decisions"][0]["ask"], q.text);
    assert_eq!(calls[3]["decisions"][0]["answer"], "누구나");
}

#[test]
fn a_large_repository_offers_a_bounded_list_and_rejects_unoffered_paths() {
    let mut world = World::new([
        plan("facts", json!([research("정산 내역 billing")])),
        pick(&["zz/BillingInfo.rs", "aa/module_5999.rs"]),
        plan(
            "ready",
            json!([found("정산 내역 billing", "있음", "zz/BillingInfo.rs")]),
        ),
        split(&[("정산", &[ID_0])]),
    ]);
    world
        .files
        .extend((0..6000).map(|i| (format!("aa/module_{i}.rs"), "unused".into())));
    world
        .files
        .push(("zz/BillingInfo.rs".into(), "billing".into()));
    world.run();
    let calls = world.calls();
    let files = &calls[1]["files"];
    assert!(files.to_string().len() <= 24 * 1024);
    assert_eq!(files["zz"], json!(["BillingInfo.rs"]));
    assert!(!files.to_string().contains("module_5999"));
    assert_eq!(calls[2]["facts"].as_array().unwrap().len(), 1);
    assert_eq!(calls[2]["facts"][0]["source"], "zz/BillingInfo.rs");
}

#[test]
fn even_an_omitted_research_item_uses_the_prepared_plain_question() {
    let mut lookup = research("internal::find_reservation_id");
    lookup["personAsk"] = json!("취소한 사람의 후기 작성");
    let world = World::new([
        plan("facts", json!([lookup])),
        pick(&[]),
        plan("person", json!([])),
    ]);
    world.run();
    let work = world.work();
    assert!(work.questions[0].text.contains("취소한 사람"));
    assert!(!work.questions[0].text.contains("internal"));
    assert_eq!(world.calls()[1]["ask"][0], "internal::find_reservation_id");
}

#[test]
fn an_unanswered_lookup_does_not_ask_the_person_to_find_the_answer() {
    for repeated in [false, true] {
        let key = "internal::load_policy";
        let mut lookup = research(key);
        lookup["personAsk"] = json!("이전 예약 내역");
        let mut repeated_question = person(key, &[]);
        repeated_question["personAsk"] = json!("저장소에서 현재 동작을 어떻게 확인하나요?");
        let last = if repeated {
            json!([repeated_question])
        } else {
            json!([])
        };
        let world = World::new([
            plan("facts", json!([lookup])),
            pick(&[]),
            plan("person", last),
        ]);
        world.run();
        let work = world.work();
        assert_eq!(work.questions.len(), 1);
        let q = &work.questions[0];
        assert!(q.text.contains("이전 예약 내역"));
        assert_eq!(q.text.matches('?').count(), 1);
        assert!(!q.text.contains("internal") && !q.text.contains("저장소"));
        assert_eq!(work.decisions[0].ask, q.text);
        assert_eq!(work.decisions[0].research_ask.as_deref(), Some(key));
        assert!(work.decisions[0].answer.is_none());
        assert_eq!(world.calls().len(), 3);

        world.then(split(&[("이전 예약", &[ID_0])]));
        let answer = &q.options[0].label;
        decide(&world.db, &q.text, answer);
        world.run();
        let saved = world.work();
        assert!(saved.questions.is_empty());
        assert_eq!(saved.decisions.len(), 1);
        assert_eq!(saved.decisions[0].id, work.decisions[0].id);
        assert_eq!(saved.decisions[0].research_ask.as_deref(), Some(key));
        assert_eq!(saved.decisions[0].answer.as_ref(), Some(answer));
        assert_eq!(saved.chunks.len(), 1);
        let calls = world.calls();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[3]["decisions"][0]["ask"], q.text);
        assert_eq!(calls[3]["decisions"][0]["answer"], *answer);
    }
}

#[test]
fn an_old_or_malformed_topic_is_kept_only_for_research() {
    let mut first = research("billing::read_config");
    first["personAsk"] = json!("현재 결제는 어떤 코드를 호출하나요?");
    let mut korean = research("refund::read_policy");
    korean["personAsk"] = json!("현재 환불 규칙은 무엇일까요?");
    let mut english = research("history::load");
    english["personAsk"] = json!("Should the current policy be verified?");
    let world = World::new([
        plan(
            "facts",
            json!([first, research("app/user.rs"), korean, english]),
        ),
        pick(&[]),
        plan("person", json!([])),
    ]);
    world.run();
    let work = world.work();
    assert_eq!(work.questions.len(), 4);
    for (i, q) in work.questions.iter().enumerate() {
        assert!(q.text.contains(&format!("항목 {}", i + 1)));
        assert!(!q.text.contains("코드") && !q.text.contains(".rs"));
        assert_eq!(q.text, work.decisions[i].ask);
        assert!(q.options[0].label.contains("기존 설정"));
    }
}
