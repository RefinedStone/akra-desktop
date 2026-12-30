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
            if let Some(d) = work.decisions.iter_mut().find(|d| d.ask == ask) {
                if answer.is_none() {
                    // 정한 것이나 아직 모르는 것을 다시 적었다. 사람에게 돌린 것만 새 말이다.
                    if d.answer.is_none() && asks_person && d.by == DecidedBy::Research {
                        d.by = by;
                        d.revision = revision;
                        let asked = question(&d.id, &ask, proposal.options);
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
