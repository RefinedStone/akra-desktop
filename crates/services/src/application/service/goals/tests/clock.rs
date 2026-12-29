//! The goal host on a paused clock (#3928). Time moves only when every task waits.
use super::*;
use crate::application::port::inbound::goal_host_port::{GoalHostPort, GoalRequest};
use crate::application::port::outbound::goal_port::{
    GoalAdmission, GoalBackend, GoalBackendPort, GoalExecutionPort, GoalOwner,
};
use crate::application::service::goal_host::GoalHost;
use futures_util::future::BoxFuture;
use std::sync::MutexGuard;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::time::Instant;

struct Page {
    driver: Mutex<Driver>,
    wake: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    looks: AtomicUsize,
}

impl GoalExecutionPort for Page {
    fn attached(&self) -> bool {
        self.looks.fetch_add(1, Ordering::SeqCst);
        true
    }
    fn on_change(&self, wake: Box<dyn Fn() + Send + Sync>) {
        *self.wake.lock().unwrap() = Some(wake);
    }
    fn executor(&self, _: Option<GoalOwner>) -> Box<dyn GoalExecutorPort + '_> {
        Box::new(Held(self.driver.lock().unwrap()))
    }
    fn admission<'a>(&'a self, _: &'a str) -> BoxFuture<'a, GoalAdmission> {
        unreachable!("these goals are already planned")
    }
}

struct Held<'a>(MutexGuard<'a, Driver>);

impl GoalBackendPort for Held<'_> {
    fn goal_backend(&self) -> GoalBackend {
        self.0.goal_backend()
    }
}

impl GoalExecutorPort for Held<'_> {
    fn room(&self, thread: &str) -> Result<Room> {
        self.0.room(thread)
    }
    fn submit(&mut self, room: &Room, key: &str, text: &str, planning: bool) -> Result<()> {
        self.0.submit(room, key, text, planning)
    }
    fn sample(&self, thread: &str, key: &str, now: i64) -> Sample {
        self.0.sample(thread, key, now)
    }
    fn host_evidence(&self, intent: &ExecutionIntent) -> HostEvidence {
        self.0.host_evidence(intent)
    }
    fn stop(&mut self, thread: &str, key: &str) -> Result<()> {
        self.0.stop(thread, key)
    }
    fn transfer(&mut self, _: &str, _: &str) -> Result<()> {
        unreachable!("these goals keep their room")
    }
}

/// An approved plan of three steps, before its first send.
fn approved() -> (Journal, Arc<Page>, Arc<GoalHost>) {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let page = Arc::new(Page {
        driver: Mutex::new(driver),
        wake: Mutex::default(),
        looks: AtomicUsize::new(0),
    });
    let host = GoalHost::new(Arc::new(service(&journal)), page.clone());
    (journal, page, host)
}

async fn sends(page: &Page, count: usize) -> Duration {
    let start = Instant::now();
    while page.driver.lock().unwrap().sends.len() < count {
        assert!(start.elapsed() < Duration::from_secs(120), "no send");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    start.elapsed()
}

#[tokio::test(start_paused = true)]
async fn the_next_step_starts_when_the_answer_ends_not_at_the_next_period() {
    let (journal, page, host) = approved();
    host.start();
    sends(&page, 2).await;
    report(&mut page.driver.lock().unwrap(), "T1", "done", "ready");
    page.wake.lock().unwrap().as_ref().unwrap()();
    let wait = sends(&page, 3).await;
    assert!(wait < Duration::from_secs(1), "waited {wait:?}");
    assert_eq!(item(&journal).index, 1);
}

#[tokio::test(start_paused = true)]
async fn the_end_of_an_answer_does_not_wait_for_the_retry_deadline() {
    let (journal, page, host) = approved();
    host.start();
    sends(&page, 2).await;
    page.driver.lock().unwrap().host_evidence = HostEvidence::Active;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(item(&journal).probe_after.is_some(), "a command runs");
    // Deadlines use the wall clock, which does not move here: this one is not due in the test.
    {
        let mut driver = page.driver.lock().unwrap();
        driver.host_evidence = HostEvidence::Settled;
        report(&mut driver, "T1", "done", "ready");
    }
    page.wake.lock().unwrap().as_ref().unwrap()();
    let wait = sends(&page, 3).await;
    assert!(wait < Duration::from_secs(1), "waited {wait:?}");
    assert_eq!(item(&journal).index, 1);
}

#[tokio::test(start_paused = true)]
async fn a_lost_end_of_turn_is_found_by_the_observation_period() {
    let (_, page, host) = approved();
    host.start();
    sends(&page, 2).await;
    report(&mut page.driver.lock().unwrap(), "T1", "done", "ready");
    let wait = sends(&page, 3).await;
    assert!(wait <= Duration::from_secs(3), "waited {wait:?}");
}

#[tokio::test(start_paused = true)]
async fn a_goal_that_waits_for_a_person_is_not_polled_but_a_request_wakes_the_host() {
    let (journal, page, host) = approved();
    let paused = json!({"action":"pause","id":"one","revision":item(&journal).revision});
    let control = |params| {
        host.clone()
            .request(GoalRequest::parse("goal/control", params).unwrap())
    };
    control(paused).await.unwrap();
    host.start();
    page.looks.store(0, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(300)).await;
    let looks = page.looks.load(Ordering::SeqCst);
    assert!(looks <= 12, "{looks} looks in five minutes");

    let resume = json!({"action":"resume","id":"one","revision":item(&journal).revision});
    control(resume).await.unwrap();
    let wait = sends(&page, 2).await;
    assert!(wait < Duration::from_secs(1), "waited {wait:?}");
}

#[tokio::test(start_paused = true)]
async fn a_change_without_a_wake_up_is_found_in_the_safety_period() {
    let (journal, page, host) = approved();
    let queued = journal.load().unwrap();
    let mut paused = queued.clone();
    paused.goals[0].phase = Phase::Paused;
    journal.save(&mut paused).unwrap();
    host.start();
    tokio::time::sleep(Duration::from_secs(5)).await;
    paused.goals = queued.goals;
    journal.save(&mut paused).unwrap();
    let wait = sends(&page, 2).await;
    assert!(wait > Duration::from_secs(2) && wait <= Duration::from_secs(30));
}

#[test]
fn a_look_before_the_next_probe_does_not_use_the_budget() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    driver.host_evidence = HostEvidence::Active;
    host.tick(&mut driver, 13).unwrap();
    let probed = item(&journal);
    let next = probed.probe_after.expect("a deadline");
    assert_eq!(probed.probes, 1);
    // The answer goes on while its commands end and start.
    for now in 14..24 {
        driver.host_evidence = match now % 2 {
            0 => HostEvidence::Settled,
            _ => HostEvidence::Active,
        };
        let wait = host.advance(&mut driver, now).unwrap().wait.unwrap();
        assert!(wait >= Duration::from_secs(1), "waited {wait:?}");
    }
    assert_eq!(item(&journal), probed);
    host.advance(&mut driver, next).unwrap();
    assert_eq!(item(&journal).probes, 2);
}

#[test]
fn a_used_up_budget_still_collects_the_end_of_the_same_request() {
    let journal = Journal::default();
    let mut driver = Driver::default();
    ready(&journal, &mut driver);
    let host = service(&journal);
    host.tick(&mut driver, 12).unwrap();
    let mut book = journal.load().unwrap();
    book.goals[0].reconnects = RECONNECT_LIMIT;
    // A journal before #3735 stored this value and never looked again.
    book.goals[0].probe_after = Some(i64::MAX);
    journal.save(&mut book).unwrap();
    driver.host_evidence = HostEvidence::Unknown;
    driver.lost = true;
    let wait = host.advance(&mut driver, 13).unwrap().wait.unwrap();
    assert_eq!(wait, Duration::from_secs(30));
    let held = item(&journal);
    assert_eq!(held.probe_after, Some(600_013));
    host.advance(&mut driver, 14).unwrap();
    assert_eq!(item(&journal), held, "an early look keeps only an end");

    driver.lost = false;
    driver.host_evidence = HostEvidence::Settled;
    report(&mut driver, "T1", "done", "ready");
    host.tick(&mut driver, 15).unwrap();
    let goal = item(&journal);
    assert_eq!((goal.index, goal.probes, goal.reconnects), (1, 0, 0));
    assert_eq!(driver.sends.len(), 2, "the ended request is not sent again");
}

#[test]
fn only_a_goal_that_can_still_move_without_an_event_is_looked_at_often() {
    let journal = Journal::default();
    ready(&journal, &mut Driver::default());
    let look = |change: &dyn Fn(&mut Goal)| {
        let mut book = journal.load().unwrap();
        let goal = &mut book.goals[0];
        (goal.auto, goal.coordinate, goal.last) = (true, true, Some("turn".into()));
        goal.awaiting_decision = true;
        goal.report = Some(r#"{"question":"Expand scope?","needsUser":true}"#.into());
        change(goal);
        pace::next_look(&book, 20)
    };
    let (often, rarely) = (Duration::from_secs(2), Duration::from_secs(30));

    // The processes of the answer can end at any time, also when a person has to decide after that.
    let unconfirmed = look(&|goal| {
        goal.phase = Phase::Verify;
        goal.process_unconfirmed = true;
    });
    assert_eq!(unconfirmed, often);
    // The coordinator can answer a question, but not one that only a person can decide.
    let person = look(&|goal| goal.phase = Phase::Blocked);
    assert_eq!(person, rarely);
    let coordinator = look(&|goal| {
        goal.phase = Phase::Blocked;
        goal.report = Some(r#"{"question":"Which test?"}"#.into());
    });
    assert_eq!(coordinator, often);
}
