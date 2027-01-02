//! A completed request waiting for a fresh page must not keep an independent room idle (#4376).
use super::*;

const NOW: i64 = 3_600_015;

fn with_another_room() -> (Journal, Driver) {
    let (j, d) = queued_followup();
    let mut book = j.load().unwrap();
    let mut next = Goal::create("two".into(), "another".into(), d.room("b").unwrap(), 15);
    next.tasks.push(book.goals[0].tasks[0].clone());
    next.plan_version = 1;
    next.approved = true;
    book.goals.push(next);
    j.save(&mut book).unwrap();
    (j, d)
}

#[test]
fn audit_stale_observation_must_not_starve_ready_goal() {
    for skip_first in [true, false] {
        let (j, mut d) = with_another_room();
        let host = service(&j);
        // Control: the allocator itself skips the first room.
        d.delayed = skip_first.then(|| "t".into());
        let before = item(&j);
        let generation = j.load().unwrap().generation;
        let original = d.answer.clone();
        host.tick(&mut d, NOW).unwrap();
        let book = j.load().unwrap();
        assert_eq!(
            book.generation,
            generation + 1,
            "one write including any wait"
        );
        let b = &book.goals[1];
        assert_eq!(b.phase, Phase::Running, "skip_first={skip_first}");
        assert!(b.holds_slot());
        assert_eq!(d.send_rooms, ["t", "t", "b"]);
        assert!(!item(&j).holds_slot());
        d.delayed = None;
        for tick in 1..60 {
            host.tick(&mut d, NOW + tick * 2_000).unwrap();
        }
        let waiting = item(&j);
        assert_eq!(waiting.phase, Phase::Queued);
        assert_eq!(waiting.sequence, before.sequence);
        assert_eq!(waiting.continuations, before.continuations);
        assert_eq!(d.send_rooms, ["t", "t", "b"]);

        // Finish B, then observe the original incomplete answer in A again.
        d.no_receipt = false;
        d.observed = None;
        report(&mut d, "T1", "done", "ready");
        host.tick(&mut d, NOW + 120_000).unwrap();
        assert_eq!(j.load().unwrap().goals[1].phase, Phase::Done);
        d.answer = original;
        d.no_receipt = true;
        service(&j).tick(&mut d, NOW + 122_000).unwrap();
        assert_eq!(item(&j).phase, Phase::Running);
        assert_eq!(item(&j).sequence, before.sequence + 1);
        assert_eq!(d.send_rooms, ["t", "t", "b", "t"]);
    }
}

#[test]
fn waiting_rooms_keep_the_observation_period_and_respect_project_order() {
    let (j, mut d) = with_another_room();
    let mut book = j.load().unwrap();
    book.goals[0].project = Some(ProjectLink {
        id: "p".into(),
        after: vec![],
    });
    book.goals[1].project = Some(ProjectLink {
        id: "p".into(),
        after: vec!["one".into()],
    });
    j.save(&mut book).unwrap();
    let host = service(&j);
    let first = host.advance(&mut d, NOW).unwrap();
    assert!(first.changed);
    assert!(!first.wait.unwrap().is_zero());
    let generation = j.load().unwrap().generation;
    for tick in 1..60 {
        let step = host.advance(&mut d, NOW + tick * 2_000).unwrap();
        assert!(!step.changed);
        assert!(!step.wait.unwrap().is_zero());
    }
    assert_eq!(j.load().unwrap().generation, generation);
    assert_eq!(d.sends.len(), 2);
    d.observed = None;
    host.tick(&mut d, NOW + 120_000).unwrap();
    assert_eq!(d.send_rooms, ["t", "t", "t"]);
}

#[test]
fn an_unknown_submission_still_owns_the_only_slot_after_a_waiting_room() {
    let (j, mut d) = with_another_room();
    d.lost = true;
    service(&j).tick(&mut d, NOW).unwrap();
    let b = &j.load().unwrap().goals[1];
    assert_eq!(b.phase, Phase::Uncertain);
    assert!(b.holds_slot());
    d.observed = None;
    for tick in 1..=10 {
        service(&j).tick(&mut d, NOW + tick * 2_000).unwrap();
    }
    assert_eq!(d.send_rooms, ["t", "t", "b"]);
    assert!(j.load().unwrap().goals[1].holds_slot());
}

#[test]
fn live_or_unconfirmed_tools_do_not_yield_to_another_room() {
    for state in [
        "running",
        "unknown send",
        "pending",
        "approval",
        "unconfirmed",
        "write failed",
        "host active",
    ] {
        let (j, mut d) = with_another_room();
        let a = d.observed.as_mut().unwrap();
        match state {
            "running" => a.running = true,
            "unknown send" => a.delivery = Some(Delivery::Uncertain),
            "pending" => a.pending = true,
            "approval" => a.approval = true,
            "unconfirmed" => {
                a.available = true;
                a.calls = 1;
            }
            "write failed" => a.terminal_write_failed = true,
            _ => d.host_evidence = HostEvidence::Active,
        }
        for tick in 0..3 {
            service(&j).tick(&mut d, NOW + tick * 2_000).unwrap();
        }
        assert_eq!(d.send_rooms, ["t", "t"], "{state}");
        assert_eq!(j.load().unwrap().goals[1].phase, Phase::Queued);
    }
}

#[test]
fn skipping_a_waiting_room_does_not_bypass_the_next_goals_budget() {
    let (j, mut d) = with_another_room();
    let mut book = j.load().unwrap();
    let next = &mut book.goals[1];
    next.verified = true;
    next.budget = Some(Budget {
        last_request: 1,
        until: NOW,
    });
    j.save(&mut book).unwrap();
    service(&j).tick(&mut d, NOW).unwrap();
    assert_eq!(j.load().unwrap().goals[1].phase, Phase::Paused);
    assert_eq!(d.send_rooms, ["t", "t"]);
    assert!(item(&j).pending_continuation().is_some());
}
