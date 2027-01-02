use super::{Event::*, *};

const WORK: Work = Work {
    goal: 1,
    plan: 1,
    task: 1,
};
pub(super) const FIRST: Ticket = Ticket {
    work: WORK,
    attempt: 1,
    request: 1,
    room: 1,
};

fn turn(role: Role) -> Event {
    Turn {
        role,
        requested: Model::Instant,
        observed: Some(Model::Instant),
        usage: None,
    }
}

fn samples(ticket: Ticket, events: &[Event], first: u64) -> Vec<Sample> {
    events
        .iter()
        .enumerate()
        .map(|(i, &event)| {
            let seq = first + i as u64;
            Sample {
                ticket,
                seq,
                ms: 100 + 10 * seq,
                event,
            }
        })
        .collect()
}

#[test]
fn i0_fixed_denominator_keeps_assisted_and_held_tasks() {
    let mut rows = Vec::new();
    let codex = Turn {
        role: Role::Review,
        requested: Model::Codex,
        observed: Some(Model::Codex),
        usage: Some(Usage {
            input: 120,
            cached_input: 70,
            output: 15,
        }),
    };
    let unknown = Turn {
        role: Role::Observe,
        requested: Model::Instant,
        observed: None,
        usage: None,
    };
    // Planned before running. A held task and unknown routing stay in the cohort.
    let cases = [View, Followup, codex, unknown, Held(Hold::Approval)];
    let cohort = cases
        .iter()
        .enumerate()
        .map(|(index, &extra)| {
            let work = Work {
                task: index as u64,
                ..WORK
            };
            let ticket = Ticket { work, ..FIRST };
            let events = [
                Assigned,
                turn(Role::Plan),
                Accepted,
                turn(Role::Implement),
                Started,
                Changed(1),
                Exited,
                extra,
                turn(Role::Verify),
                Verified {
                    revision: 1,
                    passed: true,
                },
            ];
            let count = if matches!(extra, Held(_)) {
                8
            } else {
                events.len()
            };
            rows.extend(samples(ticket, &events[..count], 0));
            work
        })
        .collect::<Vec<_>>();
    let results = cohort
        .iter()
        .map(|&work| measure(work, &rows))
        .collect::<Vec<_>>();
    assert_eq!(results.len(), 5);
    assert_eq!(results.iter().filter(|m| m.successful()).count(), 4);
    assert_eq!(results.iter().filter(|m| m.autonomous()).count(), 1);
    assert_eq!(results[0].views, 1);
    assert!(results[0].autonomous());
    assert_eq!(results[1].followups, 1);
    assert_eq!(
        results[2].turns[&(Role::Review, Model::Codex, Some(Model::Codex))],
        [Some(Usage {
            input: 120,
            cached_input: 70,
            output: 15
        })]
    );
    assert_eq!(
        results[3].turns[&(Role::Observe, Model::Instant, None)],
        [None]
    );
    assert_eq!(results[4].hold, Some(Hold::Approval));
}

#[test]
fn i0_following_two_empty_answers_no_execution_is_still_a_hold() {
    let events = [
        Assigned,
        Accepted,
        turn(Role::Implement),
        Answer,
        Held(Hold::NoExecution),
    ];
    let mut rows = samples(FIRST, &events, 1);
    rows.extend(samples(
        Ticket {
            attempt: 2,
            request: 2,
            ..FIRST
        },
        &events,
        6,
    ));
    let m = measure(WORK, &rows);
    assert_eq!(
        (m.attempts, m.starts, m.changes, m.first_success_ms),
        (2, 0, 0, None)
    );
    assert_eq!(m.hold, Some(Hold::NoExecution));
    assert!(!m.autonomous());
}

#[test]
fn i0_failed_check_repair_and_success_count_once_after_restart() {
    let mut rows = samples(
        FIRST,
        &[
            Assigned,
            Accepted,
            turn(Role::Implement),
            Started,
            Changed(1),
        ],
        0,
    );
    rows.extend(samples(FIRST, &[Poll; 13], 5));
    rows.extend(samples(
        FIRST,
        &[
            Answer,
            Exited,
            Verified {
                revision: 1,
                passed: false,
            },
        ],
        18,
    ));
    assert_eq!(measure(WORK, &rows).first_success_ms, None);

    let second = Ticket {
        attempt: 2,
        request: 2,
        room: 2,
        ..FIRST
    };
    rows.extend(samples(
        second,
        &[
            Assigned,
            Accepted,
            turn(Role::Recover),
            Started,
            Changed(2),
            Exited,
            Verified {
                revision: 2,
                passed: true,
            },
            View,
        ],
        21,
    ));
    let m = measure(WORK, &rows);
    rows.extend_from_within(..);
    rows.reverse();
    assert_eq!(measure(WORK, &rows), m);
    assert_eq!(
        (m.polls, m.starts, m.changes, m.failed_checks, m.recoveries),
        (13, 2, 2, 1, 1)
    );
    assert_eq!((m.first_success_ms, m.elapsed_ms), (Some(270), 280));
    assert!(m.autonomous());
}

#[test]
fn i0_foreign_stale_and_early_evidence_cannot_settle() {
    let pass = Verified {
        revision: 1,
        passed: true,
    };
    let mut rows = samples(
        FIRST,
        &[
            Assigned,
            Accepted,
            Started,
            Changed(1),
            Answer,
            pass,
            Exited,
        ],
        0,
    );
    rows.extend(samples(Ticket { room: 2, ..FIRST }, &[Changed(1), pass], 7));
    rows.extend(samples(
        Ticket {
            request: 2,
            ..FIRST
        },
        &[pass],
        9,
    ));
    rows.extend(samples(
        Ticket {
            work: Work { plan: 2, ..WORK },
            ..FIRST
        },
        &[pass],
        10,
    ));
    rows.extend(samples(
        Ticket {
            work: Work { goal: 2, ..WORK },
            ..FIRST
        },
        &[pass],
        11,
    ));
    rows.extend(samples(
        FIRST,
        &[
            Verified {
                revision: 2,
                passed: true,
            },
            Held(Hold::Identity),
        ],
        12,
    ));
    let m = measure(WORK, &rows);
    assert_eq!((m.changes, m.rejected, m.first_success_ms), (1, 5, None));
    assert_eq!(m.hold, Some(Hold::Identity));
}

#[test]
fn i0_autonomy_and_recovery_require_turn_evidence_from_the_verified_attempt() {
    let initial = [
        Assigned,
        Accepted,
        turn(Role::Implement),
        Started,
        Changed(1),
        Exited,
        Verified {
            revision: 1,
            passed: false,
        },
    ];
    let second = Ticket {
        attempt: 2,
        request: 2,
        room: 2,
        ..FIRST
    };
    let retry = [Assigned, Accepted, Started, Changed(2), Exited];
    let pass = Verified {
        revision: 2,
        passed: true,
    };

    for (prior_intervention, retry_turn_before_pass, late_turn, expected_autonomy) in [
        (None, false, false, false),
        (None, false, true, false),
        (None, true, false, true),
        (Some(Followup), true, false, false),
        (
            Some(Turn {
                role: Role::Review,
                requested: Model::Instant,
                observed: Some(Model::Codex),
                usage: None,
            }),
            true,
            false,
            false,
        ),
    ] {
        let mut rows = samples(FIRST, &initial, 0);
        if let Some(event) = prior_intervention {
            rows.extend(samples(FIRST, &[event], 7));
        }
        rows.extend(samples(second, &retry, 8));
        if retry_turn_before_pass {
            rows.extend(samples(second, &[turn(Role::Recover)], 13));
        }
        rows.extend(samples(second, &[pass], 14));
        if late_turn {
            rows.extend(samples(second, &[turn(Role::Recover)], 15));
        }
        let m = measure(WORK, &rows);
        assert!(m.successful(), "routing does not affect verification");
        assert_eq!(m.rejected, 0);
        assert_eq!(m.first_success_ms, Some(140));
        assert_eq!(m.autonomous(), expected_autonomy);
        assert_eq!(m.recoveries, u64::from(expected_autonomy));
    }
}

#[test]
fn i0_unproven_prior_execution_is_not_erased_by_a_verified_instant_retry() {
    let mut rows = samples(
        FIRST,
        &[
            Assigned,
            Accepted,
            Started,
            Changed(1),
            Exited,
            Verified {
                revision: 1,
                passed: false,
            },
        ],
        0,
    );
    rows.extend(samples(
        Ticket {
            attempt: 2,
            request: 2,
            room: 2,
            ..FIRST
        },
        &[
            Assigned,
            Accepted,
            turn(Role::Recover),
            Started,
            Changed(2),
            Exited,
            Verified {
                revision: 2,
                passed: true,
            },
        ],
        6,
    ));

    let m = measure(WORK, &rows);
    assert!(m.successful());
    assert_eq!((m.attempts, m.starts, m.failed_checks), (2, 2, 1));
    assert_eq!(m.first_success_ms, Some(120));
    assert_eq!(m.unproven_prior_executions, 1);
    assert_eq!(m.recoveries, 0);
    assert!(!m.autonomous());
}
