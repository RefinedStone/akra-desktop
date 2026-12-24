//! The one owner of every delegation ledger that this process moves (#3930): the clock, the order of the jobs and
//! the lifetime guard. `DelegationCoordinator` decides one job. The backends send and answer questions.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use tokio::sync::{Notify, RwLock};
use tokio::task::AbortHandle;

use super::delegation::{DelegationCoordinator, InteractiveBackends, moves_only_at_deadline};
use super::host_clock::{self, OBSERVE_MS};
use crate::application::port::inbound::delegation_host_port::DelegationHostPort;
use crate::application::port::outbound::agent_backend_port::{
    AgentBackendPort, TextDispatchProfile,
};
use crate::application::port::outbound::delegation_store_port::{DelegationStorePort, Job};
use crate::domain::delegation::account_fingerprint;

type ReadAccount = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Where the jobs go. The account is the one that the Desktop connection sends with.
pub struct DelegationHostBackends {
    pub chat: Arc<dyn AgentBackendPort>,
    pub codex: Arc<dyn AgentBackendPort>,
    pub dot: Option<Arc<dyn AgentBackendPort>>,
    pub read_account: ReadAccount,
    pub issue_review_profile: TextDispatchProfile,
}

struct Ledger {
    clock: AbortHandle,
    wake: Arc<Notify>,
    store: Arc<dyn DelegationStorePort>,
}

pub struct DelegationHost {
    coordinator: DelegationCoordinator,
    backends: DelegationHostBackends,
    /// A stop claims its persisted flag before waiting for transport acknowledgement.
    /// Keep that interval observable without serializing independent ledgers.
    advancing: RwLock<()>,
    ledgers: Mutex<BTreeMap<PathBuf, Ledger>>,
}

impl Drop for DelegationHost {
    fn drop(&mut self) {
        for ledger in self.ledgers().values() {
            ledger.clock.abort();
        }
    }
}

impl DelegationHost {
    pub fn new(backends: DelegationHostBackends) -> Arc<Self> {
        Arc::new(Self {
            coordinator: DelegationCoordinator::new(now_millis),
            backends,
            advancing: RwLock::default(),
            ledgers: Mutex::default(),
        })
    }

    fn ledgers(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Ledger>> {
        self.ledgers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Moves each open job once. Returns how long the next look can wait.
    pub async fn step(
        &self,
        store: &Arc<dyn DelegationStorePort>,
        workspace: &str,
    ) -> Result<Duration> {
        let reader = store.clone();
        let active = tokio::task::spawn_blocking(move || reader.active()).await??;
        let next = active
            .iter()
            .map(|job| next_check_at(job, now_millis()))
            .min();
        for job in active {
            let _advancing = self.advancing.read().await;
            let backends = InteractiveBackends {
                chat: self.backends.chat.as_ref(),
                codex: self.backends.codex.as_ref(),
                dot: self.backends.dot.as_deref(),
                workspace,
                issue_review_profile: self.backends.issue_review_profile,
            };
            let account = Box::pin(async {
                let read_account = self.backends.read_account.clone();
                let id = tokio::task::spawn_blocking(move || read_account())
                    .await
                    .ok()??;
                let digest = account_fingerprint(&id);
                Some((id, digest))
            });
            if let Err(error) = self
                .coordinator
                .reconcile(store, job, backends, account)
                .await
            {
                tracing::warn!(error = %error, "delegation job reconciliation failed");
            }
        }
        Ok(host_clock::wait_until(next, now_millis()))
    }
}

/// The browser, Codex and the dot room send no event, so their jobs are observed. A watcher job belongs to the
/// watcher: this host only ends it at its deadline.
fn next_check_at(job: &Job, now: i64) -> i64 {
    if moves_only_at_deadline(job) {
        job.view.effective_deadline()
    } else {
        now.saturating_add(OBSERVE_MS)
    }
}

impl DelegationHostPort for DelegationHost {
    fn track(
        self: Arc<Self>,
        runtime: PathBuf,
        store: Arc<dyn DelegationStorePort>,
        workspace: String,
    ) {
        let host = Arc::downgrade(&self);
        self.ledgers().entry(runtime).or_insert_with(|| {
            let wake = Arc::new(Notify::new());
            let tracked = store.clone();
            let workspace: Arc<str> = workspace.into();
            let clock = host_clock::run(host, wake.clone(), move |host| {
                let (store, workspace) = (tracked.clone(), workspace.clone());
                async move {
                    host.step(&store, &workspace).await.unwrap_or_else(|error| {
                        tracing::warn!(error = %error, "delegation ledger reconciliation failed");
                        host_clock::wait_until(Some(0), 0)
                    })
                }
            });
            Ledger { clock, wake, store }
        });
    }

    fn wake(&self, runtime: &Path) {
        if let Some(ledger) = self.ledgers().get(runtime) {
            ledger.wake.notify_one();
        }
    }

    // Called on a blocking thread with the listener paused. A clock can live forever after
    // its last job: consult durable work, including pending stops, not the lifetime of the clock.
    fn has_pending_work(&self) -> bool {
        let Ok(_idle) = self.advancing.try_write() else {
            return true;
        };
        let stores: Vec<_> = self
            .ledgers()
            .values()
            .map(|ledger| ledger.store.clone())
            .collect();
        !stores
            .iter()
            .all(|store| store.active().is_ok_and(|jobs| jobs.is_empty()))
    }
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests;
