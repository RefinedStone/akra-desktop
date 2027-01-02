//! Gateway lifetime is owned by the listener, not by any individual client.
use std::future::Future;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

use super::{hosts::GatewayHosts, session::GatewayServices};
use crate::composition::repository_kernel::{KERNEL_IDLE_UNLOAD_AFTER, RepositoryKernelRegistry};

const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Session cancellation is not a write barrier. A detached RPC and each blocking
/// child must keep their own lease, including when the async waiter is aborted.
#[derive(Default, Clone)]
pub(super) struct Activity(Arc<AtomicUsize>);

tokio::task_local! { static ACTIVITY: Activity; }

impl Activity {
    pub(super) fn scope<F: Future>(&self, future: F) -> impl Future<Output = F::Output> + use<F> {
        ACTIVITY.scope(self.clone(), future)
    }

    pub(super) fn is_idle(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }
}

struct Lease(Activity);
impl Lease {
    fn reserve() -> Option<Self> {
        ACTIVITY
            .try_with(|owner| {
                owner.0.fetch_add(1, Ordering::AcqRel);
                Self(owner.clone())
            })
            .ok()
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Reserve before spawning, not on the first poll. Non-listener fixtures may run
/// without a scope; each real listener installs its own scope on accepted sessions.
pub(super) fn tracked<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let lease = Lease::reserve();
    async move {
        match lease {
            Some(lease) => lease.0.scope(future).await,
            None => future.await,
        }
    }
}

pub(super) fn spawn<F: Future + Send + 'static>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F::Output: Send + 'static,
{
    tokio::spawn(tracked(future))
}

pub(super) fn spawn_blocking<F, T>(work: F) -> tokio::task::JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let lease = Lease::reserve();
    tokio::task::spawn_blocking(move || {
        let _lease = lease;
        work()
    })
}

#[derive(Default)]
pub(super) struct IdleDeadline(Option<Instant>);

impl IdleDeadline {
    pub(super) fn expired(&mut self, now: Instant, inactive: bool) -> bool {
        if !inactive {
            self.0 = None;
            return false;
        }
        now.saturating_duration_since(*self.0.get_or_insert(now)) >= KERNEL_IDLE_UNLOAD_AFTER
    }
}

pub(super) async fn no_work(
    hosts: &GatewayHosts,
    kernels: &Arc<RepositoryKernelRegistry>,
    services: &GatewayServices,
) -> bool {
    let hosts = hosts.clone();
    let kernels = kernels.clone();
    let delegations = services.delegations.clone();
    let goals = services.goals.clone();
    let akra_work = services.akra_work.clone();
    let check = tokio::task::spawn_blocking(move || {
        !delegations.has_pending_work()
            && kernels.can_stop_gateway(Instant::now())
            && !hosts.has_pending_work()
            && !goals.is_some_and(|(_, goals)| goals.has_pending_work())
            && !akra_work.is_some_and(|work| work.has_pending_work())
    });
    // A blocked read, failed worker or inaccessible store is not evidence of idleness.
    matches!(timeout(STOP_TIMEOUT, check).await, Ok(Ok(true)))
}

pub(super) struct PendingStop {
    pub(super) reply: oneshot::Sender<bool>,
    pub(super) sessions: JoinSet<()>,
}

impl PendingStop {
    pub(super) async fn confirm(mut self) {
        let _ = self.reply.send(true);
        let _ = timeout(STOP_TIMEOUT, self.sessions.join_next()).await;
    }
}

/// One fixed request on an owner-only IPC path. A handshake alone cannot stop the daemon.
/// Never relay this request to Codex, a remote host, or the ordinary Gateway RPC router.
pub(super) async fn stop_request<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: WebSocketStream<S>,
    sender: Option<mpsc::Sender<oneshot::Sender<bool>>>,
) -> Result<()> {
    let frame = timeout(STOP_TIMEOUT, socket.next())
        .await?
        .context("missing Gateway stop request")??;
    ensure!(
        matches!(frame, Message::Text(ref text) if text.as_str() == crate::gateway_endpoint::STOP_REQUEST),
        "invalid Gateway stop request"
    );
    let (reply, stopped) = oneshot::channel();
    sender
        .context("Gateway stop unavailable")?
        .send(reply)
        .await
        .map_err(|_| anyhow::anyhow!("Gateway listener closed"))?;
    let stopped = stopped.await?;
    let response = serde_json::json!({"jsonrpc":"2.0", "id":1, "result":{"stopped":stopped}});
    socket.send(Message::text(response.to_string())).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn detached_write_keeps_gateway_busy_after_disconnect_and_async_abort() {
        let activity = Activity::default();
        let (entered, ready) = oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let (saved, completed) = oneshot::channel();
        let worker = ACTIVITY.sync_scope(activity.clone(), || {
            spawn(async move {
                spawn_blocking(move || {
                    entered.send(()).unwrap();
                    resume.recv_timeout(Duration::from_secs(5)).unwrap();
                    saved.send(()).unwrap();
                })
                .await
                .unwrap();
            })
        });
        assert!(!activity.is_idle(), "reserved even before first poll");
        timeout(STOP_TIMEOUT, ready).await.unwrap().unwrap();
        worker.abort();
        assert!(worker.await.unwrap_err().is_cancelled());
        assert!(
            !activity.is_idle(),
            "a detached blocking write is still running"
        );
        let mut deadline = IdleDeadline::default();
        let now = Instant::now();
        assert!(!deadline.expired(now, true));
        let later = now + KERNEL_IDLE_UNLOAD_AFTER;
        assert!(!deadline.expired(later, activity.is_idle()));
        release.send(()).unwrap();
        timeout(STOP_TIMEOUT, completed).await.unwrap().unwrap();
        timeout(STOP_TIMEOUT, async {
            while !activity.is_idle() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!deadline.expired(later, activity.is_idle()));
        assert!(deadline.expired(later + KERNEL_IDLE_UNLOAD_AFTER, activity.is_idle()));
    }

    #[test]
    fn stop_requires_one_uninterrupted_idle_deadline() {
        let mut idle = IdleDeadline::default();
        let now = Instant::now();
        let duration = KERNEL_IDLE_UNLOAD_AFTER;
        assert!(!idle.expired(now, true));
        assert!(!idle.expired(now + duration - Duration::from_nanos(1), true));
        assert!(!idle.expired(now + duration, false));
        assert!(!idle.expired(now + duration * 2, true));
        assert!(idle.expired(now + duration * 3, true));
    }

    #[tokio::test]
    async fn stop_response_requires_daemon_confirmation() {
        for accepted in [false, true] {
            let (client, server) = tokio::io::duplex(1024);
            let (sender, mut requests) = mpsc::channel(1);
            let worker = tokio::spawn(async move {
                let socket = tokio_tungstenite::accept_async(server).await.unwrap();
                stop_request(socket, Some(sender)).await.unwrap();
            });
            let (mut client, _) = tokio_tungstenite::client_async("ws://localhost/", client)
                .await
                .unwrap();
            assert!(requests.try_recv().is_err());
            client
                .send(Message::text(crate::gateway_endpoint::STOP_REQUEST))
                .await
                .unwrap();
            let reply = timeout(STOP_TIMEOUT, requests.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(!worker.is_finished());
            reply.send(accepted).unwrap();
            let frame = timeout(STOP_TIMEOUT, client.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let result: serde_json::Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            assert_eq!(result["result"]["stopped"], accepted);
            worker.await.unwrap();
        }
    }
}
