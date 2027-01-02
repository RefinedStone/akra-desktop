use super::*;
use crate::application::port::inbound::project_context_port::PutPieceRequest;
use crate::application::port::outbound::akra_work_store_port::{
    CommitResult, PendingPiece, WorkBatch,
};
use crate::domain::akra_work::attempt::Role;
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::share::{Limits, Place};
use crate::domain::akra_work::speech::{PartId, PartState, ProjectKey, SpeechPart, finished};
use crate::domain::project_context::{Piece, PieceAuthor, PieceKind, SourceKind};

fn say(store: &SqliteAkraWorkStore, text: &str) -> u64 {
    store
        .say(&Said {
            who: Speaker::Me,
            work_id: None,
            answers: vec![],
            ..said(text)
        })
        .unwrap()
}

fn batch(number: u64) -> WorkBatch {
    let a = PartId { number, order: 1 };
    let key = ProjectKey {
        id: format!("p-{number}"),
        generation: 7,
    };
    let work = Work {
        id: a.work_id(1),
        project_id: Some(key.clone()),
        ..new_work("feature")
    };
    let first = SpeechPart {
        id: a,
        version: 1,
        text: "하나".into(),
        occurrence: 1,
        project: Some(key.clone()),
        work_id: Some(work.id.clone()),
        state: PartState::Assigned,
        candidates: vec![],
    };
    let second = SpeechPart {
        id: PartId { number, order: 2 },
        version: 1,
        text: "둘".into(),
        occurrence: 1,
        project: None,
        work_id: None,
        state: PartState::Asking,
        candidates: vec![],
    };
    let attempt = Attempt {
        id: a.plan_id(1),
        work_id: work.id.clone(),
        state: AttemptState::Sending,
        role: Role::Plan,
        engine: Engine::Codex,
        throw: None,
        chunk_id: None,
        ..new_throw()
    };
    let answer = Said {
        who: Speaker::Akra,
        answers: vec![number],
        work_id: Some(work.id.clone()),
        ..said("하나는 맡겼습니다. 둘은 어디에 둘까요?")
    };
    let id = format!("piece-{number}");
    let request = PutPieceRequest {
        piece: Piece {
            id: id.clone(),
            project_id: key.id.clone(),
            kind: PieceKind::Fact,
            ask: None,
            text: "하나".into(),
            source_kind: SourceKind::Said,
            source_ref: number.to_string(),
            source_version: None,
            seen_at: 1,
            said_at: None,
            author: PieceAuthor::Person {},
            covered_by: None,
            pinned: false,
        },
        covers: None,
        current_project: Some(key.id),
        expected_generation: key.generation,
    };
    WorkBatch {
        works: vec![work],
        attempts: vec![attempt],
        receipts: vec![],
        parts: vec![first, second],
        said: vec![answer],
        pieces: vec![PendingPiece { id, request }],
        source_projects: Default::default(),
    }
}

#[test]
fn a_lost_reply_is_replayed_even_after_another_commit_and_a_restart() {
    let home = Home::new();
    let store = home.open();
    let a = batch(say(&store, "하나. 둘."));
    let b = batch(say(&store, "하나. 둘."));
    let result = store.commit(&a, Limits::default()).unwrap();
    assert_eq!(
        result,
        CommitResult {
            versions: vec![1],
            numbers: vec![3]
        }
    );
    assert_eq!(a.works[0].version, 0);
    store.commit(&b, Limits::default()).unwrap();
    let mut part = a.parts[1].clone();
    part.version += 1;
    part.state = PartState::Answered;
    let only = WorkBatch {
        parts: vec![part.clone()],
        ..Default::default()
    };
    let written = store.commit(&only, Limits::default()).unwrap();
    drop(store);
    let db = home.open();
    assert_eq!(db.commit(&a, Limits::default()).unwrap(), result);
    assert_eq!(db.commit(&only, Limits::default()).unwrap(), written);
    let now = db.snapshot(3).unwrap();
    assert_eq!(now.said.len(), 1);
    assert_eq!(now.works.len(), 2);
    assert_eq!(now.attempts.len(), 2);
    assert_eq!(now.parts.len(), 4);
    assert!(finished(1, &now.parts));
    assert!(!finished(2, &now.parts));
    assert_eq!(now.parts[1], part);
    let mut partial = a.clone();
    partial.parts.truncate(1);
    assert!(matches!(
        db.commit(&partial, Limits::default()),
        Err(AkraWorkStoreError::Stale)
    ));
    let mut changed = only;
    changed.parts[0].state = PartState::Stopped;
    assert!(matches!(
        db.commit(&changed, Limits::default()),
        Err(AkraWorkStoreError::Stale)
    ));
    let pending = db.pending_pieces().unwrap();
    assert_eq!(pending, [a.pieces[0].clone(), b.pieces[0].clone()]);
    db.finish_piece(&pending[0].id).unwrap();
    drop(db);
    let db = home.open();
    db.finish_piece(&pending[0].id).unwrap();
    assert_eq!(db.commit(&a, Limits::default()).unwrap(), result);
    assert_eq!(db.pending_pieces().unwrap(), b.pieces);
}

#[test]
fn any_refusal_rolls_back_the_first_write_versions_and_outbox() {
    let home = Home::new();
    let db = home.open();
    let a = batch(say(&db, "하나. 둘."));
    let mut b = batch(say(&db, "하나. 둘."));
    let before = db.snapshot(0).unwrap();
    b.works[0].version = 1;
    let mut both = a.clone();
    both.works.extend(b.works);
    assert!(matches!(
        db.commit(&both, Limits::default()),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(both.works[0].version, 0);
    let mut secret = a.clone();
    secret.pieces[0].request.piece.text = "password: hunter2hunter2".into();
    assert!(matches!(
        db.commit(&secret, Limits::default()),
        Err(AkraWorkStoreError::SecretInText)
    ));
    assert_eq!(db.read(schema_version).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.snapshot(0).unwrap(), before);
    assert!(db.pending_pieces().unwrap().is_empty());
    // 처음 적은 행 뒤에서 예외로 거래를 빠져나간다. 재시작 뒤에도 쓰기 판은 그대로이다.
    let lost = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), _> = db.write(|tx| {
            write_work(tx, &a.works[0])?;
            panic!("interrupt before commit");
        });
    }));
    assert!(lost.is_err());
    drop(db);
    let db = home.open();
    assert_eq!(db.snapshot(0).unwrap(), before);
    assert_eq!(db.commit(&a, Limits::default()).unwrap().numbers, [3]);
}

#[test]
fn independent_writers_cannot_both_claim_the_last_place() {
    let home = Home::new();
    let db = home.open();
    let a = batch(say(&db, "하나. 둘."));
    let b = batch(say(&db, "하나. 둘."));
    let limits = Limits {
        codex: 1,
        ..Limits::default()
    };
    let ready = Barrier::new(2);
    let results = std::thread::scope(|s| {
        let compete = |other: SqliteAkraWorkStore, request: WorkBatch| {
            ready.wait();
            other.commit(&request, limits)
        };
        let reader = home.open();
        let first = s.spawn(move || compete(reader, a));
        let second = compete(home.open(), b);
        [first.join().unwrap(), second]
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .any(|r| matches!(r, Err(AkraWorkStoreError::Full(Place::Codex))))
    );
    let snapshot = db.snapshot(0).unwrap();
    assert_eq!(snapshot.works.len(), 1);
    assert_eq!(snapshot.attempts.len(), 1);
    assert_eq!(snapshot.said.len(), 3);
    assert_eq!(db.pending_pieces().unwrap().len(), 1);
}

#[test]
fn reopening_the_ledger_or_regrouping_speech_never_renews_the_four_calls() {
    let home = Home::new();
    let db = home.open();
    let a = say(&db, "하나");
    let b = say(&db, "둘");
    assert!(!db.reserve_listen(&[]).unwrap());
    for _ in 0..4 {
        assert!(home.open().reserve_listen(&[a, a]).unwrap());
    }
    assert!(!db.reserve_listen(&[b, a]).unwrap());
    for _ in 0..4 {
        assert!(db.reserve_listen(&[b]).unwrap());
    }
    assert!(!home.open().reserve_listen(&[b]).unwrap());
}

#[test]
fn a_v1_ledger_reads_one_part_without_rewriting_old_ids_or_the_schema() {
    let home = Home::new();
    let db = home.open();
    let number = say(&db, "옛 말");
    let mut work = new_work("feature");
    let reply = Said {
        who: Speaker::Akra,
        answers: vec![number],
        work_id: Some(work.id.clone()),
        ..said("기획 중")
    };
    let sent = new_throw();
    let done = receipt(&sent, "받음");
    db.save(
        &mut work,
        WorkChange {
            attempts: std::slice::from_ref(&sent),
            receipt: Some(&done),
            said: Some(&reply),
        },
    )
    .unwrap();
    let now = home.open().snapshot(0).unwrap();
    assert_eq!(now.parts.len(), 1);
    assert_eq!(now.parts[0].state, PartState::Assigned);
    assert_eq!(now.parts[0].work_id.as_ref(), Some(&work.id));
    assert_eq!(now.attempts, [sent]);
    assert_eq!(now.works, [work]);
    assert_eq!(db.read(schema_version).unwrap(), SCHEMA_VERSION);
    db.reserve_listen(&[number]).unwrap();
    assert_eq!(home.open().snapshot(0).unwrap(), now);
    assert_eq!(db.read(schema_version).unwrap(), many::VERSION);
}

#[test]
fn two_works_and_their_attempts_cross_the_boundary_together() {
    let home = Home::new();
    let db = home.open();
    let mut both = batch(say(&db, "하나. 둘."));
    let other = batch(say(&db, "하나. 둘."));
    both.works.extend(other.works);
    both.attempts.extend(other.attempts);
    both.parts.extend(other.parts);
    both.said.extend(other.said);
    both.pieces.extend(other.pieces);
    let receipt = receipt(&both.attempts[0], "보냄");
    both.receipts.push(receipt.clone());
    assert!(matches!(
        db.commit(
            &both,
            Limits {
                codex: 1,
                ..Limits::default()
            }
        ),
        Err(AkraWorkStoreError::Full(Place::Codex))
    ));
    assert!(db.works().unwrap().is_empty());
    assert!(db.pending_pieces().unwrap().is_empty());
    assert_eq!(
        db.commit(&both, Limits::default()).unwrap().versions,
        [1, 1]
    );
    assert_eq!(db.receipts(&both.works[0].id).unwrap(), [receipt]);
    let read = home.open().snapshot(0).unwrap();
    assert_eq!(read.attempts, both.attempts);
    assert_eq!(read.parts, both.parts);
    assert_eq!(db.pending_pieces().unwrap(), both.pieces);
    let mut work = read.works[0].clone();
    work.repository.as_mut().unwrap().id = "another".into();
    assert!(matches!(
        db.save(&mut work, WorkChange::default()),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(work.version, 1);
    let mut moved = both.attempts[0].clone();
    moved.state = AttemptState::Thrown;
    let update = WorkBatch {
        works: vec![read.works[0].clone()],
        attempts: vec![moved],
        ..Default::default()
    };
    db.commit(
        &update,
        Limits {
            codex: 0,
            ..Limits::default()
        },
    )
    .unwrap();
}

#[test]
fn reopening_after_the_writer_process_exits_mid_transaction() {
    const TRIAL: &str = "AKRA_TEST_WORK_CRASH_DIRECTORY";
    if let Some(root) = std::env::var_os(TRIAL) {
        let db = SqliteAkraWorkStore::open(Path::new(&root)).unwrap();
        let _: Result<(), _> = db.write(|tx| {
            many::prepare(tx)?;
            write_work(tx, &batch(1).works[0])?;
            // Transaction, Connection 모두 drop 하지 않는다.
            std::process::exit(77)
        });
        panic!("the child failed before the first insert");
    }
    let home = Home::new();
    let db = home.open();
    let a = batch(say(&db, "하나. 둘."));
    let before = db.snapshot(0).unwrap();
    drop(db);
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env(TRIAL, &home.0)
        .arg("many_projects::reopening_after_the_writer_process_exits_mid_transaction")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(77), "{output:?}");
    let db = home.open();
    assert_eq!(db.read(schema_version).unwrap(), SCHEMA_VERSION);
    assert_eq!(db.snapshot(0).unwrap(), before);
    assert_eq!(db.commit(&a, Limits::default()).unwrap().numbers, [2]);
}

#[test]
fn the_button_that_assigned_a_part_is_not_another_unheard_task() {
    let home = Home::new();
    let db = home.open();
    let mut picked = batch(say(&db, "하나. 둘."));
    let mut choice = said("이 프로젝트");
    choice.who = Speaker::Me;
    choice.project_id = Some(picked.works[0].project_id.as_ref().unwrap().id.clone());
    choice.question_number = Some(1);
    choice.work_id = Some(picked.works[0].id.clone());
    picked.said.insert(0, choice);
    db.commit(&picked, Limits::default()).unwrap();
    let part = home.open().snapshot(0).unwrap().parts.pop().unwrap();
    assert_eq!(part.id.number, 2);
    assert_eq!(part.state, PartState::Answered);
    assert_eq!(part.project, picked.works[0].project_id);
    assert_eq!(part.work_id.as_ref(), Some(&picked.works[0].id));
}

#[test]
fn the_first_source_and_its_generation_are_atomic_and_do_not_rewrite_older_speech() {
    use crate::domain::project_context::ReadPiece;
    let home = Home::new();
    let db = home.open();
    let number = say(&db, "하나. 둘.");
    assert!(db.reserve_listen(&[number]).unwrap());
    let original = db.snapshot(0).unwrap();
    assert_eq!(db.read(schema_version).unwrap(), many::VERSION);

    let mut change = batch(number);
    let piece = ReadPiece::from(&change.pieces[0].request.piece);
    change.said[0].read_pieces.push(piece);
    change.source_projects.insert(ProjectKey {
        id: "other".into(),
        generation: 4,
    });
    assert!(matches!(
        db.commit(&change, Limits::default()),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(db.read(schema_version).unwrap(), many::VERSION);
    assert_eq!(db.snapshot(0).unwrap(), original);

    let key = change.parts[0].project.clone().unwrap();
    change.source_projects.insert(key.clone());
    let result = db.commit(&change, Limits::default()).unwrap();
    assert_eq!(db.read(schema_version).unwrap(), many::WITH_SOURCES);
    assert_eq!(result.numbers, [number + 1]);
    drop(db);
    let db = home.open();
    let view = db.snapshot(0).unwrap();
    assert_eq!(view.said[0], original.said[0]);
    assert_eq!(view.parts, change.parts);
    assert_eq!(view.source_projects.len(), 1);
    assert_eq!(view.source_projects[&(number + 1)], change.source_projects);
    assert!(db.snapshot(number + 1).unwrap().source_projects.is_empty());
    assert_eq!(db.commit(&change, Limits::default()).unwrap(), result);
    db.finish_piece(&change.pieces[0].id).unwrap();
    assert!(db.pending_pieces().unwrap().is_empty());
    change.source_projects.remove(&key);
    change.source_projects.insert(ProjectKey {
        generation: key.generation + 1,
        ..key
    });
    assert!(matches!(
        db.commit(&change, Limits::default()),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(db.snapshot(0).unwrap(), view);
}
