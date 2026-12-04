use super::*;

fn head() -> WorktreeHead {
    WorktreeHead {
        worktree_id: "repo/worktree-1".into(),
        repository: "Acme/Project".into(),
        branch: "feature/one".into(),
        commit_sha: "a".repeat(40),
    }
}

fn command<'a>() -> CompletedCommand<'a> {
    CompletedCommand {
        argv: &["gh", "pr", "create", "--fill"],
        exit_code: Some(0),
        output: "https://github.com/Acme/Project/pull/42\n",
        thread_id: "thread",
        item_id: "item",
        started_at: 100,
        completed_at: 110,
    }
}

fn observation() -> PrCreationObservation {
    PrCreationObservation::from_completed_command(command(), head()).unwrap()
}

fn poll() -> PrPollEvidence {
    PrPollEvidence {
        pr: PrIdentity::from_url("https://github.com/acme/project/pull/42").unwrap(),
        head_repository: "acme/project".into(),
        head_branch: head().branch,
        head_sha: head().commit_sha,
        base_branch: "dev".into(),
        created_at: 105,
        observed_at: 112,
        open: true,
    }
}

fn fresh() -> PrPollEvidence {
    PrPollEvidence {
        observed_at: 114,
        ..poll()
    }
}

#[test]
fn canonical_identity_only() {
    let key = poll().pr;
    assert_eq!(key.repository(), "acme/project");
    assert_eq!(key.number(), 42);
    for url in [
        "https://github.com.evil.invalid/acme/project/pull/42",
        "https://github.com@evil.invalid/acme/project/pull/42",
        "https://github.com/acme/project/pull/42?token=x",
        "https://github.com/acme/project/pull/0",
        "https://github.com/acme/project/pull/042",
        "https://github.com/acme/project/pull/42/files",
        "Created https://github.com/acme/project/pull/42",
        "https://github.com/acme/project/pull/42\nhttps://github.com/acme/project/pull/43",
    ] {
        assert!(PrIdentity::from_url(url).is_none(), "{url}");
    }
}

#[test]
fn prose_other_commands_failed_and_unknown_exit_are_not_evidence() {
    for (argv, exit_code) in [
        (&["echo", "gh", "pr", "create"][..], Some(0)),
        (&["gh", "pr", "view"][..], Some(0)),
        (&["gh", "pr", "create"][..], Some(1)),
        (&["gh", "pr", "create"][..], None),
    ] {
        assert!(
            PrCreationObservation::from_completed_command(
                CompletedCommand {
                    argv,
                    exit_code,
                    ..command()
                },
                head()
            )
            .is_none()
        );
    }
}

#[test]
fn requires_both_signals_matching_repository_branch_sha_and_creation_time() {
    let original = poll();
    let variants = [
        PrPollEvidence {
            head_repository: "fork/project".into(),
            ..original.clone()
        },
        PrPollEvidence {
            head_branch: "feature/two".into(),
            ..original.clone()
        },
        PrPollEvidence {
            head_sha: "b".repeat(40),
            ..original.clone()
        },
        PrPollEvidence {
            created_at: 99,
            ..original.clone()
        },
        PrPollEvidence {
            observed_at: 109,
            ..original.clone()
        },
        PrPollEvidence {
            open: false,
            ..original.clone()
        },
        PrPollEvidence {
            pr: PrIdentity::from_url("https://github.com/acme/project/pull/43").unwrap(),
            ..original.clone()
        },
    ];
    let mut ledger = PrCreationOfferLedger::default();
    for evidence in variants {
        assert!(!ledger.observe(observation(), &evidence, 112));
    }
    assert!(!ledger.observe(observation(), &original, 300));
    assert!(ledger.observe(observation(), &original, 112));
}

#[test]
fn duplicates_and_unknown_result_do_not_dispatch_again() {
    let mut ledger = PrCreationOfferLedger::default();
    let evidence = fresh();
    assert!(ledger.observe(observation(), &poll(), 112));
    assert!(!ledger.observe(observation(), &evidence, 114));
    let intent = ledger
        .decide(&evidence.pr, OfferDecision::Accept, &head(), &evidence, 114)
        .unwrap();
    assert_eq!(
        ledger.get(&evidence.pr).unwrap().status,
        OfferStatus::Accepted
    );
    assert_eq!(
        ledger.decide(&evidence.pr, OfferDecision::Accept, &head(), &evidence, 114),
        Err(DecisionResult::AlreadyDecided)
    );
    let mut forged = intent.clone();
    forged.idempotency_key.push('x');
    assert!(!ledger.record_outcome(&forged, CommandOutcome::Registered));
    assert!(ledger.record_outcome(&intent, CommandOutcome::Unknown));
    assert!(!ledger.record_outcome(&intent, CommandOutcome::Registered));
    assert!(!ledger.observe(observation(), &evidence, 115));
    assert_eq!(
        ledger.get(&evidence.pr).unwrap().status,
        OfferStatus::Finished(CommandOutcome::Unknown)
    );
}

#[test]
fn ignores_and_expires_without_intent() {
    let evidence = poll();
    let mut ignored = PrCreationOfferLedger::default();
    assert!(ignored.observe(observation(), &evidence, 112));
    assert_eq!(
        ignored.decide(
            &evidence.pr,
            OfferDecision::IgnoreOnce,
            &head(),
            &evidence,
            113
        ),
        Err(DecisionResult::Ignored)
    );
    assert_eq!(
        ignored.get(&evidence.pr).unwrap().status,
        OfferStatus::Ignored
    );
    assert!(!ignored.observe(observation(), &evidence, 114));

    let mut expired = PrCreationOfferLedger::default();
    assert!(expired.observe(observation(), &evidence, 112));
    expired.expire(712);
    assert_eq!(
        expired.get(&evidence.pr).unwrap().status,
        OfferStatus::Expired
    );
    assert_eq!(
        expired.decide(&evidence.pr, OfferDecision::Accept, &head(), &evidence, 712),
        Err(DecisionResult::Expired)
    );
}

#[test]
fn rechecks_current_worktree_and_fresh_poll_at_decision_time() {
    let original = poll();
    let evidence = fresh();
    for (current, read, now) in [
        (
            WorktreeHead {
                worktree_id: "another".into(),
                ..head()
            },
            evidence.clone(),
            114,
        ),
        (
            head(),
            PrPollEvidence {
                base_branch: "main".into(),
                ..evidence.clone()
            },
            114,
        ),
        (
            head(),
            PrPollEvidence {
                head_sha: "c".repeat(40),
                ..evidence.clone()
            },
            114,
        ),
        (
            head(),
            PrPollEvidence {
                observed_at: 111,
                ..evidence.clone()
            },
            114,
        ),
        (head(), evidence.clone(), 235),
    ] {
        let mut ledger = PrCreationOfferLedger::default();
        assert!(ledger.observe(observation(), &original, 112));
        assert_eq!(
            ledger.decide(&original.pr, OfferDecision::Accept, &current, &read, now),
            Err(DecisionResult::EvidenceChanged)
        );
        assert_eq!(
            ledger.get(&original.pr).unwrap().status,
            OfferStatus::EvidenceChanged
        );
    }
}

#[test]
fn a_fresh_poll_can_confirm_after_initial_observation_ages() {
    let original = poll();
    let mut ledger = PrCreationOfferLedger::default();
    assert!(ledger.observe(observation(), &original, 112));
    let fresh = PrPollEvidence {
        observed_at: 399,
        ..original.clone()
    };
    let intent = ledger
        .decide(&original.pr, OfferDecision::Accept, &head(), &fresh, 400)
        .unwrap();
    assert!(ledger.record_outcome(&intent, CommandOutcome::Registered));
    assert_eq!(
        ledger.get(&original.pr).unwrap().status,
        OfferStatus::Finished(CommandOutcome::Registered)
    );
}
