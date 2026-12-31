//! The search before the speed change copied every allowed document into a second FTS5 index, for each scope. It stays
//! here as the answer key: the same records and questions must give the same words, weights, order and scores.
use super::*;
use rusqlite::Connection;

/// A fixed sequence of numbers.
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % limit
    }

    /// Small numbers are frequent.
    fn low(&mut self, limit: usize) -> usize {
        self.below(limit).min(self.below(limit)) * self.below(limit) / limit
    }
}

const COMMON: [&str; 30] = [
    "어떻게",
    "하기로",
    "했습니다",
    "확인",
    "파일",
    "시험",
    "그리고",
    "없습니다",
    "다음",
    "수정",
    "결과",
    "오류",
    "실행",
    "화면",
    "설정",
    "추가",
    "이제",
    "먼저",
    "the",
    "to",
    "and",
    "test",
    "file",
    "fix",
    "error",
    "run",
    "이것",
    "정했지",
    "언제",
    "다시",
];

/// An invented Korean word. Words with near numbers share syllables.
fn invented(number: usize) -> String {
    let syllable = |at: usize| char::from_u32(0xAC00 + (at * 37 % 399 * 28) as u32).unwrap();
    [number % 97, number / 97 + 100, number % 53 + 200]
        .map(syllable)
        .iter()
        .collect()
}

pub(super) fn folder(at: usize) -> String {
    format!("folder-{at:03}")
}

/// Talks of the same folder share words and names, and a few folders have most of the talks.
pub(super) fn records(talks: usize, lines: usize, folders: usize) -> Vec<Vec<IndexedTalk>> {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let projects: Vec<_> = (0..talks).map(|_| dice.low(folders)).collect();
    let share = lines / talks;
    let talks = (0..talks).map(|at| {
        // Two talks of one project, one of each provider, have the same id.
        let (pair, project) = (at / 2, projects[at / 2]);
        let word = |dice: &mut Dice| match dice.below(10) {
            0..=4 => COMMON[dice.low(COMMON.len())].to_owned(),
            5 | 6 => invented(project * 40 + dice.low(40)),
            7 => invented(5_000 + at * 10 + dice.below(10)),
            8 => format!("Name_{project}_{}", dice.low(60)),
            _ => format!("{}", dice.low(4_000)),
        };
        let lines = (0..share).map(|line| {
            let words = match dice.below(20) {
                0 => 0,
                1..=11 => 3 + dice.below(25),
                12..=17 => 20 + dice.below(60),
                _ => 80 + dice.below(400),
            };
            let text: Vec<_> = (0..words).map(|_| word(&mut dice)).collect();
            let mut talk = talk(&folder(project), &format!("{line:05}"), &text.join(" "));
            talk.source_id = format!("talk-{pair:05}");
            talk.provider = [TalkProvider::Codex, TalkProvider::Claude][at % 2];
            // Some words have the same time, and some have none.
            talk.said_at = (line % 7 != 0).then_some((at * 1_000 + line / 3) as i64);
            talk
        });
        lines.collect()
    });
    talks.collect()
}

pub(super) fn questions(folders: usize) -> Vec<Vec<String>> {
    let mut dice = Dice(42);
    let mut questions: Vec<_> = (0..24)
        .map(|at| {
            let project = dice.low(folders);
            let mut words = vec![format!("{}은", invented(project * 40 + dice.low(10)))];
            match at % 4 {
                0 => words.push(format!("name_{project}_{}", dice.low(10))),
                1 => words.push(invented(5_000 + dice.below(500))),
                2 => words.push(COMMON[dice.below(COMMON.len())].to_owned()),
                _ => {}
            }
            words.join(" ") + " 어떻게 하기로 했지? 언제 정했지"
        })
        .collect();
    questions.extend(["어떻게", "the THE the", "없는낱말", "가 a !", ""].map(String::from));
    let words = |question: String| question.split_whitespace().map(str::to_owned).collect();
    questions.into_iter().map(words).collect()
}

/// Project, provider with talk, and item.
pub(super) type Address = (String, String, String);

struct Said {
    address: Address,
    talk: usize,
    at: i64,
}

/// The former index of one scope.
pub(super) struct Before {
    connection: Connection,
    documents: Vec<Said>,
    talks: usize,
}

impl Before {
    pub(super) fn read(tx: &Transaction<'_>, allowed: &[String]) -> Result<Self> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            r#"BEGIN; CREATE VIRTUAL TABLE scoped_fts USING fts5(tokens, tokenize="unicode61 tokenchars '_'" );"#,
        )?;
        let mut select = tx.prepare(
            "SELECT talk_fts.tokens,talks.project_id,talks.provider || ':' || talks.source_id,talks.item_id,COALESCE(talks.said_at,talks.seen_at)
             FROM talks JOIN talk_fts ON talk_fts.rowid=talks.id
             WHERE talks.project_id IN (SELECT value FROM json_each(?1))
             ORDER BY talks.project_id,talks.provider,talks.source_id,talks.item_id",
        )?;
        let mut rows = select.query([serde_json::to_string(allowed)?])?;
        let mut insert =
            connection.prepare("INSERT INTO scoped_fts(rowid,tokens) VALUES (?1,?2)")?;
        let (mut documents, mut talk) = (Vec::<Said>::new(), 0);
        while let Some(row) = rows.next()? {
            let address: Address = (row.get(1)?, row.get(2)?, row.get(3)?);
            if documents.last().is_none_or(|it| it.address.1 != address.1) {
                talk += 1;
            }
            let at = row.get(4)?;
            documents.push(Said { address, talk, at });
            insert.execute(params![documents.len(), row.get::<_, String>(0)?])?;
        }
        drop(insert);
        connection.execute_batch("COMMIT;")?;
        Ok(Self {
            connection,
            documents,
            talks: talk,
        })
    }

    fn matches(&self, term: &str) -> Result<Vec<(usize, f64)>> {
        let mut select = self
            .connection
            .prepare("SELECT rowid,-bm25(scoped_fts) FROM scoped_fts WHERE scoped_fts MATCH ?1")?;
        let rows = select.query_map([format!("\"{term}\"")], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn talks_of(&self, found: &[(usize, f64)]) -> usize {
        let talks = found.iter().map(|(row, _)| self.documents[row - 1].talk);
        talks.collect::<BTreeSet<_>>().len()
    }

    pub(super) fn weigh(&self, terms: &[String]) -> Result<Vec<Vec<TalkTerm>>> {
        let weigh = |token: Token| {
            let found = self.matches(&token.text)?;
            Ok(TalkTerm {
                text: token.text,
                weight: rarity(self.talks_of(&found), self.talks)
                    * rarity(found.len(), self.documents.len()),
                in_talks: !found.is_empty(),
            })
        };
        let terms = terms
            .iter()
            .map(|term| tokens(term).into_iter().map(weigh).collect());
        terms.collect()
    }

    pub(super) fn find(&self, terms: &[String], limit: usize) -> Result<Vec<(&Address, f64)>> {
        let mut scores = vec![0.0; self.documents.len()];
        for (term, share) in shares(terms) {
            let found = self.matches(&term)?;
            let weight = share * rarity(self.talks_of(&found), self.talks);
            for (row, score) in found {
                scores[row - 1] += weight * score;
            }
        }
        let mut ranked: Vec<_> = std::iter::zip(&self.documents, scores)
            .filter(|(_, score)| *score > 0.0)
            .collect();
        ranked.sort_by(|(one, a), (other, b)| b.total_cmp(a).then(other.at.cmp(&one.at)));
        ranked.truncate(limit);
        Ok(ranked
            .into_iter()
            .map(|(document, score)| (&document.address, score))
            .collect())
    }
}

/// Some platforms multiply and add in one step in C, so the last bits can differ.
fn same(one: f64, other: f64) -> bool {
    (one - other).abs() <= other.abs() * 1e-12
}

/// Each question asks for the scopes in order, so a narrower scope uses what the wider one read.
fn assert_same_as_before(index: &SqliteTalkIndex, scopes: &[&[String]], questions: &[Vec<String>]) {
    let read = |scope: &&[String]| {
        let read = |tx: &Transaction<'_>| Before::read(tx, scope);
        index.transact(TransactionBehavior::Deferred, read).unwrap()
    };
    let before: Vec<_> = scopes.iter().map(read).collect();
    for terms in questions {
        for (allowed, before) in std::iter::zip(scopes, &before) {
            let weighed = index.weigh(allowed, terms).unwrap();
            // A question without any token has no answer, not even an empty place for each term.
            let expected = match shares(terms).is_empty() {
                true => Vec::new(),
                false => before.weigh(terms).unwrap(),
            };
            let texts = |words: &[Vec<TalkTerm>]| -> Vec<Vec<_>> {
                let term = |it: &TalkTerm| (it.text.clone(), it.in_talks);
                let words = words.iter();
                words.map(|it| it.iter().map(term).collect()).collect()
            };
            assert_eq!(texts(&weighed), texts(&expected));
            for (one, other) in std::iter::zip(weighed.concat(), expected.concat()) {
                assert!(same(one.weight, other.weight), "{one:?} {other:?}");
            }
            for limit in [10, 5_000] {
                let request = TalkSearch {
                    allowed_projects: allowed.to_vec(),
                    terms: terms.clone(),
                    meaning: None,
                    talks: None,
                    limit,
                    excerpt_chars: 400,
                };
                let found = index.find(&request).unwrap();
                let expected = before.find(terms, limit).unwrap();
                assert_eq!(found.len(), expected.len(), "{terms:?}");
                for (one, (address, score)) in std::iter::zip(found, expected) {
                    let it = one.excerpt;
                    let talk = source_key(it.provider, &it.source_id);
                    assert_eq!(&(it.project_id, talk, it.item_id), address, "{terms:?}");
                    assert!(same(one.score, score), "{terms:?} {} {score}", one.score);
                }
            }
        }
    }
}

#[test]
fn every_scope_finds_and_weighs_the_same_as_before() {
    const FOLDERS: usize = 9;
    let home = Home::new();
    let index = home.open();
    let records = records(40, 600, FOLDERS);
    for talk in &records {
        index.put(talk, &checkpoint(&talk[0])).unwrap();
    }
    let questions = questions(FOLDERS);
    let all: Vec<_> = (0..FOLDERS).map(folder).collect();
    let open: Vec<_> = all.iter().filter(|it| **it != folder(1)).cloned().collect();
    let scopes = [&all[..], &open, &all[..2], &all[..1], &all[1..4]];
    assert_same_as_before(&index, &scopes, &questions);

    // Words that changed, went away, or are longer than FTS5 keeps leave nothing in the numbers.
    let kept = records.iter().find(|it| it[0].project_id == folder(0));
    let mut changed: Vec<_> = kept.unwrap().iter().step_by(3).cloned().collect();
    for talk in &mut changed {
        talk.text = format!("{} {}", COMMON[0], "a".repeat(LONGEST_TERM + 5));
    }
    index.put(&changed, &checkpoint(&changed[0])).unwrap();
    index.clear(Some(&folder(3))).unwrap();
    let forgotten = ForgottenProject {
        project_id: folder(2),
        generation: 1,
        source_ids: vec![],
    };
    index.forget(&forgotten).unwrap();
    let mut questions = questions;
    questions.push(vec!["a".repeat(LONGEST_TERM + 9)]);
    assert_same_as_before(&index, &[&open, &all[..1]], &questions);
}
