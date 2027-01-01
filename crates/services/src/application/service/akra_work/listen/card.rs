//! Only the ledger's current links belong on a card. Never use a candidate,
//! the builder's explanation or a fresh GitHub request to answer a question.
use super::{Card, cut};
use crate::domain::akra_work::{Chunk, ChunkState, Decision, Said, Work, WorkStage};
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

const LIMIT: usize = 300;
const PROGRESS_ROOM: usize = 85;

#[derive(Serialize)]
pub(super) struct Progress {
    title: String,
    state: ChunkState,
    pr: Option<u64>,
}

impl Card {
    /// 지난 기록과 섞인 답에서도 봇의 종합 문장 대신 실제로 보낸 카드의 상태만 보인다.
    /// 원문 대조가 늦을 수 있으므로 지금의 진행 상황이라고 하지 않는다.
    pub(super) fn at_question(&self) -> String {
        let mut lines = vec![format!("물었을 때의 작업 · {}", self.goal)];
        match self.closed {
            Some(WorkStage::Done) => lines.push("완료한 작업입니다.".into()),
            Some(WorkStage::Stopped) => lines.push("중단한 작업입니다.".into()),
            _ => (),
        }
        for chunk in &self.chunks {
            let status = match chunk.state {
                ChunkState::Waiting => "대기 중",
                ChunkState::Building => "만드는 중",
                ChunkState::Checking => "검토 중",
                ChunkState::Fixing => "수정 중",
                ChunkState::Merged => "병합됨",
                ChunkState::Dropped => "이번 작업에서 제외됨",
            };
            let pr = chunk.pr.map(|n| format!("PR #{n} · ")).unwrap_or_default();
            lines.push(format!("{pr}{status} · {}", chunk.title));
        }
        for (_, ask, open) in &self.decisions {
            if *open {
                lines.push(format!("정할 것 · {ask}"));
            }
        }
        if !self.receipt.is_empty() {
            lines.push(format!("최근 기록 · {}", self.receipt));
        }
        lines.join("\n")
    }

    pub(super) fn mentions(&self, name: &str) -> bool {
        let found = |text: &str| crate::domain::project_context::rules::mentions_name(text, name);
        found(&self.goal)
            || found(&self.receipt)
            || self
                .decisions
                .iter()
                .any(|(_, question, _)| found(question))
            || self.chunks.iter().any(|chunk| found(&chunk.title))
    }
}

fn linked(work: &Work, chunk: &Chunk) -> Option<u64> {
    let pull = chunk.pull.as_ref()?;
    (pull.repository_id == work.repository.as_ref()?.id.0).then_some(pull.number)
}

// Stopping keeps linked PRs as history. Never bring back retired,
// unlinked chunks or treat a stopped PR as merged or closed on GitHub.
fn visible_chunks(work: &Work) -> impl Iterator<Item = &Chunk> {
    work.chunks.iter().filter(|c| {
        c.state != ChunkState::Dropped
            || (work.stage == WorkStage::Stopped && linked(work, c).is_some())
    })
}

pub(super) fn closed(work: &Work) -> bool {
    matches!(work.stage, WorkStage::Done | WorkStage::Stopped)
}

/// History stays out of normal listening. A linked number can select a
/// finished work. An unaddressed follow-up question can use the last reply
/// when there is no active work to which it might refer.
pub(super) fn select<'a>(
    works: &mut Vec<Work>,
    previous: Option<&str>,
    mut pending: impl Iterator<Item = &'a Said> + Clone,
) {
    let named: HashSet<_> = pending.clone().flat_map(|m| references(&m.text)).collect();
    let recent = previous.filter(|_| {
        works.iter().all(closed)
            && pending.next().is_some_and(|m| {
                m.work_id.is_none()
                    && references(&m.text).is_empty()
                    && m.text.trim_end().ends_with(['?', '？'])
            })
    });
    works.retain(|work| {
        !closed(work)
            || recent == Some(work.id.as_str())
            || visible_chunks(work).any(|c| linked(work, c).is_some_and(|n| named.contains(&n)))
    });
}

pub(super) fn prioritize<'a>(
    works: &mut [Work],
    pending: impl Iterator<Item = &'a Said>,
) -> HashSet<u64> {
    let mut links = HashMap::new();
    for work in works.iter() {
        for chunk in visible_chunks(work) {
            if let Some(n) = linked(work, chunk) {
                links.insert(n, work.id.clone());
            }
        }
    }
    let mut priority = Vec::new();
    for message in pending {
        let named = references(&message.text);
        let targets = message
            .work_id
            .iter()
            .chain(named.iter().filter_map(|n| links.get(n)));
        for id in targets {
            if !priority.contains(id) {
                priority.push(id.clone());
            }
        }
        if priority.len() >= 10 {
            break;
        }
    }
    works.sort_by_key(|w| {
        priority
            .iter()
            .position(|id| id == &w.id)
            .unwrap_or(usize::MAX)
    });
    links.into_keys().collect()
}

pub(super) fn missing(cards: &[Card], known: &HashSet<u64>, message: &Said) -> bool {
    message
        .work_id
        .as_ref()
        .is_some_and(|id| !cards.iter().any(|c| c.id == *id))
        || references(&message.text).iter().any(|n| {
            known.contains(n)
                && !cards
                    .iter()
                    .flat_map(|c| &c.chunks)
                    .any(|c| c.pr == Some(*n))
        })
}

fn references(speech: &str) -> Vec<u64> {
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
        let mut chunks: Vec<_> = visible_chunks(work).collect();
        let rank_chunk = |c: &&Chunk| {
            if let Some(order) =
                linked(work, c).and_then(|n| references.iter().position(|r| *r == n))
            {
                (0, order)
            } else if matches!(
                c.state,
                ChunkState::Building | ChunkState::Checking | ChunkState::Fixing
            ) {
                (1, 0)
            } else if c.state == ChunkState::Merged {
                (2, 0)
            } else {
                (3, 0)
            }
        };
        chunks.sort_by_key(rank_chunk);
        if self.closed.is_some() {
            self.add_chunks(work, &chunks)?;
            return Ok(true);
        }
        let mut choices: Vec<_> = work.decisions.iter().filter(|d| !d.locked).collect();
        let rank = |d: &&Decision| {
            if super::decisions::named(speech, d) {
                0
            } else if super::decisions::open(work, d) {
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
        let explicit = chunks.partition_point(|c| rank_chunk(c).0 == 0);
        let first = choices.partition_point(|d| rank(d) <= 2);
        self.add_chunks(work, &chunks[..explicit])?;
        self.add_decisions(work, &choices[..first], true)?;
        let shown = explicit.max(1).min(chunks.len());
        self.add_chunks(work, &chunks[explicit..shown])?;
        self.add_decisions(work, &choices[first..], false)?;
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

    fn add_decisions(
        &mut self,
        work: &Work,
        decisions: &[&Decision],
        priority: bool,
    ) -> Result<()> {
        for d in decisions {
            self.decisions.push((
                d.id.clone(),
                cut(&d.ask, 32),
                super::decisions::open(work, d),
            ));
            self.omitted -= 1;
            if priority && !self.fits()? {
                // Keep a useful goal. Spend space on open questions before
                // the last receipt, counting JSON escapes in the real input.
                let mut excess = serde_json::to_string(&*self)?
                    .chars()
                    .count()
                    .saturating_sub(LIMIT);
                for (field, min) in [(&mut self.receipt, 0), (&mut self.goal, 12)] {
                    let length = field.chars().count();
                    let remove = excess.min(length.saturating_sub(min));
                    *field = cut(field, length - remove);
                    excess -= remove;
                }
            }
            if !self.fits()? {
                self.decisions.pop();
                self.omitted += 1;
            }
        }
        Ok(())
    }
}
