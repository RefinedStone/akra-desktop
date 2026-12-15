//! Gateway lifetime is owned by the listener, not by any individual client.
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

use super::{Delegations, hosts::GatewayHosts};
use crate::composition::repository_kernel::{KERNEL_IDLE_UNLOAD_AFTER, RepositoryKernelRegistry};

const STOP_TIMEOUT: Duration = Duration::from_secs(2);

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
    delegations: &Arc<Delegations>,
) -> bool {
    let hosts = hosts.clone();
    let kernels = kernels.clone();
    let delegations = delegations.clone();
    let check = tokio::task::spawn_blocking(move || {
        !hosts.has_pending_work()
            && delegations.can_stop_gateway()
            && kernels.can_stop_gateway(Instant::now())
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
