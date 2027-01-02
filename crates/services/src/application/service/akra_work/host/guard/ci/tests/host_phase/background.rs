use super::*;
use std::{sync::mpsc::channel, time::Duration};

#[test]
fn queued_only_claims_are_bounded_and_do_not_spend_a_read() {
    let w = work();
    let original = adopted(&w);
    let ledger = Ledger::new(&w, &original, None);
    let workers = Arc::new(CiWorkers::default());
    let first = workers.claim(&w.id).unwrap();
    assert!(workers.busy());
    assert!(workers.claim(&w.id).is_none());
    let second = workers.claim("other").unwrap();
    assert!(workers.claim("third").is_none());
    assert_eq!(ledger.state.lock().unwrap().writes, 0);
    assert_eq!(ledger.watches().unwrap(), vec![original]);
    drop(second);
    let third = workers.claim("third").unwrap();
    drop(first);
    assert!(workers.busy());
    drop(third);
    assert!(!workers.busy());
}

#[test]
fn a_blocked_provider_does_not_hold_the_list_or_other_work_gate_and_revoke_wins() {
    let w = work();
    let original = adopted(&w);
    let ledger = Ledger::new(&w, &original, None);
    let mut other = work();
    other.id = "other".into();
    let mut other_row = adopted(&other);
    assert_eq!(
        read(&other, &mut other_row, NOW, Some(snapshot('a', 1, true))),
        "healthy"
    );
    let other_ledger = Ledger::new(&other, &other_row, None);
    let gate = Mutex::new(());
    let workers = Arc::new(CiWorkers::default());
    let permit = workers.claim(&w.id).unwrap();
    std::thread::scope(|scope| {
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let gate = &gate;
        let ledger = &ledger;
        let w = &w;
        let worker = scope.spawn(move || {
            let mut row = original;
            let read = CiRead {
                ledger,
                store: ledger,
                fresh: &|| ledger.fresh(),
                now: &|| ledger.now(),
                gate,
            };
            let notified = std::cell::Cell::new(false);
            let result = read.poll(
                w,
                &mut row,
                || notified.set(true),
                |_, _| {
                    assert!(notified.get());
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(Some(pending('b', 2, 3)))
                },
            );
            // The claim is held until the actual provider returns.
            drop(permit);
            result
        });
        let entered = entered_rx.recv_timeout(Duration::from_secs(5));
        if entered.is_err() {
            let _ = release_tx.send(());
            panic!("provider did not receive reserved read");
        }
        let single_flight = (0..100).all(|_| workers.claim(&w.id).is_none());
        let second = workers.claim(&other.id);
        let bounded = second.is_some() && workers.claim("third").is_none();
        drop(second);
        let busy = workers.busy();

        let (done_tx, done_rx) = channel();
        let other = &other;
        let other_row = &other_row;
        let other_ledger = &other_ledger;
        let lister = scope.spawn(move || {
            // Same scanner lock and cached projection used by the host.
            // Revoke writes the current reservation without waiting on provider I/O.
            let _turn = gate.lock().unwrap();
            let current = ledger.watches().unwrap().pop().unwrap();
            let cache = CiRead {
                ledger,
                store: ledger,
                fresh: &|| ledger.fresh(),
                now: &|| ledger.now(),
                gate,
            };
            let shown = cache.cached(w, &current).unwrap();
            assert_eq!(shown["status"], "unknown");
            assert_eq!(shown["ci"]["currentRun"], Value::Null);
            assert_eq!(ledger.state.lock().unwrap().writes, 1);
            let other_read = CiRead {
                ledger: other_ledger,
                store: other_ledger,
                fresh: &|| other_ledger.fresh(),
                now: &|| other_ledger.now(),
                gate,
            };
            let other_work = other_ledger.work(&other.id).unwrap().unwrap();
            assert_eq!(
                other_read.cached(&other_work, other_row).unwrap()["status"],
                "healthy"
            );
            assert_eq!(other_ledger.state.lock().unwrap().writes, 0);
            ledger.set_watch(w, current.version, None, false).unwrap();
            done_tx.send(()).unwrap();
        });
        let result = done_rx.recv_timeout(Duration::from_secs(5));
        // Always release the blocked provider before asserting, so a lock
        // regression reports a failed test rather than hanging the suite.
        let _ = release_tx.send(());
        let observed = worker.join().unwrap();
        lister.join().unwrap();
        assert!(
            result.is_ok(),
            "list/other work/revoke were blocked by CI provider"
        );
        assert!(single_flight && bounded && busy);
        assert!(observed.is_err(), "late result survived revocation");
        assert!(!workers.busy());
        assert!(ledger.watches().unwrap().is_empty());
        assert_eq!(ledger.state.lock().unwrap().writes, 2);
    });
}

#[test]
fn final_cas_rejects_changes_that_win_after_the_last_authority_reread() {
    let w = work();
    let original = adopted(&w);
    for race in [Race::Revoke, Race::Work, Race::Watch] {
        let mut row = original.clone();
        let ledger = Ledger::new(&w, &row, None);
        ledger.state.lock().unwrap().before_publish = Some(race);
        let read = CiRead {
            ledger: &ledger,
            store: &ledger,
            fresh: &|| ledger.fresh(),
            now: &|| ledger.now(),
            gate: &Mutex::new(()),
        };
        let mut calls = 0;
        assert!(
            read.poll(
                &w,
                &mut row,
                || {},
                |_, _| {
                    calls += 1;
                    Ok(Some(pending('b', 2, 3)))
                }
            )
            .is_err()
        );
        assert_eq!(calls, 1);
        let state = ledger.state.lock().unwrap();
        assert_eq!(state.writes, 2);
        if let Some(stored) = state.row.as_ref() {
            assert!(stored.ci.as_ref().unwrap().current.is_none());
            assert!(stored.ci.as_ref().unwrap().attempts.is_empty());
        } else {
            assert_eq!(race, Race::Revoke);
        }
    }
}

#[test]
fn stale_cache_never_fetches_and_queued_expired_or_replaced_work_is_not_charged() {
    let w = work();
    let mut original = adopted(&w);
    assert_eq!(
        read(&w, &mut original, NOW, Some(snapshot('a', 1, true))),
        "healthy"
    );
    let ledger = Ledger::new(&w, &original, None);
    let gate = Mutex::new(());
    let cache = CiRead {
        ledger: &ledger,
        store: &ledger,
        fresh: &|| ledger.fresh(),
        now: &|| ledger.now(),
        gate: &gate,
    };
    ledger.clock.store(NOW + POLL, Ordering::SeqCst);
    let shown = cache.cached(&w, &original).unwrap();
    assert_eq!(shown["status"], "unknown");
    assert_eq!(shown["ci"]["currentRun"], Value::Null);
    assert_eq!(shown["commit"], Value::Null);
    assert_eq!(ledger.state.lock().unwrap().writes, 0);

    for race in [
        Race::Watch,
        Race::Work,
        Race::Lock,
        Race::Expire,
        Race::Revoke,
    ] {
        let mut row = original.clone();
        let ledger = Ledger::new(&w, &row, None);
        ledger.clock.store(NOW + POLL, Ordering::SeqCst);
        ledger.alter(&mut ledger.state.lock().unwrap(), race);
        let worker = CiRead {
            ledger: &ledger,
            store: &ledger,
            fresh: &|| ledger.fresh(),
            now: &|| ledger.now(),
            gate: &gate,
        };
        assert!(
            worker
                .poll(
                    &w,
                    &mut row,
                    || {},
                    |_, _| panic!("stale queued job reached provider")
                )
                .is_err()
        );
        let state = ledger.state.lock().unwrap();
        assert_eq!(state.writes, 0);
        if let Some(stored) = state.row.as_ref() {
            assert_eq!(
                stored.ci.as_ref().unwrap().reads_left,
                original.ci.as_ref().unwrap().reads_left
            );
        }
    }
}

#[test]
fn abandoned_fetch_keeps_the_charge_unknown_on_restart() {
    let w = work();
    let mut original = adopted(&w);
    assert_eq!(
        read(&w, &mut original, NOW, Some(snapshot('a', 1, true))),
        "healthy"
    );
    let ledger = Ledger::new(&w, &original, None);
    ledger.clock.store(NOW + POLL, Ordering::SeqCst);
    let mut row = original.clone();
    let worker = CiRead {
        ledger: &ledger,
        store: &ledger,
        fresh: &|| ledger.fresh(),
        now: &|| ledger.now(),
        gate: &Mutex::new(()),
    };
    assert!(
        worker
            .poll(
                &w,
                &mut row,
                || {},
                |_, _| anyhow::bail!("worker disappeared")
            )
            .is_err()
    );
    let durable = ledger.watches().unwrap().pop().unwrap();
    let reopened: Row = serde_json::from_value(serde_json::to_value(&durable).unwrap()).unwrap();
    assert_eq!(
        reopened.ci.as_ref().unwrap().reads_left + 1,
        original.ci.as_ref().unwrap().reads_left
    );
    assert_eq!(
        card(&w, &reopened, NOW + POLL).unwrap()["status"],
        "unknown"
    );
    assert!(!poll_due(&w, &reopened, NOW + POLL + 1));
    assert!(poll_due(&w, &reopened, NOW + 2 * POLL));
}

#[test]
fn recheck_while_provider_is_active_queues_one_new_read_without_duplicate_charge() {
    let w = work();
    let original = adopted(&w);
    let ledger = Ledger::new(&w, &original, None);
    let gate = Mutex::new(());
    let workers = Arc::new(CiWorkers::default());
    let lease = workers.claim(&w.id).unwrap();
    let mut row = original.clone();
    let worker = CiRead {
        ledger: &ledger,
        store: &ledger,
        fresh: &|| ledger.fresh(),
        now: &|| ledger.now(),
        gate: &gate,
    };
    let mut calls = 0;
    assert!(
        worker
            .poll(
                &w,
                &mut row,
                || {},
                |_, _| {
                    calls += 1;
                    // Same persisted action as watch_request, while the first read is in flight.
                    let mut recheck = ledger.watches().unwrap().pop().unwrap();
                    let version = recheck.version;
                    act(&w, &mut recheck, Action::Recheck, NOW).unwrap();
                    recheck.version += 1;
                    ledger
                        .set_watch(&w, version, Some(&recheck), false)
                        .unwrap();
                    assert!(workers.claim(&w.id).is_none());
                    assert_eq!(
                        recheck.ci.as_ref().unwrap().reads_left + 1,
                        original.ci.as_ref().unwrap().reads_left
                    );
                    assert_eq!(worker.cached(&w, &recheck).unwrap()["status"], "unknown");
                    Ok(Some(pending('b', 2, 3)))
                }
            )
            .is_err()
    );
    assert_eq!(calls, 1);
    let mut due = ledger.watches().unwrap().pop().unwrap();
    assert!(due.ci.as_ref().unwrap().attempts.is_empty());
    assert_eq!(due.checked_at, 0);
    drop(lease);
    let next = workers.claim(&w.id).unwrap();
    assert!(workers.claim(&w.id).is_none());
    worker
        .poll(
            &w,
            &mut due,
            || {},
            |_, _| {
                calls += 1;
                Ok(Some(attempt('b', 2, 3, true)))
            },
        )
        .unwrap();
    drop(next);
    assert_eq!(calls, 2);
    assert_eq!(
        due.ci.as_ref().unwrap().reads_left + 2,
        original.ci.as_ref().unwrap().reads_left
    );
    assert_eq!(worker.cached(&w, &due).unwrap()["status"], "healthy");
    assert!(!workers.busy());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actual_blocking_dispatch_keeps_lease_until_provider_returns() {
    let workers = Arc::new(CiWorkers::default());
    let (entered_tx, entered_rx) = channel();
    let (release_tx, release_rx) = channel();
    let (done_tx, done_rx) = channel();
    let submitting = workers.clone();
    // Both the real scanner and the watch request submit from spawn_blocking.
    let submitted = tokio::task::spawn_blocking(move || {
        submitting.dispatch(
            "one",
            move || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            },
            move || {
                done_tx.send(()).unwrap();
            },
        )
    })
    .await
    .unwrap();
    let entered = entered_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    let busy = workers.busy();
    let duplicate = workers.dispatch("one", || panic!("duplicate worker"), || {});
    let second = workers.claim("two");
    let over_limit = workers.dispatch("three", || panic!("over limit"), || {});
    let done_early = done_rx.try_recv().is_ok();
    // Unconditionally release the blocking provider before checking assertions.
    let _ = release_tx.send(());
    drop(second);
    let finished = done_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    assert!(submitted && entered && busy && finished);
    assert!(!duplicate && !over_limit && !done_early);
    assert!(!workers.busy());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn panicking_provider_releases_lease_and_wakes_a_waiting_read_exactly_once() {
    use std::sync::atomic::AtomicUsize;
    let workers = Arc::new(CiWorkers::default());
    let gate = Arc::new(Mutex::new(()));
    let first_work = work();
    let first_row = adopted(&first_work);
    let first_ledger = Arc::new(Ledger::new(&first_work, &first_row, None));
    let mut third_work = work();
    third_work.id = "third".into();
    let third_row = adopted(&third_work);
    let third_ledger = Arc::new(Ledger::new(&third_work, &third_row, None));
    let initial_reads = first_row.ci.as_ref().unwrap().reads_left;
    let first_count = Arc::new(AtomicUsize::new(0));
    let (wake, mut waiting) = tokio::sync::watch::channel(());
    let (first_entered_tx, first_entered_rx) = channel();
    let (panic_tx, panic_rx) = channel();
    let (second_entered_tx, second_entered_rx) = channel();
    let (second_release_tx, second_release_rx) = channel();
    let (second_done_tx, second_done_rx) = channel();
    let (third_entered_tx, third_entered_rx) = channel();
    let (third_release_tx, third_release_rx) = channel();
    let (third_done_tx, third_done_rx) = channel();

    let first = {
        let ledger = first_ledger.clone();
        let gate = gate.clone();
        let count = first_count.clone();
        let id = first_work.id.clone();
        workers.dispatch(
            &id,
            move || {
                let mut row = first_row;
                let read = CiRead {
                    ledger: ledger.as_ref(),
                    store: ledger.as_ref(),
                    fresh: &|| ledger.fresh(),
                    now: &|| ledger.now(),
                    gate: &gate,
                };
                let _ = read.poll(
                    &first_work,
                    &mut row,
                    || {},
                    |_, _| {
                        first_entered_tx.send(()).unwrap();
                        panic_rx.recv().unwrap();
                        panic!("fixture provider panic")
                    },
                );
            },
            move || {
                count.fetch_add(1, Ordering::SeqCst);
                wake.send_replace(());
            },
        )
    };
    let second = workers.dispatch(
        "second",
        move || {
            second_entered_tx.send(()).unwrap();
            second_release_rx.recv().unwrap();
        },
        move || {
            second_done_tx.send(()).unwrap();
        },
    );
    let first_started = first_entered_rx
        .recv_timeout(Duration::from_secs(5))
        .is_ok();
    let second_started = second_entered_rx
        .recv_timeout(Duration::from_secs(5))
        .is_ok();
    let deferred = !workers.dispatch("third", || panic!("third started without a lease"), || {});
    let before = third_ledger.state.lock().unwrap().writes;

    // Simulate the production scanner waiting on its change notification.
    // The third read must start after the panicking worker's completion wake,
    // without waiting for the other provider to return or a periodic scan.
    let waiter = {
        let workers = workers.clone();
        let ledger = third_ledger.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            waiting.changed().await.unwrap();
            workers.dispatch(
                "third",
                move || {
                    let mut row = third_row;
                    let read = CiRead {
                        ledger: ledger.as_ref(),
                        store: ledger.as_ref(),
                        fresh: &|| ledger.fresh(),
                        now: &|| ledger.now(),
                        gate: &gate,
                    };
                    read.poll(
                        &third_work,
                        &mut row,
                        || {},
                        |_, _| {
                            third_entered_tx.send(()).unwrap();
                            third_release_rx.recv().unwrap();
                            Ok(Some(snapshot('b', 2, true)))
                        },
                    )
                    .unwrap();
                },
                move || {
                    third_done_tx.send(()).unwrap();
                },
            )
        })
    };
    let _ = panic_tx.send(());
    let third_started = third_entered_rx
        .recv_timeout(Duration::from_secs(5))
        .is_ok();
    let no_duplicate = !workers.dispatch("third", || panic!("duplicate third"), || {});
    let overlap = workers.busy() && second_done_rx.try_recv().is_err();

    // Always unblock both providers so a failed regression cannot hang the test.
    let _ = third_release_tx.send(());
    let _ = second_release_tx.send(());
    if !third_started {
        waiter.abort();
    }
    let submitted = waiter.await.unwrap_or(false);
    let third_done = third_done_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    let second_done = second_done_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    assert!(
        first
            && second
            && first_started
            && second_started
            && deferred
            && third_started
            && submitted
            && no_duplicate
            && overlap
            && third_done
            && second_done
    );
    assert_eq!(before, 0);
    assert_eq!(first_count.load(Ordering::SeqCst), 1);
    let first = first_ledger.watches().unwrap().pop().unwrap();
    assert_eq!(first.ci.as_ref().unwrap().reads_left + 1, initial_reads);
    assert!(first.ci.as_ref().unwrap().current.is_none());
    assert!(first.ci.as_ref().unwrap().attempts.is_empty());
    let third = third_ledger.watches().unwrap().pop().unwrap();
    assert_eq!(third.ci.as_ref().unwrap().reads_left + 1, initial_reads);
    assert_eq!(third_ledger.state.lock().unwrap().writes, 2);
    assert!(!workers.busy());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completion_panic_after_worker_panic_releases_lease_and_both_payloads() {
    struct PanicPayload(&'static str, std::sync::mpsc::Sender<&'static str>);
    impl Drop for PanicPayload {
        fn drop(&mut self) {
            let _ = self.1.send(self.0);
        }
    }

    let workers = Arc::new(CiWorkers::default());
    let (done_tx, done_rx) = channel();
    let (payload_tx, payload_rx) = channel();
    let worker_payload = PanicPayload("worker", payload_tx.clone());
    let completion_payload = PanicPayload("completion", payload_tx);
    let submitted = workers.dispatch(
        "one",
        move || std::panic::panic_any(worker_payload),
        move || {
            done_tx.send(()).unwrap();
            std::panic::panic_any(completion_payload);
        },
    );
    assert!(submitted && done_rx.recv_timeout(Duration::from_secs(5)).is_ok());
    // Notification runs only after the original lease is released.
    let next = workers.claim("one").unwrap();
    drop(next);
    assert!(!workers.busy());
    // No payload is leaked to prevent nested unwind. Both destructors run.
    let dropped = std::collections::BTreeSet::from([
        payload_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        payload_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
    ]);
    assert_eq!(
        dropped,
        std::collections::BTreeSet::from(["worker", "completion"])
    );
}

#[test]
fn worker_and_notification_panics_are_caught_in_separate_scopes() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for (worker_panics, notification_panics, expected) in [
        (false, false, None),
        (true, false, Some("worker")),
        (false, true, Some("notification")),
        (true, true, Some("worker")),
    ] {
        let workers = Arc::new(CiWorkers::default());
        let lease = workers.claim("one").unwrap();
        let completed = std::cell::Cell::new(0);
        let result = catch_unwind(AssertUnwindSafe(|| {
            run_ci_worker(
                lease,
                || {
                    assert!(workers.busy());
                    if worker_panics {
                        std::panic::panic_any("worker");
                    }
                },
                || {
                    assert!(!workers.busy());
                    assert!(!std::thread::panicking());
                    completed.set(completed.get() + 1);
                    if notification_panics {
                        std::panic::panic_any("notification");
                    }
                },
            )
        }));
        assert_eq!(completed.get(), 1);
        assert!(!workers.busy());
        assert_eq!(
            result
                .err()
                .map(|panic| *panic.downcast::<&'static str>().unwrap()),
            expected
        );
    }
}
