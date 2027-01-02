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
async fn read_folds_only_unlocked_optionless_code_lookups_without_spending() {
    let world = World::new();
    let db = ledger(&world);
    let mut work = deciding();
    let text = "Where is read_config defined?";
    work.budget.sends_left = 0;
    work.decisions[2].ask = text.into();
    work.questions[0].text = text.into();
    let options = std::mem::take(&mut work.questions[0].options);
    db.save(&mut work, WorkChange::default()).unwrap();
    let snapshot = read(&world, 0).await;
    assert_eq!(
        json!(snapshot.works[0])["technicalQuestionIds"],
        json!(["q-place"])
    );
    work.decisions[2].locked = true;
    db.save(&mut work, WorkChange::default()).unwrap();
    assert!(
        read(&world, 0).await.works[0]
            .technical_question_ids
            .is_empty()
    );
    work.decisions[2].locked = false;
    work.questions[0].options = options;
    db.save(&mut work, WorkChange::default()).unwrap();
    assert!(
        read(&world, 0).await.works[0]
            .technical_question_ids
            .is_empty()
    );
    assert_eq!(world.dots.sends(), 0);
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

mod many {
    mod sources;

    use super::*;
    use crate::application::port::inbound::akra_work_host_port::{
        OtherProjects, ProjectState, WaitReason, delivery_proof,
    };
    use crate::application::port::outbound::akra_work_project_port::{
        AkraWorkProjectPort, RepositoryIssue,
    };
    use crate::application::port::outbound::akra_work_store_port::WorkBatch;
    use crate::domain::akra_work::{
        Said, WorkRepository,
        share::Limits,
        speech::{PartCandidate, PartId, PartState, ProjectKey, SpeechPart},
    };
    use crate::domain::project_context::{ListedProject, Project, ProjectCandidate};
    use crate::test_utils::project_context::FakeProjectContext;
    use std::sync::atomic::AtomicU64;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Policy {
        number: AtomicU64,
        lock_during_read: AtomicBool,
    }
    impl AkraWorkProjectPort for Policy {
        fn lock_changes(&self) -> u64 {
            if self.lock_during_read.swap(false, Ordering::SeqCst) {
                self.number.fetch_add(1, Ordering::SeqCst)
            } else {
                self.number.load(Ordering::SeqCst)
            }
        }
        fn resolve(
            &self,
            _: &ProjectKey,
            expected: Option<&WorkRepository>,
        ) -> Result<(String, WorkRepository), RepositoryIssue> {
            let repo = expected
                .cloned()
                .unwrap_or_else(|| task(1).repository.unwrap());
            Ok(("sample/booking".into(), repo))
        }
    }

    fn connect(world: &World, count: usize) -> (Arc<FakeProjectContext>, Arc<Policy>) {
        let port = Arc::<FakeProjectContext>::default();
        {
            let mut data = port.state.lock().unwrap();
            data.status.enabled = true;
            data.listed.projects = (1..=count)
                .map(|i| ListedProject {
                    project: Project {
                        id: key(i).id,
                        generation: 0,
                        name: if i < 3 {
                            "같은 이름".into()
                        } else {
                            format!("예시{i}")
                        },
                        locked: false,
                        places: vec![],
                        aliases: vec![],
                    },
                    talks: 0,
                    repository_unclear: false,
                })
                .collect();
        }
        let policy = Arc::<Policy>::default();
        assert!(world.host().connect_project_context(port.clone()).is_ok());
        world
            .host()
            .connect_many_projects(true, Some(policy.clone()))
            .unwrap();
        (port, policy)
    }

    fn key(i: usize) -> ProjectKey {
        ProjectKey {
            id: format!("p{i}"),
            generation: 0,
        }
    }

    fn say(text: &str) -> Said {
        Said {
            who: Speaker::Me,
            text: text.into(),
            number: 0,
            at: START,
            work_id: None,
            workspace: None,
            answers: vec![],
            read_pieces: vec![],
            project_candidates: vec![],
            project_id: None,
            question_number: None,
        }
    }

    fn task(i: usize) -> Work {
        let mut w = cycle::work(&format!("w-{i}"), &[(&format!("c-{i}"), &[])]);
        w.project_id = Some(key(i));
        w.goal = format!("{i}번의 검색을 고쳐 줘.");
        w
    }

    /// 한 번에 말한 일이다. 묶음과 별도로 쓴 일은 이 대화의 밖에 있다.
    fn record(db: &SqliteAkraWorkStore, works: Vec<Work>) -> u64 {
        let text = works
            .iter()
            .map(|w| w.goal.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let number = db.say(&say(&text)).unwrap();
        let parts = works
            .iter()
            .enumerate()
            .map(|(i, w)| SpeechPart {
                id: PartId {
                    number,
                    order: i as u32 + 1,
                },
                version: 1,
                text: w.goal.clone(),
                occurrence: 1,
                project: w.project_id.clone(),
                work_id: Some(w.id.clone()),
                state: PartState::Assigned,
                candidates: vec![],
            })
            .collect();
        db.many()
            .unwrap()
            .commit(
                &WorkBatch {
                    works,
                    parts,
                    ..Default::default()
                },
                Limits::default(),
            )
            .unwrap();
        number
    }

    fn tabs(read: &ReadResponse) -> Vec<(&str, ProjectState, Option<WaitReason>)> {
        read.projects
            .as_ref()
            .unwrap()
            .iter()
            .map(|p| (p.id.as_str(), p.state, p.reason))
            .collect()
    }

    #[tokio::test]
    async fn only_spoken_projects_are_tabs_and_after_filters_only_speech() {
        let world = World::cycling(vec![]);
        let (port, _) = connect(&world, 6);
        port.state.lock().unwrap().after = Some(("list", |_| panic!("read must never collect")));
        let db = ledger(&world);
        let mut one = task(1);
        one.questions = deciding().questions;
        let mut three = task(3);
        three.stage = WorkStage::Done;
        let mut another = task(6);
        another.project_id = one.project_id.clone();
        record(&db, vec![task(2), one, another]);
        let latest = record(&db, vec![three]);
        world.seed_conversation_work(task(4));
        let mut old = task(5);
        old.project_id = None;
        old.project = "같은 이름".into();
        world.seed_conversation_work(old);

        let snapshot = read(&world, latest).await;
        assert!(snapshot.said.is_empty());
        assert_eq!(
            tabs(&snapshot),
            [
                ("p3", ProjectState::Idle, None),
                ("p1", ProjectState::Deciding, Some(WaitReason::Answer)),
                ("p2", ProjectState::Working, None),
            ]
        );
        let projects = snapshot.projects.as_ref().unwrap();
        assert_eq!(projects[1].name, projects[2].name);
        assert_eq!(projects[1].work_ids, ["w-1", "w-6"]);
        assert_eq!(projects[2].work_ids, ["w-2"]);
        assert_eq!(
            snapshot.others,
            Some(OtherProjects {
                count: 3,
                working: 1
            })
        );
        assert_eq!(snapshot.parts.unwrap().len(), 4);
        assert_eq!(snapshot.works.len(), 6);
        assert!(port.state.lock().unwrap().after.is_some());
        let mut reply = say("두 번째로 해 줘.");
        reply.work_id = Some("w-2".into());
        db.say(&reply).unwrap();
        let later = read(&world, latest).await;
        assert_eq!(tabs(&later)[0].0, "p2");
        assert_eq!(later.said.len(), 1);
    }
    #[tokio::test]
    async fn place_is_working_and_budget_repository_cycle_and_plan_are_distinct() {
        let world = World::new();
        connect(&world, 4);
        let mut budget = task(1);
        budget.budget.sends_left = 0;
        let mut repo = task(2);
        repo.questions = deciding().questions;
        repo.questions[0].id = format!("{}/cycle/repository/1", repo.id);
        let mut unstarted = task(3);
        unstarted.stage = WorkStage::Deciding;
        record(&ledger(&world), vec![budget, repo, unstarted, task(4)]);
        let before = read(&world, 0).await;
        assert_eq!(
            tabs(&before),
            [
                ("p1", ProjectState::Idle, Some(WaitReason::Budget)),
                ("p2", ProjectState::Deciding, Some(WaitReason::Repository)),
                ("p3", ProjectState::Idle, Some(WaitReason::NotStarted)),
                ("p4", ProjectState::Idle, Some(WaitReason::CycleOff)),
            ]
        );

        let world = World::cycling(vec![]);
        connect(&world, 1);
        world.host().set_work_limits(Limits {
            dot: 0,
            kernel: 0,
            codex: 0,
        });
        record(&ledger(&world), vec![task(1)]);
        world.host().start_observing();
        cycle::soon(|| world.host().waiting_for_place("w-1")).await;
        let pending = read(&world, 0).await;
        assert_eq!(
            tabs(&pending),
            [("p1", ProjectState::Working, Some(WaitReason::Place))]
        );
        assert!(pending.works[0].bots.is_empty());
        assert_eq!(world.dots.sends(), 0);
    }

    fn with_names(world: &World) -> (Arc<FakeProjectContext>, Arc<Policy>) {
        let (port, policy) = connect(world, 3);
        let mut w = task(3);
        w.project = "sample/예시3".into();
        w.repository.as_mut().unwrap().workspace = "/work/예시3".into();
        w.questions = deciding().questions;
        w.questions[0].text = "예시3의 위치는?".into();
        w.questions[0].options[0].label = "예시3의 위".into();
        w.decisions = deciding().decisions;
        w.decisions[0].ask = "예시3의 시각은?".into();
        w.decisions[0].answer = Some("오전 9시입니다.".into());
        let db = ledger(world);
        record(&db, vec![w]);
        let mut speech = say("어느 쪽을 쓸까요?");
        speech.workspace = Some("/work/예시3".into());
        let number = db.say(&speech).unwrap();
        let part = SpeechPart {
            id: PartId { number, order: 1 },
            version: 1,
            text: speech.text,
            occurrence: 1,
            project: None,
            state: PartState::Asking,
            work_id: None,
            candidates: vec![
                PartCandidate {
                    project: key(3),
                    name: Some("예시3".into()),
                },
                PartCandidate {
                    project: key(1),
                    name: Some("예전 이름".into()),
                },
            ],
        };
        let mut answer = say("예시3의 어느 쪽인가요?");
        answer.who = Speaker::Akra;
        answer.answers = vec![number];
        answer.project_candidates = vec![ProjectCandidate {
            project_id: "p3".into(),
            name: "예시3".into(),
        }];
        db.many()
            .unwrap()
            .commit(
                &WorkBatch {
                    parts: vec![part],
                    said: vec![answer],
                    ..Default::default()
                },
                Limits::default(),
            )
            .unwrap();
        (port, policy)
    }

    fn hidden(r: &ReadResponse) {
        let payload = serde_json::to_string(r).unwrap();
        assert!(!payload.contains("예시3"), "{payload}");
        assert_eq!(r.said[1].workspace, None);
        assert_eq!(r.delivery_proofs.len(), 1);
        assert_eq!(
            r.delivery_proofs[&2],
            delivery_proof("어느 쪽을 쓸까요?", "/work/예시3")
        );
        assert_eq!(r.said[0].text, "3번의 검색을 고쳐 줘.");
        assert_eq!(r.parts.as_ref().unwrap()[0].text, r.said[0].text);
        assert_eq!(r.parts.as_ref().unwrap()[1].state, PartState::Asking);
        assert!(r.works[0].work.repository.is_none());
    }

    fn akra_reply(number: u64, text: &str) -> Said {
        let mut answer = say(text);
        answer.who = Speaker::Akra;
        answer.answers = vec![number];
        answer
    }

    #[tokio::test]
    async fn failed_then_picked_and_reassigned_hides_the_failure_after_forget() {
        let world = World::new();
        let (port, _) = connect(&world, 3);
        let db = ledger(&world);
        let number = db.say(&say("검색을 고쳐 줘.")).unwrap();
        let store = db.many().unwrap();
        let mut part = SpeechPart {
            id: PartId { number, order: 1 },
            version: 1,
            text: "검색을 고쳐 줘.".into(),
            occurrence: 1,
            project: None,
            state: PartState::Asking,
            work_id: None,
            candidates: vec![PartCandidate {
                project: key(3),
                name: Some("예시3".into()),
            }],
        };
        let failure = akra_reply(number, "예시3 · 로그인을 확인해 주세요.");
        store
            .commit(
                &WorkBatch {
                    parts: vec![part.clone()],
                    said: vec![failure.clone()],
                    ..Default::default()
                },
                Limits::default(),
            )
            .unwrap();
        for i in [3, 1] {
            part.version += 1;
            let mut w = task(i);
            w.id = part.id.work_id(part.version);
            if i == 3 {
                w.stage = WorkStage::Stopped;
            }
            part.work_id = Some(w.id.clone());
            part.state = PartState::Assigned;
            part.project = w.project_id.clone();
            part.candidates.clear();
            let mut choice = say(if i == 3 { "예시3" } else { "같은 이름" });
            choice.project_id = Some(key(i).id);
            choice.question_number = Some(number);
            choice.work_id = part.work_id.clone();
            let mut assigned = akra_reply(number, &format!("{}에 맡겼습니다.", choice.text));
            assigned.work_id = part.work_id.clone();
            store
                .commit(
                    &WorkBatch {
                        parts: vec![part.clone()],
                        works: vec![w],
                        said: vec![choice, assigned],
                        ..Default::default()
                    },
                    Limits::default(),
                )
                .unwrap();
        }
        assert_eq!(read(&world, number).await.said[0].text, failure.text);
        let mut gone = port.state.lock().unwrap().listed.projects.remove(2);
        let verify = |r: ReadResponse| {
            assert!(!r.said[0].text.contains("예시3"));
            assert_eq!(r.said[1].text, "예시3");
            assert!(!r.said[2].text.contains("예시3"));
            assert_eq!(r.said[4].text, "같은 이름에 맡겼습니다.");
        };
        verify(read(&world, number).await);
        gone.project.generation += 1;
        port.state.lock().unwrap().listed.projects.push(gone);
        verify(read(&world, number).await);
    }

    #[tokio::test]
    async fn forgetting_a_job_does_not_hide_a_later_record_answer_for_another_part() {
        let world = World::new();
        let (port, _) = connect(&world, 4);
        let db = ledger(&world);
        let text = "검색을 고쳐 줘. 얼마였어?";
        let number = db.say(&say(text)).unwrap();
        let first = SpeechPart {
            id: PartId { number, order: 1 },
            version: 1,
            text: "검색을 고쳐 줘.".into(),
            occurrence: 1,
            project: Some(key(3)),
            state: PartState::Assigned,
            work_id: Some(task(3).id),
            candidates: vec![],
        };
        let mut second = SpeechPart {
            id: PartId { number, order: 2 },
            version: 1,
            text: "얼마였어?".into(),
            occurrence: 1,
            project: None,
            state: PartState::Asking,
            work_id: None,
            candidates: vec![PartCandidate {
                project: key(4),
                name: Some("예시4".into()),
            }],
        };
        let store = db.many().unwrap();
        let initial = store
            .commit(
                &WorkBatch {
                    works: vec![task(3)],
                    parts: vec![first, second.clone()],
                    said: vec![akra_reply(
                        number,
                        "예시3에 맡겼습니다. 어느 프로젝트의 기록을 볼까요?",
                    )],
                    ..Default::default()
                },
                Limits::default(),
            )
            .unwrap()
            .numbers[0];
        second.version += 1;
        second.project = Some(key(4));
        second.state = PartState::Answered;
        second.candidates.clear();
        let record = akra_reply(number, "예시4의 기록에서 확인하지 못했습니다.");
        store
            .commit(
                &WorkBatch {
                    parts: vec![second],
                    said: vec![record.clone()],
                    ..Default::default()
                },
                Limits::default(),
            )
            .unwrap();
        port.state.lock().unwrap().listed.projects.remove(2);
        let r = read(&world, 0).await;
        assert_eq!(r.said[0].text, text);
        assert!(!r.said[1].text.contains("예시3"));
        assert_eq!(r.said[2].text, record.text);
        assert_eq!(read(&world, initial).await.said[0].text, record.text);
        port.state.lock().unwrap().listed.projects.remove(2);
        assert!(!read(&world, initial).await.said[0].text.contains("예시4"));
    }

    #[tokio::test]
    async fn mixed_acknowledgements_follow_their_original_speech_after_forget() {
        let world = World::new();
        let (port, _) = connect(&world, 4);
        let db = ledger(&world);
        let mut first = task(3);
        first.goal = "예시3의 검색을 고쳐 줘.".into();
        let number = record(&db, vec![first, task(1)]);
        let separate = record(&db, vec![task(4)]);
        let acknowledgement = "예시3과 같은 이름에 맡겼습니다.";
        let unrelated = "예시4에 맡겼습니다.";
        db.many()
            .unwrap()
            .commit(
                &WorkBatch {
                    said: vec![
                        akra_reply(number, acknowledgement),
                        akra_reply(separate, unrelated),
                    ],
                    ..Default::default()
                },
                Limits::default(),
            )
            .unwrap();
        assert_eq!(read(&world, separate).await.said[0].text, acknowledgement);
        let mut old = port.state.lock().unwrap().listed.projects.remove(2);
        for after in [0, separate] {
            let r = read(&world, after).await;
            if after == 0 {
                assert!(r.said[0].text.contains("예시3"));
                assert_eq!(r.parts.unwrap()[0].text, "예시3의 검색을 고쳐 줘.");
            }
            let lines = &r.said[r.said.len() - 2..];
            assert!(!lines[0].text.contains("예시3"));
            assert_eq!(lines[1].text, unrelated);
        }
        old.project.generation += 1;
        port.state.lock().unwrap().listed.projects.push(old);
        assert!(!read(&world, separate).await.said[0].text.contains("예시3"));
        assert_eq!(db.said(separate).unwrap()[0].text, acknowledgement);
    }

    #[tokio::test]
    async fn the_old_acknowledgement_cannot_borrow_a_corrected_assignments_visibility() {
        let world = World::new();
        let (port, _) = connect(&world, 3);
        let db = ledger(&world);
        let mut original = task(3);
        original.id = PartId {
            number: 1,
            order: 1,
        }
        .work_id(1);
        original.stage = WorkStage::Stopped;
        let number = record(&db, vec![original]);
        let mut part = db.many().unwrap().snapshot(0).unwrap().parts.remove(0);
        let mut answer = say("예시3에 맡겼습니다.");
        answer.who = Speaker::Akra;
        answer.answers = vec![number];
        let mut new = task(2);
        part.version += 1;
        new.id = part.id.work_id(part.version);
        part.project = new.project_id.clone();
        part.work_id = Some(new.id.clone());
        let mut correction = say("다른 곳에 다시 맡겼습니다.");
        correction.who = Speaker::Akra;
        correction.work_id = part.work_id.clone();
        correction.answers = vec![number];
        db.many()
            .unwrap()
            .commit(
                &WorkBatch {
                    parts: vec![part],
                    works: vec![new],
                    said: vec![answer, correction.clone()],
                    ..Default::default()
                },
                Limits::default(),
            )
            .unwrap();
        port.state.lock().unwrap().listed.projects.remove(2);
        let r = read(&world, number).await;
        assert!(!r.said[0].text.contains("예시3"));
        assert_eq!(r.said[1].text, correction.text);
    }

    #[tokio::test]
    async fn lock_forget_and_generation_reuse_do_not_publish_old_names() {
        let world = World::new();
        let (port, policy) = with_names(&world);
        let before = read(&world, 0).await;
        assert!(before.delivery_proofs.is_empty());
        assert_eq!(before.said[1].workspace.as_deref(), Some("/work/예시3"));
        assert_eq!(before.projects.unwrap().len(), 1);
        assert_eq!(
            before.parts.unwrap()[1].candidates[1].name.as_deref(),
            Some("같은 이름")
        );
        port.state.lock().unwrap().listed.projects[2].project.locked = true;
        policy.number.store(1, Ordering::SeqCst);
        let locked = read(&world, 0).await;
        hidden(&locked);
        assert_eq!(
            locked.works[0].work.decisions[0].answer.as_deref(),
            Some("오전 9시입니다.")
        );
        assert_eq!(locked.works[0].work.goal, "3번의 검색을 고쳐 줘.");
        assert_eq!(
            locked.works[0].work.questions[0].text,
            "(잠긴 프로젝트)의 위치는?"
        );
        assert!(read(&world, 2).await.delivery_proofs.is_empty());
        assert_eq!(
            read(&world, 1).await.delivery_proofs,
            locked.delivery_proofs
        );
        assert_eq!(locked.lock_changes, Some(1));
        assert_eq!(locked.projects.unwrap()[0].name, None);
        assert!(locked.parts.unwrap()[1].candidates[0].name.is_none());
        let mut forgotten = port.state.lock().unwrap().listed.projects.remove(2);
        policy.number.store(2, Ordering::SeqCst);
        let gone = read(&world, 0).await;
        hidden(&gone);
        assert!(gone.projects.unwrap().is_empty());
        assert_eq!(gone.others.unwrap().count, 2);
        assert_eq!(gone.parts.unwrap()[1].candidates.len(), 1);
        forgotten.project.generation += 1;
        forgotten.project.locked = false;
        forgotten.project.name = "새 이름".into();
        port.state.lock().unwrap().listed.projects.push(forgotten);
        let later = read(&world, 0).await;
        hidden(&later);
        assert!(later.projects.unwrap().is_empty());
        assert_eq!(later.others.unwrap().count, 3);
        ledger(&world).say(&say("예시3에 대해 내가 한 말")).unwrap();
        let last = read(&world, 0).await;
        assert_eq!(last.said.last().unwrap().text, "예시3에 대해 내가 한 말");
    }

    #[tokio::test]
    async fn an_unreadable_slow_or_changed_policy_cannot_publish_a_name() {
        let world = World::new();
        let (port, policy) = with_names(&world);
        policy.lock_during_read.store(true, Ordering::SeqCst);
        let changed = read(&world, 0).await;
        hidden(&changed);
        assert_eq!(changed.lock_changes, Some(1));
        for op in ["known", "status"] {
            port.state.lock().unwrap().fails = Some(op);
            let failed = read(&world, 0).await;
            hidden(&failed);
            assert_eq!(tabs(&failed)[0].2, Some(WaitReason::Unreadable));
        }
        {
            let mut state = port.state.lock().unwrap();
            state.fails = None;
            state.after = Some(("known", |_| std::thread::sleep(Duration::from_millis(500))));
        }
        let started = Instant::now();
        let late = read(&world, 0).await;
        assert!(started.elapsed() < Duration::from_millis(100));
        hidden(&late);
        assert_eq!(late.works.len(), 1);
        assert_eq!(late.said.len(), 3);
    }

    // p3에는 일도 후보도 없다. p1의 표시 글만으로는 가릴 이름을 찾을 수 없다.
    fn other_name() -> Work {
        use crate::domain::akra_work::sheet::{SheetBody, SheetPart};
        let mut w = task(1);
        w.questions = deciding().questions;
        w.questions[0].text = "예시3의 시간은?".into();
        w.questions[0].options[0].label = "예시3과 같이".into();
        w.decisions = deciding().decisions;
        w.decisions[0].answer = Some("예시3과 같은 오전".into());
        w.chunks[0].note = Some("예시3 표시".into());
        w.check = Some("예시3 확인".into());
        w.sheet = vec![SheetPart {
            id: "summary".into(),
            title: Some("예시3 표제".into()),
            folded: false,
            body: SheetBody::Text {
                text: "예시3에 맞춤".into(),
            },
        }];
        w
    }

    fn only_original_and_status(r: &ReadResponse) {
        assert!(!serde_json::to_string(r).unwrap().contains("예시3"));
        assert_eq!(r.said[0].text, "1번의 검색을 고쳐 줘.");
        assert_eq!(r.parts.as_ref().unwrap()[0].text, r.said[0].text);
        let w = &r.works[0].work;
        assert_eq!(w.id, "w-1");
        assert_eq!(w.questions[0].id, deciding().questions[0].id);
        assert!(w.questions[0].options.is_empty());
        assert!(w.sheet.is_empty() && w.decisions.is_empty());
        assert_eq!(tabs(r)[0].1, ProjectState::Deciding);
    }

    #[tokio::test]
    async fn failed_catalog_cannot_expose_a_name_only_in_another_works_display() {
        let world = World::new();
        let (port, policy) = connect(&world, 3);
        record(&ledger(&world), vec![other_name()]);
        let before = read(&world, 0).await;
        assert!(serde_json::to_string(&before).unwrap().contains("예시3"));
        for op in ["known", "status"] {
            port.state.lock().unwrap().fails = Some(op);
            only_original_and_status(&read(&world, 0).await);
        }
        port.state.lock().unwrap().fails = None;
        policy.lock_during_read.store(true, Ordering::SeqCst);
        only_original_and_status(&read(&world, 0).await);
        port.state.lock().unwrap().listed.projects[2].project.locked = true;
        let locked = read(&world, 0).await;
        assert!(!serde_json::to_string(&locked).unwrap().contains("예시3"));
        assert_eq!(
            locked.works[0].work.questions[0].options.len(),
            before.works[0].work.questions[0].options.len()
        );
        port.state.lock().unwrap().listed.projects[2].project.locked = false;
        assert_eq!(read(&world, 0).await.works, before.works);
    }

    #[tokio::test]
    async fn forgotten_or_reused_piece_sources_cannot_release_old_answers_or_display_text() {
        use crate::domain::project_context::{
            PieceKind, PieceRef, PieceStatus, ReadPiece, SourceKind,
        };
        let world = World::new();
        let (port, _) = connect(&world, 3);
        let db = ledger(&world);
        let mut w = other_name();
        w.decisions[0].borrowed = Some(PieceRef {
            project_id: key(3).id,
            piece_id: "old".into(),
        });
        record(&db, vec![w]);
        let mut s = say("예시3에서 본 답");
        s.who = Speaker::Akra;
        s.read_pieces = vec![ReadPiece {
            kind: PieceKind::Fact,
            status: PieceStatus::Unchecked,
            piece_id: "old".into(),
            project_id: key(3).id,
            ask: None,
            text: "예시3에서 읽음".into(),
            source_kind: SourceKind::Said,
            source_ref: "3".into(),
            source_version: None,
            seen_at: START,
            said_at: None,
        }];
        db.say(&s).unwrap();
        let mut reply = say("예시3과 관련된 일");
        reply.who = Speaker::Akra;
        reply.work_id = Some("w-1".into());
        db.say(&reply).unwrap();
        let before = read(&world, 0).await;
        assert_eq!(before.said[1].read_pieces, s.read_pieces);
        let mut gone = port.state.lock().unwrap().listed.projects.remove(2);
        only_original_and_status(&read(&world, 0).await);
        gone.project.generation += 1;
        gone.project.name = "다시 연 이름".into();
        port.state.lock().unwrap().listed.projects.push(gone);
        let reused = read(&world, 0).await;
        only_original_and_status(&reused);
        assert!(reused.said[1].read_pieces.is_empty());
        assert_eq!(reused.said[1].text, reused.said[2].text);
    }

    #[tokio::test]
    async fn a_deferred_call_is_not_running_and_masking_a_title_keeps_the_original_speech() {
        use crate::domain::akra_work::attempt::Role;
        let world = World::new();
        let (port, _) = connect(&world, 3);
        let db = ledger(&world);
        let mut w = task(3);
        w.goal = "예시3의 검색을 고쳐 줘.".into();
        w.stage = WorkStage::Deciding;
        record(&db, vec![w]);
        let mut w = db.work("w-3").unwrap().unwrap();
        let deferred = Attempt {
            id: "plan-3".into(),
            work_id: w.id.clone(),
            chunk_id: None,
            engine: Engine::Codex,
            role: Role::Plan,
            state: AttemptState::Deferred,
            throw: None,
            ..cycle::attempt()
        };
        db.save(
            &mut w,
            WorkChange {
                attempts: &[deferred],
                ..Default::default()
            },
        )
        .unwrap();
        port.state.lock().unwrap().listed.projects[2].project.locked = true;
        let masked = read(&world, 0).await;
        assert_eq!(masked.said[0].text, w.goal);
        assert_eq!(
            masked.works[0].work.goal,
            "(잠긴 프로젝트)의 검색을 고쳐 줘."
        );
        assert!(masked.works[0].bots.is_empty());
        assert_eq!(tabs(&masked), [("p3", ProjectState::Working, None)]);
        port.state.lock().unwrap().listed.projects[2].project.locked = false;
        assert_eq!(read(&world, 0).await.works[0].work.goal, w.goal);
    }

    #[tokio::test]
    async fn off_keeps_the_existing_nonempty_response() {
        let world = World::new();
        let db = ledger(&world);
        record(&db, vec![task(1)]);
        let mut message = say("지금 하는 말");
        message.workspace = Some("/work/예시3".into());
        db.say(&message).unwrap();
        let old = read(&world, 0).await;
        let (port, _) = connect(&world, 3);
        port.state.lock().unwrap().status.enabled = false;
        let off = read(&world, 0).await;
        assert_eq!(off, old);
        let json = serde_json::to_value(off).unwrap();
        for key in [
            "projects",
            "parts",
            "lockChanges",
            "others",
            "deliveryProofs",
        ] {
            assert!(json.get(key).is_none());
        }
    }

    #[tokio::test]
    async fn empty_v3_is_distinct_from_off_and_old_responses() {
        let world = World::new();
        let old = read(&world, 0).await;
        let (port, _) = connect(&world, 3);
        let on = read(&world, 0).await;
        assert_eq!(on.projects, Some(vec![]));
        assert_eq!(on.parts, Some(vec![]));
        assert_eq!(
            on.others,
            Some(OtherProjects {
                count: 3,
                working: 0
            })
        );
        port.state.lock().unwrap().status.enabled = false;
        let off = read(&world, 0).await;
        assert_eq!(off, old);
        let json = serde_json::to_value(off).unwrap();
        for k in ["projects", "others", "parts", "lockChanges"] {
            assert!(json.get(k).is_none());
        }
    }

    /// SQLite를 열어 예약과 메시지를 읽고 실제 요청의 JSON 바이트까지 만든다.
    #[tokio::test]
    async fn read_300_projects_twenty_works_and_old_throws_on_sqlite() {
        use crate::domain::akra_work::attempt::{MessageKind, Role, Throw, ThrowMessage};
        let world = World::new();
        use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
        use crate::adapter::outbound::db::sqlite_talk_index::SqliteTalkIndex;
        use crate::application::port::outbound::project_context_store_port::ProjectContextStorePort;
        use crate::application::service::project_context::pieces::{
            ContextInputs, ProjectContextService,
        };
        use crate::domain::project_context::ReadProgress;
        let store = Arc::new(SqliteProjectContextStore::new(&world.home.0));
        let projects: Vec<_> = (1..=300)
            .map(|i| Project {
                id: key(i).id,
                name: format!("예시{i}"),
                aliases: vec![],
                places: vec![],
                generation: key(i).generation,
                locked: false,
            })
            .collect();
        store.add_projects(&projects).unwrap();
        let status = store.configure(true, &[], false).unwrap();
        let index = Arc::new(SqliteTalkIndex::open(&world.home.0).unwrap());
        let inputs = ContextInputs {
            now_ms: Box::new(|| START),
            source: Box::new(|_, _, _| Ok(None)),
            source_ids: Box::new(|_| Ok(vec![])),
            reading: Box::new(|_| Ok(ReadProgress::default())),
            meaning: Box::new(|_| panic!("read must not call a model")),
            list_projects: Box::new(|_| panic!("read must not collect")),
        };
        let context = ProjectContextService::new(store, index, status, inputs);
        let host = world.host();
        assert!(host.connect_project_context(Arc::new(context)).is_ok());
        host.connect_many_projects(true, Some(Arc::<Policy>::default()))
            .unwrap();
        let db = ledger(&world);
        record(&db, (1..=20).map(task).collect());
        let mut history = WorkBatch {
            works: db.works().unwrap(),
            ..Default::default()
        };
        for w in &history.works {
            for i in 0..50 {
                let id = format!("{}/past/{i}", w.id);
                let messages = (0..3)
                    .map(|part| ThrowMessage {
                        request_id: format!("{id}/{part}"),
                        kind: if part == 0 {
                            MessageKind::First
                        } else {
                            MessageKind::Nudge
                        },
                        text: "검색 화면의 확인 결과를 알려 주세요.".into(),
                        sent: None,
                        not_sent: false,
                    })
                    .collect();
                history.attempts.push(Attempt {
                    id,
                    work_id: w.id.clone(),
                    chunk_id: Some(w.chunks[0].id.clone()),
                    state: AttemptState::Dropped,
                    engine: Engine::Dot,
                    role: Role::Build,
                    throw: Some(Throw {
                        dot_id: "dot-1".into(),
                        room_id: "room-1".into(),
                        account: ACCOUNT.into(),
                        messages,
                    }),
                    ..cycle::attempt()
                });
            }
        }
        db.many()
            .unwrap()
            .commit(&history, Limits::default())
            .unwrap();
        let mut times = vec![];
        for _ in 0..10 {
            let start = Instant::now();
            let response = world
                .host()
                .request(WORK_READ_METHOD.into(), json!({"after":0}))
                .await
                .unwrap();
            let bytes = serde_json::to_vec(&response).unwrap();
            times.push(start.elapsed().as_micros());
            assert_eq!(response["projects"].as_array().unwrap().len(), 20);
            assert_eq!(response["others"]["count"], 280);
            assert_eq!(response["works"][19]["dotRoom"]["roomId"], "room-1");
            assert!(!bytes.is_empty());
        }
        times.sort_unstable();
        println!(
            "300 projects / 20 works / 1000 attempts / 3000 messages / RPC through JSON bytes (us) {times:?}"
        );
        assert!(times[9] < 100_000, "{times:?}");
    }
}
