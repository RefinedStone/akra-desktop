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
            created_at: 94,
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

#[test]
fn creation_time_allows_bounded_clock_skew_only() {
    // 명령 구간 100..=110 의 앞뒤 5초는 시계 차이로 받는다. 그 밖은 다른 PR 이다.
    for (created_at, accepted) in [(95, true), (115, true), (94, false), (116, false)] {
        let mut ledger = PrCreationOfferLedger::default();
        let evidence = PrPollEvidence {
            created_at,
            observed_at: 116,
            ..poll()
        };
        assert_eq!(
            ledger.observe(observation(), &evidence, 116),
            accepted,
            "{created_at}"
        );
    }
}

#[test]
fn stored_offer_round_trips_with_status_names() {
    let mut offer = PrCreationOffer::open(observation(), &poll(), 112).unwrap();
    assert_eq!(offer.status.storage_name(), "pending");
    assert_eq!(offer.expires_at, 112 + OFFER_TTL);
    let restored: PrCreationOffer =
        serde_json::from_str(&serde_json::to_string(&offer).unwrap()).unwrap();
    assert_eq!(restored, offer);
    assert_eq!(offer.ignore_once(113), DecisionResult::Ignored);
    assert_eq!(offer.status.storage_name(), "ignored");
    assert_eq!(offer.ignore_once(114), DecisionResult::AlreadyDecided);
}

#[test]
fn observed_command_uses_the_same_rules() {
    let command = ObservedCommand {
        argv: vec!["gh".into(), "pr".into(), "create".into()],
        exit_code: Some(0),
        pr_url: "https://github.com/Acme/Project/pull/42".into(),
        thread_id: "thread".into(),
        item_id: "item".into(),
        cwd: "/repo".into(),
        started_at: 100,
        completed_at: 110,
    };
    assert_eq!(command.pr().unwrap().number(), 42);
    assert_eq!(command.observation(head()), Some(observation()));
    let echo = ObservedCommand {
        argv: vec!["echo".into()],
        ..command
    };
    assert!(echo.observation(head()).is_none());
}

#[test]
fn a_new_commit_on_the_same_pr_branch_reopens_the_offer_without_intent() {
    let mut offer = PrCreationOffer::open(observation(), &poll(), 112).unwrap();
    let advanced = WorktreeHead {
        commit_sha: "b".repeat(40),
        ..head()
    };
    let read = PrPollEvidence {
        head_sha: "b".repeat(40),
        ..fresh()
    };
    assert!(offer.revalidate(&advanced, &read, 114));
    assert_eq!(offer.status, OfferStatus::Pending);
    assert_eq!(offer.observation.head(), &advanced);
    assert_eq!(offer.expires_at, 114 + OFFER_TTL);
    // 다시 연 제안은 새 HEAD 로 등록할 수 있다.
    let again = PrPollEvidence {
        observed_at: 115,
        ..read
    };
    let intent = offer.accept(&advanced, &again, 115).unwrap();
    assert_eq!(intent.head, advanced);
}

#[test]
fn revalidation_refuses_closed_pr_other_branch_base_or_unpushed_head() {
    let advanced = WorktreeHead {
        commit_sha: "b".repeat(40),
        ..head()
    };
    let pushed = PrPollEvidence {
        head_sha: "b".repeat(40),
        ..fresh()
    };
    for (current, read) in [
        (head(), fresh()),
        (
            advanced.clone(),
            PrPollEvidence {
                open: false,
                ..pushed.clone()
            },
        ),
        (
            advanced.clone(),
            PrPollEvidence {
                base_branch: "main".into(),
                ..pushed.clone()
            },
        ),
        (advanced.clone(), fresh()),
        (
            WorktreeHead {
                branch: "feature/two".into(),
                ..advanced.clone()
            },
            PrPollEvidence {
                head_branch: "feature/two".into(),
                ..pushed.clone()
            },
        ),
    ] {
        let mut offer = PrCreationOffer::open(observation(), &poll(), 112).unwrap();
        assert!(
            !offer.revalidate(&current, &read, 114),
            "{current:?} {read:?}"
        );
        assert_eq!(offer.observation.head(), &head());
    }
}

#[test]
fn only_an_evidence_changed_offer_reopens_from_a_new_observation() {
    let fresh_offer = PrCreationOffer::open(observation(), &poll(), 112).unwrap();
    for (status, reopens) in [
        (OfferStatus::EvidenceChanged, true),
        (OfferStatus::Ignored, false),
        (OfferStatus::Finished(CommandOutcome::Registered), false),
    ] {
        let mut offer = PrCreationOffer {
            status,
            offered_at: 1,
            ..fresh_offer.clone()
        };
        assert_eq!(offer.reopen_with(fresh_offer.clone()), reopens);
        assert_eq!(offer.status == OfferStatus::Pending, reopens);
    }
}
