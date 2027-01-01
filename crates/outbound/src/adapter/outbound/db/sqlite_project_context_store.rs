//! 프로젝트의 맥락을 적는 Gateway 의 정본 장부이다 (plan 65-D1 §4, #4561). Akra 홈마다 파일 하나이다.
//! 값은 JSON 한 칸에 둔다. 찾고 지우는 데 쓰는 id 만 따로 칸을 둔다.
//! 파일이 없으면 꺼져 있고 비어 있다. 읽지 못하는 장부와 새 판의 장부는 오류이다: 꺼짐이나 빈 장부로 보지 않는다.
//! 어느 조각이 덮는지와 무엇을 빌려도 되는지는 부르는 쪽 (M4, M7) 이 정한다.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, ensure};
use rusqlite::{Params, Transaction, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError, ProjectContextStorePort, ProjectGeneration, StoreResult,
};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;
use crate::domain::project_context::rules::validate_piece;
use crate::domain::project_context::{
    ContextStatus, ForgottenProject, Lend, Piece, PieceRef, Project, ProjectPlace, ReadProgress,
};
use crate::private_sqlite::{self, DatabaseFiles, PrivateConnection, Synchronous};

use super::super::project_places::project_id as project_id_of;

const FILES: DatabaseFiles = DatabaseFiles::new(
    "context.sqlite",
    "context.sqlite-journal",
    "context.sqlite-wal",
    "context.sqlite-shm",
);
const SCHEMA_VERSION: i64 = 1;
/// 이름 순서이다. 장부의 표가 이것과 다르면 손상된 것으로 본다.
const TABLES: [&str; 5] = [
    "CREATE TABLE forgotten (project_id TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL)",
    "CREATE TABLE lends (attempt_id TEXT NOT NULL, project_id TEXT NOT NULL, piece_id TEXT NOT NULL, payload TEXT NOT NULL, PRIMARY KEY (attempt_id, project_id, piece_id))",
    "CREATE TABLE pieces (project_id TEXT NOT NULL, id TEXT NOT NULL, payload TEXT NOT NULL, PRIMARY KEY (project_id, id))",
    "CREATE TABLE projects (id TEXT PRIMARY KEY NOT NULL, payload TEXT NOT NULL)",
    "CREATE TABLE status (id INTEGER PRIMARY KEY CHECK (id = 1), payload TEXT NOT NULL)",
];

pub struct SqliteProjectContextStore {
    folder: PathBuf,
    /// 파일이 없는 동안 비어 있다.
    db: Mutex<Option<PrivateConnection>>,
}

impl SqliteProjectContextStore {
    /// 여기서는 열지 않는다. 파일은 처음 쓸 때 만든다.
    pub fn new(home: &Path) -> Self {
        Self {
            folder: home.join("context"),
            db: Mutex::new(None),
        }
    }

    /// 빈 홈을 확인한 뒤 다른 Gateway 가 먼저 쓴 설정이나 프로젝트가 있으면 손대지 않는다.
    pub fn enable_on_first_use(&self) -> StoreResult<()> {
        self.write(|tx| {
            let empty: bool = tx.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM status)
                    AND NOT EXISTS(SELECT 1 FROM projects)
                    AND NOT EXISTS(SELECT 1 FROM pieces)
                    AND NOT EXISTS(SELECT 1 FROM lends)
                    AND NOT EXISTS(SELECT 1 FROM forgotten)",
                [],
                |row| row.get(0),
            )?;
            if empty {
                write_status(
                    tx,
                    &ContextStatus {
                        enabled: true,
                        ..ContextStatus::default()
                    },
                )?;
            }
            Ok(())
        })
    }

    /// 파일이 없으면 만들지 않고 빈 값으로 답한다.
    fn read<T: Default>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> StoreResult<T> {
        let run = || {
            let mut db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
            if db.is_none() {
                *db = private_sqlite::open_existing(&self.folder, FILES, Synchronous::Full)?;
            }
            db.as_mut().map_or_else(
                || Ok(T::default()),
                |db| transact(db, TransactionBehavior::Deferred, operation),
            )
        };
        run().map_err(store_error)
    }

    fn write<T>(&self, operation: impl FnOnce(&Transaction<'_>) -> Result<T>) -> StoreResult<T> {
        let run = || {
            let mut db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
            let db = match &mut *db {
                Some(db) => db,
                missing => missing.insert(private_sqlite::open_or_create_strict(
                    &self.folder,
                    FILES,
                    Synchronous::Full,
                )?),
            };
            transact(db, TransactionBehavior::Immediate, operation)
        };
        run().map_err(store_error)
    }
}

impl ProjectContextStorePort for SqliteProjectContextStore {
    fn status(&self) -> StoreResult<ContextStatus> {
        self.read(read_status)
    }

    fn configure(
        &self,
        enabled: bool,
        locked_projects: &[String],
        claude_talks: bool,
    ) -> StoreResult<ContextStatus> {
        self.write(|tx| {
            for id in locked_projects {
                // 모르는 id 를 버리면 잠근 줄 아는 프로젝트가 열린다.
                let project = read_project(tx, id)?.ok_or(ProjectContextStoreError::Stale)?;
                let locked = Project {
                    locked: true,
                    ..project
                };
                update_project(tx, &locked)?;
            }
            let status = ContextStatus {
                enabled,
                claude_talks: enabled && claude_talks,
                ..read_status(tx)?
            };
            write_status(tx, &status)?;
            Ok(status)
        })
    }

    fn projects(&self) -> StoreResult<Vec<Project>> {
        self.read(|tx| rows(tx, "SELECT payload FROM projects ORDER BY rowid", []))
    }

    fn project(&self, id: &str) -> StoreResult<Option<Project>> {
        self.read(|tx| read_project(tx, id))
    }

    fn add_projects(&self, projects: &[Project]) -> StoreResult<()> {
        self.write(|tx| {
            for project in projects {
                tx.execute(
                    "INSERT OR IGNORE INTO projects(id,payload)
                     SELECT ?1,?2 WHERE ?1 NOT IN (SELECT project_id FROM forgotten)",
                    [&project.id, &payload(project)?],
                )?;
            }
            Ok(())
        })
    }

    /// 장부에 있는 프로젝트만 고친다. 새 프로젝트는 `add_projects` 로 넣는다.
    fn save_project(&self, project: &Project, expected_generation: u64) -> StoreResult<()> {
        self.write(|tx| {
            ensure!(
                project.generation == expected_generation,
                ProjectContextStoreError::Stale
            );
            let current = read_project(tx, &project.id)?;
            let current = current.filter(|it| it.generation == expected_generation);
            let places = current.ok_or(ProjectContextStoreError::Stale)?.places;
            let project = project.clone();
            update_project(tx, &Project { places, ..project })
        })
    }

    fn add_place(&self, project_id: &str, place: &ProjectPlace) -> StoreResult<()> {
        self.write(|tx| {
            let Some(mut project) = read_project(tx, project_id)? else {
                // 식별자를 만드는 동안 사람이 잊었다.
                let marker = "SELECT payload FROM forgotten WHERE project_id=?1";
                let forgotten = rows(tx, marker, [project_id])?.pop();
                return forgotten.map_or(Ok(()), |it| forget_repository(tx, &it, place));
            };
            if project.places.contains(place) || belongs_elsewhere(tx, &project, place)? {
                return Ok(());
            }
            let is_path_of_it = |own: &&mut ProjectPlace| {
                matches!((&**own, place), (ProjectPlace::Folder { path }, ProjectPlace::Repository { workspace, .. }) if path == workspace)
            };
            match project.places.iter_mut().find(is_path_of_it) {
                Some(own) => *own = place.clone(),
                None => project.places.push(place.clone()),
            }
            update_project(tx, &project)
        })
    }

    fn pieces(&self, allowed_projects: &[String]) -> StoreResult<Vec<Piece>> {
        self.read(|tx| {
            rows(
                tx,
                "SELECT payload FROM pieces
                 WHERE project_id IN (SELECT value FROM json_each(?1)) ORDER BY rowid",
                [serde_json::to_string(allowed_projects)?],
            )
        })
    }

    fn piece(&self, reference: &PieceRef) -> StoreResult<Option<Piece>> {
        self.read(|tx| read_piece(tx, reference))
    }

    fn save_piece(
        &self,
        piece: &Piece,
        covers: Option<&PieceRef>,
        expected_generation: u64,
    ) -> StoreResult<()> {
        self.write(|tx| write_piece(tx, piece, covers, expected_generation))
    }

    /// 빌림은 남는다: 틀린 조각을 지운 뒤에도 그것을 읽은 봇을 찾는다. 덮였던 앞 조각은 저절로 지금 것이 되지 않는다.
    fn delete_piece(&self, reference: &PieceRef, expected_generation: u64) -> StoreResult<()> {
        self.write(|tx| {
            ensure_generation(tx, &reference.project_id, expected_generation)?;
            tx.execute(
                "DELETE FROM pieces WHERE project_id=?1 AND id=?2",
                [&reference.project_id, &reference.piece_id],
            )?;
            rewrite(tx, "pieces")
        })
    }

    fn save_lends(&self, lends: &[Lend], generations: &[ProjectGeneration]) -> StoreResult<()> {
        self.write(|tx| write_lends(tx, lends, generations))
    }

    fn lends(&self, reference: &PieceRef) -> StoreResult<Vec<Lend>> {
        self.read(|tx| {
            rows(
                tx,
                "SELECT payload FROM lends WHERE project_id=?1 AND piece_id=?2 ORDER BY rowid",
                [&reference.project_id, &reference.piece_id],
            )
        })
    }

    fn attempt_lends(&self, attempt_ids: &[String]) -> StoreResult<Vec<Lend>> {
        self.read(|tx| {
            rows(
                tx,
                "SELECT payload FROM lends
                 WHERE attempt_id IN (SELECT value FROM json_each(?1)) ORDER BY rowid",
                [serde_json::to_string(attempt_ids)?],
            )
        })
    }

    fn forget(
        &self,
        project_id: &str,
        expected_generation: u64,
        source_ids: &[String],
    ) -> StoreResult<ForgottenProject> {
        self.write(|tx| write_forgotten(tx, project_id, expected_generation, source_ids))
    }

    fn forgotten(&self) -> StoreResult<Vec<ForgottenProject>> {
        self.read(|tx| rows(tx, "SELECT payload FROM forgotten ORDER BY rowid", []))
    }

    fn forget_talks(&self, project_id: &str, source_ids: &[String]) -> StoreResult<()> {
        self.write(|tx| {
            let query = "SELECT payload FROM forgotten WHERE project_id=?1";
            let marker: Option<ForgottenProject> = rows(tx, query, [project_id])?.pop();
            let Some(mut marker) = marker else {
                return Ok(());
            };
            let mut new = source_ids.to_vec();
            new.retain(|id| !marker.source_ids.contains(id));
            marker.source_ids.extend(new);
            tx.execute(
                "UPDATE forgotten SET payload=?2 WHERE project_id=?1",
                [project_id, &payload(&marker)?],
            )?;
            Ok(())
        })
    }

    fn save_progress(&self, progress: &ReadProgress) -> StoreResult<()> {
        self.write(|tx| {
            let status = ContextStatus {
                progress: *progress,
                ..read_status(tx)?
            };
            write_status(tx, &status)
        })
    }
}

/// 읽기와 쓰기 하나하나가 한 거래이다. 거절되면 아무것도 남지 않는다.
fn transact<T>(
    db: &mut PrivateConnection,
    behavior: TransactionBehavior,
    operation: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    let (connection, guard) = db.parts();
    guard.verify_identity()?;
    let tx = connection.transaction_with_behavior(behavior)?;
    // 0바이트 파일도 새 장부이다: 첫 생성이 표를 적기 전에 멈추면 이렇게 남는다.
    if schema_version(&tx)? == 0 && tables(&tx)?.is_empty() {
        tx.execute_batch(&TABLES.join(";"))?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    let version = schema_version(&tx)?;
    ensure!(
        version == SCHEMA_VERSION && tables(&tx)? == TABLES,
        "모르거나 손상된 맥락 장부입니다 (schema {version}) · 읽거나 바꾸지 않습니다"
    );
    let value = operation(&tx)?;
    // 바뀐 파일에 적은 것은 잃는다. 적었다고 답하기 전에 확인한다.
    guard.verify_identity()?;
    tx.commit()?;
    Ok(value)
}

fn store_error(error: anyhow::Error) -> ProjectContextStoreError {
    error
        .downcast()
        .unwrap_or_else(ProjectContextStoreError::Storage)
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

fn rows<T: DeserializeOwned>(
    tx: &Transaction<'_>,
    sql: &str,
    params: impl Params,
) -> Result<Vec<T>> {
    tx.prepare(sql)?
        .query_map(params, |row| row.get::<_, String>(0))?
        // serde 의 오류는 적힌 글을 옮길 수 있으므로 버린다.
        .map(|payload| {
            serde_json::from_str(&payload?).map_err(|_| anyhow!("맥락 장부의 값이 손상되었습니다"))
        })
        .collect()
}

fn read_status(tx: &Transaction<'_>) -> Result<ContextStatus> {
    Ok(rows(tx, "SELECT payload FROM status", [])?
        .pop()
        .unwrap_or_default())
}

fn write_status(tx: &Transaction<'_>, status: &ContextStatus) -> Result<()> {
    let mut status = serde_json::to_value(status)?;
    // 앞 판의 Gateway 는 모르는 칸이 있는 장부를 읽지 않는다. 동의한 사람의 장부에만 적는다.
    if let Some(fields) = status.as_object_mut()
        && fields.get("claudeTalks") == Some(&Value::Bool(false))
    {
        fields.remove("claudeTalks");
    }
    tx.execute(
        "INSERT OR REPLACE INTO status(id,payload) VALUES(1,?1)",
        [payload(&status)?],
    )?;
    Ok(())
}

fn read_project(tx: &Transaction<'_>, id: &str) -> Result<Option<Project>> {
    Ok(rows(tx, "SELECT payload FROM projects WHERE id=?1", [id])?.pop())
}

fn update_project(tx: &Transaction<'_>, project: &Project) -> Result<()> {
    tx.execute(
        "UPDATE projects SET payload=?2 WHERE id=?1",
        [&project.id, &payload(project)?],
    )?;
    Ok(())
}

/// 잊은 프로젝트는 줄이 없으므로 어느 세대의 쓰기도 받지 않는다.
fn ensure_generation(tx: &Transaction<'_>, project_id: &str, expected: u64) -> Result<()> {
    ensure!(
        read_project(tx, project_id)?.is_some_and(|project| project.generation == expected),
        ProjectContextStoreError::Stale
    );
    Ok(())
}

fn read_piece(tx: &Transaction<'_>, reference: &PieceRef) -> Result<Option<Piece>> {
    Ok(rows(
        tx,
        "SELECT payload FROM pieces WHERE project_id=?1 AND id=?2",
        [&reference.project_id, &reference.piece_id],
    )?
    .pop())
}

fn put_piece(tx: &Transaction<'_>, piece: &Piece) -> Result<()> {
    tx.execute(
        "INSERT INTO pieces(project_id,id,payload) VALUES(?1,?2,?3)
         ON CONFLICT(project_id,id) DO UPDATE SET payload=excluded.payload",
        [&piece.project_id, &piece.id, &payload(piece)?],
    )?;
    Ok(())
}

fn write_piece(
    tx: &Transaction<'_>,
    piece: &Piece,
    covers: Option<&PieceRef>,
    expected_generation: u64,
) -> Result<()> {
    validate_piece(piece)
        .map_err(|invalid| anyhow!("맥락 장부가 받지 않는 조각입니다 ({invalid:?})"))?;
    ensure_generation(tx, &piece.project_id, expected_generation)?;
    if let Some(covered) = covers {
        ensure!(
            covered.project_id == piece.project_id,
            "다른 프로젝트의 조각은 덮지 않습니다"
        );
        let old = read_piece(tx, covered)?
            .filter(|old| old.covered_by.is_none())
            .ok_or(ProjectContextStoreError::Stale)?;
        put_piece(
            tx,
            &Piece {
                covered_by: Some(piece.id.clone()),
                ..old
            },
        )?;
    }
    let stored = read_piece(
        tx,
        &PieceRef {
            piece_id: piece.id.clone(),
            project_id: piece.project_id.clone(),
        },
    )?;
    // 덮인 조각은 지난 기록이다. 덮이기 전에 읽은 사본이 지금 것으로 되돌리지 못한다.
    ensure!(
        piece.covered_by.is_none()
            && stored
                .as_ref()
                .is_none_or(|stored| stored.covered_by.is_none()),
        ProjectContextStoreError::Stale
    );
    put_piece(tx, piece)?;
    if stored.is_some() {
        rewrite(tx, "pieces")?;
    }
    Ok(())
}

fn write_lends(
    tx: &Transaction<'_>,
    lends: &[Lend],
    generations: &[ProjectGeneration],
) -> Result<()> {
    for known in generations {
        ensure_generation(tx, &known.project_id, known.generation)?;
    }
    for lend in lends {
        let reference = PieceRef {
            piece_id: lend.piece.piece_id.clone(),
            project_id: lend.piece.project_id.clone(),
        };
        let added = tx.execute(
            "INSERT OR IGNORE INTO lends(attempt_id,project_id,piece_id,payload)
             VALUES(?1,?2,?3,?4)",
            [
                &lend.attempt_id,
                &reference.project_id,
                &reference.piece_id,
                &payload(lend)?,
            ],
        )?;
        // 지운 조각의 글이 늦은 빌림으로 돌아오지 못한다.
        ensure!(
            generations
                .iter()
                .any(|known| known.project_id == reference.project_id)
                && (added == 0 || read_piece(tx, &reference)?.is_some()),
            ProjectContextStoreError::Stale
        );
    }
    Ok(())
}

/// 식별자 하나가 둘에 맞으면 잊은 쪽이 먼저이고 그다음은 잠긴 쪽이다. 그래서 잊은 식별자는 아무도 배우지 않고, 다른
/// 프로젝트가 아는 것은 잠긴 프로젝트만 배운다.
fn belongs_elsewhere(
    tx: &Transaction<'_>,
    project: &Project,
    place: &ProjectPlace,
) -> Result<bool> {
    let ProjectPlace::Repository { repository_id, .. } = place else {
        return Ok(false);
    };
    let id = project_id_of(&repository_id.0);
    let query = "SELECT payload FROM forgotten WHERE project_id=?1";
    if !rows::<ForgottenProject>(tx, query, [&id])?.is_empty() {
        return Ok(true);
    }
    let query = "SELECT payload FROM projects WHERE id<>?1";
    let others: Vec<Project> = rows(tx, query, [&project.id])?;
    let knows = |own: &ProjectPlace| matches!(own, ProjectPlace::Repository { repository_id: own, .. } if own == repository_id);
    let mut others = others.iter();
    Ok(!project.locked && others.any(|it| it.id == id || it.places.iter().any(knows)))
}

/// 잊은 뒤에 폴더를 옮긴 저장소는 식별자의 id 로만 다시 찾는다. 그 id 의 프로젝트가 따로 있으면 그것은 잊지 않는다.
fn forget_repository(
    tx: &Transaction<'_>,
    forgotten: &ForgottenProject,
    place: &ProjectPlace,
) -> Result<()> {
    if let ProjectPlace::Repository { repository_id, .. } = place {
        let same = ForgottenProject {
            project_id: project_id_of(&repository_id.0),
            ..forgotten.clone()
        };
        tx.execute(
            "INSERT OR IGNORE INTO forgotten(project_id,payload)
             SELECT ?1,?2 WHERE ?1 NOT IN (SELECT id FROM projects)",
            [&same.project_id, &payload(&same)?],
        )?;
    }
    Ok(())
}

fn write_forgotten(
    tx: &Transaction<'_>,
    project_id: &str,
    expected_generation: u64,
    source_ids: &[String],
) -> Result<ForgottenProject> {
    ensure_generation(tx, project_id, expected_generation)?;
    let forgotten = ForgottenProject {
        project_id: project_id.into(),
        generation: expected_generation
            .checked_add(1)
            .context("맥락 장부의 세대를 더 올릴 수 없습니다")?,
        source_ids: source_ids.to_vec(),
    };
    tx.execute(
        "INSERT INTO forgotten(project_id,payload) VALUES(?1,?2)",
        [project_id, &payload(&forgotten)?],
    )?;
    let project = read_project(tx, project_id)?;
    for place in project.into_iter().flat_map(|it| it.places) {
        forget_repository(tx, &forgotten, &place)?;
    }
    for (table, column) in [
        ("lends", "project_id"),
        ("pieces", "project_id"),
        ("projects", "id"),
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE {column}=?1"),
            [project_id],
        )?;
        rewrite(tx, table)?;
    }
    Ok(forgotten)
}

/// 지우거나 고친 뒤에 남은 줄을 새로 적는다. SQLite 가 쪽을 나누거나 합칠 때 옮긴 줄의 앞 사본이 남을 수 있고,
/// `secure_delete` 는 그것을 지우지 않는다. 표를 통째로 비우면 그 쪽은 모두 0 이 된다. 옮기는 표는 메모리에만 있다.
fn rewrite(tx: &Transaction<'_>, table: &str) -> Result<()> {
    Ok(tx.execute_batch(&format!(
        "CREATE TEMP TABLE kept AS SELECT * FROM {table} ORDER BY rowid;
         DELETE FROM {table};
         INSERT INTO {table} SELECT * FROM kept ORDER BY rowid;
         DROP TABLE kept;"
    ))?)
}

/// 장부에 적을 글이다. 적는 것은 모두 여기를 지나므로 비밀로 보이는 글을 여기서 거절한다.
fn payload(value: &impl Serialize) -> Result<String> {
    let value = serde_json::to_value(value)?;
    ensure!(
        !holds_secret(&value),
        ProjectContextStoreError::SecretInText
    );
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
