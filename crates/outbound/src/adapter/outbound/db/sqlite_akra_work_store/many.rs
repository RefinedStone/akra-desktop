//! 같은 원문에서 나온 일과 되물음을 한 시점에 읽고 한 거래로 쓴다 (#4642).
use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use super::*;
use crate::application::port::outbound::akra_work_store_port::{
    CommitResult, PendingPiece, StoreResult, WatchRecord, WorkBatch, WorkSnapshot,
};
use crate::domain::akra_work::share::{Limits, Place};
use crate::domain::akra_work::speech::{PartState, ProjectKey, SpeechPart, legacy_part};
use crate::domain::project_context::ForgottenProject;

pub(super) const VERSION: i64 = 2;
pub(super) const WITH_SOURCES: i64 = 3;
pub(super) const WITH_WATCH: i64 = 4;
pub(super) const WATCH: &str = "CREATE TABLE work_watch (work_id TEXT PRIMARY KEY NOT NULL REFERENCES work(id), payload TEXT NOT NULL)";
pub(super) const SOURCES: &str = "CREATE TABLE work_source (number INTEGER PRIMARY KEY REFERENCES said(number), payload TEXT NOT NULL)";
// 이름 순서로 첫 판의 표 뒤에 이어진다. 앞 버전의 데이터를 고쳐 쓰지 않는다.
pub(super) const TABLES: [&str; 4] = [
    "CREATE TABLE work_batch (digest TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL)",
    "CREATE TABLE work_listen (number INTEGER PRIMARY KEY REFERENCES said(number), used INTEGER NOT NULL CHECK (used BETWEEN 1 AND 4))",
    "CREATE TABLE work_part (number INTEGER NOT NULL REFERENCES said(number), ordinal INTEGER NOT NULL, payload TEXT NOT NULL, PRIMARY KEY (number,ordinal))",
    "CREATE TABLE work_piece (id TEXT PRIMARY KEY NOT NULL, digest TEXT NOT NULL, payload TEXT)",
];

/// V3 의 첫 쓰기와 함께 바꾼다. 그 쓰기가 실패하면 표와 판도 앞의 그대로이다.
pub(super) fn prepare(tx: &Transaction<'_>) -> Result<()> {
    if schema_version(tx)? == SCHEMA_VERSION {
        tx.execute_batch(&TABLES.join(";"))?;
        tx.pragma_update(None, "user_version", VERSION)?;
        ensure_known_schema(tx)?;
    }
    Ok(())
}

fn forgotten_watch(row: &WatchRecord, markers: &[ForgottenProject]) -> bool {
    let forgotten = |project: &ProjectKey| {
        markers.iter().any(|marker| {
            project.id == marker.project_id
                && project.generation.checked_add(1) == Some(marker.generation)
        })
    };
    forgotten(&row.watch.target().project)
        || row
            .watch
            .check()
            .sources
            .iter()
            .any(|source| forgotten(&source.project))
}

fn rewrite_watch_table(tx: &Transaction<'_>) -> Result<()> {
    // As in the context ledger, remove obsolete cell bytes which can survive
    // movement between SQLite pages despite secure_delete.
    tx.execute_batch(
        "CREATE TEMP TABLE kept_watch AS SELECT * FROM work_watch;
         DELETE FROM work_watch;
         INSERT INTO work_watch SELECT * FROM kept_watch;
         DROP TABLE kept_watch;",
    )?;
    Ok(())
}

impl SqliteAkraWorkStore {
    pub(super) fn purge_forgotten_watches(&self, tx: &Transaction<'_>, replay: bool) -> Result<()> {
        let Some(context) = &self.1 else {
            return Ok(());
        };
        if schema_version(tx)? < WITH_WATCH {
            return Ok(());
        }
        let watches = rows::<WatchRecord>(tx, "SELECT payload FROM work_watch", [])?;
        if watches.is_empty() && !replay {
            return Ok(());
        }
        // Lock order is work transaction -> committed context read. The context
        // transaction is never held while beginning a work transaction.
        let markers = context.forgotten()?;
        let mut removed = false;
        for row in watches.iter().filter(|row| forgotten_watch(row, &markers)) {
            removed |= tx.execute("DELETE FROM work_watch WHERE work_id=?1", [&row.work_id])? > 0;
        }
        // On explicit replay, also handle the case where an earlier poll
        // already removed the logical row. Routine reads need not rewrite.
        if removed || (replay && !markers.is_empty()) {
            rewrite_watch_table(tx)?;
        }
        Ok(())
    }
}

fn check_adoption(
    work: &Work,
    prior: Option<&WatchRecord>,
    next: &WatchRecord,
    update_work: bool,
) -> Result<()> {
    let Some(prior) = prior else {
        ensure!(
            next.adoption_version
                .is_none_or(|version| version == work.version),
            AkraWorkStoreError::Stale
        );
        return Ok(());
    };
    ensure!(
        prior.watch.target() == next.watch.target() && prior.watch.check() == next.watch.check(),
        AkraWorkStoreError::Stale
    );
    let migration = prior.adoption_version.is_none()
        && next.adoption_version == Some(work.version)
        && prior.follow_up.is_none()
        && next.follow_up.is_some()
        && update_work;
    ensure!(
        prior.adoption_version == next.adoption_version || migration,
        AkraWorkStoreError::Stale
    );
    Ok(())
}

/// The marker snapshot is read while the writer holds its work transaction.
/// A forget committed after that snapshot waits for this transaction and
/// replays the new marker, including any watch committed by this writer.
pub(super) fn set_watch_in(
    tx: &Transaction<'_>,
    work: &Work,
    expected: u64,
    next: Option<&WatchRecord>,
    update_work: bool,
    markers: &[ForgottenProject],
) -> Result<()> {
    if let Some(row) = next {
        ensure!(!forgotten_watch(row, markers), AkraWorkStoreError::Stale);
    }
    prepare(tx)?;
    if schema_version(tx)? == VERSION {
        tx.execute_batch(SOURCES)?;
        tx.pragma_update(None, "user_version", WITH_SOURCES)?;
    }
    if schema_version(tx)? == WITH_SOURCES {
        tx.execute_batch(WATCH)?;
        tx.pragma_update(None, "user_version", WITH_WATCH)?;
        ensure_known_schema(tx)?;
    }
    let old = rows::<WatchRecord>(
        tx,
        "SELECT payload FROM work_watch WHERE work_id=?1",
        [&work.id],
    )?
    .pop();
    ensure!(
        old.as_ref().map_or(0, |row| row.version) == expected,
        AkraWorkStoreError::Stale
    );
    if let Some(row) = next {
        check_adoption(work, old.as_ref(), row, update_work)?;
    }
    if update_work {
        write_work(tx, work)?;
    } else {
        ensure!(
            read_work(tx, &work.id)?.as_ref() == Some(work),
            AkraWorkStoreError::Stale
        );
    }
    if let Some(row) = next {
        ensure!(
            row.work_id == work.id && Some(row.version) == expected.checked_add(1),
            AkraWorkStoreError::Stale
        );
        tx.execute("INSERT INTO work_watch VALUES(?1,?2) ON CONFLICT(work_id) DO UPDATE SET payload=excluded.payload", params![&work.id, payload(row)?])?;
    } else if tx.execute("DELETE FROM work_watch WHERE work_id=?1", [&work.id])? > 0 {
        // A poll or revoke can win the race with context replay.
        rewrite_watch_table(tx)?;
    }
    Ok(())
}

impl ManyProjectStore for SqliteAkraWorkStore {
    fn watches(&self) -> StoreResult<Vec<WatchRecord>> {
        self.write(|tx| {
            self.purge_forgotten_watches(tx, false)?;
            if schema_version(tx)? < WITH_WATCH {
                return Ok(Vec::new());
            }
            rows(tx, "SELECT payload FROM work_watch ORDER BY work_id", [])
        })
    }

    fn watch_for_work(&self, work_id: &str) -> StoreResult<Option<WatchRecord>> {
        self.write(|tx| {
            if schema_version(tx)? < WITH_WATCH {
                return Ok(None);
            }
            let mut found = rows::<WatchRecord>(
                tx,
                "SELECT payload FROM work_watch WHERE work_id=?1",
                [work_id],
            )?;
            let Some(row) = found.pop() else {
                return Ok(None);
            };
            // The SQL key is unique; a mismatched serialized identity is
            // corruption, not an absent watch or an ordinary merge request.
            ensure!(
                found.is_empty() && row.work_id == work_id,
                AkraWorkStoreError::Stale
            );
            if let Some(context) = &self.1
                && forgotten_watch(&row, &context.forgotten()?)
            {
                tx.execute("DELETE FROM work_watch WHERE work_id=?1", [work_id])?;
                rewrite_watch_table(tx)?;
                return Ok(None);
            }
            Ok(Some(row))
        })
    }

    fn set_watch(
        &self,
        work: &Work,
        expected: u64,
        next: Option<&WatchRecord>,
        update_work: bool,
    ) -> StoreResult<()> {
        self.write(|tx| {
            // A late observer cannot recreate a forgotten generation, even if
            // its original row is already gone and it retries version zero.
            let markers = match (next, &self.1) {
                (Some(_), Some(context)) => context.forgotten()?,
                _ => Vec::new(),
            };
            set_watch_in(tx, work, expected, next, update_work, &markers)
        })
    }

    fn snapshot(&self, after: u64) -> StoreResult<WorkSnapshot> {
        self.read(|tx| {
            let mut view = conversation(tx, 0)?;
            view.parts = parts(tx, &view.said, &view.works)?;
            view.said.retain(|s| s.number > after);
            view.source_projects.retain(|number, _| *number > after);
            Ok(view)
        })
    }

    fn conversation(&self, after: u64) -> StoreResult<WorkSnapshot> {
        self.read(|tx| conversation(tx, after))
    }

    fn commit(&self, batch: &WorkBatch, limits: Limits) -> StoreResult<CommitResult> {
        self.write(|tx| {
            prepare(tx)?;
            let digest = (!batch.parts.is_empty())
                .then(|| batch_digest(batch))
                .transpose()?;
            if let Some(key) = &digest
                && let Some(prior) =
                    rows(tx, "SELECT payload FROM work_batch WHERE digest=?1", [key])?.pop()
            {
                return Ok(prior);
            }
            let result = commit(tx, batch, limits)?;
            if let Some(key) = digest {
                tx.execute(
                    "INSERT INTO work_batch VALUES(?1,?2)",
                    [&key, &payload(&result)?],
                )?;
            }
            Ok(result)
        })
    }

    fn reserve_listen(&self, numbers: &[u64]) -> StoreResult<bool> {
        if numbers.is_empty() {
            return Ok(false);
        }
        self.write(|tx| {
            prepare(tx)?;
            let numbers = numbers.iter().copied().collect::<BTreeSet<_>>();
            for number in &numbers {
                original(tx,*number)?;
                let used = tx.query_row("SELECT used FROM work_listen WHERE number=?1",[number],|row|row.get::<_,u8>(0)).optional()?;
                if used == Some(4) {
                    return Ok(false);
                }
            }
            for number in numbers {
                tx.execute("INSERT INTO work_listen VALUES(?1,1) ON CONFLICT(number) DO UPDATE SET used=used+1",[number])?;
            }
            Ok(true)
        })
    }

    fn pending_pieces(&self) -> StoreResult<Vec<PendingPiece>> {
        self.read(|tx| {
            if schema_version(tx)? == SCHEMA_VERSION {
                return Ok(vec![]);
            }
            tx.prepare(
                "SELECT id,payload FROM work_piece WHERE payload IS NOT NULL ORDER BY rowid",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
            .map(|row| {
                let (id, body) = row?;
                Ok(PendingPiece {
                    id,
                    request: serde_json::from_str(&body)?,
                })
            })
            .collect()
        })
    }

    fn finish_piece(&self, id: &str) -> StoreResult<()> {
        self.write(|tx| {
            if schema_version(tx)? >= VERSION {
                // 중복 방지에 쓰는 표지만 두고 맥락에 옮긴 글은 남기지 않는다.
                tx.execute("UPDATE work_piece SET payload=NULL WHERE id=?1", [id])?;
            }
            Ok(())
        })
    }
}

fn parts(tx: &Transaction<'_>, said: &[Said], works: &[Work]) -> Result<Vec<SpeechPart>> {
    let mut parts: Vec<SpeechPart> = if schema_version(tx)? >= VERSION {
        rows(
            tx,
            "SELECT payload FROM work_part ORDER BY number,ordinal",
            [],
        )?
    } else {
        vec![]
    };
    let split = parts.iter().map(|p| p.id.number).collect::<BTreeSet<_>>();
    let owners: BTreeMap<_, _> = works
        .iter()
        .filter_map(|work| Some((&work.id, work.project_id.as_ref()?)))
        .collect();
    let mut replies = BTreeMap::new();
    for answer in said.iter().filter(|s| s.who == Speaker::Akra) {
        for number in &answer.answers {
            replies.entry(*number).or_insert(answer);
        }
    }
    for s in said
        .iter()
        .filter(|s| s.who == Speaker::Me && !split.contains(&s.number))
    {
        let mut part = legacy_part(s, replies.get(&s.number).copied());
        // 고르거나 고쳐 맡길 때에는 원래 절의 새 판이 일을 갖는다. 같은 거래에서 쓴
        // 단추의 말은 이미 처리한 답이다. 그 뒤 다시 옮겨도 당시의 소속을 유지한다.
        if let Some(work) = &s.work_id
            && let Some(project) = owners.get(work)
            && s.project_id.as_ref() == Some(&project.id)
            && s.question_number.is_some()
        {
            part.project = Some((*project).clone());
            part.state = PartState::Answered;
            part.work_id = Some(work.clone());
        }
        parts.push(part);
    }
    parts.sort_unstable_by_key(|p| p.id);
    Ok(parts)
}

/// 시도마다 메시지 표 전체를 다시 읽지 않는다.
fn conversation(tx: &Transaction<'_>, after: u64) -> Result<WorkSnapshot> {
    Ok(WorkSnapshot {
        said: read_said(tx, after)?,
        source_projects: source_projects(tx, after)?,
        works: rows(tx, "SELECT payload FROM work ORDER BY rowid", [])?,
        attempts: attempts_with_messages(tx)?,
        parts: Vec::new(),
    })
}

fn attempts_with_messages(tx: &Transaction<'_>) -> Result<Vec<Attempt>> {
    let mut attempts: Vec<Attempt> = rows(tx, "SELECT payload FROM attempt ORDER BY rowid", [])?;
    let mut by_id: BTreeMap<_, _> = attempts
        .iter_mut()
        .filter_map(|a| a.throw.as_mut().map(|t| (a.id.as_str(), &mut t.messages)))
        .collect();
    let mut query = tx.prepare("SELECT attempt_id,payload FROM message ORDER BY rowid")?;
    let mut messages = query.query([])?;
    while let Some(row) = messages.next()? {
        let id = row.get::<_, String>(0)?;
        let target = by_id
            .get_mut(id.as_str())
            .ok_or_else(|| anyhow!("akra_work_message_without_throw"))?;
        target.push(serde_json::from_str(&row.get::<_, String>(1)?)?);
    }
    attempts.sort_by_key(|a| a.started_at);
    Ok(attempts)
}

/// 조각의 각 판은 한 번만 쓴다. 그 판을 쓴 요청 전체가 같아야 나중에도 앞의 결과를 준다.
/// 중복 확인을 위해 다른 장부의 원문과 결정 한 벌을 더 남기지 않는다.
fn batch_digest(batch: &WorkBatch) -> Result<String> {
    let pieces: Vec<_> = batch.pieces.iter().map(|p| (&p.id, &p.request)).collect();
    let mut bytes = serde_json::to_vec(&(
        &batch.works,
        &batch.attempts,
        &batch.receipts,
        &batch.parts,
        &batch.said,
        pieces,
    ))?;
    // 옛 거래를 재전송할 때의 키는 그대로이다. 새 출처의 세대가 다르면 같은 거래가 아니다.
    if !batch.source_projects.is_empty() {
        serde_json::to_writer(&mut bytes, &batch.source_projects)?;
    }
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn commit(tx: &Transaction<'_>, batch: &WorkBatch, limits: Limits) -> Result<CommitResult> {
    let mut result = CommitResult::default();
    let mut works = BTreeSet::new();
    for work in &batch.works {
        ensure!(works.insert(work.id.as_str()), AkraWorkStoreError::Stale);
        result.versions.push(write_work(tx, work)?);
    }
    for receipt in &batch.receipts {
        let known = read_attempt(tx, &receipt.attempt_id)?;
        ensure!(
            known.is_none_or(|a| !a.state.is_closed()),
            AkraWorkStoreError::AttemptClosed
        );
    }
    check_places(tx, &batch.attempts, limits)?;
    for attempt in &batch.attempts {
        ensure!(
            works.contains(attempt.work_id.as_str()),
            AkraWorkStoreError::Stale
        );
        write_attempt(tx, &attempt.work_id, attempt)?;
    }
    for receipt in &batch.receipts {
        let attempt = read_attempt(tx, &receipt.attempt_id)?.ok_or(AkraWorkStoreError::Stale)?;
        ensure!(
            works.contains(attempt.work_id.as_str()),
            AkraWorkStoreError::Stale
        );
        write_receipt(tx, &attempt.work_id, receipt)?;
    }
    let mut seen = BTreeSet::new();
    for part in &batch.parts {
        ensure!(seen.insert(part.id), AkraWorkStoreError::Stale);
        write_part(tx, part)?;
    }
    for said in &batch.said {
        let number = write_said(tx, said)?;
        if said.who == Speaker::Akra && !batch.source_projects.is_empty() {
            write_sources(tx, number, said, &batch.source_projects)?;
        }
        result.numbers.push(number);
    }
    for piece in &batch.pieces {
        reserve_piece(tx, piece)?;
    }
    Ok(result)
}

/// 새 답의 출처 세대를 처음 적는 거래에서만 표를 더한다. 기존 말과 출처는 다시 쓰지 않는다.
fn write_sources(
    tx: &Transaction<'_>,
    number: u64,
    said: &Said,
    projects: &BTreeSet<ProjectKey>,
) -> Result<()> {
    if schema_version(tx)? == VERSION {
        tx.execute_batch(SOURCES)?;
        tx.pragma_update(None, "user_version", WITH_SOURCES)?;
        ensure_known_schema(tx)?;
    }
    let ids: BTreeSet<_> = projects.iter().map(|project| &project.id).collect();
    ensure!(
        said.who == Speaker::Akra
            && ids.len() == projects.len()
            && said
                .read_pieces
                .iter()
                .all(|piece| ids.contains(&piece.project_id)),
        AkraWorkStoreError::Stale
    );
    tx.execute(
        "INSERT INTO work_source VALUES(?1,?2)",
        params![number, payload(projects)?],
    )?;
    Ok(())
}

fn source_projects(
    tx: &Transaction<'_>,
    after: u64,
) -> Result<BTreeMap<u64, BTreeSet<ProjectKey>>> {
    if schema_version(tx)? < WITH_SOURCES {
        return Ok(BTreeMap::new());
    }
    tx.prepare("SELECT number,payload FROM work_source WHERE number>?1")?
        .query_map([after], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))?
        .map(|row| {
            let (number, payload) = row?;
            Ok((number, serde_json::from_str(&payload)?))
        })
        .collect()
}

fn original(tx: &Transaction<'_>, number: u64) -> Result<Said> {
    let said: Option<Said> = rows(tx, "SELECT payload FROM said WHERE number=?1", [number])?.pop();
    Ok(said
        .filter(|s| s.who == Speaker::Me)
        .ok_or(AkraWorkStoreError::Stale)?)
}

fn write_part(tx: &Transaction<'_>, part: &SpeechPart) -> Result<()> {
    let id = part.id;
    let old: Option<SpeechPart> = rows(
        tx,
        "SELECT payload FROM work_part WHERE number=?1 AND ordinal=?2",
        params![id.number, id.order],
    )?
    .pop();
    let valid = match old {
        Some(old) => {
            old.version.checked_add(1) == Some(part.version)
                && part.text == old.text
                && part.occurrence == old.occurrence
        }
        None => {
            part.version == 1
                && id.order > 0
                && part.occurrence > 0
                && !part.text.trim().is_empty()
                && original(tx, id.number)?
                    .text
                    .match_indices(&part.text)
                    .nth((part.occurrence - 1) as usize)
                    .is_some()
        }
    };
    ensure!(valid, AkraWorkStoreError::Stale);
    if part.state == PartState::Assigned {
        let id = part.work_id.as_deref().ok_or(AkraWorkStoreError::Stale)?;
        let work = read_work(tx, id)?.ok_or(AkraWorkStoreError::Stale)?;
        ensure!(
            part.project.is_some() && part.project == work.project_id,
            AkraWorkStoreError::Stale
        );
    }
    tx.execute("INSERT INTO work_part VALUES(?1,?2,?3) ON CONFLICT(number,ordinal) DO UPDATE SET payload=excluded.payload",
        params![id.number,id.order,payload(part)?])?;
    Ok(())
}

fn reserve_piece(tx: &Transaction<'_>, piece: &PendingPiece) -> Result<()> {
    let body = payload(&piece.request)?;
    ensure!(
        !piece.id.is_empty() && !holds_secret(&Value::String(piece.id.clone())),
        AkraWorkStoreError::SecretInText
    );
    let digest = format!("{:x}", Sha256::digest(body.as_bytes()));
    tx.execute(
        "INSERT INTO work_piece VALUES(?1,?2,?3) ON CONFLICT(id) DO NOTHING",
        params![piece.id, digest, body],
    )?;
    let stored: String = tx.query_row(
        "SELECT digest FROM work_piece WHERE id=?1",
        [&piece.id],
        |row| row.get(0),
    )?;
    ensure!(stored == digest, AkraWorkStoreError::Stale);
    Ok(())
}

/// IMMEDIATE 거래 안에서만 부른다. 한꺼번에 끝나는 것까지 반영하되, 낮아진 상한은
/// 이미 도는 시도의 갱신이나 끝내기를 거절하지 않는다.
pub(super) fn check_places(
    tx: &Transaction<'_>,
    changes: &[Attempt],
    limits: Limits,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    ensure!(
        changes.iter().all(|a| seen.insert(&a.id)),
        AkraWorkStoreError::Stale
    );
    if !changes.iter().any(|a| Place::held_by(a).is_some()) {
        return Ok(());
    }
    let mut held = BTreeMap::new();
    for a in rows::<Attempt>(tx, "SELECT payload FROM attempt", [])? {
        if let Some(place) = Place::held_by(&a) {
            held.insert(a.id, place);
        }
    }
    let mut starts = BTreeSet::new();
    for a in changes {
        let before = held.remove(&a.id);
        if let Some(place) = Place::held_by(a) {
            if before != Some(place) {
                starts.insert(place);
            }
            held.insert(a.id.clone(), place);
        }
    }
    for place in starts {
        ensure!(
            held.values().filter(|p| **p == place).count() <= limits.for_place(place),
            AkraWorkStoreError::Full(place)
        );
    }
    Ok(())
}
