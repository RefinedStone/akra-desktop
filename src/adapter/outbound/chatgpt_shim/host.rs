//! shim host 의 상태와 메서드 처리이다 (plan 37 §5.3). 접속마다 보낼 글자를 담는 통로가 있고, thread 를 구독한
//! 접속에 알림을 보낸다. 상태는 lock 하나 아래에서 바뀌므로 한 요청의 응답과 알림은 순서대로 나간다.

mod goals;
#[cfg(test)]
mod recovery_baseline;
use crate::application::port::outbound::goal_port::GoalControllerPort;
use std::sync::Arc;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc::UnboundedSender;

use super::approval::ApprovalBoard;
use super::model::{ChatgptDriverInput, ChatgptModelCatalog};
use super::store::{
    ApprovalClickRecord, ApprovalClickState, ChatgptShimStore, ClientRequestBinding, ItemRecord,
    StoreRecord, StoredThread, StoredTurn, ThreadRecord, ToolHostSnapshot, TurnRecord,
    WebTaskScope,
};
use super::tools::ChatgptToolSource;
use super::wire;
use crate::application::port::outbound::chat_page_driver_port::ChatPageImage;
use crate::domain::delegation::ChatSession;

/// JSON-RPC: 지원하지 않는 메서드이다.
const METHOD_NOT_FOUND: i64 = -32601;
/// JSON-RPC: 인자가 틀렸다 (없는 thread 등).
const INVALID_PARAMS: i64 = -32602;
const GOAL_WORK_IN_PROGRESS: i64 = -32043;
/// JSON-RPC: 저장소 쓰기 실패 등 shim 안의 오류이다.
const INTERNAL_ERROR: i64 = -32603;
// Leave headroom below the Gateway's 256 MiB frame limit. It holds the base64 of the image limit and
// the longest text, each character JSON-escaped to at most 6 bytes.
const MAX_INPUT_BYTES: usize = 72 << 20;
const _: () = assert!(
    MAX_INPUT_BYTES
        >= MAX_IMAGES_TOTAL_BYTES.div_ceil(3) * 4 + 6 * MAX_INSTRUCTION_CHARS + (1 << 20)
);
const MAX_PAGE_BYTES: usize = 128 << 20;
const MAX_PAGE_ITEMS: usize = 100;
/// The page driver's instruction limit in JavaScript string length (UTF-16 code units).
pub(super) const MAX_INSTRUCTION_CHARS: usize = 250_000;
/// Image limits of one turn (plan 37 §7.2). The Desktop driver checks the same limits again.
const MAX_IMAGES: usize = 10;
const MAX_IMAGE_BYTES: usize = 20 << 20;
const MAX_IMAGES_TOTAL_BYTES: usize = 50 << 20;
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

pub(super) type ConnectionId = u64;

pub(super) struct ChatgptShimState {
    pub(super) goals: Option<Arc<dyn GoalControllerPort>>,
    pub(super) owner: Option<
        std::sync::Weak<
            dyn crate::application::port::outbound::chat_page_driver_port::ChatPageDriverPort,
        >,
    >,
    pending_plan_account: Option<String>,
    activity: HashMap<String, crate::domain::goal::Activity>,
    observation: std::cell::RefCell<super::observation::ObservationReader>,
    store: ChatgptShimStore,
    /// `model/list` 와 `turn/start` 의 모델 표이다. B1 이 core `models()` 의 목록으로 바꿀 수 있다.
    models: ChatgptModelCatalog,
    home: String,
    next_connection: ConnectionId,
    connections: HashMap<ConnectionId, UnboundedSender<String>>,
    subscribers: HashMap<String, HashSet<ConnectionId>>,
    /// Turns that `turn/start` stored and the runner has not taken yet.
    started: Vec<PendingTurn>,
    /// Running turns that `turn/interrupt` or `thread/stop` asked to stop.
    stops: HashSet<String>,
    /// The configured tool host list (`tools.json`, plan 38 §5.1). `None` when tool turns are off.
    pub(super) tool_source: Option<ChatgptToolSource>,
    pub(super) reload_tools: Option<Box<dyn Fn() -> Option<ChatgptToolSource> + Send + Sync>>,
    /// ChatGPT tool approval cards shown as server requests (C3, `approval.rs`).
    pub(super) approvals: ApprovalBoard,
}

/// A turn that waits for the ChatGPT page (plan 37 §5.2). The turn id is the driver request id.
pub(super) struct PendingTurn {
    pub(super) execution: Option<crate::domain::goal::ExecutionIntent>,
    pub(super) previous_goal_turn: Option<String>,
    pub(super) thread_id: String,
    pub(super) turn_id: String,
    pub(super) instruction: String,
    /// Uploaded before the text. Empty for a resumed turn, which is never sent again.
    pub(super) images: Vec<ChatPageImage>,
    pub(super) session: ChatSession,
    pub(super) started_ms: i64,
    pub(super) driver_input: Option<ChatgptDriverInput>,
    /// Left in progress by the previous run. The runner only observes it and never sends again.
    pub(super) resumed: bool,
    /// The thread's tool host view. `None` sends without a connector.
    pub(super) tools: Option<ChatgptToolSource>,
}

/// 요청 처리의 실패이다. 응답의 JSON-RPC 오류가 된다.
struct RequestError {
    data: Option<Value>,
    code: i64,
    message: String,
}

impl RequestError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            data: None,
            code: INVALID_PARAMS,
            message: message.into(),
        }
    }

    fn internal(error: anyhow::Error) -> Self {
        Self {
            data: None,
            code: INTERNAL_ERROR,
            message: format!("{error:#}"),
        }
    }
}

type RequestResult = std::result::Result<Value, RequestError>;

fn client_request(params: &Value) -> Result<Option<ClientRequestBinding>, RequestError> {
    let Some(id) = params.get("requestKey") else {
        return Ok(None);
    };
    let id = id
        .as_str()
        .filter(|id| {
            (16..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_:.".contains(&byte))
        })
        .ok_or_else(|| RequestError::invalid("invalid requestKey"))?;
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, params)
        .map_err(|error| RequestError::internal(error.into()))?;
    Ok(Some(ClientRequestBinding {
        id: id.to_owned(),
        input_hash: format!("{:x}", hash.finalize()),
    }))
}

impl ChatgptShimState {
    pub(super) fn open(directory: &Path) -> Result<Self> {
        let mut store = ChatgptShimStore::open(directory)?;
        let interrupted_clicks: Vec<TurnRecord> = store
            .threads()
            .iter()
            .flat_map(|thread| &thread.turns)
            .filter(|turn| {
                turn.record
                    .approval_clicks
                    .iter()
                    .any(|click| click.state == ApprovalClickState::Intent)
            })
            .map(|turn| turn.record.clone())
            .collect();
        for mut turn in interrupted_clicks {
            for click in &mut turn.approval_clicks {
                if click.state == ApprovalClickState::Intent {
                    click.state = ApprovalClickState::Unknown;
                }
            }
            store.append(StoreRecord::Turn(turn))?;
        }
        let stops = store
            .threads()
            .iter()
            .flat_map(|thread| thread.turns.iter())
            .filter(|turn| turn.record.status == "inProgress" && turn.record.stop_requested)
            .map(|turn| turn.record.id.clone())
            .collect();
        Ok(Self {
            goals: None,
            owner: None,
            pending_plan_account: None,
            activity: HashMap::new(),
            observation: Default::default(),
            store,
            models: ChatgptModelCatalog::default_catalog(),
            home: directory.display().to_string(),
            next_connection: 0,
            connections: HashMap::new(),
            subscribers: HashMap::new(),
            started: Vec::new(),
            stops,
            tool_source: None,
            reload_tools: None,
            approvals: ApprovalBoard::default(),
        })
    }

    #[cfg(test)]
    pub(super) fn fail_append_after(&mut self, successful_writes: usize) {
        self.store.fail_append_after(successful_writes);
    }

    pub(super) fn connect(&mut self, outbox: UnboundedSender<String>) -> ConnectionId {
        self.next_connection += 1;
        self.connections.insert(self.next_connection, outbox);
        self.next_connection
    }

    pub(super) fn disconnect(&mut self, connection: ConnectionId) {
        self.connections.remove(&connection);
        self.revoke_approvals(connection, None);
        for subscribers in self.subscribers.values_mut() {
            subscribers.remove(&connection);
        }
    }

    /// 접속이 보낸 글자 프레임 하나를 처리한다. 요청이면 응답을 보낸다. 서버 요청의 응답은 도구 승인 카드의
    /// 선택이다 (C3). 알림은 버린다. 돌려주는 턴은 호출한 쪽이 runner 로 넘긴다.
    pub(super) fn handle_text(&mut self, connection: ConnectionId, text: &str) -> Vec<PendingTurn> {
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(text) else {
            return Vec::new();
        };
        let Some(id) = message.get("id") else {
            return Vec::new();
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            self.answer_approval(connection, id, message.get("result"));
            return Vec::new();
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let mut notifications = Vec::new();
        let response = match self.dispatch(connection, method, &params, &mut notifications, id) {
            Ok(_) if method == "goal/publish" => return Vec::new(),
            Ok(result) => wire::result(id, result),
            Err(error) => {
                let mut response = wire::error(id, error.code, error.message);
                if let Some(data) = error.data {
                    response["error"]["data"] = data;
                }
                response
            }
        };
        let resumed = (method == "thread/resume" && response.get("result").is_some())
            .then(|| params.get("threadId").and_then(Value::as_str))
            .flatten();
        self.send(connection, &response);
        if let Some(thread_id) = resumed {
            self.replay_approvals(connection, thread_id);
        }
        if method == "thread/unsubscribe"
            && response["result"]["status"] == "unsubscribed"
            && let Some(thread_id) = params.get("threadId").and_then(Value::as_str)
        {
            self.revoke_approvals(connection, Some(thread_id));
        }
        for (thread_id, notification) in notifications {
            self.broadcast(&thread_id, &notification);
        }
        std::mem::take(&mut self.started)
    }

    pub(super) fn handle_runtime_request(
        &mut self,
        method: &str,
        params: &Value,
        task_scope: Option<WebTaskScope>,
    ) -> (Result<Value>, Vec<PendingTurn>) {
        // Connection IDs start at one. A runtime call can emit events but does not subscribe.
        const NO_SUBSCRIBER: ConnectionId = 0;
        let mut notifications = Vec::new();
        let response = if let Some(scope) = task_scope {
            self.start_scoped_thread(NO_SUBSCRIBER, params, &mut notifications, Some(scope), None)
        } else if method == "turn/interrupt" {
            self.interrupt_exact_turn(params)
        } else if method == "approval/request" {
            self.request_human_approval(params)
                .map(|()| json!({}))
                .map_err(RequestError::internal)
        } else if method == "thread/read" {
            self.read_thread(params).map(|mut response| {
                response["thread"]["akraPendingApproval"] = params["threadId"]
                    .as_str()
                    .and_then(|id| self.pending_approval(id))
                    .unwrap_or(Value::Null);
                response
            })
        } else if method == "turn/start"
            && params["akraApprovalHandoff"] != "chatgpt_poc"
            && self
                .known_thread(params)
                .is_ok_and(|thread| thread.record.tool_host.is_some())
        {
            Err(RequestError::invalid(
                "tool turns require approvalHandoff: chatgpt_poc",
            ))
        } else {
            self.dispatch(
                NO_SUBSCRIBER,
                method,
                params,
                &mut notifications,
                &Value::Null,
            )
        };
        for (thread_id, notification) in notifications {
            self.broadcast(&thread_id, &notification);
        }
        (
            response.map_err(|error| anyhow::anyhow!("{}", error.message)),
            std::mem::take(&mut self.started),
        )
    }

    fn dispatch(
        &mut self,
        connection: ConnectionId,
        method: &str,
        params: &Value,
        notifications: &mut Vec<(String, Value)>,
        id: &Value,
    ) -> RequestResult {
        match method {
            "initialize" => Ok(wire::initialize(&self.home)),
            "model/list" => Ok(self.models.model_list()),
            "toolHost/list" => Ok(self.tool_host_list()),
            "thread/list" => Ok(self.list_threads(params)),
            "thread/read" => self.read_thread(params),
            "thread/turns/list" => self.list_turns(params),
            "thread/items/list" => self.list_items(params),
            "thread/resume" => self.resume_thread(connection, params),
            "thread/unsubscribe" => Ok(self.unsubscribe(connection, params)),
            "thread/start" => self.start_thread(connection, params, notifications),
            "goal/publish" => {
                let service = self
                    .goals
                    .clone()
                    .ok_or_else(|| RequestError::invalid("목표 저장소를 사용할 수 없습니다."))?;
                let call = params.clone();
                let id = id.clone();
                let sender = self
                    .connections
                    .get(&connection)
                    .cloned()
                    .ok_or_else(|| RequestError::invalid("연결이 종료됐습니다."))?;
                tokio::task::spawn_blocking(move || {
                    let response = match service.publish(&call) {
                        Ok(v) => wire::result(&id, v),
                        Err(e) => wire::error(&id, INVALID_PARAMS, e.to_string()),
                    };
                    let _ = sender.send(response.to_string());
                });
                Ok(Value::Null)
            }
            "goal/capabilities" => Ok(json!({
                "version": crate::application::port::goal_protocol::VERSION, "backendId": "chatgpt-poc",
            })),
            "goal/control" => {
                let service = self.goals.clone().ok_or_else(|| {
                    RequestError::invalid("목표 실행 저장소를 사용할 수 없습니다.")
                })?;
                service
                    .control(self, params, now_millis())
                    .map_err(|e| RequestError::invalid(e.to_string()))
            }
            "turn/start" => {
                if let Some(service) = &self.goals {
                    let thread = params.get("threadId").and_then(Value::as_str);
                    let block = service.turn_blocker(thread).map_err(|_| RequestError {
                        code: GOAL_WORK_IN_PROGRESS,
                        message: "목표 상태를 읽지 못해 전송하지 않았습니다. 연결을 확인하세요."
                            .into(),
                        data: Some(json!({"reason": "unavailable"})),
                    })?;
                    if let Some(data) = block {
                        return Err(RequestError {
                            code: GOAL_WORK_IN_PROGRESS,
                            message: "목표 작업 실행 또는 검증 중입니다. 해당 목표의 상태를 먼저 확인하세요.".into(),
                            data: Some(data),
                        });
                    }
                }
                self.start_turn(connection, params, notifications, None)
            }
            // The runner sends the driver `stop` and then ends the turn as interrupted.
            "turn/interrupt" | "thread/stop" => self.request_stop(params),
            _ => Err(RequestError {
                data: None,
                code: METHOD_NOT_FOUND,
                message: format!("the ChatGPT PoC host does not support `{method}`"),
            }),
        }
    }

    fn list_threads(&self, params: &Value) -> Value {
        // shim 에는 보관(archive)이 없다. 보관 목록을 물으면 비어 있다.
        if params.get("archived").and_then(Value::as_bool) == Some(true) {
            return json!({ "data": [], "nextCursor": null });
        }
        // shortcut: 커서 없이 전부 준다. PoC 의 thread 수는 작다. 많아지면 limit 와 cursor 를 쓴다.
        let mut threads: Vec<&StoredThread> = self.store.threads().iter().collect();
        threads.sort_by_key(|thread| std::cmp::Reverse(thread.record.updated_at));
        let data: Vec<Value> = threads
            .into_iter()
            .map(|thread| wire::thread(thread, false))
            .collect();
        json!({ "data": data, "nextCursor": null })
    }

    fn read_thread(&self, params: &Value) -> RequestResult {
        let thread = self.known_thread(params)?;
        let include_turns = params
            .get("includeTurns")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let value = wire::thread(thread, include_turns);
        ensure_response_size(&value)?;
        Ok(json!({ "thread": value }))
    }

    fn list_turns(&self, params: &Value) -> RequestResult {
        let thread = self.known_thread(params)?;
        let mut turns: Vec<&StoredTurn> = thread.turns.iter().collect();
        if !sort_ascending(params, false) {
            turns.reverse();
        }
        page(
            turns,
            params,
            |turn| turn.record.id.as_str(),
            wire::turn,
            MAX_PAGE_BYTES,
        )
    }

    fn list_items(&self, params: &Value) -> RequestResult {
        let thread = self.known_thread(params)?;
        let turn_id = params.get("turnId").and_then(Value::as_str);
        let mut items: Vec<&Value> = thread
            .turns
            .iter()
            .filter(|turn| turn_id.is_none_or(|id| turn.record.id == id))
            .flat_map(|turn| turn.items.iter())
            .collect();
        if !sort_ascending(params, true) {
            items.reverse();
        }
        page(
            items,
            params,
            |item| item["id"].as_str().unwrap_or(""),
            Value::clone,
            MAX_PAGE_BYTES,
        )
    }

    fn resume_thread(&mut self, connection: ConnectionId, params: &Value) -> RequestResult {
        let thread = self.known_thread(params)?;
        let include_turns = params.get("excludeTurns").and_then(Value::as_bool) != Some(true);
        let mut response =
            wire::thread_session(wire::thread(thread, include_turns), &thread.record.cwd);
        let previous = thread
            .turns
            .iter()
            .rev()
            .find_map(|turn| turn.record.driver_input.as_ref())
            .or(thread.record.initial_model.as_ref());
        response["model"] = json!(self.models.model_id(previous));
        response["reasoningEffort"] = json!(self.models.effort_id(previous));
        ensure_response_size(&response)?;
        let thread_id = thread.record.id.clone();
        self.subscribe(connection, &thread_id);
        Ok(response)
    }

    fn unsubscribe(&mut self, connection: ConnectionId, params: &Value) -> Value {
        let status = match self.known_thread(params) {
            Err(_) => "notLoaded",
            Ok(thread) => {
                let thread_id = thread.record.id.clone();
                let removed = self
                    .subscribers
                    .get_mut(&thread_id)
                    .is_some_and(|subscribers| subscribers.remove(&connection));
                if removed {
                    "unsubscribed"
                } else {
                    "notSubscribed"
                }
            }
        };
        json!({ "status": status })
    }

    fn start_thread(
        &mut self,
        connection: ConnectionId,
        params: &Value,
        notifications: &mut Vec<(String, Value)>,
    ) -> RequestResult {
        self.start_scoped_thread(connection, params, notifications, None, None)
    }

    fn start_scoped_thread(
        &mut self,
        connection: ConnectionId,
        params: &Value,
        notifications: &mut Vec<(String, Value)>,
        task_scope: Option<WebTaskScope>,
        initial_model: Option<ChatgptDriverInput>,
    ) -> RequestResult {
        // A direct empty-room selection is covered by the input hash, unlike a
        // handoff's inherited model. Replay it before looking up mutable tool settings.
        let selected = task_scope.is_none()
            && initial_model.is_none()
            && (!params["model"].is_null() || !params["effort"].is_null());
        let binding = client_request(params)?;
        if let Some(request) = &binding
            && let Some(thread) = self.store.threads().iter().find(|thread| {
                thread
                    .record
                    .client_request
                    .as_ref()
                    .is_some_and(|original| original.id == request.id)
            })
        {
            if thread.record.client_request.as_ref() != Some(request)
                || thread.record.task_scope != task_scope
                || if selected {
                    thread.record.initial_model.is_none()
                } else {
                    thread.record.initial_model != initial_model
                }
            {
                return Err(RequestError::invalid(
                    "requestKey is already bound to different thread input",
                ));
            }
            let thread_id = thread.record.id.clone();
            return self.resume_thread(
                connection,
                &json!({ "threadId": thread_id, "excludeTurns": true }),
            );
        }
        if binding
            .as_ref()
            .is_some_and(|request| self.bound_turn(request).is_some())
        {
            return Err(RequestError::invalid(
                "requestKey is already bound to an existing turn",
            ));
        }
        self.refresh_tools();
        let tool_host = self.chosen_tool_host(params)?;
        let initial_model = if selected {
            self.models
                .resolve(params, tool_host.is_some(), None)
                .map_err(RequestError::invalid)?
        } else {
            initial_model
        };
        let now = now_seconds();
        // A remote thread has no workspace on this PC (plan 38 §5.6). Its `cwd` is the shim folder.
        let remote = tool_host
            .as_ref()
            .is_some_and(|host| host.location == "remote");
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|cwd| !remote && Path::new(cwd).is_absolute())
            .unwrap_or(&self.home)
            .to_string();
        let record = ThreadRecord {
            initial_model: initial_model.clone(),
            client_request: binding,
            account_binding: None,
            task_scope,
            goal_account_hash: None,
            id: new_id("chatgpt-thread"),
            created_at: now,
            updated_at: now,
            cwd: cwd.clone(),
            preview: String::new(),
            conversation_url: None,
            tool_host_recorded: true,
            tool_host,
        };
        let thread_id = record.id.clone();
        self.store
            .append(StoreRecord::Thread(record))
            .map_err(RequestError::internal)?;
        self.subscribe(connection, &thread_id);
        let thread = self.stored_thread(&thread_id)?;
        let mut thread_value = wire::thread(thread, false);
        // The client reads the new thread's choice from this notification as well as from the response.
        thread_value["model"] = json!(self.models.model_id(initial_model.as_ref()));
        thread_value["reasoningEffort"] = json!(self.models.effort_id(initial_model.as_ref()));
        notifications.push((
            thread_id,
            wire::notification("thread/started", json!({ "thread": thread_value })),
        ));
        let mut response = wire::thread_session(thread_value, &cwd);
        response["reasoningEffort"] = json!(self.models.effort_id(initial_model.as_ref()));
        Ok(response)
    }

    /// 턴을 시작한다 (plan 37 §5.2 의 1–2): `userMessage` 를 저장하고 `turn/started` 를 알린다. 송신과 관찰은
    /// runner 가 한다. 응답은 진행 중인 턴이고, 알림은 응답 뒤에 나간다 (Codex 와 같은 순서). 턴을 만든 뒤의
    /// 실패는 응답 오류가 아니라 `failed` 턴으로 알린다. 그래서 `turn/started` 를 받은 클라이언트는 늘
    /// `turn/completed` 도 받는다.
    fn start_turn(
        &mut self,
        connection: ConnectionId,
        params: &Value,
        notifications: &mut Vec<(String, Value)>,
        goal: Option<goals::GoalSubmission<'_>>,
    ) -> RequestResult {
        self.refresh_tools();
        let thread = self.known_thread(params)?;
        let binding = if goal.is_none() {
            client_request(params)?
        } else {
            None
        };
        if let Some(request) = &binding
            && self.store.threads().iter().any(|other| {
                other.record.id != thread.record.id
                    && other
                        .record
                        .client_request
                        .as_ref()
                        .is_some_and(|key| key.id == request.id)
            })
        {
            return Err(RequestError::invalid(
                "requestKey is already bound to a different thread",
            ));
        }
        if let Some(request) = &binding
            && let Some(turn) = self.bound_turn(request)
        {
            if turn.record.client_request.as_ref() != Some(request)
                || turn.record.thread_id != thread.record.id
            {
                return Err(RequestError::invalid(
                    "requestKey is already bound to different turn input",
                ));
            }
            let thread_id = thread.record.id.clone();
            let value = wire::turn(turn);
            self.subscribe(connection, &thread_id);
            return Ok(json!({ "turn": value }));
        }
        if thread
            .turns
            .iter()
            .any(|turn| turn.record.status == "inProgress")
        {
            return Err(RequestError::invalid(
                "a turn is already running on this thread; interrupt it first",
            ));
        }
        if thread.record.conversation_url.is_none()
            && thread.turns.iter().any(|turn| {
                turn.record.send_started
                    || turn.items.iter().any(|item| item["type"] == "agentMessage")
            })
        {
            return Err(RequestError::invalid(
                "the prior ChatGPT send has no durable conversation mapping; start a new thread explicitly",
            ));
        }
        let tools = self
            .turn_tools(&thread.record)
            .map_err(RequestError::invalid)?;
        let thread_id = thread.record.id.clone();
        let cwd = thread.record.cwd.clone();
        let session = match &thread.record.conversation_url {
            Some(chat_url) => ChatSession::Continue {
                chat_url: chat_url.clone(),
            },
            None => ChatSession::New,
        };
        let input = params
            .get("input")
            .filter(|input| is_user_input_list(input))
            .cloned()
            .ok_or_else(|| {
                RequestError::invalid(
                    "turn/start needs a non-empty `input` array of v2 `UserInput`",
                )
            })?;
        if input.to_string().len() > MAX_INPUT_BYTES {
            return Err(RequestError::invalid(format!(
                "turn/start input exceeds {} MiB",
                MAX_INPUT_BYTES >> 20
            )));
        }
        let (instruction, images) = page_input(&input).map_err(RequestError::invalid)?;
        let goal_key = goal.as_ref().map(|goal| goal.key);
        let tools = if goal.as_ref().is_some_and(|goal| goal.planning) {
            None
        } else {
            tools
        };
        // Proven unsent goal attempts have no page marker to check. Preserve
        // the most recent actual request as the continuation anchor.
        let previous_goal_turn = goal_key
            .and_then(|_| {
                thread.turns.iter().rev().find(|t| {
                    !t.record.id.starts_with("goal-")
                        || t.record.status != "failed"
                        || t.record.send_started
                        || t.items.iter().any(|item| item["type"] == "agentMessage")
                })
            })
            .filter(|t| t.record.id.starts_with("goal-"))
            .map(|t| t.record.id.clone());
        let known = self.known_thread(params)?;
        let previous = known
            .turns
            .iter()
            .rev()
            .find_map(|turn| turn.record.driver_input.as_ref())
            .or(known.record.initial_model.as_ref());
        // After a refused choice, a turn without its own model falls back to the page's model.
        let fallback =
            known.refused_model_choice() && params.get("model").is_none_or(Value::is_null);
        let driver_input = if fallback {
            Some(ChatgptModelCatalog::page_input())
        } else {
            self.models
                .resolve(params, tools.is_some(), previous)
                .map_err(RequestError::invalid)?
        };
        let started_ms = now_millis();
        let turn = TurnRecord {
            client_request: binding,
            web_host_id: None,
            approval_clicks: Vec::new(),
            id: goal_key
                .map(str::to_owned)
                .unwrap_or_else(|| new_id("chatgpt-turn")),
            thread_id: thread_id.clone(),
            status: "inProgress".to_string(),
            started_at: now_seconds(),
            completed_at: None,
            duration_ms: None,
            error: None,
            stop_requested: false,
            send_started: false,
            send_observed: false,
            send_started_at_ms: None,
            driver_input,
            goal_input_hash: goal.map(|goal| goal.input_hash),
        };
        self.persist(StoreRecord::Turn(turn.clone()))?;
        self.subscribe(connection, &thread_id);
        let started_turn = self.turn_value(&thread_id, &turn.id)?;
        notifications.extend(self.status_changed(&thread_id));
        notifications.push((
            thread_id.clone(),
            wire::thread_settings_updated(
                &thread_id,
                &cwd,
                self.models.model_id(turn.driver_input.as_ref()),
                self.models.effort_id(turn.driver_input.as_ref()),
            ),
        ));
        notifications.push((
            thread_id.clone(),
            wire::notification(
                "turn/started",
                json!({ "threadId": thread_id, "turn": started_turn }),
            ),
        ));
        let user_item = wire::user_message(&new_id("chatgpt-item"), &input);
        if let Err(error) = self.persist_item(&turn, &user_item) {
            // Nothing was sent. The turn ends here.
            let completed = self.complete_record(turn, "failed", Some(error.message), started_ms);
            notifications.push(turn_completed(&thread_id, completed));
            notifications.extend(self.status_changed(&thread_id));
            return Ok(json!({ "turn": started_turn }));
        }
        notifications.extend(item_lifecycle(&turn, &user_item));
        if let Err(error) = self.touch_thread(&thread_id, Some(&input)) {
            // 미리보기와 갱신 시각은 턴의 결과가 아니다. 저장하지 못해도 턴은 계속한다.
            tracing::warn!(error = %error.message, "chatgpt shim could not update the thread for a turn");
        }
        self.started.push(PendingTurn {
            execution: None,
            thread_id,
            turn_id: turn.id,
            instruction,
            images,
            session,
            started_ms,
            previous_goal_turn,
            resumed: false,
            driver_input: turn.driver_input,
            tools,
        });
        Ok(json!({ "turn": started_turn }))
    }

    fn bound_turn(&self, request: &ClientRequestBinding) -> Option<&StoredTurn> {
        self.store
            .threads()
            .iter()
            .flat_map(|thread| &thread.turns)
            .find(|turn| {
                turn.record
                    .client_request
                    .as_ref()
                    .is_some_and(|original| original.id == request.id)
            })
    }

    fn interrupt_exact_turn(&mut self, params: &Value) -> RequestResult {
        let thread = self.known_thread(params)?;
        let turn_id = params["turnId"].as_str();
        if !thread
            .turns
            .iter()
            .any(|turn| Some(turn.record.id.as_str()) == turn_id)
        {
            return Err(RequestError::invalid(
                "turn does not belong to this web thread",
            ));
        }
        self.request_stop(params)
    }

    /// Marks the running turns of the thread (or only `turnId`) to stop. The runner ends them.
    fn request_stop(&mut self, params: &Value) -> RequestResult {
        let thread = self.known_thread(params)?;
        let turn_id = params.get("turnId").and_then(Value::as_str);
        let running: Vec<TurnRecord> = thread
            .turns
            .iter()
            .filter(|turn| {
                turn.record.status == "inProgress" && turn_id.is_none_or(|id| turn.record.id == id)
            })
            .map(|turn| turn.record.clone())
            .collect();
        for mut turn in running {
            turn.stop_requested = true;
            self.persist(StoreRecord::Turn(turn.clone()))?;
            self.stops.insert(turn.id);
        }
        Ok(json!({}))
    }

    /// Reconcile existing requests before reserving another turn.
    pub(super) fn tick_goals(&mut self) -> Vec<PendingTurn> {
        if (!self.connections.is_empty() || self.has_web_owner())
            && let Some(service) = self.goals.clone()
            && service.tick(self, now_millis()).is_err()
        {
            tracing::warn!("goal reconciliation deferred");
        }
        std::mem::take(&mut self.started)
    }

    pub(super) fn has_pending_work(&self) -> bool {
        !self.connections.is_empty()
            || !self.started.is_empty()
            || self.store.threads().iter().any(|thread| {
                thread
                    .turns
                    .iter()
                    .any(|turn| turn.record.status == "inProgress")
            })
            || self
                .goals
                .as_ref()
                .is_some_and(|goals| goals.has_pending_work())
    }

    pub(super) fn unfinished_turns(&self) -> Vec<PendingTurn> {
        self.store
            .threads()
            .iter()
            .flat_map(|thread| {
                let tools = self.resumed_tools(&thread.record);
                thread.turns.iter().map(move |turn| (turn, tools.clone()))
            })
            .filter(|(turn, _)| turn.record.status == "inProgress")
            .map(|(turn, tools)| PendingTurn {
                execution: self.goals.as_ref().and_then(|goals| {
                    goals.active_execution(&turn.record.thread_id, &turn.record.id)
                }),
                thread_id: turn.record.thread_id.clone(),
                turn_id: turn.record.id.clone(),
                instruction: String::new(),
                images: Vec::new(),
                session: ChatSession::New,
                started_ms: turn.record.started_at * 1000,
                previous_goal_turn: None,
                resumed: true,
                driver_input: turn.record.driver_input.clone(),
                tools,
            })
            .collect()
    }

    /// The composer's choices (plan 38 Q-38-6). Not `akra/*`: the Gateway answers those itself. App IDs and local folders are not sent.
    fn tool_host_list(&mut self) -> Value {
        self.refresh_tools();
        let hosts: Vec<Value> = self
            .tool_source
            .iter()
            .flat_map(|source| source.tool_hosts.iter())
            .map(|host| json!({ "id": host.id, "label": host.label, "location": host.location }))
            .collect();
        let default = self
            .tool_source
            .as_ref()
            .and_then(|source| source.default_tool_host.clone());
        json!({ "data": hosts, "defaultToolHost": default })
    }

    /// `akraToolHost` of `thread/start`: an `id`, or `null` for no tools. Missing means `defaultToolHost`.
    fn chosen_tool_host(
        &self,
        params: &Value,
    ) -> std::result::Result<Option<ToolHostSnapshot>, RequestError> {
        let id = match params.get("akraToolHost") {
            None => self
                .tool_source
                .as_ref()
                .and_then(|source| source.default_tool_host.clone()),
            Some(Value::Null) => None,
            Some(Value::String(id)) => Some(id.clone()),
            Some(_) => {
                return Err(RequestError::invalid(
                    "`akraToolHost` must be a tool host id or null",
                ));
            }
        };
        let Some(id) = id else { return Ok(None) };
        self.tool_source
            .as_ref()
            .and_then(|source| source.tool_hosts.iter().find(|host| host.id == id))
            .map(|host| ToolHostSnapshot {
                id: host.id.clone(),
                name: host.name.clone(),
                app_id: host.app_id.clone(),
                location: host.location.clone(),
                label: host.label.clone(),
            })
            .map(Some)
            .ok_or_else(|| RequestError::invalid(format!("unknown tool host `{id}`")))
    }

    /// The send view of a new turn (plan 38 §5.2). The thread's snapshot must still match the
    /// configured host of the same id; only its label may change.
    fn turn_tools(
        &self,
        record: &ThreadRecord,
    ) -> std::result::Result<Option<ChatgptToolSource>, String> {
        if !record.tool_host_recorded {
            return Err(
                "tool_host_unrecorded: this thread has no recorded tool host; start a new thread"
                    .into(),
            );
        }
        let Some(snapshot) = &record.tool_host else {
            return Ok(None);
        };
        let Some(current) = self
            .tool_source
            .as_ref()
            .and_then(|source| source.tool_hosts.iter().find(|host| host.id == snapshot.id))
        else {
            return Err(format!(
                "tool_host_removed: tool host `{}` is no longer configured; start a new thread",
                snapshot.id
            ));
        };
        if current.name != snapshot.name
            || current.app_id != snapshot.app_id
            || current.location != snapshot.location
        {
            return Err(format!(
                "tool_host_changed: tool host `{}` changed since this thread started; start a new thread",
                snapshot.id
            ));
        }
        Ok(Some(ChatgptToolSource::for_thread(
            snapshot,
            current.observation_directory.clone(),
        )))
    }

    fn refresh_tools(&mut self) {
        if let Some(read_source) = &self.reload_tools {
            self.tool_source = read_source();
        }
    }

    /// A resumed turn was already sent; it is only observed. A changed host still uses the snapshot,
    /// without the local observation folder. A thread from before S4 uses the whole list, as it was sent.
    fn resumed_tools(&self, record: &ThreadRecord) -> Option<ChatgptToolSource> {
        if !record.tool_host_recorded {
            return self.tool_source.clone();
        }
        self.turn_tools(record).unwrap_or_else(|_| {
            record
                .tool_host
                .as_ref()
                .map(|snapshot| ChatgptToolSource::for_thread(snapshot, None))
        })
    }

    pub(super) fn stop_requested(&self, turn_id: &str) -> bool {
        self.stops.contains(turn_id)
    }

    pub(super) fn conversation_url(&self, thread_id: &str) -> Option<String> {
        self.store
            .thread(thread_id)?
            .record
            .conversation_url
            .clone()
    }

    pub(super) fn needs_account_binding(&self, turn: &PendingTurn) -> bool {
        self.store.thread(&turn.thread_id).is_some_and(|thread| {
            thread.record.client_request.is_some()
                || thread.record.account_binding.is_some()
                || thread.turns.iter().any(|record| {
                    record.record.id == turn.turn_id && record.record.client_request.is_some()
                })
        })
    }

    pub(super) fn record_web_account(
        &mut self,
        turn: &PendingTurn,
        fingerprint: &str,
    ) -> Result<()> {
        let mut record = self
            .store
            .thread(&turn.thread_id)
            .map(|thread| thread.record.clone())
            .ok_or_else(|| anyhow::anyhow!("web thread is unavailable"))?;
        if let Some(bound) = record.account_binding.as_ref() {
            anyhow::ensure!(bound == fingerprint, "web_execution_account_changed");
            return Ok(());
        }
        anyhow::ensure!(
            record.conversation_url.is_none(),
            "web_execution_account_unrecorded"
        );
        record.account_binding = Some(fingerprint.to_owned());
        self.store.append(StoreRecord::Thread(record))
    }

    /// True when the turn already stored its answer (a restart after the answer, before the end).
    pub(super) fn has_answer(&self, thread_id: &str, turn_id: &str) -> bool {
        self.store.thread(thread_id).is_some_and(|thread| {
            thread.turns.iter().any(|turn| {
                turn.record.id == turn_id
                    && turn.items.iter().any(|item| item["type"] == "agentMessage")
            })
        })
    }

    /// Goal and keyed requests persist dispatch intent before sending.
    /// Old unkeyed requests may predate this guarantee.
    pub(super) fn proven_unsent_after_restart(&self, thread_id: &str, turn_id: &str) -> bool {
        self.store
            .thread(thread_id)
            .and_then(|thread| thread.turns.iter().find(|turn| turn.record.id == turn_id))
            .is_some_and(|turn| {
                (turn_id.starts_with("goal-") || turn.record.client_request.is_some())
                    && !turn.record.send_started
                    && !turn.record.send_observed
                    && !turn.items.iter().any(|item| item["type"] == "agentMessage")
            })
    }

    /// Store dispatch intent before the reverse RPC. Clear only on explicit not-sent evidence.
    pub(super) fn mark_send(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        started: bool,
        web_host_id: Option<&str>,
    ) -> std::result::Result<(), String> {
        let mut turn = self
            .store
            .thread(thread_id)
            .and_then(|thread| thread.turns.iter().find(|turn| turn.record.id == turn_id))
            .map(|turn| turn.record.clone())
            .ok_or_else(|| "unknown turn".to_string())?;
        if turn.send_started == started {
            return Ok(());
        }
        turn.send_started = started;
        turn.send_started_at_ms = started.then(now_millis);
        if let Some(id) = web_host_id {
            turn.web_host_id = Some(id.to_owned());
        }
        self.persist(StoreRecord::Turn(turn))
            .map_err(|error| error.message)
    }

    pub(super) fn record_web_delivery(&mut self, thread_id: &str, turn_id: &str) -> Result<()> {
        let turn = self
            .store
            .thread(thread_id)
            .and_then(|thread| thread.turns.iter().find(|turn| turn.record.id == turn_id))
            .ok_or_else(|| anyhow::anyhow!("web turn is unavailable"))?;
        if !turn.record.send_observed {
            let mut receipt = turn.record.clone();
            receipt.send_observed = true;
            self.store.append(StoreRecord::Turn(receipt))?;
        }
        Ok(())
    }

    pub(super) fn record_approval_intent(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        card_id: &str,
        decision: crate::application::port::outbound::chat_page_driver_port::ApprovalDecision,
    ) -> Result<()> {
        let mut turn = self.approval_turn(thread_id, turn_id)?;
        anyhow::ensure!(
            turn.status == "inProgress"
                && !turn.stop_requested
                && !turn
                    .approval_clicks
                    .iter()
                    .any(|click| click.card_id == card_id),
            "this approval card has already been decided or its turn ended"
        );
        turn.approval_clicks.push(ApprovalClickRecord {
            card_id: card_id.to_owned(),
            decision,
            state: ApprovalClickState::Intent,
        });
        self.store.append(StoreRecord::Turn(turn))
    }

    pub(super) fn approval_identity(
        &self,
        thread_id: &str,
        turn_id: &str,
    ) -> Option<(String, String)> {
        let thread = self.store.thread(thread_id)?;
        let account = thread.record.account_binding.clone()?;
        let host = thread
            .turns
            .iter()
            .find(|turn| turn.record.id == turn_id)?
            .record
            .web_host_id
            .clone()?;
        Some((host, account))
    }

    pub(super) fn approval_click_recorded(
        &self,
        thread_id: &str,
        turn_id: &str,
        card_id: &str,
    ) -> bool {
        self.store.thread(thread_id).is_some_and(|thread| {
            thread.turns.iter().any(|turn| {
                turn.record.id == turn_id
                    && turn
                        .record
                        .approval_clicks
                        .iter()
                        .any(|click| click.card_id == card_id)
            })
        })
    }

    pub(super) fn record_approval_result(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        card_id: &str,
        result: ApprovalClickState,
    ) -> Result<()> {
        let mut turn = self.approval_turn(thread_id, turn_id)?;
        let click = turn
            .approval_clicks
            .iter_mut()
            .find(|click| click.card_id == card_id && click.state == ApprovalClickState::Intent)
            .ok_or_else(|| anyhow::anyhow!("approval click intent is unavailable"))?;
        click.state = result;
        self.store.append(StoreRecord::Turn(turn))
    }

    fn approval_turn(&self, thread_id: &str, turn_id: &str) -> Result<TurnRecord> {
        self.store
            .thread(thread_id)
            .and_then(|thread| thread.turns.iter().find(|turn| turn.record.id == turn_id))
            .map(|turn| turn.record.clone())
            .ok_or_else(|| anyhow::anyhow!("web turn is unavailable"))
    }

    /// Store the mapping before publishing a result; never replace an existing mapping.
    pub(super) fn remember_conversation(
        &mut self,
        thread_id: &str,
        chat_url: &str,
    ) -> std::result::Result<(), String> {
        let thread = self
            .store
            .thread(thread_id)
            .ok_or_else(|| "unknown thread".to_string())?;
        if let Some(existing) = thread.record.conversation_url.as_deref() {
            return if existing == chat_url {
                Ok(())
            } else {
                Err("the driver reported a different conversation".into())
            };
        }
        let mut record = thread.record.clone();
        record.conversation_url = Some(chat_url.to_string());
        self.persist(StoreRecord::Thread(record))
            .map_err(|error| error.message)
    }

    /// Stores and announces an item of a running turn.
    pub(super) fn add_item(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        item: &Value,
    ) -> std::result::Result<(), String> {
        let turn = self
            .store
            .thread(thread_id)
            .and_then(|thread| thread.turns.iter().find(|turn| turn.record.id == turn_id))
            .ok_or_else(|| format!("unknown turn `{turn_id}`"))?;
        // A partial publication can be replayed after a restart. The same immutable
        // item has already been persisted and must not emit a second lifecycle.
        if turn.items.iter().any(|stored| stored == item) {
            return Ok(());
        }
        let turn = turn.record.clone();
        self.persist_item(&turn, item)
            .map_err(|error| error.message)?;
        for (thread_id, notification) in item_lifecycle(&turn, item) {
            self.broadcast(&thread_id, &notification);
        }
        Ok(())
    }

    /// Ends a running turn with a v2 `TurnStatus` and announces `turn/completed`.
    pub(super) fn end_turn(&mut self, turn: &PendingTurn, status: &str, error: Option<String>) {
        self.stops.remove(&turn.turn_id);
        self.withdraw_approval(&turn.turn_id);
        let Some(record) = self.store.thread(&turn.thread_id).and_then(|thread| {
            thread
                .turns
                .iter()
                .find(|stored| stored.record.id == turn.turn_id)
                .map(|stored| stored.record.clone())
        }) else {
            return;
        };
        let completed = self.complete_record(record, status, error, turn.started_ms);
        if let Err(error) = self.touch_thread(&turn.thread_id, None) {
            tracing::warn!(error = %error.message, "chatgpt shim could not update the thread after a turn");
        }
        let (thread_id, notification) = turn_completed(&turn.thread_id, completed);
        self.broadcast(&thread_id, &notification);
        if let Some((thread_id, notification)) = self.status_changed(&turn.thread_id) {
            self.broadcast(&thread_id, &notification);
        }
    }

    /// `thread/status/changed` with the thread's current status. Desktop tracks running and failed
    /// threads from it.
    fn status_changed(&self, thread_id: &str) -> Option<(String, Value)> {
        let thread = self.store.thread(thread_id)?;
        Some((
            thread_id.to_string(),
            wire::notification(
                "thread/status/changed",
                json!({ "threadId": thread_id, "status": wire::thread_status(thread) }),
            ),
        ))
    }

    fn persist_item(
        &mut self,
        turn: &TurnRecord,
        item: &Value,
    ) -> std::result::Result<(), RequestError> {
        self.persist(StoreRecord::Item(ItemRecord {
            thread_id: turn.thread_id.clone(),
            turn_id: turn.id.clone(),
            item: item.clone(),
        }))
    }

    fn complete_record(
        &mut self,
        mut turn: TurnRecord,
        status: &str,
        error: Option<String>,
        started_ms: i64,
    ) -> Value {
        turn.status = status.to_string();
        turn.error = error;
        turn.completed_at = Some(now_seconds());
        turn.duration_ms = Some((now_millis() - started_ms).max(0));
        self.finish_turn(turn)
    }

    /// 끝난 턴을 저장하고 알릴 값을 만든다. 저장에 실패해도 메모리의 기록으로 끝을 알린다.
    fn finish_turn(&mut self, turn: TurnRecord) -> Value {
        let items = self
            .stored_thread(&turn.thread_id)
            .ok()
            .and_then(|thread| {
                thread
                    .turns
                    .iter()
                    .find(|stored| stored.record.id == turn.id)
            })
            .map(|stored| stored.items.clone())
            .unwrap_or_default();
        if let Err(error) = self.persist(StoreRecord::Turn(turn.clone())) {
            // 이 실행 동안 다시 읽어도 끝난 턴으로 보이게 메모리에는 반영한다. 다시 시작하면 남은 진행 중 턴은
            // runner 가 같은 request id 로 다시 관찰한다.
            tracing::warn!(error = %error.message, "chatgpt shim could not store the end of a turn");
            if let Some(activity) = self.goal_activity(&turn.id) {
                activity.terminal_write_failed = true;
            }
            self.store.remember(StoreRecord::Turn(turn.clone()));
        }
        wire::turn(&StoredTurn {
            record: turn,
            items,
        })
    }

    /// `updatedAt` 을 올리고, 미리보기가 비었으면 첫 글 입력으로 채운다.
    fn touch_thread(
        &mut self,
        thread_id: &str,
        input: Option<&Value>,
    ) -> std::result::Result<(), RequestError> {
        let mut record = self.stored_thread(thread_id)?.record.clone();
        record.updated_at = now_seconds();
        if record.preview.is_empty()
            && let Some(input) = input
        {
            record.preview = first_text(input)
                .unwrap_or_default()
                .chars()
                .take(512)
                .collect();
        }
        self.persist(StoreRecord::Thread(record))
    }

    fn persist(&mut self, record: StoreRecord) -> std::result::Result<(), RequestError> {
        self.store.append(record).map_err(RequestError::internal)
    }

    fn turn_value(&self, thread_id: &str, turn_id: &str) -> RequestResult {
        self.stored_thread(thread_id)?
            .turns
            .iter()
            .find(|turn| turn.record.id == turn_id)
            .map(wire::turn)
            .ok_or_else(|| RequestError::invalid(format!("unknown turn `{turn_id}`")))
    }

    fn known_thread(&self, params: &Value) -> std::result::Result<&StoredThread, RequestError> {
        let thread_id = params
            .get("threadId")
            .and_then(Value::as_str)
            .ok_or_else(|| RequestError::invalid("missing `threadId`"))?;
        self.stored_thread(thread_id)
    }

    fn stored_thread(&self, thread_id: &str) -> std::result::Result<&StoredThread, RequestError> {
        self.store
            .thread(thread_id)
            .ok_or_else(|| RequestError::invalid(format!("unknown thread `{thread_id}`")))
    }

    fn subscribe(&mut self, connection: ConnectionId, thread_id: &str) {
        if !self.connections.contains_key(&connection) {
            return;
        }
        self.subscribers
            .entry(thread_id.to_string())
            .or_default()
            .insert(connection);
    }

    pub(super) fn subscribers_of(&self, thread_id: &str) -> HashSet<ConnectionId> {
        self.subscribers.get(thread_id).cloned().unwrap_or_default()
    }

    pub(super) fn broadcast(&self, thread_id: &str, message: &Value) {
        let Some(subscribers) = self.subscribers.get(thread_id) else {
            return;
        };
        for connection in subscribers {
            self.send(*connection, message);
        }
    }

    pub(super) fn send(&self, connection: ConnectionId, message: &Value) {
        if let Some(outbox) = self.connections.get(&connection) {
            // 닫힌 접속은 곧 disconnect 된다. 보내지 못한 글자는 버린다.
            let _ = outbox.send(message.to_string());
        }
    }
}

fn sort_ascending(params: &Value, default_ascending: bool) -> bool {
    match params.get("sortDirection").and_then(Value::as_str) {
        Some("asc") => true,
        Some("desc") => false,
        _ => default_ascending,
    }
}

/// Validate all input fields against the same bundled v2 schema as the response tests.
fn is_user_input_list(input: &Value) -> bool {
    static VALIDATOR: OnceLock<jsonschema::Validator> = OnceLock::new();
    let validator = VALIDATOR.get_or_init(|| {
        let root: Value = serde_json::from_str(include_str!(
            "../../../../schema/codex_app_server_protocol.v2.schemas.json"
        ))
        .expect("bundled v2 schema parses");
        let schema = json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "array",
            "minItems": 1,
            "items": { "$ref": "#/definitions/UserInput" },
            "definitions": root["definitions"],
        });
        jsonschema::draft7::new(&schema).expect("bundled UserInput schema compiles")
    });
    validator.is_valid(input)
}

fn ensure_response_size(value: &Value) -> std::result::Result<(), RequestError> {
    if value.to_string().len() > MAX_PAGE_BYTES {
        return Err(RequestError::invalid(
            "response too large; use paginated turn/item reads",
        ));
    }
    Ok(())
}

/// The last returned ID is the cursor, so new turns at the head do not shift the next page.
fn page<'a, T>(
    entries: Vec<&'a T>,
    params: &Value,
    id: impl Fn(&'a T) -> &'a str,
    value: impl Fn(&'a T) -> Value,
    max_bytes: usize,
) -> RequestResult {
    let cursor = params.get("cursor").filter(|cursor| !cursor.is_null());
    let start = match cursor {
        None => 0,
        Some(cursor) => {
            let cursor = cursor
                .as_str()
                .ok_or_else(|| RequestError::invalid("invalid cursor"))?;
            entries
                .iter()
                .position(|entry| id(entry) == cursor)
                .ok_or_else(|| RequestError::invalid("unknown cursor"))?
                + 1
        }
    };
    let limit = match params.get("limit").filter(|limit| !limit.is_null()) {
        None => MAX_PAGE_ITEMS,
        Some(limit) => limit
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| RequestError::invalid("invalid limit"))?
            .min(MAX_PAGE_ITEMS as u64) as usize,
    };
    let mut data = Vec::new();
    let mut bytes = 0;
    let mut last = None;
    for entry in entries.iter().copied().skip(start).take(limit) {
        let item = value(entry);
        let item_bytes = item.to_string().len() + 1;
        if bytes + item_bytes > max_bytes {
            if data.is_empty() {
                return Err(RequestError::invalid("single record exceeds page size"));
            }
            break;
        }
        bytes += item_bytes;
        data.push(item);
        last = Some(id(entry));
    }
    let next = if start + data.len() < entries.len() {
        last
    } else {
        None
    };
    Ok(json!({ "data": data, "nextCursor": next }))
}

fn item_lifecycle(turn: &TurnRecord, item: &Value) -> [(String, Value); 2] {
    let notification = |method: &str, time_field: &str| {
        (
            turn.thread_id.clone(),
            wire::notification(
                method,
                json!({ "threadId": turn.thread_id, "turnId": turn.id, "item": item, time_field: now_millis() }),
            ),
        )
    };
    [
        notification("item/started", "startedAtMs"),
        notification("item/completed", "completedAtMs"),
    ]
}

fn turn_completed(thread_id: &str, turn: Value) -> (String, Value) {
    let goal_managed = turn["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("goal-"));
    let mut params = json!({ "threadId": thread_id, "turn": turn });
    if goal_managed {
        params["akraGoalManaged"] = json!(true);
    }
    (
        thread_id.to_string(),
        wire::notification("turn/completed", params),
    )
}

/// The text and images the page receives. Text is required. Images come only as base64 `data:` URLs of a
/// known type; other input kinds are refused, not dropped.
fn page_input(input: &Value) -> std::result::Result<(String, Vec<ChatPageImage>), String> {
    let kinds = || {
        format!(
            "the ChatGPT PoC host sends text with at most {MAX_IMAGES} base64 data URL images (png, jpeg, webp, gif)"
        )
    };
    let mut texts = Vec::new();
    let mut images = Vec::new();
    let mut total = 0;
    for entry in input.as_array().ok_or_else(kinds)? {
        match entry.get("type").and_then(Value::as_str) {
            Some("text") => texts.push(
                entry
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(kinds)?,
            ),
            Some("image") => {
                let url = entry.get("url").and_then(Value::as_str).ok_or_else(kinds)?;
                let (image, size) = data_url_image(url).ok_or_else(kinds)?;
                total += size;
                if size > MAX_IMAGE_BYTES || total > MAX_IMAGES_TOTAL_BYTES {
                    return Err(format!(
                        "ChatGPT images are at most {} MiB each and {} MiB together",
                        MAX_IMAGE_BYTES >> 20,
                        MAX_IMAGES_TOTAL_BYTES >> 20
                    ));
                }
                images.push(image);
            }
            _ => return Err(kinds()),
        }
    }
    if images.len() > MAX_IMAGES {
        return Err(kinds());
    }
    let instruction = texts.join("\n\n");
    if instruction.trim().is_empty() || instruction.encode_utf16().count() > MAX_INSTRUCTION_CHARS {
        return Err(format!(
            "a ChatGPT turn needs text of at most {MAX_INSTRUCTION_CHARS} characters"
        ));
    }
    Ok((instruction, images))
}

/// A `data:<type>;base64,<data>` image and its decoded size. `None` for another URL, type or bad base64.
fn data_url_image(url: &str) -> Option<(ChatPageImage, usize)> {
    use base64::Engine;
    let (mime_type, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    if !IMAGE_TYPES.contains(&mime_type) {
        return None;
    }
    let size = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?
        .len();
    (size > 0).then(|| {
        let image = ChatPageImage {
            mime_type: mime_type.to_string(),
            data: data.to_string(),
        };
        (image, size)
    })
}

fn first_text(input: &Value) -> Option<String> {
    input.as_array()?.iter().find_map(|entry| {
        (entry.get("type")? == "text")
            .then(|| entry.get("text")?.as_str().map(str::to_string))
            .flatten()
    })
}

pub(super) fn new_id(prefix: &str) -> String {
    format!("{prefix}-{:032x}", rand::random::<u128>())
}

fn now_seconds() -> i64 {
    chrono::Utc::now().timestamp()
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn page_input_keeps_data_url_images_within_the_limits() {
        let png = "iVBORw0KGgo=";
        let (text, images) = page_input(&json!([
            {"type": "text", "text": "a"},
            {"type": "image", "url": format!("data:image/png;base64,{png}")},
            {"type": "text", "text": "b"},
        ]))
        .unwrap();
        assert_eq!(text, "a\n\nb");
        assert_eq!(
            images,
            [ChatPageImage {
                mime_type: "image/png".into(),
                data: png.into(),
            }]
        );
        let image = json!({"type": "image", "url": format!("data:image/gif;base64,{png}")});
        let mut eleven = vec![json!({"type": "text", "text": "x"})];
        eleven.extend(std::iter::repeat_n(image, MAX_IMAGES + 1));
        assert!(page_input(&Value::Array(eleven)).is_err());
        let large = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            vec![0u8; MAX_IMAGE_BYTES + 1],
        );
        let refused = page_input(&json!([
            {"type": "text", "text": "x"},
            {"type": "image", "url": format!("data:image/jpeg;base64,{large}")},
        ]))
        .unwrap_err();
        assert!(refused.contains("20 MiB"), "{refused}");
        assert!(
            page_input(&json!([
                {"type": "text", "text": "x"},
                {"type": "image", "url": "data:image/png;base64,not base64"},
            ]))
            .is_err()
        );
    }

    #[test]
    fn page_stops_at_byte_budget_and_returns_a_continuation() {
        let entries = [
            json!({"id":"first","text":"abcdef"}),
            json!({"id":"second","text":"abcdef"}),
        ];
        let budget = entries[0].to_string().len() + 1;
        let first = page(
            entries.iter().collect(),
            &json!({}),
            |item| item["id"].as_str().unwrap(),
            Value::clone,
            budget,
        )
        .ok()
        .unwrap();
        assert_eq!(first["data"], json!([entries[0]]));
        assert_eq!(first["nextCursor"], "first");
        let second = page(
            entries.iter().collect(),
            &json!({"cursor":first["nextCursor"]}),
            |item| item["id"].as_str().unwrap(),
            Value::clone,
            budget + 1,
        )
        .ok()
        .unwrap();
        assert_eq!(second["data"], json!([entries[1]]));
        assert_eq!(second["nextCursor"], Value::Null);
        assert!(
            page(
                entries.iter().collect(),
                &json!({}),
                |item| item["id"].as_str().unwrap(),
                Value::clone,
                1
            )
            .is_err()
        );
    }
}
