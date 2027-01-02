//! The meaning of the messages (#4664). A model on this computer gives one vector for each window of a message, and a
//! question then also finds a message that says the same in other words. Without vectors the letters alone answer.
use rusqlite::{Transaction, params};

use super::{Found, Scope, ScopedCorpus, SqliteTalkIndex};
use crate::application::port::outbound::project_context_store_port::StoreResult;
use crate::application::port::outbound::talk_index_port::{TalkText, TalkVectorPort, TalkVectors};
use anyhow::{Result, ensure};
use rusqlite::TransactionBehavior;

/// The version of the file stays the same: an older Akra ignores this table, and the triggers are in the file, so they
/// also run when an older Akra deletes or changes a message. `talk_vector_model` has one row, the model that made
/// every vector here.
/// New vectors go to the end of the table. In the order of the messages a page could split in the middle, and then
/// SQLite left bytes of 2 or 3 of 1,000 deleted vectors in the file, also with `secure_delete`.
pub(super) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS talk_vectors (
    talk_id INTEGER NOT NULL, start INTEGER NOT NULL, vector BLOB NOT NULL,
    UNIQUE (talk_id, start)
);
CREATE TRIGGER IF NOT EXISTS talk_vectors_delete AFTER DELETE ON talks BEGIN
    DELETE FROM talk_vectors WHERE talk_id=old.id;
END;
CREATE TRIGGER IF NOT EXISTS talk_vectors_change AFTER UPDATE OF text ON talks
WHEN old.text<>new.text BEGIN
    DELETE FROM talk_vectors WHERE talk_id=old.id;
END;
CREATE TABLE IF NOT EXISTS talk_vector_model (mark TEXT NOT NULL);
"#;

/// Reciprocal rank fusion: only this many of each way count, and `RANK` makes the first ranks nearly equal. Both were
/// written down before the measurement of #4567 and are not tuned.
const DEEP: usize = 100;
const RANK: f64 = 60.0;
/// While the vectors are made, a message without one would fall behind for no reason. So the meaning waits until nine
/// of ten messages have one. After that only the newest messages wait. The number is a choice and is not measured.
const COVERED: f64 = 0.9;

/// The vectors of the allowed projects.
#[derive(Default)]
pub(super) struct Vectors {
    /// The place of the message, the start of the window, and the length of the vector.
    windows: Vec<(usize, usize, f32)>,
    /// The numbers of every window, one after another.
    numbers: Vec<i8>,
    size: usize,
    /// The places that have a vector.
    has: Vec<bool>,
}

pub(super) fn read(tx: &Transaction<'_>, corpus: &ScopedCorpus) -> Result<Vectors> {
    let mut select = tx.prepare(
        "SELECT talk_id,start,vector FROM talks JOIN talk_vectors ON talk_id=talks.id
         WHERE project_id IN (SELECT value FROM json_each(?1))",
    )?;
    let mut rows = select.query([serde_json::to_string(&corpus.allowed)?])?;
    let mut vectors = Vectors {
        has: vec![false; corpus.documents.len()],
        ..Default::default()
    };
    while let Some(row) = rows.next()? {
        let Some(place) = corpus.places.get(&row.get(0)?) else {
            continue;
        };
        let numbers = row.get_ref(2)?.as_blob()?.iter().map(|it| *it as i8);
        if vectors.windows.is_empty() {
            vectors.size = numbers.len();
        }
        // It is not from this model. The message counts as one without a vector.
        if numbers.len() != vectors.size {
            continue;
        }
        let start = vectors.numbers.len();
        vectors.numbers.extend(numbers);
        let length = length(vectors.numbers[start..].iter().map(|it| f32::from(*it)));
        vectors.windows.push((*place, row.get(1)?, length));
        vectors.has[*place] = true;
    }
    Ok(vectors)
}

/// The nearest messages of this scope, each with the start of its nearest window. None: the letters alone answer.
pub(super) fn near(scope: &Scope<'_>, meaning: Option<&[f32]>) -> Option<Vec<(usize, usize)>> {
    let meaning = meaning?;
    let vectors = scope.corpus.vectors.as_ref()?;
    // The corpus can have more projects than this scope, and they must not change its result.
    let with =
        std::iter::zip(&scope.allowed, &vectors.has).filter(|(allowed, has)| **allowed && **has);
    let covered = with.count() as f64 >= scope.documents as f64 * COVERED;
    let points_somewhere = length(meaning.iter().copied()).is_normal();
    if !covered || meaning.len() != vectors.size || !points_somewhere {
        return None;
    }
    let mut best: Vec<Option<(f32, usize)>> = vec![None; scope.corpus.documents.len()];
    let numbers = vectors.numbers.chunks_exact(vectors.size);
    for ((place, start, length), numbers) in std::iter::zip(&vectors.windows, numbers) {
        // A project outside the allow-list is not even compared.
        if !scope.allowed[*place] {
            continue;
        }
        let products = std::iter::zip(numbers, meaning).map(|(a, b)| f32::from(*a) * b);
        let score = products.sum::<f32>() / length;
        let nearer = |(old, from): (f32, usize)| score > old || score == old && *start < from;
        if best[*place].is_none_or(nearer) {
            best[*place] = Some((score, *start));
        }
    }
    let mut near: Vec<_> = best
        .into_iter()
        .enumerate()
        .filter_map(|(place, it)| it.map(|(score, start)| (place, score, start)))
        .collect();
    near.sort_by(|one, other| other.1.total_cmp(&one.1));
    near.truncate(DEEP);
    Some(
        near.into_iter()
            .map(|(place, _, start)| (place, start))
            .collect(),
    )
}

/// The excerpt comes from the way that ranked the message higher, and from the letters if both ranked it the same.
pub(super) fn fuse(letters: &[Found], near: &[(usize, usize)]) -> Vec<Found> {
    let share = |rank: usize| 1.0 / (RANK + 1.0 + rank as f64);
    let letters = &letters[..letters.len().min(DEEP)];
    let ranks: std::collections::HashMap<_, _> =
        (letters.iter().map(|it| it.place)).zip(0..).collect();
    let mut fused: Vec<_> = letters
        .iter()
        .enumerate()
        .map(|(rank, it)| Found {
            place: it.place,
            score: share(rank),
            window: None,
        })
        .collect();
    for (rank, (place, start)) in near.iter().enumerate() {
        match ranks.get(place) {
            Some(by_letters) => {
                fused[*by_letters].score += share(rank);
                fused[*by_letters].window = (rank < *by_letters).then_some(*start);
            }
            None => fused.push(Found {
                place: *place,
                score: share(rank),
                window: Some(*start),
            }),
        }
    }
    fused
}

fn length(numbers: impl Iterator<Item = f32>) -> f32 {
    numbers.map(|it| it * it).sum::<f32>().sqrt()
}

/// One byte for each number. The direction of the vector is its meaning, so its length is not kept.
fn stored(vector: &[f32]) -> Result<Vec<u8>> {
    let most = vector.iter().fold(0.0_f32, |most, it| most.max(it.abs()));
    ensure!(
        most > 0.0 && vector.iter().all(|it| it.is_finite()),
        "a talk vector without a direction"
    );
    let number = |it: &f32| (it / most * 127.0).round() as i8 as u8;
    Ok(vector.iter().map(number).collect())
}

impl TalkVectorPort for SqliteTalkIndex {
    fn without_vectors(&self, limit: usize) -> StoreResult<Vec<TalkText>> {
        self.transact(TransactionBehavior::Deferred, |tx| {
            let mut select = tx.prepare(
                "SELECT id,text FROM talks
                 WHERE text<>'' AND NOT EXISTS (SELECT 1 FROM talk_vectors WHERE talk_id=talks.id)
                 ORDER BY COALESCE(said_at,seen_at) DESC,id DESC LIMIT ?1",
            )?;
            let talks = select.query_map([limit], |row| {
                Ok(TalkText {
                    id: row.get(0)?,
                    text: row.get(1)?,
                })
            })?;
            Ok(talks.collect::<rusqlite::Result<_>>()?)
        })
    }

    fn put_vectors(&self, talks: &[TalkVectors]) -> StoreResult<()> {
        self.transact(TransactionBehavior::Immediate, |tx| {
            // An id can belong to a new message after a deletion, so the text must be the same too.
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO talk_vectors(talk_id,start,vector)
                 SELECT id,?3,?4 FROM talks WHERE id=?1 AND text=?2",
            )?;
            for TalkVectors { talk, windows } in talks {
                ensure!(!windows.is_empty(), "a message without a talk vector");
                for window in windows {
                    let vector = stored(&window.vector)?;
                    insert.execute(params![talk.id, talk.text, window.start, vector])?;
                }
            }
            Ok(())
        })
    }

    fn keep_vectors_of(&self, mark: &str) -> StoreResult<()> {
        let same = |tx: &Transaction<'_>| -> Result<bool> {
            let same = "SELECT EXISTS (SELECT 1 FROM talk_vector_model WHERE mark=?1)";
            Ok(tx.query_row(same, [mark], |row| row.get(0))?)
        };
        // Most calls change nothing, and an immediate transaction would drop the corpus in the memory.
        if self.transact(TransactionBehavior::Deferred, same)? {
            return Ok(());
        }
        self.transact(TransactionBehavior::Immediate, |tx| {
            // Another thread can have done it since the look above, and the new vectors must stay.
            if same(tx)? {
                return Ok(());
            }
            tx.execute_batch("DELETE FROM talk_vectors; DELETE FROM talk_vector_model;")?;
            tx.execute("INSERT INTO talk_vector_model(mark) VALUES (?1)", [mark])?;
            Ok(())
        })
    }

    fn count_vectors(&self) -> StoreResult<(u64, u64)> {
        self.transact(TransactionBehavior::Deferred, |tx| {
            Ok(tx.query_row(
                "SELECT count(CASE WHEN EXISTS (SELECT 1 FROM talk_vectors WHERE talk_id=talks.id)
                              THEN 1 END),count(*) FROM talks WHERE text<>''",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
    }

    fn clear_vectors(&self) -> StoreResult<()> {
        self.transact(TransactionBehavior::Immediate, |tx| {
            tx.execute("DELETE FROM talk_vectors", [])?;
            Ok(())
        })
    }
}
