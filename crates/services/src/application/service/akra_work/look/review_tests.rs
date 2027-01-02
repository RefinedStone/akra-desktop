use super::*;

#[test]
fn unread_second_proven_pull_cannot_permanently_choose_the_first() {
    let f = Fixture::new();
    for number in [42, 43] {
        f.pull(number, GithubRequiredCheckStatus::Passed);
    }
    f.dots.reply("#42 #43", Some("m-0"));
    f.github.missing.lock().unwrap().insert(43);
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert!(f.attempt().linked.is_none());
    f.github.missing.lock().unwrap().clear();
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert!(f.attempt().linked.is_none());
}

#[test]
fn failed_second_room_page_cannot_hide_another_reply_and_choose_first() {
    let f = Fixture::new();
    for number in [42, 43] {
        f.pull(number, GithubRequiredCheckStatus::Passed);
    }
    f.dots.reply("#42", Some("m-0"));
    f.dots.reply("#43", Some("m-0"));
    f.dots.page_size.store(1, Ordering::SeqCst);
    *f.dots.fail_after.lock().unwrap() = Some("m-1".into());
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert!(f.attempt().linked.is_none());
    *f.dots.fail_after.lock().unwrap() = None;
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert!(f.attempt().linked.is_none());
}

#[test]
fn direct_reply_and_linked_pr_are_not_starved_by_more_than_one_hundred_candidates() {
    let f = Fixture::new();
    for number in 42..=142 {
        f.pull(number, GithubRequiredCheckStatus::Passed);
    }
    f.dots.reply("#142", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(f.attempt().linked.unwrap().pull.number, 142);
    assert_eq!(f.look().result, ReceiptResult::Done);
    // Only the PR that the reply names, once in each look.
    assert_eq!(f.github.reads.load(Ordering::SeqCst), 2);
}

/// A shared repository and a shared room: the PRs and the turns are of other work.
#[test]
fn pulls_that_no_evidence_names_are_not_read_in_detail() {
    let f = Fixture::new();
    for number in 1..=26 {
        f.pull(number, GithubRequiredCheckStatus::Passed);
    }
    for (index, pull) in f.github.pulls.lock().unwrap().iter_mut().enumerate() {
        pull.state = match index {
            0..10 => GithubPrMergeState::Merged,
            10..20 => GithubPrMergeState::Closed,
            _ => GithubPrMergeState::Open,
        };
    }
    let candidates = || {
        let candidates = f.attempt().candidates;
        let numbers = candidates.iter().map(|it| it.pull.number);
        numbers.collect::<Vec<_>>()
    };
    let reads = || f.github.reads.load(Ordering::SeqCst);
    for _ in 0..40 {
        assert_eq!(f.wake(LookWake::Idle).result, ReceiptResult::Unlinked);
    }
    assert_eq!(candidates(), [21, 22, 23, 24, 25, 26]);
    assert_eq!(reads(), 0);

    // A listing that stops early does not take back what it did not reach.
    f.github.incomplete.store(true, Ordering::SeqCst);
    f.github.unlisted.lock().unwrap().extend(1..=25);
    assert_eq!(f.wake(LookWake::Idle).result, ReceiptResult::Uncertain);
    assert_eq!(candidates(), [26, 21, 22, 23, 24, 25]);
    assert_eq!(reads(), 0);

    f.github.incomplete.store(false, Ordering::SeqCst);
    f.github.unlisted.lock().unwrap().clear();
    f.own_pull(27);
    assert_eq!(f.wake(LookWake::Idle).result, ReceiptResult::Done);
    assert_eq!(f.attempt().linked.unwrap().pull.number, 27);
    assert_eq!(reads(), 1);
}

#[test]
fn legacy_pc_fallback_is_recovered_or_unknown_never_provider_time() {
    for invalid_time in [false, true] {
        let f = Fixture::new();
        {
            let mut data = f.store.data.lock().unwrap();
            let sent = data.attempts[0].throw.as_mut().unwrap().messages[0]
                .sent
                .as_mut()
                .unwrap();
            sent.at = START - 120_000;
            sent.service_time = false;
        }
        if invalid_time {
            f.dots.messages.lock().unwrap()[0].created_at = "invalid".into();
        }
        f.pull(42, GithubRequiredCheckStatus::Passed);
        f.github.pulls.lock().unwrap()[0].pull_request.opened_at =
            DateTime::from_timestamp_millis(START - 60_000).unwrap();
        f.dots.reply("#42", Some("m-0"));
        let receipt = f.look();
        assert_ne!(receipt.result, ReceiptResult::Done);
        assert!(f.attempt().linked.is_none());
        if invalid_time {
            assert_eq!(receipt.result, ReceiptResult::Uncertain);
        } else {
            assert!(
                f.attempt().throw.unwrap().messages[0]
                    .sent
                    .as_ref()
                    .unwrap()
                    .service_time
            );
        }
    }
}

#[test]
fn absent_send_timestamp_uses_room_provider_time_or_stays_unsettled() {
    for invalid in [false, true] {
        let f = Fixture::configured(true, invalid);
        let sent = f.attempt().throw.unwrap().messages[0].sent.clone();
        if invalid {
            assert!(!sent.unwrap().service_time);
            assert_eq!(f.look().result, ReceiptResult::Uncertain);
        } else {
            assert!(sent.unwrap().service_time);
        }
        assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn a_revision_edit_after_receipt_prevents_the_old_attempt_nudge() {
    let f = Fixture::new();
    f.store.edit_after_receipt.store(true, Ordering::SeqCst);
    assert_eq!(f.look().result, ReceiptResult::Quiet);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    assert_eq!(f.attempt().throw.unwrap().messages.len(), 1);
}

#[test]
fn non_pr_foreign_links_do_not_donate_markdown_labels() {
    for kind in ["issues", "discussions", "compare"] {
        let f = Fixture::new();
        f.pull(42, GithubRequiredCheckStatus::Passed);
        f.dots.reply(
            &format!("[Issue #42](https://github.com/other/repo/{kind}/42)"),
            Some("m-0"),
        );
        assert_eq!(f.look().result, ReceiptResult::Unlinked);
        assert!(f.attempt().linked.is_none());
    }
}

#[test]
fn later_contradictory_reply_keeps_link_but_never_reports_done_or_switches() {
    let f = Fixture::new();
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Done);
    f.pull(43, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#43", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert_eq!(f.attempt().linked.unwrap().pull.number, 42);
    assert_eq!(f.attempt().candidates.len(), 2);
    f.github.pulls.lock().unwrap()[0].state = GithubPrMergeState::Closed;
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert_eq!(f.attempt().linked.unwrap().pull.number, 42);
}

#[test]
fn unlisted_direct_evidence_does_not_hide_a_skipped_listing_entry() {
    let f = Fixture::new();
    for number in 1..=101 {
        f.pull(number, GithubRequiredCheckStatus::Passed);
    }
    {
        let mut pulls = f.github.pulls.lock().unwrap();
        for pull in pulls
            .iter_mut()
            .filter(|pull| (2..=100).contains(&pull.pull_request.number))
        {
            pull.pull_request.base_branch = "other".into();
        }
        pulls[100].pull_request.opened_at = DateTime::from_timestamp_millis(START - 1).unwrap();
    }
    f.github.unlisted.lock().unwrap().insert(101);
    f.dots.reply("#101", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Unlinked);
    assert!(f.attempt().linked.is_none());
    assert_eq!(f.attempt().candidates[0].pull.number, 1);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[test]
fn unresolved_followup_preserves_cursor_until_reply_provenance_is_recovered() {
    let f = Fixture::new();
    f.dots.omit_send_time.store(true, Ordering::SeqCst);
    f.dots.invalid_room_time.store(true, Ordering::SeqCst);
    assert_eq!(f.look().result, ReceiptResult::Quiet); // durable once-only nudge m-1
    assert!(
        !f.attempt().throw.unwrap().messages[1]
            .sent
            .as_ref()
            .unwrap()
            .service_time
    );
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-1"));
    let cursor = f.attempt().observation.unwrap().after_message;
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert_eq!(f.attempt().observation.unwrap().after_message, cursor);
    f.dots.messages.lock().unwrap()[1].created_at = timestamp(START + 5 * 60_000);
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(f.attempt().linked.unwrap().pull.number, 42);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
}

#[test]
fn recovery_cursors_and_page_count_are_bounded_before_observation() {
    for cycle in [false, true] {
        let f = Fixture::new();
        assert_eq!(f.look().result, ReceiptResult::Quiet);
        f.store.data.lock().unwrap().attempts[0]
            .throw
            .as_mut()
            .unwrap()
            .messages[1]
            .sent = None;
        f.dots.recovery_cycle.store(cycle, Ordering::SeqCst);
        f.dots.recovery_pages.store(!cycle, Ordering::SeqCst);
        let before = f.dots.reads.load(Ordering::SeqCst);
        assert_eq!(f.look().result, ReceiptResult::Uncertain);
        let reads = f.dots.reads.load(Ordering::SeqCst) - before;
        assert_eq!(reads, if cycle { 3 } else { 100 });
        assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    }
}

#[test]
fn fast_pc_legacy_recovery_never_anchors_after_itself_or_a_later_attempt() {
    let f = Fixture::new();
    {
        let mut data = f.store.data.lock().unwrap();
        let original = &mut data.attempts[0];
        original.started_at = START + 120_000;
        original.throw.as_mut().unwrap().messages[0]
            .sent
            .as_mut()
            .unwrap()
            .service_time = false;
        let mut later = original.clone();
        later.id = "later-attempt".into();
        later.started_at += 60_000;
        let sent = later.throw.as_mut().unwrap().messages[0]
            .sent
            .as_mut()
            .unwrap();
        sent.service_time = true;
        sent.at = START + 60_000;
        sent.message_id = "not-before-original".into();
        data.attempts.push(later);
    }
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert!(
        f.attempt().throw.unwrap().messages[0]
            .sent
            .as_ref()
            .unwrap()
            .service_time
    );
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[test]
fn a_direct_reply_with_unknown_provider_context_blocks_an_arbitrary_link() {
    for unknown in [0, 1] {
        let f = Fixture::new();
        for number in [42, 43] {
            f.pull(number, GithubRequiredCheckStatus::Passed);
        }
        f.dots.reply("#42 #43", Some("m-0"));
        if unknown == 0 {
            f.github.pulls.lock().unwrap()[1]
                .pull_request
                .head_repository_id = None;
        } else {
            f.github.pulls.lock().unwrap()[1].draft = None;
        }
        assert_eq!(f.look().result, ReceiptResult::Uncertain);
        assert!(f.attempt().linked.is_none());
        f.github.pulls.lock().unwrap()[1]
            .pull_request
            .head_repository_id = Some("repo-sample-1".into());
        f.github.pulls.lock().unwrap()[1].draft = Some(false);
        assert_eq!(f.look().result, ReceiptResult::Unlinked);
        assert!(f.attempt().linked.is_none());
    }
}

#[test]
fn a_refused_nudge_does_not_hide_the_confirmed_first_reply() {
    let f = Fixture::new();
    f.dots.refuse_next.store(true, Ordering::SeqCst);
    assert_eq!(f.look().result, ReceiptResult::Quiet);
    assert!(f.attempt().throw.unwrap().messages[1].not_sent);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[test]
fn uncertain_nudge_does_not_erase_first_reply_proof() {
    let f = Fixture::new();
    f.dots.omit_send_time.store(true, Ordering::SeqCst);
    f.dots.invalid_room_time.store(true, Ordering::SeqCst);
    assert_eq!(f.look().result, ReceiptResult::Quiet);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Done);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
}

#[test]
fn first_unknown_request_with_ambiguous_recent_messages_never_becomes_proven() {
    let f = Fixture::new();
    {
        let mut data = f.store.data.lock().unwrap();
        data.attempts[0].throw.as_mut().unwrap().messages[0].sent = None;
        data.attempts[0].state = AttemptState::Sending;
    }
    {
        let mut messages = f.dots.messages.lock().unwrap();
        let mut duplicate = messages[0].clone();
        duplicate.id = "duplicate".into();
        messages.push(duplicate);
    }
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(f.look().result, ReceiptResult::Uncertain);
    assert!(f.attempt().throw.unwrap().messages[0].sent.is_none());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[test]
fn a_revision_edit_after_nudge_reservation_refuses_dispatch() {
    let f = Fixture::new();
    f.store.edit_after_reservation.store(true, Ordering::SeqCst);
    assert_eq!(f.look().result, ReceiptResult::Quiet);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    assert!(f.attempt().throw.unwrap().messages[1].not_sent);
}

#[test]
fn completed_turn_generation_is_durable_and_compared_only_to_provider_time() {
    let f = Fixture::new();
    let service = f.service();
    let run = |at| {
        service
            .look("work", "attempt", REPO, LookWake::Completed(at))
            .unwrap()
    };
    assert!(run(START - 1).is_none());
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    assert_eq!(run(START).unwrap().result, ReceiptResult::Done);
    assert!(run(START).is_none());
    assert_eq!(f.attempt().observation.unwrap().completed_turn, Some(START));
}

#[test]
fn restart_recovers_the_nudge_intent_written_with_the_last_receipt() {
    let f = Fixture::new();
    f.advance(46 * 60_000);
    f.store.crash_after_receipt.store(true, Ordering::SeqCst);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.look())).is_err());
    let saved = f.attempt().observation.unwrap();
    assert_eq!(saved.deadlines_seen, 3);
    assert!(saved.pending_nudge.is_some());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    let restart = f.service();
    assert!(restart.nudge("work", "attempt").unwrap());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert!(f.attempt().observation.unwrap().pending_nudge.is_none());
    assert!(!f.service().nudge("work", "attempt").unwrap());
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
}

#[test]
fn a_restart_after_nudge_reservation_never_dispatches_the_uncertain_key() {
    let f = Fixture::new();
    f.advance(46 * 60_000);
    f.store
        .crash_after_reservation
        .store(true, Ordering::SeqCst);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.look())).is_err());
    assert!(f.attempt().observation.unwrap().pending_nudge.is_some());
    assert_eq!(f.attempt().throw.unwrap().messages.len(), 2);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    assert!(f.service().nudge("work", "attempt").unwrap());
    assert!(!f.service().nudge("work", "attempt").unwrap());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[test]
fn restart_gap_for_another_unsettled_throw_keeps_one_durable_nudge_deadline() {
    let f = Fixture::new();
    f.advance(46 * 60_000);
    {
        let mut data = f.store.data.lock().unwrap();
        let mut other = data.attempts[0].clone();
        other.id = "other".into();
        other.work_id = "other-work".into();
        other.throw.as_mut().unwrap().messages[0].sent = None;
        data.attempts.push(other);
    }
    let service = f.service(); // Gateway reopens with an unresolved request: gap begins here.
    assert_eq!(
        service
            .look("work", "attempt", REPO, LookWake::Deadline)
            .unwrap()
            .unwrap()
            .result,
        ReceiptResult::Quiet
    );
    let observation = f.attempt().observation.unwrap();
    assert_eq!(observation.deadlines_seen, 3);
    assert_eq!(
        observation.pending_nudge.unwrap().ready_at,
        START + 47 * 60_000
    );
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    assert!(!service.nudge("work", "attempt").unwrap());
    f.advance(47 * 60_000);
    assert!(service.nudge("work", "attempt").unwrap());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert!(!f.service().nudge("work", "attempt").unwrap());
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
}

#[test]
fn a_reply_explicitly_addressed_to_another_throw_is_not_this_throws_answer() {
    let f = Fixture::new();
    f.dots.reply("끝났습니다", Some("other-throw-message"));
    assert_eq!(f.look().result, ReceiptResult::Quiet);
    assert!(!f.attempt().observation.unwrap().saw_dot_message);
}

pub(super) fn host_for_fixture(
    f: &Fixture,
) -> Arc<crate::application::service::akra_work::host::AkraWorkHost> {
    let now = f.now.clone();
    crate::application::service::akra_work::host::AkraWorkHost::new(
        f.store.clone(),
        f.thrower(),
        f.service(),
        Box::new(|_| unreachable!("stored repository is used")),
        Box::new(move || now.load(Ordering::SeqCst)),
        None,
    )
}

#[tokio::test]
async fn initial_transient_ledger_read_failure_retries_once_and_recovers_the_due_observation() {
    use std::time::Duration;
    let f = Fixture::new();
    f.store.data.lock().unwrap().work.project = REPO.into();
    f.advance(46 * 60_000);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    f.store.fail_works.store(true, Ordering::SeqCst);
    let host = host_for_fixture(&f);
    host.start_observing();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if f.attempt().state == AttemptState::Passed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
    assert!(f.store.works_reads.load(Ordering::SeqCst) >= 2);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn transient_snapshot_failure_retains_the_existing_room_watch() {
    use crate::application::port::outbound::dots_port::DotLiveState;
    use std::time::Duration;
    let f = Fixture::new();
    f.advance(2 * 60_000);
    f.store.data.lock().unwrap().work.project = REPO.into();
    let host = host_for_fixture(&f);
    host.start_observing();
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.dots.watches.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let before = f.store.works_reads.load(Ordering::SeqCst);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    f.store.fail_works.store(true, Ordering::SeqCst);
    let mut live = DotLiveState::connected("room");
    live.finished_turn_started_at = Some(START);
    let listener = f
        .dots
        .live_listener
        .lock()
        .unwrap()
        .as_ref()
        .and_then(std::sync::Weak::upgrade)
        .unwrap();
    listener(live);
    drop(listener);
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.attempt().state != AttemptState::Passed {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(f.store.works_reads.load(Ordering::SeqCst) >= before + 2);
    assert_eq!(f.dots.watches.load(Ordering::SeqCst), 1);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.store.data.lock().unwrap().receipts[0].result,
        ReceiptResult::Done
    );
}

/// The room is shared, so its events never end. A linked pull still changes and keeps the room.
#[tokio::test]
async fn a_throw_that_used_every_deadline_without_a_link_does_not_watch_the_room() {
    use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
    use std::time::Duration;
    for linked in [false, true] {
        let f = Fixture::new();
        f.store.data.lock().unwrap().work.project = REPO.into();
        if linked {
            f.own_pull(42);
            f.edit(42, |pull| {
                pull.head_sha = GithubCommitSha::new("b".repeat(40))
            });
        }
        f.advance(46 * 60_000);
        f.look();
        assert_eq!(f.attempt().linked.is_some(), linked);
        assert_eq!(f.attempt().observation.unwrap().deadlines_seen, 3);
        let host = host_for_fixture(&f);
        host.start_observing();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(f.dots.watches.load(Ordering::SeqCst), usize::from(linked));
        assert!(!host.has_pending_work());
    }
}

#[tokio::test]
async fn host_restart_dispatches_a_pending_intent_after_all_three_deadlines_are_consumed() {
    use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
    use std::time::Duration;
    let f = Fixture::new();
    f.store.data.lock().unwrap().work.project = REPO.into();
    f.advance(46 * 60_000);
    f.store.crash_after_receipt.store(true, Ordering::SeqCst);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.look())).is_err());
    let host = host_for_fixture(&f);
    assert!(host.has_pending_work());
    host.start_observing();
    tokio::time::timeout(Duration::from_secs(5), async {
        while host.has_pending_work() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
    assert!(f.attempt().observation.unwrap().pending_nudge.is_none());
}

#[test]
fn pre_reservation_stale_cas_keeps_the_final_question_and_retries_once() {
    let f = Fixture::new();
    f.advance(46 * 60_000);
    f.store.fail_nudge_reservations.store(1, Ordering::SeqCst);
    let service = f.service();
    let receipt = service
        .look("work", "attempt", REPO, LookWake::Deadline)
        .unwrap()
        .unwrap();
    assert_eq!(receipt.result, ReceiptResult::Quiet);
    assert_eq!(f.attempt().throw.unwrap().messages.len(), 1);
    let pending = f.attempt().observation.unwrap().pending_nudge.unwrap();
    assert_eq!(pending.storage_retries, 1);
    assert_eq!(pending.ready_at, START + 46 * 60_000 + 1000);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    assert!(!service.nudge("work", "attempt").unwrap());
    f.advance(46 * 60_000 + 1000);
    assert!(service.nudge("work", "attempt").unwrap());
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert!(f.attempt().observation.unwrap().pending_nudge.is_none());
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
}

#[test]
fn pending_restart_rechecks_new_reply_and_unknown_provider_before_asking() {
    for unreadable in [false, true] {
        let f = Fixture::new();
        f.advance(46 * 60_000);
        f.store.crash_after_receipt.store(true, Ordering::SeqCst);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.look())).is_err());
        f.pull(42, GithubRequiredCheckStatus::Passed);
        f.dots.reply("#42", Some("m-0"));
        if unreadable {
            f.github.missing.lock().unwrap().insert(42);
            // The question waits for a reading, but not without end.
            for _ in 0..MAX_UNREAD_LOOKS {
                assert!(f.service().nudge("work", "attempt").is_err());
                assert!(f.attempt().observation.unwrap().pending_nudge.is_some());
            }
        }
        assert!(f.service().nudge("work", "attempt").unwrap());
        assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
        assert!(f.attempt().observation.unwrap().pending_nudge.is_none());
        let data = f.store.data.lock().unwrap();
        assert_eq!(data.receipts.len(), 2);
        assert_eq!(
            data.receipts[1].result,
            if unreadable {
                ReceiptResult::Uncertain
            } else {
                ReceiptResult::Done
            }
        );
    }
}

#[tokio::test]
async fn host_retries_a_failed_pending_snapshot_without_ignoring_the_only_due_wake() {
    use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
    use std::time::Duration;
    let f = Fixture::new();
    f.advance(46 * 60_000);
    f.store.crash_after_receipt.store(true, Ordering::SeqCst);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.look())).is_err());
    f.store.fail_work_reads.store(1, Ordering::SeqCst);
    let host = host_for_fixture(&f);
    host.start_observing();
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.store.fail_work_reads.load(Ordering::SeqCst) != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // The in-process retry is a one-shot local clock deadline. Advance after the failed read.
    f.advance(46 * 60_000 + 1000);
    tokio::time::timeout(Duration::from_secs(5), async {
        while host.has_pending_work() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
    assert!(f.attempt().observation.unwrap().pending_nudge.is_none());
}

#[tokio::test]
async fn persistent_pending_snapshot_failure_pauses_only_the_local_wake_and_keeps_recovery_intent()
{
    use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
    use std::time::Duration;
    let f = Fixture::new();
    f.advance(46 * 60_000);
    f.store.crash_after_receipt.store(true, Ordering::SeqCst);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.look())).is_err());
    f.store.fail_work_reads.store(4, Ordering::SeqCst);
    let host = host_for_fixture(&f);
    host.start_observing();
    for (remaining, elapsed) in [(3, 1000), (2, 3000), (1, 7000)] {
        tokio::time::timeout(Duration::from_secs(6), async {
            while f.store.fail_work_reads.load(Ordering::SeqCst) > remaining {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        f.advance(46 * 60_000 + elapsed);
    }
    tokio::time::timeout(Duration::from_secs(6), async {
        while host.has_pending_work() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.store.fail_work_reads.load(Ordering::SeqCst), 0);
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
    assert!(f.attempt().observation.unwrap().pending_nudge.is_some());
    drop(host);
    let restart = host_for_fixture(&f);
    restart.start_observing();
    tokio::time::timeout(Duration::from_secs(5), async {
        while restart.has_pending_work() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 2);
    assert!(f.attempt().observation.unwrap().pending_nudge.is_none());
}

#[tokio::test]
async fn final_deadline_stale_receipt_save_retries_without_losing_the_due_observation() {
    use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
    use std::time::Duration;
    let f = Fixture::new();
    f.advance(46 * 60_000);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    f.store.stale.store(true, Ordering::SeqCst);
    let host = host_for_fixture(&f);
    host.start_observing();
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.store.stale.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(f.store.data.lock().unwrap().receipts.is_empty());
    assert!(host.has_pending_work());
    f.advance(46 * 60_000 + 1000);
    tokio::time::timeout(Duration::from_secs(5), async {
        while host.has_pending_work() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.attempt().observation.unwrap().deadlines_seen, 3);
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
    assert_eq!(
        f.store.data.lock().unwrap().receipts[0].result,
        ReceiptResult::Done
    );
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn exhausted_five_minute_retry_does_not_mask_fifteen_or_forty_five_minute_wakes() {
    use crate::application::port::inbound::akra_work_host_port::AkraWorkHostPort;
    use std::time::{Duration, Instant};
    async fn until(predicate: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !predicate() {
            assert!(Instant::now() < end, "fixture timer did not fire");
            tokio::time::advance(Duration::from_millis(100)).await;
            tokio::task::yield_now().await;
        }
    }
    let f = Fixture::new();
    f.store.fail_receipt_saves.store(4, Ordering::SeqCst);
    let host = host_for_fixture(&f);
    host.start_observing();
    until(|| f.store.fail_receipt_saves.load(Ordering::SeqCst) == 3).await;
    for (remaining, elapsed) in [(2, 1000), (1, 3000), (0, 7000)] {
        f.advance(5 * 60_000 + elapsed);
        until(|| f.store.fail_receipt_saves.load(Ordering::SeqCst) == remaining).await;
    }
    assert!(f.store.data.lock().unwrap().receipts.is_empty());
    assert!(f.attempt().observation.is_none()); // no deadline was falsely consumed
    assert!(host.has_pending_work()); // the later 15/45-minute deadlines are still owed
    f.advance(15 * 60_000);
    f.pull(42, GithubRequiredCheckStatus::Passed);
    f.dots.reply("#42", Some("m-0"));
    tokio::time::advance(Duration::from_secs(600)).await;
    until(|| f.attempt().state == AttemptState::Passed).await;
    assert_eq!(f.attempt().observation.unwrap().deadlines_seen, 2);
    assert_eq!(f.store.data.lock().unwrap().receipts.len(), 1);
    assert_eq!(
        f.store.data.lock().unwrap().receipts[0].result,
        ReceiptResult::Done
    );
    assert_eq!(f.dots.sends.load(Ordering::SeqCst), 1);
}
