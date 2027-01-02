//! The delegation host on a paused clock. Time moves only when every task waits.
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::future::BoxFuture;

use super::*;
use crate::application::port::outbound::agent_backend_port::{
    BackendHealth, Dispatch, Observation,
};
use crate::application::port::outbound::delegation_store_port::{
    DelegationUsageProjection, SubmissionContext, UnsentCancel,
};
use crate::domain::delegation::policy::{OPENAI_TEXT, Route};
use crate::domain::delegation::usage::UsageChange;
use crate::domain::delegation::{ChatSession, Delegation, DelegationListFilter, MyTurn};

/// These jobs reach no backend and write nothing.
struct NoBackend;

impl AgentBackendPort for NoBackend {
    fn health(&self) -> BoxFuture<'_, BackendHealth> {
        unreachable!()
    }
    fn dispatch<'a>(&'a self, _: Dispatch<'a>) -> BoxFuture<'a, Result<Observation>> {
        unreachable!()
    }
    fn observe<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Observation>> {
        unreachable!()
    }
    fn collect<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String>> {
        unreachable!()
    }
    fn stop<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<()>> {
        unreachable!()
    }
}

#[derive(Default)]
struct CountedLedger {
    job: Mutex<Option<fn() -> Job>>,
    reads: AtomicUsize,
}

impl CountedLedger {
    async fn reads_in(&self, seconds: u64) -> usize {
        self.reads.store(0, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        self.reads.load(Ordering::SeqCst)
    }
}

impl DelegationStorePort for CountedLedger {
    fn active(&self) -> Result<Vec<Job>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.job.lock().unwrap().iter().map(|job| job()).collect())
    }
    fn submit_task_session(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: Result<Route>,
        _: ChatSession,
        _: SubmissionContext<'_>,
    ) -> Result<Delegation> {
        unreachable!()
    }
    fn task_usage(&self, _: &str) -> Result<DelegationUsageProjection> {
        unreachable!()
    }
    fn find(&self, _: &str) -> Result<Option<Delegation>> {
        unreachable!()
    }
    fn result(&self, _: &str) -> Result<Option<String>> {
        unreachable!()
    }
    fn list_filtered(&self, _: &DelegationListFilter) -> Result<Vec<Delegation>> {
        unreachable!()
    }
    fn revision(&self) -> Result<i64> {
        unreachable!()
    }
    fn detail(&self, _: &str) -> Result<Option<Delegation>> {
        unreachable!()
    }
    fn my_turn(&self) -> Result<Vec<MyTurn>> {
        unreachable!()
    }
    fn update(&self, _: &Delegation, _: &mut Delegation, _: Option<&str>, _: bool) -> Result<bool> {
        unreachable!()
    }
    fn cancel(&self, _: &str) -> Result<Option<Delegation>> {
        unreachable!()
    }
    fn cancel_unsent(&self, _: &str) -> Result<Option<UnsentCancel>> {
        unreachable!()
    }
    fn take_stop(&self, _: &str) -> Result<bool> {
        unreachable!()
    }
    fn running(&self, _: &str, _: &str) -> Result<u32> {
        unimplemented!()
    }
    fn circuit_until(&self, _: &str) -> Result<Option<i64>> {
        unreachable!()
    }
    fn record_dot_usage(&self, _: &str, _: &str, _: UsageChange, _: i64) -> Result<()> {
        unreachable!()
    }
    fn issue_callback_capability(&self, _: &str) -> Result<Option<String>> {
        unreachable!()
    }
    fn checkpoint(&self, _: &str, _: &str, _: &str) -> Result<Option<Delegation>> {
        unreachable!()
    }
    fn report(&self, _: &str, _: &str, _: &str) -> Result<Option<Delegation>> {
        unreachable!()
    }
    fn retry(&self, _: &str, _: &str) -> Result<Option<Delegation>> {
        unreachable!()
    }
}

/// It waits for a person after an account change: nothing to send, but its deadline is far away.
fn waiting_job() -> Job {
    let view = serde_json::json!({
        "id": "job", "caller": "test", "state": "awaiting_human", "delivery": "not_sent",
        "phase": "blocked", "reason": null, "conversation_url": null, "outcome_unknown": false,
        "created_at": now_millis(), "updated_at": now_millis(), "deadline": now_millis() + 86_400_000,
        "session": ChatSession::Continue {
            chat_url: "https://chatgpt.com/c/00000000-0000-0000-0000-000000000001".into(),
        },
    });
    Job {
        view: serde_json::from_value(view).unwrap(),
        instruction: String::new(),
        stop_pending: false,
        route: Route::default(),
        account_digest: None,
    }
}

fn watcher_job() -> Job {
    let mut job = waiting_job();
    job.route.requires_defensive_isolation = true;
    job.route.backends[0].kind = OPENAI_TEXT.into();
    job
}

fn tracked() -> (Arc<CountedLedger>, Arc<DelegationHost>) {
    let host = DelegationHost::new(DelegationHostBackends {
        chat: Arc::new(NoBackend),
        codex: Arc::new(NoBackend),
        dot: None,
        read_account: Arc::new(|| None),
        issue_review_profile: TextDispatchProfile {
            developer_instructions: "",
            accepts_reply: |_| true,
        },
    });
    let ledger = Arc::new(CountedLedger::default());
    host.clone()
        .track("/runtime".into(), ledger.clone(), "/workspace".into());
    (ledger, host)
}

#[tokio::test(start_paused = true)]
async fn a_ledger_without_open_jobs_is_not_polled_but_a_request_wakes_the_host() {
    let (ledger, host) = tracked();
    // The end does not fall on a safety period.
    let reads = ledger.reads_in(310).await;
    assert!(
        (1..=11).contains(&reads),
        "{reads} reads in five idle minutes"
    );
    host.wake(Path::new("/other"));
    assert_eq!(ledger.reads_in(1).await, 0);
    host.wake(Path::new("/runtime"));
    assert_eq!(ledger.reads_in(1).await, 1);
}

#[tokio::test(start_paused = true)]
async fn an_open_job_is_observed_but_a_watcher_job_waits_for_its_deadline() {
    let (ledger, host) = tracked();
    for (job, expected) in [(waiting_job as fn() -> Job, 28..=31), (watcher_job, 1..=3)] {
        *ledger.job.lock().unwrap() = Some(job);
        host.wake(Path::new("/runtime"));
        let reads = ledger.reads_in(60).await;
        assert!(expected.contains(&reads), "{reads} reads in a minute");
    }
    assert!(host.has_pending_work());
}

#[tokio::test(start_paused = true)]
async fn a_dropped_host_stops_its_clock() {
    let (ledger, host) = tracked();
    ledger.reads_in(1).await;
    drop(host);
    assert_eq!(ledger.reads_in(120).await, 0);
}
