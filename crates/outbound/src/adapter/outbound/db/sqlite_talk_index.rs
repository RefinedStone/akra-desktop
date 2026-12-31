//! Rebuildable, private talk index (plan 65-D1, M3). Only the final allowed corpus is ranked.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, anyhow, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError as StoreError, StoreResult,
};
use crate::application::port::outbound::talk_index_port::{
    TalkIndexPort, TalkMatch, TalkSearch, TalkTerm,
};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;
use crate::domain::project_context::{
    ForgottenProject, IndexedTalk, TalkCheckpoint, TalkExcerpt, TalkProvider,
};
use crate::private_sqlite::{self, DatabaseFiles, PrivateConnection, Synchronous};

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

pub struct SqliteTalkIndex {
    database: Mutex<PrivateConnection>,
    corpus: Mutex<Option<ScopedCorpus>>,
}

struct ScopedCorpus {
    allowed: BTreeSet<String>,
    data_version: u64,
    connection: Connection,
    /// Row N is document N-1. The order is the semantic identity, so that equal scores have a stable order.
    documents: Vec<Document>,
    talks: usize,
}

struct Document {
    id: i64,
    /// Documents of one talk have the same number.
    talk: usize,
    /// When it was said, or else when it was read.
    at: i64,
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
        // SQLite's ordinary secure_delete alone does not erase obsolete FTS segments.
        tx.execute(
            "INSERT INTO talk_fts(talk_fts, rank) VALUES('secure-delete', 1)",
            [],
        )?;
        guard.verify_identity()?;
        tx.commit()?;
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

    /// Reads the corpus of the final allow-list. Without a project or a term there is nothing to read, and the terms
    /// of an earlier scope do not stay in memory.
    fn scoped<T: Default>(
        &self,
        allowed_projects: &[String],
        shares: &BTreeMap<String, f64>,
        operation: impl FnOnce(&Transaction<'_>, &ScopedCorpus) -> Result<T>,
    ) -> StoreResult<T> {
        let corpus = || {
            self.corpus
                .lock()
                .map_err(|_| anyhow!("talk corpus lock poisoned"))
        };
        if allowed_projects.is_empty() || shares.is_empty() {
            corpus().map_err(StoreError::Storage)?.take();
            return Ok(T::default());
        }
        self.transact(TransactionBehavior::Deferred, |tx| {
            let allowed: BTreeSet<_> = allowed_projects.iter().cloned().collect();
            let data_version = tx.pragma_query_value(None, "data_version", |row| row.get(0))?;
            let mut corpus = corpus()?;
            if !corpus.as_ref().is_some_and(|cached| {
                cached.allowed == allowed && cached.data_version == data_version
            }) {
                corpus.take();
                *corpus = Some(scoped_corpus(tx, allowed, data_version)?);
            }
            let scoped = corpus
                .as_ref()
                .ok_or_else(|| anyhow!("talk corpus missing"))?;
            operation(tx, scoped)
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
                    "SELECT project_id,generation,cursor,complete FROM checkpoints
                 WHERE provider=?1 AND source_id=?2",
                    params![provider_key(provider), source_id],
                    |row| {
                        Ok(TalkCheckpoint {
                            project_id: row.get(0)?,
                            generation: row.get(1)?,
                            provider,
                            source_id: source_id.into(),
                            cursor: row.get(2)?,
                            complete: row.get(3)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    fn weigh(
        &self,
        allowed_projects: &[String],
        terms: &[String],
    ) -> StoreResult<Vec<Vec<TalkTerm>>> {
        self.scoped(allowed_projects, &shares(terms), |_, corpus| {
            let mut documents = corpus
                .connection
                .prepare("SELECT rowid FROM scoped_fts WHERE scoped_fts MATCH ?1")?;
            let mut weigh = |token: Token| -> Result<TalkTerm> {
                let found: Vec<usize> = documents
                    .query_map([phrase(&token.text)], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let talks = corpus.talks_of(found.iter().copied());
                Ok(TalkTerm {
                    text: token.text,
                    weight: rarity(talks, corpus.talks)
                        * rarity(found.len(), corpus.documents.len()),
                    in_talks: !found.is_empty(),
                })
            };
            let mut weighed = Vec::new();
            for term in terms {
                let tokens = tokens(term).into_iter();
                weighed.push(tokens.map(&mut weigh).collect::<Result<_>>()?);
            }
            Ok(weighed)
        })
    }

    fn find(&self, request: &TalkSearch) -> StoreResult<Vec<TalkMatch>> {
        let shares = match request.limit {
            0 => BTreeMap::new(),
            _ => shares(&request.terms),
        };
        self.scoped(&request.allowed_projects, &shares, |tx, corpus| {
            search(tx, corpus, request, &shares)
        })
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
        self.transact(TransactionBehavior::Immediate, |tx| {
            check_metadata(&forgotten.project_id)?;
            let current = generation(tx, &forgotten.project_id)?;
            ensure!(current.is_none_or(|value| forgotten.generation >= value), StoreError::Stale);
            let applied: Option<u64> = tx.query_row(
                "SELECT forgotten_generation FROM generations WHERE project_id=?1",
                [&forgotten.project_id], |row| row.get(0),
            ).optional()?.flatten();
            // A retried forget must not delete talks collected after that event.
            if applied == Some(forgotten.generation) { return Ok(()); }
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
                "INSERT INTO generations(project_id,generation,forgotten_generation) VALUES (?1,?2,?2)
                 ON CONFLICT(project_id) DO UPDATE SET generation=excluded.generation,
                 forgotten_generation=excluded.forgotten_generation",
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
            Ok(())
        })
    }

    fn clear(&self, project_id: Option<&str>) -> StoreResult<()> {
        self.transact(TransactionBehavior::Immediate, |tx| {
            clear_rows(tx, project_id)
        })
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

fn read_provider(value: &str) -> rusqlite::Result<TalkProvider> {
    match value {
        "codex" => Ok(TalkProvider::Codex),
        "claude" => Ok(TalkProvider::Claude),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

impl ScopedCorpus {
    fn talks_of(&self, rows: impl Iterator<Item = usize>) -> usize {
        rows.map(|row| self.documents[row - 1].talk)
            .collect::<BTreeSet<_>>()
            .len()
    }
}

fn scoped_corpus(
    tx: &Transaction<'_>,
    allowed: BTreeSet<String>,
    data_version: u64,
) -> Result<ScopedCorpus> {
    // A WHERE filter on global bm25 is NOT enough: its corpus statistics disclose excluded
    // documents. Build an ephemeral FTS corpus from the final allow-list BEFORE MATCH/rank/LIMIT.
    // It never reaches disk and includes even allowed non-matching documents in the statistics.
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        r#"PRAGMA temp_store=MEMORY; BEGIN;
         CREATE VIRTUAL TABLE scoped_fts USING fts5(tokens, tokenize="unicode61 tokenchars '_'" );"#,
    )?;
    let mut select = tx.prepare(
        "SELECT talks.id,talk_fts.tokens,talks.provider || ':' || talks.source_id,COALESCE(talks.said_at,talks.seen_at) FROM talks JOIN talk_fts ON talk_fts.rowid=talks.id
         WHERE talks.project_id IN (SELECT value FROM json_each(?1))
         ORDER BY talks.project_id,talks.provider,talks.source_id,talks.item_id",
    )?;
    let mut rows = select.query([serde_json::to_string(&allowed)?])?;
    let mut insert = connection.prepare("INSERT INTO scoped_fts(rowid,tokens) VALUES (?1,?2)")?;
    let mut documents = Vec::new();
    // One talk belongs to one project, so its documents are next to each other.
    let mut talks = 0;
    let mut last = String::new();
    while let Some(row) = rows.next()? {
        let source: String = row.get(2)?;
        if documents.is_empty() || source != last {
            talks += 1;
            last = source;
        }
        documents.push(Document {
            id: row.get(0)?,
            talk: talks,
            at: row.get(3)?,
        });
        insert.execute(params![documents.len(), row.get::<_, String>(1)?])?;
    }
    drop(insert);
    connection.execute_batch("COMMIT;")?;
    Ok(ScopedCorpus {
        allowed,
        data_version,
        connection,
        documents,
        talks,
    })
}

/// Tokens contain only letters, digits, or underscore; quoting still keeps FTS syntax literal.
fn phrase(term: &str) -> String {
    format!("\"{term}\"")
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
    corpus: &ScopedCorpus,
    request: &TalkSearch,
    shares: &BTreeMap<String, f64>,
) -> Result<Vec<TalkMatch>> {
    let mut matches = corpus
        .connection
        .prepare("SELECT rowid,-bm25(scoped_fts) FROM scoped_fts WHERE scoped_fts MATCH ?1")?;
    let mut scores = vec![0.0; corpus.documents.len()];
    for (term, share) in shares {
        let found: Vec<(usize, f64)> = matches
            .query_map([phrase(term)], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let talks = corpus.talks_of(found.iter().map(|(row, _)| *row));
        let weight = share * rarity(talks, corpus.talks);
        for (row, score) in found {
            scores[row - 1] += weight * score;
        }
    }
    let mut ranked: Vec<_> = std::iter::zip(&corpus.documents, scores)
        .filter(|(_, score)| *score > 0.0)
        .collect();
    // Of equal scores the latest words are first, and then the order of the documents stays.
    ranked.sort_by(|(one, a), (other, b)| b.total_cmp(a).then(other.at.cmp(&one.at)));
    ranked.truncate(request.limit);
    let mut result = Vec::new();
    for (document, score) in ranked {
        ensure!(score.is_finite(), "non-finite talk index score");
        let mut excerpt = tx.query_row(
            "SELECT project_id,provider,source_id,item_id,text,source_version,seen_at,said_at FROM talks WHERE id=?1",
            [document.id], |row| Ok(TalkExcerpt { project_id: row.get(0)?,
                provider: read_provider(&row.get::<_, String>(1)?)?, source_id: row.get(2)?,
                item_id: row.get(3)?, text: row.get(4)?, source_version: row.get(5)?, seen_at: row.get(6)?, said_at: row.get(7)? }),
        )?;
        excerpt.text = densest_excerpt(&excerpt.text, shares, request.excerpt_chars.min(400));
        result.push(TalkMatch { excerpt, score });
    }
    Ok(result)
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
