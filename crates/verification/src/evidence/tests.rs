use super::*;
use crate::acceptance::{TaskAcceptanceChannel, TaskAcceptanceCriterion};

fn criterion(id: &str) -> TaskAcceptanceCriterion {
    TaskAcceptanceCriterion {
        id: id.into(),
        scenario: "The expected result is observable".into(),
        channel: TaskAcceptanceChannel::Command,
        essential: true,
        verification_recipe: None,
    }
}

#[test]
fn evidence_criteria_hash_preserves_e1_noop_order_and_tracks_meaning() {
    let first = criterion("criterion one");
    let second = criterion("criterion two");
    let original = criteria_sha256(&[first.clone(), second.clone()]).unwrap();
    assert_eq!(original, criteria_sha256(&[second.clone(), first]).unwrap());
    let mut changed = second;
    changed.essential = false;
    assert_ne!(
        original,
        criteria_sha256(&[criterion("criterion one"), changed]).unwrap()
    );
    assert!(validate_evidence_identifier("criterion with internal spaces").is_ok());
    assert!(validate_evidence_identifier("  ").is_err());
}

#[test]
fn evidence_domain_rejects_unsafe_tokens_and_javascript_revision_overflow() {
    for token in ["a".repeat(63), "A".repeat(64), "g".repeat(64)] {
        assert!(validate_evidence_token(&token).is_err());
    }
    let mut scope = TaskEvidenceScope {
        task_id: "task-1".into(),
        scope_id: "a".repeat(64),
        acceptance_revision: MAX_TASK_EVIDENCE_REVISION,
        criteria_sha256: "b".repeat(64),
    };
    scope.validate().unwrap();
    scope.acceptance_revision += 1;
    assert_eq!(scope.validate(), Err(TaskEvidenceError::Limit));
}

#[test]
fn evidence_artifact_requires_nonempty_bounded_host_hash_and_closed_shape() {
    let mut artifact = TaskEvidenceArtifact {
        sha256: "c".repeat(64),
        size_bytes: 1,
    };
    artifact.validate().unwrap();
    artifact.size_bytes = 0;
    assert_eq!(artifact.validate(), Err(TaskEvidenceError::ArtifactMissing));
    artifact.size_bytes = MAX_TASK_EVIDENCE_ARTIFACT_BYTES + 1;
    assert_eq!(artifact.validate(), Err(TaskEvidenceError::Limit));
    assert!(
        serde_json::from_value::<TaskEvidenceArtifact>(serde_json::json!({
            "sha256": "c".repeat(64), "size_bytes": 1, "path": "/arbitrary"
        }))
        .is_err()
    );
}

#[test]
fn evidence_notes_and_waivers_have_one_canonical_bounded_value() {
    assert_eq!(normalize_evidence_note(Some("  \n  ")).unwrap(), None);
    assert_eq!(
        normalize_evidence_note(Some(" result \n")).unwrap(),
        Some("result".into())
    );
    assert_eq!(
        normalize_waiver_reason(" reason \n").unwrap(),
        normalize_waiver_reason("reason").unwrap()
    );
    assert!(normalize_waiver_reason(" ").is_err());
    assert_eq!(
        normalize_evidence_note(Some(&"a".repeat(MAX_TASK_EVIDENCE_NOTE_BYTES + 1))),
        Err(TaskEvidenceError::Limit)
    );
}

type Changes<T, const N: usize> = [(&'static str, fn(&mut T)); N];

fn receipt() -> TaskEvidenceReceipt {
    let tree = TaskEvidenceTree {
        head_commit_sha: "1".repeat(40),
        tree_sha: "2".repeat(40),
        worktree_clean: true,
    };
    TaskEvidenceReceipt {
        event_id: "event-1".into(),
        evidence_revision: 1,
        evidence: TaskCriterionEvidence {
            attempt: TaskEvidenceAttempt {
                attempt_id: "a".repeat(64),
                request_id: "request-1".into(),
                scope: TaskEvidenceScope {
                    task_id: "task-1".into(),
                    scope_id: "b".repeat(64),
                    acceptance_revision: 1,
                    criteria_sha256: "c".repeat(64),
                },
                criterion_id: "criterion-1".into(),
                attempt: 1,
                slot_id: "slot-1".into(),
                lease_generation: "d".repeat(64),
                session_key: "session-1".into(),
                prepared_tree: tree.clone(),
                prepared_at: "2026-12-25T00:00:00Z".into(),
            },
            status: TaskEvidenceStatus::Pass,
            artifact: TaskEvidenceArtifact {
                sha256: "e".repeat(64),
                size_bytes: MAX_TASK_EVIDENCE_ARTIFACT_BYTES,
            },
            recorded_tree: tree,
            note: Some("result".into()),
            by: "worker".into(),
            recorded_at: "2026-12-25T00:01:00Z".into(),
        },
    }
}

fn waiver() -> TaskCriterionWaiverReceipt {
    let (reason, reason_digest) = normalize_waiver_reason("not applicable").unwrap();
    TaskCriterionWaiverReceipt {
        event_id: "event-2".into(),
        evidence_revision: MAX_TASK_EVIDENCE_REVISION,
        waiver: TaskCriterionWaiver {
            request_id: "request-2".into(),
            scope: receipt().evidence.attempt.scope,
            criterion_id: "criterion-1".into(),
            reason,
            reason_digest,
            confirmation_ref: "confirmation-1".into(),
            recorded_at: "2026-12-25T00:02:00Z".into(),
        },
    }
}

#[test]
fn a_receipt_is_valid_only_when_every_bound_fact_is() {
    receipt().validate().unwrap();
    let breaks: Changes<TaskEvidenceReceipt, 17> = [
        ("event id", |r| r.event_id.clear()),
        ("control character", |r| r.event_id = "event\u{7}".into()),
        ("outer space", |r| r.event_id = " event".into()),
        ("long event id", |r| r.event_id = "e".repeat(129)),
        ("zero revision", |r| r.evidence_revision = 0),
        ("large revision", |r| {
            r.evidence_revision = MAX_TASK_EVIDENCE_REVISION + 1
        }),
        ("zero scope revision", |r| {
            r.evidence.attempt.scope.acceptance_revision = 0
        }),
        ("zero attempt", |r| r.evidence.attempt.attempt = 0),
        ("many attempts", |r| {
            r.evidence.attempt.attempt = MAX_TASK_EVIDENCE_ATTEMPTS_PER_CRITERION + 1
        }),
        ("padded criterion", |r| {
            r.evidence.attempt.criterion_id = "criterion-1 ".into()
        }),
        ("prepared time", |r| {
            r.evidence.attempt.prepared_at = "yesterday".into()
        }),
        ("short tree", |r| {
            let tree = "2".repeat(39);
            r.evidence.attempt.prepared_tree.tree_sha = tree.clone();
            r.evidence.recorded_tree.tree_sha = tree;
        }),
        ("uppercase tree", |r| {
            let tree = "A".repeat(40);
            r.evidence.attempt.prepared_tree.tree_sha = tree.clone();
            r.evidence.recorded_tree.tree_sha = tree;
        }),
        ("changed tree", |r| {
            r.evidence.recorded_tree.tree_sha = "3".repeat(40)
        }),
        ("empty artifact", |r| r.evidence.artifact.size_bytes = 0),
        ("padded note", |r| r.evidence.note = Some(" result".into())),
        ("recorded time", |r| r.evidence.recorded_at.clear()),
    ];
    for (name, change) in breaks {
        let mut changed = receipt();
        change(&mut changed);
        assert!(changed.validate().is_err(), "{name}");
    }
    let mut longest = receipt();
    longest.event_id = "e".repeat(128);
    longest.evidence_revision = MAX_TASK_EVIDENCE_REVISION;
    longest.evidence.attempt.criterion_id = "c".repeat(4096);
    longest.validate().unwrap();
    longest.evidence.attempt.criterion_id.push('c');
    assert!(longest.validate().is_err());
}

#[test]
fn a_waiver_is_valid_only_with_its_own_reason_and_confirmation() {
    waiver().validate().unwrap();
    let breaks: Changes<TaskCriterionWaiverReceipt, 8> = [
        ("event id", |r| r.event_id.clear()),
        ("zero revision", |r| r.evidence_revision = 0),
        ("large revision", |r| r.evidence_revision += 1),
        ("zero scope revision", |r| {
            r.waiver.scope.acceptance_revision = 0
        }),
        ("other reason", |r| r.waiver.reason = "other".into()),
        ("other digest", |r| r.waiver.reason_digest = "f".repeat(64)),
        ("confirmation", |r| r.waiver.confirmation_ref.clear()),
        ("time", |r| r.waiver.recorded_at.clear()),
    ];
    for (name, change) in breaks {
        let mut changed = waiver();
        change(&mut changed);
        assert!(changed.validate().is_err(), "{name}");
    }
    let longest = "r".repeat(MAX_TASK_EVIDENCE_NOTE_BYTES);
    assert!(normalize_waiver_reason(&longest).is_ok());
    assert_eq!(
        normalize_waiver_reason(&(longest + "r")),
        Err(TaskEvidenceError::Limit)
    );
}

#[test]
fn an_event_exposes_and_checks_the_receipt_it_carries() {
    let recorded = TaskEvidenceEvent::Recorded {
        receipt: Box::new(receipt()),
    };
    assert_eq!(
        (recorded.event_id(), recorded.evidence_revision()),
        ("event-1", 1)
    );
    recorded.validate().unwrap();
    let mut broken = waiver();
    broken.evidence_revision = 7;
    broken.waiver.recorded_at.clear();
    let waived = TaskEvidenceEvent::Waived {
        receipt: Box::new(broken),
    };
    assert_eq!(
        (waived.event_id(), waived.evidence_revision()),
        ("event-2", 7)
    );
    assert!(waived.validate().is_err());
}

#[test]
fn a_human_review_applies_only_to_the_evidence_the_person_saw() {
    let seen = receipt();
    let review = HumanEvidenceReview {
        review_id: "review-1".into(),
        confirmation_sha256: "f".repeat(64),
        evidence_event_id: seen.event_id.clone(),
        scope: seen.evidence.attempt.scope.clone(),
        criterion_id: seen.evidence.attempt.criterion_id.clone(),
        artifact: seen.evidence.artifact.clone(),
        tree_sha: seen.evidence.recorded_tree.tree_sha.clone(),
        decision: HumanEvidenceDecision::Pass,
    };
    assert!(review.matches(&seen));
    let changes: Changes<TaskEvidenceReceipt, 5> = [
        ("scope", |r| {
            r.evidence.attempt.scope.acceptance_revision += 1
        }),
        ("criterion", |r| r.evidence.attempt.criterion_id.push('x')),
        ("event", |r| r.event_id.push('x')),
        ("artifact", |r| r.evidence.artifact.size_bytes -= 1),
        ("tree", |r| {
            r.evidence.recorded_tree.tree_sha = "3".repeat(40)
        }),
    ];
    for (name, change) in changes {
        let mut other = receipt();
        change(&mut other);
        assert!(!review.matches(&other), "{name}");
    }
}
