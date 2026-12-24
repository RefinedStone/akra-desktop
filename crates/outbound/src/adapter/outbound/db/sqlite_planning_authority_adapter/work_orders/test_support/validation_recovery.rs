//! 실패로 끝난 검증 기록 하나와 그 회복 요청이다.
use super::*;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningValidationRecoveryKind, PlanningValidationRecoveryOutcome,
    PlanningValidationRecoveryReceipt, PlanningValidationRecoveryRequest, PlanningWorkPermitBasis,
    PlanningWorkPermitRepositoryPort,
};
use crate::domain::parallel_mode::{
    PrValidationCommitSha, PrValidationEvent, PrValidationFinding, PrValidationFindingKey,
    PrValidationFindingSource, PrValidationRecord, PrValidationRecordKey, PrValidationTarget,
    PrValidationTargetShaSnapshot, PrValidationTerminalReason,
};

pub fn basis(revision: u64) -> PlanningWorkPermitBasis {
    PlanningWorkPermitBasis {
        delivery_review: None,
        authorization_epoch: 0,
        policy_version: "policy".into(),
        field_hash: "field".into(),
        gate_revision: revision,
        source_sha: "a".repeat(40),
    }
}

pub fn finding() -> PrValidationFinding {
    PrValidationFinding::new(
        PrValidationFindingKey::new(PrValidationFindingSource::new("ci").unwrap(), "finding")
            .unwrap(),
        PrValidationCommitSha::new("a".repeat(40)).unwrap(),
        "Repair the configured check",
    )
    .unwrap()
}

pub fn failed_record(
    key: &str,
    revision: u64,
    reason: PrValidationTerminalReason,
) -> PrValidationRecord {
    PrValidationRecord::register(
        PrValidationRecordKey::new(key).unwrap(),
        PrValidationTarget::new("synthetic/repository", 1).unwrap(),
        PrValidationTargetShaSnapshot::new(
            PrValidationCommitSha::new("a".repeat(40)).unwrap(),
            PrValidationCommitSha::new("b".repeat(40)).unwrap(),
        ),
    )
    .transition(PrValidationEvent::BeginPreMergeObservation)
    .unwrap()
    .transition(PrValidationEvent::ObservationCheckpointed {
        delivery_revision: revision,
        cursor: Some("original-cursor".into()),
        evidence_fingerprint: "original-evidence".into(),
    })
    .unwrap()
    .transition(PrValidationEvent::Fail(reason))
    .unwrap()
}

pub fn setup(label: &str, reason: PrValidationTerminalReason) -> (String, PrValidationRecord) {
    setup_with_record(label, failed_record("validation-original", 99, reason))
}

pub fn setup_with_record(
    label: &str,
    original: PrValidationRecord,
) -> (String, PrValidationRecord) {
    let workspace = workspace(label);
    seed(&workspace, vec![]);
    register_next(&workspace, "order-a", "original");
    let adapter = SqlitePlanningAuthorityAdapter::new();
    adapter
        .set_work_order_permit_basis(&workspace, "order-a", &basis(1))
        .unwrap();
    assert!(
        adapter
            .compare_and_swap_runtime_pr_validation_record(
                &workspace,
                original.key(),
                None,
                Some(&original),
            )
            .unwrap()
    );
    adapter
        .link_work_order_validation_record(&workspace, original.key().as_str(), "original")
        .unwrap();
    (workspace, original)
}

pub fn request<'a>(
    original: &'a PrValidationRecord,
    order: &'a PlanningWorkOrderRecord,
    revision: i64,
) -> PlanningValidationRecoveryRequest<'a> {
    PlanningValidationRecoveryRequest {
        command_id: "recover-1",
        work_order_id: "order-a",
        terminal_record_id: "terminal-1",
        kind: if original.terminal_reason()
            == Some(&PrValidationTerminalReason::RemediationAdmissionFailed)
        {
            PlanningValidationRecoveryKind::QueueRecovery
        } else {
            PlanningValidationRecoveryKind::ObserveAgain
        },
        authorization_epoch: 0,
        gate_revision: 1,
        policy_version: "policy",
        original,
        observed_work_order: order,
        observed_planning_revision: revision,
        is_current_terminal: true,
    }
}

pub fn registered(receipt: &PlanningValidationRecoveryReceipt) -> String {
    match &receipt.outcome {
        PlanningValidationRecoveryOutcome::Registered {
            validation_record_key,
        } => validation_record_key.clone(),
        other => panic!("expected recovery registration, got {other:?}"),
    }
}
