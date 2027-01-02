//! Rebuildable, private talk index (plan 65-D1, M3). Only the final allowed corpus is ranked.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, anyhow, ensure};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError as StoreError, StoreResult,
};
use crate::application::port::outbound::talk_index_port::{
    TalkIndexPort, TalkKey, TalkMatch, TalkSearch, TalkTerm,
};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;
use crate::domain::project_context::{
    ForgottenProject, IndexedTalk, TalkCheckpoint, TalkExcerpt, TalkProvider,
};
use crate::private_sqlite::{self, DatabaseFiles, PrivateConnection, Synchronous};

mod vectors;

const FILES: DatabaseFiles = DatabaseFiles::new(
    "talk-index.sqlite",
    "talk-index.sqlite-journal",
    "talk-index.sqlite-wal",
    "talk-index.sqlite-shm",
);
const SCHEMA_VERSION: i64 = 2;
const SCHEMA: &str = r#"
CREATE TABLE generations (project_id TEXT PRIMARY KEY NOT NULL, generation INTEGER NOT NULL, forgotten_generation INTEGER);
CREATE TABLE forgotten_sources (source_id TEXT PRIMARY KEY NOT NULL);
CREATE TABLE checkpoints (
    provider TEXT NOT NULL, source_id TEXT NOT NULL, project_id TEXT NOT NULL,
    generation INTEGER NOT NULL, cursor TEXT, complete INTEGER NOT NULL,
    PRIMARY KEY (provider, source_id)
);
CREATE TABLE talks (
    id INTEGER PRIMARY KEY, project_id TEXT NOT NULL, generation INTEGER NOT NULL,
    provider TEXT NOT NULL, source_id TEXT NOT NULL, item_id TEXT NOT NULL,
    text TEXT NOT NULL, source_version TEXT, seen_at INTEGER NOT NULL, said_at INTEGER,
    UNIQUE (provider, source_id, item_id)
);
CREATE INDEX talks_project ON talks(project_id);
CREATE VIRTUAL TABLE talk_fts USING fts5(tokens, tokenize="unicode61 tokenchars '_'" );
CREATE TRIGGER talks_delete AFTER DELETE ON talks BEGIN
    DELETE FROM talk_fts WHERE rowid=old.id;
END;
"#;
/// Version 1 had no talk time. Its words stay searchable; every talk is read once more from the start to fill the time in.
const ADD_SAID_AT: &str =
    "ALTER TABLE talks ADD COLUMN said_at INTEGER; UPDATE checkpoints SET cursor=NULL;";
/// Reads the terms that `talk_fts` already has. It is a view of this connection only; the file does not change.
const TERMS: &str =
    "CREATE VIRTUAL TABLE temp.talk_terms USING fts5vocab(main, talk_fts, instance);";

/// FTS5 keeps this many bytes of a longer token. Only an identifier can be so long, and it is ASCII.
const LONGEST_TERM: usize = 32_768;

pub struct SqliteTalkIndex {
    database: Mutex<PrivateConnection>,
    corpus: Mutex<Option<ScopedCorpus>>,
}

/// The sizes of the allowed documents, and where the terms of the last question are. It has no text.
struct ScopedCorpus {
    allowed: BTreeSet<String>,
    data_version: u64,
    /// The order is the semantic identity, so that equal scores have a stable order.
    documents: Vec<Document>,
    /// The provider and the id of each talk.
    sources: Vec<String>,
    /// Where a row of `talks` is in `documents`.
    places: HashMap<i64, usize>,
    /// The documents of one project are next to each other.
    projects: Vec<(String, Range<usize>)>,
    /// The documents with each term, and how many times each has it.
    terms: BTreeMap<String, Vec<(usize, u32)>>,
    /// Read when a question first asks by meaning.
    vectors: Option<vectors::Vectors>,
}

struct Document {
    id: i64,
    /// Where the talk is in `sources`. Documents of one talk have the same number.
    talk: usize,
    /// When it was said, or else when it was read.
    at: i64,
    tokens: u64,
}

/// The part of the corpus that one search may use. Only this part is counted and ranked.
struct Scope<'a> {
    corpus: &'a ScopedCorpus,
    allowed: Vec<bool>,
    documents: usize,
    talks: usize,
    tokens: u64,
}

impl SqliteTalkIndex {
    /// The caller supplies AKRA_HOME, not a project directory.
    pub fn open(home: &Path) -> Result<Self> {
        let mut db =
            private_sqlite::open_or_create_strict(&home.join("context"), FILES, Synchronous::Full)?;
        let (connection, guard) = db.parts();
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            let tables: i64 = tx.query_row(
                "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )?;
            ensure!(tables == 0, "unrecognized talk index schema");
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        } else if version == 1 {
            tx.execute_batch(ADD_SAID_AT)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        } else {
            ensure!(version == SCHEMA_VERSION, "unsupported talk index version");
        }
        tx.execute_batch(vectors::SCHEMA)?;
        // SQLite's ordinary secure_delete alone does not erase obsolete FTS segments.
        tx.execute(
            "INSERT INTO talk_fts(talk_fts, rank) VALUES('secure-delete', 1)",
            [],
        )?;
        guard.verify_identity()?;
        tx.commit()?;
        connection.execute_batch(TERMS)?;
        Ok(Self {
            database: Mutex::new(db),
            corpus: Mutex::new(None),
        })
    }

    pub fn from_environment() -> Result<Self> {
        Self::open(&crate::runtime_roots::akra_home()?)
    }

    fn transact<T>(
        &self,
        behavior: TransactionBehavior,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> StoreResult<T> {
        let run = || {
            let mut db = self
                .database
                .lock()
                .map_err(|_| anyhow!("talk index lock poisoned"))?;
            if matches!(behavior, TransactionBehavior::Immediate) {
                // Invalidation also drops old in-memory terms before clear/forget commits.
                self.corpus
                    .lock()
                    .map_err(|_| anyhow!("talk corpus lock poisoned"))?
                    .take();
            }
            let (connection, guard) = db.parts();
            guard.verify_identity()?;
            let tx = connection.transaction_with_behavior(behavior)?;
            let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
            ensure!(version == SCHEMA_VERSION, "unsupported talk index version");
            let result = operation(&tx)?;
            guard.verify_identity()?;
            tx.commit()?;
            Ok(result)
        };
        run().map_err(|error: anyhow::Error| error.downcast().unwrap_or_else(StoreError::Storage))
    }

    /// False: this forget was already finished.
    fn delete_forgotten(&self, forgotten: &ForgottenProject) -> StoreResult<bool> {
        self.transact(TransactionBehavior::Immediate, |tx| {
            check_metadata(&forgotten.project_id)?;
            let current = generation(tx, &forgotten.project_id)?;
            ensure!(current.is_none_or(|value| forgotten.generation >= value), StoreError::Stale);
            let applied: Option<u64> = tx.query_row(
                "SELECT forgotten_generation FROM generations WHERE project_id=?1",
                [&forgotten.project_id], |row| row.get(0),
            ).optional()?.flatten();
            // A retried forget must not delete talks collected after that event.
            if applied == Some(forgotten.generation) { return Ok(false); }
            tx.execute(
                "INSERT OR IGNORE INTO forgotten_sources
                 SELECT provider || ':' || source_id FROM talks WHERE project_id=?1 AND generation<?2
                 UNION SELECT provider || ':' || source_id FROM checkpoints
                 WHERE project_id=?1 AND generation<?2",
                params![forgotten.project_id, forgotten.generation],
            )?;
            for source in &forgotten.source_ids {
                check_metadata(source)?;
                tx.execute("INSERT OR IGNORE INTO forgotten_sources VALUES (?1)", [source])?;
            }
            tx.execute(
                "INSERT INTO generations(project_id,generation) VALUES (?1,?2)
                 ON CONFLICT(project_id) DO UPDATE SET generation=excluded.generation",
                params![forgotten.project_id, forgotten.generation],
            )?;
            // A replay after rebuilding may follow a fresh current-generation page. Preserve it,
            // but remove explicitly forgotten sources even if they were associated elsewhere.
            for table in ["talks", "checkpoints"] {
                tx.execute(&format!(
                    "DELETE FROM {table} WHERE (project_id=?1 AND generation<?2)
                     OR provider || ':' || source_id IN (SELECT source_id FROM forgotten_sources)"
                ), params![forgotten.project_id, forgotten.generation])?;
            }
            Ok(true)
        })
    }

    /// A deleted text leaves two traces, even with both ways of `secure-delete`. The word list keeps the first letters of
    /// a word that was the border between two of its pages; `optimize` does nothing to a list in one piece, so the list is
    /// made again. And a page that was divided or joined can keep old bytes in its empty part, so the file is copied.
    fn rewrite(&self) -> StoreResult<()> {
        let run = || {
            let mut db = self
                .database
                .lock()
                .map_err(|_| anyhow!("talk index lock poisoned"))?;
            let (connection, guard) = db.parts();
            guard.verify_identity()?;
            connection
                .execute_batch("INSERT INTO talk_fts(talk_fts) VALUES('rebuild'); VACUUM;")?;
            guard.verify_identity()
        };
        run().map_err(StoreError::Storage)
    }

    /// Reads the corpus of the final allow-list. One question then asks for the found projects only, and the same corpus
    /// answers it. Another question with a narrower list, as after a lock, reads its own corpus. Without a project or a
    /// term there is nothing to read, and the terms of an earlier question do not stay in memory.
    fn scoped<T: Default>(
        &self,
        allowed_projects: &[String],
        shares: &BTreeMap<String, f64>,
        by_meaning: bool,
        operation: impl FnOnce(&Transaction<'_>, &Scope<'_>) -> Result<T>,
    ) -> StoreResult<T> {
        let corpus = || {
            self.corpus
                .lock()
                .map_err(|_| anyhow!("talk corpus lock poisoned"))
        };
        // A question of one letter has no word for the index, but it has a meaning.
        if allowed_projects.is_empty() || shares.is_empty() && !by_meaning {
            corpus().map_err(StoreError::Storage)?.take();
            return Ok(T::default());
        }
        self.transact(TransactionBehavior::Deferred, |tx| {
            let allowed: BTreeSet<_> = allowed_projects.iter().cloned().collect();
            let data_version = tx.pragma_query_value(None, "data_version", |row| row.get(0))?;
            let mut corpus = corpus()?;
            if !corpus.as_ref().is_some_and(|cached| {
                let same_question = || cached.terms.keys().eq(shares.keys());
                // The vectors of a project outside the allow-list are not read later.
                let has_vectors = !by_meaning || cached.vectors.is_some();
                cached.data_version == data_version
                    && (cached.allowed == allowed
                        || allowed.is_subset(&cached.allowed) && same_question() && has_vectors)
            }) {
                corpus.take();
                *corpus = Some(scoped_corpus(tx, allowed.clone(), data_version)?);
            }
            let scoped = corpus
                .as_mut()
                .ok_or_else(|| anyhow!("talk corpus missing"))?;
            scoped.read_terms(tx, shares)?;
            if by_meaning && scoped.vectors.is_none() {
                let vectors = vectors::read(tx, scoped).unwrap_or_else(|error| {
                    tracing::warn!(%error, "talk vectors could not be read; the letters alone answer");
                    vectors::Vectors::default()
                });
                scoped.vectors = Some(vectors);
            }
            operation(tx, &scoped.only(&allowed))
        })
    }
}

impl TalkIndexPort for SqliteTalkIndex {
    fn put(&self, talks: &[IndexedTalk], checkpoint: &TalkCheckpoint) -> StoreResult<()> {
        self.transact(TransactionBehavior::Immediate, |tx| {
            validate_checkpoint(tx, checkpoint)?;
            for talk in talks {
                ensure!(
                    talk.project_id == checkpoint.project_id
                        && talk.generation == checkpoint.generation
                        && talk.provider == checkpoint.provider
                        && talk.source_id == checkpoint.source_id,
                    StoreError::Stale
                );
                check_metadata(&talk.item_id)?;
                if let Some(version) = &talk.source_version {
                    check_metadata(version)?;
                }
                put_talk(tx, talk)?;
            }
            tx.execute(
                "INSERT INTO checkpoints VALUES (?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(provider,source_id) DO UPDATE SET cursor=excluded.cursor,
                 complete=excluded.complete",
                params![
                    provider_key(checkpoint.provider),
                    checkpoint.source_id,
                    checkpoint.project_id,
                    checkpoint.generation,
                    checkpoint.cursor,
                    checkpoint.complete
                ],
            )?;
            Ok(())
        })
    }

    fn checkpoint(
        &self,
        provider: TalkProvider,
        source_id: &str,
    ) -> StoreResult<Option<TalkCheckpoint>> {
        self.transact(TransactionBehavior::Deferred, |tx| {
            Ok(tx
                .query_row(
                    &format!("{CHECKPOINTS} WHERE provider=?1 AND source_id=?2"),
                    params![provider_key(provider), source_id],
                    read_checkpoint,
                )
                .optional()?)
        })
    }

    fn checkpoints(&self) -> StoreResult<Vec<TalkCheckpoint>> {
        self.transact(TransactionBehavior::Deferred, |tx| {
            let mut select = tx.prepare(CHECKPOINTS)?;
            let rows = select.query_map([], read_checkpoint)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    fn weigh(
        &self,
        allowed_projects: &[String],
        terms: &[String],
    ) -> StoreResult<Vec<Vec<TalkTerm>>> {
        self.scoped(allowed_projects, &shares(terms), false, |_, scope| {
            let weigh = |token: Token| {
                let found = scope.with(&token.text);
                TalkTerm {
                    text: token.text,
                    weight: rarity(scope.talks_of(&found), scope.talks)
                        * rarity(found.len(), scope.documents),
                    in_talks: !found.is_empty(),
                }
            };
            let weighed = terms
                .iter()
                .map(|term| tokens(term).into_iter().map(weigh).collect());
            Ok(weighed.collect())
        })
    }

    fn find(&self, request: &TalkSearch) -> StoreResult<Vec<TalkMatch>> {
        let shares = match request.limit {
            0 => BTreeMap::new(),
            _ => shares(&request.terms),
        };
        let by_meaning = request.meaning.is_some();
        self.scoped(
            &request.allowed_projects,
            &shares,
            by_meaning,
            |tx, scope| match &request.talks {
                Some(talks) => search(tx, &scope.among(talks), request, &shares),
                None => search(tx, scope, request, &shares),
            },
        )
    }

    fn source_ids(&self, project_id: &str) -> StoreResult<Vec<String>> {
        self.transact(TransactionBehavior::Deferred, |tx| {
            let mut statement = tx.prepare(
                "SELECT provider || ':' || source_id AS source_key FROM talks WHERE project_id=?1
                 UNION SELECT provider || ':' || source_id FROM checkpoints WHERE project_id=?1
                 ORDER BY source_key",
            )?;
            Ok(statement
                .query_map([project_id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    fn forget(&self, forgotten: &ForgottenProject) -> StoreResult<()> {
        if !self.delete_forgotten(forgotten)? {
            return Ok(());
        }
        self.rewrite()?;
        // The marker comes last. A forget that stopped before it does all of this again.
        self.transact(TransactionBehavior::Immediate, |tx| {
            tx.execute(
                "UPDATE generations SET forgotten_generation=?2 WHERE project_id=?1 AND generation=?2",
                params![forgotten.project_id, forgotten.generation],
            )?;
            Ok(())
        })
    }

    fn clear(&self, project_id: Option<&str>) -> StoreResult<()> {
        self.transact(TransactionBehavior::Immediate, |tx| {
            clear_rows(tx, project_id)
        })?;
        self.rewrite()
    }
}

fn generation(tx: &Transaction<'_>, project: &str) -> Result<Option<u64>> {
    Ok(tx
        .query_row(
            "SELECT generation FROM generations WHERE project_id=?1",
            [project],
            |row| row.get(0),
        )
        .optional()?)
}

fn check_metadata(value: &str) -> Result<()> {
    ensure!(
        secret_spans(IssueTextField::Body, value).is_empty(),
        StoreError::SecretInText
    );
    Ok(())
}

fn validate_checkpoint(tx: &Transaction<'_>, checkpoint: &TalkCheckpoint) -> Result<()> {
    check_metadata(&checkpoint.project_id)?;
    check_metadata(&checkpoint.source_id)?;
    if let Some(cursor) = &checkpoint.cursor {
        check_metadata(cursor)?;
    }
    let blocked: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM forgotten_sources WHERE source_id=?1)",
        [source_key(checkpoint.provider, &checkpoint.source_id)],
        |row| row.get(0),
    )?;
    ensure!(!blocked, StoreError::Stale);
    let current = generation(tx, &checkpoint.project_id)?;
    ensure!(
        current.is_none_or(|value| value == checkpoint.generation),
        StoreError::Stale
    );
    let previous: Option<(String, u64)> = tx
        .query_row(
            "SELECT project_id,generation FROM checkpoints WHERE provider=?1 AND source_id=?2",
            params![provider_key(checkpoint.provider), checkpoint.source_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    ensure!(
        previous.is_none_or(
            |(project, previous_generation)| project == checkpoint.project_id
                && previous_generation == checkpoint.generation
        ),
        StoreError::Stale
    );
    tx.execute(
        "INSERT OR IGNORE INTO generations(project_id,generation) VALUES (?1,?2)",
        params![checkpoint.project_id, checkpoint.generation],
    )?;
    Ok(())
}

fn put_talk(tx: &Transaction<'_>, talk: &IndexedTalk) -> Result<()> {
    let text = redact(&talk.text);
    let indexed = tokens(&text)
        .into_iter()
        .map(|token| token.text)
        .collect::<Vec<_>>()
        .join(" ");
    let id: i64 = tx.query_row(
        "INSERT INTO talks(project_id,generation,provider,source_id,item_id,text,source_version,seen_at,said_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(provider,source_id,item_id) DO UPDATE SET text=excluded.text,
             source_version=excluded.source_version,seen_at=excluded.seen_at,
             said_at=excluded.said_at
         WHERE talks.project_id=excluded.project_id AND talks.generation=excluded.generation
         RETURNING id",
        params![talk.project_id, talk.generation, provider_key(talk.provider), talk.source_id,
            talk.item_id, text, talk.source_version, talk.seen_at, talk.said_at], |row| row.get(0),
    ).optional()?.ok_or(StoreError::Stale)?;
    tx.execute("DELETE FROM talk_fts WHERE rowid=?1", [id])?;
    tx.execute(
        "INSERT INTO talk_fts(rowid,tokens) VALUES (?1,?2)",
        params![id, indexed],
    )?;
    Ok(())
}

fn clear_rows(tx: &Transaction<'_>, project: Option<&str>) -> Result<()> {
    tx.execute(
        "DELETE FROM talks WHERE ?1 IS NULL OR project_id=?1",
        [project],
    )?;
    tx.execute(
        "DELETE FROM checkpoints WHERE ?1 IS NULL OR project_id=?1",
        [project],
    )?;
    // Generations and forgotten source IDs survive a cache clear.
    Ok(())
}

// M1's forgotten.sourceIds are opaque provider-qualified keys, unlike checkpoint.sourceId.
fn source_key(provider: TalkProvider, source: &str) -> String {
    format!("{}:{source}", provider_key(provider))
}

fn provider_key(provider: TalkProvider) -> &'static str {
    match provider {
        TalkProvider::Codex => "codex",
        TalkProvider::Claude => "claude",
    }
}

const CHECKPOINTS: &str =
    "SELECT project_id,generation,provider,source_id,cursor,complete FROM checkpoints";

fn read_checkpoint(row: &rusqlite::Row<'_>) -> rusqlite::Result<TalkCheckpoint> {
    Ok(TalkCheckpoint {
        project_id: row.get(0)?,
        generation: row.get(1)?,
        provider: read_provider(&row.get::<_, String>(2)?)?,
        source_id: row.get(3)?,
        cursor: row.get(4)?,
        complete: row.get(5)?,
    })
}

fn read_provider(value: &str) -> rusqlite::Result<TalkProvider> {
    match value {
        "codex" => Ok(TalkProvider::Codex),
        "claude" => Ok(TalkProvider::Claude),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

impl ScopedCorpus {
    /// Keeps the terms of this question only. A row outside the allow-list has no place here, so it is not counted.
    fn read_terms(&mut self, tx: &Transaction<'_>, shares: &BTreeMap<String, f64>) -> Result<()> {
        self.terms.retain(|term, _| shares.contains_key(term));
        // One row is one occurrence. The occurrences in one document are next to each other.
        let mut select = tx.prepare("SELECT doc FROM temp.talk_terms WHERE term=?1")?;
        for term in shares.keys() {
            if self.terms.contains_key(term) {
                continue;
            }
            let mut found: Vec<(i64, u32)> = Vec::new();
            let mut rows = select.query([term.get(..LONGEST_TERM).unwrap_or(term)])?;
            while let Some(row) = rows.next()? {
                let id = row.get(0)?;
                match found.last_mut() {
                    Some((last, times)) if *last == id => *times += 1,
                    _ => found.push((id, 1)),
                }
            }
            let places = found
                .into_iter()
                .filter_map(|(id, times)| Some((*self.places.get(&id)?, times)));
            self.terms.insert(term.clone(), places.collect());
        }
        Ok(())
    }

    fn only(&self, allowed: &BTreeSet<String>) -> Scope<'_> {
        let mut scope = Scope {
            corpus: self,
            allowed: vec![false; self.documents.len()],
            documents: 0,
            talks: 0,
            tokens: 0,
        };
        for (project, range) in &self.projects {
            if !allowed.contains(project) {
                continue;
            }
            let documents = &self.documents[range.clone()];
            scope.allowed[range.clone()].fill(true);
            scope.documents += documents.len();
            scope.talks += documents
                .chunk_by(|one, next| one.talk == next.talk)
                .count();
            scope.tokens += documents.iter().map(|it| it.tokens).sum::<u64>();
        }
        scope
    }
}

impl Scope<'_> {
    /// Only these talks of this scope. Nothing outside the scope comes in.
    fn among(&self, talks: &[TalkKey]) -> Scope<'_> {
        let keys = talks
            .iter()
            .map(|it| source_key(it.provider, &it.source_id));
        let keys: BTreeSet<_> = keys.collect();
        let mut scope = Scope {
            corpus: self.corpus,
            allowed: vec![false; self.allowed.len()],
            documents: 0,
            talks: 0,
            tokens: 0,
        };
        let mut start = 0;
        for talk in (self.corpus.documents).chunk_by(|one, next| one.talk == next.talk) {
            let range = start..start + talk.len();
            start = range.end;
            if self.allowed[range.start] && keys.contains(&self.corpus.sources[talk[0].talk]) {
                scope.allowed[range].fill(true);
                scope.documents += talk.len();
                scope.talks += 1;
                scope.tokens += talk.iter().map(|it| it.tokens).sum::<u64>();
            }
        }
        scope
    }

    fn with(&self, term: &str) -> Vec<(usize, u32)> {
        let found = self.corpus.terms.get(term).into_iter().flatten().copied();
        found.filter(|(place, _)| self.allowed[*place]).collect()
    }

    fn talks_of(&self, found: &[(usize, u32)]) -> usize {
        let talks = found
            .iter()
            .map(|(place, _)| self.corpus.documents[*place].talk);
        talks.collect::<BTreeSet<_>>().len()
    }

    /// The same numbers as `-bm25(talk_fts)` of FTS5 for one term in an index that has only this scope.
    fn bm25(&self, with: usize, times: u32, tokens: u64) -> f64 {
        let (k1, b) = (1.2, 0.75);
        let (all, with, times) = (self.documents as f64, with as f64, f64::from(times));
        let average = self.tokens as f64 / all;
        let idf = ((all - with + 0.5) / (with + 0.5)).ln();
        let idf = if idf <= 0.0 { 1e-6 } else { idf };
        idf * ((times * (k1 + 1.0)) / (times + k1 * (1.0 - b + b * tokens as f64 / average)))
    }
}

fn scoped_corpus(
    tx: &Transaction<'_>,
    allowed: BTreeSet<String>,
    data_version: u64,
) -> Result<ScopedCorpus> {
    // A WHERE filter on global bm25 is NOT enough: its corpus statistics disclose excluded
    // documents. So the documents come from the final allow-list, and the statistics count only them,
    // even the allowed documents that do not match. FTS5 already counted the tokens of each document.
    let mut select = tx.prepare(
        "SELECT talks.id,project_id,provider || ':' || source_id,COALESCE(said_at,seen_at),sz
         FROM talks JOIN talk_fts_docsize ON talk_fts_docsize.id=talks.id
         WHERE project_id IN (SELECT value FROM json_each(?1))
         ORDER BY project_id,provider,source_id,item_id",
    )?;
    let mut rows = select.query([serde_json::to_string(&allowed)?])?;
    let mut corpus = ScopedCorpus {
        allowed,
        data_version,
        documents: Vec::new(),
        sources: Vec::new(),
        places: HashMap::new(),
        projects: Vec::new(),
        terms: BTreeMap::new(),
        vectors: None,
    };
    // One talk belongs to one project, so its documents are next to each other.
    while let Some(row) = rows.next()? {
        let place = corpus.documents.len();
        let (id, project, source): (i64, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
        match corpus.projects.last_mut() {
            Some((same, range)) if *same == project => range.end += 1,
            _ => corpus.projects.push((project, place..place + 1)),
        }
        if corpus.sources.last() != Some(&source) {
            corpus.sources.push(source);
        }
        corpus.places.insert(id, place);
        corpus.documents.push(Document {
            id,
            talk: corpus.sources.len() - 1,
            at: row.get(3)?,
            tokens: varint(row.get_ref(4)?.as_blob()?),
        });
    }
    Ok(corpus)
}

/// FTS5 keeps the number of tokens of a document as one variable-length integer of 7 bits in each byte.
fn varint(bytes: &[u8]) -> u64 {
    let bits = bytes.iter().map(|byte| u64::from(byte & 0x7f));
    bits.fold(0, |number, bits| (number << 7) | bits)
}

/// One word is one piece of evidence. Its Korean bigrams divide it, so a long word does not count many times.
fn shares(terms: &[String]) -> BTreeMap<String, f64> {
    let mut words = BTreeSet::new();
    for term in terms {
        let tokens = tokens(term);
        for word in tokens.chunk_by(|one, next| one.word == next.word) {
            let word: BTreeSet<_> = word.iter().map(|token| token.text.clone()).collect();
            words.insert(word);
        }
    }
    let mut shares = BTreeMap::new();
    for word in words {
        let share = 1.0 / word.len() as f64;
        for token in word {
            *shares.entry(token).or_default() += share;
        }
    }
    shares
}

/// The inverse document frequency of BM25, which stays positive for a term that is almost everywhere.
fn rarity(with: usize, all: usize) -> f64 {
    let (with, all) = (with as f64, all as f64);
    (1.0 + (all - with + 0.5) / (with + 0.5)).ln()
}

/// BM25 counts messages. A way of speaking ("how did we decide") is rare among the messages but is in most talks, and
/// a topic is in few. So each term also has its rarity among the talks.
fn search(
    tx: &Transaction<'_>,
    scope: &Scope<'_>,
    request: &TalkSearch,
    shares: &BTreeMap<String, f64>,
) -> Result<Vec<TalkMatch>> {
    let documents = &scope.corpus.documents;
    let mut scores = vec![0.0; documents.len()];
    for (term, share) in shares {
        let found = scope.with(term);
        let weight = share * rarity(scope.talks_of(&found), scope.talks);
        for (place, times) in &found {
            let score = scope.bm25(found.len(), *times, documents[*place].tokens);
            scores[*place] += weight * score;
        }
    }
    let ranked = (0..documents.len()).map(|place| Found {
        place,
        score: scores[place],
        window: None,
    });
    let mut ranked: Vec<_> = ranked.filter(|it| it.score > 0.0).collect();
    best_first(&mut ranked, documents);
    if let Some(near) = vectors::near(scope, request.meaning.as_deref()) {
        ranked = vectors::fuse(&ranked, &near);
        best_first(&mut ranked, documents);
    }
    ranked.truncate(request.limit);
    let mut read = tx.prepare(
        "SELECT project_id,provider,source_id,item_id,text,source_version,seen_at,said_at FROM talks WHERE id=?1",
    )?;
    let mut result = Vec::new();
    for found in ranked {
        ensure!(found.score.is_finite(), "non-finite talk index score");
        let mut excerpt = read.query_row([documents[found.place].id], |row| {
            Ok(TalkExcerpt {
                project_id: row.get(0)?,
                provider: read_provider(&row.get::<_, String>(1)?)?,
                source_id: row.get(2)?,
                item_id: row.get(3)?,
                text: row.get(4)?,
                source_version: row.get(5)?,
                seen_at: row.get(6)?,
                said_at: row.get(7)?,
            })
        })?;
        let budget = request.excerpt_chars.min(400);
        excerpt.text = match found.window {
            Some(start) => excerpt.text.chars().skip(start).take(budget).collect(),
            None => densest_excerpt(&excerpt.text, shares, budget),
        };
        result.push(TalkMatch {
            excerpt,
            score: found.score,
        });
    }
    Ok(result)
}

/// A message that one search found.
struct Found {
    place: usize,
    score: f64,
    /// Where the nearest window starts, when the meaning found the message before the letters did.
    window: Option<usize>,
}

/// Of equal scores the latest words are first, and then the order of the documents stays.
fn best_first(ranked: &mut [Found], documents: &[Document]) {
    let at = |found: &Found| documents[found.place].at;
    ranked.sort_by(|one, other| {
        let by_score = other.score.total_cmp(&one.score);
        by_score
            .then(at(other).cmp(&at(one)))
            .then(one.place.cmp(&other.place))
    });
}

fn redact(text: &str) -> String {
    let mut ranges: Vec<_> = secret_spans(IssueTextField::Body, text)
        .into_iter()
        .map(|span| span.range)
        .collect();
    ranges.sort_by_key(|range| range.start);
    let mut result = String::new();
    let mut end = 0;
    for range in ranges {
        if range.start > end {
            result.push_str(&text[end..range.start]);
        }
        if range.end > end {
            result.push(' ');
            end = range.end;
        }
    }
    result.push_str(&text[end..]);
    result
}

struct Token {
    text: String,
    start: usize,
    end: usize,
    /// Where its word starts.
    word: usize,
}

fn tokens(text: &str) -> Vec<Token> {
    let characters: Vec<char> = text.chars().collect();
    let mut result = Vec::new();
    let mut start = 0;
    while start < characters.len() {
        let korean = is_korean(characters[start]);
        if !korean && !is_identifier(characters[start]) {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < characters.len()
            && if korean {
                is_korean(characters[end])
            } else {
                is_identifier(characters[end])
            }
        {
            end += 1;
        }
        if korean {
            for index in start..end.saturating_sub(1) {
                result.push(Token {
                    text: characters[index..index + 2].iter().collect(),
                    start: index,
                    end: index + 2,
                    word: start,
                });
            }
        } else if end - start >= 2 {
            result.push(Token {
                text: characters[start..end]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase(),
                start,
                end,
                word: start,
            });
        }
        start = end;
    }
    result
}

fn is_korean(character: char) -> bool {
    ('가'..='힣').contains(&character)
}
fn is_identifier(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn densest_excerpt(text: &str, terms: &BTreeMap<String, f64>, budget: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let width = budget.min(chars.len());
    if width == 0 {
        return String::new();
    }
    let hits: Vec<_> = tokens(text)
        .into_iter()
        .filter(|token| terms.contains_key(&token.text) && token.end - token.start <= width)
        .collect();
    let (mut best_start, mut best_count, mut right) = (0, 0, 0);
    for (left, hit) in hits.iter().enumerate() {
        let start = hit.start.min(chars.len() - width);
        right = right.max(left);
        while right < hits.len() && hits[right].end <= start + width {
            right += 1;
        }
        if right - left > best_count {
            best_start = start;
            best_count = right - left;
        }
    }
    chars[best_start..best_start + width].iter().collect()
}

#[cfg(test)]
mod tests;
