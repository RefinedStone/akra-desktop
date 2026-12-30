use crate::domain::akra_work::attempt::{Finding, ReceiptResult};
use crate::domain::akra_work::sheet::{
    MAX_OPEN_SHEET_PARTS, MAX_SHEET_PARTS, SheetBody, SheetPart,
};
use crate::domain::akra_work::{DecidedBy, Decision, Question, QuestionOption, Work};
use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    check: String,
    decisions: Vec<Proposal>,
    #[schemars(length(max = MAX_SHEET_PARTS))]
    sheet: Vec<Section>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Proposal {
    ask: String,
    #[serde(rename = "personAsk")]
    #[schemars(length(min = 1))]
    person_ask: String,
    answer: String,
    #[schemars(with = "String")]
    by: DecidedBy,
    source: String,
    check: String,
    options: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Section {
    title: String,
    text: String,
    folded: bool,
}

const MAX_OPTIONS: usize = 4;

fn nonempty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

/// The code could not establish an answer. Ask for the desired outcome,
/// not for a fact about the implementation. This is also the fallback for
/// older ledgers and a planner that simply omits the unresolved item.
pub(in super::super) fn unresolved_question(decision: &mut Decision, position: usize) -> Question {
    // Only the topic prepared for display belongs in the fallback. Never
    // quote an investigation question or a code lookup inside another question.
    let topic = decision.ask.trim();
    let label = topic.chars().count() <= 48
        && !topic.contains(['`', '_', '/', '\\', ':', '(', ')', '\n', '\r']);
    // Older planners supplied a ready-to-ask choice instead of a topic.
    let choice = topic.ends_with("까요?") || (topic.starts_with("Should ") && topic.ends_with('?'));
    let lead = if label && choice && decision.research_ask.is_some() {
        topic.to_string()
    } else if label && !topic.contains(['?', '？']) {
        format!("‘{topic}’에서 원하는 동작이 따로 있나요?")
    } else {
        format!(
            "확인하지 못한 항목 {}에서 꼭 바꾸고 싶은 동작이 있나요?",
            position + 1
        )
    };
    let text =
        format!("{lead} 따로 정하지 않으면 기존 설정과 동작을 지키며 세부 구현만 맡길 수 있어요.");
    let original = std::mem::replace(&mut decision.ask, text.clone());
    decision.research_ask.get_or_insert(original);
    question(
        &decision.id,
        &text,
        vec!["기존 설정과 동작을 지키며 세부 구현은 만드는 봇에게 맡깁니다".into()],
    )
}

/// 결정 하나를 사람에게 묻는다. 결정마다 한 번만 물으므로 id 가 다시 쓰이지 않는다.
fn question(decision_id: &str, ask: &str, options: Vec<String>) -> Question {
    let id = format!("{decision_id}/question");
    let options = options.into_iter().filter(|label| !label.trim().is_empty());
    let options = options.enumerate().map(|(i, label)| QuestionOption {
        id: format!("{id}/{i}"),
        label,
    });
    Question {
        decision_id: Some(decision_id.into()),
        text: ask.into(),
        options: options.collect(),
        id,
    }
}

impl Plan {
    pub(super) fn apply(
        self,
        work: &mut Work,
        id: &str,
        result: ReceiptResult,
        facts: &[Finding],
    ) -> Result<()> {
        ensure!(
            self.sheet.len() <= MAX_SHEET_PARTS
                && self.sheet.iter().all(|s| !s.text.trim().is_empty()),
            "akra_invalid_sheet"
        );
        let revision = work
            .revision
            .checked_add(1)
            .context("akra_revision_overflow")?;
        work.check = nonempty(self.check).or_else(|| work.check.take());
        // 많이 펼친 것은 기획의 잘못이 아니다. 버리지 않고 뒤의 것을 접는다.
        let mut open = 0;
        work.sheet = self
            .sheet
            .into_iter()
            .enumerate()
            .map(|(i, section)| {
                open += usize::from(!section.folded);
                SheetPart {
                    id: format!("{id}/part/{i}"),
                    title: nonempty(section.title),
                    folded: section.folded || open > MAX_OPEN_SHEET_PARTS,
                    body: SheetBody::Text { text: section.text },
                }
            })
            .collect();
        for (i, proposal) in self.decisions.into_iter().enumerate() {
            let by = proposal.by;
            let ask = proposal.ask.trim().to_owned();
            let answer = nonempty(proposal.answer);
            // 봇은 한 답의 근거로 파일 여럿을 줄마다 적기도 한다.
            let sources: Vec<&str> = proposal.source.lines().map(str::trim).collect();
            let sources = sources.into_iter().filter(|it| !it.is_empty());
            let sourced = sources
                .clone()
                .all(|it| facts.iter().any(|fact| fact.source == it));
            let source = nonempty(sources.collect::<Vec<_>>().join(", "));
            let check = nonempty(proposal.check);
            ensure!(
                !ask.is_empty() && by != DecidedBy::Past,
                "akra_invalid_decision"
            );
            if answer.is_some() {
                ensure!(
                    by == DecidedBy::Research && check.is_some() && source.is_some() && sourced,
                    "akra_missing_source"
                );
            } else {
                ensure!(
                    source.is_none() && check.is_none(),
                    "akra_unanswered_decision"
                );
            }
            let asks_person = by == DecidedBy::Person && answer.is_none();
            ensure!(
                proposal.options.len() <= MAX_OPTIONS
                    && (asks_person || proposal.options.is_empty()),
                "akra_invalid_options"
            );
            let options: Vec<_> = proposal
                .options
                .into_iter()
                .filter(|label| !label.trim().is_empty())
                .collect();
            let person_ask = nonempty(proposal.person_ask).context("akra_missing_person_ask")?;
            // A reworded question still has one identity. Neither the sheet
            // nor a later split, review or hand-off should pair the short
            // answer with a different (internal) research question.
            if let Some((position, d)) = work
                .decisions
                .iter_mut()
                .enumerate()
                .find(|(_, d)| d.research_ask.as_ref().unwrap_or(&d.ask) == &ask)
            {
                if answer.is_none() {
                    // 정한 것이나 아직 모르는 것을 다시 적었다. 사람에게 돌린 것만 새 말이다.
                    if d.answer.is_none() && asks_person && d.by == DecidedBy::Research {
                        if !options.is_empty() && d.ask != person_ask {
                            d.research_ask = Some(ask.clone());
                            d.ask.clone_from(&person_ask);
                        }
                        d.by = by;
                        d.revision = revision;
                        let asked = if options.is_empty() {
                            unresolved_question(d, position)
                        } else {
                            question(&d.id, &person_ask, options)
                        };
                        work.questions.push(asked);
                    }
                    continue;
                }
                ensure!(
                    !d.locked && d.answer.is_none() && d.by == by,
                    "akra_decision_conflict"
                );
                d.answer = answer;
                d.source = source;
                d.check = check;
                d.revision = revision;
            } else {
                let decision_id = format!("{id}/decision/{i}");
                if asks_person {
                    work.questions
                        .push(question(&decision_id, &person_ask, options));
                }
                work.decisions.push(Decision {
                    id: decision_id,
                    research_ask: (ask != person_ask).then_some(ask),
                    ask: person_ask,
                    answer,
                    by,
                    source,
                    check,
                    revision,
                    locked: false,
                });
            }
        }
        ensure!(
            match result {
                // 누가 답할지는 결정이 안다. 찾지 못해 사람에게 돌린 것을 봇은 아직 조사할 것이라고 하기도 한다.
                ReceiptResult::Facts | ReceiptResult::Person =>
                    work.decisions.iter().any(|d| d.answer.is_none()),
                ReceiptResult::Small => work.decisions.is_empty(),
                ReceiptResult::Ready =>
                    work.check.is_some() && work.decisions.iter().all(|d| d.answer.is_some()),
                _ => false,
            },
            "akra_incomplete_plan"
        );
        work.revision = revision;
        Ok(())
    }
}
