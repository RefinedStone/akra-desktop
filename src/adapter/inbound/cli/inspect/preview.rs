//! Draft input stays local and is never logged, serialized or used as an approval.
use std::io::{IsTerminal, Read};

use anyhow::{Result, anyhow, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::application::port::inbound::issue_draft_port::{
    IssueDraftField, IssueDraftPreview, IssueDraftReadiness, IssueDraftSpan, IssueDraftText,
};
use crate::domain::issue_automation::triage::IssueTriageReadiness;
use crate::domain::issue_policy::IssueSensitiveSpanClass;

const MAX_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Draft {
    title: String,
    body: String,
    #[serde(default)]
    spans: Vec<Span>,
    #[serde(default)]
    expected_labels: Vec<String>,
}

// Even a per-span decision would be caller-supplied disclosure authority.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Span {
    field: IssueDraftField,
    start: usize,
    end: usize,
    class: Option<IssueSensitiveSpanClass>,
}

pub(super) fn inspect(workspace: &str, repository: &str) -> Result<(Value, i32)> {
    let input = std::io::stdin();
    ensure!(!input.is_terminal(), "pipe a draft JSON object on stdin");
    let mut bytes = Vec::new();
    input
        .lock()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow!("cannot read draft"))?;
    ensure!(bytes.len() <= MAX_BYTES, "draft exceeds 64 KiB");
    let draft = decode(&bytes)?;
    ensure!(
        draft.spans.len() <= 128 && draft.expected_labels.len() <= 100,
        "too many spans or labels"
    );
    let text = IssueDraftText {
        title: draft.title,
        body: draft.body,
        spans: draft
            .spans
            .into_iter()
            .map(|span| IssueDraftSpan {
                field: span.field,
                start: span.start,
                end: span.end,
                class: span.class,
                decision: None,
            })
            .collect(),
    };
    let preview = crate::composition::operation_inspection::preview_github_draft(
        workspace,
        repository,
        &text,
        &draft.expected_labels,
    )?;
    Ok(summary(preview))
}

// A derived Serde struct also accepts positional arrays. Require named
// objects and deserialize the original bytes so duplicate fields still fail.
fn decode(bytes: &[u8]) -> Result<Draft> {
    const INVALID: &str = "invalid draft JSON";
    let value: Value = serde_json::from_slice(bytes).map_err(|_| anyhow!(INVALID))?;
    ensure!(value.is_object(), INVALID);
    if let Some(spans) = value.get("spans") {
        let items = spans.as_array().ok_or_else(|| anyhow!(INVALID))?;
        for span in items {
            // Serde's unit enums also accept {"variant":null}. The CLI accepts
            // only string names; omit class for an unclassified span.
            ensure!(
                span.get("field").is_some_and(Value::is_string)
                    && span.get("class").is_none_or(Value::is_string),
                INVALID
            );
        }
    }
    serde_json::from_slice(bytes).map_err(|_| anyhow!(INVALID))
}

// Never serialize the preview: even its shared copy, hash, marker names,
// policy fields, labels and validation diagnostics are out of scope here.
fn summary(preview: IssueDraftPreview) -> (Value, i32) {
    let (mut report, valid, readiness) = match preview {
        IssueDraftPreview::Ready {
            errors,
            validator_absent,
            markers,
            publishable,
            readiness,
            ..
        } => {
            let status = if validator_absent {
                "validator_absent"
            } else if !publishable || !errors.is_empty() {
                "invalid"
            } else {
                "requirements_met"
            };
            (
                json!({"status":status,"markerCount":markers.len(),"validationErrors":errors.len()}),
                status == "requirements_met",
                readiness,
            )
        }
        IssueDraftPreview::NeedsConfirmation {
            span_indexes,
            readiness,
        } => (
            json!({"status":"needs_confirmation","pendingSpans":span_indexes.len()}),
            false,
            readiness,
        ),
        IssueDraftPreview::InvalidSpan { readiness, .. } => {
            (json!({"status":"invalid_span"}), false, readiness)
        }
    };
    let ready = match readiness.as_deref() {
        Some(IssueDraftReadiness::Assessed { assessment }) => {
            report["readiness"] = json!(assessment.readiness);
            report["missingSections"] = json!(assessment.missing_sections.len());
            assessment.readiness == IssueTriageReadiness::Ready
        }
        Some(IssueDraftReadiness::CannotAssess { reason, .. }) => {
            report["readiness"] = json!("cannot_assess");
            report["reason"] = json!(reason);
            false
        }
        None => {
            report["readiness"] = json!("unknown");
            false
        }
    };
    (report, if valid && ready { 0 } else { 2 })
}
