//! ChatGPT PoC 의 app-server 대역(shim) host 이다 (plan 37 §5, A1). Gateway 는 이 host 를 다른 app-server host 와
//! 똑같이 중계한다 (D-11). proxy 자식 프로세스 없이 Gateway 의 안쪽 WebSocket 을 server 로 받고, Codex v2 의 일부
//! 메서드(§5.3)에 직접 답한다. kernel 은 이 host 를 모른다.
//!
//! - thread, turn, item 의 원본은 shim 전용 JSONL 저장소에 있다 (Q-37-1: 이 host 만 D-05 의 예외).
//! - A1 의 `turn/start` 는 가짜 항목(`userMessage`, 고정 `agentMessage`)을 만든다. ChatGPT 로 보내지 않는다 (B1).
//! - `model/list` 와 `turn/start` 의 `model`, `effort` 는 `model.rs` 의 표를 따른다 (B6, Q-37-6).
//! - 지원하지 않는 메서드(`turn/steer`, `thread/compact/start`, `thread/fork` 등)는 JSON-RPC 오류로 답한다.
//!
//! 제거 단위이다 (plan 37 §9). 이 모듈을 쓰는 곳은 `crate::composition::chatgpt_shim` 하나이다
//! (`tests/architecture_boundaries.rs` 가 검사한다).

mod host;
mod model;
mod store;
#[cfg(test)]
mod tests;
mod wire;

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamSnapshot, GatewayUpstreamStream,
};
use host::ChatgptShimState;

/// Gateway 세션과 shim 사이의 인메모리 버퍼이다. 클라우드 host 와 같다.
const DUPLEX_BUFFER_BYTES: usize = 1 << 20;
/// `thread/read` 응답이 커질 수 있어 Gateway 세션과 같은 상한을 둔다.
const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 256 << 20;

/// shim host upstream 이다. 자식 프로세스가 없으므로 다시 시작도 없다 (세대는 늘 0).
pub(crate) struct ChatgptShimGatewayUpstream {
    state: Arc<Mutex<ChatgptShimState>>,
    started_at: String,
    generation: watch::Sender<u64>,
}

impl ChatgptShimGatewayUpstream {
    /// `directory` 는 shim 전용 폴더이다. 저장소를 지금 읽는다. 폴더가 없으면 만든다.
    pub(crate) fn open(directory: &Path) -> Result<Self> {
        Ok(Self {
            state: Arc::new(Mutex::new(ChatgptShimState::open(directory)?)),
            started_at: chrono::Utc::now().to_rfc3339(),
            generation: watch::channel(0).0,
        })
    }
}

impl GatewayUpstreamPort for ChatgptShimGatewayUpstream {
    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        let (gateway_side, shim_side) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
        tokio::spawn(serve_connection(shim_side, self.state.clone()));
        Ok(Box::new(gateway_side))
    }

    fn snapshot(&self) -> GatewayUpstreamSnapshot {
        GatewayUpstreamSnapshot {
            codex_version: None,
            started_at: self.started_at.clone(),
            restarts: 0,
        }
    }

    fn generation(&self) -> watch::Receiver<u64> {
        self.generation.subscribe()
    }

    fn shutdown(&self) {
        // 접속은 클라이언트가 닫거나 프로세스가 끝나면 끝난다. 정리할 자식 프로세스가 없다.
    }
}

/// Gateway 의 안쪽 WebSocket 하나를 받는다. 받은 글자는 상태가 처리하고, 상태가 이 접속에 보낼 글자(응답과
/// 구독한 thread 의 알림)는 통로로 받아 보낸다.
async fn serve_connection(stream: tokio::io::DuplexStream, state: Arc<Mutex<ChatgptShimState>>) {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES));
    let websocket = match tokio_tungstenite::accept_async_with_config(stream, Some(config)).await {
        Ok(websocket) => websocket,
        Err(error) => {
            tracing::warn!(error = %error, "chatgpt shim inner handshake failed");
            return;
        }
    };
    let (mut sink, mut source) = websocket.split();
    let (outbox, mut outbox_receiver) = mpsc::unbounded_channel::<String>();
    let connection = lock(&state).connect(outbox);
    loop {
        tokio::select! {
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => lock(&state).handle_text(connection, text.as_str()),
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            Some(text) = outbox_receiver.recv() => {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        }
    }
    lock(&state).disconnect(connection);
}

fn lock(state: &Mutex<ChatgptShimState>) -> std::sync::MutexGuard<'_, ChatgptShimState> {
    // 처리 중 panic 이 나도 저장소는 줄 단위로 맞으므로 상태를 계속 쓴다.
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
