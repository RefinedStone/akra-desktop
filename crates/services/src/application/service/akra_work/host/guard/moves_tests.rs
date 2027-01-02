use super::test_fixture::{NOW, completed_work};
use super::*;
use crate::application::port::outbound::akra_work_code_port::{CodeFile, LocatedFile, PinnedFile};
use crate::domain::akra_work::WorkRepository;

fn work() -> Work {
    completed_work("work")
}

struct Code {
    from: String,
    previous_path: String,
    located: Option<(String, String, bool)>,
}
impl AkraWorkCodePort for Code {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        unreachable!()
    }
    fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
        unreachable!()
    }
    fn read_at(&self, _: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        assert_eq!(path, "prefs.json");
        Ok(Some(PinnedFile {
            commit: revision.into(),
            text: "{\"flag\":true}".into(),
        }))
    }
    fn watch_file(&self, _: &str, previous: &str, path: &str) -> Result<Option<LocatedFile>> {
        assert_eq!(previous, self.from);
        assert_eq!(path, self.previous_path);
        Ok(self.located.as_ref().map(|(sha, path, value)| LocatedFile {
            path: path.clone(),
            file: PinnedFile {
                commit: sha.clone(),
                text: format!("{{\"flag\":{value}}}"),
            },
        }))
    }
}
fn code(from: char, previous_path: &str, next: Option<(char, &str, bool)>) -> Code {
    Code {
        from: from.to_string().repeat(40),
        previous_path: previous_path.into(),
        located: next.map(|(sha, path, value)| (sha.to_string().repeat(40), path.into(), value)),
    }
}
fn row(w: &Work) -> Row {
    track(
        w,
        "prefs.json".into(),
        "/flag".into(),
        &"a".repeat(40),
        "proof",
        NOW,
        &code('a', "prefs.json", None),
    )
    .unwrap()
}
#[test]
fn exact_move_is_healthy_and_stays_notification_only_after_restart() {
    let mut w = work();
    let mut r = row(&w);
    r.repairs_left = 2;
    r.deadline = NOW + WEEK;
    r.dot = Some("authorized".into());
    let access = observe(
        &w,
        &mut r,
        &code('a', "prefs.json", Some(('b', "new.json", true))),
        NOW + 1,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.current_state(&access), Some(WatchState::Passed));
    assert!(r.watch.problem().is_none());
    assert_eq!(r.path, "prefs.json");
    assert_eq!(resolved_path(&r), Some("new.json"));
    assert_eq!(r.repairs_left, 0);
    assert!(r.dot.is_none());
    assert!(access.allowed_dots.is_empty());
    let mut r: Row = serde_json::from_value(serde_json::to_value(r).unwrap()).unwrap();
    let access = observe(
        &w,
        &mut r,
        &code('b', "new.json", Some(('c', "new.json", false))),
        NOW + 2,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(
        r.watch.current_state(&access),
        Some(WatchState::ReproducedFailure)
    );
    assert!(has_relocated(&r));
    assert!(reserve(&mut w, &mut r, &access, true).is_err());
    assert!(reserve(&mut w, &mut r, &access, false).is_err());
    assert!(w.chunks.is_empty());
    assert_eq!(w.budget.sends_left, 9);
}

#[test]
fn unproven_move_is_unknown_and_move_back_never_restores_grant() {
    let w = work();
    let mut r = row(&w);
    let ambiguous = observe(
        &w,
        &mut r,
        &code('a', "prefs.json", None),
        NOW + 1,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.state(), WatchState::Unknown);
    assert!(ambiguous.current_head.is_none());
    assert_eq!(r.last_commit, "a".repeat(40));
    assert_eq!(resolved_path(&r), None);
    let moved = observe(
        &w,
        &mut r,
        &code('a', "prefs.json", Some(('b', "new.json", true))),
        NOW + 2,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.current_state(&moved), Some(WatchState::Passed));
    let lost = observe(
        &w,
        &mut r,
        &code('b', "new.json", None),
        NOW + 3,
        Some("authorized".into()),
    )
    .unwrap();
    assert!(lost.current_head.is_none());
    assert_eq!(resolved_path(&r), Some("new.json"));
    let returned = observe(
        &w,
        &mut r,
        &code('b', "new.json", Some(('c', "prefs.json", true))),
        NOW + 4,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.current_state(&returned), Some(WatchState::Passed));
    assert_eq!(resolved_path(&r), Some("prefs.json"));
    assert!(has_relocated(&r));
    assert!(returned.allowed_dots.is_empty());
    assert!(r.dot.is_none());
}

#[test]
fn superseded_decision_invalidates_before_any_source_lookup() {
    let mut w = work();
    let mut r = row(&w);
    r.repairs_left = 2;
    r.dot = Some("authorized".into());
    r.deadline = NOW + WEEK;
    w.revision += 1;
    // The fake rejects any lookup with this impossible prior revision and path.
    let never_read = code('f', "not-the-adopted-path.json", None);
    let access = observe(&w, &mut r, &never_read, NOW + 1, Some("authorized".into())).unwrap();
    assert_eq!(r.watch.state(), WatchState::Replaced);
    assert!(access.current_head.is_none());
    assert!(r.dot.is_none());
    assert_eq!(r.repairs_left, 0);
    let access = observe(&w, &mut r, &never_read, NOW + 2, Some("authorized".into())).unwrap();
    assert!(access.current_head.is_none());
}

#[test]
fn restoration_cancelled_or_unrelated_pass_does_not_claim_repair() {
    let mut w = work();
    let mut r = row(&w);
    let failed = observe(
        &w,
        &mut r,
        &code('a', "prefs.json", Some(('b', "prefs.json", false))),
        NOW + 1,
        Some("authorized".into()),
    )
    .unwrap();
    reserve(&mut w, &mut r, &failed, true).unwrap();
    let request_id = r.follow_up.clone().unwrap();
    apply(
        &mut r,
        &failed,
        WatchEvent::Stop {
            request_id,
            reason: "cancelled".into(),
        },
    )
    .unwrap();
    let passed = observe(
        &w,
        &mut r,
        &code('b', "prefs.json", Some(('c', "prefs.json", true))),
        NOW + 2,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(r.watch.current_state(&passed), Some(WatchState::Passed));
    assert!(!restoration::verified(&w, &r, &passed, &[], &[]));
}
struct RecoveryEvidence {
    work: Work,
    row: Row,
    access: WatchAccess,
    attempts: Vec<crate::domain::akra_work::attempt::Attempt>,
    receipts: Vec<crate::domain::akra_work::attempt::Receipt>,
}

impl RecoveryEvidence {
    fn fixture(explicit_stop: bool) -> Self {
        Self::fixture_at(explicit_stop, false, NOW + 5)
    }

    fn fixture_at(explicit_stop: bool, moving: bool, checked_at: i64) -> Self {
        use crate::domain::akra_work::attempt::*;
        let mut work = work();
        let mut row = row(&work);
        let failed = observe(
            &work,
            &mut row,
            &code('a', "prefs.json", Some(('b', "prefs.json", false))),
            NOW + 1,
            Some("authorized".into()),
        )
        .unwrap();
        reserve(&mut work, &mut row, &failed, true).unwrap();
        let chunk = row.follow_up.clone().unwrap();
        if explicit_stop {
            apply(
                &mut row,
                &failed,
                WatchEvent::Stop {
                    request_id: chunk.clone(),
                    reason: "cancelled".into(),
                },
            )
            .unwrap();
        }
        if moving {
            let changed = observe(
                &work,
                &mut row,
                &code('b', "prefs.json", Some(('f', "prefs.json", false))),
                NOW + 3,
                Some("authorized".into()),
            )
            .unwrap();
            assert_eq!(
                row.watch.problem().unwrap().repair.as_ref().unwrap().state,
                RepairState::AwaitingConfirmation
            );
            apply(
                &mut row,
                &changed,
                WatchEvent::Reconfirm {
                    request_id: chunk.clone(),
                },
            )
            .unwrap();
        }
        let pull = PullRef {
            repository_id: "R_1".into(),
            number: 9,
            head_sha: "d".repeat(40),
        };
        let sha = "c".repeat(40);
        let build = Attempt {
            id: format!("{chunk}/build/1"),
            work_id: work.id.clone(),
            chunk_id: Some(chunk.clone()),
            role: Role::Build,
            engine: Engine::Dot,
            model: None,
            revision: work.revision,
            started_at: NOW + 2,
            state: AttemptState::Passed,
            throw: Some(Throw {
                dot_id: "authorized".into(),
                room_id: "fixture-room".into(),
                account: "fixture-account".into(),
                messages: vec![ThrowMessage {
                    request_id: "first".into(),
                    kind: MessageKind::First,
                    text: "fixture".into(),
                    sent: Some(SentMessage {
                        message_id: "message".into(),
                        at: NOW + 2,
                        service_time: true,
                    }),
                    not_sent: false,
                }],
            }),
            candidates: vec![],
            linked: Some(LinkedPull {
                pull: pull.clone(),
                linked_by: LinkedBy::Reply,
            }),
            findings: vec![],
            observation: None,
            granted_projects: None,
        };
        let review = Attempt {
            id: format!("{}/review/exact-input", build.id),
            role: Role::Review,
            engine: Engine::Codex,
            started_at: NOW + if moving { 4 } else { 3 },
            throw: None,
            linked: None,
            ..build.clone()
        };
        let integrated = Attempt {
            id: format!("{}/whole/{}/{sha}", work.id, work.revision),
            role: Role::Review,
            engine: Engine::Codex,
            started_at: NOW + 6,
            chunk_id: None,
            ..review.clone()
        };
        // Actual ledger order: linked PR approval, recorded integration, final
        // independent whole-work pass. The original watch may be rechecked
        // immediately after integration, before the whole-work reviewer runs.
        let receipt = |a: &Attempt, result, target, touches| Receipt {
            attempt_id: a.id.clone(),
            result,
            line: "fixture evidence".into(),
            refs: vec![],
            touches,
            target: Some(target),
            revision: work.revision,
        };
        let receipts = vec![
            receipt(
                &review,
                ReceiptResult::Pass,
                ReceiptTarget::Pull { pull: pull.clone() },
                vec![chunk.clone()],
            ),
            receipt(
                &build,
                ReceiptResult::Done,
                ReceiptTarget::Integrated {
                    sha: sha.clone(),
                    repair_proof: Some(RepairIntegrationProof {
                        atomic_base: true,
                        pull: pull.clone(),
                        base_sha: if moving { "f" } else { "b" }.repeat(40),
                        review_attempt_id: review.id.clone(),
                        confirmed_at: NOW + if moving { 4 } else { 3 },
                    }),
                },
                vec![chunk.clone()],
            ),
            receipt(
                &integrated,
                ReceiptResult::Pass,
                ReceiptTarget::Integrated {
                    sha,
                    repair_proof: None,
                },
                vec![],
            ),
        ];
        work.chunks[0].state = ChunkState::Merged;
        work.chunks[0].attempt_id = Some(build.id.clone());
        work.chunks[0].pull = Some(pull);
        work.stage = WorkStage::Done;
        let access = observe(
            &work,
            &mut row,
            &code(
                if moving { 'f' } else { 'b' },
                "prefs.json",
                Some(('c', "prefs.json", true)),
            ),
            checked_at,
            (checked_at < NOW + DAY).then(|| "authorized".into()),
        )
        .unwrap();
        Self {
            work,
            row,
            access,
            attempts: vec![build, review, integrated],
            receipts,
        }
    }

    fn verified(&self) -> bool {
        restoration::verified(
            &self.work,
            &self.row,
            &self.access,
            &self.attempts,
            &self.receipts,
        )
    }
}

#[test]
fn restoration_requires_exact_current_repair_and_independent_passes() {
    let mut evidence = RecoveryEvidence::fixture(false);
    assert!(evidence.verified());
    // A cleared follow-up and restored ledger after restart still point to
    // the same latest actual repair. No new reservation or work is produced.
    evidence.row.follow_up = None;
    evidence.row = serde_json::from_value(serde_json::to_value(&evidence.row).unwrap()).unwrap();
    assert!(evidence.verified());
    assert_eq!(evidence.work.chunks.len(), 1);

    let mut cancelled = RecoveryEvidence::fixture(true);
    assert!(!cancelled.verified());
    cancelled.row.failed = true;
    assert!(!cancelled.verified());

    let mut failed = RecoveryEvidence::fixture(false);
    failed.row.failed = true;
    assert!(!failed.verified());

    let mut unrelated = RecoveryEvidence::fixture(false);
    unrelated.receipts.clear();
    assert!(!unrelated.verified());
}

#[test]
fn restoration_refuses_stale_receipts_changed_head_and_ambiguous_identity() {
    use crate::domain::akra_work::attempt::{AttemptState, ReceiptTarget};
    let mut wrong_pull = RecoveryEvidence::fixture(false);
    let Some(ReceiptTarget::Pull { pull }) = &mut wrong_pull.receipts[0].target else {
        panic!()
    };
    pull.head_sha = "e".repeat(40);
    assert!(!wrong_pull.verified());

    let mut stale = RecoveryEvidence::fixture(false);
    stale.receipts[2].target = Some(ReceiptTarget::Integrated {
        sha: "e".repeat(40),
        repair_proof: None,
    });
    assert!(!stale.verified());

    let mut wrong_order = RecoveryEvidence::fixture(false);
    wrong_order.receipts.swap(0, 1);
    assert!(!wrong_order.verified());

    let mut failed_review = RecoveryEvidence::fixture(false);
    failed_review.attempts[1].state = AttemptState::Failed;
    assert!(!failed_review.verified());

    let mut superseded = RecoveryEvidence::fixture(false);
    let mut later_receipt = superseded.receipts[2].clone();
    later_receipt.result = ReceiptResult::Failed;
    superseded.receipts.push(later_receipt);
    assert!(!superseded.verified());

    let mut wrong_builder = RecoveryEvidence::fixture(false);
    wrong_builder.attempts[0].throw.as_mut().unwrap().dot_id = "other-dot".into();
    assert!(!wrong_builder.verified());

    let mut newer = RecoveryEvidence::fixture(false);
    newer.access = observe(
        &newer.work,
        &mut newer.row,
        &code('c', "prefs.json", Some(('e', "prefs.json", true))),
        NOW + 7,
        Some("authorized".into()),
    )
    .unwrap();
    assert_eq!(
        newer.row.watch.current_state(&newer.access),
        Some(WatchState::Passed)
    );
    assert!(!newer.verified());

    let mut duplicate = RecoveryEvidence::fixture(false);
    duplicate.work.chunks.push(duplicate.work.chunks[0].clone());
    assert!(!duplicate.verified());
    duplicate.work.chunks.pop();
    duplicate.attempts.push(duplicate.attempts[0].clone());
    assert!(!duplicate.verified());

    let mut mismatched_request = RecoveryEvidence::fixture(false);
    mismatched_request.row.follow_up = Some("other/watch/1".into());
    assert!(!mismatched_request.verified());
}

#[test]
fn restoration_accepts_the_same_request_after_reconfirmation() {
    let evidence = RecoveryEvidence::fixture_at(false, true, NOW + 5);
    assert!(evidence.verified());
}

#[test]
fn restoration_accepts_a_late_read_only_recheck_after_timely_execution() {
    let evidence = RecoveryEvidence::fixture_at(false, false, NOW + DAY + 10);
    assert!(evidence.verified());
}

#[test]
fn restoration_refuses_unattested_externally_merged_source() {
    use crate::domain::akra_work::attempt::ReceiptTarget;
    let mut evidence = RecoveryEvidence::fixture(false);
    // External/lost acknowledgement integration contains the correct SHA
    // but no proof of which PR head was actually integrated.
    let Some(ReceiptTarget::Integrated { repair_proof, .. }) = &mut evidence.receipts[1].target
    else {
        panic!()
    };
    *repair_proof = None;
    assert!(!evidence.verified());
    let mut changed_head = RecoveryEvidence::fixture(false);
    let Some(ReceiptTarget::Integrated {
        repair_proof: Some(proof),
        ..
    }) = &mut changed_head.receipts[1].target
    else {
        panic!()
    };
    proof.pull.head_sha = "e".repeat(40);
    assert!(!changed_head.verified());
}

#[test]
fn restoration_requires_timely_merge_proof_and_preserves_old_rows() {
    use crate::domain::akra_work::attempt::ReceiptTarget;
    let mut late = RecoveryEvidence::fixture(false);
    let Some(ReceiptTarget::Integrated {
        repair_proof: Some(proof),
        ..
    }) = &mut late.receipts[1].target
    else {
        panic!()
    };
    proof.confirmed_at = NOW + DAY + 1;
    assert!(!late.verified());

    let mut legacy = RecoveryEvidence::fixture(false);
    let mut old = serde_json::to_value(&legacy.row).unwrap();
    old["watch"]["history"][0]["repair"]
        .as_object_mut()
        .unwrap()
        .remove("reservedAt");
    legacy.row = serde_json::from_value(old).unwrap();
    assert!(
        !legacy.verified(),
        "a legacy repair has no immutable reservation time"
    );
    let old_target: ReceiptTarget =
        serde_json::from_value(json!({"kind":"integrated","sha":"legacy"})).unwrap();
    assert_eq!(
        serde_json::to_value(old_target).unwrap(),
        json!({"kind":"integrated","sha":"legacy"})
    );
}

#[test]
fn legacy_direct_merge_receipt_is_readable_but_not_atomic_recovery_evidence() {
    use crate::domain::akra_work::attempt::{Receipt, ReceiptTarget};
    let mut evidence = RecoveryEvidence::fixture(false);
    assert!(evidence.verified());
    let mut old = serde_json::to_value(&evidence.receipts[1]).unwrap();
    old["target"]["repairProof"]
        .as_object_mut()
        .unwrap()
        .remove("atomicBase");
    let decoded: Receipt = serde_json::from_value(old.clone()).unwrap();
    let Some(ReceiptTarget::Integrated {
        repair_proof: Some(proof),
        ..
    }) = &decoded.target
    else {
        panic!("legacy proof should remain readable");
    };
    assert!(!proof.atomic_base);
    assert_eq!(serde_json::to_value(&decoded).unwrap(), old);
    evidence.receipts[1] = decoded;
    assert!(!evidence.verified());
    assert!(
        evidence
            .row
            .watch
            .history()
            .last()
            .unwrap()
            .repair
            .is_some()
    );
}
