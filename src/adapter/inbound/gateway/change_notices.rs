//! A subscription belongs to one connected client, not to a detached request.
use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// 바뀐 내용은 보내지 않는다. 클라이언트가 다시 읽는다. 녹화하지 않는다.
pub(super) struct ChangeNotices(tokio::task::JoinHandle<()>);

impl ChangeNotices {
    /// Take the subscription before the connection accepts its first write. Notifications
    /// can race the reply, but cannot miss that write.
    pub(super) fn start(
        mut changes: BoxStream<'static, Value>,
        method: &'static str,
        outbox: mpsc::Sender<Message>,
    ) -> Self {
        Self(tokio::spawn(async move {
            while let Some(params) = changes.next().await {
                let notification = json!({"jsonrpc": "2.0", "method": method, "params": params});
                let sent = outbox.send(Message::text(notification.to_string()));
                if sent.await.is_err() {
                    break;
                }
            }
        }))
    }
}

impl Drop for ChangeNotices {
    fn drop(&mut self) {
        self.0.abort();
    }
}
