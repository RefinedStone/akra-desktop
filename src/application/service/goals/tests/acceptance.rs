use super::*;

#[derive(Clone, Copy)]
enum Cut {
    BeforeCommit,
    AfterCommit,
}

struct CutStore {
    journal: Journal,
    cut: Cut,
}

impl GoalStorePort for CutStore {
    fn load(&self) -> Result<Book> {
        self.journal.load()
    }

    fn save(&self, book: &mut Book) -> Result<()> {
        if matches!(self.cut, Cut::AfterCommit) {
            self.journal.save(book)?;
        }
        anyhow::bail!("injected journal interruption")
    }
}

fn cut_tick(journal: &Journal, driver: &mut Driver, now: i64, cut: Cut) {
    let interrupted = GoalService::new(
        Box::new(CutStore {
            journal: journal.clone(),
            cut,
        }),
        Box::new(Verifier),
    );
    assert_eq!(
        interrupted.tick(driver, now).unwrap_err().to_string(),
        "injected journal interruption"
    );
}

#[test]
fn plan40_acceptance_recovers_on_both_sides_of_intent_and_result_commit() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    cut_tick(&journal, &mut driver, 12, Cut::BeforeCommit);
    assert_eq!(item(&journal).phase, Phase::Queued);
    assert_eq!(driver.sends.len(), 1);

    service(&journal).tick(&mut driver, 13).unwrap();
    assert_eq!(driver.sends.len(), 2);
    let request = item(&journal).active;
    let key = request.as_deref().unwrap();
    let intent = service(&journal).active_execution("t", key).unwrap();
    assert_eq!(intent.task, "T1");
    assert!(service(&journal).active_execution("other", key).is_none());
    report(&mut driver, "T1", "done", "ready");
    cut_tick(&journal, &mut driver, 14, Cut::BeforeCommit);
    assert_eq!(item(&journal).active, request);
    assert_eq!(item(&journal).index, 0);
    assert_eq!(driver.sends.len(), 2);

    cut_tick(&journal, &mut driver, 15, Cut::AfterCommit);
    assert_eq!(item(&journal).index, 1);
    assert!(service(&journal).active_execution("t", key).is_none());
    assert_eq!(item(&journal).checkpoints, ["ready"]);
    assert_eq!(item(&journal).phase, Phase::Queued);
    assert_eq!(driver.sends.len(), 2);

    cut_tick(&journal, &mut driver, 16, Cut::AfterCommit);
    assert_eq!(item(&journal).phase, Phase::Running);
    assert_eq!(driver.sends.len(), 2);
    let next_intent = item(&journal).active;
    assert_ne!(next_intent, request);
    for now in [17, 60_000, 3_600_000] {
        service(&journal).tick(&mut driver, now).unwrap();
        let goal = item(&journal);
        assert_eq!(goal.active, next_intent);
        assert_eq!(goal.phase, Phase::Uncertain);
        assert_eq!(goal.recovery.unwrap().state, RecoveryState::DeliveryUnknown);
        assert_eq!(goal.index, 1);
        assert_eq!(driver.sends.len(), 2);
    }
}

#[test]
fn plan40_acceptance_approval_expiry_rate_limit_and_changed_identity_do_not_replay() {
    for (account, room) in [
        (AccountMatch::Mismatch, Some(true)),
        (AccountMatch::Match, Some(false)),
    ] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        service(&journal).tick(&mut driver, 12).unwrap();
        let request = item(&journal).active;

        let mut activity = Activity {
            observed_at: 13,
            marker_observed_at: Some(13),
            account_match: AccountMatch::Match,
            room_match: Some(true),
            approval: true,
            available: true,
            delivery: Some(Delivery::Observed),
            ..Activity::default()
        };
        driver.observed = Some(activity.clone());
        service(&journal).tick(&mut driver, 13).unwrap();
        assert_eq!(
            item(&journal).recovery.unwrap().state,
            RecoveryState::AwaitingApproval
        );

        let expired = 14 + PAGE_MAX_AGE_MS;
        service(&journal).tick(&mut driver, expired).unwrap();
        assert_eq!(
            item(&journal).recovery.unwrap().state,
            RecoveryState::AwaitingFreshObservation
        );

        activity.observed_at = expired + 1;
        activity.marker_observed_at = Some(expired + 1);
        activity.approval = false;
        activity.retry_at = Some(expired + 60_000);
        driver.observed = Some(activity.clone());
        service(&journal).tick(&mut driver, expired + 1).unwrap();
        let cooldown = item(&journal).recovery.unwrap();
        assert_eq!(cooldown.state, RecoveryState::RateLimited);
        assert_eq!(cooldown.next_check_at, activity.retry_at);

        let after = expired + 60_001;
        activity.observed_at = after;
        activity.marker_observed_at = Some(after);
        activity.account_match = account;
        activity.room_match = room;
        activity.progress_at = Some(after);
        driver.observed = Some(activity);
        report(&mut driver, "T1", "incomplete", "partial");
        service(&journal).tick(&mut driver, after).unwrap();
        let goal = item(&journal);
        assert_eq!(goal.recovery.unwrap().state, RecoveryState::TargetMismatch);
        assert_eq!(goal.phase, Phase::Uncertain);
        assert_eq!(goal.active, request);
        assert_eq!(goal.resumes, 0);
        assert_eq!(goal.index, 0);
        assert!(goal.answer_progress_at.is_none());
        assert_eq!(driver.sends.len(), 2);
    }
}

#[test]
fn plan40_acceptance_long_running_tools_hold_one_slot_after_observations_expire() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    service(&journal).tick(&mut driver, 12).unwrap();
    let request = item(&journal).active;
    let mut activity = Activity {
        observed_at: 13,
        marker_observed_at: Some(13),
        account_match: AccountMatch::Match,
        room_match: Some(true),
        available: true,
        calls: 1,
        running: true,
        tool_at: Some(13),
        tool_receipt: ToolReceipt {
            state: ToolReceiptState::LocalAdvisory,
            observed_at: Some(13),
            expires_at: Some(13 + 30 * 60_000),
        },
        delivery: Some(Delivery::Observed),
        ..Activity::default()
    };
    for now in [13, 60_000, 15 * 60_000, 30 * 60_000] {
        activity.observed_at = now;
        activity.marker_observed_at = Some(now);
        driver.observed = Some(activity.clone());
        let host = service(&journal);
        host.tick(&mut driver, now).unwrap();
        assert_eq!(
            item(&journal).recovery.unwrap().state,
            RecoveryState::ToolsActive
        );
        for _ in 0..3 {
            let read = host
                .control(&mut driver, &json!({"action": "list"}), now)
                .unwrap();
            assert_eq!(read["goals"][0]["index"], 0);
        }
        assert_eq!(driver.sends.len(), 2);
    }
    let expired = 14 + 30 * 60_000;
    activity.observed_at = expired;
    activity.marker_observed_at = Some(expired);
    activity.available = false;
    activity.running = false;
    activity.tool_receipt.state = ToolReceiptState::Expired;
    driver.observed = Some(activity);
    report(&mut driver, "T1", "done", "ready");
    service(&journal).tick(&mut driver, expired).unwrap();
    let goal = item(&journal);
    assert_eq!(goal.phase, Phase::Uncertain);
    assert_eq!(goal.tool_receipt.state, ToolReceiptState::Expired);
    assert!(goal.process_unconfirmed);
    assert_eq!(goal.active, request);
    assert_eq!(goal.index, 0);
    assert_eq!(driver.sends.len(), 2);
}

mod replay;
