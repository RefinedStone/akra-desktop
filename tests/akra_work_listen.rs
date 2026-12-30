//! Real local ledger, a scripted reader and no network or model.
use akra_domain::domain::akra_work::attempt::{Attempt, AttemptState, Role};
use akra_domain::domain::akra_work::engine::EngineSettings;
use akra_domain::domain::akra_work::{ChunkState, Said, Speaker, Work, WorkStage};
use akra_outbound::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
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

#[derive(Default)]
struct Bot {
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
        assert_eq!(r.output_schema["additionalProperties"], false);
        assert!(r.data.chars().count() <= 6000);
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
        let next = self.outputs.lock().unwrap().remove(0);
        anyhow::ensure!(!next.is_null(), "offline");
        Ok(json!({"turns":next}).to_string())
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

fn run(db: &Arc<SqliteAkraWorkStore>, bot: &Arc<Bot>) -> anyhow::Result<()> {
    let w = work();
    ListenService::new(db.clone(), bot.clone(), bot.clone()).drain(
        &ListenContext {
            workspace: w.repository.as_ref().map(|r| r.workspace.clone()),
            repository: w.repository,
            project: w.project,
            budget: w.budget,
        },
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
fn concurrent_wakes_claim_one_turn_and_no_plan_outside_budget() {
    setup(|db, bot| {
        say(&db, "한 번");
        *bot.outputs.lock().unwrap() = vec![json!([turn(&[1], "plan")])];
        let w = work();
        let mut context = ListenContext {
            workspace: w.repository.as_ref().map(|r| r.workspace.clone()),
            repository: w.repository,
            project: w.project,
            budget: w.budget,
        };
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
