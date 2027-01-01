//! 지난 일을 물은 대상과 봇이 고른 근거가 어긋나면 답도 인용도 남기지 않는다 (#4750).
use super::super::{Card, Turn};
use super::{Action, GivenExcerpt, Question, Records};
use crate::domain::project_context::rules::{AllowedProjects, mentions_name};

const LOCKED: &str = "잠긴 프로젝트는 확인하지 않았습니다.";

pub(super) fn note_locked(text: &mut String) {
    if !text.contains(LOCKED) {
        text.push('\n');
        text.push_str(LOCKED);
    }
}

#[derive(Default)]
pub(super) struct Scope {
    named: Vec<String>,
    hidden: bool,
}

impl Scope {
    pub(super) fn for_question(q: &Question, visible: &AllowedProjects<'_>) -> Self {
        if let Some(picked) = &q.picked {
            return Self {
                named: vec![picked.clone()],
                hidden: false,
            };
        }
        Self {
            named: visible.mentioned(&q.text),
            hidden: visible.locked_names.mask(&q.text) != q.text,
        }
    }

    fn permits(&self, project: Option<&str>) -> bool {
        !self.hidden
            && (self.named.is_empty()
                || project.is_some_and(|id| self.named.iter().any(|p| p == id)))
    }
}

impl Records {
    pub(in super::super) fn unknown(&self) -> String {
        let mut text = "물으신 내용과 일치하는 기록을 확인하지 못했습니다. (출처 없음)".to_owned();
        if self.locked {
            note_locked(&mut text);
        }
        text
    }

    pub(in super::super) fn note_limits(&self, turn: &Turn, reply: &mut String) {
        if self.locked && matches!(turn.more.action, Action::Partial) {
            note_locked(reply);
        }
    }

    /// 인용 id는 호출 전체에서 유효하다. 다른 말의 근거가 섞일 수 있어 이 답의 말 번호로 다시 좁힌다.
    pub(in super::super) fn supports(&self, turn: &Turn, cards: &[Card], speech: &str) -> bool {
        match turn.more.action {
            Action::Unknown => return false,
            Action::Talk | Action::Ask => return turn.cites.is_empty(),
            Action::Plan | Action::Decide => return true,
            Action::Reply | Action::Partial => (),
        }
        let subject = turn.more.subject.trim();
        let matches = |text: &str| subject.is_empty() || mentions_name(text, subject);
        if turn.cites.is_empty() || !matches(speech) {
            return false;
        }

        let target = self.target(turn).map(|p| p.project_id.as_str());
        let applies = |id: Option<&str>| {
            target.is_none_or(|target| Some(target) == id)
                && self
                    .questions
                    .iter()
                    .map(|(q, _)| q)
                    .filter(|q| turn.heard.contains(&q.number))
                    .all(|q| q.scope.permits(id))
        };
        turn.cites.iter().all(|id| {
            if let Some(piece) = self.pieces.iter().find(|p| p.id == *id) {
                return applies(Some(&piece.read.project_id))
                    && (matches(&piece.text) || piece.ask.as_deref().is_some_and(matches));
            }
            if let Some(excerpt) = self.excerpts.iter().find(|e| e.id == *id) {
                return applies(Some(&excerpt.from.project_id)) && excerpt.quoted(turn, matches);
            }
            applies(self.now.as_deref())
                && cards
                    .iter()
                    .any(|card| card.id == *id && (subject.is_empty() || card.mentions(subject)))
        })
    }
}

impl GivenExcerpt {
    /// 이 답에 쓰는 문장을 대조한다. 원본과의 대조는 저장할 때에도 한다.
    fn quoted(&self, turn: &Turn, matches: impl Fn(&str) -> bool) -> bool {
        let mut quotes = turn
            .more
            .keep
            .iter()
            .filter(|k| k.source == self.id)
            .peekable();
        quotes.peek().is_some()
            && quotes.all(|quote| {
                let text = quote.text.trim();
                !text.is_empty() && self.text.contains(text) && matches(text)
            })
    }
}
