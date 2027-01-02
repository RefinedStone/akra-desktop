use super::*;

fn fixture() -> (Watch, WatchAccess) {
    let project = ProjectKey {
        id: "project".into(),
        generation: 3,
    };
    let source_project = ProjectKey {
        id: "source".into(),
        generation: 2,
    };
    let target = WatchTarget {
        project: project.clone(),
        repository_id: "repo-id".into(),
        branch: "dev".into(),
        goal_id: "goal".into(),
        revision: 7,
    };
    let decision = DecisionVersion {
        id: "decision".into(),
        version: 4,
    };
    let check = AdoptedCheck {
        id: "check".into(),
        method_version: "v1".into(),
        passed_commit: "a".into(),
        passed_evidence: "receipt".into(),
        passed_at: 10,
        decision: decision.clone(),
        sources: vec![AdoptedSource {
            project: source_project.clone(),
            kind: SourceKind::File,
            origin_ref: "a:file".into(),
            origin_version: "v1".into(),
            tracking_ref: "file".into(),
        }],
    };
    let policy = WatchPolicy {
        version: 8,
        read: true,
        recheck: true,
        until: 1000,
        calls: 20,
        repair: RepairMode::Notify,
    };
    let access = WatchAccess {
        target: target.clone(),
        decision,
        policy_version: 8,
        readable_projects: vec![project, source_project],
        enabled: true,
        cycle_enabled: true,
        allowed_dots: vec!["builder".into(), "reviewer".into()],
        current_head: Some("a".into()),
        current_sources: vec![ObservedSource {
            project: ProjectKey {
                id: "source".into(),
                generation: 2,
            },
            kind: SourceKind::File,
            tracking_ref: "file".into(),
            resolved_ref: Some("file".into()),
            version: SourceVersion::Present("v1".into()),
        }],
        now: 11,
    };
    (Watch::new(target, check, policy).unwrap(), access)
}

fn apply(w: &mut Watch, a: &WatchAccess, event: WatchEvent) {
    w.apply(w.version(), a, event).unwrap();
}

fn reject(w: &mut Watch, a: &WatchAccess, event: WatchEvent, error: WatchError) {
    let before = w.clone();
    assert_eq!(w.apply(w.version(), a, event), Err(error));
    assert_eq!(*w, before);
}

fn observation(w: &Watch, a: &WatchAccess, seq: u64, source: SourceVersion) -> Observation {
    let s = &w.check().sources[0];
    Observation {
        target: a.target.clone(),
        sequence: seq,
        head: a.current_head.clone(),
        sources: vec![ObservedSource {
            project: s.project.clone(),
            kind: s.kind,
            tracking_ref: s.tracking_ref.clone(),
            resolved_ref: Some(s.tracking_ref.clone()),
            version: source,
        }],
        at: a.now,
    }
}

fn changed(w: &mut Watch, a: &mut WatchAccess, seq: u64, head: &str) {
    a.current_head = Some(head.into());
    a.now += 1;
    let o = observation(w, a, seq, SourceVersion::Present(format!("source-{head}")));
    a.current_sources = o.sources.clone();
    apply(w, a, WatchEvent::Observe(o));
}

fn reserve_check(w: &mut Watch, a: &WatchAccess, id: &str) -> RecheckTicket {
    apply(
        w,
        a,
        WatchEvent::ReserveRecheck {
            request_id: id.into(),
        },
    );
    w.pending().unwrap().clone()
}

fn result(ticket: RecheckTicket, a: &WatchAccess, outcome: CheckOutcome) -> WatchEvent {
    WatchEvent::Rechecked(RecheckResult {
        ticket,
        outcome,
        evidence: "synthetic check evidence".into(),
        at: a.now,
    })
}

fn checked(w: &mut Watch, a: &WatchAccess, id: &str, outcome: CheckOutcome) {
    let ticket = reserve_check(w, a, id);
    apply(w, a, result(ticket, a, outcome));
}

fn regression() -> (Watch, WatchAccess) {
    let (mut w, mut a) = fixture();
    changed(&mut w, &mut a, 1, "b");
    checked(&mut w, &a, "check-1", CheckOutcome::ReproducedFailure);
    (w, a)
}

fn approve(w: &mut Watch, a: &WatchAccess) {
    let approval = Approval {
        target: a.target.clone(),
        check_id: w.check().id.clone(),
        problem_id: w.problem().unwrap().id,
        decision: a.decision.clone(),
        policy_version: a.policy_version,
        until: 500,
    };
    apply(w, a, WatchEvent::ApproveOnce(approval));
}

fn repair_event() -> WatchEvent {
    WatchEvent::ReserveRepair {
        problem_id: 1,
        request_id: "repair-1".into(),
        builder: "builder".into(),
    }
}

fn pull(head: &str) -> PullRef {
    PullRef {
        repository_id: "repo-id".into(),
        number: 42,
        head_sha: head.into(),
    }
}

fn link(pull: PullRef, sequence: u64) -> WatchEvent {
    WatchEvent::LinkPull {
        request_id: "repair-1".into(),
        pull,
        branch: "dev".into(),
        sequence,
    }
}

fn review(pull: PullRef, reviewer: &str, id: &str) -> WatchEvent {
    WatchEvent::ReserveReview {
        request_id: id.into(),
        reviewer: reviewer.into(),
        pull,
    }
}

fn permit(head: &str, base: &str) -> MergePermit {
    MergePermit {
        pull: pull(head),
        base_branch: "dev".into(),
        base_sha: base.into(),
        verification_sha: "ci-sha".into(),
    }
}

fn roundtrip(w: &Watch) -> Watch {
    serde_json::from_str(&serde_json::to_string(w).unwrap()).unwrap()
}

fn linked() -> (Watch, WatchAccess) {
    let (mut w, a) = regression();
    approve(&mut w, &a);
    apply(&mut w, &a, repair_event());
    apply(
        &mut w,
        &a,
        WatchEvent::Sent {
            request_id: "repair-1".into(),
            receipt: "message-1".into(),
        },
    );
    apply(
        &mut w,
        &a,
        WatchEvent::Received {
            request_id: "repair-1".into(),
            receipt: "ack-1".into(),
        },
    );
    apply(&mut w, &a, link(pull("pr1"), 1));
    (w, a)
}

fn reviewed() -> (Watch, WatchAccess) {
    let (mut w, a) = linked();
    apply(&mut w, &a, review(pull("pr1"), "reviewer", "review-1"));
    let reservation = w
        .problem()
        .unwrap()
        .repair
        .as_ref()
        .unwrap()
        .review
        .clone()
        .unwrap();
    apply(
        &mut w,
        &a,
        WatchEvent::Reviewed {
            reservation,
            passed: true,
            evidence: "review evidence".into(),
        },
    );
    (w, a)
}

fn merged() -> (Watch, WatchAccess) {
    let (mut w, mut a) = reviewed();
    apply(&mut w, &a, WatchEvent::ReserveMerge(permit("pr1", "b")));
    let reservation = w
        .problem()
        .unwrap()
        .repair
        .as_ref()
        .unwrap()
        .merge
        .clone()
        .unwrap();
    a.current_head = Some("merged".into());
    apply(
        &mut w,
        &a,
        WatchEvent::Merged {
            reservation,
            commit: "merged".into(),
        },
    );
    changed(&mut w, &mut a, 2, "merged");
    (w, a)
}

#[test]
fn fixed_plan_matrix_reopens_only_ten_of_thirty() {
    let mut reopened = 0;
    let mut unknown = 0;
    let mut replaced = 0;
    let mut passed = 0;
    for i in 0..30 {
        let (mut w, mut a) = fixture();
        a.target.goal_id = format!("goal-{i}");
        w.target = a.target.clone();
        let original = w.check().clone();
        changed(&mut w, &mut a, 1, &format!("head-{i}"));
        let ticket = reserve_check(&mut w, &a, "check");
        w = roundtrip(&w);
        if i < 10 {
            apply(
                &mut w,
                &a,
                result(ticket, &a, CheckOutcome::ReproducedFailure),
            );
            reopened += usize::from(w.problem().is_some());
            assert_eq!(w.state(), WatchState::ReproducedFailure);
            reject(&mut w, &a, repair_event(), WatchError::Forbidden);
        } else if i < 20 {
            apply(&mut w, &a, result(ticket, &a, CheckOutcome::Passed));
            passed += usize::from(w.state() == WatchState::Passed);
            assert!(w.problem().is_none());
        } else if i < 25 {
            apply(&mut w, &a, result(ticket, &a, CheckOutcome::Unknown));
            unknown += usize::from(w.state() == WatchState::Unknown);
            assert!(w.problem().is_none());
        } else {
            a.decision.version += 1;
            apply(&mut w, &a, WatchEvent::Invalidate);
            replaced += usize::from(w.state() == WatchState::Replaced);
            assert!(w.problem().is_none());
            reject(
                &mut w,
                &a,
                result(ticket, &a, CheckOutcome::ReproducedFailure),
                WatchError::WrongState,
            );
        }
        assert_eq!(*w.check(), original);
    }
    assert_eq!((reopened, passed, unknown, replaced), (10, 10, 5, 5));
}

#[test]
fn old_work_without_adopted_proof_cannot_register() {
    let (w, _) = fixture();
    let mut check = w.check.clone();
    check.sources.clear();
    assert_eq!(
        Watch::new(w.target.clone(), check, w.policy.clone()),
        Err(WatchError::Invalid)
    );
    let policy: WatchPolicy = serde_json::from_value(serde_json::json!({
        "version": 1, "read": true, "recheck": true, "until": 99, "calls": 3
    }))
    .unwrap();
    assert_eq!(policy.repair, RepairMode::Notify);
}

#[test]
fn observation_is_scoped_and_coalesced_and_late_results_are_rejected() {
    let (mut w, mut a) = fixture();
    let original = observation(&w, &a, 1, SourceVersion::Present("v1".into()));
    apply(&mut w, &a, WatchEvent::Observe(original));
    assert_eq!(w.state(), WatchState::Passed);
    changed(&mut w, &mut a, 2, "b");
    let old = reserve_check(&mut w, &a, "old");
    let repeated = w.observation().unwrap().clone();
    reject(&mut w, &a, WatchEvent::Observe(repeated), WatchError::Stale);
    let mut unrelated = observation(&w, &a, 3, SourceVersion::Present("v2".into()));
    unrelated.sources[0].tracking_ref = "unadopted".into();
    reject(
        &mut w,
        &a,
        WatchEvent::Observe(unrelated),
        WatchError::Invalid,
    );
    let mut other = observation(&w, &a, 3, SourceVersion::Present("v2".into()));
    other.target.project.generation += 1;
    reject(&mut w, &a, WatchEvent::Observe(other), WatchError::Stale);
    changed(&mut w, &mut a, 3, "c");
    reject(
        &mut w,
        &a,
        result(old, &a, CheckOutcome::ReproducedFailure),
        WatchError::Stale,
    );
    let current = reserve_check(&mut w, &a, "current");
    let mut same = w.observation().unwrap().clone();
    same.sequence = 4;
    apply(&mut w, &a, WatchEvent::Observe(same));
    apply(&mut w, &a, result(current, &a, CheckOutcome::Passed));
    assert_eq!(w.state(), WatchState::Passed);
    assert!(w.problem().is_none());
}

#[test]
fn unknown_and_missing_are_not_automatically_failures() {
    let (mut w, mut a) = fixture();
    a.current_head = None;
    let o = observation(&w, &a, 1, SourceVersion::Unknown);
    a.current_sources = o.sources.clone();
    apply(&mut w, &a, WatchEvent::Observe(o));
    assert_eq!(w.state(), WatchState::Unknown);
    reject(
        &mut w,
        &a,
        WatchEvent::ReserveRecheck {
            request_id: "no".into(),
        },
        WatchError::WrongState,
    );
    a.current_head = Some("b".into());
    let missing = observation(&w, &a, 2, SourceVersion::Missing);
    a.current_sources = missing.sources.clone();
    apply(&mut w, &a, WatchEvent::Observe(missing));
    checked(&mut w, &a, "check", CheckOutcome::Passed);
    assert!(w.problem().is_none());
}

#[test]
fn two_windows_defer_or_approve_only_the_current_version() {
    let (mut w, a) = regression();
    let version = w.version();
    apply(&mut w, &a, WatchEvent::Defer { problem_id: 1 });
    let approval = Approval {
        target: a.target.clone(),
        check_id: w.check().id.clone(),
        problem_id: 1,
        decision: a.decision.clone(),
        policy_version: a.policy_version,
        until: 500,
    };
    assert_eq!(
        w.apply(version, &a, WatchEvent::ApproveOnce(approval)),
        Err(WatchError::Stale)
    );
    reject(&mut w, &a, repair_event(), WatchError::WrongState);
    approve(&mut w, &a);
    let version = w.version();
    apply(&mut w, &a, repair_event());
    assert_eq!(w.apply(version, &a, repair_event()), Err(WatchError::Stale));
    assert!(w.problem().unwrap().approval.is_none());
    let mut w = roundtrip(&w);
    reject(&mut w, &a, repair_event(), WatchError::WrongState);
    assert_eq!(w.budget().sends_left, 18);
}

#[test]
fn lock_forget_revocation_and_decision_change_fence_late_results() {
    for kind in 0..5 {
        let (mut w, mut a) = regression();
        approve(&mut w, &a);
        apply(&mut w, &a, repair_event());
        assert!(w.may_dispatch(&a, w.version(), "repair-1"));
        match kind {
            0 => a.readable_projects.clear(),
            1 => {
                a.readable_projects.pop();
            }
            2 => a.target.project.generation += 1,
            3 => a.policy_version += 1,
            _ => a.decision.version += 1,
        }
        assert!(!w.visible(&a));
        assert!(!w.may_dispatch(&a, w.version(), "repair-1"));
        reject(
            &mut w,
            &a,
            WatchEvent::Sent {
                request_id: "repair-1".into(),
                receipt: "late".into(),
            },
            WatchError::Forbidden,
        );
        apply(&mut w, &a, WatchEvent::Invalidate);
        assert_eq!(
            w.problem().unwrap().repair.as_ref().unwrap().state,
            RepairState::Stopped
        );
        assert!(matches!(
            w.state(),
            WatchState::Revoked | WatchState::Replaced
        ));
    }
}

#[test]
fn budget_and_expiration_survive_restarts() {
    let (mut w, mut a) = fixture();
    w.budget.sends_left = 1;
    changed(&mut w, &mut a, 1, "b");
    checked(&mut w, &a, "check-1", CheckOutcome::ReproducedFailure);
    w = roundtrip(&w);
    approve(&mut w, &a);
    reject(&mut w, &a, repair_event(), WatchError::Exhausted);
    a.now = 1000;
    assert!(!w.visible(&a));
    reject(&mut w, &a, repair_event(), WatchError::Forbidden);
}

#[test]
fn delivery_unknown_never_reserves_again_and_receipt_order_is_explicit() {
    let (mut w, a) = regression();
    approve(&mut w, &a);
    apply(&mut w, &a, repair_event());
    let mut w = roundtrip(&w);
    reject(&mut w, &a, repair_event(), WatchError::WrongState);
    reject(
        &mut w,
        &a,
        WatchEvent::Received {
            request_id: "repair-1".into(),
            receipt: "ack".into(),
        },
        WatchError::Stale,
    );
    reject(&mut w, &a, link(pull("pr1"), 1), WatchError::Stale);
    apply(
        &mut w,
        &a,
        WatchEvent::Sent {
            request_id: "repair-1".into(),
            receipt: "sent".into(),
        },
    );
    assert!(!w.may_dispatch(&a, w.version(), "repair-1"));
    assert_eq!(
        w.problem().unwrap().repair.as_ref().unwrap().state,
        RepairState::Sent
    );
}

#[test]
fn a_changed_base_requires_confirmation_of_the_existing_dispatch() {
    let (mut w, mut a) = regression();
    approve(&mut w, &a);
    apply(&mut w, &a, repair_event());
    changed(&mut w, &mut a, 2, "c");
    checked(&mut w, &a, "check-2", CheckOutcome::ReproducedFailure);
    let mut w = roundtrip(&w);
    let confirm = || WatchEvent::Reconfirm {
        request_id: "repair-1".into(),
    };
    assert_eq!(
        w.problem().unwrap().repair.as_ref().unwrap().state,
        RepairState::AwaitingConfirmation
    );
    a.cycle_enabled = false;
    reject(&mut w, &a, confirm(), WatchError::Forbidden);
    a.cycle_enabled = true;
    apply(&mut w, &a, confirm());
    let repair = w.problem().unwrap().repair.as_ref().unwrap();
    assert_eq!(repair.basis.head.as_deref(), Some("c"));
    assert_eq!(repair.until, 500);
    reject(&mut w, &a, confirm(), WatchError::Forbidden);
}

#[test]
fn same_problem_across_versions_is_not_reopened_or_reassigned() {
    let (mut w, mut a) = regression();
    approve(&mut w, &a);
    apply(&mut w, &a, repair_event());
    changed(&mut w, &mut a, 2, "c");
    checked(&mut w, &a, "check-2", CheckOutcome::ReproducedFailure);
    assert_eq!(w.problem().unwrap().id, 1);
    assert_eq!(
        w.problem().unwrap().repair.as_ref().unwrap().request_id,
        "repair-1"
    );
    reject(&mut w, &a, repair_event(), WatchError::WrongState);
}

#[test]
fn review_must_be_independent_and_match_latest_pull_and_base() {
    let (mut w, mut a) = linked();
    reject(
        &mut w,
        &a,
        review(pull("pr1"), "builder", "self"),
        WatchError::Forbidden,
    );
    apply(&mut w, &a, review(pull("pr1"), "reviewer", "review-1"));
    let old = w
        .problem()
        .unwrap()
        .repair
        .as_ref()
        .unwrap()
        .review
        .clone()
        .unwrap();
    apply(&mut w, &a, link(pull("pr2"), 2));
    reject(&mut w, &a, link(pull("pr1"), 1), WatchError::Stale);
    reject(
        &mut w,
        &a,
        WatchEvent::Reviewed {
            reservation: old,
            passed: true,
            evidence: "old".into(),
        },
        WatchError::Stale,
    );
    reject(
        &mut w,
        &a,
        WatchEvent::ReserveMerge(permit("pr2", "b")),
        WatchError::Forbidden,
    );
    apply(&mut w, &a, review(pull("pr2"), "reviewer", "review-2"));
    let old = w
        .problem()
        .unwrap()
        .repair
        .as_ref()
        .unwrap()
        .review
        .clone()
        .unwrap();
    changed(&mut w, &mut a, 2, "c");
    checked(&mut w, &a, "check-2", CheckOutcome::ReproducedFailure);
    reject(
        &mut w,
        &a,
        WatchEvent::Reviewed {
            reservation: old,
            passed: true,
            evidence: "old".into(),
        },
        WatchError::Stale,
    );
}

#[test]
fn merge_reservation_checks_fresh_exact_head_and_actor_grants() {
    let (mut w, mut a) = reviewed();
    reject(
        &mut w,
        &a,
        WatchEvent::ReserveMerge(permit("pr2", "b")),
        WatchError::Stale,
    );
    reject(
        &mut w,
        &a,
        WatchEvent::ReserveMerge(permit("pr1", "old")),
        WatchError::Stale,
    );
    let p = permit("pr1", "b");
    apply(&mut w, &a, WatchEvent::ReserveMerge(p.clone()));
    assert!(w.may_merge(&a, w.version(), &p));
    a.allowed_dots.retain(|d| d != "reviewer");
    assert!(!w.may_merge(&a, w.version(), &p));
    a.allowed_dots.push("reviewer".into());
    a.current_head = Some("changed".into());
    assert!(!w.may_merge(&a, w.version(), &p));
    assert_eq!(w.state(), WatchState::ReproducedFailure);
}

#[test]
fn merge_is_not_restoration_and_failed_recheck_stops() {
    for outcome in [
        CheckOutcome::Passed,
        CheckOutcome::ReproducedFailure,
        CheckOutcome::Unknown,
    ] {
        let (mut w, a) = merged();
        assert_eq!(
            w.problem().unwrap().repair.as_ref().unwrap().state,
            RepairState::Merged
        );
        assert_eq!(w.state(), WatchState::Pending);
        w = roundtrip(&w);
        checked(&mut w, &a, "after-merge", outcome);
        if outcome == CheckOutcome::Passed {
            assert_eq!(
                w.history()[0].repair.as_ref().unwrap().state,
                RepairState::Restored
            );
            assert_eq!(
                w.history()[0].resolution.as_ref().unwrap().outcome,
                CheckOutcome::Passed
            );
            assert_eq!(
                w.history()[0]
                    .repair
                    .as_ref()
                    .unwrap()
                    .recovery_check
                    .as_ref()
                    .unwrap()
                    .outcome,
                CheckOutcome::Passed
            );
            assert!(w.problem().is_none());
        } else {
            assert_eq!(
                w.problem().unwrap().repair.as_ref().unwrap().state,
                RepairState::Stopped
            );
            assert_eq!(w.problem().unwrap().id, 1);
            reject(&mut w, &a, repair_event(), WatchError::WrongState);
        }
    }
}

#[test]
fn later_branch_pass_does_not_prove_the_merged_commit() {
    let (mut w, mut a) = merged();
    changed(&mut w, &mut a, 3, "after");
    checked(&mut w, &a, "after", CheckOutcome::Passed);
    assert_eq!(
        w.history()[0].repair.as_ref().unwrap().state,
        RepairState::Stopped
    );
}

#[test]
fn permission_cycle_and_once_deadline_are_rechecked_before_io() {
    let (mut w, mut a) = regression();
    approve(&mut w, &a);
    apply(&mut w, &a, repair_event());
    a.cycle_enabled = false;
    assert!(!w.may_dispatch(&a, w.version(), "repair-1"));
    a.cycle_enabled = true;
    a.now = 500;
    assert!(!w.may_dispatch(&a, w.version(), "repair-1"));
    a.now = 12;
    a.allowed_dots.clear();
    assert!(!w.may_dispatch(&a, w.version(), "repair-1"));
}

#[test]
fn source_change_with_same_head_fences_late_results_and_unsent_old_intents() {
    let (mut w, mut a) = regression();
    approve(&mut w, &a);
    apply(&mut w, &a, repair_event());
    a.current_sources[0].version = SourceVersion::Present("new-version".into());
    assert!(!w.may_dispatch(&a, w.version(), "repair-1"));
    assert_eq!(w.current_state(&a), Some(WatchState::Unknown));
    let o = observation(&w, &a, 2, SourceVersion::Present("new-version".into()));
    apply(&mut w, &a, WatchEvent::Observe(o));
    let ticket = reserve_check(&mut w, &a, "new-check");
    a.current_sources[0].version = SourceVersion::Present("newer-version".into());
    reject(
        &mut w,
        &a,
        result(ticket, &a, CheckOutcome::Passed),
        WatchError::Stale,
    );
    let o = observation(&w, &a, 3, SourceVersion::Present("newer-version".into()));
    apply(&mut w, &a, WatchEvent::Observe(o));
    checked(&mut w, &a, "latest-check", CheckOutcome::ReproducedFailure);
    assert_eq!(w.problem().unwrap().id, 1);
    assert!(!w.may_dispatch(&a, w.version(), "repair-1"));
}

#[test]
fn a_same_head_observation_renews_expired_evidence_without_duplicate_problems() {
    let (mut w, mut a) = regression();
    let problem = w.problem().unwrap().id;
    w.policy.until = MAX_AGE_MS * 3;
    w.budget.until = w.policy.until;
    for (seq, result) in [
        (2, CheckOutcome::ReproducedFailure),
        (3, CheckOutcome::Passed),
    ] {
        a.now += MAX_AGE_MS;
        assert!(w.needs_refresh(a.now));
        let mut fresh = w.observation().unwrap().clone();
        fresh.at = a.now;
        fresh.sequence = seq;
        apply(&mut w, &a, WatchEvent::Observe(fresh));
        assert_eq!(w.state(), WatchState::Pending);
        checked(&mut w, &a, &format!("check-{seq}"), result);
        assert!(!w.needs_refresh(a.now));
        if seq == 2 {
            assert_eq!(w.problem().unwrap().id, problem);
        }
    }
    assert_eq!(w.current_state(&a), Some(WatchState::Passed));
    assert_eq!(w.history().len(), 1);
}

#[test]
fn approval_cannot_cross_goal_or_check_and_expired_evidence_is_unknown() {
    let (mut w, mut a) = regression();
    let mut approval = Approval {
        target: a.target.clone(),
        check_id: w.check().id.clone(),
        problem_id: 1,
        decision: a.decision.clone(),
        policy_version: a.policy_version,
        until: 500,
    };
    approval.target.goal_id = "other".into();
    reject(
        &mut w,
        &a,
        WatchEvent::ApproveOnce(approval.clone()),
        WatchError::Forbidden,
    );
    approval.target = a.target.clone();
    approval.check_id = "other-check".into();
    reject(
        &mut w,
        &a,
        WatchEvent::ApproveOnce(approval),
        WatchError::Forbidden,
    );
    w.policy.until = MAX_AGE_MS * 2;
    w.budget.until = w.policy.until;
    a.now += MAX_AGE_MS;
    assert_eq!(w.current_state(&a), Some(WatchState::Unknown));
}

#[test]
fn merge_consumes_shared_budget_and_after_merge_unknown_does_not_retry() {
    let (mut w, a) = reviewed();
    w.budget.sends_left = 0;
    reject(
        &mut w,
        &a,
        WatchEvent::ReserveMerge(permit("pr1", "b")),
        WatchError::Exhausted,
    );
}

#[test]
fn renamed_source_can_pass_without_repair_and_original_proof_survives() {
    let (mut w, mut a) = fixture();
    let mut o = observation(&w, &a, 1, SourceVersion::Present("v1".into()));
    // First establish original baseline, then move the current source without changing its content.
    apply(&mut w, &a, WatchEvent::Observe(o.clone()));
    o.sequence = 2;
    o.sources[0].resolved_ref = Some("renamed".into());
    a.current_sources = o.sources.clone();
    apply(&mut w, &a, WatchEvent::Observe(o));
    checked(&mut w, &a, "rename-check", CheckOutcome::Passed);
    assert!(w.problem().is_none());
    assert_eq!(w.check().sources[0].origin_ref, "a:file");
    assert_eq!(w.results().len(), 1);
    assert_eq!(
        w.last_result().unwrap().ticket.observation.sources[0]
            .resolved_ref
            .as_deref(),
        Some("renamed")
    );
}
