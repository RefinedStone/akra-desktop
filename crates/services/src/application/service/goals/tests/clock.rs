//! The goal host on a paused clock (#3928). Time moves only when every task waits.
use super::*;
use crate::application::port::inbound::goal_host_port::GoalHostPort;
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
    let control = |params| host.clone().request("goal/control".into(), params);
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
fn a_wake_up_before_the_next_probe_does_not_use_the_budget() {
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
    // Ten turn ends in the same period, for example of other conversations.
    for now in 14..24 {
        let wait = host.advance(&mut driver, now).unwrap();
        assert!(wait >= Duration::from_secs(1), "waited {wait:?}");
    }
    assert_eq!(item(&journal).probes, 1);
    host.advance(&mut driver, next).unwrap();
    assert_eq!(item(&journal).probes, 2);
}
