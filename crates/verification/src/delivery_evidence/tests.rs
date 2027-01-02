use super::*;

fn empty(mode: TaskEvidenceDeliveryMode) -> TaskDeliveryEvidenceObservation {
    TaskDeliveryEvidenceObservation {
        stage: TaskEvidenceDeliveryStage::Push,
        mode,
        scope: None,
        evidence_revision: 0,
        source: None,
        criteria: Vec::new(),
        reasons: vec![TaskDeliveryEvidenceReason::CriteriaMissing],
        observed_at: "2026-11-23T12:00:00Z".into(),
    }
}

#[test]
fn mode_defaults_to_observe_and_only_accepts_the_two_exact_settings() {
    assert_eq!(
        TaskEvidenceDeliveryMode::default(),
        TaskEvidenceDeliveryMode::Observe
    );
    assert_eq!(
        TaskEvidenceDeliveryMode::parse("enforce").unwrap(),
        TaskEvidenceDeliveryMode::Enforce
    );
    assert_eq!(
        TaskEvidenceDeliveryMode::parse("observe").unwrap(),
        TaskEvidenceDeliveryMode::Observe
    );
    for invalid in ["off", "ON", "Observe", " enforce", "enforce ", ""] {
        assert!(TaskEvidenceDeliveryMode::parse(invalid).is_err());
    }
}

#[test]
fn empty_essential_criteria_are_never_vacuously_satisfied() {
    for mode in [
        TaskEvidenceDeliveryMode::Observe,
        TaskEvidenceDeliveryMode::Enforce,
    ] {
        let observation = empty(mode);
        observation.validate().unwrap();
        assert!(!observation.satisfied());
        assert_eq!(
            observation.allows_delivery(),
            mode == TaskEvidenceDeliveryMode::Observe
        );
    }
    let mut malformed = empty(TaskEvidenceDeliveryMode::Enforce);
    malformed.reasons.clear();
    assert!(malformed.validate().is_err());
}

#[test]
fn observations_dedupe_only_when_the_entire_assessment_basis_is_unchanged() {
    let first = empty(TaskEvidenceDeliveryMode::Observe);
    let mut second = first.clone();
    second.observed_at = "2026-11-23T12:05:00Z".into();
    assert!(first.same_assessment_as(&second));
    second.evidence_revision += 1;
    assert!(!first.same_assessment_as(&second));
    second = first.clone();
    second.mode = TaskEvidenceDeliveryMode::Enforce;
    assert!(!first.same_assessment_as(&second));
    second = first.clone();
    second.stage = TaskEvidenceDeliveryStage::Integrate;
    assert!(!first.same_assessment_as(&second));
}

#[test]
fn evidence_binding_requires_an_exact_generation_and_closed_json() {
    let binding = TaskEvidenceDeliveryBinding {
        scope: TaskEvidenceScope {
            task_id: "task one".into(),
            scope_id: "a".repeat(64),
            acceptance_revision: 1,
            criteria_sha256: "b".repeat(64),
        },
        lease_generation: "c".repeat(64),
    };
    binding.validate().unwrap();
    let mut invalid = binding.clone();
    invalid.lease_generation.clear();
    assert!(invalid.validate().is_err());
    let mut json = serde_json::to_value(&binding).unwrap();
    json["approved"] = serde_json::json!(true);
    assert!(serde_json::from_value::<TaskEvidenceDeliveryBinding>(json).is_err());
}

#[test]
fn automatic_policy_reasons_remain_denials_in_observe_and_public_round_trip() {
    for reason in [
        TaskDeliveryEvidenceReason::AutoRequiresEnforce,
        TaskDeliveryEvidenceReason::AutoRequiresMachineCriterion,
    ] {
        let mut observation = empty(TaskEvidenceDeliveryMode::Observe);
        observation.reasons.insert(0, reason);
        observation.validate().unwrap();
        assert!(!observation.allows_delivery());
        let restored: TaskDeliveryEvidenceObservation =
            serde_json::from_str(&serde_json::to_string(&observation).unwrap()).unwrap();
        assert!(!restored.allows_delivery());
        assert_eq!(restored.reasons[0], reason);
        let mut ordinary = observation.clone();
        ordinary.reasons.remove(0);
        assert!(ordinary.allows_delivery());
        assert!(!ordinary.same_assessment_as(&observation));
    }
}

fn passed(stage: TaskEvidenceDeliveryStage) -> TaskDeliveryEvidenceObservation {
    let base = "1".repeat(40);
    let tree = "2".repeat(40);
    TaskDeliveryEvidenceObservation {
        stage,
        scope: Some(TaskEvidenceScope {
            task_id: "task-1".into(),
            scope_id: "a".repeat(64),
            acceptance_revision: 1,
            criteria_sha256: "b".repeat(64),
        }),
        evidence_revision: crate::evidence::MAX_TASK_EVIDENCE_REVISION,
        source: Some(TaskEvidenceDeliverySource {
            base_commit_sha: base.clone(),
            base_tree_sha: "3".repeat(40),
            source_commit_sha: "4".repeat(40),
            source_tree_sha: tree.clone(),
            integration: (stage == TaskEvidenceDeliveryStage::Integrate).then(|| {
                TaskEvidenceIntegrationResult {
                    base_commit_sha: base,
                    result_commit_sha: "5".repeat(40),
                    result_tree_sha: tree,
                }
            }),
        }),
        criteria: vec![TaskDeliveryCriterionObservation {
            criterion_id: "criterion-1".into(),
            state: TaskDeliveryCriterionState::HostPassed,
            reason: None,
            receipt_event_id: Some("event-1".into()),
        }],
        reasons: Vec::new(),
        ..empty(TaskEvidenceDeliveryMode::Enforce)
    }
}

#[test]
fn enforced_delivery_needs_every_criterion_and_no_open_reason() {
    let observation = passed(TaskEvidenceDeliveryStage::Push);
    observation.validate().unwrap();
    assert!(observation.satisfied() && observation.allows_delivery());

    let mut blocked = observation.clone();
    let mut row = blocked.criteria[0].clone();
    row.criterion_id = "criterion-2".into();
    row.state = TaskDeliveryCriterionState::Blocked;
    row.reason = Some(TaskDeliveryEvidenceReason::EvidenceStale);
    blocked.criteria.push(row);
    assert!(!blocked.satisfied() && !blocked.allows_delivery());
    assert!(blocked.validate().is_err(), "the reason must be listed");
    blocked.reasons = vec![TaskDeliveryEvidenceReason::EvidenceStale];
    blocked.validate().unwrap();
    assert!(!blocked.satisfied() && !blocked.allows_delivery());

    let mut open = observation;
    open.reasons = vec![TaskDeliveryEvidenceReason::EvidenceUnavailable];
    assert!(!open.satisfied() && !open.allows_delivery());
}

#[test]
fn a_satisfied_delivery_names_one_exact_source() {
    use TaskEvidenceDeliveryStage::{Integrate, Push};
    passed(Integrate).validate().unwrap();
    type Change = fn(&mut TaskDeliveryEvidenceObservation);
    let breaks: [(&str, TaskEvidenceDeliveryStage, Change); 15] = [
        ("no scope", Push, |o| o.scope = None),
        ("no source", Push, |o| o.source = None),
        ("large revision", Push, |o| o.evidence_revision += 1),
        ("time", Push, |o| o.observed_at.clear()),
        ("short object id", Push, |o| {
            o.source.as_mut().unwrap().source_tree_sha.pop();
        }),
        ("mixed object ids", Push, |o| {
            o.source.as_mut().unwrap().source_tree_sha = "2".repeat(64)
        }),
        ("not an object id", Push, |o| {
            o.source.as_mut().unwrap().source_tree_sha = "z".repeat(40)
        }),
        ("no receipt", Push, |o| {
            o.criteria[0].receipt_event_id = None
        }),
        ("a pass with a reason", Push, |o| {
            // The listed reason keeps the reason-list rule satisfied: only the pass itself is wrong.
            o.criteria[0].reason = Some(TaskDeliveryEvidenceReason::EvidenceStale);
            o.reasons = vec![TaskDeliveryEvidenceReason::EvidenceStale];
        }),
        ("a repeated criterion", Push, |o| {
            o.criteria.push(o.criteria[0].clone())
        }),
        ("a repeated reason", Push, |o| {
            o.reasons = vec![TaskDeliveryEvidenceReason::EvidenceStale; 2]
        }),
        ("an early integration", Integrate, |o| o.stage = Push),
        ("no integration", Integrate, |o| {
            o.source.as_mut().unwrap().integration = None
        }),
        ("another base", Integrate, |o| {
            let source = o.source.as_mut().unwrap();
            source.integration.as_mut().unwrap().base_commit_sha = "6".repeat(40)
        }),
        ("another tree", Integrate, |o| {
            let source = o.source.as_mut().unwrap();
            source.integration.as_mut().unwrap().result_tree_sha = "6".repeat(40)
        }),
    ];
    for (name, stage, change) in breaks {
        let mut changed = passed(stage);
        change(&mut changed);
        assert!(changed.validate().is_err(), "{name}");
    }
    let mut pending = passed(Integrate);
    pending.source.as_mut().unwrap().integration = None;
    pending.reasons = vec![TaskDeliveryEvidenceReason::IntegrationSourceMismatch];
    pending.validate().unwrap();
}

#[test]
fn labels_match_the_stored_names_and_every_reason_fits_one_observation() {
    use TaskDeliveryEvidenceReason::*;
    use TaskEvidenceDeliveryStage::*;
    for stage in [Push, PullRequest, Integrate] {
        assert_eq!(serde_json::to_value(stage).unwrap(), stage.label());
    }
    let mut all = empty(TaskEvidenceDeliveryMode::Observe);
    all.reasons = vec![
        CriteriaMissing,
        CriteriaNotMet,
        EvidenceMissing,
        EvidenceStale,
        EvidenceUnavailable,
        IntegrationSourceMismatch,
        AutoRequiresEnforce,
        AutoRequiresMachineCriterion,
    ];
    all.validate().unwrap();
    for reason in all.reasons {
        assert_eq!(serde_json::to_value(reason).unwrap(), reason.label());
    }
}

#[test]
fn a_delivery_page_is_bounded() {
    let mut full = passed(TaskEvidenceDeliveryStage::Push);
    let row = full.criteria[0].clone();
    full.criteria = (0..crate::evidence::MAX_TASK_EVIDENCE_PAGE)
        .map(|index| TaskDeliveryCriterionObservation {
            criterion_id: format!("criterion-{index}"),
            ..row.clone()
        })
        .collect();
    full.validate().unwrap();
    full.criteria.push(row);
    full.criteria.last_mut().unwrap().criterion_id = "one-more".into();
    assert!(full.validate().is_err());
}
