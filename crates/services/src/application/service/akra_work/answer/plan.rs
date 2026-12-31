use super::super::{PastAnswer, PastContext};
use crate::domain::akra_work::attempt::{Finding, ReceiptResult};
use crate::domain::akra_work::sheet::{
    FactRow, MAX_OPEN_SHEET_PARTS, MAX_SHEET_PARTS, SheetBody, SheetPart,
};
use crate::domain::akra_work::{DecidedBy, Decision, Question, QuestionOption, Work};
use crate::domain::project_context::PieceRef;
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
            let past = borrowed
                .iter()
                .find(|(name, _)| name == &ask)
                .map(|(_, answer)| answer);
            let reference = past.map(|answer| PieceRef {
                piece_id: answer.piece.piece_id.clone(),
                project_id: answer.piece.project_id.clone(),
            });
            let locked = past.is_some_and(|answer| answer.locked);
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
                    !d.locked && d.answer.is_none() && (d.by == by || by == DecidedBy::Past),
                    "akra_decision_conflict"
                );
                if by == DecidedBy::Past {
                    d.by = by;
                    d.borrowed = reference;
                    d.locked = locked;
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
                    locked,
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

const PAST_SUMMARY: &str = "/past-summary";

fn fact(name: &str, value: String, source: &str) -> FactRow {
    FactRow::Value {
        name: name.into(),
        value,
        source: source.into(),
        mark: None,
    }
}

/// 채운 수와 고친 수는 장부에 적지 않고, 읽을 때마다 결정에서 센다.
pub(in super::super) fn count_past(work: &mut Work) {
    let count = |by| {
        let borrowed = work.decisions.iter().filter(|it| it.borrowed.is_some());
        borrowed.filter(|it| it.by == by).count()
    };
    let (filled, corrected) = (count(DecidedBy::Past), count(DecidedBy::Person));
    let mut parts = work.sheet.iter_mut();
    if let Some(part) = parts.find(|part| part.id.ends_with(PAST_SUMMARY))
        && let SheetBody::Facts { rows } = &mut part.body
    {
        let counts = format!("채움 {filled}개 · 고침 {corrected}개");
        rows.insert(0, fact("지난 결정", counts, ""));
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
        let private = past
            .questions
            .iter()
            .flat_map(|question| &question.answers)
            .any(|answer| answer.locked);
        if private {
            // 진행 중인 공개 작업에 새 비공개 생성물을 섞지 않는다. 그 범위의 전환은 별도 사용자 결정이다.
            ensure!(
                work.chunks.iter().all(|chunk| matches!(
                    chunk.state,
                    crate::domain::akra_work::ChunkState::Merged
                        | crate::domain::akra_work::ChunkState::Dropped
                )),
                "akra_private_plan_needs_person"
            );
            ensure!(
                self.plan
                    .decisions
                    .iter()
                    .all(|proposal| proposal.by == DecidedBy::Past),
                "akra_private_plan_needs_person"
            );
        }
        let had_locked = work.decisions.iter().any(|decision| decision.locked);
        let mut seen = BTreeSet::new();
        let mut borrowed = Vec::new();
        let mut skipped = Vec::new();
        let mut findings = Vec::new();
        let mut previous_options: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut found = 0;
        let mut asks = BTreeSet::new();
        ensure!(
            self.plan
                .decisions
                .iter()
                .all(|proposal| asks.insert(proposal.ask.trim().to_owned())),
            "akra_duplicate_decision"
        );
        for coverage in &self.coverage {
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
                skipped.push(fact(&question.ask, coverage.why.clone(), "이번에는 아님"));
            } else {
                ensure!(coverage.why.is_empty(), "akra_invalid_past_coverage");
                let proposal = self
                    .plan
                    .decisions
                    .iter_mut()
                    .find(|proposal| proposal.ask.trim() == coverage.decision);
                if let Some(proposal) = proposal {
                    let conflicting = !past.complete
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
                    if proposal.by == DecidedBy::Past {
                        let answer = question
                            .answers
                            .iter()
                            .find(|answer| {
                                answer.piece.piece_id == coverage.piece_id
                                    && answer.piece.project_id == coverage.project_id
                            })
                            .context("akra_unoffered_past")?;
                        ensure!(
                            !borrowed.iter().any(|(ask, _)| ask == &proposal.ask),
                            "akra_duplicate_past_borrow"
                        );
                        borrowed.push((proposal.ask.clone(), answer.clone()));
                    } else {
                        ensure!(
                            coverage.piece_id.is_empty() && coverage.project_id.is_empty(),
                            "akra_invalid_past_reference"
                        );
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
                    found += usize::from(existing.is_none());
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
            if !private
                && let Some(decision) = work.decisions.iter().find(|decision| {
                    !decision.locked
                        && decision.by == DecidedBy::Person
                        && decision.answer.is_none()
                        && (decision.id == coverage.decision
                            || decision.research_ask.as_ref().unwrap_or(&decision.ask)
                                == &coverage.decision)
                })
            {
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
            findings.push(Finding {
                id: format!("{id}/past/{}", coverage.number),
                text: if coverage.decision.is_empty() {
                    coverage.why.clone()
                } else {
                    coverage.decision.clone()
                },
                source: question
                    .answers
                    .iter()
                    .map(|answer| format!("{}/{}", answer.piece.project_id, answer.piece.piece_id))
                    .collect::<Vec<_>>()
                    .join(", "),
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
                .all(|proposal| borrowed.iter().any(|(ask, _)| ask == &proposal.ask)),
            "akra_unoffered_past"
        );
        ensure!(
            !private || had_locked || borrowed.iter().any(|(_, answer)| answer.locked),
            "akra_private_plan_needs_person"
        );
        self.plan
            .apply_with_past(work, id, result, facts, &borrowed)?;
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
        if private {
            // 전체 응답은 잠긴 맥락을 보았다. 모델이 공개 조각의 물음/check에 옮긴 경우도 외부로 보내지 않는다.
            for decision in work
                .decisions
                .iter_mut()
                .filter(|decision| decision.revision == work.revision)
            {
                decision.locked = true;
            }
        }
        let found = format!("찾은 물음 {found}개 · 이번에는 아님 {}개", skipped.len());
        let mut rows = vec![fact("지난 물음", found, "")];
        // 답은 화면이 결정에서 읽는다. 글로 옮겨 적으면 사람이 고친 뒤에도 앞의 답이 남는다. 잠긴 답은 수에만 든다.
        let linked = work.decisions.iter().filter(|decision| {
            let name = decision.research_ask.as_ref().unwrap_or(&decision.ask);
            let mut links = self.coverage.iter().map(|it| &it.decision);
            !decision.locked && links.any(|link| link == &decision.id || link == name)
        });
        rows.extend(linked.map(|decision| FactRow::Decision {
            decision_id: decision.id.clone(),
        }));
        rows.extend(skipped);
        work.sheet.push(SheetPart {
            id: format!("{id}{PAST_SUMMARY}"),
            title: Some("지난 기획에서 확인한 물음".into()),
            folded: true,
            body: SheetBody::Facts { rows },
        });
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
