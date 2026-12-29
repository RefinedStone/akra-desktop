pub(super) mod plan;
mod split;

use super::SpecialistInput;
use crate::application::port::outbound::akra_work_code_port::MAX_CODE_FILES;
use crate::domain::akra_work::Work;
use crate::domain::akra_work::attempt::{
    Attempt, Finding, RECEIPT_LINE_MAX_CHARS, Receipt, ReceiptResult, ReceiptTarget,
};
use crate::domain::akra_work::engine::ModelChoice;
use anyhow::{Result, ensure};
use schemars::{JsonSchema, Schema, generate::SchemaSettings, transform::RecursiveTransform};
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

fn contract<T: JsonSchema>(results: &[&str]) -> Value {
    let settings =
        SchemaSettings::draft2020_12().with_transform(RecursiveTransform(|s: &mut Schema| {
            s.remove("format");
        }));
    let mut schema = settings
        .into_generator()
        .into_root_schema_for::<Answer<T>>()
        .to_value();
    schema.as_object_mut().unwrap().remove("$schema");
    schema["properties"]["result"]["enum"] = json!(results);
    schema
}

pub(super) fn schema(input: &SpecialistInput<'_>) -> Value {
    use SpecialistInput::*;
    match input {
        Plan { .. } => contract::<plan::Plan>(&["ready", "person", "facts", "small"]),
        Explore { .. } => contract::<Picked>(&["done"]),
        Split { .. } => contract::<split::Split>(&["ready", "gap"]),
        ReviewPull { .. } => contract::<Evidence>(&["pass", "fix", "resplit"]),
        ReviewPlan | ReviewIntegrated { .. } => contract::<Evidence>(&["pass", "fix"]),
        Read { .. } => contract::<Evidence>(&["done"]),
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
        Plan { facts } => {
            let plan: plan::Plan = serde_json::from_value(artifact)?;
            plan.apply(work, &attempt.id, result, facts)?;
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
            Some(ReceiptTarget::Plan {
                revision: work.revision,
            })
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
