//! One private journal per Akra home. Intent is durable before any page operation.
use crate::application::port::outbound::goal_port::GoalStore;
use crate::domain::goal::Book;
use crate::private_sqlite::{self, DatabaseFiles, PrivateConnection, Synchronous};
use anyhow::{Result, anyhow, ensure};
use std::{path::Path, sync::Mutex};

const FILES: DatabaseFiles = DatabaseFiles::new(
    "goals.db",
    "goals.db-journal",
    "goals.db-wal",
    "goals.db-shm",
);
pub(crate) struct SqliteGoals(Mutex<PrivateConnection>);

impl SqliteGoals {
    pub(crate) fn open(home: &Path) -> Result<Self> {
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

impl GoalStore for SqliteGoals {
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
        ensure!(
            book.generation == generation
                && book.goals.iter().filter(|g| g.active.is_some()).count() <= 1,
            "invalid goal journal"
        );
        Ok(book)
    }
    fn save(&self, book: &mut Book) -> Result<()> {
        ensure!(
            book.goals.iter().filter(|g| g.active.is_some()).count() <= 1,
            "이미 실행 중인 작업이 있습니다."
        );
        let mut db = self
            .0
            .lock()
            .map_err(|_| anyhow!("goal storage unavailable"))?;
        let (conn, guard) = db.parts();
        guard.verify_identity()?;
        let prior = book.generation;
        let mut next = book.clone();
        next.generation += 1;
        let payload = serde_json::to_string(&next)?;
        let written=conn.execute("UPDATE goal_book SET payload=?1,generation=generation+1 WHERE slot=1 AND generation=?2",rusqlite::params![payload,prior])?;
        ensure!(
            written == 1,
            "다른 창에서 목표가 변경됐습니다. 다시 확인하세요."
        );
        book.generation = next.generation;
        Ok(())
    }
}

#[test]
fn plan40_stale_writer_cannot_take_the_active_slot() {
    use crate::domain::goal::{Goal, Room};
    let path = std::env::temp_dir().join(format!("akra-goal-{:x}", rand::random::<u128>()));
    let db = SqliteGoals::open(&path).unwrap();
    let mut book = db.load().unwrap();
    let mut stale = book.clone();
    let mut goal = Goal::create(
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
    );
    goal.reserve(2);
    goal.resumes = 1;
    book.goals.push(goal.clone());
    db.save(&mut book).unwrap();
    assert!(db.save(&mut stale).is_err());
    book.goals.push(goal);
    assert!(db.save(&mut book).is_err());
    drop(db);
    let restored = SqliteGoals::open(&path).unwrap().load().unwrap();
    assert_eq!(restored.goals.len(), 1);
    assert_eq!(restored.goals[0].resumes, 1);
    std::fs::remove_dir_all(&path).unwrap();
}
