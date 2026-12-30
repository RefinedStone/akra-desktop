//! Only the ledger's current links belong on a card. Never use a candidate,
//! the builder's explanation or a fresh GitHub request to answer a question.
use super::{Card, cut};
use crate::domain::akra_work::{Chunk, ChunkState, Decision, Work};
use anyhow::Result;
use serde::Serialize;

const LIMIT: usize = 300;
const PROGRESS_ROOM: usize = 85;

#[derive(Serialize)]
pub(super) struct Progress {
    title: String,
    state: ChunkState,
    pr: Option<u64>,
}

fn linked(work: &Work, chunk: &Chunk) -> Option<u64> {
    let pull = chunk.pull.as_ref()?;
    (pull.repository_id == work.repository.as_ref()?.id).then_some(pull.number)
}

pub(super) fn mentioned(work: &Work, numbers: &[u64]) -> bool {
    work.chunks.iter().any(|c| {
        c.state != ChunkState::Dropped && linked(work, c).is_some_and(|n| numbers.contains(&n))
    })
}

pub(super) fn references(speech: &str) -> Vec<u64> {
    speech
        .split('#')
        .skip(1)
        .filter_map(|s| {
            let digits = s.trim_start().split(|c: char| !c.is_ascii_digit()).next()?;
            digits.parse().ok()
        })
        .collect()
}

impl Card {
    fn fits(&self) -> Result<bool> {
        Ok(serde_json::to_string(self)?.chars().count() <= LIMIT)
    }

    pub(super) fn fill(&mut self, work: &Work, speech: &str) -> Result<bool> {
        // JSON escaping counts too. Leave room for the first link or decision.
        let size = serde_json::to_string(self)?.chars().count();
        let mut trim = size.saturating_sub(LIMIT - PROGRESS_ROOM);
        for field in [&mut self.receipt, &mut self.goal] {
            let length = field.chars().count();
            let remove = trim.min(length.saturating_sub(12));
            *field = cut(field, length - remove);
            trim -= remove;
        }
        if !self.fits()? {
            return Ok(false);
        }
        let references = references(speech);
        let mut chunks: Vec<_> = work
            .chunks
            .iter()
            .filter(|c| c.state != ChunkState::Dropped)
            .collect();
        let rank_chunk = |c: &&Chunk| {
            if linked(work, c).is_some_and(|n| references.contains(&n)) {
                0
            } else if matches!(
                c.state,
                ChunkState::Building | ChunkState::Checking | ChunkState::Fixing
            ) {
                1
            } else if c.state == ChunkState::Merged {
                2
            } else {
                3
            }
        };
        chunks.sort_by_key(rank_chunk);
        let mut choices: Vec<_> = work.decisions.iter().filter(|d| !d.locked).collect();
        let rank = |d: &&Decision| {
            if speech.contains(&d.id) {
                0
            } else if speech.contains(&d.ask) {
                1
            } else if d.answer.is_none() {
                2
            } else if d
                .ask
                .split_whitespace()
                .any(|word| word.chars().count() > 1 && speech.contains(word))
            {
                3
            } else {
                4
            }
        };
        choices.sort_by_key(rank);
        // Put explicitly addressed PRs ahead of questions. Keep one current
        // chunk visible without displacing all the editable decisions.
        let explicit = chunks.partition_point(|c| rank_chunk(c) == 0);
        let first = choices.partition_point(|d| rank(d) <= 2);
        self.add_chunks(work, &chunks[..explicit])?;
        self.add_decisions(&choices[..first])?;
        let shown = explicit.max(1).min(chunks.len());
        self.add_chunks(work, &chunks[explicit..shown])?;
        self.add_decisions(&choices[first..])?;
        self.add_chunks(work, &chunks[shown..])?;
        Ok(true)
    }

    fn add_chunks(&mut self, work: &Work, chunks: &[&Chunk]) -> Result<()> {
        for c in chunks {
            self.chunks.push(Progress {
                title: cut(&c.title, 20),
                state: c.state,
                pr: linked(work, c),
            });
            if !self.fits()? && self.chunks.len() == 1 {
                self.chunks[0].title.clear();
            }
            if !self.fits()? {
                self.chunks.pop();
            }
        }
        Ok(())
    }

    fn add_decisions(&mut self, decisions: &[&Decision]) -> Result<()> {
        for d in decisions {
            self.decisions.push((d.id.clone(), cut(&d.ask, 32)));
            self.omitted -= 1;
            if !self.fits()? {
                self.decisions.pop();
                self.omitted += 1;
            }
        }
        Ok(())
    }
}
