//! 가짜 페이지 운전기와 가짜 대화 기록으로 여는 shim 과, 그 WebSocket client 이다.
use super::ChatgptShimGatewayUpstream;
use super::turn::TurnLinks;
use crate::application::port::outbound::agent_backend_port::Observation;
use crate::application::port::outbound::chat_page_driver_port::{
    ApprovalDecision, ApprovalOutcome, ChatPageApproval, ChatPageDriverPort, ChatPageResult,
    ChatPageStopScope, ChatPageStopState, ChatPageSubmit,
};
use crate::application::port::outbound::chats_port::{
    ChatContentKind, ChatConversation, ChatRecord, ChatRecordMessage, ChatSummary, ChatsError,
    ChatsPort, ChatsRead,
};
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamStream,
};
use crate::domain::delegation::{AccountMatch, ChatBackendStatus};
use anyhow::{Result, bail};
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

pub const CHAT_URL: &str = "https://chatgpt.com/c/00000000-0000-0000-0000-0000000000c1";

pub const RECORD_ANSWER: &str = "**record** answer";

pub const DOM_ANSWER: &str = "record answer (DOM)";

pub const MARKER: &str = "[akra-chat:00000000-0000-4000-8000-000000000001]";

/// The page driver. It records every send and answers from a script.
pub struct FakeDriver {
    pub status: Mutex<ChatBackendStatus>,
    pub identity_queries: Mutex<usize>,
    pub account: Option<String>,
    pub has_owner: bool,
    pub submit_fails: Mutex<bool>,
    pub observe_fails: Mutex<bool>,
    pub stop_fails: Mutex<bool>,
    /// The answers of the next account checks, before `status`.
    pub account_checks: Mutex<VecDeque<AccountMatch>>,
    /// The number of next result reads that fail.
    pub result_failures: Mutex<u32>,
    /// `(request id, instruction, session)` of every send.
    submits: Mutex<Vec<(String, String, Value)>>,
    pub model_choices: Mutex<Vec<(Option<String>, Option<u32>)>>,
    pub images:
        Mutex<Vec<Vec<crate::application::port::outbound::chat_page_driver_port::ChatPageImage>>>,
    pub connectors: Mutex<Vec<Option<String>>>,
    /// Observations to give in order. When empty, the answer is complete.
    script: Mutex<VecDeque<Value>>,
    pub observed: Mutex<Vec<String>>,
    pub stops: Mutex<Vec<String>>,
    /// The Web Host profile identity. `Some` binds every account-bound send to its own stop.
    pub stop_host: Mutex<Option<String>>,
    /// The scope of every send.
    pub scopes: Mutex<Vec<Option<ChatPageStopScope>>>,
    pub bound_stops: Mutex<Vec<ChatPageStopScope>>,
    /// Answers of the next bound stops. `None` is a lost reply. When empty, the turn is stopped.
    pub bound_answers: Mutex<VecDeque<Option<ChatPageStopState>>>,
    /// The tool approval card the page shows. While it is set, every observation is blocked on it.
    pub card: Mutex<Option<Value>>,
    pub manual: Mutex<bool>,
    /// `(request id, card id, decision)` of every approval choice.
    pub approvals: Mutex<Vec<(String, String, ApprovalDecision)>>,
    pub native_approvals: Mutex<Vec<String>>,
    /// The answer to a choice. A plain click closes the card.
    pub approval_outcome: Mutex<Value>,
}

impl FakeDriver {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut status = ChatBackendStatus::unavailable("unused");
        status.status.state = crate::domain::delegation::BackendState::Ready;
        status.status.reason = None;
        status.account_match = AccountMatch::Match;
        Self {
            status: Mutex::new(status),
            identity_queries: Mutex::new(0),
            account: Some("account-1".into()),
            has_owner: true,
            submit_fails: Mutex::new(false),
            observe_fails: Mutex::new(false),
            stop_fails: Mutex::new(false),
            account_checks: Mutex::default(),
            result_failures: Mutex::default(),
            submits: Mutex::default(),
            model_choices: Mutex::default(),
            images: Mutex::default(),
            connectors: Mutex::default(),
            script: Mutex::default(),
            observed: Mutex::default(),
            stops: Mutex::default(),
            stop_host: Mutex::default(),
            scopes: Mutex::default(),
            bound_stops: Mutex::default(),
            bound_answers: Mutex::default(),
            card: Mutex::default(),
            manual: Mutex::default(),
            approvals: Mutex::default(),
            native_approvals: Mutex::default(),
            approval_outcome: Mutex::new(json!({"clicked": true})),
        }
    }

    pub fn script(&self, observations: impl IntoIterator<Item = Value>) {
        self.script.lock().unwrap().extend(observations);
    }

    pub fn submits(&self) -> Vec<(String, String, Value)> {
        self.submits.lock().unwrap().clone()
    }
}

pub fn observation(value: Value) -> Result<Observation> {
    Ok(serde_json::from_value(value)?)
}

impl ChatPageDriverPort for FakeDriver {
    fn web_host_id(&self) -> Option<String> {
        self.has_owner.then(|| "test-web-host".into())
    }

    fn stop_host_id(&self) -> Option<String> {
        self.stop_host.lock().unwrap().clone()
    }

    fn account_id(&self) -> BoxFuture<'_, Option<String>> {
        Box::pin(async move {
            *self.identity_queries.lock().unwrap() += 1;
            self.account.clone()
        })
    }

    fn status<'a>(
        &'a self,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, crate::application::port::outbound::chat_page_driver_port::ChatPageStatus>
    {
        Box::pin(async move {
            *self.identity_queries.lock().unwrap() += 1;
            let mut backend = self.status.lock().unwrap().clone();
            if let Some(check) = self.account_checks.lock().unwrap().pop_front() {
                backend.account_match = check;
            }
            crate::application::port::outbound::chat_page_driver_port::ChatPageStatus {
                backend,
                retry_at: None,
            }
        })
    }

    fn submit<'a>(&'a self, request: ChatPageSubmit<'a>) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(async move {
            let session = match request.session.selected_url() {
                Some(url) => json!({"mode": "continue", "chatUrl": url}),
                None => json!({"mode": "new"}),
            };
            self.model_choices
                .lock()
                .unwrap()
                .push((request.model.map(str::to_owned), request.effort));
            self.images.lock().unwrap().push(request.images.to_vec());
            self.scopes
                .lock()
                .unwrap()
                .push(request.stop_scope.cloned());
            self.connectors
                .lock()
                .unwrap()
                .push(request.connector.map(|connector| connector.app_id.clone()));
            self.submits.lock().unwrap().push((
                request.request_id.to_string(),
                request.instruction.to_string(),
                session,
            ));
            if *self.submit_fails.lock().unwrap() {
                bail!("Desktop driver closed");
            }
            observation(json!({"delivery": "sending", "phase": "unknown"}))
        })
    }

    fn observe<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(async move {
            self.observed.lock().unwrap().push(request_id.to_string());
            if *self.observe_fails.lock().unwrap() {
                bail!("driver disconnected");
            }
            if *self.manual.lock().unwrap() {
                return observation(json!({
                    "delivery": "observed", "phase": "blocked", "reason": "chat_manual_action",
                    "conversationUrl": CHAT_URL
                }));
            }
            if let Some(card) = self.card.lock().unwrap().clone() {
                return observation(json!({
                    "delivery": "observed", "phase": "blocked", "reason": "chat_approval",
                    "conversationUrl": CHAT_URL, "approval": card,
                }));
            }
            let next = self.script.lock().unwrap().pop_front().unwrap_or_else(
                || json!({"delivery": "observed", "phase": "complete", "conversationUrl": CHAT_URL}),
            );
            observation(next)
        })
    }

    fn read_result<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<ChatPageResult>> {
        Box::pin(async move {
            let mut failures = self.result_failures.lock().unwrap();
            if *failures > 0 {
                *failures -= 1;
                bail!("driver timeout");
            }
            Ok(ChatPageResult {
                text: DOM_ANSWER.to_string(),
                marker: Some(MARKER.to_string()),
            })
        })
    }

    fn stop<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.stops.lock().unwrap().push(request_id.to_string());
            if *self.stop_fails.lock().unwrap() {
                bail!("stop unavailable");
            }
            Ok(())
        })
    }

    fn stop_bound<'a>(
        &'a self,
        scope: &'a ChatPageStopScope,
        _: &'a str,
    ) -> BoxFuture<'a, Result<ChatPageStopState>> {
        Box::pin(async move {
            self.bound_stops.lock().unwrap().push(scope.clone());
            self.bound_answers
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Some(ChatPageStopState::Stopped))
                .ok_or_else(|| anyhow::anyhow!("Desktop driver closed"))
        })
    }

    fn resolve_approval<'a>(
        &'a self,
        approval: ChatPageApproval<'a>,
    ) -> BoxFuture<'a, Result<ApprovalOutcome>> {
        Box::pin(async move {
            if approval.confirmation.is_some() {
                self.native_approvals
                    .lock()
                    .unwrap()
                    .push(approval.card_id.to_string());
            }
            self.approvals.lock().unwrap().push((
                approval.request_id.to_string(),
                approval.card_id.to_string(),
                approval.decision,
            ));
            let outcome: ApprovalOutcome =
                serde_json::from_value(self.approval_outcome.lock().unwrap().clone())?;
            if outcome.clicked && outcome.reason.is_none() {
                *self.card.lock().unwrap() = None;
            }
            Ok(outcome)
        })
    }
}

/// The conversation record reader (bearer). It can be rate limited.
#[derive(Default)]
pub struct FakeChats {
    pub limited: Mutex<bool>,
    pub reads: Mutex<Vec<String>>,
    pub override_record: Mutex<Option<ChatRecord>>,
    pub read_gate: Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            std::sync::mpsc::Receiver<()>,
        )>,
    >,
}

pub fn record_message(role: &str, text: &str) -> ChatRecordMessage {
    ChatRecordMessage {
        id: format!("{role}-{text}"),
        role: role.to_string(),
        kind: ChatContentKind::Text,
        text: text.to_string(),
        thoughts: Vec::new(),
        recipient: None,
        tool_call: None,
        end_turn: Some(true),
        hidden: false,
    }
}

impl ChatsPort for FakeChats {
    fn list_chats(&self) -> Result<ChatsRead<Vec<ChatSummary>>, ChatsError> {
        unreachable!("the shim reads records only")
    }

    fn read_chat(&self, _: &str) -> Result<ChatsRead<ChatConversation>, ChatsError> {
        unreachable!("the shim reads records only")
    }

    fn read_chat_record(&self, id: &str) -> Result<ChatRecord, ChatsError> {
        self.reads.lock().unwrap().push(id.to_string());
        if let Some((entered, release)) = self.read_gate.lock().unwrap().take() {
            let _ = entered.send(());
            let _ = release.recv_timeout(Duration::from_secs(10));
        }
        if let Some(record) = self.override_record.lock().unwrap().take() {
            return Ok(record);
        }
        if *self.limited.lock().unwrap() {
            return Err(ChatsError::RateLimited {
                retry_after_seconds: Some(30),
            });
        }
        Ok(ChatRecord {
            id: id.to_string(),
            title: "t".into(),
            messages: vec![
                record_message("user", &format!("{MARKER}\n\nhello")),
                record_message("assistant", RECORD_ANSWER),
            ],
            truncated: false,
        })
    }
}

pub struct Shim {
    pub upstream: ChatgptShimGatewayUpstream,
    pub driver: Arc<FakeDriver>,
    pub chats: Arc<FakeChats>,
}

pub fn open_shim(directory: &std::path::Path) -> Shim {
    open_shim_with(directory, FakeDriver::new())
}

pub fn open_shim_with(directory: &std::path::Path, driver: FakeDriver) -> Shim {
    open_shim_links(directory, driver, |_| {})
}

pub fn open_shim_links(
    directory: &std::path::Path,
    driver: FakeDriver,
    configure: impl FnOnce(&mut TurnLinks),
) -> Shim {
    let driver = Arc::new(driver);
    let chats = Arc::new(FakeChats::default());
    let mut links = TurnLinks::new(driver.clone(), chats.clone());
    links.poll = Duration::from_millis(5);
    configure(&mut links);
    let upstream = ChatgptShimGatewayUpstream::with_links(directory, links).unwrap();
    Shim {
        upstream,
        driver,
        chats,
    }
}

pub fn tool_host(
    id: &str,
    app_id: &str,
    label: &str,
    location: &str,
) -> super::tools::ChatgptToolHost {
    super::tools::ChatgptToolHost {
        id: id.into(),
        name: format!("tunnel-{id}"),
        app_id: app_id.into(),
        label: label.into(),
        location: location.into(),
        observation_directory: None,
    }
}

pub fn tool_source(
    hosts: Vec<super::tools::ChatgptToolHost>,
    default: Option<&str>,
) -> super::ChatgptToolSource {
    super::ChatgptToolSource {
        tool_hosts: hosts,
        default_tool_host: default.map(str::to_string),
        connector: None,
        observation_directory: None,
    }
}

pub type Client = WebSocketStream<Box<dyn GatewayUpstreamStream>>;

pub fn temp_directory(name: &str) -> PathBuf {
    let directory = crate::test_utils::platform_safe_temp_dir()
        .join(format!("akra-chatgpt-shim-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    directory
}

pub async fn connect(upstream: &ChatgptShimGatewayUpstream) -> Client {
    let stream = upstream.open_session().expect("open session");
    let (client, _) = tokio_tungstenite::client_async("ws://localhost/rpc", stream)
        .await
        .expect("the gateway-side handshake must succeed");
    client
}

/// The next frame other than `thread/settings/updated`, which follows every `turn/start` and is checked by
/// `turn_start_model_and_effort_are_stored_as_driver_input_or_refused_unsaved` through [`next_frame`].
pub async fn next_message(client: &mut Client) -> Value {
    loop {
        let frame = next_frame(client).await;
        if frame["method"] != json!("thread/settings/updated") {
            return frame;
        }
    }
}

pub async fn next_frame(client: &mut Client) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(5), client.next())
        .await
        .expect("the shim must answer in time")
        .expect("the shim must not close")
        .expect("a valid frame");
    let Message::Text(text) = message else {
        panic!("expected a text frame, got {message:?}");
    };
    serde_json::from_str(text.as_str()).expect("JSON frame")
}

pub async fn request(client: &mut Client, id: u64, method: &str, params: Value) -> Value {
    client
        .send(Message::text(
            json!({ "id": id, "method": method, "params": params }).to_string(),
        ))
        .await
        .expect("send request");
    let response = next_message(client).await;
    assert_eq!(
        response["id"],
        json!(id),
        "the response must come first: {response}"
    );
    response
}

/// v2 스키마의 정의 하나로 값을 검사한 오류 목록이다.
pub fn schema_errors(definition: &str, value: &Value) -> Vec<String> {
    let root: Value = serde_json::from_str(include_str!(
        "../../../../../../schema/codex_app_server_protocol.v2.schemas.json"
    ))
    .expect("schema parses");
    let schema = json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "$ref": format!("#/definitions/{definition}"),
        "definitions": root["definitions"],
    });
    let validator = jsonschema::draft7::new(&schema).expect("schema compiles");
    validator
        .iter_errors(value)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect()
}

pub fn assert_schema(definition: &str, value: &Value) {
    let errors = schema_errors(definition, value);
    assert!(
        errors.is_empty(),
        "{definition} violations: {errors:?}\nvalue: {value}"
    );
}

pub fn assert_notification_schema(notification: &Value) {
    let mut wire = notification.clone();
    wire.as_object_mut().unwrap().remove("jsonrpc");
    assert_schema("ServerNotification", &wire);
}

pub async fn start_thread(client: &mut Client, id: u64) -> String {
    let started = request(client, id, "thread/start", json!({})).await;
    assert_schema("ThreadStartResponse", &started["result"]);
    assert_eq!(started["result"]["reasoningEffort"], json!("high"));
    let notification = next_message(client).await;
    assert_eq!(notification["method"], json!("thread/started"));
    assert_notification_schema(&notification);
    assert_eq!(
        notification["params"]["thread"]["model"],
        json!("chatgpt-legacy-gpt-6")
    );
    assert_eq!(
        notification["params"]["thread"]["reasoningEffort"],
        json!("high")
    );
    started["result"]["thread"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// 턴 하나를 보내고 응답과 `turn/completed` 까지의 알림을 모두 받는다.
pub async fn run_turn(client: &mut Client, id: u64, thread_id: &str, text: &str) -> Vec<Value> {
    let response = request(
        client,
        id,
        "turn/start",
        json!({ "threadId": thread_id, "input": [{ "type": "text", "text": text, "text_elements": [] }] }),
    )
    .await;
    assert_schema("TurnStartResponse", &response["result"]);
    assert_eq!(response["result"]["turn"]["status"], json!("inProgress"));
    let mut notifications = Vec::new();
    loop {
        let notification = next_message(client).await;
        assert_notification_schema(&notification);
        let done = notification["method"] == json!("turn/completed");
        notifications.push(notification);
        if done {
            assert_status_after(client, notifications.last().unwrap()).await;
            return notifications;
        }
    }
}

/// After `turn/completed` the thread leaves `active`: `systemError` for a failed turn, else `idle`.
pub async fn assert_status_after(client: &mut Client, completed: &Value) {
    let changed = next_message(client).await;
    assert_eq!(
        changed["method"],
        json!("thread/status/changed"),
        "{changed}"
    );
    assert_notification_schema(&changed);
    let expected = if completed["params"]["turn"]["status"] == json!("failed") {
        "systemError"
    } else {
        "idle"
    };
    assert_eq!(changed["params"]["status"]["type"], json!(expected));
}

/// Starts a turn and returns its `turn/completed` turn.
pub async fn turn_end(client: &mut Client, id: u64, thread_id: &str, text: &str) -> Value {
    run_turn(client, id, thread_id, text).await.last().unwrap()["params"]["turn"].clone()
}

/// 시험이 접수된 turn 하나를 끝까지 돌린다.
pub async fn drive_turn(
    state: Arc<Mutex<super::host::ChatgptShimState>>,
    links: Arc<TurnLinks>,
    turn: super::host::PendingTurn,
) {
    super::turn::run(state, links, turn).await;
}

/// upstream 의 상태와 연결이다. 제품 타입의 필드를 열지 않으려고 여기서 준다.
pub fn shim_state(
    upstream: &ChatgptShimGatewayUpstream,
) -> &Arc<Mutex<super::host::ChatgptShimState>> {
    &upstream.state
}

pub fn shim_links(upstream: &ChatgptShimGatewayUpstream) -> &Arc<TurnLinks> {
    &upstream.links
}

/// Gateway 가 시작할 때 저장한 turn 을 한 번 이어 받는다. 시험은 그 순간을 고른다.
pub fn set_resumed(upstream: &ChatgptShimGatewayUpstream, resumed: bool) {
    upstream
        .resumed
        .store(resumed, std::sync::atomic::Ordering::SeqCst);
}
