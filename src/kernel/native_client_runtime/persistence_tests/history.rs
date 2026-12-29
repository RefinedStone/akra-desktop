use super::{FaultLog, command_received};
use crate::domain::kernel_event::{KernelEvent, TurnEndOutcome};
use crate::kernel::native_client_runtime::journal::KernelJournal;
use std::sync::{Arc, atomic::Ordering, mpsc};
use std::time::{Duration, Instant};

fn attached() -> (KernelJournal, Arc<FaultLog>) {
    let log = Arc::new(FaultLog::default());
    let mut journal = KernelJournal::default();
    journal.attach(log.clone(), "/workspace", 0);
    (journal, log)
}

fn pause_writer(log: &FaultLog) -> mpsc::Sender<()> {
    let (release, receiver) = mpsc::channel();
    *log.pause_once.lock().unwrap() = Some(receiver);
    release
}

fn turn_end() -> KernelEvent {
    KernelEvent::ObservedTurnEnded {
        thread_id: "thread".into(),
        turn_id: "turn".into(),
        outcome: TurnEndOutcome::Completed,
    }
}

fn publish(journal: &mut KernelJournal, count: usize) {
    for _ in 0..count {
        journal.record(vec![turn_end()]);
        journal.take_published();
    }
}

fn drain(journal: &KernelJournal) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !journal.is_caught_up() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

fn assert_pages(journal: &KernelJournal, mut after: i64, end: i64) {
    while after < end {
        let page = journal.history(after, 137).unwrap();
        assert!(!page.records.is_empty() && page.records.len() <= 137);
        for record in page.records {
            after += 1;
            assert_eq!(record.sequence, after);
        }
        assert_eq!(page.next_after, after);
    }
    assert_eq!(after, end);
    let empty = journal.history(end, 1).unwrap();
    assert!(empty.records.is_empty());
    assert_eq!(empty.next_after, end);
}

#[test]
fn pending_events_must_not_advance_history_past_a_gap() {
    let (mut journal, log) = attached();
    let release = pause_writer(&log);
    publish(&mut journal, 2047);
    assert_pages(&journal, 0, 2047);
    publish(&mut journal, 1);
    assert_eq!(journal.history(0, 1).unwrap().next_after, 1);
    assert_pages(&journal, 0, 2048);

    publish(&mut journal, 1);
    assert_eq!(journal.recent().len(), 2048);
    let gap = journal.history(0, 1).unwrap();
    let health = gap.recorder.unwrap();
    assert!(!health.degraded && health.pending_bytes > 0);
    assert_eq!(gap.next_after, 0);
    assert!(gap.records.is_empty());
    // A reader that already saw #1 can still page through the overlay.
    assert_pages(&journal, 1, 2049);
    release.send(()).unwrap();
    drain(&journal);
    assert_pages(&journal, gap.next_after, 2049);
}

#[test]
fn completing_the_write_during_a_read_cannot_bridge_a_stale_page() {
    let (mut journal, log) = attached();
    publish(&mut journal, 3);
    drain(&journal);
    let release = pause_writer(&log);
    publish(&mut journal, 2050);
    let prefix = journal.history(0, 100).unwrap();
    assert_eq!(prefix.next_after, 3);
    assert_eq!(prefix.records.len(), 3);
    let journal = Arc::new(journal);
    drain_after_snapshot(&journal, &log, release);
    let gap = journal.history(prefix.next_after, 100).unwrap();
    assert_eq!(gap.next_after, 3);
    assert!(gap.records.is_empty());
    assert!(gap.recorder.unwrap().pending_bytes > 0);
    assert_pages(&journal, gap.next_after, 2053);
}

#[test]
fn a_finished_failure_is_not_a_pending_gap_even_with_more_writes_in_flight() {
    let (mut journal, log) = attached();
    log.fail_command_once.store(true, Ordering::SeqCst);
    journal.record(vec![command_received()]);
    drain(&journal);
    let release = pause_writer(&log);
    publish(&mut journal, 2048);
    let page = journal.history(0, 1).unwrap();
    // A previous failure must not license skipping the next, still pending, event.
    publish(&mut journal, 1);
    let gap = journal.history(1, 1).unwrap();
    release.send(()).unwrap();
    assert!(gap.records.is_empty());
    assert_eq!(gap.next_after, 1);
    drain(&journal);
    assert_pages(&journal, 1, 2050);
    assert_eq!(page.next_after, 2);
    assert_eq!(page.records[0].sequence, 2);
    let health = page.recorder.unwrap();
    assert!(health.degraded);
    assert_eq!(health.failed_events, 1);
}

fn drain_after_snapshot(journal: &Arc<KernelJournal>, log: &FaultLog, release: mpsc::Sender<()>) {
    let reading = Arc::downgrade(journal);
    *log.after_page_read.lock().unwrap() = Some(Box::new(move || {
        release.send(()).unwrap();
        drain(&reading.upgrade().unwrap());
    }));
}

#[test]
fn failed_oversized_batch_exposes_either_a_retry_or_the_retained_records() {
    let (mut journal, log) = attached();
    log.fail_command_once.store(true, Ordering::SeqCst);
    let release = pause_writer(&log);
    let mut batch = vec![command_received()];
    batch.extend((0..2048).map(|_| turn_end()));
    journal.record(batch);
    let journal = Arc::new(journal);
    drain_after_snapshot(&journal, &log, release);
    let pending = journal.history(0, 1).unwrap();
    assert_eq!(pending.next_after, 0);
    assert!(pending.records.is_empty());
    assert!(pending.recorder.unwrap().pending_bytes > 0);

    let failed = journal.history(pending.next_after, 1).unwrap();
    assert_eq!(failed.next_after, 2);
    assert_eq!(failed.records[0].sequence, 2);
    let health = failed.recorder.unwrap();
    assert_eq!(health.pending_bytes, 0);
    assert!(health.degraded);
    assert_eq!(health.failed_events, 2049);
}

#[test]
fn discarded_prefix_does_not_block_the_next_backlog() {
    let (mut journal, log) = attached();
    journal.set_pending_limit_for_test(1);
    let first = pause_writer(&log);
    publish(&mut journal, 1);
    journal.record(vec![turn_end(); 2048]);
    first.send(()).unwrap();
    drain(&journal);

    let next = pause_writer(&log);
    publish(&mut journal, 1);
    let page = journal.history(1, 1).unwrap();
    next.send(()).unwrap();
    assert_eq!(page.next_after, 3);
    assert_eq!(page.records[0].sequence, 3);
    assert_eq!(page.recorder.unwrap().dropped_events, 2048);
}

#[test]
fn trimmed_and_unknown_rows_keep_their_store_cursor_before_a_pending_gap() {
    let log = Arc::new(FaultLog {
        unsupported_sequence: Some(3),
        ..Default::default()
    });
    let mut journal = KernelJournal::default();
    journal.attach(log.clone(), "/workspace", 0);
    publish(&mut journal, 4);
    drain(&journal);
    log.records.lock().unwrap().drain(..2);
    let release = pause_writer(&log);
    publish(&mut journal, 2049);
    let unknown = journal.history(0, 1).unwrap();
    assert!(unknown.records.is_empty());
    assert_eq!(unknown.next_after, 3);
    let visible = journal.history(unknown.next_after, 100).unwrap();
    assert_eq!(visible.next_after, 4);
    assert_eq!(visible.records.len(), 1);
    let gap = journal.history(visible.next_after, 100).unwrap();
    assert_eq!(gap.next_after, 4);
    assert!(gap.records.is_empty());
    release.send(()).unwrap();
    drain(&journal);
    assert_pages(&journal, gap.next_after, 2053);
}

#[test]
fn history_preserves_the_host_wakeup_for_pending_writes() {
    let (mut runtime, _) = super::recording_runtime_for_test();
    let waker = runtime.host_waker();
    let (mut journal, log) = attached();
    let release = pause_writer(&log);
    journal.record(vec![turn_end(); 2049]);
    assert!(!journal.has_written(1, &waker));
    assert_eq!(journal.history(0, 1).unwrap().next_after, 0);
    release.send(()).unwrap();
    runtime
        .core
        .runtime
        .wait_pending_input(Duration::from_secs(5));
    assert_eq!(
        waker.last_wait_reason(),
        Some(crate::core::runtime::MailboxWaitReason::Wake)
    );
}
