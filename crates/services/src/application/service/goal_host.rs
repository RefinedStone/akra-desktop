//! The one owner of every goal in this Akra home (#3927): the clock, the goal requests and the order of sends.
//! The backend runs turns and answers questions. It never moves a goal.
use super::goals::GoalService;
use super::host_clock;
use crate::application::port::goal_protocol::VERSION;
use crate::application::port::inbound::goal_host_port::{
    GoalCommand, GoalHostPort, GoalPlan, GoalRequest, GoalRequestError,
};
use crate::application::port::outbound::goal_port::{GoalExecutionPort, GoalOwner};
use crate::domain::goal::GoalReadiness;
use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, watch};

/// The journal did not answer, or another writer was first.
const RETRY: Duration = Duration::from_secs(2);

pub struct GoalHost {
    service: Arc<GoalService>,
    execution: Arc<dyn GoalExecutionPort>,
    /// One change at a time. The backend asks `GoalTurnGuardPort` while it holds its own lock, so that port
    /// must never wait for this one.
    writer: Mutex<()>,
    /// A goal request changed the journal, or the backend changed.
    wake: Arc<Notify>,
    /// The clients read the goals again. A client that is slow gets one signal for many changes.
    changes: watch::Sender<()>,
}

impl GoalHost {
    pub fn new(service: Arc<GoalService>, execution: Arc<dyn GoalExecutionPort>) -> Arc<Self> {
        Arc::new(Self {
            service,
            execution,
            writer: Mutex::new(()),
            wake: Arc::default(),
            changes: watch::Sender::default(),
        })
    }

    /// Starts the clock on the current runtime. It stops when the host is dropped.
    pub fn start(self: &Arc<Self>) {
        let changed = self.wake.clone();
        self.execution
            .on_change(Box::new(move || changed.notify_one()));
        host_clock::run(Arc::downgrade(self), self.wake.clone(), |host| async move {
            tokio::task::spawn_blocking(move || host.step())
                .await
                .unwrap_or(RETRY)
        });
    }

    /// Reconciles the existing requests before it reserves another turn. Returns how long the next step can wait.
    pub fn step(&self) -> Duration {
        let next = if self.execution.attached() {
            let _writer = self.writer();
            let mut executor = self.execution.executor(None);
            self.service
                .advance(executor.as_mut(), now_millis())
                .and_then(|step| {
                    if step.changed {
                        self.changes.send_replace(());
                    }
                    step.wait
                })
        } else {
            self.service.next_look(now_millis())
        };
        next.unwrap_or_else(|_| {
            tracing::warn!("goal reconciliation deferred");
            RETRY
        })
    }

    fn writer(&self) -> MutexGuard<'_, ()> {
        // The journal is saved in whole books, so a panic leaves the last saved one.
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn control(
        &self,
        command: GoalCommand,
        owner: Option<GoalOwner>,
    ) -> Result<Value, GoalRequestError> {
        // Reading does not wait for a slow verification.
        let changes = !matches!(command, GoalCommand::List);
        let _writer = changes.then(|| self.writer());
        let mut executor = self.execution.executor(owner);
        let result = self
            .service
            .execute(executor.as_mut(), command, now_millis())
            .map_err(refused)?;
        if changes {
            self.wake.notify_one();
            self.changes.send_replace(());
        }
        Ok(result)
    }

    async fn admit(&self, thread: &str) -> Result<Value, GoalRequestError> {
        let readiness = self.execution.admission(thread).await.readiness;
        Ok(json!({ "state": readiness }))
    }

    async fn plan(self: Arc<Self>, plan: GoalPlan) -> Result<Value, GoalRequestError> {
        let admission = self.execution.admission(&plan.thread_id).await;
        if admission.readiness != GoalReadiness::Ready {
            let state = json!(admission.readiness);
            return Err(refused(format!("goal dispatch refused: {state}")));
        }
        let owner = admission
            .owner
            .ok_or_else(|| refused("web_host_unavailable"))?;
        blocking(move || self.control(GoalCommand::Plan(plan), Some(owner))).await
    }
}

impl GoalHostPort for GoalHost {
    fn request(
        self: Arc<Self>,
        request: GoalRequest,
    ) -> BoxFuture<'static, Result<Value, GoalRequestError>> {
        Box::pin(async move {
            match request {
                GoalRequest::Capabilities => {
                    let backend = self.execution.executor(None).goal_backend().id;
                    Ok(
                        json!({ "version": VERSION, "backendId": backend, "announcesChanges": true,
                            "verifiedGoals": true }),
                    )
                }
                GoalRequest::Readiness(thread) => self.admit(&thread).await,
                GoalRequest::Plan(plan) => self.plan(plan).await,
                GoalRequest::Control(command) => {
                    blocking(move || self.control(command, None)).await
                }
                GoalRequest::Publish(publication) => {
                    blocking(move || self.service.publish(publication).map_err(refused)).await
                }
            }
        })
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        Box::pin(stream::unfold(
            self.changes.subscribe(),
            |mut changes| async move { Some((changes.changed().await.ok()?, changes)) },
        ))
    }

    fn has_pending_work(&self) -> bool {
        self.service.has_pending_work()
    }
}

fn refused(reason: impl std::fmt::Display) -> GoalRequestError {
    GoalRequestError::Refused(reason.to_string())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, GoalRequestError> + Send + 'static,
) -> Result<T, GoalRequestError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(refused("the goal request stopped")))
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
