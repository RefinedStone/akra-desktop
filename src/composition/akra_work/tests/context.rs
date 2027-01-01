//! 던지기의 호스트에 프로젝트의 맥락을 꽂은 뒤이다. 맥락의 장부와 말의 장부는 진짜이다.
use super::*;
use crate::application::port::inbound::akra_work_host_port::{
    ReadResponse, SayResponse, WORK_ANSWER_METHOD, WORK_READ_METHOD, WORK_SAY_METHOD,
};
use crate::application::port::inbound::project_context_port::{
    DeletePieceRequest, EditPieceRequest, ProjectContextError, ProjectContextPort,
};
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::port::outbound::akra_work_store_port::WorkChange;
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamReadiness;
use crate::composition::project_context::tests::{World as ContextWorld, piece, talk_item};
use crate::domain::akra_work::attempt::Attempt;
use crate::domain::akra_work::engine::EngineSettings;
use crate::domain::akra_work::{
    DecidedBy, Decision, Question, QuestionOption, Said, Speaker, WorkStage,
};
use crate::domain::project_context::{PieceAuthor, PieceRef, SourceKind};
use std::time::Duration;

#[tokio::test]
async fn the_host_holds_the_context_and_its_ledger_proves_what_a_person_said() {
    let context = ContextWorld::new();
    let mut world = World::new();
    assert!(world.host().project_context().is_none());
    world.context = Some(context.context());
    world.restart();
    let connected = world.host().project_context().unwrap().clone();
    // 꺼져 있으면 꽂은 것만으로 파일이 생기지 않는다.
    assert!(!connected.status().unwrap().enabled);
    assert!(!context.files().exists());

    context.turn_on();
    context.collected(3);
    let params = json!({"text": "환불은 전액으로 합니다", "workspace": null});
    let said: SayResponse = ask(world.host(), WORK_SAY_METHOD, params).await.unwrap();
    let booking = context.project("sample-booking");
    let put = |source_ref: String| {
        let request = piece(&booking, SourceKind::Said, &source_ref, "환불은 전액이다");
        connected.put_piece(request).map(|piece| piece.source_ref)
    };
    let missing = || Err(ProjectContextError::Refused("source_missing".into()));
    assert_eq!(put((said.number + 1).to_string()), missing());
    assert_eq!(put("0".to_owned()), missing());
    assert_eq!(put(said.number.to_string()), Ok(said.number.to_string()));
}

/// 받은 조각으로 답한다. 조각이 없으면 받은 토막을 인용하고 그 문장을 남긴다. 사람이 정한 말도 남긴다.
#[derive(Default)]
struct Bot {
    /// 받은 기록이다. 부른 순서대로이다.
    records: Mutex<Vec<Value>>,
}

impl AkraWorkBotPort for Bot {
    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        _cancel: &AtomicBool,
        _timeout: Duration,
    ) -> Result<String> {
        let data: Value = serde_json::from_str(request.data)?;
        self.records.lock().unwrap().push(data["records"].clone());
        let said = data["messages"].as_array().unwrap().last().unwrap();
        let ids = |given: &str| -> Vec<Value> {
            let given = data["records"][given].as_array().unwrap();
            given.iter().map(|it| it["id"].clone()).collect()
        };
        let keep = |ask: &str, text: &Value, source: String| json!([{"kind":"decision","ask":ask,"text":text,"source":source,"covers":""}]);
        let excerpt = &data["records"]["excerpts"][0];
        let (cites, keep) = if said["text"].as_str().unwrap().ends_with("정하자") {
            let text = json!("환불은 전액으로 한다");
            (vec![], keep("환불", &text, said["number"].to_string()))
        } else if ids("pieces").is_empty() && excerpt.is_object() {
            let id = excerpt["id"].as_str().unwrap().to_owned();
            (vec![json!(id)], keep("좌석", &excerpt["text"], id))
        } else {
            (ids("pieces"), json!([]))
        };
        let action = if cites.is_empty() { "talk" } else { "reply" };
        Ok(
            json!({"turns":[{"reply":"답입니다","heard":[said["number"]],"cites":cites,
            "action":action,"workId":"","answers":[],"project":"","keep":keep}]})
            .to_string(),
        )
    }
}

/// 이 말에 답할 때까지 기다린다.
async fn answer(world: &World, text: &str, workspace: &str) -> Said {
    let params = json!({"text": text, "workspace": workspace});
    let said: SayResponse = ask(world.host(), WORK_SAY_METHOD, params).await.unwrap();
    answered(world, said.number).await
}

async fn answered(world: &World, number: u64) -> Said {
    for _ in 0..2000 {
        let read: ReadResponse = ask(world.host(), WORK_READ_METHOD, json!({"after": 0}))
            .await
            .unwrap();
        let answer = read.said.into_iter();
        let mut answer = answer.filter(|it| it.answers.contains(&number));
        if let Some(answer) = answer.next() {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("not answered: {number}");
}

/// 물음, 출처가 있는 답, 남은 조각, 다시 물었을 때의 조각까지이다. 봇만 가짜이다.
#[tokio::test]
async fn a_question_is_answered_from_the_past_and_what_was_decided_answers_the_next_one() {
    let context = ContextWorld::new();
    context.turn_on();
    context.collected(3);
    let mut world = World::new();
    world.settings.save(&EngineSettings::default()).unwrap();
    world.context = Some(context.context());
    world.restart();
    let settings = world.settings.clone();
    world
        .host()
        .start_listening(Arc::new(Bot::default()), settings);
    let folder = context.folder("sample-booking");
    let refs = |said: &Said| {
        let read = said.read_pieces.iter();
        let mut refs: Vec<_> = read.map(|it| it.source_ref.clone()).collect();
        refs.sort_unstable();
        refs
    };

    let seat = answer(&world, "좌석은 몇 개로 했지?", &folder).await;
    assert_eq!(seat.text, "좌석은 여덟 개로 합니다");
    assert_eq!(refs(&seat), [talk_item("talk-seat", 0)]);
    assert_eq!(seat.read_pieces[0].text, "좌석은 여덟 개로 합니다");

    let refund = answer(&world, "환불은 전액으로 정하자", &folder).await;
    let decided = refund.answers[0].to_string();
    let pieces = context.context().list().unwrap().pieces;
    let decided_piece = pieces.iter().find(|it| it.piece.source_ref == decided);
    assert_eq!(decided_piece.unwrap().piece.text, "환불은 전액으로 한다");

    let again = answer(&world, "환불 좌석은 어떻게 했지?", &folder).await;
    assert_eq!(refs(&again), [decided, talk_item("talk-seat", 0)]);
    assert!(again.text.contains("환불은 전액으로 한다"));
    assert!(again.text.contains("좌석은 여덟 개로 합니다"));
}

/// V2도 답에 원문이 있다. 가린 답과 출처를 뒤의 읽기에 실어 보내지 않는다 (#4792).
#[tokio::test]
async fn a_locked_v2_quote_is_hidden_in_the_answer_and_in_the_citation_after_restart() {
    use crate::application::port::inbound::project_context_port::{
        ConfigureRequest, ForgetRequest, LockRequest,
    };
    use crate::domain::project_context::rules::mark_seen;

    let context = ContextWorld::new();
    context.turn_on();
    context.collected(3);
    let port = context.context();
    let booking = context.project("sample-booking");
    let memo = context.project("sample-memo");
    let mut world = World::new();
    world.settings.save(&EngineSettings::default()).unwrap();
    world.context = Some(port.clone());
    world.restart();
    world
        .host()
        .start_listening(Arc::new(Bot::default()), world.settings.clone());
    let folder = context.folder("sample-booking");
    let seat = answer(&world, "좌석은 몇 개로 했지?", &folder).await;
    assert_eq!(seat.text, "좌석은 여덟 개로 합니다");
    let mut later = seat.clone();
    later.number = 0;
    later.answers.clear();
    later.question_number = Some(seat.number);
    let source = &mut later.read_pieces[0];
    source.piece_id = mark_seen(&source.piece_id, &booking.id, [memo.id.as_str()]);
    let ledger = world.ledger();
    let deferred = ledger.say(&later).unwrap();
    let plain = ledger
        .say(&Said {
            text: "다른 대화".into(),
            read_pieces: vec![],
            ..later
        })
        .unwrap();
    let lock = |p: &crate::domain::project_context::Project, locked| {
        port.lock(LockRequest {
            project_id: p.id.clone(),
            expected_generation: p.generation,
            locked,
        })
        .unwrap();
    };
    let check = async |after: u64, direct: bool, indirect: bool| {
        let read: ReadResponse = ask(world.host(), WORK_READ_METHOD, json!({"after": after}))
            .await
            .unwrap();
        let line = |n| read.said.iter().find(|s| s.number == n).unwrap();
        assert_eq!(line(plain).text, "다른 대화");
        for (number, visible) in [(seat.number, direct), (deferred, indirect)] {
            let said = line(number);
            assert_eq!(said.text.contains(&seat.text), visible);
            assert_eq!(!said.read_pieces.is_empty(), visible);
        }
    };
    lock(&memo, true);
    check(seat.number - 1, true, false).await;
    lock(&memo, false);
    lock(&booking, true);
    check(0, false, false).await;
    world.restart();
    let hidden = answered(&world, seat.answers[0]).await;
    assert!(!hidden.text.contains(&seat.text) && hidden.read_pieces.is_empty());
    lock(&booking, false);
    assert_eq!(answered(&world, seat.answers[0]).await, seat);
    port.configure(ConfigureRequest {
        enabled: false,
        locked_projects: vec![],
    })
    .unwrap();
    assert!(
        !answered(&world, seat.answers[0])
            .await
            .text
            .contains(&seat.text)
    );
    context.turn_on();
    port.forget(ForgetRequest {
        project_id: booking.id,
        expected_generation: booking.generation,
    })
    .unwrap();
    let read: ReadResponse = ask(world.host(), WORK_READ_METHOD, json!({"after":0}))
        .await
        .unwrap();
    assert!(
        read.said
            .iter()
            .any(|s| s.who == Speaker::Me && s.text == "좌석은 몇 개로 했지?")
    );
    assert!(!serde_json::to_string(&read).unwrap().contains(&seat.text));
    assert!(ledger.said(0).unwrap().contains(&seat));
}

#[tokio::test]
async fn a_slow_v2_lock_hides_the_quote_without_holding_up_the_conversation() {
    use crate::application::port::inbound::project_context_port::ConfigureRequest;
    use crate::composition::project_context::tests::hold;
    use crate::domain::project_context::ReadPiece;

    let context = ContextWorld::new();
    context.turn_on();
    context.collected(3);
    let port = context.context();
    let booking = port
        .known_for_display()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "sample-booking")
        .unwrap();
    let source = talk_item("talk-refund", 1);
    let text = "체험 사흘 전까지 전액 환불로 정했습니다";
    let kept = port
        .put_piece(piece(&booking, SourceKind::Talk, &source, text))
        .unwrap();
    let world = World::new();
    let ledger = world.ledger();
    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    ledger.save(&mut work, WorkChange::default()).unwrap();
    put_said(&ledger, Speaker::Akra, "다른 대화", vec![]);
    let plain = ledger.said(0).unwrap().pop().unwrap();
    ledger
        .say(&Said {
            number: 0,
            text: text.into(),
            read_pieces: vec![ReadPiece::from(&kept)],
            ..plain.clone()
        })
        .unwrap();
    assert!(world.host().connect_project_context(port.clone()).is_ok());
    let read = || ask::<ReadResponse>(world.host(), WORK_READ_METHOD, json!({"after":0}));
    assert_eq!(read().await.unwrap().said[1].text, text);

    // 다른 연결이 설정을 쓰며 Codex의 원본 목록을 기다린다.
    let (started, release) = hold(&context.codex.listing);
    let change = std::thread::spawn(move || {
        port.configure(ConfigureRequest {
            enabled: true,
            locked_projects: vec![booking.id],
        })
    });
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    let during = tokio::time::timeout(Duration::from_secs(1), read()).await;
    drop(release);
    change.join().unwrap().unwrap();
    for view in [
        during.expect("read waited for the source").unwrap(),
        read().await.unwrap(),
    ] {
        assert_eq!(view.said[0], plain);
        assert!(view.said[1].read_pieces.is_empty());
        assert!(!view.said[1].text.contains(text));
        assert_eq!(view.works[0].work.id, work.id);
        assert_eq!(view.works[0].work.stage, work.stage);
    }
}

#[tokio::test]
async fn a_missing_or_reused_v2_project_cannot_authorize_an_old_quote() {
    use crate::domain::project_context::ReadPiece;
    use crate::test_utils::project_context::FakeProjectContext;

    let world = World::new();
    let port = Arc::new(FakeProjectContext::from_fixture());
    let source = {
        let mut state = port.state.lock().unwrap();
        state.status.enabled = true;
        ReadPiece::from(&state.listed.pieces[0].piece)
    };
    let ledger = world.ledger();
    put_said(&ledger, Speaker::Akra, "기록과 관계없는 답", vec![]);
    let plain = ledger.said(0).unwrap().pop().unwrap();
    ledger
        .say(&Said {
            number: 0,
            text: source.text.clone(),
            read_pieces: vec![source.clone()],
            ..plain.clone()
        })
        .unwrap();
    let check = async |visible| {
        let read: ReadResponse = ask(world.host(), WORK_READ_METHOD, json!({"after":0}))
            .await
            .unwrap();
        assert_eq!(read.said[0], plain);
        assert_eq!(read.said[1].text == source.text, visible);
        assert_eq!(!read.said[1].read_pieces.is_empty(), visible);
    };
    check(false).await;
    assert!(world.host().connect_project_context(port.clone()).is_ok());
    check(true).await;
    for failure in ["known", "status"] {
        port.state.lock().unwrap().fails = Some(failure);
        check(false).await;
    }
    port.state.lock().unwrap().fails = None;
    check(true).await;
    port.state.lock().unwrap().listed.projects[0]
        .project
        .generation += 1;
    check(false).await;
}

/// 다시 켜진 Gateway 는 Codex 보다 먼저 듣는다. 그 사이에도, Codex 가 끝내 뜨지 않아도 답은 기록에서 나온다. 듣기는
/// Codex 를 기다리지 않는다.
#[tokio::test]
async fn a_question_left_by_the_last_run_is_answered_from_the_past_while_codex_starts() {
    let mut context = ContextWorld::new();
    context.turn_on();
    context.collected(3);
    let folder = context.folder("sample-booking");
    let mut world = World::new();
    world.settings.save(&EngineSettings::default()).unwrap();
    let params = json!({"text": "좌석은 몇 개로 했지?", "workspace": folder});
    let _: SayResponse = ask(world.host(), WORK_SAY_METHOD, params).await.unwrap();

    context.restart_before_codex();
    world.context = Some(context.context());
    world.restart();
    let (bot, settings) = (Arc::new(Bot::default()), world.settings.clone());
    world.host().start_listening(bot.clone(), settings);
    let given = |call: usize| {
        let records = &bot.records.lock().unwrap()[call];
        [&records["pieces"], &records["excerpts"]].map(|it| it.to_string())
    };

    let seat = answered(&world, 1).await;
    assert_eq!(seat.text, "좌석은 여덟 개로 합니다");
    assert_eq!(seat.read_pieces[0].source_ref, talk_item("talk-seat", 0));
    assert!(given(0)[1].contains("좌석은 여덟 개로 합니다"));
    let starting = GatewayUpstreamReadiness::Starting;
    assert_eq!(*context.codex.readiness.borrow(), starting);

    let unavailable = GatewayUpstreamReadiness::Unavailable;
    context.codex.readiness.send_replace(unavailable);
    let again = answer(&world, "좌석은 몇 개였지?", &folder).await;
    assert_eq!(again.read_pieces[0].source_ref, talk_item("talk-seat", 0));
    assert!(given(1)[0].contains("좌석은 여덟 개로 합니다"));
}

/// 만드는 봇에 보낸 글의 조각과 적어 둔 빌림이 같고, 조각을 고친 뒤에도 그때의 글이 남는다. dot 만 가짜이다.
#[tokio::test(start_paused = true)]
async fn the_bot_that_builds_gets_the_piece_and_the_ledger_keeps_what_it_read() {
    const DECIDED: &str = "체험 사흘 전까지 전액 환불로 정했습니다";
    let context = ContextWorld::new();
    context.turn_on();
    context.collected(3);
    let port = context.context();
    let booking = context.project("sample-booking");
    let source = talk_item("talk-refund", 1);
    let put = piece(&booking, SourceKind::Talk, &source, DECIDED);
    let kept = port.put_piece(put).unwrap();

    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    work.chunks[0].task = "환불 안내를 화면에 보인다".into();
    work.repository.as_mut().unwrap().workspace = context.folder("sample-booking").into();
    let mut world = World::cycling(vec![work]);
    world.context = Some(port.clone());
    world.restart();
    world.start();
    cycle::until(|| world.dots.sends() == 1).await;
    let (_, sent) = world.last_said();
    assert_eq!(sent.matches(DECIDED).count(), 1, "{sent}");
    assert!(
        sent.contains(&serde_json::to_string(&source).unwrap()),
        "{sent}"
    );

    let edit = EditPieceRequest {
        piece: PieceRef {
            piece_id: kept.id,
            project_id: booking.id,
        },
        ask: kept.ask,
        text: "하루 전까지 환불한다".into(),
        expected_generation: booking.generation,
    };
    port.edit_piece(edit).unwrap();
    let attempts = world.ledger().attempts(Some("w-1")).unwrap();
    let lends = port.lends(&[attempts[0].id.clone()]).unwrap().lends;
    assert_eq!(lends.len(), 1);
    assert_eq!(
        (&*lends[0].work_id, &*lends[0].piece.text),
        ("w-1", DECIDED)
    );
}

pub(super) fn put_said(
    ledger: &impl AkraWorkStorePort,
    who: Speaker,
    text: &str,
    answers: Vec<u64>,
) -> u64 {
    let said = Said {
        read_pieces: Vec::new(),
        project_candidates: Vec::new(),
        project_id: None,
        question_number: None,
        number: 0,
        who,
        text: text.into(),
        at: START,
        work_id: (who == Speaker::Akra).then(|| "w-1".to_owned()),
        workspace: None,
        answers,
    };
    ledger.say(&said).unwrap()
}

fn decision(sample: &Decision, id: &str, by: DecidedBy, answer: &str) -> Decision {
    Decision {
        id: id.into(),
        ask: format!("{id} 의 물음"),
        answer: Some(answer.into()),
        by,
        borrowed: None,
        locked: false,
        ..sample.clone()
    }
}

/// 돌려받기의 표시이다. 일부만 돌려준 일에는 `partly` 가 있다.
fn marks(world: &World) -> Vec<String> {
    let attempts = world.ledger().attempts(None).unwrap().into_iter();
    let mut marks: Vec<_> = attempts
        .map(|it| it.id)
        .filter(|id| id.contains("/given"))
        .collect();
    marks.sort();
    marks
}

fn wait_for(what: &str, ready: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 켜기 전에 끝난 일은 켤 때 채운다. 하나가 기다리는 사이에 사람이 지운 것은, 둘을 모두 껐다 켜도 돌아오지 않는다.
/// 장부는 둘 다 진짜이다.
#[test]
fn a_work_that_finished_before_the_context_was_on_is_given_back_once() {
    let mut context = ContextWorld::new();
    let mut world = World::new();
    let ledger = world.ledger();
    let refund = put_said(&ledger, Speaker::Me, "환불은 전액으로 하자", Vec::new());
    put_said(&ledger, Speaker::Akra, "적었습니다", vec![refund]);
    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    work.stage = WorkStage::Done;
    work.repository.as_mut().unwrap().workspace = context.folder("sample-booking").into();
    let sample = work.decisions[0].clone();
    let refund_answer = decision(&sample, "d-refund", DecidedBy::Person, "전액 환불한다");
    let mut unread = decision(&sample, "d-code", DecidedBy::Research, "이미 있다");
    unread.source = Some("src/none.rs".into());
    work.decisions = vec![refund_answer.clone(), unread];
    ledger.save(&mut work, WorkChange::default()).unwrap();
    // 기다리는 시간은 일의 마지막 시도부터 센다.
    let last = Attempt {
        id: "c-1/1".into(),
        work_id: "w-1".into(),
        started_at: chrono::Utc::now().timestamp_millis(),
        ..cycle::attempt()
    };
    let change = WorkChange {
        attempts: &[last],
        ..WorkChange::default()
    };
    ledger.save(&mut work, change).unwrap();
    // 그만둔 일도 있다.
    let another = |id: &str, stage| {
        let mut another = work.clone();
        (another.id, another.version, another.stage) = (id.into(), 0, stage);
        another.decisions = vec![refund_answer.clone()];
        another
    };
    let mut stopped = another("w-2", WorkStage::Stopped);
    ledger.save(&mut stopped, WorkChange::default()).unwrap();

    world.context = Some(context.context());
    world.restart();
    assert!(marks(&world).is_empty() && !context.files().exists());
    context.turn_on();
    wait_for("the first work", || marks(&world) == ["w-1/given/partly"]);
    let port = context.context();
    let pieces = port.list().unwrap().pieces;
    let [listed] = &pieces[..] else {
        panic!("{pieces:?}")
    };
    let kept = &listed.piece;
    assert_eq!(kept.id, "w-1/given/d-refund");
    assert_eq!(
        (kept.ask.as_deref(), &*kept.text),
        (Some("d-refund 의 물음"), "전액 환불한다")
    );
    assert_eq!(
        (&kept.author, kept.source_kind, &*kept.source_ref),
        (
            &PieceAuthor::Person {},
            SourceKind::Said,
            &*refund.to_string()
        )
    );

    let booking = context.project("sample-booking");
    port.delete_piece(DeletePieceRequest {
        piece: PieceRef {
            piece_id: kept.id.clone(),
            project_id: booking.id,
        },
        expected_generation: booking.generation,
    })
    .unwrap();
    // 뒤에 끝난 일이 채워졌으면 앞의 일도 다시 본 것이다.
    let mut later = another("w-3", WorkStage::Done);
    later.decisions.clear();
    ledger.save(&mut later, WorkChange::default()).unwrap();
    drop(port);
    context.restart();
    world.context = Some(context.context());
    world.restart();
    let after = ["w-1/given/partly", "w-3/given"];
    wait_for("the later work", || marks(&world) == after);
    assert!(context.context().list().unwrap().pieces.is_empty());
}

/// 말마다 알았다고만 답한다. 단추로 고른 말에는 그 일의 답으로 적는다.
struct Confirms;

impl AkraWorkBotPort for Confirms {
    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        _cancel: &AtomicBool,
        _timeout: Duration,
    ) -> Result<String> {
        let data: Value = serde_json::from_str(request.data)?;
        let messages = data["messages"].as_array().unwrap().iter();
        let turns = messages.map(|said| {
            json!({"reply": "네, 적었습니다", "heard": [said["number"]], "cites": [], "action": "talk",
                "workId": said["workId"].as_str().unwrap_or_default(), "answers": []})
        });
        Ok(json!({"turns": turns.collect::<Vec<_>>()}).to_string())
    }
}

/// 같은 글의 단추를 두 물음에 눌렀고, 듣는 봇이 둘 다 확인했다. 결정마다 자기 단추의 말이 출처이다.
#[tokio::test]
async fn two_equal_choices_keep_their_own_words_after_the_listener_confirms_them() {
    let context = ContextWorld::new();
    let folder = context.folder("sample-booking");
    let mut work = cycle::work("w-1", &[]);
    work.stage = WorkStage::Deciding;
    work.repository.as_mut().unwrap().workspace = folder.clone().into();
    let sample = work.decisions[0].clone();
    work.decisions = ["d-one", "d-two"]
        .map(|id| decision(&sample, id, DecidedBy::Research, "아직 모른다"))
        .into();
    let question = |id: &str| Question {
        id: format!("q-{id}"),
        decision_id: Some(id.into()),
        text: format!("{id} 을 할까요?"),
        options: vec![QuestionOption {
            id: "yes".into(),
            label: "네".into(),
        }],
    };
    work.questions = vec![question("d-one"), question("d-two")];
    let mut world = World::cycling(vec![work]);
    world.context = Some(context.context());
    world.restart();
    let settings = world.settings.clone();
    world.host().start_listening(Arc::new(Confirms), settings);
    let mut picked = Vec::new();
    for id in ["q-d-one", "q-d-two"] {
        let params = json!({"workId": "w-1", "questionId": id, "optionId": "yes"});
        let said: SayResponse = ask(world.host(), WORK_ANSWER_METHOD, params).await.unwrap();
        picked.push(said.number.to_string());
    }
    // 새 말이 오면 듣는 봇이 밀린 단추의 말에도 답한다.
    answer(&world, "지금 어때?", &folder).await;
    let confirmed = world.ledger().said(0).unwrap().into_iter();
    let confirmed = confirmed.filter(|it| it.who == Speaker::Akra && it.work_id.is_some());
    assert_eq!(confirmed.count(), 2);

    let mut work = world.work_of("w-1");
    work.stage = WorkStage::Done;
    world
        .ledger()
        .save(&mut work, WorkChange::default())
        .unwrap();
    context.turn_on();
    wait_for("the work", || marks(&world) == ["w-1/given"]);
    let mut pieces = context.context().list().unwrap().pieces;
    pieces.sort_by(|one, two| one.piece.id.cmp(&two.piece.id));
    let sources = pieces
        .into_iter()
        .map(|it| (it.piece.id, it.piece.source_ref));
    let ids = ["w-1/given/d-one", "w-1/given/d-two"].map(str::to_owned);
    assert!(sources.eq(ids.into_iter().zip(picked)));
}

#[tokio::test]
async fn startup_requires_the_complete_connection_only_for_enabled_many_projects() {
    for context_on in [false, true] {
        let context = ContextWorld::new();
        if context_on {
            context.turn_on();
        }
        for many in [false, true] {
            for cycle in [false, true] {
                let world = World::new();
                let folder = work_directory(&world.home.0);
                if many {
                    std::fs::write(folder.join("many-projects-enabled"), []).unwrap();
                }
                if cycle {
                    std::fs::write(folder.join("cycle-enabled"), []).unwrap();
                }
                let opened = build_host(
                    &world.home.0,
                    Some(world.dots.clone()),
                    world.settings.clone(),
                    context.context(),
                );
                if context_on && many {
                    let missing = build_host(
                        &world.home.0,
                        None,
                        world.settings.clone(),
                        context.context(),
                    );
                    assert!(
                        matches!(missing, Err(e) if e.to_string() == "akra_many_projects_not_connected")
                    );
                }
                let host = opened.unwrap().unwrap();
                let read = host
                    .request(WORK_READ_METHOD.into(), json!({"after": 0}))
                    .await
                    .unwrap();
                let expected = if context_on && many {
                    json!({
                        "said": [], "works": [], "projects": [], "parts": [],
                        "others": { "count": 2, "working": 0 }, "lockChanges": 1
                    })
                } else {
                    json!({"said": [], "works": []})
                };
                assert_eq!(
                    read, expected,
                    "context={context_on} many={many} cycle={cycle}"
                );
            }
        }
    }
}

#[test]
fn context_reservations_survive_a_restart_on_either_side_of_put() {
    use crate::application::port::inbound::project_context_port::{
        ConfigureRequest, ForgetRequest,
    };
    use crate::application::port::outbound::akra_work_store_port::{PendingPiece, WorkBatch};
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Failure {
        Before,
        After,
        Finish,
        Storage,
        Disabled,
        Forgot,
    }
    for interruption in [
        Failure::Before,
        Failure::After,
        Failure::Finish,
        Failure::Storage,
        Failure::Disabled,
        Failure::Forgot,
    ] {
        let context = ContextWorld::new();
        context.turn_on();
        context.collected(3);
        let mut world = World::new();
        world.context = Some(context.context());
        world.restart();
        let ledger = world.ledger();
        let store = ledger.many().unwrap();
        let number = put_said(&ledger, Speaker::Me, "환불은 전액으로 합니다", vec![]);
        let project = context.project("sample-booking");
        let request = piece(
            &project,
            SourceKind::Said,
            &number.to_string(),
            "환불은 전액이다",
        );
        let id = request.piece.id.clone();
        let batch = WorkBatch {
            pieces: vec![PendingPiece {
                id: id.clone(),
                request: request.clone(),
            }],
            ..Default::default()
        };
        store.commit(&batch, Default::default()).unwrap();
        let port = context.context();
        assert!(port.list().unwrap().pieces.is_empty());
        match interruption {
            Failure::Forgot => {
                port.forget(ForgetRequest {
                    project_id: project.id,
                    expected_generation: project.generation,
                })
                .unwrap();
            }
            Failure::Disabled => {
                port.configure(ConfigureRequest {
                    enabled: false,
                    locked_projects: vec![],
                })
                .unwrap();
                world
                    .host()
                    .connect_many_projects(
                        true,
                        Some(Arc::new(ReplaceAt {
                            reads: AtomicUsize::new(0),
                            allowed: 0,
                        })),
                    )
                    .unwrap();
                assert_eq!(store.pending_pieces().unwrap().len(), 1);
                context.turn_on();
            }
            Failure::Storage => {
                let broken =
                    rusqlite::Connection::open(context.files().join("context.sqlite")).unwrap();
                broken
                    .execute_batch("CREATE TABLE broken (id TEXT)")
                    .unwrap();
                world
                    .host()
                    .connect_many_projects(
                        true,
                        Some(Arc::new(ReplaceAt {
                            reads: AtomicUsize::new(0),
                            allowed: 0,
                        })),
                    )
                    .unwrap();
                broken.execute_batch("DROP TABLE broken").unwrap();
                assert_eq!(store.pending_pieces().unwrap().len(), 1);
            }
            Failure::After | Failure::Finish => {
                port.put_piece(request).unwrap();
                if interruption == Failure::Finish {
                    let broken = rusqlite::Connection::open(
                        work_directory(&world.home.0).join("akra-work.db"),
                    )
                    .unwrap();
                    broken
                        .execute_batch("CREATE TABLE broken (id TEXT)")
                        .unwrap();
                    assert!(store.finish_piece(&id).is_err());
                    broken.execute_batch("DROP TABLE broken").unwrap();
                }
            }
            Failure::Before => {}
        }
        world.restart(); // 스위치를 켜기 전에는 쓰지 않는다.
        assert_eq!(store.pending_pieces().unwrap().len(), 1);
        std::fs::write(
            work_directory(&world.home.0).join("many-projects-enabled"),
            [],
        )
        .unwrap();
        world.restart();
        assert!(store.pending_pieces().unwrap().is_empty());
        world.restart();
        let pieces = port.list().unwrap().pieces;
        if interruption == Failure::Forgot {
            assert!(pieces.is_empty());
        } else {
            assert_eq!(pieces.len(), 1);
            assert_eq!(pieces[0].piece.id, id);
        }
    }
}

struct ReplaceAt {
    reads: AtomicUsize,
    allowed: usize,
}

impl crate::application::port::outbound::akra_work_project_port::AkraWorkProjectPort for ReplaceAt {
    fn lock_changes(&self) -> u64 {
        0
    }

    fn resolve(
        &self,
        _: &crate::domain::akra_work::speech::ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        if self.reads.fetch_add(1, Ordering::SeqCst) >= self.allowed {
            return Err(RepositoryIssue::Changed);
        }
        Ok(("sample/booking".into(), expected.unwrap().clone()))
    }
}

#[derive(Default)]
struct Inspect(AtomicUsize);

impl crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort for Inspect {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(vec![])
    }

    fn read(
        &self,
        _: &WorkRepository,
        _: &[String],
    ) -> Result<Vec<crate::application::port::outbound::akra_work_code_port::CodeFile>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(vec![])
    }
}

#[tokio::test]
async fn replacing_the_repo_after_a_step_starts_blocks_code_and_bot_and_dot() {
    use crate::domain::akra_work::{attempt::Role, speech::ProjectKey};
    for (role, allowed, kernel) in [
        (Role::Explore, 1, false),
        (Role::Explore, 2, false), // 파일 목록은 읽었고, 봇을 부르기 직전
        (Role::Plan, 1, false),
        (Role::Build, 2, false), // 단계 시작과 저장소 확인 뒤 dot 또는 kernel 을 부르기 직전
        (Role::Build, 3, true),
    ] {
        let context = ContextWorld::new();
        context.turn_on();
        context.collected(3);
        let booking = context.project("sample-booking");
        let mut work = cycle::work("w-1", &[("c-1", &[])]);
        work.project_id = Some(ProjectKey {
            id: booking.id,
            generation: booking.generation,
        });
        work.repository.as_mut().unwrap().workspace = context.folder("sample-booking").into();
        if role != Role::Build {
            work.decisions.clear();
            work.stage = WorkStage::Deciding;
            work.chunks.clear();
        }
        let mut world = World::cycling(vec![]);
        world.context = Some(context.context());
        world.restart();
        if kernel {
            let mut settings = world.settings.load();
            settings.on = vec![Engine::Codex];
            world.settings.save(&settings).unwrap();
        }
        let projects = Arc::new(ReplaceAt {
            reads: AtomicUsize::new(0),
            allowed,
        });
        world
            .host()
            .connect_many_projects(true, Some(projects.clone()))
            .unwrap();
        let attempts = if role == Role::Build {
            vec![]
        } else {
            vec![Attempt {
                id: "plan-1".into(),
                work_id: work.id.clone(),
                role,
                revision: work.revision,
                state: AttemptState::Sending,
                ..cycle::attempt()
            }]
        };
        world
            .ledger()
            .save(
                &mut work,
                WorkChange {
                    attempts: &attempts,
                    ..Default::default()
                },
            )
            .unwrap();
        let bot = Arc::new(Bot::default());
        let code = Arc::new(Inspect::default());
        world
            .host()
            .start_planning(bot.clone(), world.settings.clone(), code.clone());
        cycle::soon(|| {
            world
                .work_of("w-1")
                .questions
                .iter()
                .any(|q| q.text.contains("저장소"))
        })
        .await;
        assert!(projects.reads.load(Ordering::SeqCst) > allowed);
        assert_eq!(world.work_of("w-1").repository, work.repository);
        assert_eq!(world.dots.sends(), 0);
        assert!(bot.records.lock().unwrap().is_empty());
        assert!(world.kernel.jobs.lock().unwrap().is_empty());
        if role == Role::Build {
            let actual = world.ledger().attempts(Some("w-1")).unwrap();
            assert!(
                actual
                    .iter()
                    .any(|a| a.engine == if kernel { Engine::Codex } else { Engine::Dot }),
                "{actual:?}"
            );
        }
        assert_eq!(
            code.0.load(Ordering::SeqCst),
            usize::from(role == Role::Explore && allowed == 2)
        );
        if role != Role::Build {
            let mut expected = attempts;
            expected[0].state = AttemptState::Deferred;
            assert_eq!(world.ledger().attempts(None).unwrap(), expected);
            assert_eq!(world.work_of("w-1").budget, work.budget);
        }
        if role == Role::Plan {
            world.stop().await;
            world.restart();
            world
                .host()
                .connect_many_projects(
                    true,
                    Some(Arc::new(ReplaceAt {
                        reads: AtomicUsize::new(0),
                        allowed: usize::MAX,
                    })),
                )
                .unwrap();
            world
                .host()
                .start_planning(Arc::new(Recovered), world.settings.clone(), code.clone());
            cycle::soon(|| !world.ledger().receipts("w-1").unwrap().is_empty()).await;
            assert_eq!(
                world.ledger().receipts("w-1").unwrap()[0].attempt_id,
                "plan-1"
            );
            assert_eq!(world.work_of("w-1").budget, work.budget);
            assert_eq!(world.ledger().attempts(None).unwrap().len(), 1);
        }
    }
}

struct Recovered;
impl AkraWorkBotPort for Recovered {
    fn read(&self, _: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        Ok(json!({"result":"person","line":"기획","artifact":{"check":"확인","sheet":[],
            "decisions":[{"ask":"위치","answer":"","by":"person","personAsk":"어디에 보일까요?","source":"","check":"","options":["여기","따로"]}]
        }}).to_string())
    }
}
