//! Apply one utterance as a single work revision. A delegation is scoped to
//! outstanding questions, never to budget extensions or previously made choices.
use super::super::unclean;
use super::repository::Guidance;
use super::{ListenContext, ListenService, reply, retire_chunks};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, WorkChange,
};
use crate::domain::akra_work::attempt::Attempt;
use crate::domain::akra_work::sheet::SheetBody;
use crate::domain::akra_work::{DecidedBy, Decision, Question, Said, Work};
use crate::domain::project_context::rules::MAX_PIECE_CHARS;
use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::HashSet;

/// 답이 아니라 이번 일에만 주는 맡김이다. 다음 일의 지난 결정으로 쓰지 않는다.
pub(in super::super) const DELEGATED: &str =
    "기존 설정과 권한, 예산 한도를 지키며 만드는 봇이 정합니다.";

/// 다른 글을 가리키는 말이다.
const POINTERS: [&str; 10] = [
    "지난",
    "저번",
    "그때",
    "그걸",
    "그거",
    "그것",
    "그대로",
    "그렇게",
    "처럼",
    "똑같",
];
/// 물음 없이는 무엇을 정했는지 알 수 없는 말이다. 어미가 달라도 같도록 앞만 견준다. 한 글자의 말은 `words` 가 뺀다.
const YES: [&str; 24] = [
    "좋",
    "그래",
    "그렇",
    "그러",
    "맞아",
    "맞습",
    "맞네",
    "맞지",
    "맞는",
    "아니",
    "해줘",
    "해주",
    "해요",
    "하자",
    "하죠",
    "할게",
    "하세요",
    "합시다",
    "부탁",
    "진행",
    "동의",
    "알겠",
    "이대로",
    "네네",
];
/// 앞만 견주면 다른 낱말이 되는 것이다.
const YES_IN_ENGLISH: [&str; 5] = ["yes", "ok", "okay", "no", "sure"];
pub(super) const UNCLEAR: &str = "잠긴 프로젝트의 기록을 보아야 알 수 있는 답이라 적지 않았습니다. 정하실 것을 풀어서 말씀하시거나 화면에서 골라 주세요.";
pub(super) const AS_SAID: &str =
    "\n잠긴 프로젝트의 기록도 보고 답했으므로, 정한 것에는 하신 말씀을 그대로 적었습니다.";

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Choice {
    pub decision_id: String,
    pub answer: String,
}

pub(super) fn open(work: &Work, d: &Decision) -> bool {
    !d.locked
        && d.by == DecidedBy::Person
        && d.answer.is_none()
        && work
            .questions
            .iter()
            .any(|q| q.decision_id.as_ref() == Some(&d.id))
}

/// An empty target is an unqualified delegation. Only accept a whole utterance
/// so a reply like "가격은 1천 원, 색은 만드는 봇이 정한다" stays a mixed answer.
pub(super) fn delegation(said: &Said) -> Option<&str> {
    if said.work_id.is_some() {
        return None;
    }
    let text = said
        .text
        .trim()
        .trim_end_matches(['.', '!', '。'])
        .trim_end();
    let prefix = [
        "만드는 봇이 정한다",
        "만드는 봇이 정해",
        "만드는 봇이 정해 주세요",
    ]
    .into_iter()
    .find_map(|ending| text.strip_suffix(ending))?
    .trim_end();
    let prefix = prefix
        .strip_suffix("모두")
        .or_else(|| prefix.strip_suffix("전부"))
        .unwrap_or(prefix)
        .trim_end();
    if prefix.is_empty() {
        return Some("");
    }
    ["의 물음은", "의 질문은", "의 열린 물음은", "의 열린 질문은"]
        .into_iter()
        .find_map(|suffix| prefix.strip_suffix(suffix))
        .map(str::trim)
        .filter(|target| !target.is_empty())
}

fn mentions(text: &str, term: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    !term.is_empty()
        && text
            .match_indices(term)
            .any(|(i, _)| !text[..i].ends_with(part) && !text[i + term.len()..].starts_with(part))
}

pub(super) fn named(text: &str, d: &Decision) -> bool {
    mentions(text, &d.id) || mentions(text, &d.ask)
}

/// A response can include just some of the questions. Never accept only some
/// of the ones explicitly named, or silently drop a question lost to the cap.
/// A question that the bot may not see does not block the others.
pub(super) fn complete(
    work: &Work,
    card: &super::Card,
    text: &str,
    answers: &HashSet<&String>,
) -> bool {
    let shown = |d: &&Decision| !d.locked && !card.hidden.contains(&d.id);
    work.decisions.iter().filter(shown).all(|d| {
        (!named(text, d) || answers.contains(&d.id))
            && (!open(work, d) || card.decisions.iter().any(|(id, _, _)| id == &d.id))
    })
}

/// 물음에 보인 보기를 고른 답이다. 듣는 봇의 글이 아니라 보기를 쓴 봇의 글이다.
pub(in super::super) fn is_option(work: &Work, id: &str, answer: &str) -> bool {
    let asked = |it: &&Question| it.decision_id.as_deref() == Some(id);
    let mut options = (work.questions.iter().filter(asked)).flat_map(|it| &it.options);
    options.any(|it| it.label.trim() == answer.trim())
}

/// 사람의 말 전체가 그 답이다. 말의 일부이면 듣는 봇이 고른 글이다: "로컬은 말고" 에도 "로컬" 이 있다.
pub(in super::super) fn is_said(speech: &str, answer: &str) -> bool {
    speech.trim() == answer.trim()
}

/// 사람의 말과 다른 글을 그 말로 바꾼다. 바꾼 것이 있는지 답한다. 말만 읽어서는 무엇을 정했는지 모르면 없다.
pub(super) fn as_said(work: &Work, answers: &mut [Choice], speech: &str) -> Option<bool> {
    let mut changed = false;
    for it in answers {
        if is_option(work, &it.decision_id, &it.answer) {
            continue;
        }
        let decision = work.decisions.iter().find(|d| d.id == it.decision_id)?;
        if !clear(&decision.ask, &it.answer, speech) {
            return None;
        }
        if !is_said(speech, &it.answer) {
            it.answer = speech.trim().into();
            changed = true;
        }
    }
    Some(changed)
}

/// 말에 답의 낱말이 있다. "응, 그걸로" 와 "지난번 샘플처럼" 은 다른 글을 가리킬 뿐이다: 가리키는 말과, 물음에 이미 있는 낱말은 세지
/// 않는다. 어미가 달라도 같은 낱말이도록 앞의 두 글자만 견준다.
fn clear(ask: &str, answer: &str, speech: &str) -> bool {
    let told = |word: &str| words(speech).any(|it| !points(it) && alike(it, word));
    let asked = |word: &str| words(ask).any(|it| alike(it, word));
    let elsewhere = words(speech).any(points);
    let short = words(answer).next().is_none() && speech.contains(answer.trim());
    short || words(answer).any(|it| !points(it) && told(it) && !(elsewhere && asked(it)))
}

fn alike(one: &str, other: &str) -> bool {
    one.chars().take(2).eq(other.chars().take(2))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    words.filter(|it| it.chars().nth(1).is_some())
}

fn points(word: &str) -> bool {
    POINTERS.iter().any(|it| word.contains(it))
}

fn agrees(word: &str) -> bool {
    let word = word.to_lowercase();
    YES.iter().any(|it| word.starts_with(it)) || YES_IN_ENGLISH.contains(&&*word)
}

/// 이 답을 정한 사람의 말이다. 봇이 적은 답은 그 말을 고르는 데만 쓰고 적지 않는다. 물음 없이는 뜻을 모르는 짧은 말이면 없다:
/// "응", "그렇게 해 주세요", "두 번째 걸로". 한 조각에 다 들어가지 않는 긴 말이면 답의 낱말이 가장 많은 문장이다.
pub(in super::super) fn own_words<'a>(ask: &str, answer: &str, speech: &'a str) -> Option<&'a str> {
    let mut told = words(speech).filter(|it| !points(it) && !agrees(it));
    if told.next().is_none() || !clear(ask, answer, speech) {
        return None;
    }
    let fits = |text: &&str| text.chars().count() <= MAX_PIECE_CHARS;
    let whole = speech.trim();
    if fits(&whole) {
        return Some(whole);
    }
    let shared = |text: &str| {
        let answer = words(answer).filter(|word| words(text).any(|it| alike(it, word)));
        answer.count()
    };
    let lines = whole.lines().flat_map(|it| it.split_inclusive(". "));
    let found = lines.map(|it| (shared(it), it.trim()));
    let found = found.filter(|(shared, text)| *shared > 0 && fits(text));
    found
        .max_by_key(|(shared, _)| *shared)
        .map(|(_, text)| text)
}

/// 봇은 가려진 결정이 있는지 모르므로, 그것을 바꾸라는 말이 섞였어도 말하지 못한다. 코드가 알린다.
pub(super) fn left_hidden(work: &Work, card: &super::Card) -> Option<String> {
    let hidden = |d: &&Decision| !d.locked && card.hidden.contains(&d.id);
    let count = work.decisions.iter().filter(hidden).count();
    (count > 0).then(|| {
        format!(
            "\n지금 보일 수 없는 프로젝트를 보고 정한 결정 {count}개는 바꾸지 않았습니다. 잠금을 풀면 바꿀 수 있습니다."
        )
    })
}

impl ListenService {
    /// Read all open questions, including those omitted from a bounded card.
    /// No model gets to select a work, infer consent or reopen the plan here.
    pub(super) fn delegate(
        &self,
        context: &ListenContext,
        number: u64,
        target: &str,
        now: impl Fn() -> i64,
    ) -> Result<()> {
        if let Err(issue) = context.repository {
            return self.notice(context, vec![number], issue.guidance(), now());
        }
        let mut candidates = self
            .active_works(context)?
            .into_iter()
            .filter(|w| target.is_empty() || w.id == target || w.goal.trim() == target)
            .filter(|w| w.decisions.iter().any(|d| open(w, d)));
        let at = now();
        let Some(mut work) = candidates.next() else {
            return self.notice(
                context,
                vec![number],
                "지금 맡길 수 있는 열린 물음이 없습니다.",
                at,
            );
        };
        if candidates.next().is_some() {
            return self.notice(
                context,
                vec![number],
                &format!("여러 일에 물음이 남아 있습니다. 어느 일인지 ‘{}의 물음은 모두 만드는 봇이 정한다’처럼 말씀해 주세요.", work.id),
                at,
            );
        }
        let answers: Vec<_> = work
            .decisions
            .iter()
            .filter(|d| open(&work, d))
            .map(|d| Choice {
                decision_id: d.id.clone(),
                answer: DELEGATED.into(),
            })
            .collect();
        let mut said = reply(
            context,
            vec![number],
            format!(
                "열린 물음 {}개는 만드는 봇이 정하도록 적었습니다.",
                answers.len()
            ),
            at,
        );
        said.work_id = Some(work.id.clone());
        let attempts = change_decisions(&mut work, &answers, self.ledger.as_ref())?;
        match self.ledger.save(
            &mut work,
            WorkChange {
                attempts: &attempts,
                said: Some(&said),
                receipt: None,
            },
        ) {
            // Never retarget the same delegation to new questions after a race.
            Err(AkraWorkStoreError::Stale) => self.notice(
                context,
                vec![number],
                "물음이 바뀌었습니다. 확인한 뒤 다시 말씀해 주세요.",
                at,
            ),
            other => Ok(other?),
        }
    }
}

pub(in super::super) fn change_decision(
    work: &mut Work,
    id: &str,
    answer: &str,
    ledger: &dyn AkraWorkStorePort,
) -> Result<Vec<Attempt>> {
    change_decisions(
        work,
        &[Choice {
            decision_id: id.into(),
            answer: answer.into(),
        }],
        ledger,
    )
}

pub(super) fn change_decisions(
    work: &mut Work,
    answers: &[Choice],
    ledger: &dyn AkraWorkStorePort,
) -> Result<Vec<Attempt>> {
    let mut changed = HashSet::new();
    for choice in answers {
        let decision = work
            .decisions
            .iter()
            .find(|d| d.id == choice.decision_id && !d.locked)
            .context("akra_unknown_decision")?;
        if decision.answer.as_deref() != Some(choice.answer.as_str()) {
            changed.insert(choice.decision_id.as_str());
        }
    }
    if changed.is_empty() {
        return Ok(vec![]);
    }
    work.revision = work
        .revision
        .checked_add(1)
        .context("akra_revision_overflow")?;
    for decision in &mut work.decisions {
        if !changed.contains(decision.id.as_str()) {
            continue;
        }
        let choice = answers
            .iter()
            .find(|a| a.decision_id == decision.id)
            .context("akra_unknown_decision")?;
        if let Some(before) = decision.answer.as_ref()
            && decision.borrowed.is_some()
        {
            // 확인 방법은 앞의 답을 보고 쓴 글이다. 고치기 전의 답을 나누는 봇을 거쳐 만드는 봇에게 넘기지 않는다.
            work.check = None;
            // 앞의 답을 옮겨 적은 부분은 이제 틀리다. 문장을 고치지 않고 통째로 뺀다.
            work.sheet.retain(|part| {
                let SheetBody::Text { text } = &part.body else {
                    return true;
                };
                let mut written = part.title.iter().chain([text]);
                !written.any(|it| unclean::mentions(it, before))
            });
        }
        decision.answer = Some(choice.answer.clone());
        decision.revision = work.revision;
        decision.source = Some("방금 하신 말".into());
        decision.by = DecidedBy::Person;
        decision.check = None;
    }
    work.questions.retain(|q| {
        q.decision_id
            .as_deref()
            .is_none_or(|id| !changed.contains(id))
    });
    retire_chunks(work, Some(&changed), ledger)
}

#[cfg(test)]
mod tests {
    use super::own_words;

    /// 물음에 있는 낱말은, 다른 글을 가리키는 말에서는 무엇을 정했는지 알리지 않는다.
    #[test]
    fn a_speech_that_only_points_at_the_question_decides_nothing_alone() {
        for (ask, answer, speech) in [
            (
                "키캡처럼 하루 전에 알리나",
                "키캡 문구로 하루 전",
                "응, 키캡 그대로 해 줘",
            ),
            (
                "알림을 언제 보내나",
                "알림은 하루 전",
                "알림은 그렇게 해 줘",
            ),
        ] {
            assert_eq!(own_words(ask, answer, speech), None, "{speech}");
        }
    }

    #[test]
    fn a_speech_that_is_too_long_gives_the_sentence_that_decided_the_answer() {
        let (before, after) = ("가게의 이야기 ".repeat(20), "사진은 나중에 ".repeat(20));
        let speech = format!("{before}. 체험비는 3.5만 원으로 하자. {after}");
        let decided = own_words("값", "체험비 3.5만 원", &speech);
        assert_eq!(decided, Some("체험비는 3.5만 원으로 하자."));
        assert_eq!(own_words("값", "laser", &speech), None);
    }
}
