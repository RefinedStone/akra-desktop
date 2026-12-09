use super::*;
use crate::application::port::task_evidence_maintenance_contract::{
    TaskEvidenceRetirementObservation, TaskEvidenceRetirementState,
};
use std::sync::atomic::Ordering;

pub(crate) mod fixtures;
use fixtures::{Fixture, count, terminal_result};

#[test]
fn preview_keeps_observation_inside_read_guard_and_freezes_pagination_time() {
    let fixture = Fixture::new(2);
    let first = fixture
        .service
        .preview(&TaskEvidenceMaintenanceQuery {
            cursor: None,
            limit: 1,
        })
        .unwrap();
    assert_eq!(count(&fixture.state.observations), 1);
    assert!(first.truncated);
    *fixture.state.now.lock().unwrap() = "2027-01-01T00:00:00Z".to_owned();
    let second = fixture
        .service
        .preview(&TaskEvidenceMaintenanceQuery {
            cursor: first.next_cursor.clone(),
            limit: 1,
        })
        .unwrap();
    assert_eq!(second.planned_at, first.planned_at);
    assert_eq!(second.candidates[0].facts.receipt_event_id, "event-2");
    assert!(!second.truncated);
    assert_eq!(count(&fixture.state.guard_calls), 2);
    assert_eq!(count(&fixture.state.mutations), 0);
    assert_eq!(count(&fixture.state.permits), 0);
}

#[test]
fn denied_or_failed_read_transaction_does_not_return_a_candidate() {
    let denied = Fixture::new(1);
    denied.state.guard_allowed.store(false, Ordering::SeqCst);
    let plan = denied.preview();
    assert!(plan.candidates.is_empty());
    assert_eq!(count(&denied.state.observations), 0);
    assert_eq!(
        plan.protected_counts[0].reason,
        TaskEvidenceProtectionReason::ObservationUnavailable
    );

    let failed = Fixture::new(1);
    failed
        .state
        .fail_guard_after_read
        .store(true, Ordering::SeqCst);
    assert!(failed.preview().candidates.is_empty());
    assert_eq!(count(&failed.state.observations), 1);
    assert_eq!(count(&failed.state.mutations), 0);
}

#[test]
fn cancellation_and_tampered_plan_cannot_acquire_permit_or_prepare_files() {
    let fixture = Fixture::new(1);
    let plan = fixture.preview();
    assert!(
        fixture
            .service
            .apply(plan.clone(), &mut |_| Ok(false))
            .unwrap()
            .is_none()
    );
    let mut tampered = plan;
    tampered.candidate_bytes += 1;
    let mut confirmed = false;
    assert!(
        fixture
            .service
            .apply(tampered, &mut |_| {
                confirmed = true;
                Ok(true)
            })
            .is_err()
    );
    assert!(!confirmed);
    assert_eq!(count(&fixture.state.permits), 0);
    assert_eq!(count(&fixture.state.preparations), 0);
    assert_eq!(count(&fixture.state.mutations), 0);
}

#[test]
fn binding_change_after_confirmation_stops_before_native_preparation() {
    let fixture = Fixture::new(1);
    let plan = fixture.preview();
    let report = fixture
        .service
        .apply(plan, &mut |_| {
            fixture.state.binding.lock().unwrap().repository_identity =
                format!("akra-repository-incarnation-v1:{}", "9".repeat(64));
            Ok(true)
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        report.interrupted,
        Some(TaskEvidenceRetirementReason::BindingChanged)
    );
    assert_eq!(count(&fixture.state.permits), 1);
    assert_eq!(count(&fixture.state.preparations), 0);
    assert_eq!(count(&fixture.state.mutations), 0);
}

#[test]
fn terminal_replay_returns_zero_refund_before_any_native_preparation() {
    let fixture = Fixture::new(1);
    let plan = fixture.preview();
    *fixture.state.replay.lock().unwrap() = Some(terminal_result(
        &plan.candidates[0],
        true,
        TaskEvidenceRetirementObservation::ObservedRemoval,
    ));
    let report = fixture
        .service
        .apply(plan, &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert_eq!(
        report.results[0].state,
        TaskEvidenceRetirementState::AlreadyRetired
    );
    assert_eq!(report.confirmed_refunded_bytes, 0);
    assert_eq!(count(&fixture.state.preparations), 0);
    assert_eq!(count(&fixture.state.recoveries), 0);
    assert_eq!(count(&fixture.state.native_removals), 0);
    assert_eq!(count(&fixture.state.mutations), 0);
}

#[test]
fn resume_uses_original_journal_observation_and_separate_absence_recovery() {
    let fixture = Fixture::new(1);
    fixture.install_pending_intent();
    fixture.state.fail_prepare.store(true, Ordering::SeqCst);
    let plan = fixture.preview();
    assert_eq!(count(&fixture.state.guard_calls), 0);
    assert_eq!(count(&fixture.state.observations), 0);
    let report = fixture
        .service
        .apply(plan, &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert_eq!(
        report.results[0].observation,
        TaskEvidenceRetirementObservation::ObservedAbsence
    );
    assert_eq!(report.confirmed_refunded_bytes, 3);
    assert_eq!(count(&fixture.state.native_removals), 0);
    assert_eq!(count(&fixture.state.native_absences), 1);
}

#[test]
fn changed_intent_and_new_missing_file_do_not_authorize_absence_refund() {
    let fixture = Fixture::new(1);
    fixture.install_pending_intent();
    let plan = fixture.preview();
    fixture
        .state
        .intent
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .intent_sha256 = "9".repeat(64);
    let report = fixture
        .service
        .apply(plan, &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert_eq!(
        report.results[0].state,
        TaskEvidenceRetirementState::PendingUnknown
    );
    assert_eq!(count(&fixture.state.preparations), 0);
    assert_eq!(count(&fixture.state.recoveries), 0);
    assert_eq!(count(&fixture.state.mutations), 0);

    let missing = Fixture::new(1);
    missing.state.fail_prepare.store(true, Ordering::SeqCst);
    let report = missing
        .service
        .apply(missing.preview(), &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert_eq!(
        report.results[0].state,
        TaskEvidenceRetirementState::Rejected
    );
    assert_eq!(report.confirmed_refunded_bytes, 0);
    assert_eq!(count(&missing.state.recoveries), 0);
}

#[test]
fn post_removal_error_preserves_confirmed_results_and_reports_unknown_without_private_error() {
    let fixture = Fixture::new(2);
    *fixture.state.fail_after_event.lock().unwrap() = Some("event-2".to_owned());
    let report = fixture
        .service
        .apply(fixture.preview(), &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert_eq!(report.results.len(), 2);
    assert_eq!(
        report.results[0].state,
        TaskEvidenceRetirementState::Retired
    );
    assert_eq!(
        report.results[1].state,
        TaskEvidenceRetirementState::PendingUnknown
    );
    assert_eq!(
        report.results[1].reason,
        Some(TaskEvidenceRetirementReason::CommitUnknown)
    );
    assert_eq!(report.confirmed_refunded_bytes, 3);
    assert_eq!(count(&fixture.state.native_removals), 2);
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("fixture private error")
    );
}

#[test]
fn lost_pool_identity_keeps_completed_result_and_stops_remaining_candidates() {
    let fixture = Fixture::new(2);
    fixture
        .state
        .lose_permit_after_remove
        .store(true, Ordering::SeqCst);
    let report = fixture
        .service
        .apply(fixture.preview(), &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.confirmed_refunded_bytes, 3);
    assert_eq!(
        report.interrupted,
        Some(TaskEvidenceRetirementReason::BindingChanged)
    );
    assert_eq!(count(&fixture.state.preparations), 1);
    assert_eq!(count(&fixture.state.native_removals), 1);
}

#[test]
fn history_and_empty_plan_never_enter_mutation_or_native_paths() {
    let fixture = Fixture::new(0);
    assert!(
        fixture
            .service
            .history(&TaskEvidenceRetirementHistoryQuery::default())
            .unwrap()
            .entries
            .is_empty()
    );
    let report = fixture
        .service
        .apply(fixture.preview(), &mut |_| Ok(true))
        .unwrap()
        .unwrap();
    assert!(report.results.is_empty());
    assert_eq!(count(&fixture.state.histories), 1);
    assert_eq!(count(&fixture.state.permits), 0);
    assert_eq!(count(&fixture.state.preparations), 0);
    assert_eq!(count(&fixture.state.mutations), 0);
}
