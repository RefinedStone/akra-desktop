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
            limit: None,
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
    let host = service(&journal);
    let mut cmd = json!({"action":"confirmProcesses","id":goal.id,"revision":goal.revision});
    assert!(host.control(&mut driver, &cmd, expired + 1).is_err());
    cmd["confirmed"] = json!(true);
    driver.observed.as_mut().unwrap().running = true;
    assert!(host.control(&mut driver, &cmd, expired + 2).is_err());
    driver.observed.as_mut().unwrap().running = false;
    driver.room_backend = Some("other".into());
    assert!(host.control(&mut driver, &cmd, expired + 3).is_err());
    driver.room_backend = None;
    host.control(&mut driver, &cmd, expired + 4).unwrap();
    let g = item(&journal);
    assert_eq!(g.phase, Phase::Verify);
    assert_eq!(g.last, request);
    assert!(!g.process_unconfirmed);
    assert_eq!(g.index, 0);
    assert_eq!(driver.sends.len(), 2);
}

#[test]
fn goal_delayed_exit_after_page_completion_recovers_without_replaying() {
    let j = Journal::default();
    let mut d = Driver::default();
    ready(&j, &mut d);
    let host = service(&j);
    host.control(
        &mut d,
        &json!({"action":"auto","id":"one","revision":item(&j).revision,"enabled":true}),
        10,
    )
    .unwrap();
    host.tick(&mut d, 12).unwrap();
    d.observed = Some(Activity {
        available: true,
        calls: 1,
        running: true,
        account_match: AccountMatch::Match,
        room_match: Some(true),
        observed_at: 13,
        marker_observed_at: Some(13),
        ..Default::default()
    });
    report(&mut d, "T1", "done", "ready");
    host.tick(&mut d, 13).unwrap();
    assert_eq!(item(&j).phase, Phase::Uncertain);
    let a = d.observed.as_mut().unwrap();
    a.running = false;
    a.terminal = true;
    host.tick(&mut d, 90_000).unwrap();
    host.tick(&mut d, 90_001).unwrap();
    assert_eq!(item(&j).index, 1);
    assert_eq!(d.sends.len(), 2);
}

/// Two used resumes, a used handoff and a lost conversation at once (#3735).
#[test]
fn exhausted_chat_recovery_keeps_the_running_execution_and_collects_its_end() {
    for failed in [false, true] {
        let journal = Journal::default();
        let mut driver = Driver::default();
        ready(&journal, &mut driver);
        service(&journal).tick(&mut driver, 12).unwrap();
        let request = item(&journal).active;
        let mut book = journal.load().unwrap();
        (book.goals[0].resumes, book.goals[0].handoff_used) = (2, true);
        journal.save(&mut book).unwrap();
        driver.host_evidence = HostEvidence::Active;
        let mut activity = Activity {
            account_match: AccountMatch::Match,
            room_match: Some(false),
            delivery: Some(Delivery::Observed),
            ..Activity::default()
        };
        let mut look = |driver: &mut Driver, now: i64, room: Option<bool>| {
            (activity.observed_at, activity.marker_observed_at) = (now, Some(now));
            activity.room_match = room;
            driver.observed = Some(activity.clone());
            // Each look is a new service, as after a restart.
            service(&journal).tick(driver, now).unwrap();
            // A second window reads the same goal without another check.
            let before = item(&journal);
            let read = service(&journal)
                .control(driver, &json!({"action":"list"}), now)
                .unwrap();
            assert_eq!(read["goals"][0]["revision"], before.revision);
            assert_eq!(item(&journal), before);
            before
        };
        for now in [13, 60_000, 120_000] {
            let goal = look(&mut driver, now, Some(false));
            assert_eq!(goal.recovery.unwrap().state, RecoveryState::TargetMismatch);
            assert_eq!(goal.host_evidence, HostEvidence::Active);
            assert!(goal.process_unconfirmed);
            assert_eq!(goal.active, request);
        }
        // The process ended, but the page still shows another conversation.
        driver.host_evidence = HostEvidence::Settled;
        let goal = look(&mut driver, 180_000, Some(false));
        assert_eq!(goal.host_evidence, HostEvidence::Settled);
        assert_eq!((goal.active, goal.index), (request.clone(), 0));

        // The original conversation is back. Only its own report settles the step.
        let (status, checkpoint) = if failed {
            ("blocked", "partial")
        } else {
            ("done", "ready")
        };
        report(&mut driver, "T1", status, checkpoint);
        let goal = look(&mut driver, 240_000, Some(true));
        assert_eq!(goal.last, request);
        assert_eq!(goal.index, usize::from(!failed));
        assert_eq!(goal.phase == Phase::Blocked, failed);
        assert_eq!(driver.sends.len(), 2, "nothing is sent again");
    }
}

/// The host still runs the command when the regular checks are used up (#3735).
#[test]
fn a_running_execution_stays_visible_after_its_checks_are_used_up() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    service(&journal).tick(&mut driver, 12).unwrap();
    let request = item(&journal).active;
    let mut book = journal.load().unwrap();
    book.goals[0].probes = PROBE_LIMIT - 2;
    journal.save(&mut book).unwrap();
    driver.host_evidence = HostEvidence::Active;
    let mut now = 13;
    for (probes, wait) in [
        (PROBE_LIMIT - 1, 60_000),
        (PROBE_LIMIT, 600_000),
        (PROBE_LIMIT + 1, 600_000),
    ] {
        service(&journal).tick(&mut driver, now).unwrap();
        let goal = item(&journal);
        assert_eq!((goal.probes, goal.phase), (probes, Phase::Running));
        let status = goal.recovery.unwrap();
        assert_eq!(status.state, RecoveryState::ToolsActive);
        assert_eq!(status.next_action, RecoveryAction::Observe);
        assert_eq!(status.next_check_at, Some(now + wait));
        assert_eq!(goal.probe_after, Some(now + wait));
        assert_eq!(goal.active, request);
        now += wait;
    }
    // The end is found before the slow check is due.
    driver.host_evidence = HostEvidence::Settled;
    report(&mut driver, "T1", "done", "ready");
    service(&journal).tick(&mut driver, now - 1).unwrap();
    let goal = item(&journal);
    assert_eq!((goal.last, goal.index, goal.probes), (request, 1, 0));
    assert_eq!(driver.sends.len(), 2);
}

/// A stop during the slow checks starts no other work (#3735).
#[test]
fn a_stop_after_the_checks_are_used_up_starts_nothing() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let mut book = journal.load().unwrap();
    book.goals[0].auto = true;
    journal.save(&mut book).unwrap();
    service(&journal).tick(&mut driver, 12).unwrap();
    driver.host_evidence = HostEvidence::Unknown;
    driver.observed = Some(Activity {
        phase: Some(PagePhase::Disconnected),
        ..Activity::default()
    });
    for index in 1..=20 {
        let now = index * 61_000;
        driver.observed.as_mut().unwrap().observed_at = now;
        service(&journal).tick(&mut driver, now).unwrap();
    }
    assert!(item(&journal).probes_spent());
    action(&service(&journal), &mut driver, &journal, "stop");
    for now in [1_300_000, 1_900_000, 2_500_000] {
        service(&journal).tick(&mut driver, now).unwrap();
        assert!(matches!(
            item(&journal).phase,
            Phase::Stopping | Phase::Uncertain | Phase::Stopped
        ));
    }
    assert_eq!(item(&journal).index, 0);
    assert_eq!(driver.sends.len(), 2);
}

mod policy_contract;
mod replay;

/// A new process reads the stored text, not the value in memory.
fn restart(journal: &Journal) -> GoalService {
    let mut book = journal.0.lock().unwrap();
    for goal in &mut book.goals {
        *goal = serde_json::from_str(&serde_json::to_string(goal).unwrap()).unwrap();
    }
    drop(book);
    service(journal)
}

#[test]
fn a_refused_plan_is_asked_for_once_when_the_process_stops_around_the_record() {
    let mut cycle = proposed_tasks();
    cycle[0]["dependsOn"] = json!(["T3"]);
    let mut outside = proposed_tasks();
    outside[0]["acceptanceCriteria"] = json!(["changes-only:../other"]);
    for refused in [
        cycle.to_string(),
        outside.to_string(),
        "계획입니다".to_owned(),
    ] {
        for cut in [Cut::BeforeCommit, Cut::AfterCommit] {
            let j = Journal::default();
            let mut d = Driver::default();
            let plan =
                json!({"action":"plan","threadId":"t","requestId":"one","goal":"test","auto":true});
            service(&j).control(&mut d, &plan, 1).unwrap();
            service(&j).tick(&mut d, 2).unwrap();
            d.answer = Some(refused.clone());
            cut_tick(&j, &mut d, 3, cut);
            assert_eq!(d.sends.len(), 1);
            assert_eq!(
                item(&j).plan_refusal.is_some(),
                matches!(cut, Cut::AfterCommit)
            );
            for now in 4..6 {
                if d.sends.len() == 1 {
                    restart(&j).tick(&mut d, now).unwrap();
                }
            }
            assert_eq!(d.sends.len(), 2);
            let reason = item(&j).plan_refusal.unwrap();
            assert!(d.sends[1].1.contains(&format!("이유: {reason}")));
            d.answer = Some(refused.clone());
            for now in 6..9 {
                restart(&j).tick(&mut d, now).unwrap();
            }
            assert_eq!((item(&j).phase, d.sends.len()), (Phase::Review, 2));
        }
    }
}

#[test]
fn a_person_reviews_the_first_refused_plan_of_a_manual_goal() {
    let mut cycle = proposed_tasks();
    cycle[0]["dependsOn"] = json!(["T3"]);
    let j = Journal::default();
    let mut d = Driver::default();
    let plan = json!({"action":"plan","threadId":"t","requestId":"one","goal":"test"});
    service(&j).control(&mut d, &plan, 1).unwrap();
    for now in 2..6 {
        restart(&j).tick(&mut d, now).unwrap();
        d.answer = Some(cycle.to_string());
    }
    assert_eq!((item(&j).phase, d.sends.len()), (Phase::Review, 1));
    assert_eq!(item(&j).plan_refusal, None);
}
