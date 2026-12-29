//! 기획의 순환을 실제 SQLite 장부와 대본이 있는 봇, 가짜 저장소로 시험한다. 실제 모델은 부르지 않는다.
use akra_domain::domain::akra_work::attempt::{Attempt, AttemptState, Role};
use akra_domain::domain::akra_work::engine::{Engine, EngineSettings, ModelChoice};
use akra_domain::domain::akra_work::{Budget, DecidedBy, Work, WorkRepository, WorkStage};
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
        let files = self.files.iter().filter(|(path, _)| paths.contains(path));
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
                sends_left: 9,
                until: NOW + 1000,
            },
        };
        say_plan(&world.db, &mut work, "plan-1");
        world
    }

    fn step(&self) -> Result<Step> {
        self.step_with(&[])
    }

    fn step_with(&self, models: &[ModelChoice]) -> Result<Step> {
        PlanService {
            specialist: SpecialistService {
                ledger: &self.db,
                bot: self,
            },
            settings: self,
            code: self,
            models,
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
    json!({"ask": ask, "answer": "", "by": "research", "source": "", "check": "", "options": []})
}

fn found(ask: &str, answer: &str, source: &str) -> Value {
    json!({"ask": ask, "answer": answer, "by": "research", "source": source, "check": "시험", "options": []})
}

fn person(ask: &str, options: &[&str]) -> Value {
    json!({"ask": ask, "answer": "", "by": "person", "source": "", "check": "", "options": options})
}

fn pick(paths: &[&str]) -> Value {
    json!({"result": "done", "line": "고름", "artifact": {"paths": paths}})
}

use AttemptState::{Dropped, Failed, Passed, Thrown};
use Role::{Explore, Plan};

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
        (6, WorkStage::Deciding)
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

    decide(&world.db, "후기를 어디에 보일까요?", "상품 화면");
    world.run();
    assert_eq!(world.calls().len(), 3);
    assert!(world.work().chunks.is_empty());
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
    assert_eq!(work.questions[0].text, "환불은 누가 하나");
    assert_eq!(work.decisions[0].by, DecidedBy::Person);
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
            (Plan, Passed)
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
    assert_eq!((work.questions.len(), work.budget.sends_left), (1, 7));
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
        models: &[],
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
fn only_a_model_that_is_listed_now_is_used() {
    let chosen = ModelChoice {
        model: "sample-model".into(),
        effort: "high".into(),
    };
    for (listed, used) in [(vec![], None), (vec![chosen.clone()], Some(chosen.clone()))] {
        let world = World::new([
            plan("facts", json!([research("취소")])),
            pick(&["app/reserve.rs"]),
        ]);
        world.settings.lock().unwrap().plan = Some(chosen.clone());
        for _ in 0..3 {
            world.step_with(&listed).unwrap();
        }
        // 첫 기획은 듣기가 고른 모델 없이 적은 것이다.
        assert_eq!(*world.models.lock().unwrap(), [None, used.clone()]);
        assert_eq!(world.db.attempts(None).unwrap()[1].model, used);
    }
}
