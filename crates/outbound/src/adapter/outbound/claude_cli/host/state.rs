//! Claude host 의 상태와 메서드 처리이다. lock 하나 아래에서 바뀌므로 응답과 알림은 순서대로 나간다.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use super::approvals::{ApprovalInbox, ToolRequest};
use super::input::{Image, UserInput};
use super::items::ItemEvent;
use super::records::{AutomatedTurn, ClaudeRecords, RecordThread};
use super::search::Search;
use super::settings::TerminalSettings;
use super::store::{
    ClaudeHostStore, StoreRecord, StoredThread, StoredTurn, ThreadRecord, TurnRecord, TurnStatus,
};
use super::wire;
use super::{Pending, PendingTurn};
use crate::adapter::outbound::app_server::new_uuid;
use crate::domain::host_text::{HostText, HostTextCode};
use crate::domain::parallel_agent_profile::{claude_session_id, claude_thread_id};

const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
/// Gateway 세션의 상한(256 MiB)보다 작다. 넘는 메시지는 접속을 닫는다.
pub(super) const MAX_MESSAGE_BYTES: usize = 128 << 20;
const MAX_PAGE_BYTES: usize = 64 << 20;
const MAX_PAGE_ENTRIES: usize = 100;
/// 저장하는 글이다. 보낼 때 `wire::turn` 이 code 와 영어로 바꾼다.
pub(super) const RESTARTED: &str = "Gateway 가 다시 시작되어 턴이 끊겼습니다.";

type ConnectionId = u64;

struct RunningTurn {
    turn_id: String,
    stop: Arc<AtomicBool>,
}

pub(super) struct HostState {
    store: ClaudeHostStore,
    records: ClaudeRecords,
    home: String,
    next_connection: ConnectionId,
    connections: HashMap<ConnectionId, UnboundedSender<String>>,
    subscribers: HashMap<String, HashSet<ConnectionId>>,
    /// 접속마다 마지막으로 찾은 요청의 id 이다.
    searches: HashMap<ConnectionId, Value>,
    /// thread id 마다 하나이다. 한 세션에 두 프로세스가 쓰면 Claude 의 기록이 어긋난다.
    running: HashMap<String, RunningTurn>,
    approvals: Vec<PendingApproval>,
    /// "이 세션 동안 허용" 한 것이다. thread id 와 범위이다. Gateway 를 다시 시작하면 다시 묻는다.
    allowed: HashSet<(String, String)>,
    closing: bool,
}

/// 사용자의 답을 기다리는 요청이다.
struct PendingApproval {
    id: String,
    thread_id: String,
    message: Value,
    request: ToolRequest,
}

struct RequestError {
    code: i64,
    message: String,
    text: Option<HostTextCode>,
}

/// 응답과, 응답 뒤에 할 일이다.
struct Reply {
    result: Value,
    /// 이 접속에만 보낸다.
    requests: Vec<Value>,
    notifications: Vec<(String, Value)>,
    turn: Option<PendingTurn>,
}

impl From<Value> for Reply {
    fn from(result: Value) -> Self {
        Self {
            result,
            requests: Vec::new(),
            notifications: Vec::new(),
            turn: None,
        }
    }
}

impl From<anyhow::Error> for RequestError {
    fn from(error: anyhow::Error) -> Self {
        Self {
            code: INTERNAL_ERROR,
            message: format!("{error:#}"),
            text: None,
        }
    }
}

type RequestResult<T = Reply> = std::result::Result<T, RequestError>;

fn invalid(message: impl Into<String>) -> RequestError {
    RequestError {
        code: INVALID_PARAMS,
        message: message.into(),
        text: None,
    }
}

fn refused(text: HostTextCode) -> RequestError {
    RequestError {
        text: Some(text.clone()),
        ..invalid(text.english())
    }
}

impl HostState {
    pub(super) fn open(directory: &Path, records: ClaudeRecords) -> Result<Self> {
        let mut store = ClaudeHostStore::open(directory)?;
        ApprovalInbox::remove_stale(directory);
        // 앞선 Gateway 가 턴을 끝내지 못하고 죽었다. 그 `claude` 의 출력은 다시 읽을 수 없다.
        let cut: Vec<TurnRecord> = store
            .threads()
            .iter()
            .flat_map(|thread| &thread.turns)
            .filter(|turn| turn.record.status == TurnStatus::InProgress)
            .map(|turn| turn.record.clone())
            .collect();
        for turn in cut {
            store.append(StoreRecord::Turn(ended(
                turn,
                TurnStatus::Failed,
                Some(RESTARTED.to_string()),
            )))?;
        }
        Ok(Self {
            store,
            records,
            home: directory.display().to_string(),
            next_connection: 0,
            connections: HashMap::new(),
            subscribers: HashMap::new(),
            searches: HashMap::new(),
            running: HashMap::new(),
            approvals: Vec::new(),
            allowed: HashSet::new(),
            closing: false,
        })
    }

    /// 이 host 가 시작했거나 이은 대화이다. 세션의 id 와 대화의 id 이다.
    pub(super) fn sessions(&self) -> HashMap<String, String> {
        let threads = self.store.threads().iter().map(|thread| &thread.record);
        threads
            .map(|record| (record.session_id.clone(), record.id.clone()))
            .collect()
    }

    /// 이 host 가 시작한 턴이다. 시작한 차례대로이다.
    pub(super) fn own_turns(&self, thread_id: &str) -> Vec<TurnRecord> {
        let thread = self.store.thread(thread_id).into_iter();
        let turns = thread.flat_map(|thread| &thread.turns);
        turns.map(|turn| turn.record.clone()).collect()
    }

    pub(super) fn connect(&mut self, outbox: UnboundedSender<String>) -> ConnectionId {
        self.next_connection += 1;
        self.connections.insert(self.next_connection, outbox);
        self.next_connection
    }

    pub(super) fn disconnect(&mut self, connection: ConnectionId) {
        self.connections.remove(&connection);
        self.searches.remove(&connection);
        for subscribers in self.subscribers.values_mut() {
            subscribers.remove(&connection);
        }
    }

    pub(super) fn has_running_turns(&self) -> bool {
        !self.running.is_empty()
    }

    /// 새 턴을 막고 실행 중인 턴에 중단을 요청한다.
    pub(super) fn close(&mut self) {
        self.closing = true;
        for turn in self.running.values() {
            turn.stop.store(true, Ordering::Relaxed);
        }
    }

    /// 요청 하나에 답한다. 알림은 버린다. 돌려준 일은 부른 쪽이 상태를 잠그지 않고 한다.
    pub(super) fn handle_text(&mut self, connection: ConnectionId, text: &str) -> Option<Pending> {
        let message: Value = serde_json::from_str(text).ok()?;
        let id = message.get("id")?;
        let Some(method) = message["method"].as_str() else {
            self.answer_approval(id, &message["result"]["decision"]);
            return None;
        };
        if method == "thread/search"
            && let Some(search) = self.search(&message["params"])
        {
            let id = id.clone();
            self.searches.insert(connection, id.clone());
            return Some(Pending::Search {
                connection,
                id,
                search,
            });
        }
        let reply = match self.dispatch(connection, method, &message["params"]) {
            Ok(reply) => reply,
            Err(error) => {
                self.send(connection, error_response(id, &error));
                return None;
            }
        };
        let mut response =
            json!({ "jsonrpc": "2.0", "id": id, "result": reply.result }).to_string();
        if response.len() > MAX_MESSAGE_BYTES {
            response = error_response(
                id,
                &invalid("response too large; use paginated turn/item reads"),
            );
        }
        self.send(connection, response);
        for request in reply.requests {
            self.send(connection, request.to_string());
        }
        for (thread_id, notification) in reply.notifications {
            self.broadcast(&thread_id, &notification);
        }
        reply.turn.map(Pending::Turn)
    }

    fn search(&mut self, params: &Value) -> Option<Search> {
        let mut listed = self.list_threads(params);
        let threads = listed["data"].as_array_mut()?.drain(..);
        let recorded = threads.filter_map(|thread| {
            let path = self.records.path(thread["sessionId"].as_str()?)?;
            Some((thread, path))
        });
        Search::new(params, recorded.collect())
    }

    /// 같은 접속이 다시 찾거나 끊기면 앞의 검색은 필요 없다.
    pub(super) fn wants_search(&self, connection: ConnectionId, id: &Value) -> bool {
        self.searches.get(&connection) == Some(id)
    }

    pub(super) fn answer_search(&self, connection: ConnectionId, id: &Value, found: Option<Value>) {
        let response = match found {
            Some(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
            None => error_response(id, &invalid("replaced by a newer search")),
        };
        self.send(connection, response);
    }

    fn dispatch(
        &mut self,
        connection: ConnectionId,
        method: &str,
        params: &Value,
    ) -> RequestResult {
        match method {
            "initialize" => Ok(wire::initialize(&self.home).into()),
            "model/list" => Ok(self.records.terminal_settings().model_list().into()),
            "thread/list" => Ok(self.list_threads(params).into()),
            "thread/search" => Err(invalid("missing `searchTerm`")),
            "thread/loaded/list" => Ok(self.list_terminals().into()),
            "thread/read" => {
                let include_turns = params["includeTurns"] == Value::Bool(true);
                let stored = self.view(thread_id(params)?)?;
                let mut thread = wire::thread(&stored, include_turns);
                // Desktop 이 이 세션을 터미널에서 이어도 되는지 본다. 턴을 거절하는 것과 같은 검사이다.
                thread["akraOpenPid"] =
                    json!(self.records.open_elsewhere(&stored.record.session_id));
                let record = self.records.read(&stored.record.session_id);
                // 기록이 없는 세션은 `--session-id` 로 시작하고, 있는 세션은 `--resume` 으로만 열린다.
                thread["akraRecorded"] = json!(record.is_some());
                thread["akraPullRequests"] =
                    json!(record.map_or_else(Vec::new, |record| record.pull_requests));
                Ok(json!({ "thread": thread }).into())
            }
            "thread/turns/list" => self.list_turns(params).map(Reply::from),
            "thread/items/list" => self.list_items(params).map(Reply::from),
            "thread/start" => self.start_thread(connection, params),
            "thread/resume" => {
                let thread = self.view(thread_id(params)?)?;
                let include_turns = params["excludeTurns"] != Value::Bool(true);
                let settings = self.records.terminal_settings().resolve(&thread.record);
                let session = wire::thread_session(&thread, include_turns, &settings);
                let id = thread.record.id;
                let waiting = self.approvals.iter().filter(|known| known.thread_id == id);
                let requests = waiting.map(|known| known.message.clone()).collect();
                self.subscribe(connection, id);
                Ok(Reply {
                    requests,
                    ..session.into()
                })
            }
            "thread/unsubscribe" => Ok(self.unsubscribe(connection, params).into()),
            "turn/start" => self.start_turn(connection, params),
            "turn/interrupt" | "thread/stop" => self.interrupt(params).map(Reply::from),
            _ => Err(RequestError {
                code: METHOD_NOT_FOUND,
                message: format!("the Claude host does not support `{method}`"),
                text: None,
            }),
        }
    }

    /// 터미널에 열려 있는 대화와 그 상태이다. 상태는 Claude Code 가 적은 글 그대로이다.
    fn list_terminals(&self) -> Value {
        let terminals: Vec<Value> = self
            .records
            .terminals()
            .filter_map(|session| {
                let session_id = session["sessionId"].as_str()?;
                let mut stored = self.store.threads().iter();
                let id = stored
                    .find(|thread| thread.record.session_id == session_id)
                    .map_or_else(
                        || claude_thread_id(session_id),
                        |thread| thread.record.id.clone(),
                    );
                Some(json!({
                    "threadId": id,
                    "status": session["status"],
                    "waitingFor": session["waitingFor"],
                    "statusAtMs": session["statusUpdatedAt"],
                    "promptedAtMs": session["promptedAt"],
                    "recordedAtMs": self.records.changed_at_ms(session_id),
                }))
            })
            .collect();
        let ids: Vec<&Value> = terminals
            .iter()
            .map(|terminal| &terminal["threadId"])
            .collect();
        json!({ "data": ids, "nextCursor": null, "akraTerminals": terminals })
    }

    /// 이 host 의 대화와, 터미널에서 한 최근 대화이다.
    fn list_threads(&mut self, params: &Value) -> Value {
        // 이 host 에는 보관이 없다.
        if params["archived"] == Value::Bool(true) {
            return json!({ "data": [], "nextCursor": null });
        }
        let mut records: HashMap<String, RecordThread> = self
            .records
            .recent()
            .into_iter()
            .map(|record| (record.thread.record.session_id.clone(), record))
            .collect();
        // 실패한 마지막 턴 뒤에 사용자가 터미널에서 이어 갔을 수 있다. 그 대화만 기록과 합쳐서 본다.
        let failed: Vec<String> = self
            .store
            .threads()
            .iter()
            .filter(|thread| {
                let last = thread.turns.last().map(|turn| &turn.record);
                let record = records.get(&thread.record.session_id);
                // 끝난 시각은 쓰지 않는다: 끊긴 턴의 끝은 Gateway 가 다시 시작한 때이다.
                last.zip(record).is_some_and(|(turn, record)| {
                    turn.status == TurnStatus::Failed
                        && record.thread.record.updated_at >= turn.started_at_ms / 1000
                })
            })
            .map(|thread| thread.record.id.clone())
            .collect();
        let mut merged: HashMap<String, StoredThread> = failed
            .into_iter()
            .filter_map(|id| {
                let stored = self.store.thread(&id)?;
                let record = self.records.outline(&stored.record.session_id)?;
                let bare = StoredThread {
                    record: stored.record.clone(),
                    name: None,
                    recap: None,
                    said_at: None,
                    turns: stored.turns.iter().map(bare_turn).collect(),
                };
                Some((id, without_items(&merge(bare, &record))))
            })
            .collect();
        // shortcut: 커서 없이 전부 준다. 대화가 수천 개가 되면 limit 과 cursor 를 쓴다.
        let mut threads: Vec<StoredThread> = self
            .store
            .threads()
            .iter()
            .map(|thread| {
                let mut listed = merged
                    .remove(&thread.record.id)
                    .unwrap_or_else(|| without_items(thread));
                if let Some(record) = records.remove(&thread.record.session_id) {
                    describe(&mut listed, &record.thread);
                }
                listed
            })
            .collect();
        threads.extend(
            records
                .into_values()
                .filter(|record| !record.automated)
                .map(|record| record.thread),
        );
        threads.sort_by_key(|thread| std::cmp::Reverse(thread.record.updated_at));
        let data: Vec<Value> = threads
            .iter()
            .map(|thread| wire::thread(thread, false))
            .collect();
        json!({ "data": data, "nextCursor": null })
    }

    fn list_turns(&mut self, params: &Value) -> RequestResult<Value> {
        let mut turns = self.view(thread_id(params)?)?.turns;
        if params["sortDirection"] != "asc" {
            turns.reverse();
        }
        page(&turns, params, |turn| Some(&turn.record.id), wire::turn)
    }

    fn list_items(&mut self, params: &Value) -> RequestResult<Value> {
        let turn_id = params["turnId"].as_str();
        let mut items: Vec<Value> = self
            .view(thread_id(params)?)?
            .turns
            .into_iter()
            .filter(|turn| turn_id.is_none_or(|id| turn.record.id == id))
            .flat_map(|turn| turn.items)
            .collect();
        if params["sortDirection"] == "desc" {
            items.reverse();
        }
        page(&items, params, |item| item["id"].as_str(), Value::clone)
    }

    fn start_thread(&mut self, connection: ConnectionId, params: &Value) -> RequestResult {
        let cwd = params["cwd"]
            .as_str()
            .filter(|cwd| Path::new(cwd).is_absolute() && Path::new(cwd).is_dir())
            .ok_or_else(|| refused(HostText::FolderRequired.with(&[])))?;
        refuse_settings(params)?;
        let session_id = new_uuid();
        let id = claude_thread_id(&session_id);
        let now = now_millis() / 1000;
        let mut record = ThreadRecord {
            id: id.clone(),
            session_id,
            session_started: false,
            created_at: now,
            updated_at: now,
            cwd: cwd.to_string(),
            preview: String::new(),
            chosen_model: None,
            chosen_effort: None,
        };
        TerminalSettings::choose(&mut record, params).map_err(invalid)?;
        let settings = self.records.terminal_settings().resolve(&record);
        self.store.append(StoreRecord::Thread(record))?;
        self.subscribe(connection, id.clone());
        let thread = self.stored_thread(&id)?;
        let session = wire::thread_session(thread, false, &settings);
        let started = wire::notification("thread/started", json!({ "thread": session["thread"] }));
        Ok(Reply {
            result: session,
            requests: Vec::new(),
            notifications: vec![(id, started)],
            turn: None,
        })
    }

    fn start_turn(&mut self, connection: ConnectionId, params: &Value) -> RequestResult {
        if self.closing {
            return Err(refused(HostText::HostClosing.with(&[])));
        }
        refuse_settings(params)?;
        let prompt = user_input(&params["input"])?;
        let id = thread_id(params)?;
        let mut thread = match self.store.thread(id) {
            Some(thread) => thread.record.clone(),
            None => {
                let mut record = self.view(id)?.record;
                // 터미널의 글은 저장소에 옮기지 않는다.
                record.preview.clear();
                record
            }
        };
        if self.running.contains_key(&thread.id) {
            return Err(invalid(
                "a turn is already running on this thread; interrupt it first",
            ));
        }
        if !Path::new(&thread.cwd).is_dir() {
            return Err(refused(HostText::FolderMissing.with(&[&thread.cwd])));
        }
        if let Some(pid) = self.records.open_elsewhere(&thread.session_id) {
            return Err(refused(HostText::OpenElsewhere.with(&[&pid.to_string()])));
        }
        TerminalSettings::choose(&mut thread, params).map_err(invalid)?;
        let settings = self.records.terminal_settings().resolve(&thread);
        if !thread.session_started {
            let record = self.records.read(&thread.session_id);
            thread.session_started = record.is_some_and(|record| used_in_terminal(&record));
        }
        // 시작하다 멈춘 실행이 그 id 를 이미 썼을 수 있다. `claude` 는 쓴 id 를 새 세션으로 받지 않는다.
        if !thread.session_started {
            thread.session_id = new_uuid();
        }
        thread.updated_at = now_millis() / 1000;
        if thread.preview.is_empty() {
            thread.preview = prompt.preview();
        }
        let turn = TurnRecord {
            id: new_uuid(),
            thread_id: thread.id.clone(),
            status: TurnStatus::InProgress,
            started_at_ms: now_millis(),
            completed_at_ms: None,
            error: None,
        };
        let user_message = wire::user_message(&new_uuid(), &prompt);
        self.store.append(StoreRecord::Thread(thread.clone()))?;
        self.store.append(StoreRecord::Turn(turn.clone()))?;
        if let Err(error) = self.store.append(item_record(&turn, user_message.clone())) {
            self.store_end(ended(turn, TurnStatus::Failed, Some(format!("{error:#}"))));
            return Err(error.into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.running.insert(
            thread.id.clone(),
            RunningTurn {
                turn_id: turn.id.clone(),
                stop: stop.clone(),
            },
        );
        self.subscribe(connection, thread.id.clone());

        let turn_value = self.turn_value(&turn.thread_id, &turn.id);
        let started = wire::notification(
            "turn/started",
            json!({ "threadId": thread.id, "turn": turn_value }),
        );
        let notifications = [
            wire::settings_updated(&thread.id, &thread.cwd, &settings),
            self.status_changed(&thread.id),
            started,
            item_notification("item/started", &turn, &user_message),
            item_notification("item/completed", &turn, &user_message),
        ];
        Ok(Reply {
            result: json!({ "turn": turn_value }),
            requests: Vec::new(),
            notifications: notifications
                .into_iter()
                .map(|notification| (thread.id.clone(), notification))
                .collect(),
            turn: Some(PendingTurn {
                thread_id: thread.id,
                turn_id: turn.id,
                session_id: thread.session_id,
                session_started: thread.session_started,
                cwd: thread.cwd,
                prompt,
                settings,
                stop,
            }),
        })
    }

    /// 표시만 한다. 턴의 스레드가 프로세스를 끝내고 턴을 닫는다.
    fn interrupt(&mut self, params: &Value) -> RequestResult<Value> {
        let thread_id = thread_id(params)?;
        if let Some(running) = self.running.get(thread_id)
            && params["turnId"]
                .as_str()
                .is_none_or(|turn_id| turn_id == running.turn_id)
        {
            running.stop.store(true, Ordering::Relaxed);
            self.withdraw_approvals(thread_id);
        }
        Ok(json!({}))
    }

    /// 이 세션은 이제 `--resume` 으로 잇는다.
    pub(super) fn session_started(&mut self, thread_id: &str) {
        let Some(thread) = self.store.thread(thread_id) else {
            return;
        };
        let mut record = thread.record.clone();
        record.session_started = true;
        self.append_or_remember(|| StoreRecord::Thread(record.clone()));
    }

    pub(super) fn apply_items(&mut self, turn: &PendingTurn, events: Vec<ItemEvent>) {
        let Some(record) = self.turn_record(&turn.thread_id, &turn.turn_id) else {
            return;
        };
        for event in events {
            let notification = match event {
                ItemEvent::Started(item) => {
                    // 끝난 아이템만 파일에 쓴다. 다시 시작하면 그 턴은 끊긴 턴이다.
                    self.store.remember(item_record(&record, item.clone()));
                    item_notification("item/started", &record, &item)
                }
                ItemEvent::TextDelta { item_id, delta } => {
                    // 도중에 다시 연 화면도 답의 앞부분을 읽는다.
                    self.store.push_text(&record, &item_id, &delta);
                    wire::notification(
                        "item/agentMessage/delta",
                        json!({
                            "threadId": record.thread_id, "turnId": record.id,
                            "itemId": item_id, "delta": delta,
                        }),
                    )
                }
                ItemEvent::Completed(item) => {
                    self.append_or_remember(|| item_record(&record, item.clone()));
                    item_notification("item/completed", &record, &item)
                }
            };
            self.broadcast(&record.thread_id, &notification);
        }
    }

    /// 보는 사람이 없어도 기다린다. 대화를 여는 클라이언트가 이 요청을 받는다.
    pub(super) fn ask(&mut self, turn: &PendingTurn, item_id: Option<&str>, request: ToolRequest) {
        // 중단한 턴이다. hook 은 턴의 폴더가 사라지면 끝난다.
        if turn.stop.load(Ordering::Relaxed) {
            return;
        }
        if self
            .allowed
            .contains(&(turn.thread_id.clone(), request.scope()))
        {
            request.answer(true);
            return;
        }
        let id = new_uuid();
        let message = wire::approval_request(&id, turn, item_id.unwrap_or(&id), &request);
        self.broadcast(&turn.thread_id, &message);
        self.approvals.push(PendingApproval {
            id,
            thread_id: turn.thread_id.clone(),
            message,
            request,
        });
    }

    /// 결정이 아닌 응답은 버린다. 쓰기를 끈 창은 오류로 답하는데, 그것은 사용자의 거부가 아니다.
    fn answer_approval(&mut self, id: &Value, decision: &Value) {
        let (allow, remember) = match decision.as_str() {
            Some("accept") => (true, false),
            Some("acceptForSession") => (true, true),
            Some("decline" | "cancel") => (false, false),
            _ => return,
        };
        let Some(index) = self.approvals.iter().position(|known| *id == known.id) else {
            return;
        };
        let approval = self.approvals.remove(index);
        if remember {
            self.allowed
                .insert((approval.thread_id.clone(), approval.request.scope()));
        }
        approval.request.answer(allow);
        self.close_approval(&approval);
    }

    /// 턴이 끝나거나 멈추면 늦은 답이 아무것도 허용하지 않게 한다.
    fn withdraw_approvals(&mut self, thread_id: &str) {
        let (withdrawn, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.approvals)
            .into_iter()
            .partition(|approval| approval.thread_id == thread_id);
        self.approvals = waiting;
        for approval in &withdrawn {
            self.close_approval(approval);
        }
    }

    /// 다른 창의 카드도 지운다.
    fn close_approval(&self, approval: &PendingApproval) {
        let params = json!({ "threadId": approval.thread_id, "requestId": approval.id });
        let resolved = wire::notification("serverRequest/resolved", params);
        self.broadcast(&approval.thread_id, &resolved);
    }

    pub(super) fn end_turn(
        &mut self,
        turn: &PendingTurn,
        status: TurnStatus,
        error: Option<String>,
    ) {
        self.running.remove(&turn.thread_id);
        self.withdraw_approvals(&turn.thread_id);
        let Some(record) = self.turn_record(&turn.thread_id, &turn.turn_id) else {
            return;
        };
        self.store_end(ended(record, status, error));
        let completed = wire::notification(
            "turn/completed",
            json!({
                "threadId": turn.thread_id,
                "turn": self.turn_value(&turn.thread_id, &turn.turn_id),
            }),
        );
        self.broadcast(&turn.thread_id, &completed);
        self.broadcast(&turn.thread_id, &self.status_changed(&turn.thread_id));
    }

    /// 지금 열린 화면에만 보낸다. 저장하지 않으므로 다시 연 대화에는 나오지 않는다.
    pub(super) fn suggest_prompt(&self, turn: &PendingTurn, suggestion: &str) {
        let suggested = wire::notification(
            "akra/claude/promptSuggestion",
            json!({
                "threadId": turn.thread_id, "turnId": turn.turn_id, "suggestion": suggestion,
            }),
        );
        self.broadcast(&turn.thread_id, &suggested);
    }

    fn store_end(&mut self, turn: TurnRecord) {
        self.append_or_remember(|| StoreRecord::Turn(turn.clone()));
    }

    /// 실행 중에는 디스크 오류로 턴을 버리지 않는다. 이 실행 동안은 메모리의 기록을 보인다.
    fn append_or_remember(&mut self, record: impl Fn() -> StoreRecord) {
        if let Err(error) = self.store.append(record()) {
            tracing::warn!(error = %error, "claude host could not store a record");
            self.store.remember(record());
        }
    }

    /// 화면에 보일 대화이다. 이 host 의 턴은 저장소에서, 나머지는 Claude 의 기록에서 온다.
    fn view(&mut self, id: &str) -> RequestResult<StoredThread> {
        let Some(stored) = self.store.thread(id) else {
            return claude_session_id(id)
                .and_then(|session_id| self.records.read(session_id))
                .filter(|record| !record.automated)
                .map(|record| record.thread)
                .ok_or_else(|| invalid(format!("unknown thread `{id}`")));
        };
        let thread = stored.clone();
        Ok(match self.records.read(&thread.record.session_id) {
            Some(record) => merge(thread, &record),
            None => thread,
        })
    }

    fn stored_thread(&self, id: &str) -> RequestResult<&StoredThread> {
        self.store
            .thread(id)
            .ok_or_else(|| invalid(format!("unknown thread `{id}`")))
    }

    fn stored_turn(&self, thread_id: &str, turn_id: &str) -> Option<&StoredTurn> {
        self.store
            .thread(thread_id)?
            .turns
            .iter()
            .find(|turn| turn.record.id == turn_id)
    }

    fn turn_record(&self, thread_id: &str, turn_id: &str) -> Option<TurnRecord> {
        Some(self.stored_turn(thread_id, turn_id)?.record.clone())
    }

    fn turn_value(&self, thread_id: &str, turn_id: &str) -> Value {
        self.stored_turn(thread_id, turn_id)
            .map_or(Value::Null, wire::turn)
    }

    /// Desktop 은 이 알림으로 진행 중인 대화를 안다.
    fn status_changed(&self, thread_id: &str) -> Value {
        let status = self
            .store
            .thread(thread_id)
            .map_or(Value::Null, wire::thread_status);
        wire::notification(
            "thread/status/changed",
            json!({ "threadId": thread_id, "status": status }),
        )
    }

    fn subscribe(&mut self, connection: ConnectionId, thread_id: String) {
        self.subscribers
            .entry(thread_id)
            .or_default()
            .insert(connection);
    }

    fn unsubscribe(&mut self, connection: ConnectionId, params: &Value) -> Value {
        let subscribers = params["threadId"]
            .as_str()
            .and_then(|id| self.subscribers.get_mut(id));
        let status = match subscribers.map(|subscribers| subscribers.remove(&connection)) {
            None => "notLoaded",
            Some(true) => "unsubscribed",
            Some(false) => "notSubscribed",
        };
        json!({ "status": status })
    }

    /// 대화의 상태는 모든 접속이 받는다. 다시 붙은 화면은 열지 않은 대화를 구독하지 않으므로, 구독자에게만 보내면
    /// 그 대화의 "진행 중" 표시가 끝나지 않는다.
    fn broadcast(&self, thread_id: &str, message: &Value) {
        if message["method"] == "thread/status/changed" {
            for connection in self.connections.keys() {
                self.send(*connection, message.to_string());
            }
            return;
        }
        for connection in self.subscribers.get(thread_id).into_iter().flatten() {
            self.send(*connection, message.to_string());
        }
    }

    fn send(&self, connection: ConnectionId, message: String) {
        if let Some(outbox) = self.connections.get(&connection) {
            // 닫힌 접속은 곧 disconnect 된다.
            let _ = outbox.send(message);
        }
    }
}

fn thread_id(params: &Value) -> RequestResult<&str> {
    params["threadId"]
        .as_str()
        .ok_or_else(|| invalid("missing `threadId`"))
}

/// 목록의 상태는 마지막 턴에서 나온다. 글은 필요 없다.
fn without_items(thread: &StoredThread) -> StoredThread {
    StoredThread {
        record: thread.record.clone(),
        name: None,
        recap: None,
        said_at: None,
        turns: thread.turns.last().map(bare_turn).into_iter().collect(),
    }
}

fn bare_turn(turn: &StoredTurn) -> StoredTurn {
    StoredTurn::new(turn.record.clone())
}

/// 이 host 의 턴과, 터미널에서 이어 간 턴을 시간 순서로 합친다.
fn merge(mut thread: StoredThread, record: &RecordThread) -> StoredThread {
    describe(&mut thread, &record.thread);
    let own = take_own_turns(&mut thread.turns, &record.automated_turns);
    let others = record
        .thread
        .turns
        .iter()
        .filter(|turn| !own.contains(turn.record.id.as_str()));
    thread.turns.extend(others.cloned());
    thread.turns.sort_by_key(|turn| turn.record.started_at_ms);
    thread
}

/// 이 host 의 턴은 기록에도 있다. 그 id 를 돌려주고, 사용자가 터미널에서 되돌린 턴은 `stored` 에서 뺀다.
/// 기록에는 이 host 의 턴 id 가 없으므로 실행한 시간으로 찾는다. 저장된 턴 하나는 기록의 턴 하나이다.
// shortcut: 같은 세션에 다른 `claude -p` 가 같은 순간에 쓰면 둘을 바꿔 볼 수 있다. 그때는 글도 비교한다.
fn take_own_turns<'a>(
    stored: &mut Vec<StoredTurn>,
    automated: &'a [AutomatedTurn],
) -> HashSet<&'a str> {
    let mut own = HashSet::new();
    stored.retain(|turn| {
        let ran = turn.record.started_at_ms..=turn.record.completed_at_ms.unwrap_or(i64::MAX);
        let found = automated
            .iter()
            .find(|run| ran.contains(&run.started_at_ms) && !own.contains(run.id.as_str()));
        let Some(run) = found else {
            return true;
        };
        own.insert(run.id.as_str());
        // 답을 다 받지 못한 턴은 되돌리지 않아도 가지에서 빠질 수 있다. 사용자의 글을 숨기지 않는다.
        !(run.rewound && turn.record.status == TurnStatus::Completed)
    });
    own
}

/// 사용자가 이 host 의 대화를 터미널에서 시작했거나 이었다.
fn used_in_terminal(record: &RecordThread) -> bool {
    let by_host = |id: &str| record.automated_turns.iter().any(|run| run.id == id);
    let mut turns = record.thread.turns.iter();
    turns.any(|turn| !by_host(&turn.record.id))
}

/// 제목과 첫 글은 Claude 의 기록이 먼저이다. 저장소는 이 host 에서 보낸 첫 글만 안다.
fn describe(thread: &mut StoredThread, record: &StoredThread) {
    thread.name = record.name.clone();
    thread.recap = record.recap.clone();
    thread.record.preview = record.record.preview.clone();
    // 이 host 의 턴은 기록에 말을 남기기 전에 실패할 수 있다.
    let started = thread
        .turns
        .last()
        .map(|turn| turn.record.started_at_ms / 1000);
    thread.said_at = record.said_at.max(started);
    thread.record.updated_at = thread.record.updated_at.max(record.record.updated_at);
}

fn error_response(id: &Value, error: &RequestError) -> String {
    let mut body = json!({ "code": error.code, "message": error.message });
    if let Some(text) = &error.text {
        body["data"] = json!({ "hostText": text });
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": body }).to_string()
}

/// 이 host 는 권한을 바꾸지 못한다. 바뀐 것처럼 보이지 않게 거절한다.
fn refuse_settings(params: &Value) -> RequestResult<()> {
    const FIXED: [&str; 4] = ["approvalPolicy", "sandbox", "sandboxPolicy", "permissions"];
    match FIXED.into_iter().find(|name| !params[name].is_null()) {
        Some(name) => Err(invalid(format!(
            "the Claude host does not support `{name}`"
        ))),
        None => Ok(()),
    }
}

/// 글만 받는다. 다른 입력은 버리지 않고 거절한다.
fn user_input(input: &Value) -> RequestResult<UserInput> {
    let refused = || refused(HostText::InputKinds.with(&[]));
    let (mut texts, mut images) = (Vec::new(), Vec::new());
    for entry in input.as_array().ok_or_else(refused)? {
        let field = |name: &str| entry[name].as_str().ok_or_else(refused);
        match field("type")? {
            "text" => texts.push(field("text")?),
            "image" => images.push(Image::from_data_url(field("url")?).ok_or_else(refused)?),
            _ => return Err(refused()),
        }
    }
    let text = texts.join("\n\n");
    let text = if text.trim().is_empty() {
        String::new()
    } else {
        text
    };
    if text.is_empty() && images.is_empty() {
        return Err(refused());
    }
    Ok(UserInput { text, images })
}

fn ended(mut turn: TurnRecord, status: TurnStatus, error: Option<String>) -> TurnRecord {
    turn.status = status;
    turn.error = error;
    turn.completed_at_ms = Some(now_millis());
    turn
}

fn item_record(turn: &TurnRecord, item: Value) -> StoreRecord {
    StoreRecord::Item {
        thread_id: turn.thread_id.clone(),
        turn_id: turn.id.clone(),
        item,
    }
}

fn item_notification(method: &str, turn: &TurnRecord, item: &Value) -> Value {
    let time_field = if method == "item/started" {
        "startedAtMs"
    } else {
        "completedAtMs"
    };
    wire::notification(
        method,
        json!({
            "threadId": turn.thread_id, "turnId": turn.id, "item": item, time_field: now_millis(),
        }),
    )
}

/// 마지막으로 준 id 가 커서이다. 앞에 새 턴이 생겨도 다음 쪽이 밀리지 않는다.
fn page<T>(
    entries: &[T],
    params: &Value,
    id: impl Fn(&T) -> Option<&str>,
    value: impl Fn(&T) -> Value,
) -> RequestResult<Value> {
    let start = match params["cursor"].as_str() {
        None => 0,
        Some(cursor) => {
            1 + entries
                .iter()
                .position(|entry| id(entry) == Some(cursor))
                .ok_or_else(|| invalid("unknown cursor"))?
        }
    };
    let limit = params["limit"].as_u64().map_or(MAX_PAGE_ENTRIES, |limit| {
        limit.clamp(1, MAX_PAGE_ENTRIES as u64) as usize
    });
    let mut data = Vec::new();
    let mut bytes = 0;
    for entry in entries[start..].iter().take(limit) {
        let entry = value(entry);
        bytes += entry.to_string().len();
        if bytes > MAX_PAGE_BYTES && !data.is_empty() {
            break;
        }
        data.push(entry);
    }
    let next = (start + data.len() < entries.len())
        .then(|| id(&entries[start + data.len() - 1]))
        .flatten();
    Ok(json!({ "data": data, "nextCursor": next }))
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
