use super::*;
use crate::application::port::inbound::task_evidence_query_port::{PreviewKind, PreviewTarget};
use crate::domain::issue_masking::{IssueTextField, plan_issue_masking};
use crate::domain::issue_policy::{IssueDisclosureTarget, IssuePolicy};
use crate::domain::issue_secret_spans::secret_spans;
use akra_verification::ports::task_evidence_artifact_port::SealedEvidence;
use akra_verification::verification::TaskVerificationObservation;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;

impl TaskEvidenceService {
    pub(super) fn preview_text(&self, target: &PreviewTarget) -> Result<String> {
        let task = self.current_criterion(
            &target.task_id,
            &target.criterion_id,
            &target.scope_id,
            target.revision,
        )?;
        let receipt = match target.kind {
            PreviewKind::Worker => {
                let receipt = task
                    .evidence
                    .iter()
                    .find(|r| {
                        r.event_id == target.event_id
                            && r.evidence.attempt.scope == task.scope
                            && r.evidence.attempt.criterion_id == target.criterion_id
                            && r.evidence.artifact.sha256 == target.sha256
                    })
                    .ok_or(TaskEvidenceError::Stale)?;
                receipt.validate()?;
                SealedEvidence::Worker(&receipt.evidence.attempt, &receipt.evidence.artifact)
            }
            PreviewKind::Host => {
                let receipt = task
                    .host_verifications
                    .iter()
                    .filter_map(|r| r.receipt.as_ref())
                    .find(|r| {
                        r.event_id == target.event_id
                            && r.attempt.scope == task.scope
                            && r.attempt.criterion_id == target.criterion_id
                    })
                    .ok_or(TaskEvidenceError::Stale)?;
                receipt.validate()?;
                let artifact = receipt
                    .artifact
                    .as_ref()
                    .filter(|a| a.sha256 == target.sha256)
                    .ok_or(TaskEvidenceError::Stale)?;
                SealedEvidence::Host(&receipt.attempt.attempt_id, artifact)
            }
        };
        let bytes = self
            .artifacts
            .preview_bytes(&self.workspace, receipt)
            .map_err(|_| TaskEvidenceError::Unavailable)?;
        match target.kind {
            PreviewKind::Worker => sanitized_text(&bytes),
            PreviewKind::Host => sanitized_host_capture(&bytes),
        }
    }
}

pub(super) fn sanitized_text(bytes: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(bytes).map_err(|_| TaskEvidenceError::Invalid)?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Err(TaskEvidenceError::Invalid.into());
    }
    let spans = secret_spans(IssueTextField::Body, text);
    let policy = IssuePolicy::builtin();
    Ok(plan_issue_masking(
        "",
        text,
        &spans,
        policy.disclosure_for(IssueDisclosureTarget::AiHandoff),
    )
    .map_err(|_| TaskEvidenceError::Invalid)?
    .shared_copy
    .body)
}

fn sanitized_host_capture(bytes: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct Capture {
        schema_version: u8,
        observation: TaskVerificationObservation,
        stdout_base64: String,
        stderr_base64: String,
    }
    let capture: Capture = serde_json::from_slice(bytes).map_err(|_| TaskEvidenceError::Invalid)?;
    if capture.schema_version != 1
        || !capture.observation.stdout.complete
        || !capture.observation.stderr.complete
    {
        return Err(TaskEvidenceError::Invalid.into());
    }
    let stream = |encoded: &str| {
        sanitized_text(
            &STANDARD
                .decode(encoded)
                .map_err(|_| TaskEvidenceError::Invalid)?,
        )
    };
    Ok(format!(
        "stdout:\n{}\n\nstderr:\n{}",
        stream(&capture.stdout_base64)?,
        stream(&capture.stderr_base64)?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn capture(stdout_complete: bool, stderr_complete: bool) -> serde_json::Value {
        let stdout = "Step completed\nAuthorization: Bearer ghp_0123456789abcdefghijklmnop";
        let stderr = "validation failed";
        serde_json::json!({
            "schema_version": 1,
            "observation": {
                "outcome": {"kind": "exited", "exit_code": 1},
                "started_at": "2026-11-30T00:00:00Z",
                "finished_at": "2026-11-30T00:00:01Z",
                "duration_ms": 1000,
                "stdout": {"sha256": format!("{:x}", Sha256::digest(stdout)), "size_bytes": stdout.len(), "complete": stdout_complete},
                "stderr": {"sha256": format!("{:x}", Sha256::digest(stderr)), "size_bytes": stderr.len(), "complete": stderr_complete}
            },
            "stdout_base64": STANDARD.encode(stdout),
            "stderr_base64": STANDARD.encode(stderr)
        })
    }

    #[test]
    fn complete_failed_execution_is_previewed_with_secret_masking() {
        let text =
            sanitized_host_capture(&serde_json::to_vec(&capture(true, true)).unwrap()).unwrap();
        assert!(text.contains("Step completed"));
        assert!(text.contains("validation failed"));
        assert!(!text.contains("ghp_0123456789abcdefghijklmnop"));
    }

    #[test]
    fn incomplete_host_streams_are_rejected_before_decoding() {
        for (stdout_complete, stderr_complete) in [(false, true), (true, false), (false, false)] {
            let mut value = capture(stdout_complete, stderr_complete);
            value["observation"]["outcome"] = serde_json::json!({"kind":"timed_out"});
            value["stdout_base64"] = serde_json::json!(STANDARD.encode("ghp_short"));
            let error = sanitized_host_capture(&serde_json::to_vec(&value).unwrap()).unwrap_err();
            assert_eq!(
                error.downcast_ref::<TaskEvidenceError>(),
                Some(&TaskEvidenceError::Invalid)
            );
            assert!(!error.to_string().contains("ghp_short"));
        }
    }

    #[test]
    fn host_capture_without_complete_observation_is_rejected() {
        let mut value = capture(true, true);
        value.as_object_mut().unwrap().remove("observation");
        assert!(sanitized_host_capture(&serde_json::to_vec(&value).unwrap()).is_err());
        let mut value = capture(true, true);
        value["observation"]["stdout"]
            .as_object_mut()
            .unwrap()
            .remove("complete");
        assert!(sanitized_host_capture(&serde_json::to_vec(&value).unwrap()).is_err());
    }
}
