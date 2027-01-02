use crate::adapter::outbound::db::sqlite_planning_authority_adapter::work_orders_test_support::validation_recovery::*;
use crate::adapter::outbound::db::sqlite_planning_authority_adapter::work_orders_test_support::*;
use crate::adapter::outbound::db::sqlite_planning_authority_adapter::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::filesystem::planning_workspace::FilesystemPlanningWorkspaceAdapter;
use crate::application::port::outbound::planning_work_order_repository_port::{PlanningWorkControlRepositoryPort, PlanningWorkOrderRepositoryPort, PlanningWorkPermitRepositoryPort};
use crate::application::port::outbound::planning_worker_port::NoopPlanningWorkerPort;
use crate::application::port::outbound::pr_validation_remediation_port::{PrValidationRemediationKey, PrValidationRemediationPort, PrValidationRemediationRequest};
use crate::application::service::parallel_mode::PlanningQueuePrValidationRemediationPort;
use crate::application::service::planning::PlanningServices;
use crate::domain::parallel_mode::{PrValidationRecordKey, PrValidationTarget, PrValidationTerminalReason};
use sha2::{Digest, Sha256};
use std::sync::Arc;

fn canonical_request(key: &str) -> PrValidationRemediationRequest {
    let finding = finding();
    let mut digest = Sha256::new();
    for part in [
        key,
        finding.target_sha().as_str(),
        finding.key().source().as_str(),
    ] {
        digest.update(part);
        digest.update([0]);
    }
    digest.update(finding.key().provider_event_id());
    PrValidationRemediationRequest {
        idempotency_key: PrValidationRemediationKey::new(format!(
            "pr-remediation-{:x}",
            digest.finalize()
        ))
        .unwrap(),
        validation_record_key: PrValidationRecordKey::new(key).unwrap(),
        target: PrValidationTarget::new("synthetic/repository", 1).unwrap(),
        target_sha: finding.target_sha().clone(),
        finding_key: finding.key().clone(),
        summary: finding.summary().to_owned(),
    }
}

#[test]
fn queue_recovery_reuses_an_admitted_task_even_when_the_original_ack_was_lost() {
    let (workspace, original) = setup(
        "recovery-queue-receipt",
        PrValidationTerminalReason::RemediationAdmissionFailed,
    );
    let adapter = Arc::new(SqlitePlanningAuthorityAdapter::new());
    let planning = PlanningServices::from_ports(
        Arc::new(FilesystemPlanningWorkspaceAdapter::new()),
        adapter.clone(),
        adapter.clone(),
        Arc::new(NoopPlanningWorkerPort),
    )
    .with_work_order_repository(adapter.clone());
    let port = PlanningQueuePrValidationRemediationPort::new(&planning.queue, &workspace);
    let admitted = port
        .request_remediation(&canonical_request(original.key().as_str()))
        .unwrap();
    // The task transaction committed, but the original validation record never got its ACK.
    assert!(original.remediation_for_task(admitted.as_str()).is_none());
    adapter
        .set_work_order_permit_basis(&workspace, "order-a", &basis(2))
        .unwrap();
    adapter
        .set_work_order_execution_limit(&workspace, "order-a", 0)
        .unwrap();
    let before = snapshot(&workspace);
    let order = stored(&workspace, "order-a");
    let mut recovery = request(&original, &order, before.planning_revision);
    recovery.gate_revision = 2;
    let successor = registered(
        &adapter
            .recover_work_order_validation(&workspace, recovery)
            .unwrap(),
    );
    for _ in 0..3 {
        assert_eq!(
            port.request_remediation(&canonical_request(&successor))
                .unwrap(),
            admitted
        );
    }
    assert_eq!(snapshot(&workspace), before);
    assert_eq!(count(&workspace, "planning_work_order_task_admissions"), 1);
    assert_eq!(count(&workspace, "planning_work_order_started_tasks"), 0);
    assert_eq!(
        stored(&workspace, "order-a").task_ids,
        ["original", admitted.as_str()]
    );
}
