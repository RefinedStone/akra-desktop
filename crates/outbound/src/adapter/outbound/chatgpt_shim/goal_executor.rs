//! This host as a goal backend (#3927). Every call takes the state lock once, so a slow goal operation never
//! blocks a conversation. The goal host decides; this file only passes its calls on.
use std::sync::MutexGuard;
use std::time::Duration;

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::host::ChatgptShimState;
use super::{ChatgptShimGatewayUpstream, lock, spawn_turns};
use crate::application::port::goal_protocol::CapacityChange;
use crate::application::port::outbound::goal_port::{
    GoalAdmission, GoalBackend, GoalBackendPort, GoalExecutionPort, GoalExecutorPort, GoalOwner,
};
use crate::domain::goal::{ExecutionIntent, GoalReadiness, HostEvidence, Room, Sample};

const ADMISSION_TIMEOUT: Duration = Duration::from_secs(8);

impl GoalExecutionPort for ChatgptShimGatewayUpstream {
    fn attached(&self) -> bool {
        lock(&self.state).attached()
    }

    fn on_change(&self, wake: Box<dyn Fn() + Send + Sync>) {
        lock(&self.state).wake_goals = Some(wake);
    }

    fn executor(&self, owner: Option<GoalOwner>) -> Box<dyn GoalExecutorPort + '_> {
        Box::new(GoalExecutor { host: self, owner })
    }

    fn admission<'a>(&'a self, thread: &'a str) -> BoxFuture<'a, GoalAdmission> {
        Box::pin(async move {
            let driver = &self.links.driver;
            let web_host = driver.web_host_id();
            // Never hold the state lock during a driver call.
            let check = tokio::time::timeout(ADMISSION_TIMEOUT, async {
                let account = driver.account_id().await;
                let status = driver.status(account.as_deref()).await;
                (account, status.backend)
            })
            .await;
            let Ok((account, status)) = check else {
                return GoalAdmission {
                    readiness: GoalReadiness::AccountUnverified,
                    owner: None,
                };
            };
            let readiness = lock(&self.state).goal_readiness(thread, account.as_deref(), &status);
            let owner = account
                .filter(|_| web_host.is_some() && web_host == driver.web_host_id())
                .map(|account| GoalOwner(format!("{:x}", Sha256::digest(account.as_bytes()))));
            GoalAdmission { readiness, owner }
        })
    }
}

struct GoalExecutor<'a> {
    host: &'a ChatgptShimGatewayUpstream,
    owner: Option<GoalOwner>,
}

impl GoalExecutor<'_> {
    fn state(&self) -> MutexGuard<'_, ChatgptShimState> {
        lock(&self.host.state)
    }

    /// Starts the runner of a stored turn after the lock is released.
    fn send(&self, store: impl FnOnce(&mut ChatgptShimState) -> Result<()>) -> Result<()> {
        let mut state = self.state();
        let stored = store(&mut state);
        let started = state.take_started();
        drop(state);
        spawn_turns(&self.host.state, &self.host.links, started);
        stored
    }
}

impl GoalBackendPort for GoalExecutor<'_> {
    fn goal_backend(&self) -> GoalBackend {
        GoalBackend {
            id: "chatgpt-poc",
            missing: &[],
        }
    }
}

impl GoalExecutorPort for GoalExecutor<'_> {
    fn plan_room(&mut self, thread: &str) -> Result<Room> {
        match &self.owner {
            Some(owner) => self.state().plan_room(thread, &owner.0),
            None => self.room(thread),
        }
    }

    fn may_dispatch(&self, thread: &str) -> bool {
        self.state().may_dispatch(thread)
    }

    fn host_evidence(&self, intent: &ExecutionIntent) -> HostEvidence {
        self.state().host_evidence(intent)
    }

    fn tool_denial(&self, intent: &ExecutionIntent) -> Option<&'static str> {
        super::admission::denial(intent)
    }

    fn capacity(&self, thread: &str, now: i64) -> Value {
        self.state().capacity(thread, now)
    }

    fn configure_capacity(&self, thread: &str, command: &CapacityChange) -> Result<()> {
        self.state().configure_capacity(thread, command)
    }

    fn allocation_ready(&self, thread: &str, recovery: bool) -> bool {
        self.state().allocation_ready(thread, recovery)
    }

    fn room_exhausted(&self, thread: &str, key: &str) -> bool {
        self.state().room_exhausted(thread, key)
    }

    fn open_successor(&mut self, from: &str, key: &str) -> Result<String> {
        self.state().open_successor(from, key)
    }

    fn transfer(&mut self, from: &str, to: &str) -> Result<()> {
        self.state().transfer(from, to)
    }

    fn room(&self, thread: &str) -> Result<Room> {
        self.state().room(thread)
    }

    fn submit(&mut self, room: &Room, key: &str, instruction: &str, planning: bool) -> Result<()> {
        self.send(|state| state.submit_from(room, key, instruction, planning))
    }

    fn submit_execution(
        &mut self,
        room: &Room,
        intent: &ExecutionIntent,
        text: &str,
    ) -> Result<()> {
        self.send(|state| state.submit_execution(room, intent, text))
    }

    fn sample(&self, thread: &str, key: &str, now: i64) -> Sample {
        self.state().sample(thread, key, now)
    }

    fn stop(&mut self, thread: &str, key: &str) -> Result<()> {
        self.state().stop(thread, key)
    }

    fn model_fallback(&self, thread: &str) -> Option<String> {
        self.state().model_fallback(thread)
    }
}
