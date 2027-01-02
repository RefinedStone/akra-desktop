use std::path::PathBuf;
use std::sync::Barrier;

use super::*;

mod conversation;
mod many_projects;
use crate::domain::akra_work::attempt::{
    AttemptState, Candidate, Finding, LinkedBy, LinkedPull, ReceiptResult, SentMessage,
};
use crate::domain::akra_work::sheet::SheetBody;

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let name = format!("akra-work-store-{:032x}", rand::random::<u128>());
        Self(crate::test_utils::platform_safe_temp_dir().join(name))
    }

    fn open(&self) -> SqliteAkraWorkStore {
        SqliteAkraWorkStore::open(&self.0).unwrap()
    }

    fn file(&self) -> PathBuf {
        self.0.join("akra-work.db")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn contract() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap()
}

fn sample<T: DeserializeOwned>(pointer: &str) -> T {
    serde_json::from_value(contract().pointer(pointer).unwrap().clone()).unwrap()
}

/// 본보기의 일이다. 새 일이므로 판은 0 이다.
fn new_work(result: &str) -> Work {
    let work: Work = sample(&format!("/methods/read/results/{result}/works/0/work"));
    Work { version: 0, ..work }
}

/// `w-1` 의 시도이다. 첫 말을 적었고, 보냈다는 답은 없다.
fn new_throw() -> Attempt {
    let attempt: Attempt = sample("/methods/throw/result/attempt");
    Attempt {
        work_id: "w-1".into(),
        ..attempt
    }
}

/// `w-3` 의 Codex 시도이다. `throw` 가 없고 근거가 `delivery` 이다.
fn delivered() -> Attempt {
    let attempt: Attempt = sample("/ledger/attempts/4");
    assert!(attempt.throw.is_none());
    assert_eq!(
        attempt.linked.as_ref().unwrap().linked_by,
        LinkedBy::Delivery
    );
    attempt
}

fn receipt(attempt: &Attempt, line: &str) -> Receipt {
    Receipt {
        attempt_id: attempt.id.clone(),
        result: ReceiptResult::Done,
        line: line.into(),
        refs: vec!["f-1".into()],
        touches: vec!["c-1".into()],
        target: None,
        revision: attempt.revision,
    }
}

fn said(text: &str) -> Said {
    Said {
        number: 0,
        text: text.into(),
        ..sample("/methods/read/results/feature/said/0")
    }
}

fn message(request_id: &str, kind: MessageKind) -> ThrowMessage {
    ThrowMessage {
        request_id: request_id.into(),
        kind,
        text: format!("{request_id} 의 글"),
        sent: None,
        not_sent: false,
    }
}

fn sent() -> Option<SentMessage> {
    Some(SentMessage {
        service_time: true,
        message_id: "msg-1".into(),
        at: 5,
    })
}

fn candidate(number: u64) -> Candidate {
    Candidate {
        pull: delivered().linked.unwrap().pull,
        base_branch: "dev".into(),
        from_fork: true,
        opened_at: number as i64,
        seen_at: 9,
    }
}

fn add_message(attempt: &mut Attempt, message: ThrowMessage) {
    attempt.throw.as_mut().unwrap().messages.push(message);
}

fn attempts(attempts: &[Attempt]) -> WorkChange<'_> {
    WorkChange {
        attempts,
        ..WorkChange::default()
    }
}

/// 장부에 있는 모두이다.
fn everything(store: &SqliteAkraWorkStore) -> (Vec<Work>, Vec<Attempt>, Vec<Receipt>, Vec<Said>) {
    let works = store.works().unwrap();
    let receipts = works
        .iter()
        .flat_map(|work| store.receipts(&work.id).unwrap())
        .collect();
    (
        works,
        store.attempts(None).unwrap(),
        receipts,
        store.said(0).unwrap(),
    )
}

#[test]
fn each_step_of_a_throw_is_known_after_a_restart() {
    let home = Home::new();
    let mut work = new_work("feature");
    let mut attempt = new_throw();
    let told = said("시작합니다");
    let change = WorkChange {
        said: Some(&told),
        ..attempts(std::slice::from_ref(&attempt))
    };
    home.open().save(&mut work, change).unwrap();
    assert_eq!(work.version, 1);
    let told = Said { number: 1, ..told };
    assert_eq!(
        everything(&home.open()),
        (
            vec![work.clone()],
            vec![attempt.clone()],
            vec![],
            vec![told.clone()]
        )
    );

    attempt.state = AttemptState::Thrown;
    attempt.throw.as_mut().unwrap().messages[0].sent = sent();
    home.open()
        .save(&mut work, attempts(std::slice::from_ref(&attempt)))
        .unwrap();
    assert_eq!(
        home.open().attempts(Some("w-1")).unwrap(),
        [attempt.clone()]
    );

    attempt.state = AttemptState::Passed;
    attempt.candidates = vec![candidate(1)];
    attempt.linked = Some(LinkedPull {
        pull: candidate(1).pull,
        linked_by: LinkedBy::Reply,
    });
    attempt.findings = vec![Finding {
        id: "f-1".into(),
        text: "찾은 것".into(),
        source: "src/review.ts:42".into(),
    }];
    let done = receipt(&attempt, "PR 을 열었다");
    let change = WorkChange {
        receipt: Some(&done),
        ..attempts(std::slice::from_ref(&attempt))
    };
    home.open().save(&mut work, change).unwrap();
    assert_eq!(work.version, 3);
    assert_eq!(home.open().work("w-1").unwrap(), Some(work.clone()));
    assert_eq!(
        everything(&home.open()),
        (vec![work], vec![attempt], vec![done], vec![told])
    );
}

#[test]
fn a_codex_attempt_with_a_delivered_pull_survives_a_restart() {
    let home = Home::new();
    let mut work = new_work("bug");
    let attempt = delivered();
    home.open()
        .save(&mut work, attempts(std::slice::from_ref(&attempt)))
        .unwrap();
    let store = home.open();
    assert_eq!(store.works().unwrap(), [work]);
    assert_eq!(store.attempts(Some("w-3")).unwrap(), [attempt]);
    assert_eq!(store.attempts(Some("w-1")).unwrap(), []);
    assert_eq!(store.work("w-1").unwrap(), None);
}

#[test]
fn only_one_of_two_writers_on_one_version_writes() {
    let home = Home::new();
    let mut work = new_work("feature");
    home.open()
        .save(&mut work, attempts(&[new_throw()]))
        .unwrap();

    let start = Barrier::new(2);
    let write = |request_id: &str| {
        let store = home.open();
        let mut work = store.work("w-1").unwrap().unwrap();
        let mut attempt = store.attempts(None).unwrap().remove(0);
        work.goal = request_id.into();
        add_message(&mut attempt, message(request_id, MessageKind::Nudge));
        start.wait();
        let result = store.save(&mut work, attempts(&[attempt]));
        (work, result)
    };
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| write("m-left"));
        let right = scope.spawn(|| write("m-right"));
        (left.join().unwrap(), right.join().unwrap())
    });
    let (winner, loser) = match (left, right) {
        ((winner, Ok(())), (loser, Err(AkraWorkStoreError::Stale)))
        | ((loser, Err(AkraWorkStoreError::Stale)), (winner, Ok(()))) => (winner, loser),
        results => panic!("one writer must win, got {results:?}"),
    };
    assert_eq!((winner.version, loser.version), (2, 1));
    let store = home.open();
    assert_eq!(store.works().unwrap(), vec![winner.clone()]);
    let stored = store.attempts(None).unwrap();
    assert_eq!(messages(&stored[0]).len(), 2);
    assert!(has_message(&stored[0], &winner.goal));

    // 새 일의 판은 0 이다. 있는 일을 새 일로 적지 못하고, 없는 일은 0 이 아닌 판으로 적지 못한다.
    let mut again = new_work("feature");
    let mut missing = Work {
        version: 1,
        ..new_work("bug")
    };
    for stale in [&mut again, &mut missing] {
        assert!(matches!(
            store.save(stale, WorkChange::default()),
            Err(AkraWorkStoreError::Stale)
        ));
    }
    assert_eq!(store.works().unwrap(), [winner]);
}

#[test]
fn a_refused_change_leaves_nothing() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("feature");
    store.save(&mut work, attempts(&[new_throw()])).unwrap();
    let before = everything(&store);

    let mut attempt = new_throw();
    attempt.state = AttemptState::Thrown;
    add_message(&mut attempt, message("m-new", MessageKind::Nudge));
    let told = said("다음을 합니다");
    // 영수증은 일, 시도, 메시지 뒤에 적으므로 여기서 거절되면 앞의 것을 모두 되돌려야 한다.
    let long = receipt(&attempt, &"가".repeat(RECEIPT_LINE_MAX_CHARS + 1));
    let mut changed = Work {
        goal: "바뀐 문장".into(),
        ..work.clone()
    };
    let error = store
        .save(
            &mut changed,
            WorkChange {
                attempts: &[attempt.clone()],
                receipt: Some(&long),
                said: Some(&told),
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("201"), "{error}");
    assert_eq!(changed.version, 1);
    assert_eq!(everything(&store), before);
    drop(store);
    assert_eq!(everything(&home.open()), before);

    let full = receipt(&attempt, &"가".repeat(RECEIPT_LINE_MAX_CHARS));
    let change = WorkChange {
        receipt: Some(&full),
        ..attempts(std::slice::from_ref(&attempt))
    };
    home.open().save(&mut work, change).unwrap();
    assert_eq!(home.open().receipts("w-1").unwrap(), [full]);
}

#[test]
fn a_closed_attempt_only_takes_a_stop_message_and_late_candidates() {
    for state in [
        AttemptState::Moved,
        AttemptState::Dropped,
        AttemptState::Failed,
    ] {
        let home = Home::new();
        let store = home.open();
        let mut work = new_work("feature");
        let mut closed = new_throw();
        closed.candidates = vec![candidate(1)];
        store
            .save(&mut work, attempts(std::slice::from_ref(&closed)))
            .unwrap();
        closed.state = state;
        // 시도를 닫는 변경은 그 까닭의 영수증을 함께 적는다.
        let why = receipt(&closed, "답도 흔적도 없음");
        let change = WorkChange {
            receipt: Some(&why),
            ..attempts(std::slice::from_ref(&closed))
        };
        store.save(&mut work, change).unwrap();
        let before = everything(&store);

        let refused: [fn(&mut Attempt); 7] = [
            |attempt| attempt.state = AttemptState::Looking,
            |attempt| attempt.state = AttemptState::Passed,
            |attempt| attempt.linked = delivered().linked,
            |attempt| attempt.candidates.clear(),
            |attempt| attempt.findings = sample("/ledger/attempts/1/findings"),
            |attempt| attempt.throw = None,
            |attempt| add_message(attempt, message("m-fix", MessageKind::Fix)),
        ];
        for (at, change) in refused.into_iter().enumerate() {
            let mut attempt = closed.clone();
            change(&mut attempt);
            assert!(
                matches!(
                    store.save(&mut work, attempts(&[attempt])),
                    Err(AkraWorkStoreError::AttemptClosed)
                ),
                "{state:?} {at}"
            );
        }
        let late = receipt(&closed, "늦게 온 결과");
        let change = WorkChange {
            receipt: Some(&late),
            ..WorkChange::default()
        };
        assert!(matches!(
            store.save(&mut work, change),
            Err(AkraWorkStoreError::AttemptClosed)
        ));
        assert_eq!(everything(&store), before);

        closed.candidates.push(candidate(2));
        add_message(&mut closed, message("m-stop", MessageKind::Stop));
        store
            .save(&mut work, attempts(std::slice::from_ref(&closed)))
            .unwrap();
        for message in &mut closed.throw.as_mut().unwrap().messages {
            message.sent = sent();
        }
        store
            .save(&mut work, attempts(std::slice::from_ref(&closed)))
            .unwrap();
        drop(store);
        assert_eq!(home.open().attempts(None).unwrap(), [closed]);
    }
}

#[test]
fn a_request_id_is_one_row_that_is_never_lost() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("feature");
    let mut attempt = new_throw();
    let first = messages(&attempt)[0].clone();
    add_message(&mut attempt, first.clone());
    for _ in 0..2 {
        store
            .save(&mut work, attempts(std::slice::from_ref(&attempt)))
            .unwrap();
        assert_eq!(
            messages(&store.attempts(None).unwrap()[0]),
            vec![first.clone()]
        );
    }

    let mut attempt = new_throw();
    attempt.throw.as_mut().unwrap().messages[0].sent = sent();
    add_message(&mut attempt, message("m-nudge", MessageKind::Nudge));
    store
        .save(&mut work, attempts(std::slice::from_ref(&attempt)))
        .unwrap();

    // 메시지를 적기 전이나 보내기 전에 읽은 사본은 그것을 지우지 못한다.
    let mut without_nudge = attempt.clone();
    without_nudge.throw.as_mut().unwrap().messages.pop();
    let mut unsent = attempt.clone();
    unsent.throw.as_mut().unwrap().messages[0].sent = None;
    for old in [without_nudge, unsent] {
        assert!(matches!(
            store.save(&mut work, attempts(&[old])),
            Err(AkraWorkStoreError::Stale)
        ));
    }
    // 다른 글이나 다른 시도는 있는 `request_id` 를 쓰지 못한다.
    let mut other_text = attempt.clone();
    other_text.throw.as_mut().unwrap().messages[1].text = "다른 글".into();
    let other_attempt = Attempt {
        id: "a-other".into(),
        ..attempt.clone()
    };
    for taken in [other_text, other_attempt] {
        assert!(matches!(
            store.save(&mut work, attempts(&[taken])),
            Err(AkraWorkStoreError::Storage(_))
        ));
    }
    assert_eq!(store.attempts(None).unwrap(), [attempt]);
}

#[test]
fn a_work_does_not_write_the_attempts_of_another_work() {
    let home = Home::new();
    let store = home.open();
    let mut bug = new_work("bug");
    let attempt = delivered();
    store
        .save(&mut bug, attempts(std::slice::from_ref(&attempt)))
        .unwrap();
    let before = everything(&store);

    let moved = Attempt {
        work_id: "w-1".into(),
        ..attempt.clone()
    };
    let new = Attempt {
        id: "a-new".into(),
        ..attempt.clone()
    };
    let foreign = receipt(&attempt, "다른 일의 영수증");
    let unknown = Receipt {
        attempt_id: "a-none".into(),
        ..foreign.clone()
    };
    for change in [
        attempts(std::slice::from_ref(&attempt)),
        attempts(std::slice::from_ref(&moved)),
        attempts(std::slice::from_ref(&new)),
        WorkChange {
            receipt: Some(&foreign),
            ..WorkChange::default()
        },
        WorkChange {
            receipt: Some(&unknown),
            ..WorkChange::default()
        },
    ] {
        assert!(matches!(
            store.save(&mut new_work("feature"), change),
            Err(AkraWorkStoreError::Storage(_))
        ));
    }
    assert_eq!(everything(&store), before);
}

#[test]
fn what_is_said_and_received_keeps_its_order() {
    let home = Home::new();
    let mut work = new_work("feature");
    let earlier = Attempt {
        started_at: 1,
        throw: None,
        id: "a-earlier".into(),
        ..new_throw()
    };
    let store = home.open();
    // 부르는 쪽이 넣은 번호는 읽지 않는다.
    let first = Said {
        number: 7,
        ..said("하나")
    };
    assert_eq!(store.say(&first).unwrap(), 1);
    let second = said("둘");
    let later = receipt(&new_throw(), "나중 시도의 영수증");
    let change = WorkChange {
        attempts: &[new_throw(), earlier.clone()],
        receipt: Some(&later),
        said: Some(&second),
    };
    store.save(&mut work, change).unwrap();
    let last = receipt(&earlier, "앞 시도의 영수증");
    for _ in 0..2 {
        let change = WorkChange {
            receipt: Some(&last),
            ..WorkChange::default()
        };
        store.save(&mut work, change).unwrap();
    }
    drop(store);

    let store = home.open();
    assert_eq!(store.say(&said("셋")).unwrap(), 3);
    let texts = |after| -> Vec<(u64, String)> {
        let said = store.said(after).unwrap().into_iter();
        said.map(|said| (said.number, said.text)).collect()
    };
    assert_eq!(
        texts(0),
        [(1, "하나".into()), (2, "둘".into()), (3, "셋".into())]
    );
    assert_eq!(texts(2), [(3, "셋".into())]);
    assert_eq!(texts(3), []);
    assert_eq!(store.receipts("w-1").unwrap(), [later, last.clone(), last]);
    assert_eq!(store.attempts(Some("w-1")).unwrap(), [earlier, new_throw()]);
}

#[test]
fn text_that_looks_like_a_secret_is_not_written() {
    const SECRET: &str = "password: hunter2hunter2";
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("feature");
    store.save(&mut work, attempts(&[new_throw()])).unwrap();
    let before = everything(&store);

    assert!(matches!(
        store.say(&said(SECRET)),
        Err(AkraWorkStoreError::SecretInText)
    ));
    let mut thrown = new_throw();
    add_message(
        &mut thrown,
        ThrowMessage {
            text: SECRET.into(),
            ..message("m-secret", MessageKind::Fix)
        },
    );
    let found = Attempt {
        findings: vec![Finding {
            id: "f-1".into(),
            text: SECRET.into(),
            source: "src/review.ts:42".into(),
        }],
        ..new_throw()
    };
    let line = receipt(&new_throw(), SECRET);
    let told = said(SECRET);
    for change in [
        attempts(&[thrown]),
        attempts(&[found]),
        WorkChange {
            receipt: Some(&line),
            ..WorkChange::default()
        },
        WorkChange {
            said: Some(&told),
            ..WorkChange::default()
        },
    ] {
        assert!(matches!(
            store.save(&mut work, change),
            Err(AkraWorkStoreError::SecretInText)
        ));
    }
    let mut goal = Work {
        goal: SECRET.into(),
        ..work.clone()
    };
    let mut cell = work.clone();
    cell.sheet[0].body = SheetBody::Table {
        columns: vec!["칸".into()],
        rows: vec![vec![SECRET.into()]],
    };
    for secret in [&mut goal, &mut cell] {
        assert!(matches!(
            store.save(secret, WorkChange::default()),
            Err(AkraWorkStoreError::SecretInText)
        ));
    }
    assert_eq!(everything(&store), before);

    // 코드의 타입, 브랜치, 경로는 비밀이 아니다.
    let ordinary = "token: string 은 feat/desk-booking-by-room-number 의 src/token.ts:42 에 있다";
    cell.sheet[0].body = SheetBody::Table {
        columns: vec!["token".into()],
        rows: vec![vec![ordinary.into()]],
    };
    store.save(&mut cell, WorkChange::default()).unwrap();
    assert_eq!(store.works().unwrap(), [cell]);
}

/// 읽기는 모두 오류이고, 쓰기는 거절되며 파일은 그대로이다.
fn assert_closed_to_us(home: &Home, store: &SqliteAkraWorkStore, work: &Work) {
    let bytes = std::fs::read(home.file()).unwrap();
    assert!(matches!(
        store.save(&mut work.clone(), attempts(&[new_throw()])),
        Err(AkraWorkStoreError::Storage(_))
    ));
    assert!(matches!(store.works(), Err(AkraWorkStoreError::Storage(_))));
    assert!(matches!(
        store.work("w-1"),
        Err(AkraWorkStoreError::Storage(_))
    ));
    assert_eq!(std::fs::read(home.file()).unwrap(), bytes);
}

fn change_file(store: &SqliteAkraWorkStore, sql: &str) {
    store
        .0
        .lock()
        .unwrap()
        .parts()
        .0
        .execute_batch(sql)
        .unwrap();
}

#[test]
fn a_ledger_of_a_newer_version_is_an_error_and_stays_as_it_is() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("feature");
    store.save(&mut work, attempts(&[new_throw()])).unwrap();
    change_file(&store, "PRAGMA user_version = 2");

    assert_closed_to_us(&home, &store, &work);
    assert!(store.said(0).is_err());
    assert!(store.attempts(None).is_err());
    assert!(store.receipts("w-1").is_err());
    assert!(store.say(&said("말")).is_err());
    drop(store);
    let bytes = std::fs::read(home.file()).unwrap();
    assert!(SqliteAkraWorkStore::open(&home.0).is_err());
    assert_eq!(std::fs::read(home.file()).unwrap(), bytes);
}

#[test]
fn an_unreadable_ledger_is_an_error_and_stays_as_it_is() {
    let home = Home::new();
    let store = home.open();
    let mut work = new_work("feature");
    store.save(&mut work, attempts(&[new_throw()])).unwrap();
    // 모르는 칸이 있는 시도는 읽지 않고, 그 위에 적지도 않는다.
    change_file(
        &store,
        "UPDATE attempt SET payload=json_set(payload,'$.future',1)",
    );
    assert!(store.attempts(None).is_err());
    assert!(matches!(
        store.save(&mut work, attempts(&[new_throw()])),
        Err(AkraWorkStoreError::Storage(_))
    ));
    change_file(&store, "UPDATE work SET payload='{'");
    assert_closed_to_us(&home, &store, &work);
    drop(store);

    // 다른 표가 있거나 SQLite 가 아닌 파일을 새 장부로 바꾸지 않는다.
    let other = Home::new();
    drop(other.open());
    for bytes in [
        {
            let store = other.open();
            change_file(
                &store,
                "PRAGMA foreign_keys = OFF; DROP TABLE work; DROP TABLE attempt; DROP TABLE message;
                 DROP TABLE receipt; ALTER TABLE said RENAME TO other; PRAGMA user_version = 0",
            );
            drop(store);
            std::fs::read(other.file()).unwrap()
        },
        b"not a ledger".to_vec(),
    ] {
        std::fs::write(other.file(), &bytes).unwrap();
        assert!(SqliteAkraWorkStore::open(&other.0).is_err());
        assert_eq!(std::fs::read(other.file()).unwrap(), bytes);
    }
}

#[test]
fn a_ledger_without_one_of_its_tables_is_an_error_and_stays_as_it_is() {
    for table in ["attempt", "message", "receipt", "said", "work"] {
        let home = Home::new();
        let store = home.open();
        change_file(
            &store,
            &format!("PRAGMA foreign_keys = OFF; DROP TABLE {table}"),
        );
        assert_closed_to_us(&home, &store, &new_work("feature"));
        assert!(store.say(&said("말")).is_err());
        drop(store);
        let bytes = std::fs::read(home.file()).unwrap();
        assert!(SqliteAkraWorkStore::open(&home.0).is_err());
        assert_eq!(std::fs::read(home.file()).unwrap(), bytes);
    }
}

#[test]
fn a_first_open_that_stopped_before_the_tables_starts_again() {
    let home = Home::new();
    drop(home.open());
    std::fs::write(home.file(), []).unwrap();
    let store = home.open();
    assert_eq!(store.say(&said("하나")).unwrap(), 1);
}

#[test]
fn another_work_cannot_claim_the_same_pr_after_reading_old_assignments() {
    let home = Home::new();
    let store = home.open();
    let mut first_work = new_work("feature");
    let mut second_work = first_work.clone();
    second_work.id = "second-work".into();
    let mut first = new_throw();
    first.linked = Some(LinkedPull {
        pull: candidate(42).pull,
        linked_by: LinkedBy::Reply,
    });
    first.state = AttemptState::Moved;
    store
        .save(&mut first_work, attempts(&[first.clone()]))
        .unwrap();
    let mut second = new_throw();
    second.id = "second-attempt".into();
    second.work_id = second_work.id.clone();
    second.throw = None;
    second.linked = first.linked.clone();
    second.linked.as_mut().unwrap().pull.head_sha = "new-head".into();
    let before = everything(&store);
    assert!(matches!(
        store.save(&mut second_work, attempts(&[second])),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(everything(&store), before);
}

#[test]
fn observation_cursor_and_consumed_deadlines_survive_restart() {
    use crate::domain::akra_work::observation::{Observation, PullReply};
    let home = Home::new();
    let mut work = new_work("feature");
    let mut attempt = new_throw();
    attempt.observation = Some(Box::new(Observation {
        after_message: Some("last-message".into()),
        saw_dot_message: true,
        deadlines_seen: 3,
        unread_looks: 2,
        completed_turn: Some(42),
        pending_nudge: Some(crate::domain::akra_work::observation::PendingNudge {
            ask: "PR?".into(),
            ready_at: 77,
            storage_retries: 0,
        }),
        replies: vec![PullReply {
            message_id: "reply".into(),
            reply_to: "sent".into(),
            replied_at: 42,
            number: 42,
        }],
    }));
    home.open()
        .save(&mut work, attempts(&[attempt.clone()]))
        .unwrap();
    assert_eq!(home.open().attempts(Some(&work.id)).unwrap(), [attempt]);
}

#[test]
fn legacy_timestamp_is_upgraded_only_for_the_same_confirmed_message() {
    let home = Home::new();
    let mut work = new_work("feature");
    let mut attempt = new_throw();
    attempt.throw.as_mut().unwrap().messages[0].sent = Some(SentMessage {
        message_id: "legacy-message".into(),
        at: 1000,
        service_time: false,
    });
    home.open()
        .save(&mut work, attempts(&[attempt.clone()]))
        .unwrap();
    let mut recovered = attempt.clone();
    recovered.throw.as_mut().unwrap().messages[0].sent = Some(SentMessage {
        message_id: "different-message".into(),
        at: 800,
        service_time: true,
    });
    assert!(matches!(
        home.open().save(&mut work, attempts(&[recovered.clone()])),
        Err(AkraWorkStoreError::Stale)
    ));
    recovered.throw.as_mut().unwrap().messages[0]
        .sent
        .as_mut()
        .unwrap()
        .message_id = "legacy-message".into();
    home.open()
        .save(&mut work, attempts(&[recovered.clone()]))
        .unwrap();
    assert_eq!(home.open().attempts(None).unwrap(), [recovered.clone()]);
    assert!(matches!(
        home.open().save(&mut work, attempts(&[attempt])),
        Err(AkraWorkStoreError::Stale)
    ));
    recovered.throw.as_mut().unwrap().messages[0]
        .sent
        .as_mut()
        .unwrap()
        .at = 900;
    assert!(matches!(
        home.open().save(&mut work, attempts(&[recovered])),
        Err(AkraWorkStoreError::Stale)
    ));
}

#[test]
fn reader_claim_survives_restart_and_never_reuses_a_lost_or_stale_generation() {
    let home = Home::new();
    let first = home.open();
    let empty = first.reader_state().unwrap();
    assert_eq!(empty, ReaderState::default());
    let claim = first.claim_reader(empty, 1).unwrap();
    assert_eq!(claim.failure.unwrap().kind, ModelFailureKind::Unknown);
    assert_eq!(first.read(schema_version).unwrap(), 11);
    drop(first);
    let reopened = home.open();
    assert_eq!(reopened.reader_state().unwrap(), claim);
    assert!(matches!(
        reopened.claim_reader(claim, 1),
        Err(AkraWorkStoreError::Stale)
    ));
    assert!(matches!(
        reopened.claim_reader(empty, 1),
        Err(AkraWorkStoreError::Stale)
    ));
    // Only a proven refusal from the owner can clear the uncertain claim.
    let refusal = ModelFailure {
        kind: ModelFailureKind::NotSent,
        ..claim.failure.unwrap()
    };
    reopened.finish_reader(claim, Some(refusal)).unwrap();
    let second = reopened
        .claim_reader(reopened.reader_state().unwrap(), 1)
        .unwrap();
    assert_ne!(second.generation, claim.generation);
    assert!(matches!(
        reopened.finish_reader(claim, None),
        Err(AkraWorkStoreError::Stale)
    ));
    reopened.finish_reader(second, None).unwrap();
    assert_eq!(
        reopened.reader_state().unwrap(),
        ReaderState {
            failure: None,
            ..second
        }
    );
    reopened.write(many::prepare).unwrap();
    assert_eq!(reopened.read(schema_version).unwrap(), 12);
    assert_eq!(
        reopened.reader_state().unwrap().generation,
        second.generation
    );
}
