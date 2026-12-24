//! 작업 컨텍스트 장부의 SQLite 구현이다 (plan 22). 사용자당 파일 하나(`$AKRA_HOME/work-context/ledger.sqlite`)이다.
//!
//! 표는 서비스 종류와 범위 종류를 글자로만 저장한다. 새 외부 서비스나 새 범위(저장소, 작업, 파일 경로)를 더해도
//! 표를 바꾸지 않는다.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, params};

use crate::application::port::outbound::work_context_store_port::{
    ResourceVersionCheck, WORK_CONTEXT_SCOPE_EXCLUDE, WORK_CONTEXT_SCOPE_PATH,
    WORK_CONTEXT_SCOPE_PIN, WorkContextLink, WorkContextStorePort, preference_scope_kind,
};
use crate::domain::work_context::path_observation::{
    PathAssociation, PathObservationReport, PathObservationSkip,
};
use crate::domain::work_context::turn_delivery::TurnContextDelivery;
use crate::domain::work_context::{
    ContextManifest, ContextMetadataEdit, ContextPreference, ExternalResourceRef,
};

const DIRECTORY: &str = "work-context";
const FILE: &str = "ledger.sqlite";
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Manifests that no turn used and that one repository keeps. A manifest of a delivered turn always stays.
const RETAINED_UNUSED_MANIFESTS: i64 = 1000;
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS resources (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    url TEXT NOT NULL,
    title_hint TEXT,
    UNIQUE (kind, key)
);
CREATE TABLE IF NOT EXISTS links (
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    resource_id INTEGER NOT NULL REFERENCES resources (id),
    source TEXT NOT NULL,
    first_seen_at TEXT NOT NULL,
    PRIMARY KEY (scope_kind, scope_id, resource_id)
);
CREATE TABLE IF NOT EXISTS scan_markers (
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    marker TEXT NOT NULL,
    PRIMARY KEY (scope_kind, scope_id)
);
CREATE TABLE IF NOT EXISTS resource_versions (
    resource_id INTEGER PRIMARY KEY REFERENCES resources (id),
    version TEXT NOT NULL,
    checked_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS read_versions (
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    resource_id INTEGER NOT NULL REFERENCES resources (id),
    version TEXT NOT NULL,
    PRIMARY KEY (scope_kind, scope_id, resource_id)
);
CREATE TABLE IF NOT EXISTS context_manifests (
    repository TEXT NOT NULL,
    id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (repository, id)
);
CREATE TABLE IF NOT EXISTS context_turn_deliveries (
    proposal_id TEXT PRIMARY KEY,
    repository TEXT NOT NULL,
    manifest_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    turn_id TEXT,
    UNIQUE (repository, thread_id, turn_id),
    FOREIGN KEY (repository, manifest_id) REFERENCES context_manifests(repository,id)
);
CREATE TABLE IF NOT EXISTS ledger_migrations (
    name TEXT PRIMARY KEY
);
CREATE TABLE IF NOT EXISTS path_observations (
    repository TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY (repository, thread_id, turn_id)
);
";

const SEARCH_SCHEMA: &str = "
CREATE VIRTUAL TABLE IF NOT EXISTS resource_metadata_fts USING fts5(
    kind, key, title_hint, content='resources', content_rowid='id'
);
CREATE TRIGGER IF NOT EXISTS resource_metadata_insert AFTER INSERT ON resources BEGIN
    INSERT INTO resource_metadata_fts (rowid, kind, key, title_hint)
    VALUES (new.id, new.kind, new.key, new.title_hint);
END;
CREATE TRIGGER IF NOT EXISTS resource_metadata_update
AFTER UPDATE OF kind, key, title_hint ON resources
WHEN old.kind IS NOT new.kind OR old.key IS NOT new.key OR old.title_hint IS NOT new.title_hint
BEGIN
    INSERT INTO resource_metadata_fts (resource_metadata_fts, rowid, kind, key, title_hint)
    VALUES ('delete', old.id, old.kind, old.key, old.title_hint);
    INSERT INTO resource_metadata_fts (rowid, kind, key, title_hint)
    VALUES (new.id, new.kind, new.key, new.title_hint);
END;
CREATE TRIGGER IF NOT EXISTS resource_metadata_delete AFTER DELETE ON resources BEGIN
    INSERT INTO resource_metadata_fts (resource_metadata_fts, rowid, kind, key, title_hint)
    VALUES ('delete', old.id, old.kind, old.key, old.title_hint);
END;
INSERT INTO resource_metadata_fts (resource_metadata_fts) VALUES ('rebuild');
";

pub struct SqliteWorkContextStore {
    path: PathBuf,
    // 첫 요청에 연다. Gateway 가 장부를 쓰지 않으면 파일을 만들지 않는다.
    connection: Mutex<Option<Connection>>,
}

impl SqliteWorkContextStore {
    pub fn from_environment() -> Result<Self> {
        Ok(Self::at(
            crate::runtime_roots::akra_home()?
                .join(DIRECTORY)
                .join(FILE),
        ))
    }

    pub fn at(path: PathBuf) -> Self {
        Self {
            path,
            connection: Mutex::new(None),
        }
    }

    fn with_connection<T>(&self, work: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut guard = self
            .connection
            .lock()
            .map_err(|_| anyhow!("the work context ledger lock is poisoned"))?;
        if guard.is_none() {
            *guard = Some(open(&self.path)?);
        }
        let Some(connection) = guard.as_mut() else {
            return Err(anyhow!("the work context ledger did not open"));
        };
        work(connection)
    }
}

fn open(path: &Path) -> Result<Connection> {
    if let Some(directory) = path.parent() {
        crate::private_directory::ensure_private_directory(directory)?;
    }
    let mut connection =
        Connection::open(path).with_context(|| format!("failed to open `{}`", path.display()))?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection
        .execute_batch(SCHEMA)
        .context("failed to prepare the work context ledger")?;
    migrate_jira_identity(&mut connection)?;
    migrate_metadata_search(&mut connection)?;
    Ok(connection)
}

fn migrate_metadata_search(connection: &mut Connection) -> Result<()> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let applied = transaction.execute(
        "INSERT OR IGNORE INTO ledger_migrations (name) VALUES ('resource-metadata-fts-v1')",
        [],
    )?;
    if applied != 0 {
        transaction
            .execute_batch(SEARCH_SCHEMA)
            .context("failed to index work context metadata")?;
    }
    transaction.commit()?;
    Ok(())
}

fn migrate_jira_identity(connection: &mut Connection) -> Result<()> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let applied = transaction.execute(
        "INSERT OR IGNORE INTO ledger_migrations (name) VALUES ('jira-site-identity-v1')",
        [],
    )?;
    if applied != 0 {
        // Old keys collapsed ports and contexts. The first stored URL cannot identify the
        // installation for every linked thread. Recollect instead of guessing that mapping.
        // Keep legacy links because transcript pagination is capped. Their prefixed key
        // cannot be used for version lookup; recollection replaces only recovered links.
        transaction.execute_batch(
            "DELETE FROM scan_markers
             WHERE scope_kind = 'thread' AND scope_id IN (
                 SELECT l.scope_id FROM links l JOIN resources r ON r.id = l.resource_id
                 WHERE l.scope_kind = 'thread' AND r.kind = 'jira'
             );
             DELETE FROM read_versions
             WHERE resource_id IN (SELECT id FROM resources WHERE kind = 'jira');
             DELETE FROM resource_versions
             WHERE resource_id IN (SELECT id FROM resources WHERE kind = 'jira');
             UPDATE resources SET key = 'legacy:' || key WHERE kind = 'jira';",
        )?;
    }
    transaction.commit()?;
    Ok(())
}

impl WorkContextStorePort for SqliteWorkContextStore {
    fn reserve_turn_context(&self, repository: &str, delivery: &TurnContextDelivery) -> Result<()> {
        self.with_connection(|connection| {
            let inserted = connection.execute(
                "INSERT INTO context_turn_deliveries
                   (proposal_id, repository, manifest_id, thread_id, request_id)
                 SELECT ?1, repository, id, ?4, ?5 FROM context_manifests
                 WHERE repository=?2 AND id=?3",
                params![
                    delivery.proposal_id,
                    repository,
                    delivery.manifest_id,
                    delivery.thread_id,
                    delivery.request_id
                ],
            )?;
            anyhow::ensure!(inserted == 1, "original context manifest is unavailable");
            Ok(())
        })
    }

    fn accept_turn_context(
        &self,
        repository: &str,
        delivery: &TurnContextDelivery,
        turn_id: &str,
    ) -> Result<()> {
        self.with_connection(|connection| {
            let updated = connection.execute(
                "UPDATE context_turn_deliveries SET turn_id=?6
                 WHERE proposal_id=?1 AND repository=?2 AND manifest_id=?3 AND thread_id=?4
                 AND request_id=?5 AND turn_id IS NULL",
                params![
                    delivery.proposal_id,
                    repository,
                    delivery.manifest_id,
                    delivery.thread_id,
                    delivery.request_id,
                    turn_id
                ],
            )?;
            anyhow::ensure!(
                updated == 1,
                "context turn receipt was already resolved or lost"
            );
            Ok(())
        })
    }

    fn save_path_observation(
        &self,
        repository: &str,
        thread_id: &str,
        turn_id: &str,
        links: &[PathAssociation],
        skipped: &[PathObservationSkip],
    ) -> Result<()> {
        self.with_connection(|connection| {
            let tx =
                connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM path_observations
                 WHERE repository = ?1 AND thread_id = ?2 AND turn_id = ?3)",
                params![repository, thread_id, turn_id],
                |row| row.get::<_, bool>(0),
            )? {
                return Ok(());
            }
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let mut report = PathObservationReport {
                thread_id: thread_id.to_owned(),
                turn_id: turn_id.to_owned(),
                links: Vec::with_capacity(links.len()),
                skipped: skipped.to_vec(),
            };
            for link in links {
                let mut evidence = link.evidence.clone();
                let id = insert_link(
                    &tx,
                    WORK_CONTEXT_SCOPE_PATH,
                    &link.scope_id,
                    evidence.source.as_str(),
                    &link.resource,
                    &now,
                )?;
                evidence.document_version = tx
                    .query_row(
                        "SELECT version FROM resource_versions WHERE resource_id = ?1",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()?;
                report.links.push(evidence);
            }
            tx.execute(
                "INSERT INTO path_observations (repository, thread_id, turn_id, payload)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    repository,
                    thread_id,
                    turn_id,
                    serde_json::to_string(&report)?
                ],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    fn path_observation(
        &self,
        repository: &str,
        thread_id: &str,
        turn_id: &str,
    ) -> Result<Option<PathObservationReport>> {
        self.with_connection(|connection| {
            let payload: Option<String> = connection
                .query_row(
                    "SELECT payload FROM path_observations
                 WHERE repository = ?1 AND thread_id = ?2 AND turn_id = ?3",
                    params![repository, thread_id, turn_id],
                    |row| row.get(0),
                )
                .optional()?;
            payload
                .map(|json| serde_json::from_str(&json).map_err(Into::into))
                .transpose()
        })
    }

    fn save_manifest(&self, repository: &str, manifest: &ContextManifest) -> Result<()> {
        manifest.validate()?;
        let payload = serde_json::to_string(manifest)?;
        self.with_connection(|connection| {
            let tx =
                connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let existing: Option<String> = tx
                .query_row(
                    "SELECT payload FROM context_manifests WHERE repository=?1 AND id=?2",
                    params![repository, manifest.id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(existing) = existing {
                anyhow::ensure!(existing == payload, "stored manifest identity mismatch");
            } else {
                tx.execute(
                    "DELETE FROM context_manifests WHERE rowid IN (
                       SELECT m.rowid FROM context_manifests m
                       WHERE m.repository=?1 AND NOT EXISTS (
                         SELECT 1 FROM context_turn_deliveries d
                         WHERE d.repository=m.repository AND d.manifest_id=m.id)
                       ORDER BY m.rowid DESC LIMIT -1 OFFSET ?2)",
                    params![repository, RETAINED_UNUSED_MANIFESTS - 1],
                )?;
                tx.execute(
                    "INSERT INTO context_manifests (repository,id,payload) VALUES (?1,?2,?3)",
                    params![repository, manifest.id, payload],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    fn load_manifest(&self, repository: &str, id: &str) -> Result<Option<ContextManifest>> {
        self.with_connection(|connection| {
            let payload: Option<String> = connection
                .query_row(
                    "SELECT payload FROM context_manifests WHERE repository=?1 AND id=?2",
                    params![repository, id],
                    |row| row.get(0),
                )
                .optional()?;
            payload
                .map(|payload| {
                    anyhow::ensure!(
                        payload.len() <= 1024 * 1024 + 1024,
                        "stored manifest exceeds storage limit"
                    );
                    let manifest: ContextManifest = serde_json::from_str(&payload)?;
                    manifest.validate()?;
                    anyhow::ensure!(manifest.id == id, "stored manifest id mismatch");
                    Ok(manifest)
                })
                .transpose()
        })
    }

    fn set_repository_preference(
        &self,
        repository: &str,
        resource: &ExternalResourceRef,
        preference: ContextPreference,
    ) -> Result<()> {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        self.with_connection(|connection| {
            let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if let Some(kind) = preference_scope_kind(preference) {
                tx.execute("INSERT OR IGNORE INTO resources (kind,key,url,title_hint) VALUES (?1,?2,?3,?4)",
                    params![resource.kind, resource.key, resource.url, resource.title_hint])?;
                tx.execute("INSERT OR IGNORE INTO links (scope_kind,scope_id,resource_id,source,first_seen_at)
                    SELECT ?1,?2,id,'user',?5 FROM resources WHERE kind=?3 AND key=?4",
                    params![kind, repository, resource.kind, resource.key, now])?;
            }
            if preference == ContextPreference::Pin {
                // Pinning discovers this document explicitly. Resetting the preference does not erase discovery.
                tx.execute("INSERT OR IGNORE INTO links (scope_kind,scope_id,resource_id,source,first_seen_at)
                    SELECT 'repository',?1,id,'user',?4 FROM resources WHERE kind=?2 AND key=?3",
                    params![repository, resource.kind, resource.key, now])?;
            }
            tx.execute("DELETE FROM links WHERE scope_id=?1 AND scope_kind IN (?2,?3)
                AND scope_kind != ?4 AND resource_id IN (SELECT id FROM resources WHERE kind=?5 AND key=?6)",
                params![repository, WORK_CONTEXT_SCOPE_PIN, WORK_CONTEXT_SCOPE_EXCLUDE, preference_scope_kind(preference).unwrap_or(""), resource.kind, resource.key])?;
            tx.commit()?;
            Ok(())
        })
    }

    fn link_resources(
        &self,
        scope_kind: &str,
        scope_id: &str,
        source: &str,
        resources: &[ExternalResourceRef],
    ) -> Result<()> {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        self.with_connection(|connection| {
            let transaction = connection.transaction()?;
            for resource in resources {
                insert_link(&transaction, scope_kind, scope_id, source, resource, &now)?;
            }
            transaction.commit()?;
            Ok(())
        })
    }

    fn links(&self, scope_kind: &str, scope_id: &str) -> Result<Vec<WorkContextLink>> {
        self.query_links(scope_kind, scope_id, None)
    }

    fn search_links(
        &self,
        scope_kind: &str,
        scope_id: &str,
        repository: &str,
        query: &str,
    ) -> Result<Vec<WorkContextLink>> {
        let phrase = format!("\"{}\"", query.replace('"', "\"\""));
        self.query_links(scope_kind, scope_id, Some((&phrase, repository)))
    }

    fn edit_metadata(
        &self,
        scope_kind: &str,
        scope_id: &str,
        resource: &ExternalResourceRef,
        edit: ContextMetadataEdit,
    ) -> Result<()> {
        self.with_connection(|connection| {
            let tx =
                connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let resource_id = tx
                .query_row(
                    "SELECT r.id FROM links l JOIN resources r ON r.id = l.resource_id
                     WHERE l.scope_kind = ?1 AND l.scope_id = ?2 AND r.kind = ?3 AND r.key = ?4",
                    params![scope_kind, scope_id, resource.kind, resource.key],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?;
            match (resource_id, edit) {
                (Some(id), ContextMetadataEdit::Rename { title }) => {
                    tx.execute("UPDATE resources SET title_hint = ?1 WHERE id = ?2", params![title, id])?;
                }
                (Some(id), ContextMetadataEdit::Unlink) => {
                    tx.execute(
                        "DELETE FROM read_versions WHERE scope_kind = ?1 AND scope_id = ?2 AND resource_id = ?3",
                        params![scope_kind, scope_id, id],
                    )?;
                    tx.execute(
                        "DELETE FROM links WHERE scope_kind = ?1 AND scope_id = ?2 AND resource_id = ?3",
                        params![scope_kind, scope_id, id],
                    )?;
                    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM links WHERE resource_id = ?1)", [id], |row| row.get::<_, bool>(0))? {
                        tx.execute("DELETE FROM read_versions WHERE resource_id = ?1", [id])?;
                        tx.execute("DELETE FROM resource_versions WHERE resource_id = ?1", [id])?;
                        tx.execute("DELETE FROM resources WHERE id = ?1", [id])?;
                    }
                }
                (None, ContextMetadataEdit::Rename { .. }) => anyhow::bail!("the scope has no such document"),
                (None, ContextMetadataEdit::Unlink) => {}
            }
            tx.commit()?;
            Ok(())
        })
    }

    fn scan_marker(&self, scope_kind: &str, scope_id: &str) -> Result<Option<String>> {
        self.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT marker FROM scan_markers WHERE scope_kind = ?1 AND scope_id = ?2",
                    params![scope_kind, scope_id],
                    |row| row.get(0),
                )
                .optional()
                .context("failed to read the work context scan marker")
        })
    }

    fn set_scan_marker(&self, scope_kind: &str, scope_id: &str, marker: &str) -> Result<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO scan_markers (scope_kind, scope_id, marker) VALUES (?1, ?2, ?3)
                 ON CONFLICT (scope_kind, scope_id) DO UPDATE SET marker = excluded.marker",
                params![scope_kind, scope_id, marker],
            )?;
            Ok(())
        })
    }

    fn record_resource_version(
        &self,
        resource: &ExternalResourceRef,
        check: &ResourceVersionCheck,
    ) -> Result<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO resource_versions (resource_id, version, checked_at)
                 SELECT id, ?3, ?4 FROM resources WHERE kind = ?1 AND key = ?2
                 ON CONFLICT (resource_id) DO UPDATE SET
                     version = excluded.version, checked_at = excluded.checked_at",
                params![resource.kind, resource.key, check.version, check.checked_at],
            )?;
            Ok(())
        })
    }

    fn set_read_version(
        &self,
        scope_kind: &str,
        scope_id: &str,
        resource: &ExternalResourceRef,
        version: &str,
        replace: bool,
    ) -> Result<()> {
        // 처음 확인은 기준만 정한다. 이미 읽은 버전이 있으면 그대로 둔다.
        let on_conflict = if replace {
            "DO UPDATE SET version = excluded.version"
        } else {
            "DO NOTHING"
        };
        self.with_connection(|connection| {
            connection.execute(
                &format!(
                    "INSERT INTO read_versions (scope_kind, scope_id, resource_id, version)
                     SELECT ?1, ?2, r.id, ?5 FROM links l JOIN resources r ON l.resource_id = r.id
                     WHERE l.scope_kind = ?1 AND l.scope_id = ?2 AND r.kind = ?3 AND r.key = ?4
                     ON CONFLICT (scope_kind, scope_id, resource_id) {on_conflict}"
                ),
                params![scope_kind, scope_id, resource.kind, resource.key, version],
            )?;
            Ok(())
        })
    }
}

impl SqliteWorkContextStore {
    fn query_links(
        &self,
        scope_kind: &str,
        scope_id: &str,
        search: Option<(&str, &str)>,
    ) -> Result<Vec<WorkContextLink>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare_cached(
                "SELECT r.kind, r.key, r.url, r.title_hint, l.source, l.first_seen_at,
                        v.version, v.checked_at, rv.version
                 FROM links l JOIN resources r ON r.id = l.resource_id
                 LEFT JOIN resource_versions v ON v.resource_id = l.resource_id
                 LEFT JOIN read_versions rv ON rv.resource_id = l.resource_id
                      AND rv.scope_kind = l.scope_kind AND rv.scope_id = l.scope_id
                 WHERE l.scope_kind = ?1 AND l.scope_id = ?2
                   AND (?3 IS NULL OR EXISTS (
                       SELECT 1 FROM resource_metadata_fts
                       WHERE rowid = r.id AND resource_metadata_fts MATCH ?3
                   ) OR EXISTS (
                       SELECT 1 FROM links pin WHERE pin.scope_kind = ?4
                         AND pin.scope_id = ?5 AND pin.resource_id = r.id
                   ))
                 ORDER BY l.rowid",
            )?;
            let (phrase, repository) = search.unzip();
            let rows = statement.query_map(
                params![
                    scope_kind,
                    scope_id,
                    phrase,
                    WORK_CONTEXT_SCOPE_PIN,
                    repository
                ],
                |row| {
                    Ok(WorkContextLink {
                        resource: ExternalResourceRef {
                            kind: row.get(0)?,
                            key: row.get(1)?,
                            url: row.get(2)?,
                            title_hint: row.get(3)?,
                        },
                        source: row.get(4)?,
                        first_seen_at: row.get(5)?,
                        checked_version: version_check(row.get(6)?, row.get(7)?),
                        read_version: row.get(8)?,
                    })
                },
            )?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .context("failed to read work context links")
        })
    }
}

fn insert_link(
    transaction: &rusqlite::Transaction<'_>,
    scope_kind: &str,
    scope_id: &str,
    source: &str,
    resource: &ExternalResourceRef,
    now: &str,
) -> Result<i64> {
    transaction.execute(
        "INSERT INTO resources (kind, key, url, title_hint) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (kind, key) DO UPDATE SET
             title_hint = COALESCE(resources.title_hint, excluded.title_hint)",
        params![
            resource.kind,
            resource.key,
            resource.url,
            resource.title_hint
        ],
    )?;
    let resource_id: i64 = transaction.query_row(
        "SELECT id FROM resources WHERE kind = ?1 AND key = ?2",
        params![resource.kind, resource.key],
        |row| row.get(0),
    )?;
    transaction.execute(
        "INSERT OR IGNORE INTO links (scope_kind, scope_id, resource_id, source, first_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![scope_kind, scope_id, resource_id, source, now],
    )?;
    if resource.kind == "jira"
        && crate::domain::work_context::jira_resource_site(resource).is_some()
    {
        transaction.execute(
            "DELETE FROM links WHERE scope_kind = ?1 AND scope_id = ?2
             AND resource_id IN (
                 SELECT id FROM resources
                 WHERE kind = 'jira' AND key LIKE 'legacy:%' AND url = ?3
             )",
            params![scope_kind, scope_id, resource.url],
        )?;
    }
    Ok(resource_id)
}

/// 버전과 확인 시각은 같은 줄에 함께 있다. 줄이 없으면 둘 다 없다.
fn version_check(
    version: Option<String>,
    checked_at: Option<String>,
) -> Option<ResourceVersionCheck> {
    Some(ResourceVersionCheck {
        version: version?,
        checked_at: checked_at?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::work_context_store_port::WORK_CONTEXT_SCOPE_REPOSITORY;

    fn store(label: &str) -> (SqliteWorkContextStore, PathBuf) {
        let directory = crate::test_utils::platform_safe_temp_dir()
            .join(format!("akra-work-context-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        (SqliteWorkContextStore::at(directory.join(FILE)), directory)
    }

    fn resource(kind: &str, key: &str, title: Option<&str>) -> ExternalResourceRef {
        ExternalResourceRef {
            kind: kind.to_string(),
            key: key.to_string(),
            url: format!("https://example.test/{key}"),
            title_hint: title.map(str::to_string),
        }
    }

    #[test]
    fn metadata_search_migrates_renames_and_unlinks_in_scope() {
        let (store, directory) = store("fts-migration");
        std::fs::create_dir_all(&directory).unwrap();
        let legacy = Connection::open(directory.join(FILE)).unwrap();
        legacy.execute_batch(SCHEMA).unwrap();
        legacy
            .execute_batch(
                "INSERT INTO resources VALUES (1, 'github', 'org/repo#1', 'https://example.test/1', '장애 대응');
                 INSERT INTO links VALUES ('repository', 'repo-a', 1, 'user', 'first');",
            )
            .unwrap();
        drop(legacy);
        let document = resource("github", "org/repo#1", None);
        let match_in = |repo, query| {
            store
                .search_links(WORK_CONTEXT_SCOPE_REPOSITORY, repo, repo, query)
                .unwrap()
        };
        assert_eq!(match_in("repo-a", "장애 대응").len(), 1);
        assert_eq!(match_in("repo-a", "org/repo#1").len(), 1);
        assert!(match_in("repo-a", "장애\" OR \"대응").is_empty());
        assert!(match_in("repo-b", "장애 대응").is_empty());
        assert!(
            store
                .edit_metadata(
                    WORK_CONTEXT_SCOPE_REPOSITORY,
                    "repo-b",
                    &document,
                    ContextMetadataEdit::Rename {
                        title: "wrong repository".into()
                    },
                )
                .is_err()
        );
        store
            .edit_metadata(
                WORK_CONTEXT_SCOPE_REPOSITORY,
                "repo-a",
                &document,
                ContextMetadataEdit::Rename {
                    title: "운영 회의".into(),
                },
            )
            .unwrap();
        assert!(match_in("repo-a", "장애 대응").is_empty());
        assert_eq!(match_in("repo-a", "운영 회의").len(), 1);
        store
            .link_resources(
                WORK_CONTEXT_SCOPE_REPOSITORY,
                "repo-b",
                "tool",
                std::slice::from_ref(&document),
            )
            .unwrap();
        for repo in ["repo-a", "repo-b"] {
            store
                .edit_metadata(
                    WORK_CONTEXT_SCOPE_REPOSITORY,
                    repo,
                    &document,
                    ContextMetadataEdit::Unlink,
                )
                .unwrap();
            assert!(match_in(repo, "운영 회의").is_empty());
            if repo == "repo-a" {
                assert_eq!(match_in("repo-b", "운영 회의").len(), 1);
            }
        }
        store.with_connection(|connection| {
            let indexed: i64 = connection.query_row(
                "SELECT count(*) FROM resource_metadata_fts WHERE resource_metadata_fts MATCH '운영'",
                [], |row| row.get(0),
            )?;
            assert_eq!(indexed, 0);
            Ok(())
        }).unwrap();
        drop(store);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn manifest_versions_remain_immutable_after_reopen() {
        use crate::domain::work_context::ContextManifestEntry;
        let (store, directory) = store("immutable-manifests");
        let entry = |version: &str| ContextManifestEntry {
            kind: "github".into(),
            key: "owner/repo#1".into(),
            selected: true,
            reason: "task_link".into(),
            observed_version: Some(version.into()),
        };
        let first = ContextManifest::capture("scope".into(), vec![entry("v1")]).unwrap();
        let second = ContextManifest::capture("scope".into(), vec![entry("v2")]).unwrap();
        assert!(second.clone().compare(Some(&first)).unwrap().changed);
        store.save_manifest("repo-a", &first).unwrap();
        store.save_manifest("repo-a", &second).unwrap();
        store.save_manifest("repo-a", &first).unwrap();
        drop(store);
        let reopened = SqliteWorkContextStore::at(directory.join(FILE));
        assert_eq!(
            reopened.load_manifest("repo-a", &first.id).unwrap(),
            Some(first.clone())
        );
        assert_eq!(reopened.load_manifest("repo-b", &first.id).unwrap(), None);
        assert_eq!(
            reopened.load_manifest("repo-a", &second.id).unwrap(),
            Some(second)
        );
        let mut tampered = first;
        tampered.entries[0].selected = false;
        assert!(reopened.save_manifest("repo-a", &tampered).is_err());
        drop(reopened);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_full_manifest_history_drops_the_oldest_one_that_no_turn_used() {
        use crate::domain::work_context::ContextManifestEntry;
        let (store, directory) = store("manifest-retention");
        let manifest = |version: i64| {
            ContextManifest::capture(
                "scope".into(),
                vec![ContextManifestEntry {
                    kind: "github".into(),
                    key: "owner/repo#1".into(),
                    selected: true,
                    reason: "task_link".into(),
                    observed_version: Some(version.to_string()),
                }],
            )
            .unwrap()
        };
        store.save_manifest("repo-a", &manifest(0)).unwrap();
        store.save_manifest("repo-a", &manifest(1)).unwrap();
        store
            .reserve_turn_context(
                "repo-a",
                &TurnContextDelivery {
                    proposal_id: "proposal".into(),
                    manifest_id: manifest(0).id,
                    thread_id: "thread".into(),
                    request_id: "request".into(),
                },
            )
            .unwrap();
        store
            .with_connection(|connection| {
                connection.execute(
                    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                     INSERT INTO context_manifests SELECT 'repo-a', 'filler-' || i, '{}' FROM n",
                    [RETAINED_UNUSED_MANIFESTS - 1],
                )?;
                Ok(())
            })
            .unwrap();

        let newest = manifest(2);
        store.save_manifest("repo-a", &newest).unwrap();
        assert_eq!(
            store.load_manifest("repo-a", &newest.id).unwrap(),
            Some(newest)
        );
        assert_eq!(
            store.load_manifest("repo-a", &manifest(0).id).unwrap(),
            Some(manifest(0)),
            "a turn used this manifest"
        );
        assert_eq!(
            store.load_manifest("repo-a", &manifest(1).id).unwrap(),
            None
        );
        drop(store);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn legacy_jira_migration_recollects_once_and_preserves_non_jira_state() {
        let check = |version: &str, checked_at: &str| ResourceVersionCheck {
            version: version.to_string(),
            checked_at: checked_at.to_string(),
        };
        let (store, directory) = store("jira-migration");
        crate::private_directory::ensure_private_directory(&directory).unwrap();
        let connection = Connection::open(&store.path).unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection.execute_batch(
            "INSERT INTO resources VALUES
                 (1, 'jira', 'jira.example/ABC-1', 'https://jira.example/one/browse/ABC-1', 'ABC-1'),
                 (2, 'github', 'a/b#1', 'https://github.com/a/b/pull/1', 'PR');
             INSERT INTO links VALUES
                 ('thread', 'one', 1, 'user', 'first'),
                 ('thread', 'two', 1, 'assistant', 'second'),
                 ('thread', 'one', 2, 'user', 'github-first'),
                 ('thread', 'github-only', 2, 'user', 'third');
             INSERT INTO scan_markers VALUES
                 ('thread', 'one', 'old-one'), ('thread', 'two', 'old-two'),
                 ('thread', 'github-only', 'keep'), ('repository', 'one', 'keep-repo');
             INSERT INTO resource_versions VALUES (1, 'jira-v1', 'old'), (2, 'github-v1', 'checked');
             INSERT INTO read_versions VALUES
                 ('thread', 'one', 1, 'jira-v1'), ('thread', 'one', 2, 'github-read');",
        ).unwrap();
        drop(connection);

        let links = store.links("thread", "one").unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].resource.key, "legacy:jira.example/ABC-1");
        assert!(crate::domain::work_context::jira_resource_site(&links[0].resource).is_none());
        assert_eq!(links[1].resource.kind, "github");
        assert_eq!(links[1].source, "user");
        assert_eq!(links[1].first_seen_at, "github-first");
        assert_eq!(
            links[1].checked_version,
            Some(check("github-v1", "checked"))
        );
        assert_eq!(links[1].read_version.as_deref(), Some("github-read"));
        assert_eq!(
            store.links("thread", "two").unwrap()[0].resource.key,
            "legacy:jira.example/ABC-1"
        );
        assert_eq!(store.scan_marker("thread", "one").unwrap(), None);
        assert_eq!(store.scan_marker("thread", "two").unwrap(), None);
        assert_eq!(
            store
                .scan_marker("thread", "github-only")
                .unwrap()
                .as_deref(),
            Some("keep")
        );
        assert_eq!(
            store.scan_marker("repository", "one").unwrap().as_deref(),
            Some("keep-repo")
        );
        store
            .with_connection(|connection| {
                for (table, expected) in [
                    ("resources", 2),
                    ("resource_versions", 1),
                    ("read_versions", 1),
                ] {
                    let count: i64 = connection.query_row(
                        &format!("SELECT COUNT(*) FROM {table}"),
                        [],
                        |row| row.get(0),
                    )?;
                    assert_eq!(count, expected, "{table}");
                }
                Ok(())
            })
            .unwrap();

        let resources = crate::domain::work_context::extract_external_resources(
            "https://jira.example/one/browse/ABC-1 https://jira.example:8443/two/browse/ABC-1",
            &crate::domain::work_context::external_resource_recognizers(),
        );
        store
            .link_resources("thread", "one", "user", &resources)
            .unwrap();
        store
            .record_resource_version(&resources[0], &check("new", "now"))
            .unwrap();
        store
            .set_read_version("thread", "one", &resources[0], "read", false)
            .unwrap();
        store
            .set_scan_marker("thread", "one", "new-marker")
            .unwrap();
        let expected = store.links("thread", "one").unwrap();
        assert_eq!(expected.len(), 3);
        assert!(
            expected
                .iter()
                .all(|link| !link.resource.key.starts_with("legacy:"))
        );
        drop(store);

        let reopened = SqliteWorkContextStore::at(directory.join(FILE));
        assert_eq!(reopened.links("thread", "one").unwrap(), expected);
        assert_eq!(
            reopened.scan_marker("thread", "one").unwrap().as_deref(),
            Some("new-marker")
        );
        drop(reopened);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn an_existing_thread_ledger_keeps_its_tables_and_scopes_after_search_migration() {
        let (store, directory) = store("scope-upgrade");
        crate::private_directory::ensure_private_directory(&directory).unwrap();
        let connection = Connection::open(&store.path).unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO ledger_migrations VALUES ('jira-site-identity-v1');
                 INSERT INTO resources VALUES (1, 'github', 'a/b#1', 'https://github.com/a/b/pull/1', 'PR');
                 INSERT INTO links VALUES ('thread', 't1', 1, 'user', 'old');
                 INSERT INTO scan_markers VALUES ('thread', 't1', 'item-9');
                 INSERT INTO resource_versions VALUES (1, 'v1', 'checked');
                 INSERT INTO read_versions VALUES ('thread', 't1', 1, 'v0');",
            )
            .unwrap();
        let schema = |connection: &Connection| -> Vec<String> {
            let mut statement = connection
                .prepare("SELECT sql FROM sqlite_master WHERE name NOT GLOB 'resource_metadata_*' ORDER BY name")
                .unwrap();
            statement
                .query_map([], |row| row.get::<_, Option<String>>(0))
                .unwrap()
                .map(|sql| sql.unwrap().unwrap_or_default())
                .collect()
        };
        let before = schema(&connection);
        drop(connection);
        let thread_before = store.links("thread", "t1").unwrap();
        assert_eq!(thread_before[0].read_version.as_deref(), Some("v0"));

        let document = resource("github", "a/b#1", None);
        let task_scope = r#"["repo-1","T-1"]"#;
        store
            .link_resources("task", task_scope, "agent", std::slice::from_ref(&document))
            .unwrap();
        store
            .set_read_version("task", task_scope, &document, "v1", false)
            .unwrap();
        store
            .link_resources(
                "repository",
                "repo-1",
                "user",
                std::slice::from_ref(&document),
            )
            .unwrap();

        let task = store.links("task", task_scope).unwrap();
        assert_eq!(task.len(), 1);
        assert_eq!(task[0].source, "agent");
        assert_eq!(task[0].read_version.as_deref(), Some("v1"));
        assert_eq!(task[0].checked_version, thread_before[0].checked_version);
        assert_eq!(
            store.links("repository", "repo-1").unwrap()[0].read_version,
            None
        );
        assert!(store.links("path", task_scope).unwrap().is_empty());
        assert_eq!(store.links("thread", "t1").unwrap(), thread_before);
        drop(store);

        let reopened = SqliteWorkContextStore::at(directory.join(FILE));
        assert_eq!(reopened.links("task", task_scope).unwrap(), task);
        assert_eq!(
            reopened.scan_marker("thread", "t1").unwrap().as_deref(),
            Some("item-9")
        );
        reopened
            .with_connection(|connection| {
                assert_eq!(schema(connection), before);
                Ok(())
            })
            .unwrap();
        drop(reopened);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn links_keep_first_seen_order_source_and_scope() {
        let (store, directory) = store("links");
        store
            .link_resources(
                "thread",
                "t1",
                "user",
                &[resource("jira", "a/K-1", Some("K-1"))],
            )
            .unwrap();
        store
            .link_resources(
                "thread",
                "t1",
                "agent",
                &[
                    resource("jira", "a/K-1", Some("other")),
                    resource("notion", "abc", None),
                ],
            )
            .unwrap();
        store
            .link_resources(
                "thread",
                "t2",
                "tool",
                &[resource("notion", "abc", Some("Spec"))],
            )
            .unwrap();

        let first = store.links("thread", "t1").unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].resource.key, "a/K-1");
        assert_eq!(first[0].source, "user");
        assert_eq!(first[0].resource.title_hint.as_deref(), Some("K-1"));
        assert_eq!(first[1].resource.kind, "notion");
        // 같은 문서는 한 줄이다. 나중에 알게 된 제목은 빈 제목만 채운다.
        let second = store.links("thread", "t2").unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].resource.title_hint.as_deref(), Some("Spec"));
        assert!(store.links("path", "t1").unwrap().is_empty());
        drop(store);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn context_repository_preferences_are_atomic_and_survive_reopen() {
        let (store, directory) = store("context-preferences");
        let document = resource("github", "a/b#3", None);
        store
            .set_repository_preference("repo-a", &document, ContextPreference::Pin)
            .unwrap();
        store
            .set_repository_preference("repo-b", &document, ContextPreference::Exclude)
            .unwrap();
        drop(store);
        let reopened = SqliteWorkContextStore::at(directory.join(FILE));
        assert_eq!(
            reopened
                .links(WORK_CONTEXT_SCOPE_PIN, "repo-a")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(reopened.links("repository", "repo-a").unwrap().len(), 1);
        assert_eq!(
            reopened
                .links(WORK_CONTEXT_SCOPE_EXCLUDE, "repo-b")
                .unwrap()
                .len(),
            1
        );
        reopened
            .set_repository_preference("repo-a", &document, ContextPreference::Exclude)
            .unwrap();
        assert!(
            reopened
                .links(WORK_CONTEXT_SCOPE_PIN, "repo-a")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            reopened
                .links(WORK_CONTEXT_SCOPE_EXCLUDE, "repo-a")
                .unwrap()
                .len(),
            1
        );
        reopened
            .set_repository_preference("repo-a", &document, ContextPreference::Automatic)
            .unwrap();
        assert!(
            reopened
                .links(WORK_CONTEXT_SCOPE_EXCLUDE, "repo-a")
                .unwrap()
                .is_empty()
        );
        assert_eq!(reopened.links("repository", "repo-a").unwrap().len(), 1);
        assert_eq!(
            reopened
                .links(WORK_CONTEXT_SCOPE_EXCLUDE, "repo-b")
                .unwrap()
                .len(),
            1
        );
        drop(reopened);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn versions_are_per_document_and_read_versions_are_per_scope() {
        // plan 22 stage 2: the checked version belongs to the document; each scope keeps what it has read.
        let (store, directory) = store("versions");
        let document = resource("github", "a/b#2", None);
        for scope in ["t1", "t2"] {
            store
                .link_resources("thread", scope, "user", std::slice::from_ref(&document))
                .unwrap();
        }
        let untouched = store.links("thread", "t1").unwrap();
        assert_eq!(untouched[0].checked_version, None);
        assert_eq!(untouched[0].read_version, None);

        let check = |version: &str, checked_at: &str| ResourceVersionCheck {
            version: version.to_string(),
            checked_at: checked_at.to_string(),
        };
        store
            .record_resource_version(&document, &check("v1", "2026-11-11T00:00:00Z"))
            .unwrap();
        store
            .set_read_version("thread", "t1", &document, "v1", false)
            .unwrap();
        store
            .record_resource_version(&document, &check("v2", "2026-11-11T00:10:00Z"))
            .unwrap();
        // 기준은 처음 값이다. 덮어쓰지 않는 쓰기는 그대로 둔다.
        store
            .set_read_version("thread", "t1", &document, "v2", false)
            .unwrap();

        let first = store.links("thread", "t1").unwrap();
        assert_eq!(
            first[0].checked_version,
            Some(check("v2", "2026-11-11T00:10:00Z"))
        );
        assert_eq!(first[0].read_version.as_deref(), Some("v1"));
        let second = store.links("thread", "t2").unwrap();
        assert_eq!(second[0].checked_version, first[0].checked_version);
        assert_eq!(second[0].read_version, None, "t2 has not read the document");

        store
            .set_read_version("thread", "t1", &document, "v2", true)
            .unwrap();
        assert_eq!(
            store.links("thread", "t1").unwrap()[0]
                .read_version
                .as_deref(),
            Some("v2")
        );
        // 장부에 없는 문서의 버전은 적지 않는다. 그 문서가 나중에 장부에 들어와도 확인한 버전이 없다.
        let unknown = resource("github", "x/y#1", None);
        store
            .record_resource_version(&unknown, &check("v", "t"))
            .unwrap();
        store
            .link_resources("thread", "t3", "user", std::slice::from_ref(&unknown))
            .unwrap();
        assert_eq!(
            store.links("thread", "t3").unwrap()[0].checked_version,
            None
        );
        drop(store);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn scan_markers_are_replaced_per_scope() {
        let (store, directory) = store("markers");
        assert_eq!(store.scan_marker("thread", "t1").unwrap(), None);
        store.set_scan_marker("thread", "t1", "item-1").unwrap();
        store.set_scan_marker("thread", "t1", "item-2").unwrap();
        assert_eq!(
            store.scan_marker("thread", "t1").unwrap().as_deref(),
            Some("item-2")
        );
        assert_eq!(store.scan_marker("thread", "t2").unwrap(), None);
        drop(store);
        let _ = std::fs::remove_dir_all(directory);
    }
}
