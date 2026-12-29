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
    sheet: Vec<Section>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Proposal {
    ask: String,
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

/// 결정 하나를 사람에게 묻는다. 결정마다 한 번만 물으므로 id 가 다시 쓰이지 않는다.
pub(in super::super) fn question(decision_id: &str, ask: &str, options: Vec<String>) -> Question {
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
                && self.sheet.iter().filter(|s| !s.folded).count() <= MAX_OPEN_SHEET_PARTS
                && self.sheet.iter().all(|s| !s.text.trim().is_empty()),
            "akra_invalid_sheet"
        );
        let revision = work
            .revision
            .checked_add(1)
            .context("akra_revision_overflow")?;
        work.check = nonempty(self.check).or_else(|| work.check.take());
        work.sheet = self
            .sheet
            .into_iter()
            .enumerate()
            .map(|(i, section)| SheetPart {
                id: format!("{id}/part/{i}"),
                title: nonempty(section.title),
                folded: section.folded,
                body: SheetBody::Text { text: section.text },
            })
            .collect();
        for (i, proposal) in self.decisions.into_iter().enumerate() {
            let by = proposal.by;
            let ask = proposal.ask.trim().to_owned();
            let answer = nonempty(proposal.answer);
            let source = nonempty(proposal.source);
            let check = nonempty(proposal.check);
            ensure!(
                !ask.is_empty() && by != DecidedBy::Past,
                "akra_invalid_decision"
            );
            if answer.is_some() {
                ensure!(
                    by == DecidedBy::Research
                        && check.is_some()
                        && facts
                            .iter()
                            .any(|fact| Some(&fact.source) == source.as_ref()),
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
            if let Some(d) = work.decisions.iter_mut().find(|d| d.ask == ask) {
                ensure!(
                    !d.locked && d.answer.is_none() && d.by == by && answer.is_some(),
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
                        .push(question(&decision_id, &ask, proposal.options));
                }
                work.decisions.push(Decision {
                    id: decision_id,
                    ask,
                    answer,
                    by,
                    source,
                    check,
                    revision,
                    locked: false,
                });
            }
        }
        let missing = |by| {
            work.decisions
                .iter()
                .any(|d| d.answer.is_none() && d.by == by)
        };
        ensure!(
            match result {
                ReceiptResult::Facts => missing(DecidedBy::Research),
                ReceiptResult::Person => missing(DecidedBy::Person),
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
