//! dots 클라우드 app-server upstream 이다 (D-19, D1). `/host/cloud` 접속을 OpenAI 클라우드
//! app-server WebSocket 로 잇는 다리이다.
//!
//! Gateway 는 upstream 바이트 스트림 위로 안쪽 WS client 핸드셰이크(`ws://localhost/rpc`)를 한다.
//! 이 다리는 그것을 server 로 받아, 실제 클라우드 WS(`wss://codex-cloud-backend.chatgpt.com/`)에
//! client 로 붙어 메시지를 그대로 중계한다. 즉 "안쪽 WS(gateway 용 server) ↔ 바깥 WS(cloud client)"
//! 이다. proxy 자식 프로세스가 없는 두 번째 호스트이다 (plan 25 G0, [[dots-integration]]).
//!
//! 인증은 로컬 `~/.codex/auth.json` 의 access_token 하나이다(공식 앱과 같은 토큰). 하위 프로토콜
//! `openai-bearer.<token>` 로 보낸다. 자격증명은 로그·스냅샷에 남기지 않는다.
//!
//! 범위: 클라이언트의 요청은 [`ALLOWED_CLIENT_METHODS`](공개 프로토콜의 읽기와 대화 쓰기, plan 25 §6)만
//! 클라우드로 보내고 나머지는 다리가 거절한다. 쓰기(`turn/*`, `thread/resume` 등)는 사용자가 대화별로 한 번
//! 허락한 뒤에만 Desktop 이 보낸다 (D-19, "세션 한 번 허용"). 비공개 method(`turn/addUserMessage` 등)는 넣지
//! 않는다. 클라우드가 로그인을 거절하면(401/403) close 1008 로 닫아 클라이언트가 다시 시도하지 않게 한다
//! (plan 25 §7). 요청 변환(§3)·토큰 갱신은 뒤 단계에서 더한다.

use std::path::PathBuf;
use std::sync::Once;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};

use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamSnapshot, GatewayUpstreamStream,
};

/// 클라우드 app-server 의 고정 주소이다. relay 설정(`openai_base_url`)과 무관하다.
const CLOUD_URL: &str = "wss://codex-cloud-backend.chatgpt.com/";
/// 공식 데스크톱 앱의 신원이다. 서버가 검사할 수 있다.
const CLIENT_ORIGINATOR: &str = "Codex Desktop";
const PRODUCT_SKU: &str = "codex";
/// UA 에 쓰는 기본 클라이언트 버전이다. `AKRA_DOTS_USER_AGENT` 로 UA 전체를 바꿀 수 있다.
const DEFAULT_CLIENT_VERSION: &str = "26.1106.51428";
/// `thread/resume` 응답이 커서 세션과 같은 상한을 둔다.
const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 256 << 20;
/// Gateway 세션과 다리 사이의 인메모리 버퍼이다.
const DUPLEX_BUFFER_BYTES: usize = 1 << 20;
/// 클라우드로 보내도 되는 method 이다. 여기 없는 요청은 다리가 거절한다. 공개 프로토콜(plan 25 §6)의 읽기와
/// 대화 쓰기만 있다. 쓰기는 사용자가 대화별로 한 번 허락한 뒤에만 Desktop 이 보낸다 (D-19, "세션 한 번 허용").
/// Gateway 는 비공개 method 를 손으로 넣지 않으므로 `turn/addUserMessage` 같은 dots 전용 method 는 없다. 보내기는
/// `turn/start`/`turn/steer` 로 한다. 클라우드가 이들을 받는지는 사용자가 보낼 때 확인된다 (G2).
const ALLOWED_CLIENT_METHODS: &[&str] = &[
    // 읽기
    "initialize",
    "initialized",
    "thread/list",
    "thread/read",
    "thread/turns/list",
    "thread/items/list",
    "model/list",
    // 대화 쓰기 (사용자 허락 뒤)
    "thread/resume",
    "thread/unsubscribe",
    "turn/start",
    "turn/steer",
    "turn/interrupt",
    "thread/stop",
];
/// 거절 응답의 JSON-RPC 코드이다. 원격 접속의 `akra/kernel/*` 거절과 같다 (method not found).
const READ_ONLY_REFUSAL_CODE: i64 = -32601;
/// 클라우드가 로그인을 거절했을 때의 close 이유이다. Desktop 이 이 글자로 안내문을 고른다.
const LOGIN_REJECTED_REASON: &str = "cloud login rejected";
/// 공식 앱과 같은 keepalive 이다: 10초마다 ping, 60초 동안 클라우드가 조용하면 끊는다.
const KEEPALIVE: Keepalive = Keepalive {
    ping_every: Duration::from_secs(10),
    silence_limit: Duration::from_secs(60),
};

#[derive(Clone, Copy)]
struct Keepalive {
    ping_every: Duration,
    silence_limit: Duration,
}

/// rustls 0.23 은 암호화 provider 를 자동으로 고르지 않는다. 첫 클라우드 접속 전에 ring 을 한 번 설치한다.
pub(super) fn ensure_crypto_provider() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES))
}

/// 클라우드 호스트 upstream 이다. proxy 프로세스가 없으므로 다시 시작도 없다(세대는 늘 0).
pub(crate) struct CloudGatewayUpstream {
    auth_path: PathBuf,
    user_agent: String,
    started_at: String,
    generation: watch::Sender<u64>,
}

impl CloudGatewayUpstream {
    /// `auth_path` 는 codex 의 `auth.json` 이다(보통 `~/.codex/auth.json`).
    pub(crate) fn new(auth_path: PathBuf) -> Self {
        Self {
            auth_path,
            user_agent: default_user_agent(),
            started_at: chrono::Utc::now().to_rfc3339(),
            generation: watch::channel(0).0,
        }
    }
}

impl GatewayUpstreamPort for CloudGatewayUpstream {
    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        ensure_crypto_provider();
        let credentials = load_credentials(&self.auth_path)?;
        let request = build_cloud_request(&credentials, &self.user_agent)?;
        let (gateway_side, bridge_side) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
        tokio::spawn(run_bridge(bridge_side, request));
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
        // 세션은 클라이언트가 닫거나 프로세스가 끝나면 끝난다. 감시할 자식 프로세스가 없다.
    }
}

/// Gateway 의 안쪽 WS 를 server 로 받고, 클라우드 WS 에 client 로 붙어 양방향으로 중계한다.
async fn run_bridge(bridge_side: tokio::io::DuplexStream, request: Request) {
    let mut inner =
        match tokio_tungstenite::accept_async_with_config(bridge_side, Some(websocket_config()))
            .await
        {
            Ok(inner) => inner,
            Err(error) => {
                tracing::warn!(error = %error, "dots cloud bridge inner handshake failed");
                return;
            }
        };
    let cloud = match tokio_tungstenite::connect_async_with_config(
        request,
        Some(websocket_config()),
        false,
    )
    .await
    {
        Ok((cloud, _response)) => cloud,
        Err(error) => {
            // 토큰·신원은 로그에 넣지 않는다. 오류 자체(상태 코드 등)만 남긴다.
            tracing::warn!(error = %error, "dots cloud upstream connect failed");
            let _ = inner.close(connect_failure_close(&error)).await;
            return;
        }
    };
    relay(inner, cloud, KEEPALIVE).await;
}

/// 로그인 거절(401/403)은 1008 로 닫는다. 클라이언트가 같은 토큰으로 클라우드를 다시 두드리지 않는다.
/// 그 밖의 실패는 이유 없이 닫고, 클라이언트가 평소처럼 다시 붙는다.
fn connect_failure_close(error: &WsError) -> Option<CloseFrame> {
    let WsError::Http(response) = error else {
        return None;
    };
    matches!(response.status().as_u16(), 401 | 403).then(|| CloseFrame {
        code: CloseCode::Policy,
        reason: LOGIN_REJECTED_REASON.into(),
    })
}

/// 클라이언트가 보낸 글자 프레임을 어떻게 다룰지이다.
#[derive(Debug, PartialEq, Eq)]
enum ClientFrameRoute {
    /// 클라우드로 그대로 보낸다.
    Forward,
    /// 클라우드로 보내지 않고 이 JSON-RPC 오류로 답한다.
    Refuse(String),
    /// 답할 id 가 없어 버린다.
    Drop,
}

/// 허용 method 의 요청과, 응답(오류·result)을 클라우드로 보낸다. result 응답은 클라우드의 서버 요청(예: 승인)에
/// 대한 답이다. 사용자가 대화를 허락했을 때만 Desktop 이 보내므로 전달한다. 허용 목록에 없는 요청은 거절한다.
fn route_client_frame(text: &str) -> ClientFrameRoute {
    let Ok(serde_json::Value::Object(message)) = serde_json::from_str::<serde_json::Value>(text)
    else {
        return ClientFrameRoute::Drop;
    };
    let Some(method) = message.get("method").and_then(|method| method.as_str()) else {
        // method 가 없으면 응답이다. 오류·result 응답은 전달하고, 그 밖(둘 다 없음)은 버린다.
        return if message.contains_key("error") || message.contains_key("result") {
            ClientFrameRoute::Forward
        } else {
            ClientFrameRoute::Drop
        };
    };
    if ALLOWED_CLIENT_METHODS.contains(&method) {
        return ClientFrameRoute::Forward;
    }
    match message.get("id") {
        Some(id) => ClientFrameRoute::Refuse(
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": READ_ONLY_REFUSAL_CODE,
                    "message": format!("the cloud host does not allow `{method}`"),
                },
            })
            .to_string(),
        ),
        None => ClientFrameRoute::Drop,
    }
}

/// 두 WebSocket 사이를 중계한다. 클라이언트 쪽은 [`route_client_frame`] 을 거치고, 클라우드 쪽은 그대로
/// 나른다. 클라우드에는 주기적으로 ping 을 보내고, 오래 조용하면 끊는다.
async fn relay<I, C>(
    inner: tokio_tungstenite::WebSocketStream<I>,
    cloud: tokio_tungstenite::WebSocketStream<C>,
    keepalive: Keepalive,
) where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    C: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut inner_sink, mut inner_source) = inner.split();
    let (mut cloud_sink, mut cloud_source) = cloud.split();
    let mut ping = tokio::time::interval(keepalive.ping_every);
    let mut cloud_heard_at = tokio::time::Instant::now();

    loop {
        tokio::select! {
            message = inner_source.next() => {
                let Some(Ok(message)) = message else { break };
                match message {
                    Message::Text(text) => match route_client_frame(text.as_str()) {
                        ClientFrameRoute::Forward => {
                            if cloud_sink.send(Message::Text(text)).await.is_err() {
                                break;
                            }
                        }
                        ClientFrameRoute::Refuse(response) => {
                            if inner_sink.send(Message::text(response)).await.is_err() {
                                break;
                            }
                        }
                        ClientFrameRoute::Drop => {}
                    },
                    Message::Close(frame) => {
                        let _ = cloud_sink.send(Message::Close(frame)).await;
                        break;
                    }
                    // 압축을 협상하지 않으므로 클라이언트의 binary 는 없다. 있으면 검사할 수 없어 버린다.
                    Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                }
            }
            message = cloud_source.next() => {
                let Some(Ok(message)) = message else { break };
                cloud_heard_at = tokio::time::Instant::now();
                match message {
                    Message::Text(_) | Message::Binary(_) => {
                        if inner_sink.send(message).await.is_err() {
                            break;
                        }
                    }
                    Message::Close(frame) => {
                        let _ = inner_sink.send(Message::Close(frame)).await;
                        break;
                    }
                    Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                }
            }
            _ = ping.tick() => {
                if cloud_heard_at.elapsed() > keepalive.silence_limit {
                    tracing::warn!("dots cloud upstream is silent; closing the session");
                    break;
                }
                if cloud_sink.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            }
        }
    }
}

/// 클라우드 접속에 쓰는 토큰과 계정 ID 이다. 둘 다 로그에 남기지 않는다.
pub(super) struct CloudCredentials {
    pub(super) access_token: String,
    pub(super) account_id: String,
}

pub(super) fn load_credentials(auth_path: &std::path::Path) -> Result<CloudCredentials> {
    let data = std::fs::read_to_string(auth_path)
        .with_context(|| format!("failed to read codex auth file `{}`", auth_path.display()))?;
    let document: serde_json::Value =
        serde_json::from_str(&data).context("codex auth file is not valid JSON")?;
    let tokens = document.get("tokens").unwrap_or(&serde_json::Value::Null);
    let access_token = tokens
        .get("access_token")
        .and_then(|value| value.as_str())
        .filter(|token| !token.is_empty())
        .context("codex auth file has no ChatGPT access token (log in with codex first)")?
        .to_string();
    let account_id = account_id_from_token(&access_token)
        .or_else(|| {
            tokens
                .get("account_id")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        })
        .context("codex auth token has no ChatGPT account id")?;
    Ok(CloudCredentials {
        access_token,
        account_id,
    })
}

/// access_token(JWT) 의 claim 에서 ChatGPT 계정 ID 를 꺼낸다. 토큰 값 자체는 돌려주지 않는다.
fn account_id_from_token(token: &str) -> Option<String> {
    auth_claim(token, "chatgpt_account_id")
}

/// access_token(JWT) 의 claim 에서 ChatGPT 사용자 ID 를 꺼낸다. connector 목록 요청의 principal 이다.
pub(super) fn user_id_from_token(token: &str) -> Option<String> {
    auth_claim(token, "chatgpt_user_id")
}

fn auth_claim(token: &str, name: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    let auth = claims.get("https://api.openai.com/auth");
    auth.and_then(|auth| auth.get(name))
        .or_else(|| claims.get(name))
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

pub(crate) fn chat_account_id(auth_path: &std::path::Path) -> Option<String> {
    let id = load_credentials(auth_path).ok()?.account_id;
    (!id.trim().is_empty() && id.len() <= 256).then_some(id)
}

fn build_cloud_request(credentials: &CloudCredentials, user_agent: &str) -> Result<Request> {
    let mut request = CLOUD_URL
        .into_client_request()
        .context("failed to build the cloud WebSocket request")?;
    let headers = request.headers_mut();
    let protocols = format!(
        "codex-app-server, codex-client.desktop, openai-bearer.{}",
        credentials.access_token
    );
    headers.insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(&protocols)
            .map_err(|_| anyhow!("the access token is not a valid header value"))?,
    );
    headers.insert(
        "X-OpenAI-Product-Sku",
        HeaderValue::from_static(PRODUCT_SKU),
    );
    headers.insert(
        "ChatGPT-Account-Id",
        HeaderValue::from_str(&credentials.account_id)
            .map_err(|_| anyhow!("the account id is not a valid header value"))?,
    );
    headers.insert("originator", HeaderValue::from_static(CLIENT_ORIGINATOR));
    headers.insert(
        "User-Agent",
        HeaderValue::from_str(user_agent)
            .map_err(|_| anyhow!("the user agent is not a valid header value"))?,
    );
    Ok(request)
}

pub(super) fn default_user_agent() -> String {
    if let Ok(agent) = std::env::var("AKRA_DOTS_USER_AGENT")
        && !agent.is_empty()
    {
        return agent;
    }
    let os = if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Mac OS"
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    format!("{CLIENT_ORIGINATOR}/{DEFAULT_CLIENT_VERSION} ({os}; {arch})")
}

/// `~/.codex/auth.json` 의 경로이다. `CODEX_HOME` 이 있으면 그 아래를 쓴다.
pub(crate) fn codex_auth_path() -> Result<PathBuf> {
    if let Some(home) = std::env::var_os("CODEX_HOME").filter(|home| !home.is_empty()) {
        return Ok(PathBuf::from(home).join("auth.json"));
    }
    #[cfg(windows)]
    {
        if let Some(home) = std::env::var_os("USERPROFILE").filter(|home| !home.is_empty()) {
            return Ok(PathBuf::from(home).join(".codex").join("auth.json"));
        }
    }
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .map(|home| home.join(".codex").join("auth.json"))
        .ok_or_else(|| anyhow!("CODEX_HOME is unset and the user home directory is unavailable"))
}

/// ChatGPT 대화 조회(`ChatsPort`)와 그 계정 id 에만 쓰는 codex home 이다. app-server 에는 넘기지 않는다.
pub(crate) const CHATS_CODEX_HOME_ENV: &str = "AKRA_CHATS_CODEX_HOME";

/// ChatGPT 대화 조회가 쓰는 `auth.json` 경로이다. `AKRA_CHATS_CODEX_HOME` 이 있으면 그 아래를 쓰고, 없으면
/// `codex_auth_path()` 와 같다. app-server 의 `CODEX_HOME` 을 빈 폴더로 두고 조회만 실제 토큰을 쓰게 한다 (plan 37 G2).
pub(crate) fn chats_auth_path() -> Result<PathBuf> {
    chats_auth_path_with(std::env::var_os(CHATS_CODEX_HOME_ENV))
}

fn chats_auth_path_with(chats_home: Option<std::ffi::OsString>) -> Result<PathBuf> {
    match chats_home.filter(|home| !home.is_empty()) {
        Some(home) => Ok(PathBuf::from(home).join("auth.json")),
        None => codex_auth_path(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실계정 읽기 확인이다 (D-13 조회만, 모델 턴 없음). CI 는 네트워크·토큰이 없으므로 `#[ignore]` 이다.
    /// 수동 실행: `cargo test --lib cloud_upstream::tests::live_cloud_reads -- --ignored --nocapture`.
    /// `~/.codex/auth.json` 의 토큰으로 클라우드 WS 에 붙어 initialize, thread/list, 첫 스레드의 thread/read 와
    /// thread/turns/list 를 보낸다. 토큰·스레드 내용은 찍지 않고 개수만 센다.
    #[tokio::test]
    #[ignore = "real OpenAI cloud account and network; run manually"]
    async fn live_cloud_reads() {
        ensure_crypto_provider();
        let credentials = load_credentials(&codex_auth_path().expect("auth path")).expect("creds");
        let request = build_cloud_request(&credentials, &default_user_agent()).expect("request");
        let (mut cloud, _response) =
            tokio_tungstenite::connect_async_with_config(request, Some(websocket_config()), false)
                .await
                .expect("the cloud handshake must succeed");

        let init = live_rpc(
            &mut cloud,
            1,
            "initialize",
            serde_json::json!({
                "clientInfo": { "name": "Codex Desktop", "title": "Codex Desktop", "version": DEFAULT_CLIENT_VERSION },
                "experimentalApi": true,
                "requestAttestation": true,
            }),
        )
        .await;
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        cloud
            .send(Message::text(r#"{"jsonrpc":"2.0","method":"initialized"}"#))
            .await
            .expect("initialized");

        let list = live_rpc(
            &mut cloud,
            2,
            "thread/list",
            serde_json::json!({ "limit": 20 }),
        )
        .await;
        let threads = list["result"]["data"]
            .as_array()
            .expect("thread/list returns data");
        eprintln!("live: thread/list returned {} threads", threads.len());
        assert!(list.get("result").is_some(), "thread/list failed: {list}");

        if let Some(first) = threads.first() {
            let thread_id = first["id"].as_str().expect("thread id");
            let read = live_rpc(
                &mut cloud,
                3,
                "thread/read",
                serde_json::json!({ "threadId": thread_id, "includeTurns": false }),
            )
            .await;
            eprintln!(
                "live: thread/read {} -> result={}",
                thread_id,
                read.get("result").is_some()
            );
            let turns = live_rpc(
                &mut cloud,
                4,
                "thread/turns/list",
                serde_json::json!({ "threadId": thread_id, "limit": 5, "sortDirection": "desc", "itemsView": "full" }),
            )
            .await;
            eprintln!(
                "live: thread/turns/list -> result={}, error={}",
                turns.get("result").is_some(),
                turns
                    .get("error")
                    .map(|error| error.to_string())
                    .unwrap_or_default()
            );
            assert!(read.get("result").is_some(), "thread/read failed: {read}");
            assert!(
                turns.get("result").is_some(),
                "thread/turns/list failed: {turns}"
            );
        }
        let _ = cloud.close(None).await;
    }

    /// Akra Desktop 이 실제로 보내는 요청 모양을 실계정으로 확인한다 (G2 의 일부). 모델 턴과 쓰기는 없다.
    /// 1. Desktop 의 `initialize`(clientInfo `akra-desktop`)와 `thread/list`(limit 100, useStateDbOnly) 를 보낸다.
    /// 2. 쓰기 method 는 없는 thread id 로 보낸다. 서버가 "모르는 method"(-32601)로 답하면 지원하지 않는 것이고,
    ///    thread 를 찾지 못했다는 오류로 답하면 method 는 있는 것이다. 없는 thread 이므로 아무것도 바뀌지 않는다.
    ///
    /// 수동 실행: `cargo test --lib cloud_upstream::tests::live_desktop_requests -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "real OpenAI cloud account and network; run manually"]
    async fn live_desktop_requests() {
        const MISSING_THREAD: &str = "00000000-0000-4000-8000-000000000000";
        ensure_crypto_provider();
        let credentials = load_credentials(&codex_auth_path().expect("auth path")).expect("creds");
        let request = build_cloud_request(&credentials, &default_user_agent()).expect("request");
        let (mut cloud, _response) =
            tokio_tungstenite::connect_async_with_config(request, Some(websocket_config()), false)
                .await
                .expect("the cloud handshake must succeed");

        let init = live_rpc(
            &mut cloud,
            1,
            "initialize",
            serde_json::json!({
                "clientInfo": { "name": "akra-desktop", "title": "Akra Desktop", "version": "0.0.0" },
                "capabilities": { "experimentalApi": false, "requestAttestation": false },
            }),
        )
        .await;
        eprintln!("live: initialize(akra-desktop) -> {}", outcome(&init));
        assert!(
            init.get("result").is_some(),
            "initialize failed: {}",
            outcome(&init)
        );
        cloud
            .send(Message::text(r#"{"jsonrpc":"2.0","method":"initialized"}"#))
            .await
            .expect("initialized");

        let list = live_rpc(
            &mut cloud,
            2,
            "thread/list",
            serde_json::json!({ "limit": 100, "useStateDbOnly": true }),
        )
        .await;
        eprintln!(
            "live: thread/list(limit 100, useStateDbOnly) -> {} ({} threads)",
            outcome(&list),
            list["result"]["data"].as_array().map_or(0, Vec::len)
        );
        assert!(
            list.get("result").is_some(),
            "thread/list failed: {}",
            outcome(&list)
        );

        let probes = [
            (
                "thread/read",
                serde_json::json!({ "threadId": MISSING_THREAD, "includeTurns": false }),
            ),
            (
                "thread/resume",
                serde_json::json!({ "threadId": MISSING_THREAD, "excludeTurns": true }),
            ),
            (
                "turn/start",
                serde_json::json!({ "threadId": MISSING_THREAD, "input": [] }),
            ),
            (
                "turn/steer",
                serde_json::json!({ "threadId": MISSING_THREAD, "input": [], "expectedTurnId": MISSING_THREAD }),
            ),
            (
                "turn/interrupt",
                serde_json::json!({ "threadId": MISSING_THREAD, "turnId": MISSING_THREAD }),
            ),
            (
                "thread/unsubscribe",
                serde_json::json!({ "threadId": MISSING_THREAD }),
            ),
        ];
        for (index, (method, params)) in probes.into_iter().enumerate() {
            let response = live_rpc(&mut cloud, 10 + index as i64, method, params).await;
            eprintln!("live: {method}(missing thread) -> {}", outcome(&response));
            // 서버가 method 를 알면 "thread 없음"으로 답하거나 성공한다. "모르는 method"(-32601)이면 이 시험이
            // 확인하려는 지원이 사라진 것이다.
            assert_ne!(
                response["error"]["code"],
                serde_json::json!(-32601),
                "the cloud no longer knows {method}: {}",
                outcome(&response)
            );
        }
        let _ = cloud.close(None).await;
    }

    /// 다리 전체를 실계정으로 확인한다: `open_session` -> 안쪽 WS -> 가드와 중계 -> 클라우드. Gateway 세션이 하는
    /// 것과 같은 길이다. 읽기는 클라우드까지 가고, 허용 목록 밖 method 는 다리가 거절한다. 모델 턴과 쓰기는 없다.
    ///
    /// 수동 실행: `cargo test --lib cloud_upstream::tests::live_bridge_session -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "real OpenAI cloud account and network; run manually"]
    async fn live_bridge_session() {
        let upstream = CloudGatewayUpstream::new(codex_auth_path().expect("auth path"));
        let stream = upstream.open_session().expect("the bridge session opens");
        let (mut client, _response) = tokio_tungstenite::client_async("ws://localhost/rpc", stream)
            .await
            .expect("the inner handshake must succeed");

        let init = live_rpc(
            &mut client,
            1,
            "initialize",
            serde_json::json!({
                "clientInfo": { "name": "akra-desktop", "title": "Akra Desktop", "version": "0.0.0" },
                "capabilities": { "experimentalApi": false, "requestAttestation": false },
            }),
        )
        .await;
        eprintln!("live: bridge initialize -> {}", outcome(&init));
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        client
            .send(Message::text(r#"{"jsonrpc":"2.0","method":"initialized"}"#))
            .await
            .expect("initialized");

        let list = live_rpc(
            &mut client,
            2,
            "thread/list",
            serde_json::json!({ "limit": 100, "useStateDbOnly": true }),
        )
        .await;
        eprintln!(
            "live: bridge thread/list -> {} ({} threads)",
            outcome(&list),
            list["result"]["data"].as_array().map_or(0, Vec::len)
        );
        assert!(list.get("result").is_some(), "thread/list failed: {list}");

        // 허용 목록 밖 method 는 다리가 답한다. 클라우드의 답이 아니라 다리의 글자인지 본다.
        let refused = live_rpc(&mut client, 3, "turn/addUserMessage", serde_json::json!({})).await;
        eprintln!("live: bridge turn/addUserMessage -> {}", outcome(&refused));
        assert_eq!(refused["error"]["code"], READ_ONLY_REFUSAL_CODE);
        assert!(
            refused["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .contains("the cloud host does not allow")
        );
        let _ = client.close(None).await;
    }

    /// 응답을 한 줄로 줄인다: `ok` 또는 오류의 코드와 서버가 준 글자이다. 결과 내용은 찍지 않는다.
    fn outcome(response: &serde_json::Value) -> String {
        match response.get("error") {
            Some(error) => format!(
                "error {} {}",
                error["code"],
                error["message"].as_str().unwrap_or_default()
            ),
            None => "ok".to_string(),
        }
    }

    /// plan 43 M0 의 정리이다 (실계정 쓰기). dot 이 봉투와 달리 연 Codex 클라우드 세션을 보관한다. 사용자가 허락한
    /// 뒤에만 손으로 돌린다. 클라우드 호스트는 `thread/delete` 를 모른다 (`-32601 unsupported app-server method`,
    /// 2026-12-16 확인). 그래서 되돌릴 수 있는 `thread/archive` 를 쓴다. 보관한 thread 도 `/tbo/{id}/threads` 에는 남는다.
    /// 수동 실행: `AKRA_M0_ARCHIVE_IDS=<id,id,...> cargo test --lib cloud_upstream::tests::live_m0_archive -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "real OpenAI cloud account write; run manually only after the user allows this cleanup"]
    async fn live_m0_archive() {
        let ids: Vec<String> = std::env::var("AKRA_M0_ARCHIVE_IDS")
            .expect("AKRA_M0_ARCHIVE_IDS lists the threads")
            .split(',')
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
            .collect();
        let auth_path = codex_auth_path().expect("auth path");
        ensure_crypto_provider();
        let credentials = load_credentials(&auth_path).expect("creds");
        let request = build_cloud_request(&credentials, &default_user_agent()).expect("request");
        let (mut cloud, _response) =
            tokio_tungstenite::connect_async_with_config(request, Some(websocket_config()), false)
                .await
                .expect("the cloud handshake must succeed");
        let init = live_rpc(
            &mut cloud,
            1,
            "initialize",
            serde_json::json!({
                "clientInfo": { "name": "Codex Desktop", "title": "Codex Desktop", "version": DEFAULT_CLIENT_VERSION },
                "experimentalApi": true,
                "requestAttestation": true,
            }),
        )
        .await;
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        cloud
            .send(Message::text(r#"{"jsonrpc":"2.0","method":"initialized"}"#))
            .await
            .expect("initialized");
        for (index, id) in ids.iter().enumerate() {
            let archived = live_rpc(
                &mut cloud,
                2 + index as i64,
                "thread/archive",
                serde_json::json!({ "threadId": id }),
            )
            .await;
            eprintln!(
                "m0 archive {id}: result={} error={}",
                archived
                    .get("result")
                    .map(|r| r.to_string())
                    .unwrap_or_default(),
                archived
                    .get("error")
                    .map(|e| e.to_string())
                    .unwrap_or_default()
            );
        }
        let _ = cloud.close(None).await;
    }

    /// plan 43 M0 의 조사이다 (읽기만, 모델 턴 없음). dot 이 Codex 없이 자체 subagent 를 쓸 때 그것을 보여 줄 API
    /// 칸을 찾는다: dot 항목의 모든 칸, `/tbo/{id}/threads`, `/tbo/{id}/root-thread`, 최근 메시지의
    /// `message_metadata` 와 `inspector_url` 경로, root thread 의 턴 항목 종류. 메시지 글은 찍지 않는다.
    /// 수동 실행: `AKRA_M0_DOT=<dot 이름> cargo test --lib cloud_upstream::tests::live_m0_inspect -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "real OpenAI cloud account and network; run manually"]
    async fn live_m0_inspect() {
        let dot_name = std::env::var("AKRA_M0_DOT").expect("AKRA_M0_DOT names the dot");
        let auth_path = codex_auth_path().expect("auth path");
        let dots = super::super::cloud_dots::CloudDotsRestAdapter::new(auth_path.clone());
        let get = |url: String, label: &str| -> serde_json::Value {
            match dots.get(&url, label) {
                Ok(body) => serde_json::from_str(&body).unwrap_or(serde_json::Value::Null),
                Err(error) => serde_json::json!({ "error": error.to_string() }),
            }
        };
        let base = "https://chatgpt.com/backend-api";
        let list = get(format!("{base}/tbo"), "dots list");
        let dot = list["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|dot| dot["display_name"] == dot_name.as_str())
            .cloned()
            .expect("the named dot must be listed");
        let dot_id = dot["id"].as_str().expect("dot id").to_string();
        let mut summary = dot.clone();
        if let Some(map) = summary.as_object_mut() {
            // 큰 글 칸은 길이만 남긴다.
            for value in map.values_mut() {
                if let Some(text) = value.as_str()
                    && text.chars().count() > 80
                {
                    *value = serde_json::json!(format!("<{} chars>", text.chars().count()));
                }
            }
        }
        // 서명된 avatar 주소가 들어 있으므로 열쇠와 모델 칸만 찍는다.
        eprintln!(
            "m0 dot item keys: {:?}",
            summary
                .as_object()
                .map(|map| map.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        );
        eprintln!(
            "m0 dot model: options={} picker={} preference={}",
            summary["model_options"], summary["model_picker_enabled"], summary["model_preference"]
        );
        // 모든 쪽을 따라가며 숨은(dot 이 관리하는, 사용자에게 안 보이는) thread 가 있는지 본다.
        let mut cursor: Option<String> = None;
        for page in 0..10 {
            let url = match &cursor {
                Some(cursor) => format!(
                    "{base}/tbo/{dot_id}/threads?cursor={}",
                    cursor
                        .bytes()
                        .map(|byte| match byte {
                            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' =>
                                (byte as char).to_string(),
                            _ => format!("%{byte:02X}"),
                        })
                        .collect::<String>()
                ),
                None => format!("{base}/tbo/{dot_id}/threads"),
            };
            let threads = get(url, "dot threads");
            for item in threads["items"].as_array().into_iter().flatten() {
                eprintln!(
                    "m0 dot thread page={page} {} parent={} managed={} visible={} attached={}",
                    item["thread_id"],
                    item["parent_thread_id"],
                    item["is_dot_managed"],
                    item["is_user_visible"],
                    item["attached_at"]
                );
            }
            if threads.get("error").is_some() {
                eprintln!("m0 dot threads page={page} error={}", threads["error"]);
            }
            match threads["cursor"].as_str() {
                Some(next) if !next.is_empty() && cursor.as_deref() != Some(next) => {
                    cursor = Some(next.to_string())
                }
                _ => break,
            }
        }
        let root = get(
            format!("{base}/tbo/{dot_id}/root-thread"),
            "dot root thread",
        );
        eprintln!("m0 dot root-thread: {root}");

        let room_id = dot["messaging_room_id"].as_str().expect("room").to_string();
        let room = get(
            format!(
                "{}/{room_id}/messages?limit=12",
                super::super::cloud_dots::ROOMS_URL
            ),
            "dots room messages",
        );
        let mut messages = room["items"].as_array().cloned().unwrap_or_default();
        messages.sort_by(|first, second| {
            first["created_at"]
                .as_str()
                .cmp(&second["created_at"].as_str())
        });
        for message in &messages {
            let inspector = message["inspector_url"]
                .as_str()
                .map(|url| url.split('?').next().unwrap_or_default().to_string());
            eprintln!(
                "  {} request_id={} metadata={} inspector_path={inspector:?} attachments={:?}",
                message["created_at"],
                message["request_id"].is_string(),
                message["message_metadata"],
                message["content"]["attachments"]
                    .as_array()
                    .map(|items| items
                        .iter()
                        .map(|item| item["type"].as_str().unwrap_or("?").to_string())
                        .collect::<Vec<_>>())
                    .unwrap_or_default()
            );
        }

        let root_thread = root["root_thread_id"]
            .as_str()
            .or(dot["active_root_thread_id"].as_str())
            .map(str::to_string);
        let Some(root_thread) = root_thread else {
            eprintln!("m0 no root thread");
            return;
        };
        ensure_crypto_provider();
        let credentials = load_credentials(&auth_path).expect("creds");
        let request = build_cloud_request(&credentials, &default_user_agent()).expect("request");
        let (mut cloud, _response) =
            tokio_tungstenite::connect_async_with_config(request, Some(websocket_config()), false)
                .await
                .expect("the cloud handshake must succeed");
        let init = live_rpc(
            &mut cloud,
            1,
            "initialize",
            serde_json::json!({
                "clientInfo": { "name": "Codex Desktop", "title": "Codex Desktop", "version": DEFAULT_CLIENT_VERSION },
                "experimentalApi": true,
                "requestAttestation": true,
            }),
        )
        .await;
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        cloud
            .send(Message::text(r#"{"jsonrpc":"2.0","method":"initialized"}"#))
            .await
            .expect("initialized");
        let read = live_rpc(
            &mut cloud,
            2,
            "thread/read",
            serde_json::json!({ "threadId": root_thread, "includeTurns": false }),
        )
        .await;
        let thread = &read["result"]["thread"];
        eprintln!(
            "m0 root thread: source={} originator={} threadSource={} model={} effort={} status={} error={}",
            thread["source"],
            thread["originator"],
            thread["threadSource"],
            thread["model"],
            thread["reasoningEffort"],
            thread["status"],
            read.get("error").map(|e| e.to_string()).unwrap_or_default()
        );
        let turns = live_rpc(
            &mut cloud,
            3,
            "thread/turns/list",
            serde_json::json!({ "threadId": root_thread, "limit": 5, "sortDirection": "desc", "itemsView": "full" }),
        )
        .await;
        for turn in turns["result"]["data"].as_array().into_iter().flatten() {
            let mut kinds = std::collections::BTreeMap::<String, usize>::new();
            for item in turn["items"].as_array().into_iter().flatten() {
                *kinds
                    .entry(item["type"].as_str().unwrap_or("?").to_string())
                    .or_default() += 1;
            }
            eprintln!(
                "m0 root turn: status={} startedAt={} completedAt={} items={kinds:?}",
                turn["status"], turn["startedAt"], turn["completedAt"]
            );
        }
        eprintln!(
            "m0 root turns: count={} error={}",
            turns["result"]["data"]
                .as_array()
                .map(Vec::len)
                .unwrap_or(0),
            turns
                .get("error")
                .map(|e| e.to_string())
                .unwrap_or_default()
        );
        let _ = cloud.close(None).await;
    }

    /// plan 43 M0 의 관찰이다 (읽기만, 모델 턴 없음). 대화 글의 표식을 쓰지 않고 API 의 칸으로만 따라간다.
    /// 1. 내가 정한 `request_id` 로 방에서 내 메시지를 찾는다 (보낸 메시지에 그 값이 남는다).
    /// 2. 그 뒤의 dot 메시지마다 `turn_trigger` 와 `reply_to`, thread 첨부(`{type: "thread", thread_id, host_id}`)를 본다.
    /// 3. 첨부의 thread 는 dot 이 연 Codex 클라우드 세션이다. 위임의 목적(무료인 dot 자체 subagent)에 어긋나므로 이것이
    ///    보이면 그 시도는 실패이다. 그 턴의 `subAgentActivity` 로 Codex subagent 의 모델, effort, 실행 구간도 찍는다.
    /// 첨부가 없으면 dot 이 자체 subagent 로 일한 것이다. 그 subagent 는 API 로 보이지 않는다 (2026-12-16 확인).
    /// 그때 결과는 내 메시지를 `reply_to` 로 가리키는 dot 메시지들이다 (`reply_to_mine`).
    /// 수동 실행: `AKRA_M0_DOT=<dot 이름> AKRA_M0_REQUEST_ID=<보낸 request_id> AKRA_M0_MODEL=gpt-6.3-astra AKRA_M0_EFFORT=high
    /// [AKRA_M0_TAIL=1] [AKRA_M0_DUMP_TEXT=<저장소 밖 파일>] [AKRA_M0_SHOW_RESULT=1]
    /// cargo test --lib cloud_upstream::tests::live_m0_observe -- --ignored --nocapture`.
    /// 화면에는 글을 찍지 않는다 (`text_marks` 는 결과 표식 단어가 있는지만 보인다). 글은 `AKRA_M0_DUMP_TEXT` 파일에만 쓴다.
    #[tokio::test]
    #[ignore = "real OpenAI cloud account and network; run manually"]
    async fn live_m0_observe() {
        use crate::application::port::outbound::dots_port::DotsPort;
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is required"));
        let dot_name = env("AKRA_M0_DOT");
        let request_id = env("AKRA_M0_REQUEST_ID");
        let (model, effort) = (env("AKRA_M0_MODEL"), env("AKRA_M0_EFFORT"));
        let auth_path = codex_auth_path().expect("auth path");

        // 방: 내 메시지와 그 뒤의 dot 메시지. 방 읽기는 최근 30 개이다.
        let dots = super::super::cloud_dots::CloudDotsRestAdapter::new(auth_path.clone());
        let room_id = dots
            .list_dots()
            .expect("the dot list must load")
            .into_iter()
            .find(|dot| dot.display_name == dot_name)
            .and_then(|dot| dot.messaging_room_id)
            .expect("the named dot must have a message room");
        let body = dots
            .get(
                &format!(
                    "{}/{room_id}/messages?limit=30",
                    super::super::cloud_dots::ROOMS_URL
                ),
                "dots room messages",
            )
            .expect("the room must load");
        let room: serde_json::Value = serde_json::from_str(&body).expect("room json");
        let mut messages: Vec<serde_json::Value> =
            room["items"].as_array().cloned().unwrap_or_default();
        messages.sort_by(|first, second| {
            first["created_at"]
                .as_str()
                .cmp(&second["created_at"].as_str())
        });
        // `AKRA_M0_TAIL=1`: 보내기 전에 방 상태만 본다. 최근 메시지의 시각과 API 칸만 찍고 끝낸다.
        if std::env::var("AKRA_M0_TAIL").is_ok() {
            for message in messages.iter().rev().take(10).rev() {
                eprintln!(
                    "  {} request_id={} trigger={} chars={} attachments={}",
                    message["created_at"],
                    message["request_id"].is_string(),
                    message["message_metadata"]["turn_trigger"],
                    message["content"]["text"]
                        .as_str()
                        .map(|text| text.chars().count())
                        .unwrap_or(0),
                    message["content"]["attachments"]
                        .as_array()
                        .map(Vec::len)
                        .unwrap_or(0)
                );
            }
            return;
        }
        let mine = messages
            .iter()
            .position(|message| message["request_id"].as_str() == Some(request_id.as_str()))
            .expect("my message must be among the last 30 room messages");
        let my_author = messages[mine]["account_user_id"].clone();
        eprintln!("m0 my message: at={}", messages[mine]["created_at"]);
        let my_sent_unix = messages[mine]["created_at"]
            .as_str()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp());
        let mut work_threads = Vec::new();
        for message in &messages[mine + 1..] {
            let from_me = message["account_user_id"] == my_author;
            // 사람이 화면에서 보낸 메시지도 request_id 를 가진다. 순서로 끊지 않고 건너뛴다. 작업 thread 는 아래에서
            // 첫 입력이 봉투와 맞는지로 고른다.
            if from_me && message["request_id"].is_string() {
                eprintln!(
                    "  {} another request from my account: skip",
                    message["created_at"]
                );
                continue;
            }
            let threads: Vec<String> = message["content"]["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|attachment| attachment["type"] == "thread")
                .filter_map(|attachment| attachment["thread_id"].as_str().map(str::to_string))
                .collect();
            // 글은 찍지 않고 결과의 표식 단어가 있는지만 본다 (Codex 없이 dot 이 방에 바로 답할 때 결과를 가린다).
            let text = message["content"]["text"].as_str().unwrap_or_default();
            let text_marks: Vec<bool> = std::env::var("AKRA_M0_TEXT_MARKS")
                .unwrap_or_else(|_| "workflow,docs/plan".to_string())
                .split(',')
                .map(|mark| text.contains(mark))
                .collect();
            eprintln!(
                "  {} from_me={from_me} trigger={} reply_to_mine={} chars={} thread_attachments={} text_marks={text_marks:?}",
                message["created_at"],
                message["message_metadata"]["turn_trigger"],
                message["reply_to"]["message_id"] == messages[mine]["id"],
                text.chars().count(),
                threads.len()
            );
            if !from_me {
                work_threads.extend(threads);
                // 3-c 판정용: Codex 없이 dot 이 방에 바로 낸 결과 글을 저장소 밖 파일에 모은다.
                if let Ok(path) = std::env::var("AKRA_M0_DUMP_TEXT") {
                    use std::io::Write as _;
                    let mut file = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)
                        .expect("the dump file must open");
                    writeln!(
                        file,
                        "===== {} trigger={}\n{text}\n",
                        message["created_at"], message["message_metadata"]["turn_trigger"]
                    )
                    .expect("the dump must write");
                }
            }
        }

        ensure_crypto_provider();
        let credentials = load_credentials(&auth_path).expect("creds");
        let request = build_cloud_request(&credentials, &default_user_agent()).expect("request");
        let (mut cloud, _response) =
            tokio_tungstenite::connect_async_with_config(request, Some(websocket_config()), false)
                .await
                .expect("the cloud handshake must succeed");
        let init = live_rpc(
            &mut cloud,
            1,
            "initialize",
            serde_json::json!({
                "clientInfo": { "name": "Codex Desktop", "title": "Codex Desktop", "version": DEFAULT_CLIENT_VERSION },
                "experimentalApi": true,
                "requestAttestation": true,
            }),
        )
        .await;
        assert!(init.get("result").is_some(), "initialize failed: {init}");
        cloud
            .send(Message::text(r#"{"jsonrpc":"2.0","method":"initialized"}"#))
            .await
            .expect("initialized");

        // 작업 thread: 첨부가 가리킨 thread 이다. subagent 는 그 턴의 `subAgentActivity` 에 있다.
        let mut next_id = 2;
        // subagent thread id -> (경로, 모델, effort, 활동 종류들)
        let mut subagents =
            std::collections::BTreeMap::<String, (String, String, String, Vec<String>)>::new();
        let mut result = None;
        let envelope_mark =
            std::env::var("AKRA_M0_MATCH").unwrap_or_else(|_| "akra-desktop".to_string());
        let mut chosen = false;
        for thread_id in &work_threads {
            let read = live_rpc(
                &mut cloud,
                next_id,
                "thread/read",
                serde_json::json!({ "threadId": thread_id, "includeTurns": false }),
            )
            .await;
            let turns = live_rpc(
                &mut cloud,
                next_id + 1,
                "thread/turns/list",
                serde_json::json!({ "threadId": thread_id, "limit": 50, "sortDirection": "asc", "itemsView": "full" }),
            )
            .await;
            next_id += 2;
            let thread = &read["result"]["thread"];
            let list = turns["result"]["data"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            // 내 시도의 작업 thread 는 dot 이 넘긴 일(thread 의 preview, 첫 턴의 첫 항목)이 봉투와 맞는 가장 이른
            // 첨부이다. 작업 thread 에는 userMessage 가 없다 (2026-12-16 확인). 다음 시도는 앞 시도가 끝난 뒤에 보낸다.
            let first_item = list
                .first()
                .and_then(|turn| turn["items"].as_array())
                .and_then(|items| items.first())
                .map(|item| item.to_string())
                .unwrap_or_default();
            let preview = thread["preview"].as_str().unwrap_or_default();
            let created_after_mine = thread["createdAt"]
                .as_i64()
                .zip(my_sent_unix)
                .map(|(created, sent)| created >= sent);
            let matches = preview.contains(&envelope_mark) || first_item.contains(&envelope_mark);
            eprintln!(
                "m0 attached thread: preview chars={} preview matches={} first item matches={} created after mine={created_after_mine:?} already chosen={chosen}",
                preview.chars().count(),
                preview.contains(&envelope_mark),
                first_item.contains(&envelope_mark)
            );
            if chosen || !matches {
                continue;
            }
            chosen = true;
            eprintln!(
                "m0 work thread (attachment): originator={} model={} effort={} turns={} statuses={:?} error={}",
                thread["originator"],
                thread["model"],
                thread["reasoningEffort"],
                list.len(),
                list.iter()
                    .map(|turn| turn["status"].as_str().unwrap_or("?"))
                    .collect::<Vec<_>>(),
                read.get("error")
                    .or(turns.get("error"))
                    .map(|error| error.to_string())
                    .unwrap_or_default()
            );
            for item in list
                .iter()
                .flat_map(|turn| turn["items"].as_array().into_iter().flatten())
                .filter(|item| item["type"] == "subAgentActivity")
            {
                let text = |key: &str| item[key].as_str().unwrap_or_default().to_string();
                subagents
                    .entry(text("agentThreadId"))
                    .or_insert_with(|| {
                        (
                            text("agentPath"),
                            text("model"),
                            text("reasoningEffort"),
                            Vec::new(),
                        )
                    })
                    .3
                    .push(text("kind"));
            }
            // 결과: 마지막 완료 턴의 마지막 답.
            if let Some(answer) = list
                .iter()
                .rev()
                .find(|turn| turn["status"] == "completed")
                .and_then(|turn| {
                    turn["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .rev()
                        .find(|item| item["type"] == "agentMessage")
                })
                .and_then(|item| item["text"].as_str())
            {
                result = Some(answer.to_string());
            }
        }

        // subagent 마다 그 thread 의 턴 시각으로 실행 구간을 정한다.
        let mut ranges = Vec::new();
        for (thread_id, (path, agent_model, agent_effort, kinds)) in &subagents {
            let turns = live_rpc(
                &mut cloud,
                next_id,
                "thread/turns/list",
                serde_json::json!({ "threadId": thread_id, "limit": 20, "sortDirection": "asc", "itemsView": "full" }),
            )
            .await;
            next_id += 1;
            let list = turns["result"]["data"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let start = list
                .iter()
                .filter_map(|turn| turn["startedAt"].as_i64())
                .min();
            let end = list
                .iter()
                .filter_map(|turn| turn["completedAt"].as_i64())
                .max();
            eprintln!(
                "m0 subagent {path}: model={agent_model} effort={agent_effort} activity={kinds:?} turns={} start={start:?} end={end:?} error={}",
                list.len(),
                turns
                    .get("error")
                    .map(|error| error.to_string())
                    .unwrap_or_default()
            );
            if let (Some(start), Some(end)) = (start, end) {
                ranges.push((start, end));
            }
        }
        let overlap = ranges.iter().enumerate().any(|(index, first)| {
            ranges
                .iter()
                .skip(index + 1)
                .any(|second| first.0 < second.1 && second.0 < first.1)
        });
        let settings = !subagents.is_empty()
            && subagents.values().all(|(_, agent_model, agent_effort, _)| {
                *agent_model == model && *agent_effort == effort
            });
        if std::env::var("AKRA_M0_SHOW_RESULT").is_ok()
            && let Some(answer) = &result
        {
            eprintln!("{answer}");
        }
        eprintln!(
            "m0 verdict: attached threads={}, envelope thread chosen={chosen}, subagents={} (>= 2), overlap={overlap}, settings={settings} ({model}, {effort}), api result chars={}",
            work_threads.len(),
            subagents.len(),
            result
                .as_ref()
                .map(|answer| answer.chars().count())
                .unwrap_or(0)
        );
        let _ = cloud.close(None).await;
    }

    /// 요청 하나를 보내고 그 `id` 의 응답이 올 때까지 다른 프레임을 건너뛴다. 알림(`method` 있는 프레임)은 버린다.
    async fn live_rpc<S>(
        cloud: &mut tokio_tungstenite::WebSocketStream<S>,
        id: i64,
        method: &str,
        params: serde_json::Value,
    ) -> serde_json::Value
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let request =
            serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        cloud
            .send(Message::text(request.to_string()))
            .await
            .expect("send request");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let frame = tokio::time::timeout_at(deadline, cloud.next())
                .await
                .expect("the cloud must answer within 30s")
                .expect("the stream stays open")
                .expect("a readable frame");
            if let Message::Text(text) = frame {
                let value: serde_json::Value = serde_json::from_str(text.as_str()).expect("json");
                if value.get("id").and_then(|value| value.as_i64()) == Some(id) {
                    return value;
                }
            }
        }
    }

    fn token_with_claims(claims: &serde_json::Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        format!("{header}.{payload}.")
    }

    /// 저장소 관례대로 고유 임시 경로를 만든다(외부 crate 없이). 테스트 끝에 상위 폴더를 지운다.
    struct TempAuthFile {
        directory: PathBuf,
        path: PathBuf,
    }

    impl TempAuthFile {
        fn write(contents: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let unique = format!(
                "akra-dots-cloud-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            let directory = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&directory).expect("temp dir");
            let path = directory.join("auth.json");
            std::fs::write(&path, contents).expect("write auth file");
            Self { directory, path }
        }
    }

    impl Drop for TempAuthFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn the_chats_codex_home_overrides_only_the_chats_auth_path() {
        let chats_home = std::env::temp_dir().join("akra-chats-codex-home-fixture");
        assert_eq!(
            chats_auth_path_with(Some(chats_home.clone().into_os_string())).expect("chats path"),
            chats_home.join("auth.json")
        );
        let fallback = codex_auth_path().expect("auth path");
        assert_eq!(chats_auth_path_with(None).expect("chats path"), fallback);
        assert_eq!(
            chats_auth_path_with(Some(std::ffi::OsString::new())).expect("chats path"),
            fallback
        );
    }

    #[test]
    fn the_account_id_comes_from_the_openai_auth_claim_first() {
        let token = token_with_claims(&serde_json::json!({
            "https://api.openai.com/auth": { "chatgpt_account_id": "acc-nested" },
            "chatgpt_account_id": "acc-top",
        }));
        assert_eq!(account_id_from_token(&token).as_deref(), Some("acc-nested"));
    }

    #[test]
    fn the_account_id_falls_back_to_the_top_level_claim() {
        let token = token_with_claims(&serde_json::json!({ "chatgpt_account_id": "acc-top" }));
        assert_eq!(account_id_from_token(&token).as_deref(), Some("acc-top"));
    }

    #[test]
    fn a_token_without_an_account_claim_has_no_account_id() {
        let token = token_with_claims(&serde_json::json!({ "sub": "user" }));
        assert_eq!(account_id_from_token(&token), None);
    }

    #[test]
    fn the_request_carries_the_desktop_identity_and_the_bearer_subprotocol() {
        let credentials = CloudCredentials {
            access_token: "header.payload.signature".to_string(),
            account_id: "acc-1".to_string(),
        };
        let request = build_cloud_request(&credentials, "Codex Desktop/1.2.3 (Mac OS; arm64)")
            .expect("request builds");
        let headers = request.headers();
        assert_eq!(
            headers.get("Sec-WebSocket-Protocol").unwrap(),
            "codex-app-server, codex-client.desktop, openai-bearer.header.payload.signature"
        );
        assert_eq!(headers.get("X-OpenAI-Product-Sku").unwrap(), "codex");
        assert_eq!(headers.get("ChatGPT-Account-Id").unwrap(), "acc-1");
        assert_eq!(headers.get("originator").unwrap(), "Codex Desktop");
        assert_eq!(
            headers.get("User-Agent").unwrap(),
            "Codex Desktop/1.2.3 (Mac OS; arm64)"
        );
    }

    #[test]
    fn loading_credentials_needs_an_access_token() {
        let auth = TempAuthFile::write(r#"{"tokens":{"account_id":"acc-1"}}"#);
        // CloudCredentials 는 토큰을 담으므로 Debug 를 붙이지 않는다. expect_err 대신 match 로 본다.
        let error = match load_credentials(&auth.path) {
            Err(error) => error,
            Ok(_) => panic!("missing token must be an error"),
        };
        assert!(format!("{error:#}").contains("access token"), "{error:#}");
    }

    #[test]
    fn loading_credentials_reads_the_token_and_the_account_id() {
        let token = token_with_claims(&serde_json::json!({
            "https://api.openai.com/auth": { "chatgpt_account_id": "acc-nested" }
        }));
        let contents =
            serde_json::to_string(&serde_json::json!({ "tokens": { "access_token": token } }))
                .unwrap();
        let auth = TempAuthFile::write(&contents);
        let credentials = load_credentials(&auth.path).expect("credentials load");
        assert_eq!(credentials.account_id, "acc-nested");
    }

    #[test]
    fn allowed_requests_and_responses_go_to_the_cloud() {
        for text in [
            // 읽기
            r#"{"jsonrpc":"2.0","id":1,"method":"thread/list","params":{}}"#,
            r#"{"jsonrpc":"2.0","method":"initialized"}"#,
            // 대화 쓰기 (사용자 허락 뒤)
            r#"{"jsonrpc":"2.0","id":2,"method":"turn/start","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"turn/steer","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"thread/resume","params":{}}"#,
            // 응답: 오류와, 클라우드 서버 요청(승인)에 대한 result
            r#"{"jsonrpc":"2.0","id":7,"error":{"code":-32601,"message":"no"}}"#,
            r#"{"jsonrpc":"2.0","id":8,"result":{"decision":"accept"}}"#,
        ] {
            assert_eq!(
                route_client_frame(text),
                ClientFrameRoute::Forward,
                "{text}"
            );
        }
    }

    #[test]
    fn a_method_outside_the_allowlist_is_refused_with_its_id() {
        // 공개 프로토콜에 없거나 대화에 필요 없는 method 이다.
        for method in ["turn/addUserMessage", "thread/start", "getAuthStatus"] {
            let text = format!(r#"{{"jsonrpc":"2.0","id":"a-1","method":"{method}"}}"#);
            let ClientFrameRoute::Refuse(response) = route_client_frame(&text) else {
                panic!("{method} must be refused");
            };
            let response: serde_json::Value = serde_json::from_str(&response).unwrap();
            assert_eq!(response["id"], "a-1");
            assert_eq!(response["error"]["code"], READ_ONLY_REFUSAL_CODE);
            assert!(
                response["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains(method)
            );
        }
    }

    #[test]
    fn frames_that_cannot_be_refused_are_dropped() {
        for text in [
            // 허용 목록에 없는 알림(답할 id 없음), method·result·error 가 모두 없는 프레임, JSON 아닌 글자.
            r#"{"jsonrpc":"2.0","method":"turn/addUserMessage"}"#,
            r#"{"jsonrpc":"2.0","id":3}"#,
            "not json",
        ] {
            assert_eq!(route_client_frame(text), ClientFrameRoute::Drop, "{text}");
        }
    }

    #[test]
    fn only_a_login_rejection_closes_with_policy() {
        use tokio_tungstenite::tungstenite::http::Response;
        let http = |status: u16| {
            WsError::Http(Box::new(
                Response::builder().status(status).body(None).unwrap(),
            ))
        };
        for status in [401, 403] {
            let frame = connect_failure_close(&http(status)).expect("login rejection");
            assert_eq!(frame.code, CloseCode::Policy);
            assert_eq!(frame.reason.as_str(), LOGIN_REJECTED_REASON);
        }
        assert!(connect_failure_close(&http(503)).is_none());
        assert!(connect_failure_close(&WsError::ConnectionClosed).is_none());
    }

    type DuplexSocket = tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>;

    /// 인메모리 WebSocket 한 쌍이다: (client, server).
    async fn socket_pair() -> (DuplexSocket, DuplexSocket) {
        let (client_io, server_io) = tokio::io::duplex(1 << 16);
        let (client, server) = tokio::join!(
            tokio_tungstenite::client_async("ws://localhost/", client_io),
            tokio_tungstenite::accept_async(server_io),
        );
        (
            client.expect("client handshake").0,
            server.expect("server handshake"),
        )
    }

    async fn next_json(socket: &mut DuplexSocket) -> serde_json::Value {
        loop {
            if let Message::Text(text) = socket.next().await.expect("frame").expect("read") {
                return serde_json::from_str(text.as_str()).expect("json");
            }
        }
    }

    #[tokio::test]
    async fn the_relay_forwards_allowed_writes_and_refuses_the_rest() {
        let (mut client, inner) = socket_pair().await;
        let (cloud, mut fake_cloud) = socket_pair().await;
        let relay_task = tokio::spawn(relay(inner, cloud, KEEPALIVE));

        // 허용 밖(비공개 method): 클라우드로 가지 않고 거절된다.
        let refused = r#"{"jsonrpc":"2.0","id":1,"method":"turn/addUserMessage","params":{}}"#;
        // 허용된 대화 쓰기: 클라우드로 전달된다.
        let allowed = r#"{"jsonrpc":"2.0","id":2,"method":"turn/start","params":{}}"#;
        client.send(Message::text(refused)).await.unwrap();
        client.send(Message::text(allowed)).await.unwrap();

        // 클라우드가 처음 받는 글자는 허용된 turn/start 이다. 거절된 요청은 오지 않았다.
        assert_eq!(next_json(&mut fake_cloud).await["method"], "turn/start");
        fake_cloud
            .send(Message::text(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#))
            .await
            .unwrap();

        let refusal = next_json(&mut client).await;
        assert_eq!(refusal["id"], 1);
        assert_eq!(refusal["error"]["code"], READ_ONLY_REFUSAL_CODE);
        assert_eq!(next_json(&mut client).await["id"], 2);

        client.close(None).await.unwrap();
        relay_task.await.unwrap();
    }

    #[tokio::test]
    async fn the_relay_ends_when_the_cloud_stays_silent() {
        let (_client, inner) = socket_pair().await;
        // 가짜 클라우드는 읽지 않으므로 pong 도 보내지 않는다.
        let (cloud, _fake_cloud) = socket_pair().await;
        let keepalive = Keepalive {
            ping_every: Duration::from_millis(10),
            silence_limit: Duration::from_millis(50),
        };
        tokio::time::timeout(Duration::from_secs(5), relay(inner, cloud, keepalive))
            .await
            .expect("the relay must end by itself");
    }
}
