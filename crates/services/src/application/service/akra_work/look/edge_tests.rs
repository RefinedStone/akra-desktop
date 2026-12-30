use super::*;

#[test]
fn closed_superseded_and_changed_revision_attempts_are_never_observed() {
    for kind in 0..3 {
        let f = Fixture::new();
        {
            let mut data = f.store.data.lock().unwrap();
            match kind {
                0 => data.attempts[0].state = AttemptState::Moved,
                1 => data.work.chunks[0].attempt_id = Some("new".into()),
                _ => data.work.chunks[0].revision += 1,
            }
        }
        assert!(
            f.service()
                .look("work", "attempt", REPO, LookWake::Person)
                .unwrap()
                .is_none()
        );
        assert_eq!(f.dots.reads.load(Ordering::SeqCst), 0);
        assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn unrelated_late_fork_and_wrong_base_prs_cannot_be_linked() {
    for kind in 0..4 {
        let f = Fixture::new();
        f.pull(42, GithubRequiredCheckStatus::Passed);
        f.dots.reply("#42", Some("m-0"));
        {
            let mut pulls = f.github.pulls.lock().unwrap();
            let pull = &mut pulls[0].pull_request;
            match kind {
                0 => pull.repository_id = "other-repo".into(),
                1 => pull.opened_at = DateTime::from_timestamp_millis(START - 1).unwrap(),
                2 => pull.head_repository_id = Some("fork".into()),
                _ => pull.base_branch = "main".into(),
            }
        }
        assert_ne!(f.look().result, ReceiptResult::Done);
        assert!(f.attempt().linked.is_none());
    }
}

#[test]
fn actual_test_merge_facts_and_complete_files_are_required_for_done() {
    for kind in 0..5 {
        let f = Fixture::new();
        f.pull(42, GithubRequiredCheckStatus::Passed);
        f.dots.reply("#42", Some("m-0"));
        {
            let mut pulls = f.github.pulls.lock().unwrap();
            let observed = &mut pulls[0];
            observed.required_checks.as_mut().unwrap().sha = GithubCommitSha::new("b".repeat(40));
            observed.test_merge = Some(GithubTestMerge {
                sha: GithubCommitSha::new("b".repeat(40)),
                parents: [
                    GithubCommitSha::new("c".repeat(40)),
                    GithubCommitSha::new(if kind == 1 {
                        "d".repeat(40)
                    } else {
                        "a".repeat(40)
                    }),
                ],
            });
            if kind == 2 {
                observed.base_sha = Some(GithubCommitSha::new("e".repeat(40)));
            }
            if kind == 3 {
                observed.test_merge = None;
            }
            if kind == 4 {
                observed.changed_files =
                    Err(GithubPrValidationError::integrity_failed("missing page"));
            }
        }
        assert_eq!(
            f.look().result,
            if kind == 0 {
                ReceiptResult::Done
            } else {
                ReceiptResult::Uncertain
            }
        );
    }
}

#[test]
fn new_head_replaces_old_receipt_target_and_does_not_reuse_old_ci() {
    let f = Fixture::new();
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Done);
    f.github.pulls.lock().unwrap()[0].pull_request.head_sha = GithubCommitSha::new("b".repeat(40));
    let next = f.look();
    assert_eq!(next.result, ReceiptResult::Uncertain);
    assert_eq!(f.attempt().linked.unwrap().pull.head_sha, "b".repeat(40));
    assert!(
        matches!(next.target, Some(ReceiptTarget::Pull { pull }) if pull.head_sha == "b".repeat(40))
    );
}

#[test]
fn a_commit_that_must_be_fixed_is_watched_until_the_new_one_comes() {
    let f = Fixture::new();
    f.own_pull(42);
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(f.attempt().state, AttemptState::Passed);
    let old = "a".repeat(40);
    let say = FollowUp::Fix {
        key: &old,
        seen: "PR #42, 검토: 취소한 사람도 쓴다",
    };
    f.thrower().follow_up("work", "attempt", say).unwrap();
    // dot 의 다른 말이 먼저 깨운다. 커밋은 아직 그대로이고 그 CI 는 통과한 것이다.
    f.wake(LookWake::Idle);
    assert_eq!(f.attempt().state, AttemptState::Looking);
    let new = GithubCommitSha::new("b".repeat(40));
    {
        let mut pulls = f.github.pulls.lock().unwrap();
        pulls[0].pull_request.head_sha = new.clone();
        pulls[0].required_checks.as_mut().unwrap().sha = new.clone();
    }
    // 사람이 말하지 않아도 새 커밋을 본다.
    assert_eq!(f.wake(LookWake::Idle).result, ReceiptResult::Done);
    assert_eq!(f.attempt().state, AttemptState::Passed);
    assert_eq!(f.attempt().linked.unwrap().pull.head_sha, new.as_str());
}

#[test]
fn same_service_clock_after_a_fast_pc_and_markdown_reply_still_link() {
    let f = Fixture::new();
    f.store.data.lock().unwrap().attempts[0].started_at += 120_000;
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots
        .reply("[PR](https://github.com/owner/repo/pull/42)", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Done);
}

#[test]
fn foreign_markdown_link_does_not_turn_its_number_label_into_local_proof() {
    let f = Fixture::new();
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply(
        "[PR #42](https://github.com/other/repo/pull/42)",
        Some("m-0"),
    );
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert!(f.attempt().linked.is_none());
}
