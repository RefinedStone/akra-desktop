use super::super::attempt::AttemptState;
use super::*;
use ReceiptResult::*;

fn fixture() -> (Work, Attempt, Receipt) {
    let v: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    (
        serde_json::from_value(
            v["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
        )
        .unwrap(),
        serde_json::from_value(v["ledger"]["attempts"][1].clone()).unwrap(),
        serde_json::from_value(v["ledger"]["receipts"][1].clone()).unwrap(),
    )
}

fn decide(work: &Work, role: Role, result: ReceiptResult, progress: &Progress<'_>) -> Next {
    let (_, mut attempt, mut receipt) = fixture();
    attempt.role = role;
    if !matches!(progress.target, Some(ReceiptTarget::Pull { .. })) && role != Role::Build {
        attempt.chunk_id = None;
        attempt.revision = work.revision;
    }
    if role == Role::Build {
        attempt.id = "a-2".into();
    }
    receipt.attempt_id.clone_from(&attempt.id);
    receipt.revision = attempt.revision;
    receipt.result = result;
    receipt.target = progress.target.cloned();
    next(work, &attempt, Some(&receipt), progress)
}

#[test]
fn planning_gaps_and_returning_facts() {
    let (w, _, _) = fixture();
    let p = Progress::default();
    for (role, result, expected) in [
        (Role::Plan, Ready, Next::Call(Role::Split)),
        (Role::Plan, Facts, Next::Call(Role::Explore)),
        (Role::Plan, Person, Next::AskPerson),
        (Role::Build, Person, Next::AskPerson),
        (Role::Plan, Small, Next::BuildSmall),
        (Role::Split, Gap, Next::Call(Role::Plan)),
        (Role::Build, Gap, Next::Call(Role::Plan)),
        (Role::Explore, Done, Next::Call(Role::Plan)),
        (Role::Research, Done, Next::Call(Role::Plan)),
        (Role::Read, Done, Next::Call(Role::Plan)),
    ] {
        assert_eq!(decide(&w, role, result, &p), expected);
    }
    assert_eq!(
        decide(
            &w,
            Role::Plan,
            Facts,
            &Progress {
                public_research: true,
                ..p
            }
        ),
        Next::Call(Role::Research)
    );
}

#[test]
fn split_threshold_dependencies_and_plan_review_limit() {
    let (mut w, _, _) = fixture();
    for c in &mut w.chunks {
        c.state = ChunkState::Waiting;
        c.attempt_id = None;
        c.pull = None;
    }
    let p = Progress::default();
    let target = ReceiptTarget::Plan {
        revision: w.revision,
    };
    assert_eq!(
        decide(&w, Role::Split, Ready, &p),
        Next::Review(target.clone())
    );
    let review = Progress {
        target: Some(&target),
        ..p
    };
    let first = Next::Build(vec!["c-store".into()]);
    assert_eq!(decide(&w, Role::Review, Pass, &review), first);
    assert_eq!(
        decide(&w, Role::Review, Fix, &review),
        Next::Call(Role::Plan)
    );
    assert_eq!(
        decide(
            &w,
            Role::Review,
            Fix,
            &Progress {
                plan_fixes: 1,
                ..review
            }
        ),
        Next::AskPerson
    );
    w.chunks.pop();
    assert_eq!(decide(&w, Role::Split, Ready, &Progress::default()), first);
    w.chunks[0].state = ChunkState::Merged;
    assert_eq!(
        after_merge(&w, "sha", 1),
        Next::Build(vec!["c-write".into(), "c-show".into()])
    );
    w.budget.sends_left = 1;
    assert_eq!(
        after_merge(&w, "sha", 1),
        Next::Build(vec!["c-write".into()])
    );
}

#[test]
fn a_pull_pass_only_requests_a_merge_check_and_integrated_review_is_separate() {
    let (mut w, _, r) = fixture();
    let target = r.target.unwrap();
    let p = Progress {
        target: Some(&target),
        ..Progress::default()
    };
    assert_eq!(
        decide(&w, Role::Build, Done, &p),
        Next::Review(target.clone())
    );
    assert_eq!(
        decide(&w, Role::Review, Pass, &p),
        Next::CheckMerge(w.chunks[1].pull.clone().unwrap())
    );
    let remaining = Next::Resplit(vec!["c-write".into(), "c-show".into()]);
    assert_eq!(decide(&w, Role::Review, Resplit, &p), remaining);
    for pull_fixes in 0..3 {
        let expected = if pull_fixes < 2 {
            Next::Build(vec!["c-write".into()])
        } else {
            remaining.clone()
        };
        assert_eq!(
            decide(&w, Role::Review, Fix, &Progress { pull_fixes, ..p }),
            expected
        );
    }
    let integrated = ReceiptTarget::Integrated {
        sha: "dev-sha".into(),
        repair_proof: None,
    };
    let p = Progress {
        target: Some(&integrated),
        ..Progress::default()
    };
    assert_eq!(decide(&w, Role::Review, Pass, &p), Next::Ignore);
    w.chunks[1].state = ChunkState::Merged;
    w.chunks[2].state = ChunkState::Merged;
    assert_eq!(
        after_merge(&w, "dev-sha", 1),
        Next::Review(integrated.clone())
    );
    w.stage = WorkStage::Checking;
    assert_eq!(decide(&w, Role::Review, Pass, &p), Next::VerifyWork);
    assert_eq!(decide(&w, Role::Review, Fix, &p), Next::AddRepair);
}

#[test]
fn wrong_attempt_revision_or_target_cannot_advance_a_review() {
    let (w, a, r) = fixture();
    let p = Progress {
        target: r.target.as_ref(),
        ..Progress::default()
    };
    assert_eq!(
        next(&w, &a, Some(&r), &p),
        Next::Build(vec!["c-write".into()])
    );
    for case in [
        "attempt",
        "receipt",
        "chunk",
        "head",
        "number",
        "repository",
        "closed",
        "target",
        "missing",
        "old build",
    ] {
        let (mut w, mut a, mut r) = fixture();
        r.result = Pass;
        let chunk = &mut w.chunks[1];
        match case {
            "attempt" => r.attempt_id = "late".into(),
            "receipt" => r.revision += 1,
            "chunk" => chunk.revision += 1,
            "head" => chunk.pull.as_mut().unwrap().head_sha.push('c'),
            "number" => chunk.pull.as_mut().unwrap().number += 1,
            "repository" => w.repository.as_mut().unwrap().id = "other".into(),
            "closed" => a.state = AttemptState::Moved,
            "target" => {
                r.target = Some(ReceiptTarget::Plan {
                    revision: w.revision,
                })
            }
            "missing" => r.target = None,
            _ => {
                a.role = Role::Build;
                r.result = Done;
            }
        }
        assert_eq!(next(&w, &a, Some(&r), &p), Next::Ignore, "{case}");
    }
    let old = ReceiptTarget::Plan {
        revision: w.revision - 1,
    };
    assert_eq!(
        decide(
            &w,
            Role::Review,
            Pass,
            &Progress {
                target: Some(&old),
                ..p
            }
        ),
        Next::Ignore
    );
}

#[test]
fn malformed_or_failed_attempt_gets_one_fresh_retry() {
    let (w, a, mut r) = fixture();
    let target = r.target.clone();
    let p = Progress {
        target: target.as_ref(),
        ..Progress::default()
    };
    r.result = Ready;
    assert_eq!(next(&w, &a, Some(&r), &p), Next::RetryFresh(Role::Review));
    r.result = Pass;
    r.line = "가".repeat(201);
    for receipt in [None, Some(&r)] {
        assert_eq!(next(&w, &a, receipt, &p), Next::RetryFresh(Role::Review));
        assert_eq!(
            next(&w, &a, receipt, &Progress { retried: true, ..p }),
            Next::AskPerson
        );
    }
    for role in [
        Role::Plan,
        Role::Split,
        Role::Review,
        Role::Build,
        Role::Explore,
        Role::Research,
        Role::Read,
    ] {
        let target = if role == Role::Review {
            target.as_ref()
        } else {
            None
        };
        let p = Progress {
            target,
            ..Progress::default()
        };
        assert_eq!(decide(&w, role, Failed, &p), Next::RetryFresh(role));
        assert_eq!(
            decide(&w, role, Failed, &Progress { retried: true, ..p }),
            Next::AskPerson
        );
    }
}

#[test]
fn exhausted_deadline_sends_or_progress_allow_only_a_question() {
    let (mut w, a, mut r) = fixture();
    let target = r.target.clone();
    for (sends, now, unchanged) in [(0, 0, 0), (1, w.budget.until, 0), (1, 0, 2)] {
        w.budget.sends_left = sends;
        let p = Progress {
            now,
            consecutive_unchanged: unchanged,
            target: target.as_ref(),
            ..Progress::default()
        };
        for result in [
            Ready, Facts, Person, Small, Gap, Done, Pass, Fix, Resplit, NoPull, Unlinked, Asked,
            Quiet, Failed,
        ] {
            r.result = result;
            assert_eq!(next(&w, &a, Some(&r), &p), Next::AskPerson);
        }
        assert_eq!(next(&w, &a, None, &p), Next::AskPerson);
        if unchanged == 0 {
            assert_eq!(after_merge(&w, "sha", now), Next::AskPerson);
        }
    }
}

#[test]
fn a_new_plan_is_current_only_until_the_next_edit() {
    let (mut w, mut a, mut r) = fixture();
    a.role = Role::Plan;
    a.chunk_id = None;
    a.revision = w.revision - 1;
    r.revision = a.revision;
    r.result = Ready;
    r.target = Some(ReceiptTarget::Plan {
        revision: w.revision,
    });
    let p = Progress {
        target: r.target.as_ref(),
        ..Progress::default()
    };
    assert_eq!(next(&w, &a, Some(&r), &p), Next::Call(Role::Split));
    w.revision += 1;
    assert_eq!(next(&w, &a, Some(&r), &p), Next::Ignore);
}

#[test]
fn late_results_never_reopen_work_or_ask_for_more_budget() {
    let (mut w, mut a, mut r) = fixture();
    w.budget.sends_left = 0;
    let target = r.target.clone();
    let p = Progress {
        now: w.budget.until,
        target: target.as_ref(),
        consecutive_unchanged: 2,
        ..Progress::default()
    };
    r.target = None;
    assert_eq!(next(&w, &a, Some(&r), &p), Next::Ignore);
    r.target = target.clone();
    r.revision += 1;
    let p = Progress {
        target: r.target.as_ref(),
        ..p
    };
    assert_eq!(next(&w, &a, Some(&r), &p), Next::Ignore);
    r.revision -= 1;
    for stage in [WorkStage::Done, WorkStage::Stopped] {
        w.stage = stage;
        assert_eq!(next(&w, &a, Some(&r), &p), Next::Ignore);
    }
    w.stage = WorkStage::Doing;
    for state in [
        AttemptState::Moved,
        AttemptState::Dropped,
        AttemptState::Failed,
    ] {
        a.state = state;
        assert_eq!(next(&w, &a, None, &p), Next::Ignore);
    }
}

#[test]
fn dot_delivery_and_work_failures_have_distinct_recovery_paths() {
    for role in [Role::Build, Role::Research] {
        let (mut w, mut a, mut r) = fixture();
        a.engine = Engine::Dot;
        a.role = role;
        if role == Role::Build {
            a.id = "a-2".into();
        } else {
            a.chunk_id = None;
            a.revision = w.revision;
            r.revision = a.revision;
        }
        r.attempt_id.clone_from(&a.id);
        r.target = None;
        let p = Progress::default();
        for observed in [Unlinked, NoPull, Asked, Quiet, Fix] {
            r.result = observed;
            assert_eq!(next(&w, &a, Some(&r), &p), Next::FollowThrow(observed));
        }
        if role == Role::Research {
            r.result = Done;
            assert_eq!(next(&w, &a, Some(&r), &p), Next::Call(Role::Read));
        }
        r.result = Failed;
        for (delivery, expected) in [
            (Delivery::Observed, Next::RetryFresh(role)),
            (Delivery::Uncertain, Next::FollowThrow(Failed)),
            (Delivery::NotSent, Next::HandoffToCodex(role)),
        ] {
            let progress = Progress {
                dot_delivery: Some(delivery),
                ..p
            };
            assert_eq!(next(&w, &a, Some(&r), &progress), expected);
        }
        w.budget.sends_left = 0;
        let p = Progress {
            dot_delivery: Some(Delivery::NotSent),
            ..p
        };
        assert_eq!(next(&w, &a, Some(&r), &p), Next::AskPerson);
    }
}

#[test]
fn stale_integrated_sha_and_foreign_attempt_cannot_verify_work() {
    let (mut w, mut a, mut r) = fixture();
    w.stage = WorkStage::Checking;
    for c in &mut w.chunks {
        c.state = ChunkState::Merged;
    }
    a.chunk_id = None;
    a.revision = w.revision;
    r.revision = a.revision;
    r.result = Pass;
    r.target = Some(ReceiptTarget::Integrated {
        sha: "old".into(),
        repair_proof: None,
    });
    let target = ReceiptTarget::Integrated {
        sha: "new".into(),
        repair_proof: None,
    };
    let p = Progress {
        target: Some(&target),
        ..Progress::default()
    };
    assert_eq!(next(&w, &a, Some(&r), &p), Next::Ignore);
    r.target = Some(target.clone());
    a.work_id = "different".into();
    assert_eq!(next(&w, &a, Some(&r), &p), Next::Ignore);
}

#[test]
fn broken_dependency_graphs_cannot_wait_without_running_work() {
    let (mut w, _, _) = fixture();
    w.chunks[1].state = ChunkState::Waiting;
    for id in ["missing", "c-store", "c-write", "c-photo"] {
        w.chunks[0].state = ChunkState::Waiting;
        w.chunks[0].needs = vec![id.into()];
        assert_eq!(ready_chunks(&w), Next::AskPerson);
    }
    w.chunks[1].state = ChunkState::Building;
    assert_eq!(ready_chunks(&w), Next::Wait);
}

#[test]
fn pending_or_uncertain_observation_waits_without_a_new_worker() {
    let (work, _, _) = fixture();
    for result in [Pending, Uncertain] {
        assert_eq!(
            decide(&work, Role::Build, result, &Progress::default()),
            Next::Wait
        );
    }
}
