//! Real local ledger, a scripted reader and no network or model.
use akra_domain::domain::akra_work::attempt::{Attempt, AttemptState, Receipt, Role};
use akra_domain::domain::akra_work::engine::EngineSettings;
use akra_domain::domain::akra_work::{ChunkState, Said, Speaker, Work, WorkStage};
use akra_outbound::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use akra_ports::application::port::inbound::project_context_port::ProjectContextPort;
use akra_ports::application::port::outbound::akra_work_bot_port::{
    AkraWorkBotPort, AkraWorkBotRequest,
};
use akra_ports::application::port::outbound::akra_work_store_port::{
    AkraWorkStorePort, EngineSettingsPort, WorkChange,
};
use akra_services::application::service::akra_work::listen::{ListenContext, ListenService};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::AtomicBool};
use std::time::Duration;

#[path = "akra_work_listen/many.rs"]
mod many;
#[path = "akra_work_listen/past.rs"]
mod past;

#[derive(Default)]
struct Bot {
    /// 받은 것 그대로이다: 지시, 자료, 답의 모양.
    requests: Mutex<Vec<String>>,
    /// 모델이 답하는 동안 다른 곳에서 일어나는 일이다.
    during: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    inputs: Mutex<Vec<Value>>,
    outputs: Mutex<Vec<Value>>,
    revise: Mutex<Option<Arc<SqliteAkraWorkStore>>>,
    append: Mutex<Option<Arc<SqliteAkraWorkStore>>>,
    settings: Mutex<EngineSettings>,
}

impl EngineSettingsPort for Bot {
    fn load(&self) -> EngineSettings {
        self.settings.lock().unwrap().clone()
    }
    fn save(&self, s: &EngineSettings) -> anyhow::Result<()> {
        *self.settings.lock().unwrap() = s.clone();
        Ok(())
    }
}

impl AkraWorkBotPort for Bot {
    fn read(
        &self,
        r: AkraWorkBotRequest<'_>,
        _: &AtomicBool,
        _: Duration,
    ) -> anyhow::Result<String> {
        self.requests.lock().unwrap().push(format!(
            "{}\n{}\n{}",
            r.instructions, r.data, r.output_schema
        ));
        assert_eq!(r.output_schema["additionalProperties"], false);
        let fields = &r.output_schema["$defs"]["Turn"]["properties"];
        assert_eq!(fields["reply"]["minLength"], 1);
        assert_eq!(fields["reply"]["pattern"], r"\S");
        assert_eq!(fields["heard"]["minItems"], 1);
        // 다시 들을 때만 더 받는다.
        let second = r.instructions.contains("여러 프로젝트의 글이 섞여 있다");
        assert!(r.data.chars().count() <= if second { 16_000 } else { 6000 });
        let data: Value = serde_json::from_str(r.data)?;
        let cards = data["cards"].as_array().unwrap();
        assert!(cards.len() <= 10 && cards.iter().all(|c| c.to_string().chars().count() <= 300));
        self.inputs.lock().unwrap().push(data);
        if let Some(ledger) = self.revise.lock().unwrap().take() {
            let mut w = ledger.work("w-1")?.unwrap();
            w.revision += 1;
            ledger.save(&mut w, WorkChange::default())?;
        }
        if let Some(ledger) = self.append.lock().unwrap().take() {
            say(&ledger, "둘");
            say(&ledger, "셋");
        }
        // 부르는 동안 다음 부름의 일을 정할 수 있다.
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        let next = self.outputs.lock().unwrap().remove(0);
        anyhow::ensure!(!next.is_null(), "offline");
        // 검색어도 내는 답은 통째로 적는다.
        let whole = next.is_object().then(|| next.clone());
        Ok(whole.unwrap_or_else(|| json!({"turns":next})).to_string())
    }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/akra_work_contract_v1.json")).unwrap()
}
fn work() -> Work {
    let mut work: Work = serde_json::from_value(
        fixture()["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
    )
    .unwrap();
    work.version = 0;
    work
}

fn setup(test: impl FnOnce(Arc<SqliteAkraWorkStore>, Arc<Bot>)) {
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("listen-{:x}", rand::random::<u64>()));
    test(
        Arc::new(SqliteAkraWorkStore::open(&home).unwrap()),
        Arc::default(),
    );
    std::fs::remove_dir_all(home).unwrap();
}

fn say(db: &SqliteAkraWorkStore, text: &str) {
    db.say(&Said {
        read_pieces: Vec::new(),
        project_candidates: Vec::new(),
        project_id: None,
        question_number: None,
        number: 0,
        who: Speaker::Me,
        text: text.into(),
        at: 1,
        work_id: None,
        workspace: Some("/work/sample-booking".into()),
        answers: vec![],
    })
    .unwrap();
}

fn context(past: Option<Arc<dyn ProjectContextPort>>) -> ListenContext {
    let w = work();
    ListenContext {
        workspace: w.repository.as_ref().map(|r| r.workspace.0.clone()),
        repository: Ok(w.repository.unwrap()),
        project: w.project,
        budget: w.budget,
        past,
        later: Arc::new(|| ()),
    }
}

fn run(db: &Arc<SqliteAkraWorkStore>, bot: &Arc<Bot>) -> anyhow::Result<()> {
    ListenService::new(db.clone(), bot.clone(), bot.clone()).drain(
        &context(None),
        &AtomicBool::new(false),
        Duration::from_secs(1),
        || 2,
        || (),
    )
}

fn turn(heard: &[u64], action: &str) -> Value {
    json!({"reply":"들었습니다","heard":heard,"action":action,"answers":[],"workId":"","cites":[]})
}

#[test]
fn failure_keeps_speech_and_concurrent_arrivals_are_heard_together_once() {
    setup(|db, bot| {
        say(&db, "후기");
        bot.settings.lock().unwrap().on.clear();
        run(&db, &bot).unwrap();
        assert!(bot.inputs.lock().unwrap().is_empty());
        bot.save(&EngineSettings::default()).unwrap();
        *bot.outputs.lock().unwrap() = vec![
            Value::Null,
            json!([turn(&[1], "plan")]),
            json!([turn(&[1], "plan"), turn(&[2, 3], "reply")]),
        ];
        assert!(run(&db, &bot).is_err());
        assert_eq!(db.said(0).unwrap().len(), 1);
        *bot.append.lock().unwrap() = Some(db.clone());
        run(&db, &bot).unwrap();
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 3);
        assert_eq!(inputs[2]["messages"].as_array().unwrap().len(), 2);
        let said = db.said(0).unwrap();
        assert_eq!(said[3].answers, [1]);
        assert_eq!(said[4].answers, [2, 3]);
        assert!(said[4].text.contains("출처 없음"));
        let attempts = db.attempts(None).unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].role, Role::Plan);
        assert_eq!(attempts[0].state, AttemptState::Sending);
        assert_eq!(
            db.works().unwrap()[0].budget.sends_left + 1,
            work().budget.sends_left
        );
    });
}

#[test]
fn omission_is_retried_only_once_without_losing_a_later_valid_turn() {
    setup(|db, bot| {
        for i in 0..12 {
            let mut w = work();
            w.id = format!("work-{i}");
            db.save(&mut w, WorkChange::default()).unwrap();
        }
        say(&db, "하나");
        say(&db, "둘");
        say(&db, "셋");
        *bot.outputs.lock().unwrap() = vec![
            json!([turn(&[1], "reply"), turn(&[3], "reply")]),
            json!([turn(&[3], "reply")]),
        ];
        run(&db, &bot).unwrap();
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0]["more"], 2);
        assert_eq!(inputs[1]["messages"][0]["number"], 2);
        let said = db.said(3).unwrap();
        assert_eq!(said.len(), 3);
        assert_eq!(said[1].text, "아직 듣지 못함");
        assert_eq!(said[2].answers, [3]);
    });
}

#[test]
fn only_dependent_work_moves_and_its_old_attempt_cannot_win() {
    setup(|db, bot| {
        let mut w = work();
        // 앞의 것은 빠질 조각을 기다리고, 뒤의 것은 그 결정과 관계없다.
        let mut waits = w.chunks[2].clone();
        waits.id = "c-waits".into();
        waits.needs = vec!["c-write".into()];
        w.chunks[2].needs.clear();
        w.chunks.insert(2, waits);
        let mut attempt: Attempt =
            serde_json::from_value(fixture()["ledger"]["attempts"][1].clone()).unwrap();
        attempt.id = "a-2".into();
        attempt.role = Role::Build;
        attempt.state = AttemptState::Thrown;
        db.save(
            &mut w,
            WorkChange {
                attempts: &[attempt],
                ..Default::default()
            },
        )
        .unwrap();
        say(&db, "누구나 가능");
        let mut t = turn(&[1], "decide");
        t["workId"] = json!("w-1");
        t["answers"] = json!([{"decisionId":"d-who","answer":"누구나"}]);
        *bot.outputs.lock().unwrap() = vec![json!([t])];
        run(&db, &bot).unwrap();
        run(&db, &bot).unwrap();
        let changed = db.work("w-1").unwrap().unwrap();
        assert_eq!(changed.revision, w.revision + 1);
        assert_eq!(changed.stage, WorkStage::Deciding);
        assert_eq!(changed.chunks[0], w.chunks[0]);
        assert_eq!(changed.chunks[3..], w.chunks[3..]);
        assert!(!w.chunks[2].keeps.contains(&"d-who".into()));
        for revised in &changed.chunks[1..3] {
            assert_eq!(revised.state, ChunkState::Dropped);
            assert!(revised.attempt_id.is_none() && revised.pull.is_none());
            assert_eq!(revised.revision, changed.revision);
        }
        assert_eq!(db.attempts(None).unwrap()[0].state, AttemptState::Dropped);
    });
}

/// 합친 조각은 그대로 두고, 그 위에서 만들 조각은 고치는 조각보다 먼저 시작하지 못하게 뺀다.
#[test]
fn work_that_stands_on_a_merged_chunk_of_the_changed_decision_is_split_again() {
    setup(|db, bot| {
        let mut w = work();
        let waiting = |id: &str, needs: &[&str]| {
            let mut chunk = w.chunks[2].clone();
            chunk.id = id.into();
            chunk.needs = needs.iter().map(|id| (*id).into()).collect();
            chunk
        };
        let mut between = waiting("c-between", &["c-store"]);
        between.state = ChunkState::Merged;
        let added = [
            between,
            waiting("c-next", &["c-between"]),
            waiting("c-free", &[]),
        ];
        w.chunks.truncate(1);
        w.chunks.extend(added);
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "다른 곳에 두자");
        let mut t = turn(&[1], "decide");
        t["workId"] = json!("w-1");
        t["answers"] = json!([{"decisionId":"d-store","answer":"다른 곳"}]);
        *bot.outputs.lock().unwrap() = vec![json!([t])];
        run(&db, &bot).unwrap();
        let changed = db.work("w-1").unwrap().unwrap();
        assert_eq!(changed.stage, WorkStage::Deciding);
        assert_eq!(changed.chunks[..2], w.chunks[..2]);
        assert_eq!(changed.chunks[2].state, ChunkState::Dropped);
        assert_eq!(changed.chunks[3], w.chunks[3]);
    });
}

#[test]
fn unknown_work_locked_decisions_and_unbounded_text_cannot_start_work() {
    setup(|db, bot| {
        let mut w = work();
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "별점");
        say(&db, "다른 일");
        say(&db, &"가".repeat(6001));
        let mut locked = turn(&[1], "decide");
        locked["workId"] = json!("w-1");
        locked["answers"] = json!([{"decisionId":"d-star","answer":"하나"}]);
        let mut wrong = turn(&[2], "plan");
        wrong["workId"] = json!("other");
        *bot.outputs.lock().unwrap() = vec![json!([locked, wrong])];
        run(&db, &bot).unwrap();
        assert_eq!(db.works().unwrap(), vec![w]);
        assert!(db.attempts(None).unwrap().is_empty());
        assert_eq!(db.said(3).unwrap().len(), 3);
    });
}

#[test]
fn invalid_first_turn_never_creates_work_and_a_retry_starts_just_one_plan() {
    for bad in ["", "   ", "unknown", "choice", "claim"] {
        setup(|db, bot| {
            let mut first = turn(&[1], "plan");
            match bad {
                "unknown" => first["workId"] = json!("missing-work"),
                "claim" => first["cites"] = json!(["missing-source"]),
                "choice" => first["answers"] = json!([{"decisionId":"missing","answer":"예"}]),
                blank => first["reply"] = json!(blank),
            }
            let goal = "도움말 단추의 제목을 바꿔 주세요.";
            say(&db, goal);
            *bot.outputs.lock().unwrap() = vec![json!([first])];
            run(&db, &bot).unwrap();
            assert!(db.works().unwrap().is_empty());
            assert!(db.attempts(None).unwrap().is_empty());
            let replies = db.said(1).unwrap();
            assert_eq!(replies.len(), 1);
            assert!(replies[0].text.contains("새 일을 시작하지 않았습니다"));
            assert_eq!(replies[0].answers, [1]);

            say(&db, goal);
            *bot.outputs.lock().unwrap() = vec![json!([turn(&[3], "plan")])];
            run(&db, &bot).unwrap();
            assert_eq!(db.works().unwrap().len(), 1);
            assert_eq!(db.works().unwrap()[0].goal, goal);
            assert_eq!(db.attempts(None).unwrap().len(), 1);
            assert_eq!(bot.inputs.lock().unwrap().len(), 2);
        });
    }
}

#[test]
fn unrecognized_first_turn_retries_once_and_only_new_speech_can_start_work() {
    let mut missing = turn(&[1], "plan");
    missing.as_object_mut().unwrap().remove("reply");
    let mut wrong_type = turn(&[1], "plan");
    wrong_type["heard"] = json!("1");
    for invalid in [
        turn(&[], "plan"),
        turn(&[2, 1], "plan"),
        missing,
        wrong_type,
    ] {
        setup(|db, bot| {
            say(&db, "처음 요청");
            *bot.outputs.lock().unwrap() = vec![json!([invalid]), json!([invalid])];
            run(&db, &bot).unwrap();
            run(&db, &bot).unwrap();
            assert!(db.works().unwrap().is_empty());
            assert!(db.attempts(None).unwrap().is_empty());
            let replies = db.said(1).unwrap();
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].text, "아직 듣지 못함");
            assert_eq!(replies[0].answers, [1]);
            assert_eq!(bot.inputs.lock().unwrap().len(), 2);

            say(&db, "다른 도움말을 추가해 주세요");
            *bot.outputs.lock().unwrap() = vec![json!([turn(&[3], "plan")])];
            run(&db, &bot).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 3);
            assert_eq!(inputs[2]["messages"].as_array().unwrap().len(), 1);
            assert_eq!(inputs[2]["messages"][0]["number"], 3);
            assert_eq!(db.works().unwrap().len(), 1);
            assert_eq!(db.works().unwrap()[0].goal, "다른 도움말을 추가해 주세요");
            assert_eq!(db.attempts(None).unwrap().len(), 1);
        });
    }
}

#[test]
fn concurrent_wakes_claim_one_turn_and_no_plan_outside_budget() {
    setup(|db, bot| {
        say(&db, "한 번");
        *bot.outputs.lock().unwrap() = vec![json!([turn(&[1], "plan")])];
        let mut context = context(None);
        context.budget.sends_left = 0;
        let service = ListenService::new(db.clone(), bot.clone(), bot.clone());
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    service
                        .drain(
                            &context,
                            &AtomicBool::new(false),
                            Duration::from_secs(1),
                            || 2,
                            || (),
                        )
                        .unwrap()
                });
            }
        });
        assert!(db.attempts(None).unwrap().is_empty());
        assert_eq!(bot.inputs.lock().unwrap().len(), 1);
        assert_eq!(db.said(1).unwrap().len(), 1);
    });
}

#[test]
fn named_work_outranks_insertion_order_and_overflow_waits_for_the_next_batch() {
    setup(|db, bot| {
        let mut turns = vec![];
        for i in 1..=11 {
            let mut w = work();
            w.id = format!("w-{i}");
            db.save(&mut w, WorkChange::default()).unwrap();
        }
        for i in 1..=11 {
            let id = format!("w-{}", 12 - i);
            db.say(&Said {
                read_pieces: Vec::new(),
                project_candidates: Vec::new(),
                project_id: None,
                question_number: None,
                number: 0,
                who: Speaker::Me,
                text: "확인".into(),
                at: 1,
                work_id: Some(id.clone()),
                workspace: Some("/work/sample-booking".into()),
                answers: vec![],
            })
            .unwrap();
            let mut t = turn(&[i], "reply");
            t["workId"] = json!(id);
            turns.push(t);
        }
        let last = turns.pop().unwrap();
        *bot.outputs.lock().unwrap() = vec![json!(turns), json!([last])];
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs[0]["cards"][0]["id"], "w-11");
        assert_eq!(inputs[0]["messages"].as_array().unwrap().len(), 10);
        assert_eq!(inputs[1]["cards"][0]["id"], "w-1");
        let replies = db.said(11).unwrap();
        assert_eq!(replies.len(), 11);
        assert!(replies.iter().all(|s| s.work_id.is_some()));
    });
}

#[test]
fn simultaneous_revision_refreshes_a_named_late_decision_without_consuming_speech() {
    setup(|db, bot| {
        let mut w = work();
        for i in 0..30 {
            let mut d = w.decisions[0].clone();
            d.id = format!("extra-{i}");
            d.ask = format!("후순위 확인 {i}");
            w.decisions.push(d);
        }
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "extra-29만 변경");
        *bot.revise.lock().unwrap() = Some(db.clone());
        let mut t = turn(&[1], "decide");
        t["workId"] = json!("w-1");
        t["answers"] = json!([{"decisionId":"extra-29","answer":"수정"}]);
        *bot.outputs.lock().unwrap() = vec![json!([t]), json!([t])];
        run(&db, &bot).unwrap();
        run(&db, &bot).unwrap();
        let updated = db.work("w-1").unwrap().unwrap();
        assert_eq!(updated.revision, w.revision + 2);
        assert_eq!(
            updated.decisions.last().unwrap().answer.as_deref(),
            Some("수정")
        );
        assert_eq!(db.said(1).unwrap().len(), 1);
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        assert!(inputs[0]["cards"][0]["omitted"].as_u64().unwrap() > 0);
    });
}

#[test]
fn full_replan_retires_old_unmerged_targets_only() {
    setup(|db, bot| {
        let mut w = work();
        let mut a: Attempt =
            serde_json::from_value(fixture()["ledger"]["attempts"][1].clone()).unwrap();
        a.id = "a-2".into();
        a.role = Role::Build;
        a.state = AttemptState::Thrown;
        db.save(
            &mut w,
            WorkChange {
                attempts: &[a],
                ..Default::default()
            },
        )
        .unwrap();
        say(&db, "질문 게시판으로 변경");
        let mut t = turn(&[1], "plan");
        t["workId"] = json!("w-1");
        *bot.outputs.lock().unwrap() = vec![json!([t])];
        run(&db, &bot).unwrap();
        let updated = db.work("w-1").unwrap().unwrap();
        assert_eq!(updated.chunks[0], w.chunks[0]);
        assert!(
            updated.chunks[1..]
                .iter()
                .all(|c| c.state == ChunkState::Dropped
                    && c.pull.is_none()
                    && c.attempt_id.is_none())
        );
        assert!(
            db.attempts(None)
                .unwrap()
                .iter()
                .any(|a| a.id == "a-2" && a.state == AttemptState::Dropped)
        );
    });
}

#[test]
fn a_named_pr_outranks_other_cards_and_reports_only_the_linked_ledger_state() {
    setup(|db, bot| {
        for i in 1..=12 {
            let mut w = work();
            w.id = format!("w-{i}");
            w.chunks[0].pull.as_mut().unwrap().number = 1000 + i;
            w.chunks[1].pull.as_mut().unwrap().number = 2000 + i;
            w.chunks[3].pull = w.chunks[0].pull.clone();
            w.chunks[3].pull.as_mut().unwrap().number = 2012;
            w.decisions[0].answer = None;
            db.save(&mut w, WorkChange::default()).unwrap();
        }
        say(&db, "PR #2012는 어떻게 됐나요?");
        say(&db, "그리고 #1001은요?");
        let mut t = turn(&[1, 2], "reply");
        t["cites"] = json!(["w-12", "w-1"]);
        *bot.outputs.lock().unwrap() = vec![json!([t])];
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        let cards = inputs[0]["cards"].as_array().unwrap();
        assert_eq!(inputs[0]["more"], 2);
        for (id, number, state) in [("w-12", 2012, "fixing"), ("w-1", 1001, "merged")] {
            let card = cards[..2].iter().find(|c| c["id"] == id).unwrap();
            assert_eq!(card["chunks"][0]["pr"], number);
            assert_eq!(card["chunks"][0]["state"], state);
        }
        assert!(!inputs[0].to_string().contains("headSha"));
        assert!(!inputs[0].to_string().contains("사진을 올린다"));
        assert!(db.attempts(None).unwrap().is_empty());
    });
}

fn closed(id: &str, number: u64, stage: WorkStage) -> Work {
    let mut w = work();
    w.id = id.into();
    w.stage = stage;
    w.chunks.truncate(1);
    let chunk = &mut w.chunks[0];
    chunk.pull.as_mut().unwrap().number = number;
    if stage == WorkStage::Stopped {
        // stop_work keeps the link on the unmerged chunk, dropping its attempt.
        chunk.state = ChunkState::Dropped;
        chunk.attempt_id = None;
        chunk.note = Some("이 일을 그만두었습니다.".into());
    }
    w.questions.clear();
    w
}

fn previous(db: &SqliteAkraWorkStore, id: Option<&str>) {
    db.say(&Said {
        read_pieces: Vec::new(),
        project_candidates: Vec::new(),
        project_id: None,
        question_number: None,
        number: 0,
        who: Speaker::Akra,
        text: "기획했습니다".into(),
        at: 1,
        work_id: id.map(str::to_owned),
        workspace: Some("/work/sample-booking".into()),
        answers: vec![],
    })
    .unwrap();
}

#[test]
fn a_follow_up_question_can_see_only_the_previous_finished_work() {
    setup(|db, bot| {
        let mut last = closed("w-last", 103, WorkStage::Done);
        let mut other = closed("w-other", 104, WorkStage::Done);
        let mut attempt: Attempt =
            serde_json::from_value(fixture()["ledger"]["attempts"][0].clone()).unwrap();
        attempt.work_id.clone_from(&last.id);
        // Even a stale attempt still marked as running must stay off the card.
        let mut stale = attempt.clone();
        stale.id = "old-attempt".into();
        stale.state = AttemptState::Sending;
        let history = [attempt, stale];
        let receipt: Receipt =
            serde_json::from_value(fixture()["ledger"]["receipts"][0].clone()).unwrap();
        db.save(
            &mut last,
            WorkChange {
                attempts: &history,
                receipt: Some(&receipt),
                ..Default::default()
            },
        )
        .unwrap();
        db.save(&mut other, WorkChange::default()).unwrap();
        previous(&db, Some("w-last"));
        say(&db, "어디까지 진행됐나요?");
        let mut response = turn(&[2], "reply");
        response["workId"] = json!("w-last");
        response["cites"] = json!(["w-last"]);
        *bot.outputs.lock().unwrap() = vec![json!([response])];
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        let cards = inputs[0]["cards"].as_array().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0]["id"], "w-last");
        assert_eq!(cards[0]["closed"], "done");
        assert_eq!(cards[0]["chunks"][0]["state"], "merged");
        assert_eq!(cards[0]["chunks"][0]["pr"], 103);
        assert_eq!(cards[0]["decisions"], json!([]));
        assert_eq!(cards[0]["receipt"], "");
        assert_eq!(db.said(2).unwrap()[0].work_id.as_deref(), Some("w-last"));
        assert_eq!(cards[0]["bot"], Value::Null);
        assert!(!inputs[0].to_string().contains(&receipt.line));
        assert_eq!(db.work("w-last").unwrap(), Some(last));
        assert_eq!(db.receipts("w-last").unwrap(), [receipt]);
        assert_eq!(db.attempts(None).unwrap(), history);
    });
}

#[test]
fn a_single_finished_citation_survives_into_the_next_question() {
    for stage in [WorkStage::Done, WorkStage::Stopped] {
        setup(|db, bot| {
            let mut finished = closed("w-last", 103, stage);
            let mut other = closed("w-other", 104, WorkStage::Done);
            db.save(&mut finished, WorkChange::default()).unwrap();
            db.save(&mut other, WorkChange::default()).unwrap();
            say(&db, "PR #103은 어떻게 됐나요?");
            let mut response = turn(&[1], "reply");
            response["cites"] = json!(["w-last"]);
            *bot.outputs.lock().unwrap() = vec![json!([response]), json!([turn(&[3], "talk")])];
            run(&db, &bot).unwrap();
            say(&db, "그럼 끝났나요?");
            run(&db, &bot).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs.len(), 2);
            for input in inputs.iter() {
                let cards = input["cards"].as_array().unwrap();
                assert_eq!(cards.len(), 1);
                assert_eq!(cards[0]["id"], "w-last");
                assert_eq!(cards[0]["closed"], json!(stage));
                assert_eq!(
                    cards[0]["chunks"][0]["state"],
                    json!(finished.chunks[0].state)
                );
                assert_eq!(cards[0]["chunks"][0]["pr"], 103);
            }
            assert_eq!(db.said(1).unwrap()[0].work_id.as_deref(), Some("w-last"));
            assert_eq!(db.work("w-last").unwrap(), Some(finished));
            assert!(db.attempts(None).unwrap().is_empty());
        });
    }
}

#[test]
fn a_talk_or_multiple_citations_do_not_infer_a_finished_target() {
    for (action, cites) in [("talk", json!(["w-1"])), ("reply", json!(["w-1", "w-2"]))] {
        setup(|db, bot| {
            for n in [1, 2] {
                let mut w = closed(&format!("w-{n}"), n, WorkStage::Done);
                db.save(&mut w, WorkChange::default()).unwrap();
            }
            say(&db, "#1, #2의 상태는?");
            let mut response = turn(&[1], action);
            response["cites"] = cites;
            *bot.outputs.lock().unwrap() = vec![json!([response]), json!([turn(&[3], "talk")])];
            run(&db, &bot).unwrap();
            assert_eq!(db.said(1).unwrap()[0].work_id, None);
            say(&db, "끝났나요?");
            run(&db, &bot).unwrap();
            assert_eq!(bot.inputs.lock().unwrap()[1]["cards"], json!([]));
        });
    }
}

#[test]
fn a_finished_card_cannot_reopen_work_or_supply_a_decision() {
    for stage in [WorkStage::Done, WorkStage::Stopped] {
        setup(|db, bot| {
            let mut finished = closed("w-last", 103, stage);
            db.save(&mut finished, WorkChange::default()).unwrap();
            say(&db, "PR #103을 다시 할까요?");
            say(&db, "#103의 결정을 바꾸면요?");
            say(&db, "PR #103은 어떻게 됐나요?");
            let mut restart = turn(&[1], "plan");
            restart["workId"] = json!("w-last");
            let mut change = turn(&[2], "decide");
            change["workId"] = json!("w-last");
            change["answers"] = json!([{"decisionId": "d-store", "answer":"따로"}]);
            let mut cited = turn(&[3], "plan");
            cited["cites"] = json!(["w-last"]);
            *bot.outputs.lock().unwrap() = vec![json!([restart, change, cited])];
            run(&db, &bot).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(inputs[0]["cards"][0]["closed"], json!(stage));
            assert_eq!(inputs[0]["cards"][0]["chunks"][0]["pr"], 103);
            assert_eq!(db.works().unwrap(), [finished]);
            assert!(db.attempts(None).unwrap().is_empty());
        });
    }
}

#[test]
fn an_active_work_or_a_new_request_keeps_unaddressed_history_out_of_the_cards() {
    for active in [false, true] {
        setup(|db, bot| {
            let mut finished = closed("w-old", 108, WorkStage::Done);
            db.save(&mut finished, WorkChange::default()).unwrap();
            previous(&db, Some("w-old"));
            if active {
                db.save(&mut work(), WorkChange::default()).unwrap();
                say(&db, "완료했나요?");
            } else {
                say(&db, "새 업무를 적어 주세요");
            }
            *bot.outputs.lock().unwrap() = vec![json!([turn(&[2], "talk")])];
            run(&db, &bot).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            assert_eq!(
                inputs[0]["cards"].as_array().unwrap().len(),
                usize::from(active)
            );
            assert!(!inputs[0].to_string().contains("w-old"));
        });
    }
}

#[test]
fn finished_history_requires_the_same_repository_and_a_current_reference() {
    setup(|db, bot| {
        let mut older = closed("w-old", 108, WorkStage::Done);
        db.save(&mut older, WorkChange::default()).unwrap();
        let mut foreign = closed("w-foreign", 109, WorkStage::Done);
        foreign.repository.as_mut().unwrap().workspace = "/other".into();
        db.save(&mut foreign, WorkChange::default()).unwrap();
        previous(&db, Some("w-old"));
        previous(&db, None);
        say(&db, "저번에는 어땠나요?");
        say(&db, "PR #109의 상태를 알려 주세요");
        *bot.outputs.lock().unwrap() = vec![json!([turn(&[3, 4], "talk")])];
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs[0]["cards"], json!([]));
        assert_eq!(inputs[0]["more"], 0);
    });
}

#[test]
fn a_card_does_not_report_a_link_from_a_different_repository() {
    setup(|db, bot| {
        let mut w = work();
        w.chunks[1].pull.as_mut().unwrap().repository_id = "other".into();
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "지금 진행 중인 건 뭐예요?");
        *bot.outputs.lock().unwrap() = vec![json!([turn(&[1], "talk")])];
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        let chunk = &inputs[0]["cards"][0]["chunks"][0];
        assert_eq!(chunk["state"], "fixing");
        assert_eq!(chunk["pr"], Value::Null);
    });
}

#[test]
fn named_links_follow_speech_order_and_unseen_links_wait_for_another_batch() {
    setup(|db, bot| {
        let escaped = "\"\\\n".repeat(50);
        for n in 1..=11 {
            let mut w = work();
            w.id = format!("w-{n}");
            w.goal = escaped.clone();
            w.chunks[1].title = escaped.clone();
            w.chunks[1].pull.as_mut().unwrap().number = n;
            let mut attempt: Attempt =
                serde_json::from_value(fixture()["ledger"]["attempts"][1].clone()).unwrap();
            attempt.id = format!("a-{n}");
            attempt.work_id.clone_from(&w.id);
            let mut receipt: akra_domain::domain::akra_work::attempt::Receipt =
                serde_json::from_value(fixture()["ledger"]["receipts"][0].clone()).unwrap();
            receipt.attempt_id.clone_from(&attempt.id);
            receipt.line = escaped.replace('\n', "x");
            db.save(
                &mut w,
                WorkChange {
                    attempts: &[attempt],
                    receipt: Some(&receipt),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        for n in (1..=11).rev() {
            say(&db, &format!("PR #{n}은요? {}", "가".repeat(180)));
        }
        *bot.outputs.lock().unwrap() = vec![
            json!([turn(&(1..=10).collect::<Vec<_>>(), "reply")]),
            json!([turn(&[11], "reply")]),
        ];
        run(&db, &bot).unwrap();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0]["cards"][0]["chunks"][0]["pr"], 11);
        assert_eq!(inputs[0]["more"], 1);
        assert_eq!(inputs[0]["messages"].as_array().unwrap().len(), 10);
        assert_eq!(inputs[1]["messages"][0]["number"], 11);
        assert_eq!(inputs[1]["cards"][0]["chunks"][0]["pr"], 1);
    });
}

#[test]
fn pr_overflow_on_a_single_card_is_rebuilt_with_the_next_utterance_first() {
    setup(|db, bot| {
        let mut w = work();
        let template = w.chunks[1].clone();
        w.chunks = (1..=10)
            .map(|n| {
                let mut c = template.clone();
                c.id = format!("c-{n}");
                c.title = "여러 줄과 따옴표\"\n".repeat(5);
                c.pull.as_mut().unwrap().number = n;
                c
            })
            .collect();
        db.save(&mut w, WorkChange::default()).unwrap();
        for n in (1..=10).rev() {
            say(&db, &format!("PR #{n}"));
        }
        *bot.outputs.lock().unwrap() = (1..=10).map(|n| json!([turn(&[n], "reply")])).collect();
        run(&db, &bot).unwrap();
        for input in bot.inputs.lock().unwrap().iter() {
            let chunks = input["cards"][0]["chunks"].as_array().unwrap();
            for message in input["messages"].as_array().unwrap() {
                let n = 11 - message["number"].as_u64().unwrap();
                assert!(chunks.iter().any(|c| c["pr"] == n));
            }
        }
    });
}

fn asking(count: usize) -> Work {
    let mut w: Work = serde_json::from_value(
        fixture()["methods"]["read"]["results"]["deciding"]["works"][0]["work"].clone(),
    )
    .unwrap();
    w.id = "w-1".into();
    w.version = 0;
    let question = w.questions.pop().unwrap();
    let decision = w.decisions.pop().unwrap();
    for i in 0..count {
        let mut d = decision.clone();
        d.id = format!("choice-{i}");
        d.ask = format!("후기 물음 {i}");
        let mut q = question.clone();
        q.id = format!("q-{i}");
        q.decision_id = Some(d.id.clone());
        q.text = d.ask.clone();
        w.questions.push(q);
        w.decisions.push(d);
    }
    w
}

#[test]
fn one_turn_commits_two_answers_together_without_planning_or_spending() {
    setup(|db, bot| {
        let mut w = asking(3);
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "후기 물음 0은 아래, 후기 물음 1은 따로");
        let mut t = turn(&[1], "decide");
        t["workId"] = json!(w.id);
        t["answers"] = json!([{"decisionId":"choice-0","answer":"아래"},
            {"decisionId":"choice-1","answer":"따로"}]);
        *bot.outputs.lock().unwrap() = vec![json!([t])];
        run(&db, &bot).unwrap();
        run(&db, &bot).unwrap();
        let after = db.work(&w.id).unwrap().unwrap();
        assert_eq!(after.revision, w.revision + 1);
        assert_eq!(after.version, w.version + 1);
        assert_eq!(after.budget, w.budget);
        assert_eq!(after.goal, w.goal);
        assert_eq!(after.questions, w.questions[2..]);
        assert_eq!(after.decisions[..2], w.decisions[..2]);
        for (d, answer) in after.decisions[2..4].iter().zip(["아래", "따로"]) {
            assert_eq!(d.answer.as_deref(), Some(answer));
            assert_eq!(d.revision, after.revision);
        }
        assert_eq!(after.decisions[4], w.decisions[4]);
        assert!(db.attempts(None).unwrap().is_empty());
        let replies = db.said(1).unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].answers, vec![1]);
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0]["cards"][0]["decisions"][0][2], true);
    });
}

#[test]
fn invalid_second_choice_never_leaves_a_partial_answer() {
    for (id, answer) in [
        ("choice-1", " "),
        ("choice-0", "또 답"),
        ("unknown", "답"),
        ("choice-2", "잠김"),
        ("choice-39", "카드 밖"),
    ] {
        setup(|db, bot| {
            let mut w = asking(40);
            w.decisions[4].locked = true;
            db.save(&mut w, WorkChange::default()).unwrap();
            say(&db, "후기 물음 0은 아래, 나머지는 따로");
            let mut t = turn(&[1], "decide");
            t["workId"] = json!(w.id);
            t["answers"] = json!([{"decisionId":"choice-0","answer":"아래"},
                {"decisionId":id,"answer":answer}]);
            *bot.outputs.lock().unwrap() = vec![json!([t])];
            run(&db, &bot).unwrap();
            assert_eq!(db.works().unwrap(), vec![w]);
            assert!(db.attempts(None).unwrap().is_empty());
            assert_eq!(db.said(1).unwrap().len(), 1);
        });
    }
}

#[test]
fn a_blanket_delegation_reaches_even_omitted_questions_but_never_extends_budget() {
    setup(|db, bot| {
        let mut w = asking(24);
        w.budget.sends_left = 0;
        w.decisions[2].locked = true;
        let mut budget = w.questions[0].clone();
        budget.id = "budget".into();
        budget.decision_id = None;
        budget.text = "예산을 더 쓸까요?".into();
        w.questions.push(budget.clone());
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "안녕");
        say(&db, " 만드는 봇이 정한다. ");
        say(&db, "감사합니다");
        *bot.outputs.lock().unwrap() =
            vec![json!([turn(&[1], "talk")]), json!([turn(&[3], "talk")])];
        run(&db, &bot).unwrap();
        run(&db, &bot).unwrap();
        let after = db.work(&w.id).unwrap().unwrap();
        assert_eq!(after.questions, vec![w.questions[0].clone(), budget]);
        assert_eq!(after.decisions[..3], w.decisions[..3]);
        for d in &after.decisions[3..] {
            assert!(d.answer.as_ref().unwrap().contains("만드는 봇"));
            assert_eq!(d.revision, w.revision + 1);
        }
        assert_eq!(after.version, w.version + 1);
        assert_eq!(after.budget, w.budget);
        assert_eq!(after.goal, w.goal);
        assert!(db.attempts(None).unwrap().is_empty());
        let replies = db.said(3).unwrap();
        assert_eq!(replies.len(), 3);
        assert_eq!(replies[1].answers, vec![2]);
        assert_eq!(replies[1].work_id.as_ref(), Some(&w.id));
        assert!(replies[1].text.contains("23개"));
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0]["messages"].as_array().unwrap().len(), 1);
        assert_eq!(inputs[1]["messages"][0]["number"], 3);
    });
}

#[test]
fn an_ambiguous_delegation_does_not_guess_or_start_a_plan() {
    setup(|db, bot| {
        for i in 0..11 {
            let mut w = asking(if i == 0 || i == 10 { 2 } else { 0 });
            w.id = format!("w-{i}");
            db.save(&mut w, WorkChange::default()).unwrap();
        }
        let before = db.works().unwrap();
        say(&db, "만드는 봇이 정한다");
        run(&db, &bot).unwrap();
        assert_eq!(db.works().unwrap(), before);
        assert!(db.said(1).unwrap()[0].text.contains("어느 일"));
        assert!(db.attempts(None).unwrap().is_empty());
        assert!(bot.inputs.lock().unwrap().is_empty());
    });
}

#[test]
fn the_listener_cannot_replan_or_change_a_button_answer() {
    for action in ["plan", "decide"] {
        setup(|db, bot| {
            let mut w = asking(1);
            db.save(&mut w, WorkChange::default()).unwrap();
            db.say(&Said {
                read_pieces: Vec::new(),
                project_candidates: Vec::new(),
                project_id: None,
                question_number: None,
                number: 0,
                who: Speaker::Me,
                text: "기록한 선택".into(),
                at: 1,
                work_id: Some(w.id.clone()),
                workspace: Some("/work/sample-booking".into()),
                answers: vec![],
            })
            .unwrap();
            let mut t = turn(&[1], action);
            t["workId"] = json!(w.id);
            if action == "decide" {
                t["answers"] = json!([{"decisionId":"choice-0","answer":"변경"}]);
            }
            *bot.outputs.lock().unwrap() = vec![json!([t])];
            run(&db, &bot).unwrap();
            assert_eq!(db.works().unwrap(), vec![w]);
            assert!(db.attempts(None).unwrap().is_empty());
        });
    }
}

#[test]
fn two_named_long_questions_fit_before_history_and_a_partial_reply_changes_neither() {
    for complete in [false, true] {
        setup(|db, bot| {
            let mut w = asking(2);
            w.goal = "새 예약 절차와 후기 화면을 만듭니다. ".repeat(5);
            let a = "said-206/decision-101";
            let b = "said-206/decision-102";
            for (i, id) in [a, b].into_iter().enumerate() {
                w.decisions[i + 2].id = id.into();
                w.decisions[i + 2].ask = format!(
                    "{}번째 예약의 후기는 예약을 확정한 손님에게만 보일까요? 아니면 누구에게나 보일까요?",
                    i + 1
                );
                w.questions[i].decision_id = Some(id.into());
            }
            let attempt: Attempt =
                serde_json::from_value(fixture()["ledger"]["attempts"][0].clone()).unwrap();
            let mut receipt: akra_domain::domain::akra_work::attempt::Receipt =
                serde_json::from_value(fixture()["ledger"]["receipts"][0].clone()).unwrap();
            receipt.line = "이전 조사 결과입니다. ".repeat(6);
            db.save(
                &mut w,
                WorkChange {
                    attempts: &[attempt],
                    receipt: Some(&receipt),
                    said: None,
                },
            )
            .unwrap();
            say(&db, &format!("{a}는 예약자만, {b}는 누구나"));
            let mut t = turn(&[1], "decide");
            t["workId"] = json!(w.id);
            t["answers"] = json!([{"decisionId":a,"answer":"예약자만"}]);
            if complete {
                t["answers"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"decisionId":b,"answer":"누구나"}));
            }
            *bot.outputs.lock().unwrap() = vec![json!([t])];
            run(&db, &bot).unwrap();
            let inputs = bot.inputs.lock().unwrap();
            let card = &inputs[0]["cards"][0];
            assert_eq!(card["decisions"][0][0], a);
            assert_eq!(card["decisions"][1][0], b);
            let after = db.work(&w.id).unwrap().unwrap();
            if complete {
                assert!(after.questions.is_empty());
                assert_eq!(after.revision, w.revision + 1);
            } else {
                assert_eq!(after, w);
                assert!(db.said(1).unwrap()[0].text.contains("하나도 바꾸지"));
            }
        });
    }
}

#[test]
fn an_overflowing_set_of_open_questions_cannot_be_partially_committed() {
    setup(|db, bot| {
        let mut w = asking(30);
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "첫 번째는 아래에, 마지막은 따로");
        let mut t = turn(&[1], "decide");
        t["workId"] = json!(w.id);
        t["answers"] = json!([{"decisionId":"choice-0","answer":"아래에"}]);
        *bot.outputs.lock().unwrap() = vec![json!([t])];
        run(&db, &bot).unwrap();
        assert_eq!(db.works().unwrap(), vec![w]);
        assert!(db.said(1).unwrap()[0].text.contains("하나도 바꾸지"));
    });
}

#[test]
fn an_explicit_delegation_after_clarification_reaches_only_the_named_work() {
    setup(|db, bot| {
        let mut first = asking(23);
        let mut second = asking(2);
        second.id = "w-10".into();
        db.save(&mut first, WorkChange::default()).unwrap();
        db.save(&mut second, WorkChange::default()).unwrap();
        say(&db, "만드는 봇이 정한다");
        run(&db, &bot).unwrap();
        say(&db, "w-1의 물음은 모두 만드는 봇이 정한다");
        run(&db, &bot).unwrap();
        assert!(db.work("w-1").unwrap().unwrap().questions.is_empty());
        assert_eq!(db.work("w-10").unwrap().unwrap(), second);
        assert_eq!(db.said(3).unwrap()[0].answers, vec![3]);
        assert!(bot.inputs.lock().unwrap().is_empty());
    });
}

#[test]
fn changing_a_question_during_delegation_does_not_delegate_the_replacement() {
    setup(|db, bot| {
        let mut w = asking(3);
        db.save(&mut w, WorkChange::default()).unwrap();
        say(&db, "만드는 봇이 정한다");
        let service = ListenService::new(db.clone(), bot.clone(), bot.clone());
        service
            .drain(
                &ListenContext {
                    workspace: w.repository.as_ref().map(|r| r.workspace.0.clone()),
                    repository: Ok(w.repository.clone().unwrap()),
                    project: w.project.clone(),
                    budget: w.budget.clone(),
                    past: None,
                    later: Arc::new(|| ()),
                },
                &AtomicBool::new(false),
                Duration::from_secs(1),
                || {
                    let mut changed = db.work(&w.id).unwrap().unwrap();
                    changed.questions[0].text = "다른 물음".into();
                    changed.revision += 1;
                    db.save(&mut changed, WorkChange::default()).unwrap();
                    2
                },
                || (),
            )
            .unwrap();
        run(&db, &bot).unwrap();
        let after = db.work(&w.id).unwrap().unwrap();
        assert_eq!(after.revision, w.revision + 1);
        assert_eq!(after.decisions, w.decisions);
        assert_eq!(after.questions[0].text, "다른 물음");
        let replies = db.said(1).unwrap();
        assert_eq!(replies.len(), 1);
        assert!(replies[0].text.contains("바뀌었습니다"));
        assert!(bot.inputs.lock().unwrap().is_empty());
    });
}

#[test]
fn only_the_union_of_changed_dependencies_is_retired_in_one_revision() {
    setup(|db, bot| {
        let mut w = work();
        w.chunks.remove(0);
        let mut active = vec![];
        for (i, chunk) in w.chunks.iter_mut().enumerate() {
            let mut attempt: Attempt =
                serde_json::from_value(fixture()["ledger"]["attempts"][1].clone()).unwrap();
            attempt.id = format!("building-{i}");
            attempt.chunk_id = Some(chunk.id.clone());
            attempt.role = Role::Build;
            attempt.state = AttemptState::Thrown;
            chunk.needs.clear();
            chunk.attempt_id = Some(attempt.id.clone());
            chunk.state = ChunkState::Building;
            chunk.pull = None;
            active.push(attempt);
        }
        let mut child = w.chunks[0].clone();
        child.id = "c-dependent".into();
        child.keeps.clear();
        child.needs = vec![w.chunks[0].id.clone(), w.chunks[1].id.clone()];
        child.attempt_id = None;
        child.state = ChunkState::Waiting;
        w.chunks.push(child);
        db.save(
            &mut w,
            WorkChange {
                attempts: &active,
                ..Default::default()
            },
        )
        .unwrap();
        say(&db, "d-who 누구나, d-place 아래에, d-photo 그대로");
        let mut t = turn(&[1], "decide");
        t["workId"] = json!(w.id);
        t["answers"] = json!([{"decisionId":"d-who","answer":"누구나"},
            {"decisionId":"d-place","answer":"아래에"},{"decisionId":"d-photo","answer":"받지 않음"}]);
        *bot.outputs.lock().unwrap() = vec![json!([t])];
        run(&db, &bot).unwrap();
        let after = db.work(&w.id).unwrap().unwrap();
        assert_eq!(after.revision, w.revision + 1);
        assert_eq!(after.chunks[2], w.chunks[2]);
        assert_eq!(after.decisions[1], w.decisions[1]);
        for i in [0, 1, 3] {
            assert_eq!(after.chunks[i].state, ChunkState::Dropped);
            assert_eq!(after.chunks[i].revision, after.revision);
        }
        let attempts = db.attempts(Some(&w.id)).unwrap();
        assert!(attempts.contains(&active[2]));
        assert_eq!(
            attempts
                .iter()
                .filter(|a| a.state == AttemptState::Dropped)
                .count(),
            2
        );
    });
}
