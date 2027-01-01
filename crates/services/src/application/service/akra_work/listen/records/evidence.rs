//! 지난 일을 물은 대상과 봇이 고른 근거가 어긋나면 답도 인용도 남기지 않는다 (#4750).
use super::super::{Card, Turn};
use super::calendar::{Period, Periods};
use super::{Action, GivenExcerpt, Project, Projects, Records};
use crate::domain::project_context::rules::{is_project, mentions_name};
use std::collections::BTreeSet;

const LOCKED: &str = "잠긴 프로젝트는 확인하지 않았습니다.";

pub(super) fn note_locked(text: &mut String) {
    if !text.contains(LOCKED) {
        text.push('\n');
        text.push_str(LOCKED);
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
    pub(in super::super) fn supports(&self, turn: &mut Turn, cards: &[Card], speech: &str) -> bool {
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
        turn.more.periods = Periods::asked(self, turn, speech);
        let periods = &turn.more.periods;

        let mut owners = BTreeSet::new();
        for id in &turn.cites {
            if let Some(piece) = self.pieces.iter().find(|p| p.id == *id) {
                if (!matches(&piece.text) && !piece.ask.as_deref().is_some_and(matches))
                    || !Period::matches(
                        periods.for_project(&piece.read.project_id),
                        &piece.text,
                        piece.read.said_at,
                    )
                {
                    return false;
                }
                owners.insert(Some(piece.read.project_id.as_str()));
            } else if let Some(excerpt) = self.excerpts.iter().find(|e| e.id == *id) {
                if !excerpt.quoted(turn, |text| {
                    matches(text)
                        && Period::matches(
                            periods.for_project(&excerpt.from.project_id),
                            text,
                            excerpt.from.said_at,
                        )
                }) {
                    return false;
                }
                owners.insert(Some(excerpt.from.project_id.as_str()));
            } else if cards
                .iter()
                .any(|card| card.id == *id && (subject.is_empty() || card.mentions(subject)))
            {
                owners.insert(self.now.as_deref());
            } else {
                return false;
            }
        }
        self.matches_projects(turn, &owners)
    }

    fn matches_projects(&self, turn: &Turn, owners: &BTreeSet<Option<&str>>) -> bool {
        let mut named = BTreeSet::new();
        for (q, _) in self
            .questions
            .iter()
            .filter(|(q, _)| turn.heard.contains(&q.number))
        {
            // 한 답 안에서 잠긴 대상에 관한 문장만 떼어 낼 수 없다. 이 답은 보류하고 다른 답은 그대로 처리한다.
            let Some(scope) = &q.scope else { return false };
            named.extend(scope.iter().map(|id| Some(id.as_str())));
        }
        if let Some(target) = self.target(turn) {
            let target = Some(target.project_id.as_str());
            if !owners.contains(&target) {
                return false;
            }
            if named.is_empty() {
                named.insert(target);
            }
        }
        // 지목이 없을 때는 여러 프로젝트에서 답할 수 있다. 있으면 무관한 출처는 하나도 허용하지 않고,
        // 전부 확인한 답은 지목한 프로젝트마다 근거가 있어야 한다.
        named.is_empty()
            || (owners.is_subset(&named)
                && (matches!(turn.more.action, Action::Partial) || named.is_subset(owners)))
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
                !text.is_empty() && self.contains_statement(text) && matches(text)
            })
    }

    /// 30만원 중 '3'이나 '3만원이 아니다' 중 '3만원'처럼 잘라 답하지 않는다.
    fn contains_statement(&self, text: &str) -> bool {
        self.text.match_indices(text).any(|(start, _)| {
            let before = &self.text[..start];
            let after = &self.text[start + text.len()..];
            if before.ends_with(char::is_alphanumeric) && text.starts_with(char::is_alphanumeric) {
                return false;
            }
            if text.ends_with(['.', '!', '?', '。', '！', '？']) {
                return !after.starts_with(|c: char| c.is_ascii_digit());
            }
            let rest = after.trim_start_matches([' ', '\t']);
            rest.is_empty()
                || rest.starts_with(['\n', '\r', '!', '?', '。', '！', '？'])
                || rest
                    .strip_prefix('.')
                    .is_some_and(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
        })
    }
}

/// 기다리는 동안 잊고 다시 등록한 프로젝트는 열려 있어도 원래의 출처가 아니다.
/// 짧은 표지가 여럿을 가리킬 수 있어 대조 전후에 가리키는 모든 프로젝트와 세대가 같아야 한다.
pub(in super::super) fn same_sources(
    generations: &[(String, u64)],
    known: &[Project],
    seen: &Projects,
) -> bool {
    if seen.is_empty() {
        return true;
    }
    let relevant = |id: &str| seen.iter().any(|mark| is_project(mark, id));
    let original = generations.iter().filter(|(id, _)| relevant(id));
    let current = known.iter().filter(|p| relevant(&p.id));
    let before: BTreeSet<_> = original.map(|(id, generation)| (id, *generation)).collect();
    let after: BTreeSet<_> = current.map(|p| (&p.id, p.generation)).collect();
    before == after
}

#[test]
fn a_reused_id_cannot_supply_a_late_source_even_with_a_shared_short_id() {
    let project = |id: &str| Project {
        id: id.into(),
        name: id.into(),
        aliases: vec![],
        places: vec![],
        locked: false,
        generation: 4,
    };
    let mut known = [
        project("left-12345678"),
        project("right-12345678"),
        project("unrelated"),
    ];
    let before: Vec<_> = known
        .iter()
        .map(|it| (it.id.clone(), it.generation))
        .collect();
    let seen = Projects::from(["12345678".to_owned()]);
    known[2].generation += 1;
    assert!(same_sources(&before, &known, &seen));
    assert!(!same_sources(&before, &known[..1], &seen));
    assert!(!same_sources(&before[..1], &known, &seen));
    known[1].generation += 1;
    assert!(!same_sources(&before, &known, &seen));
    let just_one = Projects::from([known[0].id.clone()]);
    assert!(same_sources(&before, &known, &just_one));
}
