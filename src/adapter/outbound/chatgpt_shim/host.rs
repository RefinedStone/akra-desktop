//! shim host 의 상태와 메서드 처리이다 (plan 37 §5.3). 접속마다 보낼 글자를 담는 통로가 있고, thread 를 구독한
//! 접속에 알림을 보낸다. 상태는 lock 하나 아래에서 바뀌므로 한 요청의 응답과 알림은 순서대로 나간다.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use anyhow::Result;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use super::model::ChatgptModelCatalog;
use super::store::{
    ChatgptShimStore, ItemRecord, StoreRecord, StoredThread, StoredTurn, ThreadRecord, TurnRecord,
};
use super::wire;

/// JSON-RPC: 지원하지 않는 메서드이다.
const METHOD_NOT_FOUND: i64 = -32601;
/// JSON-RPC: 인자가 틀렸다 (없는 thread 등).
const INVALID_PARAMS: i64 = -32602;
/// JSON-RPC: 저장소 쓰기 실패 등 shim 안의 오류이다.
const INTERNAL_ERROR: i64 = -32603;
// Leave headroom below the Gateway's 256 MiB frame limit.
const MAX_INPUT_BYTES: usize = 64 << 20;
const MAX_PAGE_BYTES: usize = 128 << 20;
const MAX_PAGE_ITEMS: usize = 100;
/// A1 의 고정 답이다. 실제 송신은 B1 이 잇는다.
pub(super) const FAKE_AGENT_TEXT: &str =
    "ChatGPT PoC 의 가짜 답입니다. 아직 ChatGPT 로 보내지 않습니다 (plan 37 A1).";

pub(super) type ConnectionId = u64;

pub(super) struct ChatgptShimState {
    store: ChatgptShimStore,
    /// `model/list` 와 `turn/start` 의 모델 표이다. B1 이 core `models()` 의 목록으로 바꿀 수 있다.
    models: ChatgptModelCatalog,
    home: String,
    next_connection: ConnectionId,
    connections: HashMap<ConnectionId, UnboundedSender<String>>,
    subscribers: HashMap<String, HashSet<ConnectionId>>,
}

/// 요청 처리의 실패이다. 응답의 JSON-RPC 오류가 된다.
struct RequestError {
    code: i64,
    message: String,
}

impl RequestError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: INVALID_PARAMS,
            message: message.into(),
        }
    }

    fn internal(error: anyhow::Error) -> Self {
        Self {
            code: INTERNAL_ERROR,
            message: format!("{error:#}"),
        }
    }
}

type RequestResult = std::result::Result<Value, RequestError>;

impl ChatgptShimState {
    pub(super) fn open(directory: &Path) -> Result<Self> {
        Ok(Self {
            store: ChatgptShimStore::open(directory)?,
            models: ChatgptModelCatalog::default_catalog(),
            home: directory.display().to_string(),
            next_connection: 0,
            connections: HashMap::new(),
            subscribers: HashMap::new(),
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
        for subscribers in self.subscribers.values_mut() {
            subscribers.remove(&connection);
        }
    }

    /// 접속이 보낸 글자 프레임 하나를 처리한다. 요청이면 응답을 보내고, 알림과 응답은 버린다. shim 은 서버
    /// 요청(승인 등)을 보내지 않으므로 클라이언트의 응답은 받을 곳이 없다 (승인은 C3 부터).
    pub(super) fn handle_text(&mut self, connection: ConnectionId, text: &str) {
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let (Some(id), Some(method)) = (
            message.get("id"),
            message.get("method").and_then(Value::as_str),
        ) else {
            return;
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let mut notifications = Vec::new();
        let response = match self.dispatch(connection, method, &params, &mut notifications) {
            Ok(result) => wire::result(id, result),
            Err(error) => wire::error(id, error.code, error.message),
        };
        self.send(connection, &response);
        for (thread_id, notification) in notifications {
            self.broadcast(&thread_id, &notification);
        }
    }

    fn dispatch(
        &mut self,
        connection: ConnectionId,
        method: &str,
        params: &Value,
        notifications: &mut Vec<(String, Value)>,
    ) -> RequestResult {
        match method {
            "initialize" => Ok(wire::initialize(&self.home)),
            "model/list" => Ok(self.models.model_list()),
            "thread/list" => Ok(self.list_threads(params)),
            "thread/read" => self.read_thread(params),
            "thread/turns/list" => self.list_turns(params),
            "thread/items/list" => self.list_items(params),
            "thread/resume" => self.resume_thread(connection, params),
            "thread/unsubscribe" => Ok(self.unsubscribe(connection, params)),
            "thread/start" => self.start_thread(connection, params, notifications),
            "turn/start" => self.start_turn(connection, params, notifications),
            // A1 의 턴은 응답 전에 끝나므로 멈출 것이 없다. driver 의 중지는 B1 이 잇는다.
            "turn/interrupt" | "thread/stop" => self.known_thread(params).map(|_| json!({})),
            _ => Err(RequestError {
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
        response["model"] = json!(
            self.models.model_id(
                thread
                    .turns
                    .iter()
                    .rev()
                    .find_map(|turn| turn.record.driver_input.as_ref())
            )
        );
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
        let now = now_seconds();
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|cwd| Path::new(cwd).is_absolute())
            .unwrap_or(&self.home)
            .to_string();
        let record = ThreadRecord {
            id: new_id("chatgpt-thread"),
            created_at: now,
            updated_at: now,
            cwd: cwd.clone(),
            preview: String::new(),
        };
        let thread_id = record.id.clone();
        self.store
            .append(StoreRecord::Thread(record))
            .map_err(RequestError::internal)?;
        self.subscribe(connection, &thread_id);
        let thread = self.stored_thread(&thread_id)?;
        let thread_value = wire::thread(thread, false);
        notifications.push((
            thread_id,
            wire::notification("thread/started", json!({ "thread": thread_value })),
        ));
        Ok(wire::thread_session(thread_value, &cwd))
    }

    /// 가짜 턴 하나를 만든다 (A1): 사용자 입력을 `userMessage` 로, 고정 글을 `agentMessage` 로 저장하고 끝낸다.
    /// 응답은 진행 중인 턴이고, 알림은 응답 뒤에 나간다 (Codex 와 같은 순서). 턴을 만든 뒤의 실패는 응답 오류가
    /// 아니라 `failed` 턴으로 알린다. 그래서 `turn/started` 를 받은 클라이언트는 늘 `turn/completed` 도 받는다.
    fn start_turn(
        &mut self,
        connection: ConnectionId,
        params: &Value,
        notifications: &mut Vec<(String, Value)>,
    ) -> RequestResult {
        let thread_id = self.known_thread(params)?.record.id.clone();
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
            return Err(RequestError::invalid("turn/start input exceeds 64 MiB"));
        }
        // shortcut: 도구 턴은 아직 없다 (connector 는 C1). C1 이 connector 를 고르면 여기에 true 를 넘긴다.
        let previous = self
            .known_thread(params)?
            .turns
            .iter()
            .rev()
            .find_map(|turn| turn.record.driver_input.as_ref());
        let driver_input = self
            .models
            .resolve(params, false, previous)
            .map_err(RequestError::invalid)?;
        let started_ms = now_millis();
        let mut turn = TurnRecord {
            id: new_id("chatgpt-turn"),
            thread_id: thread_id.clone(),
            status: "inProgress".to_string(),
            started_at: now_seconds(),
            completed_at: None,
            duration_ms: None,
            error: None,
            driver_input,
        };
        self.persist(StoreRecord::Turn(turn.clone()))?;
        self.subscribe(connection, &thread_id);
        let started_turn = self.turn_value(&thread_id, &turn.id)?;
        notifications.push((
            thread_id.clone(),
            wire::notification(
                "turn/started",
                json!({ "threadId": thread_id, "turn": started_turn }),
            ),
        ));

        let outcome = self.add_fake_items(&turn, &input, notifications);
        turn.status = if outcome.is_ok() {
            "completed"
        } else {
            "failed"
        }
        .to_string();
        turn.error = outcome.err().map(|error| error.message);
        turn.completed_at = Some(now_seconds());
        turn.duration_ms = Some(now_millis() - started_ms);
        let completed_turn = self.finish_turn(turn);
        if let Err(error) = self.touch_thread(&thread_id, &input) {
            // 미리보기와 갱신 시각은 턴의 결과가 아니다. 저장하지 못해도 턴은 끝난 것으로 알린다.
            tracing::warn!(error = %error.message, "chatgpt shim could not update the thread after a turn");
        }
        notifications.push((
            thread_id.clone(),
            wire::notification(
                "turn/completed",
                json!({ "threadId": thread_id, "turn": completed_turn }),
            ),
        ));
        Ok(json!({ "turn": started_turn }))
    }

    fn add_fake_items(
        &mut self,
        turn: &TurnRecord,
        input: &Value,
        notifications: &mut Vec<(String, Value)>,
    ) -> std::result::Result<(), RequestError> {
        let user_item = wire::user_message(&new_id("chatgpt-item"), input);
        let agent_item = wire::agent_message(&new_id("chatgpt-item"), FAKE_AGENT_TEXT);
        let lifecycle = |method: &str, item: &Value, time_field: &str| {
            (
                turn.thread_id.clone(),
                wire::notification(
                    method,
                    json!({ "threadId": turn.thread_id, "turnId": turn.id, "item": item, time_field: now_millis() }),
                ),
            )
        };
        for item in [user_item, agent_item] {
            self.persist(StoreRecord::Item(ItemRecord {
                thread_id: turn.thread_id.clone(),
                turn_id: turn.id.clone(),
                item: item.clone(),
            }))?;
            notifications.push(lifecycle("item/started", &item, "startedAtMs"));
            notifications.push(lifecycle("item/completed", &item, "completedAtMs"));
        }
        Ok(())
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
            // 저장소가 `interrupted` 로 읽는다.
            tracing::warn!(error = %error.message, "chatgpt shim could not store the end of a turn");
            self.store.remember(StoreRecord::Turn(turn.clone()));
        }
        wire::turn(&StoredTurn {
            record: turn,
            items,
        })
    }

    /// 턴 뒤에 `updatedAt` 을 올리고, 미리보기가 비었으면 첫 글 입력으로 채운다.
    fn touch_thread(
        &mut self,
        thread_id: &str,
        input: &Value,
    ) -> std::result::Result<(), RequestError> {
        let mut record = self.stored_thread(thread_id)?.record.clone();
        record.updated_at = now_seconds();
        if record.preview.is_empty() {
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
        self.subscribers
            .entry(thread_id.to_string())
            .or_default()
            .insert(connection);
    }

    fn broadcast(&self, thread_id: &str, message: &Value) {
        let Some(subscribers) = self.subscribers.get(thread_id) else {
            return;
        };
        for connection in subscribers {
            self.send(*connection, message);
        }
    }

    fn send(&self, connection: ConnectionId, message: &Value) {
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

fn first_text(input: &Value) -> Option<String> {
    input.as_array()?.iter().find_map(|entry| {
        (entry.get("type")? == "text")
            .then(|| entry.get("text")?.as_str().map(str::to_string))
            .flatten()
    })
}

fn new_id(prefix: &str) -> String {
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
