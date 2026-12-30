pub(super) mod plan;
pub(super) mod split;

use super::SpecialistInput;
use super::output_schema::output_schema;
use crate::application::port::outbound::akra_work_code_port::MAX_CODE_FILES;
use crate::domain::akra_work::attempt::{
    Attempt, Finding, RECEIPT_LINE_MAX_CHARS, Receipt, ReceiptResult, ReceiptTarget,
};
use crate::domain::akra_work::engine::ModelChoice;
use crate::domain::akra_work::{Decision, Work};
use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Answer<T> {
    #[schemars(with = "String")]
    result: ReceiptResult,
    line: String,
    artifact: T,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Evidence {
    findings: Vec<Citation>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Citation {
    text: String,
    source: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Picked {
    paths: Vec<String>,
}

/// dot 의 물음에 이미 답한 결정의 id 이다.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Decided {
    decisions: Vec<String>,
}

fn contract<T: JsonSchema>(results: &[&str]) -> Value {
    let mut schema = output_schema::<Answer<T>>();
    schema["properties"]["result"]["enum"] = json!(results);
    schema
}

pub(super) fn schema(input: &SpecialistInput<'_>) -> Value {
    use SpecialistInput::*;
    match input {
        Plan { .. } => contract::<plan::Plan>(&["ready", "person", "facts", "small"]),
        PlanWithContext { .. } => {
            let mut schema = contract::<plan::ContextPlan>(&["ready", "person", "facts", "small"]);
            schema["$defs"]["Plan"]["properties"]["sheet"]["maxItems"] =
                json!(crate::domain::akra_work::sheet::MAX_SHEET_PARTS - 1);
            schema
        }
        Explore { .. } => contract::<Picked>(&["done"]),
        Split { .. } => contract::<split::Split>(&["ready", "gap"]),
        ReviewPull { .. } => contract::<Evidence>(&["pass", "fix", "resplit"]),
        ReviewPlan | ReviewIntegrated { .. } => contract::<Evidence>(&["pass", "fix"]),
        Read { .. } => contract::<Evidence>(&["done"]),
        DotAsks { .. } => contract::<Decided>(&["done", "ready", "asked"]),
    }
}

pub(super) fn record(
    work: &mut Work,
    attempt: &mut Attempt,
    input: &SpecialistInput<'_>,
    models: &[ModelChoice],
    schema: &Value,
    output: &str,
) -> Result<Receipt> {
    use SpecialistInput::*;
    // The server's schema constrains generation, not the trust boundary.
    let value: Value = serde_json::from_str(output)?;
    ensure!(
        jsonschema::is_valid(schema, &value),
        "akra_invalid_artifact"
    );
    let Answer {
        result,
        mut line,
        artifact,
    }: Answer<Value> = serde_json::from_value(value)?;
    ensure!(
        !line.trim().is_empty()
            && !line.contains(['\r', '\n'])
            && line.chars().count() <= RECEIPT_LINE_MAX_CHARS,
        "akra_invalid_receipt_line"
    );
    let mut touches: Vec<_> = attempt.chunk_id.iter().cloned().collect();
    let target = match input {
        Plan { facts, .. } => {
            let plan: plan::Plan = serde_json::from_value(artifact)?;
            plan.apply(work, &attempt.id, result, facts)?;
            Some(ReceiptTarget::Plan {
                revision: work.revision,
            })
        }
        PlanWithContext { facts, past, .. } => {
            let plan: plan::ContextPlan = serde_json::from_value(artifact)?;
            attempt.findings = plan.apply(work, &attempt.id, result, facts, past)?;
            Some(ReceiptTarget::Plan {
                revision: work.revision,
            })
        }
        Explore { paths } => {
            let picked: Picked = serde_json::from_value(artifact)?;
            attempt.findings = picked.checked(&attempt.id, paths);
            line = format!("읽을 파일 {}개", attempt.findings.len());
            None
        }
        Split { .. } => {
            let split: split::Split = serde_json::from_value(artifact)?;
            touches = split.apply(work, &attempt.id, result, models)?;
            // 쪼개기는 잠긴 결정도 읽는다. 어느 task/check로 옮겼는지 추측하지 않고 새 결과 전체를 로컬에 둔다.
            let private: Vec<_> = work
                .decisions
                .iter()
                .filter(|decision| decision.locked)
                .map(|decision| decision.id.clone())
                .collect();
            for chunk in work
                .chunks
                .iter_mut()
                .filter(|chunk| touches.contains(&chunk.id))
            {
                for id in &private {
                    if !chunk.keeps.contains(id) {
                        chunk.keeps.push(id.clone());
                    }
                }
            }
            Some(ReceiptTarget::Plan {
                revision: work.revision,
            })
        }
        DotAsks { .. } => {
            let decided: Decided = serde_json::from_value(artifact)?;
            attempt.findings = decided.checked(&attempt.id, work, result)?;
            None
        }
        ReviewPlan | ReviewPull { .. } | ReviewIntegrated { .. } | Read { .. } => {
            let evidence: Evidence = serde_json::from_value(artifact)?;
            attempt.findings = evidence.checked(&attempt.id, input, result)?;
            match input {
                ReviewPlan => Some(ReceiptTarget::Plan {
                    revision: work.revision,
                }),
                ReviewPull { pull, .. } => Some(ReceiptTarget::Pull {
                    pull: (*pull).clone(),
                }),
                ReviewIntegrated { sha, .. } => {
                    Some(ReceiptTarget::Integrated { sha: (*sha).into() })
                }
                _ => {
                    // An unverified claim cannot get through in the summary either.
                    line = format!("출처가 있는 사실 {}개", attempt.findings.len());
                    None
                }
            }
        }
    };
    Ok(Receipt {
        attempt_id: attempt.id.clone(),
        result,
        line,
        refs: attempt.findings.iter().map(|f| f.id.clone()).collect(),
        touches,
        target,
        revision: attempt.revision,
    })
}

impl Picked {
    /// 준 목록에 없는 경로는 버린다. 봇이 읽을 곳을 넓히지 못한다.
    fn checked(self, id: &str, offered: &[String]) -> Vec<Finding> {
        let picked: BTreeSet<_> = self
            .paths
            .into_iter()
            .filter(|path| offered.contains(path))
            .take(MAX_CODE_FILES)
            .collect();
        let findings = picked.into_iter().enumerate().map(|(i, path)| Finding {
            id: format!("{id}/finding/{i}"),
            text: path.clone(),
            source: path,
        });
        findings.collect()
    }
}

impl Decided {
    /// 답한 결정만 가리킬 수 있다. 잠긴 답은 dot 에게 가지 않는다.
    fn checked(self, id: &str, work: &Work, result: ReceiptResult) -> Result<Vec<Finding>> {
        ensure!(
            (result == ReceiptResult::Ready) != self.decisions.is_empty(),
            "akra_invalid_reply"
        );
        let chosen: BTreeSet<_> = self.decisions.into_iter().collect();
        let findings = chosen.into_iter().enumerate().map(|(i, source)| {
            let decision = told(work).find(|it| it.id == source);
            Ok(Finding {
                id: format!("{id}/finding/{i}"),
                text: decision.context("akra_unknown_decision")?.ask.clone(),
                source,
            })
        });
        findings.collect()
    }
}

/// dot 에게 말해도 되는 정한 것이다.
pub(super) fn told(work: &Work) -> impl Iterator<Item = &Decision> {
    let decisions = work.decisions.iter();
    decisions.filter(|it| !it.locked && it.answer.is_some())
}

impl Citation {
    fn quoted_in(&self, raw: &str) -> bool {
        let source = self.source.as_str();
        let address = source
            .strip_prefix("https://")
            .or_else(|| source.strip_prefix("http://"))
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'));
        let location = source
            .rsplit_once(':')
            .is_some_and(|(path, lines)| !path.trim().is_empty() && valid_lines(lines));
        let boundary = |c: char| c.is_whitespace() || "()[]<>`".contains(c);
        (address || location)
            && raw.lines().any(|line| {
                line.match_indices(source).any(|(start, _)| {
                    let before = &line[..start];
                    let after = &line[start + source.len()..];
                    before.chars().next_back().is_none_or(boundary)
                        && after.chars().next().is_none_or(boundary)
                        && (before.contains(&self.text) || after.contains(&self.text))
                })
            })
    }
}

fn valid_lines(lines: &str) -> bool {
    let (first, last) = lines.split_once('-').unwrap_or((lines, lines));
    matches!((first.parse::<u32>(), last.parse::<u32>()), (Ok(a), Ok(b)) if a > 0 && a <= b)
}

impl Evidence {
    fn checked(
        self,
        id: &str,
        input: &SpecialistInput<'_>,
        result: ReceiptResult,
    ) -> Result<Vec<Finding>> {
        let mut findings = Vec::new();
        for citation in self.findings {
            let present = !citation.text.trim().is_empty() && !citation.source.trim().is_empty();
            if let SpecialistInput::Read { dot_text } = input {
                if !present || !citation.quoted_in(dot_text) {
                    continue;
                }
            } else {
                ensure!(present, "akra_missing_evidence");
            }
            let Citation { text, source } = citation;
            findings.push(Finding {
                id: format!("{id}/finding/{}", findings.len()),
                text,
                source,
            });
        }
        ensure!(
            result == ReceiptResult::Done || (result == ReceiptResult::Pass) == findings.is_empty(),
            "akra_invalid_verdict"
        );
        Ok(findings)
    }
}

#[cfg(test)]
mod tests;
