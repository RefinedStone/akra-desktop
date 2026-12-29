//! A subscription belongs to one connected client, not to a detached request.
use futures_util::StreamExt;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkHostPort, WORK_CHANGED_NOTIFICATION,
};

pub(in crate::adapter::inbound::gateway) struct WorkChanges(tokio::task::JoinHandle<()>);

impl WorkChanges {
    pub(in crate::adapter::inbound::gateway) fn start(
        host: Option<&dyn AkraWorkHostPort>,
        outbox: mpsc::Sender<Message>,
    ) -> Option<Self> {
        // Subscribe synchronously, before the connection accepts its first
        // write. Notifications can race the reply, but cannot miss that write.
        let mut changes = host?.changes();
        Some(Self(tokio::spawn(async move {
            while changes.next().await.is_some() {
                let notification = json!({
                    "jsonrpc": "2.0", "method": WORK_CHANGED_NOTIFICATION, "params": {}
                });
                if outbox
                    .send(Message::text(notification.to_string()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        })))
    }
}

impl Drop for WorkChanges {
    fn drop(&mut self) {
        self.0.abort();
    }
}
