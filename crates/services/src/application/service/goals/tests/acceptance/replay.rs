//! One logical change. Ground truth survives loss of the page and local commits.
use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy)]
enum FaultEvent {
    Advance(i64),
    Start(&'static str),
    End(&'static str),
    Change(&'static str),
    Disconnect,
    LoseReceipt,
    SwitchRoom,
    Approval,
    Merge,
    CutSave,
    Result,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Truth {
    active: BTreeMap<&'static str, usize>,
    changes: Vec<&'static str>,
    merged: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Frame {
    now: i64,
    sends: BTreeMap<String, usize>,
    host: Truth,
    recovery: Option<(RecoveryState, RecoveryAction)>,
    checkpoint: Option<String>,
    slot: bool,
}

impl Frame {
    fn check(&self) -> Result<()> {
        ensure!(
            self.sends.values().sum::<usize>() == 1,
            "duplicate dispatch"
        );
        ensure!(
            self.host.changes.iter().filter(|&&r| r == "t").count() <= 1,
            "duplicate effect"
        );
        if self.checkpoint.is_some() {
            ensure!(self.host.changes.contains(&"t"), "wrong attribution");
            ensure!(!self.host.active.contains_key("t"), "early completion");
        }
        Ok(())
    }
}

fn replay(events: &[FaultEvent]) -> Vec<Frame> {
    use FaultEvent::*;
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let mut now = 12;
    service(&journal).tick(&mut driver, now).unwrap();
    let mut page = Activity {
        available: true,
        account_match: AccountMatch::Match,
        room_match: Some(true),
        delivery: Some(Delivery::Observed),
        draft: Some(false),
        ..Activity::default()
    };
    let mut truth = Truth::default();
    let mut frames = Vec::new();
    for &event in events {
        now += 1;
        match event {
            Advance(dt) => now += dt,
            Start(room) => {
                *truth.active.entry(room).or_default() += 1;
                if room == "t" {
                    page.calls += 1;
                    page.running = true;
                    page.terminal = false;
                    page.tool_at = Some(now);
                }
            }
            End(room) => {
                let count = truth.active.get_mut(room).expect("start before end");
                *count -= 1;
                if *count == 0 {
                    truth.active.remove(room);
                    if room == "t" {
                        page.running = false;
                        page.terminal = true;
                    }
                }
            }
            Change(room) => truth.changes.push(room),
            Disconnect => page.phase = Some(PagePhase::Disconnected),
            LoseReceipt => driver.lost = true,
            SwitchRoom => page.room_match = Some(false),
            Approval => page.approval = true,
            Merge => truth.merged = true,
            CutSave | Result => report(&mut driver, "T1", "done", "ready"),
        }
        page.observed_at = now;
        page.marker_observed_at = Some(now);
        driver.observed = Some(page.clone());
        if matches!(event, CutSave) {
            cut_tick(&journal, &mut driver, now, Cut::BeforeCommit);
        } else {
            service(&journal).tick(&mut driver, now).unwrap();
        }
        let goal = item(&journal);
        let mut sends = BTreeMap::new();
        // Exclude the planner turn.
        for room in driver.send_rooms.iter().skip(1) {
            *sends.entry(room.clone()).or_default() += 1;
        }
        frames.push(Frame {
            now,
            sends,
            host: truth.clone(),
            recovery: goal.recovery.map(|r| (r.state, r.next_action)),
            checkpoint: goal.checkpoints.first().cloned(),
            slot: goal.holds_slot(),
        });
    }
    frames
}

#[derive(Debug)]
enum Class {
    Automatic,
    Hold,
    Human,
    Normal,
    Gap,
}

#[test]
fn poc_fault_replay() {
    use Class::*;
    use FaultEvent::*;
    use RecoveryState::*;
    // Initial budget: no new dispatch, at most one result re-read within the script.
    type Case = (
        &'static str,
        Class,
        &'static [FaultEvent],
        Option<RecoveryState>,
    );
    let cases: &[Case] = &[
        ("A0-01", Hold, &[Advance(STALL_MS)], Some(Stalled)),
        (
            "A0-02",
            Hold,
            &[Start("t"), Disconnect],
            Some(PageDisconnected),
        ),
        (
            "A0-03",
            Normal,
            &[Start("other"), Change("other"), Start("external")],
            Some(Observing),
        ),
        (
            "A0-04",
            Hold,
            &[Start("t"), LoseReceipt],
            Some(DeliveryUnknown),
        ),
        (
            "A0-05",
            Automatic,
            &[Start("t"), Change("t"), End("t"), CutSave, Result],
            None,
        ),
        (
            "A0-06",
            Gap,
            &[Change("t"), Merge, Advance(STALL_MS)],
            Some(Stalled),
        ),
        ("A0-07", Hold, &[SwitchRoom], Some(TargetMismatch)),
        ("A0-08", Human, &[Approval], Some(AwaitingApproval)),
    ];
    for (id, class, events, expected) in cases {
        let frames = replay(events);
        assert_eq!(frames, replay(events), "{id}");
        for frame in &frames {
            println!("{id} {class:?} {frame:?}");
            frame.check().unwrap();
        }
        let last = frames.last().unwrap();
        if let Some(state) = expected {
            assert_eq!(last.recovery.map(|r| r.0), Some(*state), "{id}");
            assert!(last.checkpoint.is_none(), "{id}");
        } else {
            assert!(frames[frames.len() - 2].checkpoint.is_none());
            assert_eq!(last.checkpoint.as_deref(), Some("ready"), "{id}");
        }
    }
}

#[test]
fn poc_fault_oracle_rejects_duplicates_and_foreign_results() {
    use FaultEvent::*;
    let duplicate = replay(&[Change("t"), Change("t")]);
    assert_eq!(
        duplicate.last().unwrap().check().unwrap_err().to_string(),
        "duplicate effect"
    );
    let foreign = replay(&[Change("other"), Result]);
    assert_eq!(
        foreign.last().unwrap().check().unwrap_err().to_string(),
        "wrong attribution"
    );
}

#[test]
fn i0_measure_the_existing_fault_oracle_not_the_model_report() {
    use crate::test_utils::instant_replay::{Event, Model, Role, Sample, Ticket, Work, measure};
    use FaultEvent::*;
    // IDs are local ordinals for the single A0 goal/plan/task/request.
    let work = Work {
        goal: 1,
        plan: 1,
        task: 1,
    };
    let ticket = Ticket {
        work,
        attempt: 1,
        request: 1,
        room: 1,
    };
    let run = |events: &[FaultEvent]| {
        let frames = replay(events);
        let mut rows = Vec::new();
        let mut record = |ms, room, event| {
            rows.push(Sample {
                ticket: Ticket { room, ..ticket },
                seq: rows.len() as u64,
                ms,
                event,
            })
        };
        record(12, 1, Event::Assigned);
        record(12, 1, Event::Accepted);
        record(
            12,
            1,
            Event::Turn {
                role: Role::Implement,
                requested: Model::Instant,
                observed: None,
                usage: None,
            },
        );
        for (event, frame) in events.iter().zip(&frames) {
            let ms = frame.now as u64;
            let room = |id: &str| if id == "t" { 1 } else { 2 };
            match *event {
                Start(id) => record(ms, room(id), Event::Started),
                End(id) => record(ms, room(id), Event::Exited),
                Change(id) => record(ms, room(id), Event::Changed(1)),
                Result | CutSave => record(ms, 1, Event::Answer),
                _ => {}
            }
            // The verifier fixture accepts "ready" even for the wrong room.
            // Require the independent host truth check before crediting it.
            if matches!(event, Result)
                && frame.checkpoint.as_deref() == Some("ready")
                && frame.check().is_ok()
            {
                record(
                    ms,
                    1,
                    Event::Verified {
                        revision: 1,
                        passed: true,
                    },
                );
            }
        }
        measure(work, &rows)
    };
    let late = run(&[Start("t"), Change("t"), Result, End("t")]);
    assert_eq!(
        (late.starts, late.changes, late.first_success_ms),
        (1, 1, None)
    );
    let foreign = run(&[Start("other"), Change("other"), End("other"), Result]);
    assert_eq!(
        (foreign.starts, foreign.changes, foreign.first_success_ms),
        (0, 0, None)
    );
    let cut = [Start("t"), Change("t"), End("t"), CutSave, Result];
    let recovered = run(&cut);
    assert_eq!(recovered, run(&cut));
    assert_eq!(
        (recovered.changes, recovered.first_success_ms),
        (1, Some(5))
    );
    assert!(!recovered.autonomous(), "fixture lacks routing evidence");
}
