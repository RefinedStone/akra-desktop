//! 던지기의 호스트에 프로젝트의 맥락을 꽂은 뒤이다. 맥락의 장부와 말의 장부는 진짜이다.
use super::*;
use crate::application::port::inbound::akra_work_host_port::{
    ReadResponse, SayResponse, WORK_READ_METHOD, WORK_SAY_METHOD,
};
use crate::application::port::inbound::project_context_port::{
    DeletePieceRequest, EditPieceRequest, ProjectContextError, ProjectContextPort,
};
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::port::outbound::akra_work_store_port::WorkChange;
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamReadiness;
use crate::composition::project_context::tests::{World as ContextWorld, piece, talk_item};
use crate::domain::akra_work::engine::EngineSettings;
use crate::domain::akra_work::{DecidedBy, Said, Speaker, WorkStage};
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
struct Bot;

impl AkraWorkBotPort for Bot {
    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        _cancel: &AtomicBool,
        _timeout: Duration,
    ) -> Result<String> {
        let data: Value = serde_json::from_str(request.data)?;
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
        } else if excerpt.is_object() {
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
    world.host().start_listening(Arc::new(Bot), settings);
    let folder = context.folder("sample-booking");
    let refs = |said: &Said| {
        let read = said.read_pieces.iter();
        let mut refs: Vec<_> = read.map(|it| it.source_ref.clone()).collect();
        refs.sort_unstable();
        refs
    };

    let seat = answer(&world, "좌석은 몇 개로 했지?", &folder).await;
    assert_eq!(seat.text, "답입니다");
    assert_eq!(refs(&seat), [talk_item("talk-seat", 0)]);
    assert_eq!(seat.read_pieces[0].text, "좌석은 여덟 개로 합니다");

    let refund = answer(&world, "환불은 전액으로 정하자", &folder).await;
    let decided = refund.answers[0].to_string();
    let pieces = context.context().list().unwrap().pieces;
    let decided_piece = pieces.iter().find(|it| it.piece.source_ref == decided);
    assert_eq!(decided_piece.unwrap().piece.text, "환불은 전액으로 한다");

    let again = answer(&world, "환불 좌석은 어떻게 했지?", &folder).await;
    assert_eq!(refs(&again), [decided, talk_item("talk-seat", 0)]);
}

/// 다시 켜진 Gateway 는 Codex 보다 먼저 듣는다. 그 사이에도 답은 기록에서 나온다.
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
    let settings = world.settings.clone();
    world.host().start_listening(Arc::new(Bot), settings);
    cycle::soon(|| context.codex.a_list_waits()).await;
    let ready = GatewayUpstreamReadiness::Ready;
    context.codex.readiness.send_replace(ready);

    let seat = answered(&world, 1).await;
    assert_eq!(seat.text, "답입니다");
    assert_eq!(seat.read_pieces[0].source_ref, talk_item("talk-seat", 0));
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
    work.repository.as_mut().unwrap().workspace = context.folder("sample-booking");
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

/// V2 전에 끝난 일은 켤 때 채운다. 그 뒤로는 사람이 지운 것도 되살아나지 않는다. 장부는 둘 다 진짜이다.
#[test]
fn a_work_that_finished_before_the_context_was_on_is_given_back_once() {
    let context = ContextWorld::new();
    let mut world = World::new();
    let ledger = world.ledger();
    let said = |who, text: &str, answers: Vec<u64>| Said {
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
    let refund = ledger
        .say(&said(Speaker::Me, "환불은 전액으로 하자", Vec::new()))
        .unwrap();
    ledger
        .say(&said(Speaker::Akra, "적었습니다", vec![refund]))
        .unwrap();
    let mut work = cycle::work("w-1", &[("c-1", &[])]);
    work.stage = WorkStage::Done;
    work.repository.as_mut().unwrap().workspace = context.folder("sample-booking");
    let mut decision = work.decisions[0].clone();
    decision.ask = "환불은 얼마인가?".into();
    decision.answer = Some("전액 환불한다".into());
    (decision.by, decision.borrowed, decision.locked) = (DecidedBy::Person, None, false);
    let refund_id = decision.id.clone();
    work.decisions = vec![decision];
    ledger.save(&mut work, WorkChange::default()).unwrap();
    // 그만둔 일도 있다.
    let mut stopped = work.clone();
    (stopped.id, stopped.version, stopped.stage) = ("w-2".into(), 0, WorkStage::Stopped);
    ledger.save(&mut stopped, WorkChange::default()).unwrap();

    world.context = Some(context.context());
    world.restart();
    let port = context.context();
    let given = |world: &World| {
        let mut attempts = world.ledger().attempts(None).unwrap();
        attempts.retain(|it| it.id.ends_with("/given"));
        attempts
            .into_iter()
            .map(|it| it.work_id)
            .collect::<Vec<_>>()
    };
    assert!(given(&world).is_empty() && !context.files().exists());
    context.turn_on();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while given(&world).is_empty() {
        assert!(std::time::Instant::now() < deadline, "not given back");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(given(&world), ["w-1"]);
    let pieces = port.list().unwrap().pieces;
    let [listed] = &pieces[..] else {
        panic!("{pieces:?}")
    };
    let kept = &listed.piece;
    assert_eq!(kept.id, format!("w-1/given/{refund_id}"));
    assert_eq!(
        (kept.ask.as_deref(), &*kept.text),
        (Some("환불은 얼마인가?"), "전액 환불한다")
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
    // 읽기를 켜고 끄는 것도 모으기를 깨운다.
    for reading in [false, true] {
        port.set_reading(reading).unwrap();
    }
    context.collected(3);
    std::thread::sleep(Duration::from_millis(100));
    assert!(port.list().unwrap().pieces.is_empty());
    assert_eq!(given(&world), ["w-1"]);
}
