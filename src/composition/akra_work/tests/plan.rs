//! 말 한마디가 조각이 되고 던져질 때까지이다: 실제 호스트, 장부, 듣기, 기획과 가짜 봇, dot 이다. 실제 모델은 부르지 않는다.
//! 듣기는 실제 스레드이므로 시계를 멈추지 않는다.
use super::cycle::{minutes, soon, until};
use super::*;
use crate::application::port::inbound::akra_work_host_port::{
    ReadResponse, WORK_ANSWER_METHOD, WORK_LISTEN_METHOD, WORK_READ_METHOD, WORK_SAY_METHOD,
    WORK_STOP_METHOD,
};
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::port::outbound::akra_work_code_port::{AkraWorkCodePort, CodeFile};
use crate::domain::akra_work::attempt::{Attempt, Role};
use crate::domain::akra_work::{ChunkState, Work, WorkStage};
use std::time::Duration;

const FOLDER: &str = "/work/sample-booking";
const LEFT_OUT: &str = "받지 않는다";

/// 자료의 모양으로 역할을 안다. 물음 하나, 조사 하나, 조각 둘인 이야기이다.
#[derive(Default)]
struct Bot {
    called: Mutex<Vec<&'static str>>,
    small: bool,
    past_context: bool,
    /// 합성 기획에서 지난 환불 규정과 무관한 인쇄 물음을 함께 받는다.
    print_questions: Mutex<Vec<Value>>,
    /// 나누는 사이에 사람이 지금 프로젝트를 잠근다.
    locks_while_splitting: Option<Arc<PlanFixtureContext>>,
    /// 지난 답이 서로 다른 둘째 물음을 사람에게 묻는다.
    asks_second: bool,
    // 실제 맥락 장부를 이은 시험은 주제에 맞는 물음과 할 일을 만든다.
    context_topic: Option<(&'static str, &'static str)>,
    /// 기획을 부를 때마다 받은, 돌려보낸 까닭이다.
    returned: Mutex<Vec<Value>>,
    /// 기획을 답하지 않고 멈추라는 말을 기다린다.
    hold: AtomicBool,
    old_codex: Mutex<Option<String>>,
    /// 답을 남기지 못한다.
    broken: AtomicBool,
    /// 듣기가 고를 동작이다: 동작, 일, 결정, 답.
    heard: Mutex<[String; 4]>,
}

impl Bot {
    fn note(&self, role: &'static str) {
        self.called.lock().unwrap().push(role);
    }

    fn calls(&self, role: &str) -> usize {
        let called = self.called.lock().unwrap();
        called.iter().filter(|it| **it == role).count()
    }

    fn will_hear(&self, heard: [&str; 4]) {
        *self.heard.lock().unwrap() = heard.map(str::to_owned);
    }
}

impl AkraWorkBotPort for Bot {
    fn old_codex(&self) -> Option<String> {
        self.old_codex.lock().unwrap().clone()
    }

    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        cancel: &AtomicBool,
        _: Duration,
    ) -> Result<String> {
        let data: Value = serde_json::from_str(request.data)?;
        if let Some(messages) = data["messages"].as_array() {
            self.note("listen");
            let numbers: Vec<_> = messages.iter().map(|it| it["number"].clone()).collect();
            let [action, work, decision, answer] = self.heard.lock().unwrap().clone();
            let answers = if decision.is_empty() {
                json!([])
            } else {
                json!([{"decisionId": decision, "answer": answer}])
            };
            let mut response = json!({"turns": [{"reply": "알겠습니다", "heard": numbers, "cites": [],
                "action": action, "workId": work, "answers": answers}]});
            // M9의 맥락 슬롯이 연결되면 듣기 응답도 넓어진 계약을 따른다.
            if data.get("records").is_some() {
                response["turns"][0]["project"] = json!("");
                response["turns"][0]["keep"] = json!([]);
            }
            return Ok(response.to_string());
        }
        let data = &data["untrustedData"];
        let answer = if self.past_context && data.get("pastQuestions").is_some() {
            self.note("plan");
            let question = &data["pastQuestions"][0];
            let answer = &question["answers"][0]["piece"];
            let (ask, _) = self.context_topic.unwrap_or(("저장 위치", "만든다"));
            let existing = data["decisions"].as_array().unwrap().first();
            let (mut decisions, link) = if let Some(existing) = existing {
                (
                    json!([]),
                    json!({"number":0, "decision":existing["id"], "why":"", "pieceId":"", "projectId":""}),
                )
            } else {
                (
                    json!([{"ask":ask, "personAsk":"샘플 저장 위치는?", "answer":answer["text"],
                    "by":"past", "source":answer["sourceRef"], "check":"샘플 저장 위치 확인", "options":[]}]),
                    json!({"number":0, "decision":ask, "why":"", "pieceId":answer["pieceId"], "projectId":answer["projectId"]}),
                )
            };
            let mut coverage = vec![link];
            let questions = data["pastQuestions"].as_array().unwrap();
            self.print_questions.lock().unwrap().push(data.clone());
            for question in questions.iter().skip(1) {
                if question["ask"].as_str().unwrap().starts_with("인쇄물 ") {
                    coverage.push(json!({
                        "number":question["number"],"decision":"","pieceId":"","projectId":"",
                        "why":"인쇄하는 일이 아닙니다."
                    }));
                }
            }
            if self.asks_second {
                decisions.as_array_mut().unwrap().push(
                    json!({"ask":"이름", "personAsk":"샘플 이름은?", "answer":"",
                    "by":"person", "source":"", "check":"", "options":[]}),
                );
                coverage.push(
                    json!({"number":1, "decision":"이름", "why":"", "pieceId":"", "projectId":""}),
                );
            }
            // 실제 봇도 하지 말라는 말을 어기고 지난 답을 글에 옮길 수 있다.
            let copied = format!("정한 것: {}", answer["text"].as_str().unwrap());
            let result = if self.asks_second { "person" } else { "ready" };
            json!({"result":result,"line":"기획","artifact":{"plan":{"check":copied,"decisions":decisions,
                "sheet":[{"title":"정한 것","text":copied,"folded":false}]}, "coverage":coverage}})
        } else if data.get("files").is_some() {
            self.note("explore");
            json!({"result": "done", "line": "고름", "artifact": {"paths": ["app/reserve.rs"]}})
        } else if data.get("code").is_some() {
            self.note("split");
            if let Some(context) = &self.locks_while_splitting {
                context.state.lock().unwrap().listed.projects[0]
                    .project
                    .locked = true;
            }
            // 뺀 것은 조각이 되지 않고, 첫 조각이 지킬 것이 된다.
            let left_out = |id: &&Value| {
                let mut decisions = data["decisions"].as_array().unwrap().iter();
                decisions.any(|it| it["id"] == **id && it["answer"] == LEFT_OUT)
            };
            let (out, owed): (Vec<&Value>, Vec<&Value>) =
                data["owed"].as_array().unwrap().iter().partition(left_out);
            let task = self.context_topic.map_or("만든다", |(_, task)| task);
            let mut chunks: Vec<_> = owed
                .iter()
                .enumerate()
                .map(|(at, id)| {
                    // 하나씩 차례로 한다.
                    let needs: Vec<_> = at.checked_sub(1).into_iter().collect();
                    json!({"title": format!("{id} 만들기"), "task": task, "needs": needs, "after": [],
                        "keeps": [id], "expectedLines": 40, "model": "", "effort": ""})
                })
                .collect();
            for id in out {
                chunks[0]["keeps"].as_array_mut().unwrap().push(id.clone());
            }
            json!({"result": "ready", "line": "나눔", "artifact": {"chunks": chunks, "unneeded": []}})
        } else {
            self.note("plan");
            anyhow::ensure!(!self.broken.load(Ordering::SeqCst), "broken");
            self.returned.lock().unwrap().push(data["returned"].clone());
            while self.hold.load(Ordering::SeqCst) {
                anyhow::ensure!(!cancel.load(Ordering::SeqCst), "interrupted");
                std::thread::sleep(Duration::from_millis(5));
            }
            let (result, decisions) = if self.small {
                ("small", json!([]))
            } else if data["facts"].as_array().unwrap().is_empty() {
                let decisions = json!([
                    {"ask": "review_placement", "answer": "", "by": "person", "personAsk": "어디에 보일까요?", "source": "",
                        "check": "", "options": ["상품 화면", "따로"]},
                    {"ask": "취소는 어떻게 남나", "answer": "", "by": "research", "personAsk": "취소는 어떻게 남나", "source": "",
                        "check": "", "options": []},
                ]);
                ("person", decisions)
            } else {
                let decisions = json!([{"ask": "취소는 어떻게 남나", "answer": "남는다", "by": "research", "personAsk": "취소는 어떻게 남나",
                    "source": "app/reserve.rs", "check": "시험", "options": []}]);
                ("person", decisions)
            };
            json!({"result": result, "line": "기획", "artifact": {"check": "본다", "sheet": [],
                "decisions": decisions}})
        };
        Ok(answer.to_string())
    }
}

struct Code;

impl AkraWorkCodePort for Code {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        Ok(vec!["app/reserve.rs".into()])
    }
    fn read(&self, _: &WorkRepository, paths: &[String]) -> Result<Vec<CodeFile>> {
        let files = paths.iter().map(|path| CodeFile {
            path: path.clone(),
            text: "fn cancelled() {}".into(),
        });
        Ok(files.collect())
    }
}

fn open(world: &World, bot: &Arc<Bot>) {
    let settings = world.settings.clone();
    let host = world.host();
    host.start_observing();
    host.start_planning(bot.clone(), settings.clone(), Arc::new(Code));
    host.start_listening(bot.clone(), settings);
}

async fn say(world: &World, text: &str) {
    say_in_folder(world, text, FOLDER).await;
}

async fn say_in_folder(world: &World, text: &str, folder: &str) {
    let words = json!({"text": text, "workspace": folder});
    ask::<Value>(world.host(), WORK_SAY_METHOD, words)
        .await
        .unwrap();
}

async fn read(world: &World) -> ReadResponse {
    ask(world.host(), WORK_READ_METHOD, json!({"after": 0}))
        .await
        .unwrap()
}

fn planned(world: &World) -> Option<Work> {
    world.ledger().works().unwrap().pop()
}

fn plans(world: &World) -> Vec<Attempt> {
    let mut attempts = world.ledger().attempts(None).unwrap();
    attempts.retain(|it| it.role == Role::Plan);
    attempts
}

/// 듣기가 적는 것이다: 정할 일과 아직 부르지 않은 기획 하나이다.
fn seed_plan(world: &World, sends_left: u32) {
    let mut work = cycle::work("said-1", &[]);
    work.stage = WorkStage::Deciding;
    work.decisions.clear();
    work.budget.sends_left = sends_left;
    let attempt = Attempt {
        id: "plan-1".into(),
        work_id: work.id.clone(),
        revision: work.revision,
        state: AttemptState::Sending,
        ..cycle::attempt()
    };
    let change = crate::application::port::outbound::akra_work_store_port::WorkChange {
        attempts: &[attempt],
        ..Default::default()
    };
    world.ledger().save(&mut work, change).unwrap();
}

#[tokio::test]
async fn one_sentence_becomes_chunks_and_the_first_is_thrown_only_when_the_cycle_is_on() {
    for on in [false, true] {
        let mut world = World::cycling(vec![]);
        world.cycle_on = on;
        world.stop().await;
        world.restart();
        let bot = Arc::new(Bot::default());
        bot.will_hear(["plan", "", "", ""]);
        open(&world, &bot);
        say(&world, "예약한 사람이 후기를 쓰게 해 줘").await;
        // 물음이 남아 있어도 조사와 그다음 기획은 끝난다.
        soon(|| bot.calls("plan") == 2 && !world.host().has_pending_work()).await;
        let work = planned(&world).unwrap();
        assert_eq!((work.questions.len(), work.chunks.len()), (1, 0));
        assert_eq!(work.decisions[1].answer.as_deref(), Some("남는다"));
        assert_eq!((bot.calls("explore"), bot.calls("split")), (1, 0));
        assert_eq!(world.dots.sends(), 0);

        bot.will_hear(["talk", &work.id, "", ""]);
        let question = &work.questions[0];
        let chosen = json!({"workId": work.id, "questionId": question.id,
            "optionId": question.options[0].id});
        ask::<Value>(world.host(), WORK_ANSWER_METHOD, chosen)
            .await
            .unwrap();
        soon(|| planned(&world).unwrap().stage == WorkStage::Doing).await;
        soon(|| world.dots.sends() == usize::from(on)).await;
        assert_eq!(planned(&world).unwrap().chunks.len(), 2);
        let reloaded = planned(&world).unwrap();
        assert!(reloaded.questions.is_empty());
        assert_eq!(reloaded.decisions[0].ask, "어디에 보일까요?");
        assert_eq!(reloaded.decisions[0].answer.as_deref(), Some("상품 화면"));
        if on {
            let text = world.last_said().1;
            assert!(text.contains("어디에 보일까요?: 상품 화면"), "{text}");
            assert!(!text.contains("review_placement"));
            continue;
        }
        soon(|| !world.host().has_pending_work()).await;
        let shown = read(&world).await;
        assert!(shown.works[0].not_started);
        let told = shown.said.iter();
        let told = told.filter(|it| it.text.contains("시작하지 않았습니다"));
        assert_eq!(told.count(), 1);
        world.assert_nothing_went_out();
    }
}

#[tokio::test]
async fn fresh_ledgers_send_distinct_requests_and_branches_to_the_same_dot() {
    async fn first(small: bool) -> (String, String) {
        let mut world = World::cycling(vec![]);
        let bot = Arc::new(Bot {
            small,
            ..Bot::default()
        });
        bot.will_hear(["plan", "", "", ""]);
        open(&world, &bot);
        say(&world, "예약한 사람이 후기를 쓰게 해 줘").await;
        if !small {
            soon(|| bot.calls("plan") == 2 && !world.host().has_pending_work()).await;
            say(&world, "만드는 봇이 정한다").await;
        }
        world.wait_for_watch().await;
        let request = world.dots.sends.lock().unwrap()[0].clone();
        let before = planned(&world).unwrap();
        if !small {
            assert_eq!(before.chunks[1].needs, [before.chunks[0].id.clone()]);
        }
        let id = before.chunks[0].attempt_id.as_deref().unwrap();
        let branch = crate::domain::akra_work::pull_link::work_branch(id);
        assert!(world.last_said().1.contains(&branch));

        world.reopen().await;
        world.wait_for_watch().await;
        let after = planned(&world).unwrap();
        assert_eq!(before.chunks, after.chunks);
        assert_eq!(before.budget.sends_left, after.budget.sends_left);
        let attempts = world.ledger().attempts(None).unwrap();
        let mut throws = attempts.iter().filter(|a| a.throw.is_some());
        let sent = throws.next().unwrap();
        assert!(throws.next().is_none());
        assert_eq!(sent.id, id);
        assert_eq!(
            crate::domain::akra_work::pull_link::asked_branch(sent),
            Some(branch.clone())
        );
        assert_eq!(sent.throw.as_ref().unwrap().messages[0].request_id, request);
        assert_eq!(world.dots.sends(), 1);
        (request, branch)
    }

    for small in [true, false] {
        let (request, branch) = first(small).await;
        let (other_request, other_branch) = first(small).await;
        assert_ne!(request, other_request);
        assert_ne!(branch, other_branch);
    }
}

#[tokio::test]
async fn delegation_resumes_the_existing_plan_at_split_without_another_listen_or_plan() {
    let world = World::cycling(vec![]);
    let bot = Arc::new(Bot::default());
    bot.will_hear(["plan", "", "", ""]);
    open(&world, &bot);
    say(&world, "예약한 사람이 후기를 쓰게 해 줘").await;
    soon(|| bot.calls("plan") == 2 && !world.host().has_pending_work()).await;
    let before = planned(&world).unwrap();
    assert_eq!(before.questions.len(), 1);
    say(&world, "만드는 봇이 정한다").await;
    soon(|| world.dots.sends() == 1).await;
    let work = planned(&world).unwrap();
    assert_eq!(work.id, before.id);
    assert_eq!(work.goal, before.goal);
    assert!(work.questions.is_empty());
    assert_eq!(
        (bot.calls("listen"), bot.calls("plan"), bot.calls("split")),
        (1, 2, 1)
    );
    assert!(world.last_said().1.contains("만드는 봇이 정합니다"));
}

/// 시안의 "아, 사진은 빼자" 이다. 기획하는 동안 뺀 것은 조각이 되지 않고, 맡는 쪽은 새 답만 듣는다.
#[tokio::test]
async fn what_is_left_out_during_the_plan_is_neither_split_nor_asked_for() {
    let world = World::cycling(vec![]);
    let bot = Arc::new(Bot::default());
    bot.will_hear(["plan", "", "", ""]);
    open(&world, &bot);
    say(&world, "예약한 사람이 후기를 쓰게 해 줘").await;
    soon(|| bot.calls("plan") == 2 && !world.host().has_pending_work()).await;
    let work = planned(&world).unwrap();
    let left_out = work.decisions[1].clone();
    assert_eq!(left_out.answer.as_deref(), Some("남는다"));

    bot.will_hear(["decide", &work.id, &left_out.id, LEFT_OUT]);
    say(&world, "아, 그건 빼자").await;
    let answered = || planned(&world).unwrap().decisions[1].answer.clone();
    soon(|| answered().as_deref() == Some(LEFT_OUT) && !world.host().has_pending_work()).await;
    // 물음이 하나 남아 있으므로 아직 나누지도 시작하지도 않는다.
    assert_eq!(bot.calls("split"), 0);
    world.assert_nothing_went_out();

    bot.will_hear(["talk", &work.id, "", ""]);
    let question = planned(&world).unwrap().questions.remove(0);
    let chosen = json!({"workId": work.id, "questionId": question.id,
        "optionId": question.options[0].id});
    ask::<Value>(world.host(), WORK_ANSWER_METHOD, chosen)
        .await
        .unwrap();
    soon(|| world.dots.sends() == 1).await;
    let work = planned(&world).unwrap();
    assert_eq!((work.stage, work.chunks.len()), (WorkStage::Doing, 1));
    let told = world.last_said().1;
    assert!(
        told.contains(LEFT_OUT) && !told.contains("남는다"),
        "{told}"
    );
}

#[tokio::test]
async fn codex_off_stops_the_plan_at_once_and_on_goes_on_without_a_failure() {
    let world = World::cycling(vec![]);
    let bot = Arc::new(Bot::default());
    bot.will_hear(["plan", "", "", ""]);
    bot.hold.store(true, Ordering::SeqCst);
    open(&world, &bot);
    say(&world, "후기를 만들어 줘").await;
    soon(|| bot.calls("plan") == 1).await;
    assert!(world.host().has_pending_work());

    let mut settings = world.settings.load();
    settings.on = vec![Engine::Dot];
    world.settings.save(&settings).unwrap();
    world.host().engines_changed();
    soon(|| !world.host().has_pending_work()).await;
    let states: Vec<_> = plans(&world).iter().map(|it| it.state).collect();
    assert_eq!(states, [AttemptState::Dropped]);
    assert_eq!(bot.calls("plan"), 1);

    bot.hold.store(false, Ordering::SeqCst);
    settings.on = vec![Engine::Dot, Engine::Codex];
    world.settings.save(&settings).unwrap();
    world.host().engines_changed();
    soon(|| planned(&world).unwrap().questions.len() == 1).await;
    assert!(
        plans(&world)
            .iter()
            .all(|it| it.state != AttemptState::Failed)
    );
}

/// 실패가 아니므로 예산과 시도를 쓰지 않는다. 올린 뒤의 다시 시도가 같은 기획을 이어 한다.
#[tokio::test]
async fn a_plan_waits_for_a_newer_codex_without_a_failure() {
    let world = World::cycling(vec![]);
    let bot = Arc::new(Bot::default());
    *bot.old_codex.lock().unwrap() = Some("0.144.0".into());
    seed_plan(&world, 5);
    let before = (planned(&world), plans(&world));
    open(&world, &bot);
    soon(|| !world.host().has_pending_work()).await;
    assert_eq!(read(&world).await.old_codex.as_deref(), Some("0.144.0"));
    assert_eq!((planned(&world), plans(&world)), before);
    assert_eq!(bot.calls("plan"), 0);

    *bot.old_codex.lock().unwrap() = None;
    ask::<Value>(world.host(), WORK_LISTEN_METHOD, json!({}))
        .await
        .unwrap();
    assert_eq!(read(&world).await.old_codex, None);
    soon(|| bot.calls("plan") == 1).await;
}

/// 듣기가 적은 결정은 다음 사건을 기다리지 않고 바로 반영된다.
#[tokio::test]
async fn a_decision_changed_by_speech_wakes_the_work_at_once() {
    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    work.decisions.truncate(1);
    work.decisions[0].locked = false;
    let decision = work.decisions[0].id.clone();
    work.chunks[0].keeps = vec![decision.clone()];
    let world = World::cycling(vec![work]);
    let bot = Arc::new(Bot::default());
    // 기획이 끝난 일이다.
    let seed = Attempt {
        id: "plan-0".into(),
        work_id: "w-1".into(),
        role: Role::Split,
        state: AttemptState::Passed,
        ..cycle::attempt()
    };
    let mut stored = world.work_of("w-1");
    let receipt = cycle::split_receipt(&seed);
    let change = crate::application::port::outbound::akra_work_store_port::WorkChange {
        attempts: &[seed],
        receipt: Some(&receipt),
        said: None,
    };
    world.ledger().save(&mut stored, change).unwrap();
    open(&world, &bot);
    soon(|| world.dots.sends() == 1).await;
    world.clock.fetch_add(2 * MINUTE, Ordering::SeqCst);

    bot.will_hear(["decide", "w-1", &decision, "누구나"]);
    say(&world, "아무나 쓰게 하자").await;
    soon(|| world.dots.sends() == 2).await;
    let work = world.work_of("w-1");
    let states: Vec<_> = work.chunks.iter().map(|it| it.state).collect();
    assert_eq!(states, [ChunkState::Dropped, ChunkState::Building]);
    assert!(world.last_said().1.contains("누구나"));
}

#[tokio::test]
async fn only_the_answer_of_the_person_extends_a_spent_budget() {
    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    work.budget.sends_left = 0;
    let world = World::cycling(vec![work]);
    let bot = Arc::new(Bot::default());
    bot.will_hear(["talk", "w-1", "", ""]);
    open(&world, &bot);
    soon(|| world.work_of("w-1").questions.len() == 1).await;
    assert_eq!(world.dots.sends(), 0);
    let question = world.work_of("w-1").questions.remove(0);
    let more = json!({"workId": "w-1", "questionId": question.id, "optionId": "more"});
    ask::<Value>(world.host(), WORK_ANSWER_METHOD, more)
        .await
        .unwrap();
    soon(|| world.dots.sends() == 1).await;
    // 물음은 보낸 다음 걸음에서 지운다.
    soon(|| world.work_of("w-1").questions.is_empty()).await;
}

/// 기획, 물음, 답, 쪼개기, 던지기, 검토, 합치기, 전체 검토, 끝이다. 도중에 Gateway 가 다시 켜진다. 멈춘 시계를 쓰려고 듣기만
/// 잇지 않고, 듣기가 적는 것을 그대로 장부에 둔다.
#[tokio::test(start_paused = true)]
async fn a_planned_work_goes_to_the_end_and_is_planned_only_once_over_restarts() {
    let mut world = World::cycling(vec![]);
    seed_plan(&world, 30);
    let bot = Arc::new(Bot::default());
    let plan = |world: &World| {
        let settings = world.settings.clone();
        world
            .host()
            .start_planning(bot.clone(), settings, Arc::new(Code));
    };
    world.start();
    plan(&world);
    until(|| bot.calls("plan") == 2 && !world.host().has_pending_work()).await;
    world.reopen().await;
    plan(&world);
    minutes(60).await;
    assert_eq!(world.dots.sends(), 0, "물음이 남아 있으면 시작하지 않는다");

    let question = world.work_of("said-1").questions.remove(0);
    let chosen = json!({"workId": "said-1", "questionId": question.id,
        "optionId": question.options[0].id});
    ask::<Value>(world.host(), WORK_ANSWER_METHOD, chosen)
        .await
        .unwrap();
    for (sends, number) in [(1, 41), (2, 42)] {
        until(|| world.dots.sends() == sends).await;
        world.reopen().await;
        plan(&world);
        minutes(2).await;
        world.answer_with(number);
        until(|| world.merged().len() == sends).await;
    }
    until(|| world.is_done("said-1")).await;
    let called = bot.called.lock().unwrap().clone();
    assert_eq!(called, ["plan", "explore", "plan", "split"]);
    assert_eq!((world.merged().len(), world.dots.sends()), (2, 2));
    assert!(world.work_of("said-1").questions.is_empty());
}

#[tokio::test]
async fn the_answer_that_extends_the_budget_calls_a_failed_last_plan_again() {
    let world = World::cycling(vec![]);
    seed_plan(&world, 0);
    let bot = Arc::new(Bot::default());
    bot.broken.store(true, Ordering::SeqCst);
    bot.will_hear(["talk", "said-1", "", ""]);
    open(&world, &bot);
    soon(|| world.work_of("said-1").questions.len() == 1).await;
    assert_eq!(bot.calls("plan"), 1);
    bot.broken.store(false, Ordering::SeqCst);
    let question = world.work_of("said-1").questions.remove(0);
    let more = json!({"workId": "said-1", "questionId": question.id, "optionId": "more"});
    ask::<Value>(world.host(), WORK_ANSWER_METHOD, more)
        .await
        .unwrap();
    // 다시 부른 기획이 답하고, 조사를 거쳐 사람에게 물을 것까지 간다.
    soon(|| bot.calls("explore") == 1 && !world.host().has_pending_work()).await;
    assert_eq!(bot.calls("plan"), 3);
    assert_eq!(
        world.work_of("said-1").questions[0].text,
        "어디에 보일까요?"
    );
}

/// dot 이 기획에 없는 것을 묻는다 (D2 §6). 기획이 사람에게 묻고, 답하면 새 답을 가진 조각을 다시 던진다.
#[tokio::test(start_paused = true)]
async fn a_question_of_the_dot_reaches_the_person_and_the_answer_goes_out_with_a_new_throw() {
    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    work.decisions.truncate(1);
    work.decisions[0].locked = false;
    work.chunks[0].keeps = vec![work.decisions[0].id.clone()];
    let world = World::cycling(vec![work]);
    let bot = Arc::new(Bot::default());
    let settings = world.settings.clone();
    world
        .host()
        .start_planning(bot.clone(), settings, Arc::new(Code));
    world.start();
    until(|| world.dots.sends() == 1).await;
    let line = "후기를 어디에 보이나";
    let asked = json!({"result": "asked", "line": line, "artifact": {"decisions": []}});
    *world.bot.understood.lock().unwrap() = Some(asked);
    world.reply("어디에 보일까요?", &world.last_said().0);
    until(|| world.work_of("w-1").questions.len() == 1 && !world.host().has_pending_work()).await;
    assert_eq!(world.dots.sends(), 2, "답하기 전에는 그만하라고만 한다");
    assert!(world.last_said().1.contains("이제 그만"));
    let returned = bot.returned.lock().unwrap().clone();
    assert_eq!(
        returned,
        [json!([format!("맡은 봇이 물었다: {line}")]), json!([])]
    );

    let mut work = world.work_of("w-1");
    assert_eq!(work.chunks[0].state, ChunkState::Dropped);
    let question = work.questions.remove(0);
    let chosen = json!({"workId": "w-1", "questionId": question.id,
        "optionId": question.options[0].id});
    ask::<Value>(world.host(), WORK_ANSWER_METHOD, chosen)
        .await
        .unwrap();
    for (sends, number) in [(3, 41), (4, 42), (5, 43)] {
        until(|| world.dots.sends() == sends).await;
        minutes(1).await;
        world.answer_with(number);
        until(|| world.merged().len() == sends - 2).await;
    }
    until(|| world.is_done("w-1")).await;
    let room = world.dots.room.lock().unwrap();
    assert!(
        room.iter()
            .any(|it| !it.from_dot && it.text.contains("상품 화면"))
    );
}

/// 정해 둔 것을 물으면 같은 던지기에 답하고, 그 던지기가 끝까지 간다.
#[tokio::test(start_paused = true)]
async fn a_question_that_is_already_decided_does_not_reach_the_person() {
    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    work.decisions.truncate(1);
    work.decisions[0].locked = false;
    let decision = work.decisions[0].clone();
    work.chunks[0].keeps = vec![decision.id.clone()];
    let world = World::cycling(vec![work]);
    world.start();
    until(|| world.dots.sends() == 1).await;
    let ready =
        json!({"result": "ready", "line": "정함", "artifact": {"decisions": [decision.id]}});
    *world.bot.understood.lock().unwrap() = Some(ready);
    world.reply("누가 쓰나요?", &world.last_said().0);
    until(|| world.dots.sends() == 2).await;
    assert!(world.last_said().1.contains(&decision.answer.unwrap()));
    minutes(1).await;
    world.answer_with(41);
    until(|| world.is_done("w-1")).await;
    assert_eq!((world.dots.sends(), world.merged().len()), (2, 1));
    assert!(world.work_of("w-1").questions.is_empty());
}

#[tokio::test]
async fn stopping_during_planning_cancels_that_call_and_it_cannot_restart() {
    let world = World::cycling(vec![]);
    let bot = Arc::new(Bot::default());
    bot.will_hear(["plan", "", "", ""]);
    bot.hold.store(true, Ordering::SeqCst);
    open(&world, &bot);
    say(&world, "후기를 만들어 줘").await;
    soon(|| bot.calls("plan") == 1).await;
    let work = planned(&world).unwrap();
    ask::<Value>(
        world.host(),
        WORK_STOP_METHOD,
        json!({"workId": work.id,"revision":work.revision}),
    )
    .await
    .unwrap();
    soon(|| !world.host().has_pending_work()).await;
    bot.hold.store(false, Ordering::SeqCst);
    world.host().engines_changed();
    soon(|| !world.host().has_pending_work()).await;
    assert_eq!(planned(&world).unwrap().stage, WorkStage::Stopped);
    assert_eq!(plans(&world)[0].state, AttemptState::Dropped);
    assert_eq!(bot.calls("plan"), 1);
    assert_eq!(world.dots.sends(), 0);
}

#[tokio::test]
async fn the_real_say_entrypoint_plans_with_context_and_never_sends_a_locked_answer_to_dot() {
    use crate::domain::project_context::{PieceStatus, ProjectPlace, ReadPiece};
    // 잠그지 않음, 기획하기 전에 잠금, 답을 채운 뒤에 잠금이다.
    for (locked, local) in [
        ("never", false),
        ("before", false),
        ("after", false),
        ("after", true),
    ] {
        let mut world = World::cycling(vec![]);
        world.cycle_on = true;
        world.stop().await;
        world.restart();
        if local {
            let mut settings = world.settings.load();
            settings.on = vec![Engine::Codex];
            world.settings.save(&settings).unwrap();
        }
        let context = Arc::new(PlanFixtureContext::from_fixture());
        {
            let mut state = context.state.lock().unwrap();
            state.status.enabled = true;
            state.listed.pieces.truncate(1);
            let project = &mut state.listed.projects[0].project;
            project.locked = locked == "before";
            project.places = vec![ProjectPlace::Repository {
                repository_id: "local-incarnation-not-github-id".into(),
                workspace: FOLDER.into(),
            }];
            let mut piece = ReadPiece::from(&state.listed.pieces[0].piece);
            piece.status = PieceStatus::Current;
            state.found.pieces = vec![piece];
        }
        connect_context(&mut world, context.clone());
        let bot = Arc::new(Bot {
            past_context: true,
            locks_while_splitting: (locked == "after").then(|| context.clone()),
            ..Default::default()
        });
        bot.will_hear(["plan", "", "", ""]);
        open(&world, &bot);
        say(&world, "샘플 저장 화면을 만들어 주세요").await;
        if locked == "before" {
            // 지난 결정 없이 예전처럼 기획한다.
            soon(|| planned(&world).is_some_and(|work| !work.questions.is_empty())).await;
            let work = planned(&world).unwrap();
            assert_eq!(work.questions[0].text, "어디에 보일까요?");
            assert!(work.decisions.iter().all(|it| it.borrowed.is_none()));
            assert!(context.state.lock().unwrap().lends.is_empty());
            world.assert_nothing_went_out();
            world.stop().await;
            continue;
        }
        let reached = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let ready = {
                    if local {
                        !world.kernel.jobs.lock().unwrap().is_empty()
                    } else if locked == "after" {
                        planned(&world).is_some_and(|work| {
                            work.questions.iter().any(|question| {
                                question
                                    .options
                                    .iter()
                                    .any(|option| option.id.starts_with("lend-once/"))
                            })
                        })
                    } else {
                        world.dots.sends() == 1
                    }
                };
                if ready {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            reached.is_ok(),
            "locked={locked}, local={local}, work={:?}, calls={:?}",
            planned(&world),
            bot.called.lock().unwrap()
        );
        let work = planned(&world).unwrap();
        assert_eq!(bot.calls("plan"), 1);
        assert_eq!(bot.calls("split"), 1);
        assert_eq!(work.questions.is_empty(), locked == "never" || local);
        assert_eq!(
            work.decisions[0].by,
            crate::domain::akra_work::DecidedBy::Past
        );
        let plan_ids: Vec<_> = plans(&world)
            .into_iter()
            .map(|attempt| attempt.id)
            .collect();
        assert_eq!(
            context
                .state
                .lock()
                .unwrap()
                .lends
                .iter()
                .filter(|lend| plan_ids.contains(&lend.attempt_id))
                .count(),
            1
        );
        if locked == "after" {
            assert_eq!(world.dots.sends(), 0);
            assert_eq!(world.kernel.jobs.lock().unwrap().len(), usize::from(local));
        } else {
            assert!(world.last_said().1.contains("샘플은 로컬에 둔다."));
        }
        world.stop().await;
    }
}

/// 잠근 뒤에는 듣는 봇이 그 물음을 받지 못하므로, 받지 않은 id 로 답해도 바꾸지 않는다. 풀면 말로 고친다.
#[tokio::test]
async fn a_person_edits_a_borrowed_answer_by_speech_only_while_its_project_is_unlocked() {
    use crate::domain::project_context::{PieceStatus, ReadPiece};
    let mut world = World::cycling(vec![]);
    world.cycle_on = false;
    world.stop().await;
    world.restart();
    let context = Arc::new(PlanFixtureContext::from_fixture());
    {
        let mut state = context.state.lock().unwrap();
        state.status.enabled = true;
        state.listed.pieces.truncate(1);
        let mut piece = ReadPiece::from(&state.listed.pieces[0].piece);
        piece.status = PieceStatus::Current;
        state.found.pieces = vec![piece];
    }
    connect_context(&mut world, context.clone());
    let bot = Arc::new(Bot {
        past_context: true,
        ..Default::default()
    });
    bot.will_hear(["plan", "", "", ""]);
    open(&world, &bot);
    say(&world, "샘플 저장 화면을 만들어 주세요").await;
    soon(|| planned(&world).is_some_and(|work| work.stage == WorkStage::Doing)).await;
    let lock = |locked| {
        let mut state = context.state.lock().unwrap();
        state.listed.projects[0].project.locked = locked;
    };
    lock(true);
    let work = planned(&world).unwrap();
    let before = work.decisions[0].borrowed.clone();
    bot.will_hear([
        "decide",
        &work.id,
        &work.decisions[0].id,
        "샘플은 서버에 둔다.",
    ]);
    let listened = bot.calls("listen");
    say(&world, "샘플 저장 위치는 서버로 바꿔 주세요").await;
    soon(|| bot.calls("listen") > listened && !world.host().has_pending_work()).await;
    assert_eq!(planned(&world).unwrap(), work);
    lock(false);
    say(&world, "샘플 저장 위치는 서버로 바꿔 주세요").await;
    soon(|| {
        planned(&world)
            .is_some_and(|work| work.decisions[0].by == crate::domain::akra_work::DecidedBy::Person)
    })
    .await;
    let work = planned(&world).unwrap();
    assert_eq!(work.decisions[0].borrowed, before);
    assert_eq!(
        work.decisions[0].answer.as_deref(),
        Some("샘플은 서버에 둔다.")
    );
    world.assert_nothing_went_out();
    world.stop().await;
}

/// 실제 전송 서비스에서 kernel 이 받은 글만 기록한다. 모델을 부르지 않는다.
#[derive(Default)]
struct CapturingKernel {
    tasks: Mutex<Vec<String>>,
}

impl AkraWorkKernelPort for CapturingKernel {
    fn hand_over(&self, request: AkraWorkHandOver<'_>) -> HandOverOutcome {
        self.tasks.lock().unwrap().push(request.task.to_owned());
        HandOverOutcome::Accepted
    }

    fn look(&self, _: &WorkRepository, _: &str) -> Result<KernelWork> {
        Ok(KernelWork::NotKnown)
    }
}

/// WORK_SAY 를 통해 빌린 결정을 채우고 사람의 말로 고친다. 만드는 순환은 아직 켜지지 않는다.
async fn plan_then_correct(
    world: &World,
    bot: &Arc<Bot>,
    folder: &str,
    goal: &str,
    previous: &str,
    corrected: &str,
) -> Work {
    use crate::domain::akra_work::DecidedBy;
    bot.will_hear(["plan", "", "", ""]);
    open(world, bot);
    say_in_folder(world, goal, folder).await;
    soon(|| planned(world).is_some_and(|work| work.stage == WorkStage::Doing)).await;
    let work = planned(world).unwrap();
    let past = &work.decisions[0];
    assert_eq!(past.by, DecidedBy::Past);
    assert_eq!(past.answer.as_deref(), Some(previous));
    let before = past.borrowed.clone();
    assert!(before.is_some());
    assert_eq!(bot.calls("plan"), 1);
    bot.will_hear(["decide", &work.id, &past.id, corrected]);
    say_in_folder(world, corrected, folder).await;
    soon(|| {
        planned(world).is_some_and(|work| {
            work.stage == WorkStage::Doing
                && work.decisions[0].by == DecidedBy::Person
                && !world.host().has_pending_work()
        })
    })
    .await;
    let work = planned(world).unwrap();
    assert_eq!(work.decisions[0].borrowed, before);
    assert_eq!(work.decisions[0].answer.as_deref(), Some(corrected));
    // 앞의 답을 보고 쓴 확인 방법은 나누는 봇에게 가지 않는다.
    assert_eq!(work.check, None);
    assert!(
        work.chunks
            .iter()
            .any(|chunk| chunk.keeps.contains(&past.id))
    );
    world.assert_nothing_went_out();
    let view = read(world).await.works.pop().unwrap();
    // 그 기획이 쓴 글마다 본 프로젝트가 붙는다.
    let seen = [before.unwrap().project_id];
    let parts = work.sheet.iter().map(|it| &it.id);
    let chunks = work.chunks.iter().map(|it| &it.id);
    let written: Vec<_> = parts.chain(chunks).chain([&past.id]).cloned().collect();
    assert!(written.iter().all(|id| view.past_projects[id] == seen));
    let shown = view.work;
    assert_eq!(past_counts(&shown), "채움 0개 · 고침 1개");
    let shown = serde_json::to_string(&shown).unwrap();
    assert!(shown.contains(corrected), "{shown}");
    assert!(
        !shown.contains(previous),
        "고치기 전 답이 화면에 남음: {shown}"
    );
    work
}

/// 화면이 받은 한 장에서 채운 수와 고친 수를 읽는다.
fn past_counts(work: &Work) -> &str {
    use crate::domain::akra_work::sheet::{FactRow, SheetBody};
    let SheetBody::Facts { rows } = &work.sheet.last().unwrap().body else {
        panic!("{:?}", work.sheet);
    };
    let FactRow::Value { value, .. } = &rows[0] else {
        panic!("{rows:?}");
    };
    value
}

/// 채운 답을 말로 고치면 "고침" 이다. 비어 있던 물음을 단추로 고른 것은 고친 것이 아니다.
#[tokio::test]
async fn the_sheet_follows_an_answer_changed_by_speech_and_one_chosen_by_a_button() {
    use crate::domain::akra_work::sheet::{FactRow, SheetBody};
    use crate::domain::project_context::{PieceStatus, ReadPiece};
    const PREVIOUS: &str = "샘플은 로컬에 둔다.";
    const CORRECTED: &str = "샘플은 서버에 둔다.";
    let mut world = World::cycling(vec![]);
    world.cycle_on = false;
    world.stop().await;
    world.restart();
    let context = Arc::new(PlanFixtureContext::from_fixture());
    {
        let mut state = context.state.lock().unwrap();
        state.status.enabled = true;
        state.listed.pieces.truncate(1);
        for (id, name) in [
            ("name-1", "첫째 샘플이라고 부른다."),
            ("name-2", "둘째 샘플이라고 부른다."),
        ] {
            let mut other = state.listed.pieces[0].clone();
            other.piece.id = id.into();
            other.piece.ask = Some("샘플 이름은?".into());
            other.piece.text = name.into();
            state.listed.pieces.push(other);
        }
        state.found.pieces = state
            .listed
            .pieces
            .iter()
            .map(|listed| {
                let mut piece = ReadPiece::from(&listed.piece);
                piece.status = PieceStatus::Current;
                piece
            })
            .collect();
        let mut unseen = state.listed.pieces[0].clone();
        unseen.piece.id = "print".into();
        unseen.piece.kind = crate::domain::project_context::PieceKind::Fact;
        unseen.piece.ask = None;
        unseen.piece.text = "전지에 인쇄한다.".into();
        state.listed.pieces.push(unseen);
        state.found.omitted = 1;
    }
    connect_context(&mut world, context);
    let bot = Arc::new(Bot {
        past_context: true,
        asks_second: true,
        ..Default::default()
    });
    bot.will_hear(["plan", "", "", ""]);
    open(&world, &bot);
    say(&world, "샘플 저장 화면을 만들어 주세요").await;
    soon(|| planned(&world).is_some_and(|work| !work.questions.is_empty())).await;
    let shown = read(&world).await.works.pop().unwrap().work;
    assert_eq!(past_counts(&shown), "채움 1개 · 고침 0개");

    bot.will_hear(["decide", &shown.id, &shown.decisions[0].id, CORRECTED]);
    say(&world, "샘플 저장 위치는 서버로 바꿔 주세요").await;
    soon(|| {
        planned(&world).is_some_and(|work| work.decisions[0].answer.as_deref() == Some(CORRECTED))
    })
    .await;
    let shown = read(&world).await.works.pop().unwrap().work;
    assert_eq!(past_counts(&shown), "채움 0개 · 고침 1개");
    let text = serde_json::to_string(&shown).unwrap();
    assert!(
        text.contains(CORRECTED) && !text.contains(PREVIOUS),
        "{text}"
    );

    let question = &shown.questions[0];
    let option = &question.options[1];
    assert_eq!(option.label, "둘째 샘플이라고 부른다.");
    let chosen = json!({"workId": shown.id, "questionId": question.id, "optionId": option.id});
    ask::<Value>(world.host(), WORK_ANSWER_METHOD, chosen)
        .await
        .unwrap();
    soon(|| {
        planned(&world).is_some_and(|work| work.stage == WorkStage::Doing)
            && !world.host().has_pending_work()
    })
    .await;
    let shown = read(&world).await.works.pop().unwrap().work;
    assert_eq!(past_counts(&shown), "채움 0개 · 고침 1개");
    let SheetBody::Facts { rows } = &shown.sheet.last().unwrap().body else {
        panic!("{:?}", shown.sheet);
    };
    let answers: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            FactRow::Decision { decision_id } => {
                let mut decisions = shown.decisions.iter();
                decisions.find(|it| it.id == *decision_id)
            }
            _ => None,
        })
        .map(|decision| decision.answer.as_deref().unwrap())
        .collect();
    assert_eq!(answers, [CORRECTED, "둘째 샘플이라고 부른다."]);
    let text = serde_json::to_string(&shown).unwrap();
    assert!(
        !text.contains(PREVIOUS) && !text.contains("첫째 샘플이라고 부른다."),
        "{text}"
    );
    world.assert_nothing_went_out();
    world.stop().await;
}

/// 실제 DotThrowService 또는 HandOverService 가 보낸 전체 본문을 검사한다. 각 엔진은 독립 장부로 시험한다.
fn send_corrected_plan(
    world: &World,
    context: Arc<dyn crate::application::port::inbound::project_context_port::ProjectContextPort>,
    work: &Work,
    engine: Engine,
) -> String {
    use crate::application::service::akra_work::hand_over::HandOverService;
    let ledger = Arc::new(world.ledger());
    let clock = world.clock.clone();
    let sender = DotThrowService::new(
        ledger.clone(),
        world.settings.clone(),
        world.dots.clone(),
        Box::new(|| Some(ACCOUNT.into())),
        Box::new(move || clock.load(Ordering::SeqCst)),
    );
    assert!(sender.connect_project_context(context).is_ok());
    let chunk = work
        .chunks
        .iter()
        .rev()
        .find(|chunk| chunk.keeps.contains(&work.decisions[0].id))
        .unwrap();
    match engine {
        Engine::Dot => {
            sender
                .throw(&work.id, &chunk.id, "corrected-person-probe")
                .unwrap();
            assert_eq!(world.dots.sends(), 1);
            world.last_said().1
        }
        Engine::Codex => {
            let kernel = CapturingKernel::default();
            HandOverService {
                ledger: ledger.as_ref(),
                cancel: &AtomicBool::new(false),
                settings: world.settings.as_ref(),
                kernel: &kernel,
                dots: &sender,
            }
            .start(&work.id, &chunk.id, world.clock.load(Ordering::SeqCst))
            .unwrap();
            assert_eq!(world.dots.sends(), 0);
            let tasks = kernel.tasks.into_inner().unwrap();
            assert_eq!(tasks.len(), 1);
            tasks.into_iter().next().unwrap()
        }
        Engine::Claude | Engine::Tunnel => unreachable!("이 시험은 dot 과 Codex 만 쓴다"),
    }
}

async fn corrected_fixture_plan_sent_to(engine: Engine, found_again: bool) {
    use crate::domain::project_context::{PieceStatus, ReadPiece};
    const PREVIOUS: &str = "샘플은 로컬에 둔다.";
    const CORRECTED: &str = "샘플은 서버에 둔다.";
    let mut world = World::cycling(vec![]);
    world.cycle_on = false;
    world.stop().await;
    world.restart();
    let context = Arc::new(PlanFixtureContext::from_fixture());
    {
        let mut state = context.state.lock().unwrap();
        state.status.enabled = true;
        state.listed.pieces.truncate(1);
        let mut piece = ReadPiece::from(&state.listed.pieces[0].piece);
        piece.status = PieceStatus::Current;
        state.found.pieces = vec![piece];
    }
    connect_context(&mut world, context.clone());
    let bot = Arc::new(Bot {
        past_context: true,
        context_topic: Some(("저장 위치", "샘플 저장 위치 화면을 만든다")),
        ..Default::default()
    });
    let work = plan_then_correct(
        &world,
        &bot,
        FOLDER,
        "샘플 저장 화면을 만들어 주세요",
        PREVIOUS,
        CORRECTED,
    )
    .await;
    world.stop().await;
    if !found_again {
        context.state.lock().unwrap().found.pieces.clear();
    }
    let sent = send_corrected_plan(&world, context, &world.work_of(&work.id), engine);
    assert!(sent.contains(CORRECTED), "현재 답이 없음: {sent}");
    assert!(!sent.contains(PREVIOUS), "고치기 전 답이 다시 나감: {sent}");
}

#[tokio::test]
async fn corrected_m10_plan_dot_only_sends_the_person_answer_without_rediscovery() {
    corrected_fixture_plan_sent_to(Engine::Dot, false).await;
}

#[tokio::test]
async fn corrected_m10_plan_codex_only_sends_the_person_answer_without_rediscovery() {
    corrected_fixture_plan_sent_to(Engine::Codex, false).await;
}

#[tokio::test]
async fn corrected_m10_plan_dot_does_not_send_the_rediscovered_previous_answer() {
    corrected_fixture_plan_sent_to(Engine::Dot, true).await;
}

#[tokio::test]
async fn corrected_m10_plan_codex_does_not_send_the_rediscovered_previous_answer() {
    corrected_fixture_plan_sent_to(Engine::Codex, true).await;
}

/// 실제 검색 상한에서 일부가 빠진다. 원문·색인·조각을 다시 연 뒤에도 환불 결정을 쓸 수 있다.
#[tokio::test]
async fn follow_up_checks_the_other_file_decisions_before_borrowing() {
    use crate::application::port::inbound::project_context_port::{
        FindRequest, ProjectContextPort,
    };
    use crate::composition::project_context::tests::{World as ContextWorld, piece};
    use crate::domain::project_context::{PieceAuthor, SourceKind};
    const GOAL: &str = "환불 규정 안내 화면을 만든다";
    const REFUND: &str = "체험 사흘 전까지 전액 환불로 정했습니다";
    const PAPER: &str = "연두색을 쓴다";
    let source = ContextWorld::new();
    let sha = source.commit_decisions("sample-booking", &format!("{REFUND}\n{PAPER}\n"));
    source.turn_on();
    source.collected(3);
    let context = source.context();
    let project = source.project("sample-booking");
    let put = |line: u32, ask: &str, answer: &str| {
        let file = format!("{sha}:choices.md:{line}");
        let mut request = piece(&project, SourceKind::File, &file, answer);
        request.piece.author = PieceAuthor::Person {};
        request.piece.ask = Some(ask.to_owned());
        context.put_piece(request).unwrap()
    };
    let kept = put(1, "환불 규정", REFUND);
    put(2, "인쇄물 종이 색", PAPER);
    let search = || {
        context
            .find(FindRequest {
                query: GOAL.into(),
                terms: vec![],
                current_project: Some(project.id.clone()),
                granted_projects: vec![],
            })
            .unwrap()
    };
    let first = search();
    assert_eq!(first.omitted, 0);
    assert_eq!(first.pieces.len(), 1);
    assert_eq!(first.pieces[0].piece_id, kept.id);
    let mut world = World::cycling(vec![]);
    world.cycle_on = false;
    world.stop().await;
    world.context = Some(context.clone());
    world.restart();
    let bot = Arc::new(Bot {
        past_context: true,
        context_topic: Some(("환불 규정", GOAL)),
        ..Default::default()
    });
    bot.will_hear(["plan", "", "", ""]);
    open(&world, &bot);
    say_in_folder(&world, GOAL, &source.folder("sample-booking")).await;
    soon(|| bot.calls("plan") > 0 && !bot.print_questions.lock().unwrap().is_empty()).await;
    let sent = bot.print_questions.lock().unwrap()[0].clone();
    assert_eq!(sent["pastQuestions"].as_array().unwrap().len(), 2);
    assert_eq!(sent["pastQuestions"][0]["allAnswersShown"], true);
    soon(|| {
        world
            .ledger()
            .works()
            .unwrap()
            .iter()
            .any(|w| w.stage == WorkStage::Doing)
    })
    .await;
    let work = read(&world).await.works.remove(0).work;
    assert_eq!(bot.calls("plan"), 1);
    assert!(work.questions.is_empty());
    assert_eq!(work.decisions[0].answer.as_deref(), Some(REFUND));
    assert_eq!(
        work.decisions[0].borrowed.as_ref().unwrap().piece_id,
        kept.id
    );
    assert_eq!(search().pieces.len(), 1);
    world.assert_nothing_went_out();
    world.stop().await;
}

#[tokio::test]
async fn a_full_search_of_unrelated_print_questions_can_still_supply_the_refund_rule() {
    use super::context::put_said;
    use crate::application::port::inbound::project_context_port::{
        FindRequest, ProjectContextPort,
    };
    use crate::application::port::outbound::akra_work_store_port::WorkChange;
    use crate::composition::project_context::tests::World as ContextWorld;
    use crate::domain::akra_work::{DecidedBy, Decision, Speaker};
    const REFUND: &str = "체험 사흘 전까지 전액 환불로 정했습니다";
    const GOAL: &str = "환불 규정 안내 화면을 만든다";
    const KEPT: &str = "w-1/given/d-0";
    for count in [19, 21, 23] {
        let mut source = ContextWorld::new();
        let paper: Vec<_> = (1..count)
            .map(|i| format!("안내 용지는 {i}장 쓴다."))
            .collect();
        source.say(
            "paper",
            "sample-booking",
            &paper.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        source.turn_on();
        source.collected(4);
        let project = source.project("sample-booking");
        let mut world = World::cycling(vec![]);
        world.cycle_on = false;
        world.stop().await;
        let ledger = world.ledger();
        let mut prior = super::cycle::work("w-1", &[]);
        prior.stage = WorkStage::Done;
        prior.repository.as_mut().unwrap().workspace = source.folder("sample-booking").into();
        prior.revision = count as u64;
        let sample = prior.decisions[0].clone();
        prior.decisions.clear();
        for i in 0..count {
            let (ask, answer) = if i == 0 {
                ("환불 규정은?".to_owned(), REFUND.to_owned())
            } else {
                (format!("인쇄물 {i}의 용지 수는?"), paper[i - 1].clone())
            };
            let said = put_said(&ledger, Speaker::Me, &answer, vec![]);
            put_said(&ledger, Speaker::Akra, "적었습니다", vec![said]);
            prior.decisions.push(Decision {
                id: format!("d-{i}"),
                ask,
                answer: Some(answer),
                by: DecidedBy::Person,
                locked: false,
                borrowed: None,
                revision: i as u64 + 1,
                ..sample.clone()
            });
        }
        ledger.save(&mut prior, WorkChange::default()).unwrap();
        source.context().connect_said(Arc::new(ledger));
        soon(|| source.context().list().unwrap().pieces.len() == count).await;
        source.restart();
        source.collected(4);
        let context = source.context();
        context.connect_said(Arc::new(world.ledger()));
        assert_eq!(context.list().unwrap().pieces.len(), count);
        let found = context
            .find(FindRequest {
                query: GOAL.into(),
                terms: vec![],
                current_project: Some(project.id.clone()),
                granted_projects: vec![],
            })
            .unwrap();
        assert_eq!(found.pieces.len(), 10);
        assert_eq!(found.omitted, (count - 10) as u64);
        assert_eq!(found.pieces[0].piece_id, KEPT);
        world.context = Some(context);
        world.restart();
        let bot = Arc::new(Bot {
            past_context: true,
            context_topic: Some(("환불 규정", GOAL)),
            ..Default::default()
        });
        bot.will_hear(["plan", "", "", ""]);
        open(&world, &bot);
        say_in_folder(&world, GOAL, &source.folder("sample-booking")).await;
        soon(|| {
            world.ledger().works().unwrap().iter().any(|work| {
                work.id != "w-1" && (work.stage == WorkStage::Doing || !work.questions.is_empty())
            })
        })
        .await;
        let shown = read(&world)
            .await
            .works
            .into_iter()
            .find(|entry| entry.work.id != "w-1")
            .unwrap()
            .work;
        assert_eq!(bot.calls("plan"), 1);
        assert_eq!(shown.decisions.len(), 1);
        assert_eq!(shown.decisions[0].answer.as_deref(), Some(REFUND));
        assert_eq!(shown.decisions[0].borrowed.as_ref().unwrap().piece_id, KEPT);
        assert!(shown.questions.is_empty());
        assert_eq!(past_counts(&shown), "채움 1개 · 고침 0개");
        let sheet = serde_json::to_string(&shown.sheet).unwrap();
        assert!(sheet.contains("찾은 물음 1개") && sheet.contains("이번에는 아님 9개"));
        let sent = bot.print_questions.lock().unwrap().pop().unwrap();
        assert_eq!(sent["pastComplete"], false);
        assert_eq!(sent["pastQuestions"][0]["allAnswersShown"], true);
        assert_eq!(sent["pastQuestions"].as_array().unwrap().len(), 10);
        assert!(sent["pastQuestions"].to_string().chars().count() <= 6000);
        world.assert_nothing_went_out();
        world.stop().await;
    }
}

/// M18 조립 이후 실제 조각/색인 장부와 Work 장부를 함께 시험한다. 원본 대화와 봇은 지어낸 값이다.
async fn corrected_real_context_plan_sent_to(engine: Engine) {
    use crate::application::port::inbound::project_context_port::{
        FindRequest, ProjectContextPort,
    };
    use crate::composition::project_context::tests::{World as ContextWorld, piece, talk_item};
    use crate::domain::project_context::SourceKind;
    const PREVIOUS: &str = "체험 사흘 전까지 전액 환불로 정했습니다";
    const CORRECTED: &str = "체험 하루 전까지 절반을 환불합니다.";
    const TASK: &str = "환불 규정 안내 화면을 만든다";
    let source = ContextWorld::new();
    source.turn_on();
    source.collected(3);
    let context = source.context();
    let project = source.project("sample-booking");
    let kept = context
        .put_piece(piece(
            &project,
            SourceKind::Talk,
            &talk_item("talk-refund", 1),
            PREVIOUS,
        ))
        .unwrap();
    let folder = source.folder("sample-booking");
    let mut world = World::cycling(vec![]);
    world.cycle_on = false;
    world.stop().await;
    world.context = Some(context.clone());
    world.restart();
    let bot = Arc::new(Bot {
        past_context: true,
        context_topic: Some(("환불 규정", TASK)),
        ..Default::default()
    });
    let work = plan_then_correct(
        &world,
        &bot,
        &folder,
        "환불 규정 안내를 화면에 보여 주세요",
        PREVIOUS,
        CORRECTED,
    )
    .await;
    world.stop().await;
    assert_eq!(
        work.decisions[0].borrowed.as_ref().unwrap().piece_id,
        kept.id
    );
    let found = context
        .find(FindRequest {
            query: TASK.into(),
            terms: Vec::new(),
            current_project: Some(project.id),
            granted_projects: Vec::new(),
        })
        .unwrap();
    assert!(
        found.pieces.iter().any(|piece| piece.piece_id == kept.id),
        "만들기에서도 같은 조각이 찾기에 걸려야 한다: {found:?}"
    );
    let sent = send_corrected_plan(&world, context, &world.work_of(&work.id), engine);
    assert!(sent.contains(CORRECTED), "현재 답이 없음: {sent}");
    assert!(!sent.contains(PREVIOUS), "고치기 전 답이 다시 나감: {sent}");
}

#[tokio::test]
async fn corrected_m10_plan_dot_with_the_real_context_store() {
    corrected_real_context_plan_sent_to(Engine::Dot).await;
}

#[tokio::test]
async fn corrected_m10_plan_codex_with_the_real_context_store() {
    corrected_real_context_plan_sent_to(Engine::Codex).await;
}

/// 빌린 답이 잠긴 다른 프로젝트를 말해도 기획과 맡기기는 그대로 가고, 그 이름만 나가지 않는다 (#4692).
#[tokio::test]
async fn a_borrowed_answer_is_sent_without_the_name_of_a_locked_project() {
    use crate::application::port::inbound::project_context_port::{
        LockRequest, ProjectContextPort,
    };
    use crate::composition::project_context::tests::{World as ContextWorld, piece, talk_item};
    use crate::domain::project_context::SourceKind;
    const HIDDEN: &str = "환불 문구는 (잠긴 프로젝트)의 것을 그대로 씁니다";
    for (engine, locks_first) in [
        (Engine::Dot, true),
        (Engine::Dot, false),
        (Engine::Codex, true),
        (Engine::Codex, false),
    ] {
        let source = ContextWorld::new();
        let said = HIDDEN.replace("(잠긴 프로젝트)", "sample-memo");
        source.say("talk-words", "sample-booking", &[&said]);
        source.turn_on();
        source.collected(4);
        let context = source.context();
        let lock = || {
            let memo = source.project("sample-memo");
            let request = LockRequest {
                project_id: memo.id,
                locked: true,
                expected_generation: memo.generation,
            };
            context.lock(request).unwrap();
        };
        let seen = if locks_first { HIDDEN } else { &said };
        if locks_first {
            lock();
        }
        let booking = source.project("sample-booking");
        // 듣는 봇이 받은 글 그대로 인용했다.
        let quote = piece(
            &booking,
            SourceKind::Talk,
            &talk_item("talk-words", 0),
            seen,
        );
        assert_eq!(context.put_piece(quote).unwrap().text, seen);
        let mut world = World::cycling(vec![]);
        world.cycle_on = false;
        world.stop().await;
        world.context = Some(context.clone());
        world.restart();
        let bot = Arc::new(Bot {
            past_context: true,
            context_topic: Some(("환불 문구", "환불 문구를 화면에 보인다")),
            ..Default::default()
        });
        bot.will_hear(["plan", "", "", ""]);
        open(&world, &bot);
        let folder = source.folder("sample-booking");
        say_in_folder(&world, "환불 문구를 화면에 보여 주세요", &folder).await;
        soon(|| planned(&world).is_some_and(|work| work.stage == WorkStage::Doing)).await;
        world.stop().await;
        let work = planned(&world).unwrap();
        assert_eq!(work.decisions[0].answer.as_deref(), Some(seen));
        if !locks_first {
            lock();
        }
        let sent = send_corrected_plan(&world, context.clone(), &work, engine);
        assert!(sent.contains("자료 1번의 결정을 지킨다."), "{sent}");
        assert!(sent.contains(HIDDEN), "{sent}");
        assert!(!sent.contains("sample-memo"), "{sent}");
    }
}

/// Root 는 layer crate 를 직접 이름 짓지 않는다. 서비스 시험은 M1 가짜 port 를 쓰고, 이 입구 시험은
/// 같은 계약 본보기의 읽기/빌리기만 제공한다. 쓰기와 실제 원본 읽기는 의도적으로 연결하지 않는다.
mod fixture_context {
    use crate::application::port::inbound::project_context_port::*;
    use crate::domain::project_context::*;
    use std::sync::Mutex;

    pub(super) struct State {
        pub status: ContextStatus,
        pub listed: ListResponse,
        pub found: FindResponse,
        pub lends: Vec<Lend>,
    }
    pub(super) struct PlanFixtureContext {
        pub state: Mutex<State>,
    }

    impl PlanFixtureContext {
        pub fn from_fixture() -> Self {
            let fixture: serde_json::Value = serde_json::from_str(include_str!(
                "../../../../tests/fixtures/project_context_contract_v1.json"
            ))
            .unwrap();
            Self {
                state: Mutex::new(State {
                    status: ContextStatus::default(),
                    listed: serde_json::from_value(fixture["methods"]["list"]["result"].clone())
                        .unwrap(),
                    found: FindResponse::default(),
                    lends: Vec::new(),
                }),
            }
        }
    }

    impl ProjectContextPort for PlanFixtureContext {
        fn status(&self) -> ContextResult<ContextStatus> {
            Ok(self.state.lock().unwrap().status)
        }
        fn list(&self) -> ContextResult<ListResponse> {
            Ok(self.state.lock().unwrap().listed.clone())
        }
        fn known(&self) -> ContextResult<Vec<Project>> {
            let listed = self.list()?.projects.into_iter();
            Ok(listed.map(|it| it.project).collect())
        }
        fn find(&self, _: FindRequest) -> ContextResult<FindResponse> {
            Ok(self.state.lock().unwrap().found.clone())
        }
        fn find_more(&self, _: FindRequest) -> ContextResult<FindResponse> {
            unreachable!("only listening searches again")
        }
        fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
            assert!(request.granted_projects.is_empty());
            let mut state = self.state.lock().unwrap();
            let lends: Vec<_> = request
                .pieces
                .iter()
                .filter_map(|reference| {
                    let piece = state
                        .found
                        .pieces
                        .iter()
                        .find(|piece| {
                            piece.piece_id == reference.piece_id
                                && piece.project_id == reference.project_id
                        })
                        .unwrap();
                    let project = state
                        .listed
                        .projects
                        .iter()
                        .find(|listed| listed.project.id == piece.project_id)
                        .unwrap();
                    if project.project.locked
                        && (request.recipient != ContextRecipient::Local
                            || request.current_project.as_ref() != Some(&project.project.id))
                    {
                        return None;
                    }
                    Some(
                        state
                            .lends
                            .iter()
                            .find(|lend| {
                                lend.attempt_id == request.attempt_id
                                    && lend.piece.piece_id == reference.piece_id
                                    && lend.piece.project_id == reference.project_id
                            })
                            .cloned()
                            .unwrap_or_else(|| Lend {
                                work_id: request.work_id.clone(),
                                attempt_id: request.attempt_id.clone(),
                                piece: piece.clone(),
                                at: 1_800_000_000_001,
                            }),
                    )
                })
                .collect();
            for lend in &lends {
                if !state.lends.iter().any(|old| {
                    old.attempt_id == lend.attempt_id
                        && old.piece.piece_id == lend.piece.piece_id
                        && old.piece.project_id == lend.piece.project_id
                }) {
                    state.lends.push(lend.clone());
                }
            }
            Ok(LendResponse { lends })
        }
        fn lends(&self, attempts: &[String]) -> ContextResult<LendResponse> {
            Ok(LendResponse {
                lends: self
                    .state
                    .lock()
                    .unwrap()
                    .lends
                    .iter()
                    .filter(|lend| attempts.contains(&lend.attempt_id))
                    .cloned()
                    .collect(),
            })
        }
        fn configure(&self, _: ConfigureRequest) -> ContextResult<ContextStatus> {
            Err(ProjectContextError::Disabled)
        }
        fn set_reading(&self, _: bool) -> ContextResult<ContextStatus> {
            Err(ProjectContextError::Disabled)
        }
        fn put_piece(&self, _: PutPieceRequest) -> ContextResult<Piece> {
            Err(ProjectContextError::Disabled)
        }
        fn edit_piece(&self, _: EditPieceRequest) -> ContextResult<Piece> {
            Err(ProjectContextError::Disabled)
        }
        fn pin_piece(&self, _: PinPieceRequest) -> ContextResult<Piece> {
            Err(ProjectContextError::Disabled)
        }
        fn delete_piece(&self, _: DeletePieceRequest) -> ContextResult<Empty> {
            Err(ProjectContextError::Disabled)
        }
        fn lock(&self, _: LockRequest) -> ContextResult<Project> {
            Err(ProjectContextError::Disabled)
        }
        fn forget(&self, _: ForgetRequest) -> ContextResult<ForgottenProject> {
            Err(ProjectContextError::Disabled)
        }
        fn clear_index(&self, _: ClearIndexRequest) -> ContextResult<ContextStatus> {
            Err(ProjectContextError::Disabled)
        }
    }
}
use fixture_context::PlanFixtureContext;

/// M18 연결 전에도 실제 M10/M11 서비스의 독립 슬롯 모두를 같은 가짜에 잇는다.
/// 운영 composition은 이 시험에서 바꾸지 않는다.
fn connect_context(world: &mut World, context: Arc<PlanFixtureContext>) {
    let store = Arc::new(world.ledger());
    let clock = world.clock.clone();
    let throws = Arc::new(DotThrowService::new(
        store.clone(),
        world.settings.clone(),
        world.dots.clone(),
        Box::new(|| Some(ACCOUNT.into())),
        Box::new(move || clock.load(Ordering::SeqCst)),
    ));
    assert!(throws.connect_project_context(context.clone()).is_ok());
    let github = world.github.clone();
    let clock = world.clock.clone();
    let look = LookService::new(
        store.clone(),
        world.dots.clone(),
        Box::new(move |_| Ok(github.clone())),
        throws.clone(),
        Box::new(|| Some(ACCOUNT.into())),
        Box::new(move || clock.load(Ordering::SeqCst)),
    )
    .with_codex(world.settings.clone(), world.kernel.clone());
    assert!(look.connect_project_context(context.clone()).is_ok());
    let clock = world.clock.clone();
    let host = AkraWorkHost::new(
        store,
        throws,
        look,
        Box::new(|workspace| {
            Ok((
                "sample/booking".into(),
                WorkRepository {
                    id: "repo-sample-1".into(),
                    workspace: workspace.into(),
                    base_branch: "develop".into(),
                },
            ))
        }),
        Box::new(move || clock.load(Ordering::SeqCst)),
        world.cycle_on.then(|| CycleConnection {
            bot: world.bot.clone(),
            settings: world.settings.clone(),
            kernel: world.kernel.clone(),
        }),
    );
    assert!(host.connect_project_context(context).is_ok());
    world.host = Some(host);
}
