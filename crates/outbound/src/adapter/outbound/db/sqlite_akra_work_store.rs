//! Akra 의 일을 적는 Gateway 의 사용자 장부이다 (plan 65 §4.1, #4439). Akra 홈마다 파일 하나이다.
//! 값은 JSON 한 칸에 둔다. 메시지만 따로 한 줄씩 두어 `request_id` 하나가 장부에서 한 줄이게 한다.
//! 읽지 못하는 장부와 새 판의 장부는 오류이다. 빈 장부로 보거나 고쳐 쓰지 않는다.
mod many;

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{OptionalExtension, Params, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, ManyProjectStore, ReaderState, StoreResult, WorkChange,
};
use crate::domain::akra_work::attempt::{
    Attempt, MessageKind, ModelFailure, ModelFailureKind, RECEIPT_LINE_MAX_CHARS, Receipt, Role,
    ThrowMessage,
};
use crate::domain::akra_work::{Said, Speaker, Work};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;
use crate::private_sqlite::{self, DatabaseFiles, PrivateConnection, Synchronous};

const FILES: DatabaseFiles = DatabaseFiles::new(
    "akra-work.db",
    "akra-work.db-journal",
    "akra-work.db-wal",
    "akra-work.db-shm",
);
const SCHEMA_VERSION: i64 = 1;
// Each historic schema has a corresponding reader-fenced version; V1 does not
// acquire V3 tables just because a reader was invoked.
const READER_VERSION_OFFSET: i64 = 10;
const READER_TABLE: &str =
    "CREATE TABLE listener (id INTEGER PRIMARY KEY CHECK(id=1), payload TEXT NOT NULL)";
/// 이름 순서이다. 장부의 표가 이것과 다르면 손상된 것으로 본다.
const TABLES: [&str; 5] = [
    "CREATE TABLE attempt (id TEXT PRIMARY KEY NOT NULL, work_id TEXT NOT NULL REFERENCES work(id), payload TEXT NOT NULL)",
    "CREATE TABLE message (request_id TEXT PRIMARY KEY NOT NULL, attempt_id TEXT NOT NULL REFERENCES attempt(id), payload TEXT NOT NULL)",
    "CREATE TABLE receipt (number INTEGER PRIMARY KEY, attempt_id TEXT NOT NULL REFERENCES attempt(id), payload TEXT NOT NULL)",
    "CREATE TABLE said (number INTEGER PRIMARY KEY, payload TEXT NOT NULL)",
    "CREATE TABLE work (id TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL)",
];

pub struct SqliteAkraWorkStore(Mutex<PrivateConnection>);

impl SqliteAkraWorkStore {
    pub fn open(home: &Path) -> Result<Self> {
        let mut db = private_sqlite::open_or_create_strict(home, FILES, Synchronous::Full)?;
        let (connection, guard) = db.parts();
        guard.verify_identity()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // 0바이트 파일도 새 장부이다: 첫 생성이 표를 적기 전에 멈추면 이렇게 남는다.
        if schema_version(&tx)? == 0 && tables(&tx)?.is_empty() {
            tx.execute_batch(&TABLES.join(";"))?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        ensure_known_schema(&tx)?;
        guard.verify_identity()?;
        tx.commit()?;
        Ok(Self(Mutex::new(db)))
    }

    /// 읽기와 쓰기 하나하나가 한 거래이다. 거절되면 아무것도 남지 않는다.
    fn transact<T>(
        &self,
        behavior: TransactionBehavior,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T, AkraWorkStoreError> {
        let run = || {
            let mut db = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let (connection, guard) = db.parts();
            guard.verify_identity()?;
            let tx = connection.transaction_with_behavior(behavior)?;
            ensure_known_schema(&tx)?;
            let value = operation(&tx)?;
            // 바뀐 파일에 적은 것은 잃는다. 적었다고 답하기 전에 확인한다.
            guard.verify_identity()?;
            tx.commit()?;
            Ok(value)
        };
        run().map_err(|error: anyhow::Error| {
            error.downcast().unwrap_or_else(AkraWorkStoreError::Storage)
        })
    }

    fn read<T>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T, AkraWorkStoreError> {
        self.transact(TransactionBehavior::Deferred, operation)
    }

    fn write<T>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T, AkraWorkStoreError> {
        self.transact(TransactionBehavior::Immediate, operation)
    }
}

impl AkraWorkStorePort for SqliteAkraWorkStore {
    fn reader_state(&self) -> StoreResult<ReaderState> {
        self.read(read_reader)
    }
    fn claim_reader(&self, expected: ReaderState, through: u64) -> StoreResult<ReaderState> {
        self.write(|tx| {
            ensure!(read_reader(tx)? == expected, AkraWorkStoreError::Stale);
            ensure!(
                expected
                    .failure
                    .is_none_or(|failure| failure.kind != ModelFailureKind::Unknown),
                AkraWorkStoreError::Stale
            );
            let version = schema_version(tx)?;
            if version < READER_VERSION_OFFSET {
                tx.execute_batch(READER_TABLE)?;
                tx.pragma_update(None, "user_version", version + READER_VERSION_OFFSET)?;
                ensure_known_schema(tx)?;
            }
            let claim = ReaderState {
                generation: expected
                    .generation
                    .checked_add(1)
                    .ok_or(AkraWorkStoreError::Stale)?,
                pending_application: false,
                through,
                failure: Some(ModelFailure {
                    stage: Role::Read,
                    kind: ModelFailureKind::Unknown,
                    reason: crate::domain::delegation::EndReason::Unknown,
                }),
            };
            write_reader(tx, claim)?;
            Ok(claim)
        })
    }
    fn record_reader_reply(&self, claim: ReaderState) -> StoreResult<()> {
        self.write(|tx| {
            ensure!(read_reader(tx)? == claim, AkraWorkStoreError::Stale);
            // Provider execution completed, but the application has not
            // committed the resulting speech. Recovery requires a human retry.
            write_reader(
                tx,
                ReaderState {
                    pending_application: true,
                    failure: Some(ModelFailure {
                        stage: Role::Read,
                        kind: ModelFailureKind::Failed,
                        reason: crate::domain::delegation::EndReason::Interrupted,
                    }),
                    ..claim
                },
            )
        })
    }
    fn finish_reader(&self, claim: ReaderState, failure: Option<ModelFailure>) -> StoreResult<()> {
        self.write(|tx| {
            ensure!(read_reader(tx)? == claim, AkraWorkStoreError::Stale);
            write_reader(
                tx,
                ReaderState {
                    pending_application: false,
                    failure,
                    ..claim
                },
            )
        })
    }

    fn many(&self) -> Option<&dyn ManyProjectStore> {
        Some(self)
    }

    fn say(&self, said: &Said) -> Result<u64, AkraWorkStoreError> {
        self.write(|tx| write_said(tx, said))
    }

    fn said(&self, after: u64) -> Result<Vec<Said>, AkraWorkStoreError> {
        self.read(|tx| read_said(tx, after))
    }

    fn works(&self) -> Result<Vec<Work>, AkraWorkStoreError> {
        self.read(|tx| rows(tx, "SELECT payload FROM work ORDER BY rowid", []))
    }

    fn work(&self, id: &str) -> Result<Option<Work>, AkraWorkStoreError> {
        self.read(|tx| read_work(tx, id))
    }

    fn attempts(&self, work_id: Option<&str>) -> Result<Vec<Attempt>, AkraWorkStoreError> {
        self.read(|tx| {
            let mut attempts: Vec<Attempt> = rows(
                tx,
                "SELECT payload FROM attempt WHERE ?1 IS NULL OR work_id=?1 ORDER BY rowid",
                [work_id],
            )?;
            attempts.sort_by_key(|attempt| attempt.started_at);
            for attempt in &mut attempts {
                fill_messages(tx, attempt)?;
            }
            Ok(attempts)
        })
    }

    fn receipts(&self, work_id: &str) -> Result<Vec<Receipt>, AkraWorkStoreError> {
        self.read(|tx| {
            rows(
                tx,
                "SELECT receipt.payload FROM receipt JOIN attempt ON attempt.id=receipt.attempt_id
                 WHERE attempt.work_id=?1 ORDER BY receipt.number",
                [work_id],
            )
        })
    }

    fn save(&self, work: &mut Work, change: WorkChange<'_>) -> Result<(), AkraWorkStoreError> {
        self.save_change(work, change).map(|_| ())
    }

    fn save_and_say(
        &self,
        work: &mut Work,
        attempts: &[Attempt],
        said: &Said,
    ) -> Result<u64, AkraWorkStoreError> {
        if said.work_id.as_deref() != Some(work.id.as_str())
            || said.who != Speaker::Me
            || !said.answers.is_empty()
            || said.workspace.as_ref() != work.repository.as_ref().map(|repo| &repo.workspace.0)
        {
            return Err(AkraWorkStoreError::Storage(anyhow!(
                "speech belongs to another work or scope"
            )));
        }
        let change = WorkChange {
            attempts,
            said: Some(said),
            receipt: None,
        };
        self.save_change(work, change)?
            .ok_or_else(|| AkraWorkStoreError::Storage(anyhow!("speech number missing")))
    }
}

impl SqliteAkraWorkStore {
    fn save_change(
        &self,
        work: &mut Work,
        change: WorkChange<'_>,
    ) -> Result<Option<u64>, AkraWorkStoreError> {
        let (number, version) = self.write(|tx| {
            let version = write_work(tx, work)?;
            if work.project_id.is_some() {
                many::check_places(tx, change.attempts, Default::default())?;
            }
            // 이 변경의 앞에 닫혀 있던 시도만 거절한다. 시도를 닫는 변경은 그 까닭의 영수증을 함께 적는다.
            if let Some(receipt) = change.receipt {
                let attempt = read_attempt(tx, &receipt.attempt_id)?;
                ensure!(
                    attempt.is_none_or(|attempt| !attempt.state.is_closed()),
                    AkraWorkStoreError::AttemptClosed
                );
            }
            for attempt in change.attempts {
                write_attempt(tx, &work.id, attempt)?;
            }
            if let Some(receipt) = change.receipt {
                write_receipt(tx, &work.id, receipt)?;
            }
            let number = change.said.map(|said| write_said(tx, said)).transpose()?;
            Ok((number, version))
        })?;
        work.version = version;
        Ok(number)
    }
}

fn write_work(tx: &Transaction<'_>, work: &Work) -> Result<u64> {
    let previous = read_work(tx, &work.id)?;
    ensure!(
        previous.as_ref().map_or(0, |stored| stored.version) == work.version,
        AkraWorkStoreError::Stale
    );
    if let Some(stored) = previous
        && (stored.project_id.is_some() || work.project_id.is_some())
    {
        ensure!(
            stored.project_id == work.project_id && stored.repository == work.repository,
            AkraWorkStoreError::Stale
        );
    }
    let mut next = work.clone();
    next.version = work
        .version
        .checked_add(1)
        .ok_or(AkraWorkStoreError::Stale)?;
    tx.execute(
        "INSERT INTO work(id,payload) VALUES(?1,?2)
         ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
        [&work.id, &payload(&next)?],
    )?;
    Ok(next.version)
}

fn schema_version(tx: &Transaction<'_>) -> Result<i64> {
    Ok(tx.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

fn tables(tx: &Transaction<'_>) -> Result<Vec<String>> {
    Ok(tx
        .prepare("SELECT sql FROM sqlite_master WHERE name NOT GLOB 'sqlite_*' ORDER BY name")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn base_schema_version(tx: &Transaction<'_>) -> Result<i64> {
    Ok(schema_version(tx)? % READER_VERSION_OFFSET)
}
fn set_base_schema_version(tx: &Transaction<'_>, version: i64) -> Result<()> {
    let offset = schema_version(tx)? / READER_VERSION_OFFSET * READER_VERSION_OFFSET;
    Ok(tx.pragma_update(None, "user_version", offset + version)?)
}
fn read_reader(tx: &Transaction<'_>) -> Result<ReaderState> {
    if schema_version(tx)? < READER_VERSION_OFFSET {
        return Ok(ReaderState::default());
    }
    Ok(rows(tx, "SELECT payload FROM listener WHERE id=1", [])?
        .pop()
        .context("reader claim missing")?)
}
fn write_reader(tx: &Transaction<'_>, state: ReaderState) -> Result<()> {
    tx.execute(
        "INSERT INTO listener VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
        [payload(&state)?],
    )?;
    Ok(())
}
fn ensure_known_schema(tx: &Transaction<'_>) -> Result<()> {
    let version = schema_version(tx)?;
    let base = version % READER_VERSION_OFFSET;
    ensure!(matches!(version, 1..=3 | 11..=13), "unknown work schema");
    let mut expected = TABLES.to_vec();
    if version >= READER_VERSION_OFFSET {
        expected.insert(1, READER_TABLE);
    }
    if base >= many::VERSION {
        expected.extend(many::TABLES);
    }
    if base >= many::WITH_SOURCES {
        expected.push(many::SOURCES);
    }
    ensure!(
        tables(tx)? == expected,
        "unknown or damaged work schema {version}"
    );
    Ok(())
}

fn rows<T: DeserializeOwned>(
    tx: &Transaction<'_>,
    sql: &str,
    params: impl Params,
) -> Result<Vec<T>> {
    tx.prepare(sql)?
        .query_map(params, |row| row.get::<_, String>(0))?
        .map(|payload| Ok(serde_json::from_str(&payload?)?))
        .collect()
}

fn read_said(tx: &Transaction<'_>, after: u64) -> Result<Vec<Said>> {
    tx.prepare("SELECT number,payload FROM said WHERE number>?1 ORDER BY number")?
        .query_map([after], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
        .map(|row| {
            let (number, payload) = row?;
            let said: Said = serde_json::from_str(&payload)?;
            Ok(Said { number, ..said })
        })
        .collect()
}

fn read_work(tx: &Transaction<'_>, id: &str) -> Result<Option<Work>> {
    Ok(rows(tx, "SELECT payload FROM work WHERE id=?1", [id])?.pop())
}

fn read_attempt(tx: &Transaction<'_>, id: &str) -> Result<Option<Attempt>> {
    let mut attempt = rows(tx, "SELECT payload FROM attempt WHERE id=?1", [id])?.pop();
    if let Some(attempt) = &mut attempt {
        fill_messages(tx, attempt)?;
    }
    Ok(attempt)
}

fn fill_messages(tx: &Transaction<'_>, attempt: &mut Attempt) -> Result<()> {
    if let Some(throw) = &mut attempt.throw {
        throw.messages = rows(
            tx,
            "SELECT payload FROM message WHERE attempt_id=?1 ORDER BY rowid",
            [&attempt.id],
        )?;
    }
    Ok(())
}

fn messages(attempt: &Attempt) -> &[ThrowMessage] {
    attempt
        .throw
        .as_ref()
        .map_or(&[], |throw| throw.messages.as_slice())
}

fn has_message(attempt: &Attempt, request_id: &str) -> bool {
    messages(attempt)
        .iter()
        .any(|message| message.request_id == request_id)
}

fn write_attempt(tx: &Transaction<'_>, work_id: &str, attempt: &Attempt) -> Result<()> {
    ensure!(
        attempt.work_id == work_id,
        "the attempt belongs to another work"
    );
    if let Some(stored) = read_attempt(tx, &attempt.id)? {
        ensure!(
            stored.work_id == work_id,
            "the attempt id belongs to another work"
        );
        ensure!(
            !stored.state.is_closed() || only_adds_to_closed(&stored, attempt),
            AkraWorkStoreError::AttemptClosed
        );
        // 적은 메시지가 없는 사본은 그 메시지를 적기 전에 읽은 것이다. 지우면 두 번 보낼 수 있다.
        ensure!(
            messages(&stored)
                .iter()
                .all(|message| has_message(attempt, &message.request_id)),
            AkraWorkStoreError::Stale
        );
    }
    // A complete read can become stale while GitHub is queried. Enforce PR ownership inside
    // the write transaction across all works, including closed attempts and earlier head SHAs.
    if let Some(linked) = &attempt.linked {
        let others: Vec<Attempt> = rows(
            tx,
            "SELECT payload FROM attempt WHERE id<>?1",
            [&attempt.id],
        )?;
        ensure!(
            !others
                .iter()
                .any(|other| other.linked.as_ref().is_some_and(|known| {
                    known.pull.repository_id == linked.pull.repository_id
                        && known.pull.number == linked.pull.number
                })),
            AkraWorkStoreError::Stale
        );
    }
    let mut row = attempt.clone();
    if let Some(throw) = &mut row.throw {
        throw.messages.clear();
    }
    tx.execute(
        "INSERT INTO attempt(id,work_id,payload) VALUES(?1,?2,?3)
         ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
        [&attempt.id, work_id, &payload(&row)?],
    )?;
    for message in messages(attempt) {
        write_message(tx, &attempt.id, message)?;
    }
    Ok(())
}

/// 닫힌 시도에는 그만하라는 메시지와 늦게 온 후보만 더한다. 있던 메시지의 보낸 표시는 채울 수 있다.
fn only_adds_to_closed(stored: &Attempt, next: &Attempt) -> bool {
    let mut unchanged = next.clone();
    unchanged.candidates.clone_from(&stored.candidates);
    if let (Some(throw), Some(stored)) = (&mut unchanged.throw, &stored.throw) {
        throw.messages.clone_from(&stored.messages);
    }
    unchanged == *stored
        && stored
            .candidates
            .iter()
            .all(|candidate| next.candidates.contains(candidate))
        && messages(next).iter().all(|message| {
            message.kind == MessageKind::Stop || has_message(stored, &message.request_id)
        })
}

fn write_message(tx: &Transaction<'_>, attempt_id: &str, message: &ThrowMessage) -> Result<()> {
    let stored: Option<(String, String)> = tx
        .query_row(
            "SELECT attempt_id,payload FROM message WHERE request_id=?1",
            [&message.request_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((owner, stored)) = stored {
        let stored: ThrowMessage = serde_json::from_str(&stored)?;
        ensure!(
            owner == attempt_id && stored.kind == message.kind && stored.text == message.text,
            "the request id belongs to another message"
        );
        ensure!(
            !(stored.not_sent && (!message.not_sent || message.sent.is_some()))
                && !(message.not_sent && (stored.sent.is_some() || message.sent.is_some())),
            AkraWorkStoreError::Stale
        );
        // 보낸 표시가 없는 사본은 보내기 전에 읽은 것이다.
        ensure!(
            stored.sent.is_none()
                || stored.sent == message.sent
                || stored
                    .sent
                    .as_ref()
                    .zip(message.sent.as_ref())
                    .is_some_and(|(old, new)| {
                        !old.service_time && new.service_time && old.message_id == new.message_id
                    }),
            AkraWorkStoreError::Stale
        );
    }
    tx.execute(
        "INSERT INTO message(request_id,attempt_id,payload) VALUES(?1,?2,?3)
         ON CONFLICT(request_id) DO UPDATE SET payload=excluded.payload",
        [&message.request_id, attempt_id, &payload(message)?],
    )?;
    Ok(())
}

fn write_receipt(tx: &Transaction<'_>, work_id: &str, receipt: &Receipt) -> Result<()> {
    let length = receipt.line.chars().count();
    ensure!(
        length <= RECEIPT_LINE_MAX_CHARS,
        "the receipt line has {length} characters, more than {RECEIPT_LINE_MAX_CHARS}"
    );
    let attempt = read_attempt(tx, &receipt.attempt_id)?
        .ok_or_else(|| anyhow!("the receipt has no attempt"))?;
    ensure!(
        attempt.work_id == work_id,
        "the receipt belongs to another work"
    );
    tx.execute(
        "INSERT INTO receipt(attempt_id,payload) VALUES(?1,?2)",
        [&receipt.attempt_id, &payload(receipt)?],
    )?;
    Ok(())
}

/// 줄의 번호가 말의 번호이다. 값 안의 번호는 읽지 않는다.
fn write_said(tx: &Transaction<'_>, said: &Said) -> Result<u64> {
    tx.execute(
        "INSERT INTO said(payload) VALUES(?1)",
        params![payload(said)?],
    )?;
    Ok(u64::try_from(tx.last_insert_rowid())?)
}

/// 장부에 적을 글이다. 적는 것은 모두 여기를 지나므로 비밀로 보이는 글을 여기서 거절한다.
fn payload(value: &impl Serialize) -> Result<String> {
    let value = serde_json::to_value(value)?;
    ensure!(!holds_secret(&value), AkraWorkStoreError::SecretInText);
    Ok(value.to_string())
}

fn holds_secret(value: &Value) -> bool {
    match value {
        Value::String(text) => !secret_spans(IssueTextField::Body, text).is_empty(),
        Value::Array(items) => items.iter().any(holds_secret),
        Value::Object(fields) => fields.values().any(holds_secret),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
