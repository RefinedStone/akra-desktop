use super::super::dot_throw::reference;
use super::super::unclean::{clear_sheet, mentions};
use super::super::{PastAnswer, PastContext};
use crate::domain::akra_work::attempt::{Finding, ReceiptResult};
use crate::domain::akra_work::sheet::{
    FactRow, MAX_OPEN_SHEET_PARTS, MAX_SHEET_PARTS, SheetBody, SheetPart,
};
use crate::domain::akra_work::{DecidedBy, Decision, Question, QuestionOption, Work};
use crate::domain::project_context::rules::{seen_by_writer, unmarked};
use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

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
    let lead = if label && !topic.contains(['?', '？']) {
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
        self.apply_with_past(work, id, result, facts, &[])
    }

    fn apply_with_past(
        self,
        work: &mut Work,
        id: &str,
        result: ReceiptResult,
        facts: &[Finding],
        borrowed: &[(String, PastAnswer)],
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
        clear_sheet(work);
        let kept = std::mem::take(&mut work.sheet);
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
            .chain(kept)
            .collect();
        for (i, proposal) in self.decisions.into_iter().enumerate() {
            let by = proposal.by;
            let ask = proposal.ask.trim().to_owned();
            let answer = nonempty(proposal.answer);
            let past = borrowed
                .iter()
                .find(|(name, _)| name == &ask)
                .map(|(_, answer)| answer);
            let reference = past.map(|answer| reference(&answer.piece));
            if by == DecidedBy::Past {
                let past = past.context("akra_unoffered_past")?;
                ensure!(
                    answer.as_ref() == Some(&past.piece.text)
                        && proposal.source == past.piece.source_ref,
                    "akra_past_mismatch"
                );
            }
            // 봇은 한 답의 근거로 파일 여럿을 줄마다 적기도 한다.
            let sources: Vec<&str> = proposal.source.lines().map(str::trim).collect();
            let sources = sources.into_iter().filter(|it| !it.is_empty());
            let sourced = sources
                .clone()
                .all(|it| facts.iter().any(|fact| fact.source == it));
            let source = if let Some(past) = past {
                Some(past.piece.source_ref.clone())
            } else {
                nonempty(sources.collect::<Vec<_>>().join(", "))
            };
            let check = nonempty(proposal.check);
            ensure!(
                !ask.is_empty() && (by != DecidedBy::Past || past.is_some()),
                "akra_invalid_decision"
            );
            if answer.is_some() {
                ensure!(
                    ((by == DecidedBy::Research && sourced)
                        || (by == DecidedBy::Past && past.is_some()))
                        && check.is_some()
                        && source.is_some(),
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
            // A bare code lookup sometimes arrives in the person slot. No option,
            // different display question or borrowed choice can take this route.
            let lookup = asks_person
                && options.is_empty()
                && person_ask == ask
                && work.repository.is_some()
                && super::super::technical::lookup(&ask);
            let asks_person = asks_person && !lookup;
            let by = if lookup { DecidedBy::Research } else { by };
            let existing = work
                .decisions
                .iter()
                .position(|d| d.research_ask.as_ref().unwrap_or(&d.ask) == &ask);
            // 조사 뒤 봇이 내부 이름만 바꿔 이미 빌린 답을 다시 내기도 한다.
            // 물음과 조각이 같을 때만 원래 ID와 확인 방법을 지킨다.
            if by == DecidedBy::Past
                && let Some((position, prior)) = work
                    .decisions
                    .iter()
                    .enumerate()
                    .find(|(_, d)| d.ask.trim() == person_ask.trim() && d.borrowed == reference)
            {
                ensure!(
                    existing.is_none_or(|other| other == position)
                        && prior.by == DecidedBy::Past
                        && !prior.locked
                        && prior.answer == answer
                        && prior.source == source,
                    "akra_decision_conflict"
                );
                continue;
            }
            if let Some(position) = existing {
                let d = &mut work.decisions[position];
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
                    !d.locked && d.answer.is_none() && (d.by == by || by == DecidedBy::Past),
                    "akra_decision_conflict"
                );
                if by == DecidedBy::Past {
                    d.by = by;
                    d.borrowed = reference;
                    work.questions
                        .retain(|question| question.decision_id.as_ref() != Some(&d.id));
                }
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
                    borrowed: reference,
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

pub(in super::super) const PAST_SUMMARY: &str = "/past-summary";

fn fact(name: &str, value: String, source: &str) -> FactRow {
    FactRow::Value {
        name: name.into(),
        value,
        source: source.into(),
        mark: None,
    }
}

/// 빌린 결정과 채운 수, 고친 수는 한 장에 적어 두지 않고 읽을 때마다 결정에서 보인다. 다시 기획해 한 장이 바뀌어도 남는다.
pub(in super::super) fn show_past(work: &mut Work) {
    let borrowed = || work.decisions.iter().filter(|it| it.borrowed.is_some());
    let count = |by| borrowed().filter(|it| it.by == by).count();
    let (filled, corrected) = (count(DecidedBy::Past), count(DecidedBy::Person));
    let counts = format!("채움 {filled}개 · 고침 {corrected}개");
    let mut rows = vec![fact("지난 결정", counts, "")];
    rows.extend(borrowed().map(row));
    let mut parts = work.sheet.iter_mut();
    if let Some(part) = parts.find(|part| part.id.ends_with(PAST_SUMMARY)) {
        if let SheetBody::Facts { rows: found } = &mut part.body {
            found.splice(0..0, rows);
        }
    } else if rows.len() > 1 {
        work.sheet.push(past_summary(&work.id, rows));
    }
}

/// 답은 화면이 결정에서 읽는다. 글로 옮겨 적으면 사람이 고친 뒤에도 앞의 답이 남는다.
fn row(decision: &Decision) -> FactRow {
    FactRow::Decision {
        decision_id: decision.id.clone(),
    }
}

fn past_summary(id: &str, rows: Vec<FactRow>) -> SheetPart {
    SheetPart {
        id: format!("{id}{PAST_SUMMARY}"),
        title: Some("지난 기획에서 확인한 물음".into()),
        folded: true,
        body: SheetBody::Facts { rows },
    }
}

/// 기존 모양은 그대로 두고, 실제 지난 물음을 줄 때만 더한 계약이다.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ContextPlan {
    plan: Plan,
    coverage: Vec<Coverage>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Coverage {
    number: usize,
    decision: String,
    why: String,
    piece_id: String,
    project_id: String,
}

impl ContextPlan {
    pub(super) fn apply(
        mut self,
        work: &mut Work,
        id: &str,
        result: ReceiptResult,
        facts: &[Finding],
        past: &PastContext<'_>,
    ) -> Result<Vec<Finding>> {
        ensure!(
            self.plan.sheet.len() < MAX_SHEET_PARTS,
            "akra_past_sheet_full"
        );
        let mut seen = BTreeSet::new();
        let mut borrowed: Vec<(String, PastAnswer)> = Vec::new();
        let mut skipped = Vec::new();
        let mut findings = Vec::new();
        let mut previous_options: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut asks = BTreeSet::new();
        ensure!(
            self.plan
                .decisions
                .iter()
                .all(|proposal| asks.insert(proposal.ask.trim().to_owned())),
            "akra_duplicate_decision"
        );
        for coverage in &mut self.coverage {
            let question = past
                .questions
                .get(coverage.number)
                .context("akra_unknown_past_question")?;
            ensure!(seen.insert(coverage.number), "akra_duplicate_past_question");
            if coverage.decision.is_empty() {
                ensure!(
                    !coverage.why.trim().is_empty()
                        && coverage.why.chars().count() <= 200
                        && !coverage.why.contains(['\r', '\n'])
                        && coverage.piece_id.is_empty()
                        && coverage.project_id.is_empty(),
                    "akra_invalid_past_skip"
                );
                // 그 프로젝트를 나중에 잠그거나 잊을 수 있으므로 물음을 적지 않는다. 봇이 까닭에 옮긴 것도 뺀다.
                let texts = question.answers.iter().map(|answer| &answer.piece.text);
                let mut texts = texts.chain([&question.ask]);
                if texts.any(|text| mentions(&coverage.why, text)) {
                    coverage.why = "이번 일과 관계없는 물음입니다.".into();
                }
                skipped.push(fact("이번에는 아님", coverage.why.clone(), ""));
            } else {
                ensure!(coverage.why.is_empty(), "akra_invalid_past_coverage");
                let proposal = self
                    .plan
                    .decisions
                    .iter_mut()
                    .find(|proposal| proposal.ask.trim() == coverage.decision);
                if let Some(proposal) = proposal {
                    let conflicting = !question.all_answers_shown
                        || question
                            .answers
                            .iter()
                            .any(|answer| answer.piece.text != question.answers[0].piece.text);
                    let existing = work.decisions.iter().find(|decision| {
                        decision.research_ask.as_ref().unwrap_or(&decision.ask) == &proposal.ask
                    });
                    let person_decided = existing.is_some_and(|decision| {
                        decision.by == DecidedBy::Person && decision.answer.is_some()
                    });
                    ensure!(
                        !conflicting
                            || person_decided
                            || (proposal.by == DecidedBy::Person && proposal.answer.is_empty()),
                        "akra_conflicting_past"
                    );
                    let linked = !coverage.piece_id.is_empty() || !coverage.project_id.is_empty();
                    if proposal.by == DecidedBy::Past && linked {
                        let answer = question
                            .answers
                            .iter()
                            .filter(|answer| {
                                unmarked(&answer.piece.piece_id) == coverage.piece_id
                                    && answer.piece.project_id == coverage.project_id
                            })
                            // 표시만 다르면 봇은 가를 수 없다. 많이 본 쪽을 빌린 것으로 적는다.
                            .max_by_key(|answer| seen_by_writer(&answer.piece.piece_id).count())
                            .context("akra_unoffered_past")?;
                        // 뜻이 같은 물음 여럿이 한 결정에 해당하면 하나만 빌린다. 답이 같은지는 아래에서 본다.
                        if !borrowed.iter().any(|(ask, _)| ask == &coverage.decision) {
                            borrowed.push((coverage.decision.clone(), answer.clone()));
                        }
                    } else {
                        ensure!(!linked, "akra_invalid_past_reference");
                        if proposal.by == DecidedBy::Person && proposal.answer.is_empty() {
                            let mut options = Vec::new();
                            for label in question
                                .answers
                                .iter()
                                .map(|answer| &answer.piece.text)
                                .chain(&proposal.options)
                            {
                                if !options.contains(label) && options.len() < MAX_OPTIONS {
                                    options.push(label.clone());
                                }
                            }
                            proposal.options = options;
                        }
                    }
                } else {
                    ensure!(
                        coverage.piece_id.is_empty()
                            && coverage.project_id.is_empty()
                            && work
                                .decisions
                                .iter()
                                .any(|decision| decision.id == coverage.decision),
                        "akra_unknown_past_decision"
                    );
                }
            }
            if let Some(decision) = work.decisions.iter().find(|decision| {
                !decision.locked
                    && decision.by == DecidedBy::Person
                    && decision.answer.is_none()
                    && (decision.id == coverage.decision
                        || decision.research_ask.as_ref().unwrap_or(&decision.ask)
                            == &coverage.decision)
            }) {
                previous_options
                    .entry(decision.id.clone())
                    .or_default()
                    .extend(
                        question
                            .answers
                            .iter()
                            .map(|answer| answer.piece.text.clone()),
                    );
            }
            let seen: Vec<_> = question
                .answers
                .iter()
                .map(|it| reference(&it.piece))
                .collect();
            findings.push(Finding {
                // 이 봇이 본 조각이다. `unclean` 이 읽는다.
                id: format!("{id}/past/{}", coverage.number),
                text: if coverage.decision.is_empty() {
                    coverage.why.clone()
                } else {
                    coverage.decision.clone()
                },
                source: serde_json::to_string(&seen)?,
            });
        }
        ensure!(
            seen.len() == past.questions.len(),
            "akra_missing_past_question"
        );
        // Past 를 말하면서 coverage 에 없는 조각을 고를 수 없다.
        ensure!(
            self.plan
                .decisions
                .iter()
                .filter(|proposal| proposal.by == DecidedBy::Past)
                .all(|proposal| borrowed.iter().any(|(ask, _)| ask == proposal.ask.trim())),
            "akra_unoffered_past"
        );
        let past_questions = &past.questions;
        let same = |coverage: &Coverage| {
            let mut borrowed = borrowed.iter();
            let past = borrowed.find(|(ask, _)| ask == &coverage.decision);
            past.is_none_or(|(_, past)| {
                let mut answers = past_questions[coverage.number].answers.iter();
                answers.all(|answer| answer.piece.text == past.piece.text)
            })
        };
        ensure!(self.coverage.iter().all(same), "akra_conflicting_past");
        let previous = work.decisions.len();
        self.plan
            .apply_with_past(work, id, result, facts, &borrowed)?;
        // 지난 물음 여러 개가 한 결정으로 이어져도 이번에 새로 생긴 선택은 하나다.
        let found = work.decisions[previous..]
            .iter()
            .filter(|decision| {
                let name = decision.research_ask.as_ref().unwrap_or(&decision.ask);
                self.coverage.iter().any(|item| &item.decision == name)
            })
            .count();
        for (decision_id, labels) in previous_options {
            if !work.decisions.iter().any(|decision| {
                decision.id == decision_id
                    && !decision.locked
                    && decision.by == DecidedBy::Person
                    && decision.answer.is_none()
            }) {
                continue;
            }
            if let Some(question) = work
                .questions
                .iter_mut()
                .find(|question| question.decision_id.as_ref() == Some(&decision_id))
            {
                let mut options: Vec<QuestionOption> = Vec::new();
                for label in labels
                    .iter()
                    .chain(question.options.iter().map(|option| &option.label))
                {
                    if options.len() == MAX_OPTIONS
                        || options.iter().any(|option| &option.label == label)
                    {
                        continue;
                    }
                    // 표시 중이던 선택 id를 다른 답에 재사용하지 않는다. 상한으로 빠진 선택은 거절된다.
                    options.push(
                        question
                            .options
                            .iter()
                            .find(|option| &option.label == label)
                            .cloned()
                            .unwrap_or_else(|| QuestionOption {
                                id: format!("{id}/past-option/{decision_id}/{}", options.len()),
                                label: label.clone(),
                            }),
                    );
                }
                question.options = options;
            }
        }
        let mut found = format!("찾은 물음 {found}개 · 이번에는 아님 {}개", skipped.len());
        if past.left_out > 0 {
            found += &format!(" · 많아서 보지 못함 {}개", past.left_out);
        }
        let mut rows = vec![fact("지난 물음", found, "")];
        // 빌린 결정은 `show_past` 가 보인다.
        let linked = work.decisions.iter().filter(|decision| {
            let name = decision.research_ask.as_ref().unwrap_or(&decision.ask);
            let mut links = self.coverage.iter().map(|it| &it.decision);
            decision.borrowed.is_none() && links.any(|link| link == &decision.id || link == name)
        });
        rows.extend(linked.map(row));
        rows.extend(skipped);
        work.sheet.push(past_summary(id, rows));
        Ok(findings)
    }
}

#[cfg(test)]
mod context_schema_tests {
    use super::*;
    #[test]
    fn contextual_plan_schema_passes_the_same_strict_builder_as_every_bot_request() {
        // output_schema 의 strict validator 를 실제 새 모양에 적용한다.
        let schema = super::super::contract::<ContextPlan>(&["ready", "person", "facts", "small"]);
        let output = serde_json::json!({"result":"small","line":"기획","artifact":{
            "plan":{"check":"확인","decisions":[],"sheet":[]},"coverage":[]}});
        assert!(jsonschema::is_valid(&schema, &output));
        let mut missing = output.clone();
        missing["artifact"]
            .as_object_mut()
            .unwrap()
            .remove("coverage");
        assert!(!jsonschema::is_valid(&schema, &missing));
        let mut extra = output;
        extra["artifact"]["grant"] = serde_json::json!(true);
        assert!(!jsonschema::is_valid(&schema, &extra));
    }
}
