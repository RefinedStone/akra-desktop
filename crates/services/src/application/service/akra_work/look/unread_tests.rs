//! A deadline whose reading failed: bounded retries on the host's timer, then an end in the ledger.
use super::review_regressions::host_for_fixture;
use super::*;
use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
use std::time::Duration;

const LATE: i64 = 46 * 60_000;

async fn until(what: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !what() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
fn unread(f: &Fixture) -> Option<u8> {
    let attempts = f.store.data.lock().unwrap().attempts.clone();
    attempts[0].observation.as_ref().map(|o| o.unread_looks)
}

#[tokio::test]
async fn the_last_deadline_asks_once_after_a_reading_recovers() {
    let f = Fixture::new();
    f.advance(LATE);
    f.github.down.store(true, Ordering::SeqCst);
    let host = host_for_fixture(&f);
    host.start_observing();
    until(|| unread(&f) == Some(1)).await;
    assert_eq!(f.attempt().observation.unwrap().deadlines_seen, 0);
    assert!(host.has_pending_work());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);

    f.github.down.store(false, Ordering::SeqCst);
    f.advance(LATE + 1_000);
    until(|| !host.has_pending_work()).await;
    let state = f.attempt().observation.unwrap();
    assert_eq!((state.deadlines_seen, state.unread_looks), (3, 0));
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    let results: Vec<_> = f.store.data.lock().unwrap().receipts.clone();
    let results: Vec<_> = results.iter().map(|receipt| receipt.result).collect();
    assert_eq!(results, [ReceiptResult::Uncertain, ReceiptResult::Quiet]);
}

#[tokio::test]
async fn a_reading_that_never_recovers_stops_and_shows_the_end_in_the_ledger() {
    let f = Fixture::new();
    f.advance(LATE);
    f.github.down.store(true, Ordering::SeqCst);
    let host = host_for_fixture(&f);
    host.start_observing();
    for (looks, next) in [(1, 1_000), (2, 3_000), (3, 7_000)] {
        until(|| unread(&f) == Some(looks)).await;
        f.advance(LATE + next);
    }
    until(|| !host.has_pending_work()).await;
    let state = f.attempt().observation.unwrap();
    assert_eq!((state.deadlines_seen, state.unread_looks), (3, 0));
    assert!(state.pending_nudge.is_none());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    let receipts = f.store.data.lock().unwrap().receipts.clone();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].result, ReceiptResult::Uncertain);
}

/// The room is busy, and the Gateway can start again: neither gives the retries a new count.
#[test]
fn events_and_restarts_do_not_extend_the_retries() {
    let f = Fixture::new();
    f.github.down.store(true, Ordering::SeqCst);
    let look = |wake| f.service().look("work", "attempt", REPO, wake);
    for looks in 1..=MAX_UNREAD_LOOKS {
        assert!(look(LookWake::Deadline).is_err());
        look(LookWake::Idle).unwrap();
        look(LookWake::Person).unwrap();
        assert_eq!(unread(&f), Some(looks));
    }
    look(LookWake::Deadline).unwrap();
    let state = f.attempt().observation.unwrap();
    assert_eq!((state.deadlines_seen, state.unread_looks), (1, 0));
    // The next deadline has its own count and can still ask.
    f.advance(15 * 60_000);
    assert!(look(LookWake::Deadline).is_err());
    f.github.down.store(false, Ordering::SeqCst);
    look(LookWake::Deadline).unwrap();
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
}
