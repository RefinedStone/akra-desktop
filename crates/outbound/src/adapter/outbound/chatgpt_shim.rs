//! ChatGPT PoC 의 app-server 대역(shim) host 이다 (plan 37 §5, A1). Gateway 는 이 host 를 다른 app-server host 와
//! 똑같이 중계한다 (D-11). proxy 자식 프로세스 없이 Gateway 의 안쪽 WebSocket 을 server 로 받고, Codex v2 의 일부
//! 메서드(§5.3)에 직접 답한다. kernel 은 이 host 를 모른다.
//!
//! - thread, turn, item 의 원본은 shim 전용 JSONL 저장소에 있다 (Q-37-1: 이 host 만 D-05 의 예외).
//! - `turn/start` 는 local 연결의 Desktop 위임 driver 로 ChatGPT 페이지에 보낸다 (B1, `turn.rs`). driver 와 대화
//!   기록 reader 는 port 로 받는다. local 연결이 없으면 턴은 실패와 이유로 끝난다.
//! - `model/list` 와 `turn/start` 의 `model`, `effort` 는 `model.rs` 의 표를 따른다 (B6, Q-37-6).
//! - ChatGPT 의 도구 승인 카드는 thread 의 승인 카드(server request)로 보이고, 선택은 "Allow once" 또는 "Deny"
//!   로만 누른다 (C3, `approval.rs`).
//! - 지원하지 않는 메서드(`turn/steer`, `thread/compact/start`, `thread/fork` 등)는 JSON-RPC 오류로 답한다.
//!
//! 제거 단위이다 (plan 37 §9). 이 모듈을 쓰는 곳은 `crate::composition::chatgpt_shim` 하나이다
//! (`tests/architecture_boundaries.rs` 가 검사한다).

mod admission;
mod approval;
mod host;
mod model;
mod observation;
mod runtime;
mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;
mod tools;
mod turn;
mod wire;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::application::port::outbound::chat_page_driver_port::ChatPageDriverPort;
use crate::application::port::outbound::chats_port::ChatsPort;
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamSnapshot, GatewayUpstreamStream,
};
use host::{ChatgptShimState, PendingTurn};
pub use tools::ChatgptToolSource;
use turn::TurnLinks;

/// Gateway 세션과 shim 사이의 인메모리 버퍼이다. 클라우드 host 와 같다.
const DUPLEX_BUFFER_BYTES: usize = 1 << 20;
/// `thread/read` 응답이 커질 수 있어 Gateway 세션과 같은 상한을 둔다.
const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 256 << 20;

/// shim host upstream 이다. 자식 프로세스가 없으므로 다시 시작도 없다 (세대는 늘 0).
pub struct ChatgptShimGatewayUpstream {
    state: Arc<Mutex<ChatgptShimState>>,
    links: Arc<TurnLinks>,
    /// Unfinished turns are resumed once when the Gateway starts.
    resumed: AtomicBool,
    started_at: String,
    generation: watch::Sender<u64>,
}

impl ChatgptShimGatewayUpstream {
    /// `directory` 는 shim 전용 폴더이다. 저장소를 지금 읽는다. 폴더가 없으면 만든다. `driver` 는 local 연결의
    /// Desktop 위임 driver 이고, `chats` 는 대화 기록 reader 이다. `tools` 가 있으면 턴마다 connector 를 고르고
    /// 대화 기록의 도구 요청을 보인다 (C2).
    pub fn open(
        directory: &Path,
        driver: Arc<dyn ChatPageDriverPort>,
        chats: Arc<dyn ChatsPort>,
        tools: Option<ChatgptToolSource>,
    ) -> Result<Self> {
        let mut links = TurnLinks::new(driver, chats);
        links.tools = tools;
        Self::with_links(directory, links)
    }

    pub fn has_goal_journal(&self) -> bool {
        lock(&self.state).goals.is_some()
    }

    pub fn with_goals(
        self,
        service: Arc<dyn crate::application::port::outbound::goal_port::GoalControllerPort>,
    ) -> Self {
        lock(&self.state).goals = Some(service);
        self
    }

    pub fn with_tool_source_loader(
        self,
        load: impl Fn() -> Option<ChatgptToolSource> + Send + Sync + 'static,
    ) -> Self {
        lock(&self.state).reload_tools = Some(Box::new(load));
        self
    }

    fn with_links(directory: &Path, links: TurnLinks) -> Result<Self> {
        let mut state = ChatgptShimState::open(directory)?;
        state.tool_source = links.tools.clone();
        state.owner = Some(Arc::downgrade(&links.driver));
        Ok(Self {
            state: Arc::new(Mutex::new(state)),
            links: Arc::new(links),
            resumed: AtomicBool::new(false),
            started_at: chrono::Utc::now().to_rfc3339(),
            generation: watch::channel(0).0,
        })
    }

    pub fn resume_saved_turns(&self) {
        if !self.resumed.swap(true, Ordering::SeqCst) {
            let unfinished = lock(&self.state).unfinished_turns();
            spawn_turns(&self.state, &self.links, unfinished);
            if lock(&self.state).goals.is_some() {
                let weak = Arc::downgrade(&self.state);
                let links = self.links.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        let Some(state) = weak.upgrade() else { break };
                        let worker = state.clone();
                        if let Ok(turns) =
                            tokio::task::spawn_blocking(move || lock(&worker).tick_goals()).await
                        {
                            spawn_turns(&state, &links, turns);
                        }
                    }
                });
            }
        }
    }
}

impl GatewayUpstreamPort for ChatgptShimGatewayUpstream {
    fn has_pending_work(&self) -> bool {
        !self
            .state
            .try_lock()
            .is_ok_and(|state| !state.has_pending_work())
    }

    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        self.resume_saved_turns();
        let (gateway_side, shim_side) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
        tokio::spawn(serve_connection(
            shim_side,
            self.state.clone(),
            self.links.clone(),
        ));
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
async fn serve_connection(
    stream: tokio::io::DuplexStream,
    state: Arc<Mutex<ChatgptShimState>>,
    links: Arc<TurnLinks>,
) {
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
    let mut checks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _ = checks.join_next(), if !checks.is_empty() => {}
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    if let Some((id, thread, plan)) = readiness_request(text.as_str()) {
                        let state = state.clone();
                        let links = links.clone();
                        checks.spawn(async move {
                            let reply = checked_goal_reply(&state, &links, &id, &thread, plan).await;
                            lock(&state).send(connection, &reply);
                        });
                    } else {
                        let started = lock(&state).handle_text(connection, text.as_str());
                        spawn_turns(&state, &links, started);
                    }
                }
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

// The account and browser checks must complete outside the host mutex.
fn readiness_request(text: &str) -> Option<(serde_json::Value, String, Option<serde_json::Value>)> {
    let message: serde_json::Value = serde_json::from_str(text).ok()?;
    let plan = match message["method"].as_str()? {
        "goal/readiness" => None,
        "goal/plan" => Some(message["params"].clone()),
        _ => return None,
    };
    let id = message.get("id")?.clone();
    let thread = message["params"]["threadId"].as_str()?.to_owned();
    Some((id, thread, plan))
}

/// Never hold the store mutex during a driver RPC. Plan admission validates
/// the current room and installs its private binding under one host lock.
async fn checked_goal_reply(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    id: &serde_json::Value,
    thread: &str,
    plan: Option<serde_json::Value>,
) -> serde_json::Value {
    use crate::domain::goal::GoalReadiness;
    use serde_json::json;
    let host = links.driver.web_host_id();
    let check = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        let account = links.driver.account_id().await;
        let status = links.driver.status(account.as_deref()).await;
        (account, status.backend)
    })
    .await;
    let mut owner = lock(state);
    let (gate, account) = match check {
        Ok((account, status)) => (
            owner.goal_readiness(thread, account.as_deref(), &status),
            account,
        ),
        Err(_) => (GoalReadiness::AccountUnverified, None),
    };
    let Some(params) = plan else {
        return wire::result(id, json!({"state":gate}));
    };
    if gate != GoalReadiness::Ready {
        return wire::error(
            id,
            -32602,
            format!("goal dispatch refused: {}", json!(gate)),
        );
    }
    let Some(account) = account.filter(|_| host.is_some() && host == links.driver.web_host_id())
    else {
        return wire::error(id, -32602, "web_host_unavailable".into());
    };
    match owner.admit_owner_plan(&params, &account) {
        Ok(result) => wire::result(id, result),
        Err(error) => wire::error(id, -32602, error.to_string()),
    }
}

/// A turn outlives the connection that started it: the page keeps answering after a client leaves.
fn spawn_turns(
    state: &Arc<Mutex<ChatgptShimState>>,
    links: &Arc<TurnLinks>,
    turns: Vec<PendingTurn>,
) {
    for pending in turns {
        tokio::spawn(turn::run(state.clone(), links.clone(), pending));
    }
}

fn lock(state: &Mutex<ChatgptShimState>) -> std::sync::MutexGuard<'_, ChatgptShimState> {
    // 처리 중 panic 이 나도 저장소는 줄 단위로 맞으므로 상태를 계속 쓴다.
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
