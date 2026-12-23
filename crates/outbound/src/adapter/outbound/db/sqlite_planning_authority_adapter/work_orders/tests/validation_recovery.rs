use std::sync::{Arc, Barrier};

use super::super::test_support::validation_recovery::*;
use super::*;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::port::outbound::planning_work_order_repository_port::{
    PlanningValidationRecoveryKind, PlanningValidationRecoveryOutcome,
    PlanningValidationRecoveryReceipt, PlanningWorkControlAction,
    PlanningWorkControlRepositoryPort, PlanningWorkPermitRepositoryPort, PlanningWorkPermitStage,
};
use crate::domain::parallel_mode::{
    PrValidationCommitSha, PrValidationEvent, PrValidationPhase, PrValidationRecord,
    PrValidationRecordKey, PrValidationRemediationCorrelation, PrValidationTarget,
    PrValidationTargetShaSnapshot, PrValidationTerminalReason,
};

mod edge_cases;

fn load(workspace: &str, key: &str) -> PrValidationRecord {
    SqlitePlanningAuthorityAdapter::new()
        .load_runtime_pr_validation_record(workspace, &PrValidationRecordKey::new(key).unwrap())
        .unwrap()
        .unwrap()
}

#[test]
fn completed_recovery_is_once_only_and_replays_after_control_or_planning_changes() {
    let (workspace, original) = setup(
        "recovery-replay",
        PrValidationTerminalReason::ObservationFailed,
    );
    let order = stored(&workspace, "order-a");
    let before = snapshot(&workspace);
    let request = request(&original, &order, before.planning_revision);
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let first = adapter
        .recover_work_order_validation(&workspace, request)
        .unwrap();
    let successor = registered(&first);
    assert_eq!(load(&workspace, original.key().as_str()), original);
    assert_eq!(
        load(&workspace, &successor).phase(),
        PrValidationPhase::Registered
    );
    assert_eq!(load(&workspace, &successor).observation_revision(), 0);
    assert_eq!(snapshot(&workspace), before);
    assert_eq!(count(&workspace, "planning_work_order_started_tasks"), 0);
    adapter
        .apply_work_order_control(
            &workspace,
            "order-a",
            "cancel-after-recovery",
            PlanningWorkControlAction::Cancel,
        )
        .unwrap();
    assert_eq!(
        SqlitePlanningAuthorityAdapter::new()
            .recover_work_order_validation(&workspace, request)
            .unwrap(),
        first,
    );
    let mut conflict = request;
    conflict.policy_version = "other-policy";
    assert!(
        adapter
            .recover_work_order_validation(&workspace, conflict)
            .is_err()
    );
    assert_eq!(
        count(&workspace, "planning_work_order_validation_recoveries"),
        1
    );
    assert_eq!(count(&workspace, "runtime_pr_validation_records"), 2);
    assert_eq!(count(&workspace, "planning_work_order_validation_links"), 2);
    assert_eq!(load(&workspace, original.key().as_str()), original);
}

#[test]
fn concurrent_recovery_claims_share_one_successor_and_receipt() {
    let (workspace, original) = setup(
        "recovery-concurrent",
        PrValidationTerminalReason::ObservationFailed,
    );
    let order = stored(&workspace, "order-a");
    let revision = snapshot(&workspace).planning_revision;
    let barrier = Arc::new(Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let (workspace, original, order, barrier) = (
                workspace.clone(),
                original.clone(),
                order.clone(),
                barrier.clone(),
            );
            std::thread::spawn(move || {
                barrier.wait();
                SqlitePlanningAuthorityAdapter::new()
                    .recover_work_order_validation(&workspace, request(&original, &order, revision))
                    .unwrap()
            })
        })
        .collect();
    let mut receipts = threads.into_iter().map(|thread| thread.join().unwrap());
    assert_eq!(receipts.next(), receipts.next());
    assert_eq!(
        count(&workspace, "planning_work_order_validation_recoveries"),
        1
    );
    assert_eq!(count(&workspace, "runtime_pr_validation_records"), 2);
}

#[test]
fn failed_receipt_write_rolls_back_successor_link_events_and_metadata() {
    let (workspace, original) = setup(
        "recovery-rollback",
        PrValidationTerminalReason::ObservationFailed,
    );
    let order = stored(&workspace, "order-a");
    let before = snapshot(&workspace);
    let metadata_before = metadata(&workspace);
    let event_count = count(&workspace, "runtime_events");
    connection(&workspace).execute_batch(
        "CREATE TRIGGER reject_recovery_receipt BEFORE INSERT ON planning_work_order_validation_recoveries
         BEGIN SELECT RAISE(ABORT,'synthetic receipt failure'); END;"
    ).unwrap();
    assert!(
        SqlitePlanningAuthorityAdapter::new()
            .recover_work_order_validation(
                &workspace,
                request(&original, &order, before.planning_revision),
            )
            .is_err()
    );
    assert_eq!(count(&workspace, "runtime_pr_validation_records"), 1);
    assert_eq!(count(&workspace, "planning_work_order_validation_links"), 1);
    assert_eq!(
        count(&workspace, "planning_work_order_validation_recoveries"),
        0
    );
    assert_eq!(count(&workspace, "runtime_events"), event_count);
    assert_eq!(metadata(&workspace), metadata_before);
    assert_eq!(snapshot(&workspace), before);
    assert_eq!(load(&workspace, original.key().as_str()), original);
}

#[test]
fn recovery_never_bypasses_control_epoch_policy_gate_or_operator_pause() {
    for scenario in 0..10 {
        let (workspace, original) = setup(
            &format!("recovery-fence-{scenario}"),
            PrValidationTerminalReason::ObservationFailed,
        );
        let adapter = SqlitePlanningAuthorityAdapter::new();
        let order = stored(&workspace, "order-a");
        let mut request = request(&original, &order, snapshot(&workspace).planning_revision);
        match scenario {
            0..=3 => {
                let action = [
                    PlanningWorkControlAction::Hold,
                    PlanningWorkControlAction::TakeOver,
                    PlanningWorkControlAction::Cancel,
                    PlanningWorkControlAction::Untrack,
                ][scenario];
                adapter
                    .apply_work_order_control(&workspace, "order-a", "control", action)
                    .unwrap();
            }
            4 => request.authorization_epoch = 1,
            5 => request.policy_version = "stale-policy",
            6 => request.gate_revision = 2,
            7 => {
                adapter
                    .revoke_work_order_permits(
                        &workspace,
                        "order-a",
                        &PlanningWorkPermitStage::ALL,
                        "revoked",
                    )
                    .unwrap();
            }
            8 => {
                connection(&workspace)
                    .execute(
                        "UPDATE runtime_pr_validation_records SET operator_paused=1",
                        [],
                    )
                    .unwrap();
            }
            _ => {
                connection(&workspace)
                    .execute(
                        "UPDATE runtime_pr_validation_records SET poll_lease_token='in-flight',
                 poll_lease_expires_at='2999-01-01T00:00:00+00:00'",
                        [],
                    )
                    .unwrap();
            }
        }
        let result = adapter
            .recover_work_order_validation(&workspace, request)
            .unwrap();
        assert!(
            matches!(
                result.outcome,
                PlanningValidationRecoveryOutcome::Blocked { .. }
            ),
            "scenario {scenario}"
        );
        assert_eq!(
            count(&workspace, "planning_work_order_validation_recoveries"),
            0
        );
        assert_eq!(count(&workspace, "runtime_pr_validation_records"), 1);
    }
}

#[test]
fn original_revision_or_current_execution_drift_requires_a_new_observation() {
    for scenario in 0..3 {
        let (workspace, original) = setup(
            &format!("recovery-stale-{scenario}"),
            PrValidationTerminalReason::ObservationFailed,
        );
        let adapter = SqlitePlanningAuthorityAdapter::new();
        let order = stored(&workspace, "order-a");
        let before = snapshot(&workspace);
        let mut request = request(&original, &order, before.planning_revision);
        match scenario {
            0 => {
                let changed = failed_record(
                    original.key().as_str(),
                    100,
                    PrValidationTerminalReason::ObservationFailed,
                );
                assert!(
                    adapter
                        .compare_and_swap_runtime_pr_validation_record(
                            &workspace,
                            original.key(),
                            Some(&original),
                            Some(&changed),
                        )
                        .unwrap()
                );
            }
            1 => {
                let mut document = before.task_authority.clone();
                document.tasks[0].updated_at = "2026-11-21T10:00:00Z".into();
                commit_document(&workspace, Some(before.planning_revision), &document);
            }
            _ => request.is_current_terminal = false,
        }
        let receipt = adapter
            .recover_work_order_validation(&workspace, request)
            .unwrap();
        assert!(matches!(
            receipt.outcome,
            PlanningValidationRecoveryOutcome::Blocked { .. }
        ));
        assert_eq!(
            count(&workspace, "planning_work_order_validation_recoveries"),
            0
        );
    }
}

#[test]
fn successor_keeps_provider_pacing_without_reusing_the_original_poll_lease() {
    let (workspace, original) = setup(
        "recovery-pacing",
        PrValidationTerminalReason::ObservationFailed,
    );
    connection(&workspace)
        .execute(
            "UPDATE runtime_pr_validation_records SET next_poll_at='2999-02-01T00:00:00+00:00',
         last_polled_at='2026-11-21T00:00:00+00:00',poll_attempt=7,consecutive_error_count=3,
         last_error_class='transient',rate_limit_remaining=0,
         rate_limit_reset_at='2999-02-02T00:00:00+00:00',
         poll_lease_token='expired',poll_lease_expires_at='2000-01-01T00:00:00+00:00'",
            [],
        )
        .unwrap();
    let order = stored(&workspace, "order-a");
    let receipt = SqlitePlanningAuthorityAdapter::new()
        .recover_work_order_validation(
            &workspace,
            request(&original, &order, snapshot(&workspace).planning_revision),
        )
        .unwrap();
    let successor = registered(&receipt);
    let pacing: (String,i64,i64,i64,String,Option<String>) = connection(&workspace).query_row(
        "SELECT next_poll_at,poll_attempt,consecutive_error_count,rate_limit_remaining,
         rate_limit_reset_at,poll_lease_token FROM runtime_pr_validation_records WHERE record_key=?1",
        [&successor], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)),
    ).unwrap();
    assert_eq!(
        pacing,
        (
            "2999-02-01T00:00:00+00:00".into(),
            7,
            3,
            0,
            "2999-02-02T00:00:00+00:00".into(),
            None,
        )
    );
    assert_eq!(load(&workspace, original.key().as_str()), original);
}

#[test]
fn recovery_chain_keeps_its_first_origin_and_pr_lookup_selects_the_successor() {
    let (workspace, original) = setup(
        "recovery-chain",
        PrValidationTerminalReason::ObservationFailed,
    );
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let order = stored(&workspace, "order-a");
    let revision = snapshot(&workspace).planning_revision;
    let first = registered(
        &adapter
            .recover_work_order_validation(&workspace, request(&original, &order, revision))
            .unwrap(),
    );
    let prior = load(&workspace, &first);
    let failed = prior
        .transition(PrValidationEvent::BeginPreMergeObservation)
        .unwrap()
        .transition(PrValidationEvent::ObservationCheckpointed {
            delivery_revision: 1,
            cursor: None,
            evidence_fingerprint: "next-round".into(),
        })
        .unwrap()
        .transition(PrValidationEvent::Fail(
            PrValidationTerminalReason::ObservationFailed,
        ))
        .unwrap();
    assert!(
        adapter
            .compare_and_swap_runtime_pr_validation_record(
                &workspace,
                failed.key(),
                Some(&prior),
                Some(&failed),
            )
            .unwrap()
    );
    let mut next = request(&failed, &order, revision);
    next.command_id = "recover-2";
    next.terminal_record_id = "terminal-2";
    let latest = registered(
        &adapter
            .recover_work_order_validation(&workspace, next)
            .unwrap(),
    );
    assert_eq!(
        adapter
            .resolve_runtime_pr_validation_successor_key(&workspace, original.key())
            .unwrap()
            .as_str(),
        latest
    );
    assert_eq!(
        adapter
            .load_runtime_pr_validation_record_for_pr(&workspace, 1)
            .unwrap()
            .unwrap()
            .key()
            .as_str(),
        latest
    );
    assert_eq!(
        adapter
            .load_work_order_validation_recovery_origin(&workspace, &latest)
            .unwrap()
            .as_deref(),
        Some(original.key().as_str())
    );
    assert_eq!(load(&workspace, original.key().as_str()), original);
    assert_eq!(load(&workspace, &first), failed);
}

#[test]
fn copied_remediation_correlation_resolves_to_the_successor_and_keeps_task_state() {
    let (workspace, original) = setup(
        "recovery-existing-correlation",
        PrValidationTerminalReason::ObservationFailed,
    );
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let before = snapshot(&workspace);
    let mut document = candidate(&before, "existing-remediation");
    document.tasks.last_mut().unwrap().status = TaskStatus::AwaitingUser;
    commit_document(&workspace, Some(before.planning_revision), &document);
    adapter
        .link_supplemental_task(&workspace, "order-a", "existing-remediation")
        .unwrap();
    let finding = finding();
    let correlated = PrValidationRecord::register(
        original.key().clone(),
        original.target().clone(),
        original.target_shas().clone(),
    )
    .transition(PrValidationEvent::BeginPreMergeObservation)
    .unwrap()
    .transition(PrValidationEvent::FindingObserved(finding.clone()))
    .unwrap()
    .transition(PrValidationEvent::RemediationQueued(
        PrValidationRemediationCorrelation::new(
            finding.key().clone(),
            PrValidationRecordKey::new("existing-remediation").unwrap(),
        ),
    ))
    .unwrap()
    .transition(PrValidationEvent::Fail(
        PrValidationTerminalReason::ObservationFailed,
    ))
    .unwrap();
    assert!(
        adapter
            .compare_and_swap_runtime_pr_validation_record(
                &workspace,
                original.key(),
                Some(&original),
                Some(&correlated),
            )
            .unwrap()
    );
    adapter
        .set_work_order_permit_basis(&workspace, "order-a", &basis(2))
        .unwrap();
    let order = stored(&workspace, "order-a");
    let before = snapshot(&workspace);
    let mut recovery = request(&correlated, &order, before.planning_revision);
    recovery.gate_revision = 2;
    let successor = registered(
        &adapter
            .recover_work_order_validation(&workspace, recovery)
            .unwrap(),
    );
    let selected = adapter
        .load_runtime_pr_validation_record_for_remediation(&workspace, "existing-remediation")
        .unwrap()
        .unwrap();
    assert_eq!(selected.key().as_str(), successor);
    assert_eq!(selected.phase(), PrValidationPhase::RemediationRunning);
    assert_eq!(
        selected.remediation_for(finding.key()),
        correlated.remediation_for(finding.key())
    );
    assert_eq!(snapshot(&workspace), before);
    assert_eq!(load(&workspace, original.key().as_str()), correlated);
}
