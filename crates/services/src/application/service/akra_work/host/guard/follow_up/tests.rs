use super::super::moves_tests::{RecoveryEvidence, code};
use super::super::test_fixture::NOW;
use super::*;

fn retire(e: &mut RecoveryEvidence) -> bool {
    release(&e.work, &mut e.row, &e.access, &e.attempts, &e.receipts)
}

#[test]
fn archived_pass_unlinks_terminal_repair_without_attributing_or_replenishing() {
    let mut e = RecoveryEvidence::fixture(false);
    e.row.repairs_left = 1;
    e.access = observe(
        &e.work,
        &mut e.row,
        &code('c', "prefs.json", Some(('d', "prefs.json", true))),
        NOW + 7,
        Some("authorized".into()),
    )
    .unwrap();
    assert!(!e.verified());
    let old = e.row.clone();
    let work = e.work.clone();
    assert!(retire(&mut e));
    assert!(e.row.follow_up.is_none());
    assert_eq!(e.row.watch, old.watch);
    assert_eq!(e.row.adoption_version, old.adoption_version);
    assert_eq!(e.row.repairs_left, old.repairs_left);
    assert_eq!(e.row.deadline, old.deadline);
    assert_eq!(e.work, work);
    assert!(!retire(&mut e));
    e.access = observe(
        &e.work,
        &mut e.row,
        &code('d', "prefs.json", Some(('e', "prefs.json", false))),
        NOW + 8,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(
        e.row.watch.current_state(&e.access),
        Some(WatchState::ReproducedFailure)
    );
    let old_problem = &old.watch.history()[0];
    assert_ne!(e.row.watch.problem().unwrap().id, old_problem.id);
    reserve(&mut e.work, &mut e.row, &e.access, false).unwrap();
    assert_ne!(e.row.follow_up.as_ref(), old.follow_up.as_ref());
    assert_eq!(e.work.chunks[0], work.chunks[0]);
    assert_eq!(e.row.watch.history(), old.watch.history());
    assert_eq!(e.row.repairs_left, 0);
    assert!(reserve(&mut e.work, &mut e.row, &e.access, true).is_err());
}

#[test]
fn unknown_or_explicit_stop_or_incomplete_work_never_retires_link() {
    for stage in [WorkStage::Doing, WorkStage::Checking, WorkStage::Stopped] {
        let mut e = RecoveryEvidence::fixture(false);
        e.work.stage = stage;
        assert!(!retire(&mut e), "{stage:?}");
        assert!(e.row.follow_up.is_some());
    }
    let mut e = RecoveryEvidence::fixture(true);
    assert!(!retire(&mut e)); // explicit domain stop, even if Work says Done
    let mut e = RecoveryEvidence::fixture(false);
    e.access = observe(
        &e.work,
        &mut e.row,
        &code('c', "prefs.json", None),
        NOW + 7,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(
        e.row.watch.current_state(&e.access),
        Some(WatchState::Unknown)
    );
    assert!(!retire(&mut e));
    let mut e = RecoveryEvidence::fixture(false);
    e.row.follow_up = Some("other-adoption/watch/old".into());
    assert!(!retire(&mut e));
}

#[test]
fn missing_integrated_receipt_open_attempt_or_sent_dropped_is_not_terminal() {
    let mut e = RecoveryEvidence::fixture(false);
    e.receipts.remove(1); // exact builder's integration missing
    assert!(!retire(&mut e));
    for state in [
        AttemptState::Sending,
        AttemptState::Thrown,
        AttemptState::Quiet,
    ] {
        let mut e = RecoveryEvidence::fixture(false);
        let mut outstanding = e.attempts[0].clone();
        outstanding.id.push_str("-other");
        outstanding.state = state;
        e.attempts.push(outstanding);
        assert!(!retire(&mut e), "{state:?}");
    }
    let mut e = RecoveryEvidence::fixture(false);
    e.work.chunks[0].state = ChunkState::Dropped;
    e.work.chunks[0].pull = None;
    e.work.chunks[0].attempt_id = None;
    e.attempts[0].state = AttemptState::Dropped;
    assert!(!retire(&mut e)); // sent, logical drop only
    let mut e = RecoveryEvidence::fixture(false);
    e.attempts[0].throw.as_mut().unwrap().messages[0].sent = None;
    assert!(!retire(&mut e)); // ambiguous send response
    let mut e = RecoveryEvidence::fixture(false);
    let mut unknown_kernel = e.attempts[0].clone();
    unknown_kernel.id.push_str("-kernel");
    unknown_kernel.chunk_id = Some("another/prior/chunk".into());
    unknown_kernel.engine = Engine::Codex;
    unknown_kernel.state = AttemptState::Dropped;
    unknown_kernel.throw = None;
    unknown_kernel.linked = None;
    e.attempts.push(unknown_kernel);
    assert!(!retire(&mut e)); // kernel closure alone cannot prove no work was sent
    let mut e = RecoveryEvidence::fixture(false);
    e.attempts[0].started_at = e.row.watch.history()[0]
        .repair
        .as_ref()
        .unwrap()
        .reserved_at
        .unwrap()
        - 1;
    assert!(!retire(&mut e));
}

#[test]
fn only_known_no_dispatch_can_release_dropped_repair_without_grant() {
    for with_attempt in [false, true] {
        let mut e = RecoveryEvidence::fixture(false);
        e.row.repairs_left = 1;
        e.work.chunks[0].state = ChunkState::Dropped;
        e.work.chunks[0].pull = None;
        e.work.chunks[0].attempt_id = None;
        e.receipts.clear();
        if with_attempt {
            e.attempts.truncate(1);
            let a = &mut e.attempts[0];
            a.state = AttemptState::Failed;
            a.linked = None;
            let message = &mut a.throw.as_mut().unwrap().messages[0];
            message.sent = None;
            message.not_sent = true;
        } else {
            e.attempts.clear();
        }
        assert!(retire(&mut e));
        assert!(e.row.follow_up.is_none());
        assert_eq!(e.row.repairs_left, 0);
        assert_eq!(e.row.deadline, 0);
        assert!(e.row.dot.is_none());
    }
}

#[test]
fn failed_grant_never_revives_for_distinct_problem_even_after_terminal_pass() {
    let mut e = RecoveryEvidence::fixture(false);
    e.row.failed = true;
    e.row.repairs_left = 0;
    assert!(retire(&mut e));
    assert!(!e.row.failed);
    assert_eq!(e.row.repairs_left, 0);
    assert!(e.row.dot.is_none());
    e.access = observe(
        &e.work,
        &mut e.row,
        &code('c', "prefs.json", Some(('e', "prefs.json", false))),
        NOW + 7,
        Some("authorized".into()),
    )
    .unwrap();
    assert!(reserve(&mut e.work, &mut e.row, &e.access, false).is_err());
    let history = e.row.watch.history().to_vec();
    reserve(&mut e.work, &mut e.row, &e.access, true).unwrap();
    assert_eq!(e.row.watch.history(), history);
    assert_ne!(
        e.row.follow_up.as_ref().unwrap(),
        &history[0].repair.as_ref().unwrap().request_id
    );
}
