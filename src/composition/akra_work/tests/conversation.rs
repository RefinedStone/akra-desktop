//! The C7 contract against the real host and SQLite, with no model or account.
use super::*;
use crate::application::port::inbound::akra_work_host_port::{
    AnswerRequest, ReadResponse, SayResponse, WORK_ANSWER_METHOD, WORK_READ_METHOD,
    WORK_SAY_METHOD, WORK_STOP_METHOD,
};
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStorePort, WorkChange};
use crate::domain::akra_work::attempt::{Attempt, AttemptState, LinkedBy, LinkedPull};
use crate::domain::akra_work::{Chunk, ChunkState, DecidedBy, Speaker, Work, WorkStage};
use futures_util::StreamExt;

fn ledger(world: &World) -> SqliteAkraWorkStore {
    SqliteAkraWorkStore::open(&work_directory(&world.home.0)).unwrap()
}

fn deciding() -> Work {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let mut work: Work = serde_json::from_value(
        fixture["methods"]["read"]["results"]["deciding"]["works"][0]["work"].clone(),
    )
    .unwrap();
    work.version = 0;
    work
}

async fn read(world: &World, after: u64) -> ReadResponse {
    ask(world.host(), WORK_READ_METHOD, json!({"after": after}))
        .await
        .unwrap()
}

fn selection(work: &str, option: &str) -> Value {
    serde_json::to_value(AnswerRequest {
        work_id: work.into(),
        question_id: "q-place".into(),
        option_id: option.into(),
    })
    .unwrap()
}

#[tokio::test]
async fn speech_is_exact_durable_and_independent_of_engines_or_repository_access() {
    let mut world = World::new();
    world.turn_dot(false);
    world.repository_down.store(true, Ordering::SeqCst);
    let host = world.host();
    let mut changes = host.changes();
    let params =
        json!({"text": "  후기\n기능을 해 줘  ", "workspace": "/work/../work/sample-booking"});
    let written: SayResponse = ask(host.clone(), WORK_SAY_METHOD, params.clone())
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), changes.next())
        .await
        .unwrap()
        .unwrap();
    let free: SayResponse = ask(
        host,
        WORK_SAY_METHOD,
        json!({"text":"샘플 프로젝트", "workspace":null, "projectId":"p-example", "questionNumber":7}),
    )
    .await
    .unwrap();
    assert_eq!(free.number, written.number + 1);
    let snapshot = read(&world, 0).await;
    assert!(!snapshot.answering, "no bot is connected to this host");
    assert_eq!(snapshot.said[0].text, params["text"].as_str().unwrap());
    assert_eq!(
        snapshot.said[0].workspace.as_deref(),
        params["workspace"].as_str()
    );
    assert_eq!(snapshot.said[0].who, Speaker::Me);
    assert_eq!(snapshot.said[0].at, START);
    let picked: Vec<_> = snapshot
        .said
        .iter()
        .map(|said| (said.project_id.as_deref(), said.question_number))
        .collect();
    assert_eq!(picked, [(None, None), (Some("p-example"), Some(7))]);
    assert!(
        snapshot
            .said
            .iter()
            .all(|said| said.work_id.is_none() && said.answers.is_empty())
    );
    assert!(snapshot.works.is_empty());
    assert_eq!(world.dots.sends(), 0);

    drop(changes);
    world.restart();
    assert_eq!(read(&world, 0).await, snapshot);
    assert_eq!(read(&world, written.number).await.said.len(), 1);
    assert!(read(&world, free.number).await.said.is_empty());
    assert_eq!(world.dots.sends(), 0);
}

#[tokio::test]
async fn an_answer_commits_its_speech_decision_and_question_together() {
    let mut world = World::new();
    world.turn_dot(false);
    let db = ledger(&world);
    let mut work = deciding();
    work.questions[0].options[0].label = "  체험 소개 바로 아래  ".into();
    let original_revision = work.revision;
    let budget = work.budget.clone();
    db.save(&mut work, WorkChange::default()).unwrap();
    let mut other = work.clone();
    other.id = "other-work".into();
    other.repository.as_mut().unwrap().workspace = "/work/other".into();
    other.version = 0;
    db.save(&mut other, WorkChange::default()).unwrap();
    let settings = world.settings.load();

    let answer: SayResponse = ask(
        world.host(),
        WORK_ANSWER_METHOD,
        selection(&work.id, "below"),
    )
    .await
    .unwrap();
    let snapshot = read(&world, 0).await;
    let spoken = snapshot
        .said
        .iter()
        .find(|s| s.number == answer.number)
        .unwrap();
    assert_eq!(spoken.text, "  체험 소개 바로 아래  ");
    assert_eq!(spoken.work_id.as_deref(), Some(work.id.as_str()));
    assert_eq!(
        spoken.workspace,
        work.repository.as_ref().map(|r| r.workspace.0.clone())
    );
    let answered = &snapshot
        .works
        .iter()
        .find(|v| v.work.id == work.id)
        .unwrap()
        .work;
    assert!(answered.questions.is_empty());
    assert_eq!(answered.revision, original_revision + 1);
    assert_eq!(answered.budget, budget);
    let decision = answered
        .decisions
        .iter()
        .find(|d| d.id == "d-place")
        .unwrap();
    assert_eq!(decision.answer.as_deref(), Some("  체험 소개 바로 아래  "));
    assert_eq!(decision.by, DecidedBy::Person);
    assert_eq!(decision.revision, answered.revision);
    assert_eq!(db.work("other-work").unwrap(), Some(other));
    assert_eq!(world.settings.load(), settings);
    assert_eq!(world.dots.sends(), 0);
    let duplicate = ask::<SayResponse>(
        world.host(),
        WORK_ANSWER_METHOD,
        selection(&work.id, "below"),
    )
    .await;
    assert_eq!(duplicate.unwrap_err(), "akra_question_missing");
    assert_eq!(read(&world, answer.number).await.said.len(), 0);
    drop(db);
    world.restart();
    assert_eq!(read(&world, 0).await, snapshot);
}

#[tokio::test]
async fn competing_answers_record_only_one_selection() {
    let world = World::new();
    let db = ledger(&world);
    let mut work = deciding();
    db.save(&mut work, WorkChange::default()).unwrap();
    let (left, right) = tokio::join!(
        ask::<SayResponse>(
            world.host(),
            WORK_ANSWER_METHOD,
            selection(&work.id, "below")
        ),
        ask::<SayResponse>(
            world.host(),
            WORK_ANSWER_METHOD,
            selection(&work.id, "page")
        ),
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let (winner, refused) = match (left, right) {
        (Ok(winner), Err(refused)) | (Err(refused), Ok(winner)) => (winner, refused),
        other => panic!("only one answer must commit: {other:?}"),
    };
    assert!(matches!(
        refused.as_str(),
        "akra_work_stale" | "akra_question_missing"
    ));
    let snapshot = read(&world, 0).await;
    assert_eq!(snapshot.said.len(), 1);
    assert_eq!(winner.number, snapshot.said[0].number);
    assert!(snapshot.works[0].work.questions.is_empty());
    assert_eq!(
        snapshot.works[0]
            .work
            .decisions
            .iter()
            .find(|d| d.id == "d-place")
            .unwrap()
            .answer
            .as_ref(),
        Some(&snapshot.said[0].text)
    );
}

#[tokio::test]
async fn invalid_and_locked_choices_never_consume_a_question_or_append_speech() {
    let world = World::new();
    let db = ledger(&world);
    let mut work = deciding();
    work.decisions
        .iter_mut()
        .find(|d| d.id == "d-place")
        .unwrap()
        .locked = true;
    db.save(&mut work, WorkChange::default()).unwrap();
    for params in [
        selection("not-the-work", "below"),
        selection(&work.id, "not-the-option"),
        selection(&work.id, "below"),
        json!({"workId":work.id,"questionId":"not-the-question","optionId":"below"}),
        json!({"workId":work.id,"questionId":"q-place","optionId":"below","revision":0}),
    ] {
        assert!(
            ask::<SayResponse>(world.host(), WORK_ANSWER_METHOD, params)
                .await
                .is_err()
        );
    }
    assert!(db.said(0).unwrap().is_empty());
    assert_eq!(db.work(&work.id).unwrap(), Some(work.clone()));
    // Owner reads keep locked decisions; only outbound delegation hides them.
    assert_eq!(read(&world, 0).await.works[0].work, work);
    work.stage = WorkStage::Stopped;
    db.save(&mut work, WorkChange::default()).unwrap();
    assert_eq!(
        ask::<SayResponse>(
            world.host(),
            WORK_ANSWER_METHOD,
            selection(&work.id, "below")
        )
        .await
        .unwrap_err(),
        "akra_work_closed"
    );
}

#[tokio::test]
async fn read_returns_every_work_but_only_later_speech_and_scoped_room_ids() {
    let world = World::new();
    world.throw("thrown").await.unwrap();
    let db = ledger(&world);
    let mut work = deciding();
    db.save(&mut work, WorkChange::default()).unwrap();
    let written: SayResponse = ask(
        world.host(),
        WORK_SAY_METHOD,
        json!({"text":"hello","workspace":null}),
    )
    .await
    .unwrap();
    let snapshot = read(&world, written.number).await;
    assert!(snapshot.said.is_empty());
    assert_eq!(snapshot.works.len(), 2);
    let thrown = snapshot
        .works
        .iter()
        .find(|v| v.work.id == "thrown")
        .unwrap();
    assert_eq!(thrown.dot_room.as_ref().unwrap().dot_id, "dot-1");
    assert_eq!(thrown.dot_room.as_ref().unwrap().room_id, "room-1");
    assert!(
        snapshot
            .works
            .iter()
            .find(|v| v.work.id == work.id)
            .unwrap()
            .dot_room
            .is_none()
    );
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test]
async fn rejected_speech_and_invalid_cursor_do_not_notify_or_write() {
    let world = World::new();
    let host = world.host();
    let mut changes = host.changes();
    for params in [
        json!({"text":" \n","workspace":null}),
        json!({"text":"hello","workspace":" "}),
        json!({"text":"hello","workspace":null,"projectId":" "}),
        json!({"text":"hello","workspace":null,"workId":"unknown"}),
    ] {
        assert!(
            ask::<SayResponse>(host.clone(), WORK_SAY_METHOD, params)
                .await
                .is_err()
        );
    }
    assert!(
        ask::<ReadResponse>(
            host,
            WORK_READ_METHOD,
            json!({"after":9_007_199_254_740_992_u64})
        )
        .await
        .is_err()
    );
    assert!(read(&world, 0).await.said.is_empty());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(20), changes.next())
            .await
            .is_err()
    );
    assert_eq!(world.dots.sends(), 0);
}

impl World {
    pub(crate) fn seed_conversation_work(&self, mut work: Work) {
        ledger(self).save(&mut work, WorkChange::default()).unwrap();
    }
}

#[tokio::test]
async fn answering_a_decision_retires_only_its_active_chunk_and_attempt() {
    let world = World::new();
    let db = ledger(&world);
    let mut work = deciding();
    work.stage = WorkStage::Doing;
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let chunks = &fixture["methods"]["read"]["results"]["feature"]["works"][0]["work"]["chunks"];
    let mut related: Chunk = serde_json::from_value(chunks[2].clone()).unwrap();
    let mut unrelated: Chunk = serde_json::from_value(chunks[1].clone()).unwrap();
    related.state = ChunkState::Checking;
    related.attempt_id = Some("related-attempt".into());
    related.pull = unrelated.pull.take();
    unrelated.state = ChunkState::Building;
    unrelated.keeps = vec!["d-who".into()];
    unrelated.attempt_id = Some("unrelated-attempt".into());
    let make_attempt = |chunk: &Chunk| {
        let mut attempt: Attempt =
            serde_json::from_value(fixture["ledger"]["attempts"][4].clone()).unwrap();
        attempt.id = chunk.attempt_id.clone().unwrap();
        attempt.work_id = work.id.clone();
        attempt.chunk_id = Some(chunk.id.clone());
        attempt.revision = chunk.revision;
        attempt.state = AttemptState::Thrown;
        attempt.linked = chunk.pull.clone().map(|pull| LinkedPull {
            pull,
            linked_by: LinkedBy::Delivery,
        });
        attempt
    };
    let related_before = make_attempt(&related);
    let unrelated_before = make_attempt(&unrelated);
    work.chunks = vec![related, unrelated.clone()];
    db.save(
        &mut work,
        WorkChange {
            attempts: &[related_before.clone(), unrelated_before.clone()],
            ..WorkChange::default()
        },
    )
    .unwrap();
    let ack: SayResponse = ask(
        world.host(),
        WORK_ANSWER_METHOD,
        selection(&work.id, "below"),
    )
    .await
    .unwrap();
    let updated = db.work(&work.id).unwrap().unwrap();
    let said = db.said(0).unwrap();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].number, ack.number);
    assert!(updated.questions.is_empty());
    assert_eq!(updated.revision, work.revision + 1);
    // 앞의 답으로 쓴 할 일을 그대로 다시 시키지 않는다. 새 답으로 다시 나눈다.
    assert_eq!(updated.stage, WorkStage::Deciding);
    assert_eq!(updated.chunks[0].state, ChunkState::Dropped);
    assert_eq!(updated.chunks[0].revision, updated.revision);
    assert!(updated.chunks[0].attempt_id.is_none());
    assert!(updated.chunks[0].pull.is_none());
    assert_eq!(updated.chunks[1], unrelated);
    let attempts = db.attempts(Some(&work.id)).unwrap();
    assert!(attempts.contains(&Attempt {
        state: AttemptState::Dropped,
        ..related_before
    }));
    assert!(attempts.contains(&unrelated_before));
    assert_eq!(world.dots.sends(), 0);
}

#[tokio::test]
async fn stopping_one_work_is_durable_idempotent_and_does_not_stop_a_neighbor() {
    let mut world = World::new();
    let db = ledger(&world);
    let mut work = deciding();
    let mut other = deciding();
    other.id = "other".into();
    db.save(&mut work, WorkChange::default()).unwrap();
    db.save(&mut other, WorkChange::default()).unwrap();
    let host = world.host();
    for params in [
        json!({"workId":"unknown","revision":work.revision}),
        json!({"workId":work.id,"revision":work.revision+1}),
        json!({"workId":work.id}),
    ] {
        assert!(
            ask::<Value>(host.clone(), WORK_STOP_METHOD, params)
                .await
                .is_err()
        );
    }
    assert_eq!(db.work(&work.id).unwrap().unwrap(), work);
    let stop = json!({"workId":work.id,"revision":work.revision});
    for _ in 0..2 {
        let result = ask::<Value>(host.clone(), WORK_STOP_METHOD, stop.clone())
            .await
            .unwrap();
        assert_eq!(result, json!({"workId":work.id}));
    }
    assert!(
        ask::<Value>(
            host.clone(),
            WORK_ANSWER_METHOD,
            selection(&work.id, "below")
        )
        .await
        .is_err()
    );
    drop(host);
    world.restart();
    let stopped = ledger(&world).work(&work.id).unwrap().unwrap();
    assert_eq!(stopped.stage, WorkStage::Stopped);
    assert_eq!(stopped.version, work.version + 1);
    assert!(stopped.questions.is_empty());
    assert_eq!(stopped.budget, work.budget);
    assert_eq!(ledger(&world).work(&other.id).unwrap().unwrap(), other);
    assert!(read(&world, 0).await.said.is_empty());
    assert_eq!(world.dots.sends(), 0);
}

#[tokio::test]
async fn stopping_a_sent_throw_closes_the_attempt_and_notifies_the_same_dot_only_once() {
    let world = World::new();
    let db = ledger(&world);
    let thrown = world.throw("thrown").await.unwrap();
    let before = db.work("thrown").unwrap().unwrap();
    world.clock.fetch_add(MINUTE, Ordering::SeqCst);
    let neighbor = world.throw("same-title").await.unwrap();
    let other = db.work("same-title").unwrap().unwrap();
    assert_eq!(before.chunks[0].title, other.chunks[0].title);
    world.clock.fetch_add(MINUTE, Ordering::SeqCst);
    for _ in 0..2 {
        ask::<Value>(
            world.host(),
            WORK_STOP_METHOD,
            json!({"workId":"thrown","revision":before.revision}),
        )
        .await
        .unwrap();
    }
    let stopped = db.work("thrown").unwrap().unwrap();
    assert_eq!(stopped.stage, WorkStage::Stopped);
    assert_eq!(stopped.budget, before.budget);
    assert!(
        stopped
            .chunks
            .iter()
            .all(|c| c.state == ChunkState::Dropped && c.attempt_id.is_none())
    );
    super::cycle::soon(|| {
        db.attempts(Some("thrown")).unwrap().iter().any(|attempt| {
            attempt.id == thrown.attempt.id
                && attempt.state == AttemptState::Dropped
                && attempt
                    .throw
                    .as_ref()
                    .is_some_and(|t| t.messages.len() == 2 && t.messages[1].sent.is_some())
        })
    })
    .await;
    assert_eq!(world.dots.sends(), 3);
    let messages = world.dots.room.lock().unwrap();
    let stopped_text = &messages[2].text;
    let branch = crate::domain::akra_work::pull_link::work_branch;
    assert!(stopped_text.contains(&before.project));
    assert!(stopped_text.contains(&branch(&thrown.attempt.id)));
    assert!(!stopped_text.contains(&branch(&neighbor.attempt.id)));
    assert_eq!(db.work("same-title").unwrap().unwrap(), other);
    assert_eq!(
        db.attempts(Some("same-title")).unwrap(),
        vec![neighbor.attempt]
    );
    assert_eq!(db.work("thrown").unwrap().unwrap().budget, before.budget);
}

#[tokio::test]
async fn stopping_keeps_the_already_merged_chunk_and_unmerged_pull_reference() {
    let world = World::new();
    let db = ledger(&world);
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let mut work: Work = serde_json::from_value(
        fixture["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
    )
    .unwrap();
    work.version = 0;
    assert_eq!(work.chunks[0].state, ChunkState::Merged);
    assert!(work.chunks[1].pull.is_some());
    db.save(&mut work, WorkChange::default()).unwrap();
    ask::<Value>(
        world.host(),
        WORK_STOP_METHOD,
        json!({"workId":work.id,"revision":work.revision}),
    )
    .await
    .unwrap();
    let after = db.work(&work.id).unwrap().unwrap();
    assert_eq!(after.chunks[0], work.chunks[0]);
    assert_eq!(after.chunks[1].state, ChunkState::Dropped);
    assert_eq!(after.chunks[1].pull, work.chunks[1].pull);
}
