//! 지난 일의 답은 사람이 실제로 열 수 있는 인용에서만 만든다 (#4780).
use super::super::{Card, Turn};
use super::{Action, GivenExcerpt, PieceStatus, ReadPiece, Records, evidence};
use crate::domain::project_context::rules::{MAX_PIECE_CHARS, mentions_name};

/// 원문 확인이 끝날 때까지 봇의 종합 문장이나 확인 전의 토막은 보관하지 않는다.
#[derive(Default)]
pub(in super::super) struct SourceReply {
    cards: Vec<String>,
    other_projects: Vec<(String, String)>,
    partial: bool,
    locked: bool,
}

impl Records {
    pub(in super::super) fn source_reply(&self, turn: &Turn, cards: &[Card]) -> SourceReply {
        let other_projects = self
            .projects
            .iter()
            .filter(|p| !p.now)
            .map(|p| (p.project_id.clone(), p.name.clone()))
            .collect();
        SourceReply {
            cards: cards
                .iter()
                .filter(|card| turn.cites.contains(&card.id))
                .map(Card::at_question)
                .collect(),
            other_projects,
            partial: matches!(turn.more.action, Action::Partial),
            locked: self.locked,
        }
    }

    /// 인용 직전에 잘린 이름을 **토막에서** 복구한다. 뒤의 대상·잠금 검사와 원문 대조도
    /// 그 이름을 포함한 문장으로 한다. 질문이나 프로젝트 이름에서 글을 가져오지 않는다.
    pub(in super::super) fn include_subject(&self, turn: &mut Turn) {
        let subject = turn.more.subject.trim();
        if subject.is_empty() || !matches!(turn.more.action, Action::Reply | Action::Partial) {
            return;
        }
        for keep in &mut turn.more.keep {
            let quote = keep.text.trim();
            if quote.is_empty()
                || mentions_name(quote, subject)
                || !turn.cites.contains(&keep.source)
            {
                continue;
            }
            if let Some(excerpt) = self.excerpts.iter().find(|e| e.id == keep.source)
                && let Some(line) = excerpt.named_line(subject, quote)
            {
                keep.text = line.to_owned();
            }
        }
    }
}

impl GivenExcerpt {
    fn named_line(&self, subject: &str, quote: &str) -> Option<&str> {
        if self.text.matches(quote).count() != 1 {
            return None;
        }
        let line = self.text.lines().find(|line| line.contains(quote))?.trim();
        let between = line.strip_prefix(subject)?.strip_suffix(quote)?;
        let direct = !between.is_empty() && matches!(between.trim(), "" | ":" | "：");
        (direct && line.chars().count() <= MAX_PIECE_CHARS).then_some(line)
    }
}

impl SourceReply {
    /// 맞는 인용 하나는 같은 답 안의 다른 주장까지 증명하지 않는다. 확인된 글만
    /// 출처별로 나열한다. 먼저 온 답과 기다렸다가 온 답에 같은 규칙을 쓴다.
    pub(in super::super) fn render(&self, read: &[ReadPiece]) -> String {
        let mut lines = Vec::new();
        for piece in read {
            let project = self
                .other_projects
                .iter()
                .find(|(id, _)| id == &piece.project_id);
            let line = match project {
                Some((_, name)) if !mentions_name(&piece.text, name) => {
                    format!("{name} · {}", piece.text)
                }
                _ => piece.text.clone(),
            };
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        let mut text = lines.join("\n");
        if read.iter().any(|p| {
            matches!(
                p.status,
                PieceStatus::NeedsReview | PieceStatus::SourceMissing
            )
        }) {
            text.push_str("\n원문의 최신 상태를 확인하지 못해 지금은 다를 수 있습니다.");
        }
        if self.partial {
            text.push_str("\n나머지는 기록에서 확인하지 못했습니다.");
            if self.locked {
                evidence::note_locked(&mut text);
            }
        }
        for card in &self.cards {
            text.push_str("\n\n");
            text.push_str(card);
        }
        text
    }
}
