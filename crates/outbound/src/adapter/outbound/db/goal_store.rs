//! One private journal per Akra home. Intent is durable before any page operation.
use crate::application::port::outbound::goal_port::{GoalStorePort, StaleGoalBook};
use crate::domain::goal::{Book, GOAL_BOOK_SCHEMA};
use crate::private_sqlite::{self, DatabaseFiles, PrivateConnection, Synchronous};
use anyhow::{Result, anyhow, ensure};
use std::{path::Path, sync::Mutex};

const FILES: DatabaseFiles = DatabaseFiles::new(
    "goals.db",
    "goals.db-journal",
    "goals.db-wal",
    "goals.db-shm",
);
pub struct SqliteGoals(Mutex<PrivateConnection>);

impl SqliteGoals {
    pub fn open(home: &Path) -> Result<Self> {
        let mut db = private_sqlite::open_or_create_strict(home, FILES, Synchronous::Full)?;
        let (conn, guard) = db.parts();
        guard.verify_identity()?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS goal_book(slot INTEGER PRIMARY KEY CHECK(slot=1), generation INTEGER NOT NULL, payload TEXT NOT NULL);")?;
        conn.execute(
            "INSERT OR IGNORE INTO goal_book VALUES(1,0,?1)",
            [serde_json::to_string(&Book::default())?],
        )?;
        Ok(Self(Mutex::new(db)))
    }
}

impl GoalStorePort for SqliteGoals {
    fn load(&self) -> Result<Book> {
        let mut db = self
            .0
            .lock()
            .map_err(|_| anyhow!("goal storage unavailable"))?;
        let (conn, guard) = db.parts();
        guard.verify_identity()?;
        let (generation, payload): (u64, String) = conn.query_row(
            "SELECT generation,payload FROM goal_book WHERE slot=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let book: Book = serde_json::from_str(&payload)?;
        // A rollback reads, but never rewrites, the journal of a newer version (#3745).
        ensure!(
            book.schema <= GOAL_BOOK_SCHEMA,
            "새 버전의 목표 기록입니다 · 이 버전은 목표를 읽거나 바꾸지 않습니다"
        );
        ensure!(book.generation == generation, "invalid goal journal");
        Ok(book)
    }
    fn save(&self, book: &mut Book) -> Result<()> {
        let mut db = self
            .0
            .lock()
            .map_err(|_| anyhow!("goal storage unavailable"))?;
        let (conn, guard) = db.parts();
        guard.verify_identity()?;
        let prior = book.generation;
        ensure!(
            book.schema <= GOAL_BOOK_SCHEMA,
            "새 버전의 목표 기록입니다 · 이 버전은 목표를 읽거나 바꾸지 않습니다"
        );
        let mut next = book.clone();
        next.generation += 1;
        next.schema = next.required_schema();
        let payload = serde_json::to_string(&next)?;
        let written=conn.execute("UPDATE goal_book SET payload=?1,generation=generation+1 WHERE slot=1 AND generation=?2",rusqlite::params![payload,prior])?;
        ensure!(written == 1, StaleGoalBook);
        book.generation = next.generation;
        book.schema = next.schema;
        Ok(())
    }
}

#[cfg(test)]
fn new_goal() -> crate::domain::goal::Goal {
    use crate::domain::goal::{Goal, Room};
    Goal::create(
        "id".into(),
        "goal".into(),
        Room {
            target: None,
            thread_id: "t".into(),
            host: "h".into(),
            cwd: "".into(),
            remote: false,
            last: None,
            busy: false,
            backend: "fake".into(),
        },
        1,
    )
}

#[test]
fn plan40_stale_writer_cannot_take_the_active_slot() {
    let path = std::env::temp_dir().join(format!("akra-goal-{:x}", rand::random::<u128>()));
    let db = SqliteGoals::open(&path).unwrap();
    let mut book = db.load().unwrap();
    let mut stale = book.clone();
    let mut goal = new_goal();
    goal.reserve(2);
    goal.resumes = 1;
    book.goals.push(goal);
    db.save(&mut book).unwrap();
    assert!(db.save(&mut stale).unwrap_err().is::<StaleGoalBook>());
    drop(db);
    let restored = SqliteGoals::open(&path).unwrap().load().unwrap();
    assert_eq!(restored.goals.len(), 1);
    assert_eq!(restored.goals[0].resumes, 1);
    std::fs::remove_dir_all(&path).unwrap();
}

#[test]
fn plan40_two_workspaces_share_one_durable_execution_slot() {
    use crate::domain::goal::{Goal, Phase, Room};
    use std::sync::Barrier;

    const WORKSPACE_FILES: DatabaseFiles = DatabaseFiles::new(
        "workspace.db",
        "workspace.db-journal",
        "workspace.db-wal",
        "workspace.db-shm",
    );
    let profile = std::env::temp_dir().join(format!("akra-goal-race-{:x}", rand::random::<u128>()));
    let store = SqliteGoals::open(&profile).unwrap();
    let mut book = store.load().unwrap();
    let mut workspace_stores = Vec::new();
    for key in ["workspace-a", "workspace-b"] {
        let root = profile.join(key);
        let mut workspace_store =
            private_sqlite::open_or_create_strict(&root, WORKSPACE_FILES, Synchronous::Full)
                .unwrap();
        workspace_store.parts().0.execute_batch(
            "CREATE TABLE workspace_tasks(id TEXT); BEGIN IMMEDIATE; INSERT INTO workspace_tasks VALUES ('task');"
        ).unwrap();
        workspace_stores.push(workspace_store);
        book.goals.push(Goal::create(
            key.into(),
            "goal".into(),
            Room {
                target: None,
                thread_id: key.into(),
                host: "tunnel".into(),
                cwd: root.to_string_lossy().into_owned(),
                remote: false,
                last: None,
                busy: false,
                backend: "fake".into(),
            },
            1,
        ));
    }
    store.save(&mut book).unwrap();
    let first = SqliteGoals::open(&profile).unwrap();
    let second = SqliteGoals::open(&profile).unwrap();
    let start = Barrier::new(2);
    let claim = |store: SqliteGoals, index: usize| {
        let mut book = store.load().unwrap();
        let key = book.goals[index].reserve(2);
        start.wait();
        store.save(&mut book).map(|()| (index, key))
    };
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| claim(first, 0));
        let right = scope.spawn(|| claim(second, 1));
        (left.join().unwrap(), right.join().unwrap())
    });
    let (winner, request) = match (left, right) {
        (Ok(winner), Err(error)) | (Err(error), Ok(winner)) => {
            assert!(error.is::<StaleGoalBook>());
            winner
        }
        results => panic!("one workspace must own the slot, got {results:?}"),
    };
    let mut state = store.load().unwrap();
    assert_eq!(
        state.goals[winner].active.as_deref(),
        Some(request.as_str())
    );
    assert_eq!(state.goals[1 - winner].phase, Phase::Queued);
    let active = &mut state.goals[winner];
    active.resumes = 1;
    active.checkpoints.push("verified checkpoint".into());
    active.change(Phase::Paused, "사용자 일시정지", 3);
    store.save(&mut state).unwrap();

    let mut stale = state.clone();
    stale.goals[winner].active = None;
    stale.goals[1 - winner].reserve(4);
    {
        let mut db = store.0.lock().unwrap();
        db.parts()
            .0
            .execute_batch(
                "CREATE TEMP TRIGGER reject_goal_write BEFORE UPDATE ON goal_book BEGIN
                    SELECT RAISE(ABORT, 'injected write failure');
                END;",
            )
            .unwrap();
    }
    assert!(store.save(&mut stale).is_err());
    drop(store);

    let reopened = SqliteGoals::open(&profile).unwrap();
    let restored = reopened.load().unwrap();
    assert_eq!(restored, state);
    let active = &restored.goals[winner];
    assert_eq!(active.phase, Phase::Paused);
    assert_eq!(active.resumes, 1);
    assert_eq!(active.checkpoints, ["verified checkpoint"]);
    assert_eq!(active.active.as_deref(), Some(request.as_str()));
    assert!(active.holds_slot());
    drop(reopened);
    drop(workspace_stores);
    std::fs::remove_dir_all(&profile).unwrap();
}

#[test]
fn a_rollback_never_rewrites_a_newer_goal_journal() {
    let path = std::env::temp_dir().join(format!("akra-goal-schema-{:x}", rand::random::<u128>()));
    let db = SqliteGoals::open(&path).unwrap();
    let mut book = db.load().unwrap();
    assert_eq!(book.schema, 0);
    db.save(&mut book).unwrap();
    // A goal of the first format stays readable after a rollback. A verified goal does not (#3706).
    assert_eq!(db.load().unwrap().schema, 1);
    let mut goal = new_goal();
    goal.verified = true;
    book.goals.push(goal);
    db.save(&mut book).unwrap();
    let stored = db.load().unwrap();
    assert_eq!(stored.schema, 2);
    assert!(stored.goals[0].verified);
    // A binary that does not know `changes-only:` could pass it without a check.
    book.goals[0].tasks = vec![crate::domain::goal::Task {
        acceptance_criteria: vec!["changes-only:src".into()],
        ..Default::default()
    }];
    db.save(&mut book).unwrap();
    assert_eq!(db.load().unwrap().schema, 3);
    // A binary that does not know the budget would drop it and go on sending (#3707).
    book.goals[0].renew_budget(1);
    db.save(&mut book).unwrap();
    let stored = db.load().unwrap();
    assert_eq!(stored.schema, 4);
    assert_eq!(stored.goals[0].budget, book.goals[0].budget);
    // A rollback must not discard a known failure merely because a repair starts.
    book.goals[0].verification_failures = Some(crate::domain::goal::VerificationFailures {
        plan_version: 1,
        task_id: "T1".into(),
        criteria: vec![0],
    });
    db.save(&mut book).unwrap();
    let stored = db.load().unwrap();
    assert_eq!(stored.schema, 5);
    assert_eq!(
        stored.goals[0].verification_failures,
        book.goals[0].verification_failures
    );

    // A newer binary wrote a field this binary does not know.
    let newer = format!(
        r#"{{"generation":{},"goals":[],"schema":{},"futureField":true}}"#,
        book.generation + 1,
        GOAL_BOOK_SCHEMA + 1
    );
    db.0.lock()
        .unwrap()
        .parts()
        .0
        .execute(
            "UPDATE goal_book SET payload=?1,generation=generation+1 WHERE slot=1",
            [&newer],
        )
        .unwrap();
    assert!(db.load().is_err());
    assert!(db.save(&mut book).is_err());
    let stored: String =
        db.0.lock()
            .unwrap()
            .parts()
            .0
            .query_row("SELECT payload FROM goal_book WHERE slot=1", [], |r| {
                r.get(0)
            })
            .unwrap();
    assert_eq!(stored, newer);
    drop(db);
    std::fs::remove_dir_all(&path).unwrap();
}
