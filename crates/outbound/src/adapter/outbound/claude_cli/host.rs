//! Desktop 대화를 `claude` CLI 로 실행하는 app-server 대역 host 이다 (plan 17 R7 C3). Gateway 는 다른 host 와
//! 똑같이 중계한다 (D-11). Codex v2 메서드의 일부에만 답하고, 나머지는 JSON-RPC 오류로 답한다.
//!
//! 명령은 작업 폴더만 쓰는 sandbox 에서 묻지 않고 실행한다. 그 밖의 권한은 `approvals` 가 사용자에게 묻는다.
mod approvals;
mod input;
mod items;
mod records;
mod search;
mod settings;
mod state;
mod store;
mod talk;
#[cfg(all(test, unix))]
mod tests;
mod turns;
mod wire;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

pub(super) use self::approvals::ApprovalInbox;
pub use self::approvals::{PERMISSION_COMMAND, ask_permission};
use self::input::UserInput;
use self::items::ItemReader;
use self::records::ClaudeRecords;
use self::search::Search;
use self::settings::TurnSettings;
use self::state::{HostState, MAX_MESSAGE_BYTES};
use self::store::TurnStatus;
pub use self::talk::ClaudeTalks;
use super::process::{ClaudeProcess, ProcessOutput};
use super::stream::{self, ClaudeEvent};
use super::{ClaudeCliWorkerAdapter, Session, Turn, TurnIdentity, terminal_outcome};
use crate::adapter::outbound::app_server::{WorkerExecutionPolicy, WorkerStopSignal};
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamSnapshot, GatewayUpstreamStream,
};
use crate::domain::conversation_runtime_envelope::{
    ConversationRuntimeApprovalPolicy, ConversationRuntimeSandboxPolicy,
};
use crate::domain::turn_terminal::ConversationTurnTerminalOutcome;

const DUPLEX_BUFFER_BYTES: usize = 1 << 20;
/// 실행 중인 `claude` 가 자기 명령을 정리할 시간(5초)보다 길다.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(8);
/// 답이 끝난 뒤 다음 입력 제안을 기다리는 시간이다. 그동안 턴은 진행 중으로 보인다.
const SUGGESTION_TIMEOUT: Duration = Duration::from_secs(5);
const CONVERSATION_INSTRUCTION: &str = "The user talks to you in Akra Desktop. Shell commands run in a sandbox that can write only in the working directory and has no network. When a command needs more access, run it outside the sandbox: the user sees an approval request and can deny it. Do not work around a denied request.";

pub struct ClaudeGatewayUpstream {
    host: Arc<ClaudeHost>,
    claude_config_dir: PathBuf,
    started_at: String,
    generation: watch::Sender<u64>,
}

struct ClaudeHost {
    directory: PathBuf,
    worker: ClaudeCliWorkerAdapter,
    /// 켜면 Claude 가 턴마다 요청을 한 번 더 할 수 있다. 그래서 기본은 꺼짐이다.
    prompt_suggestions: bool,
    state: Mutex<HostState>,
    /// 대화의 글에서 찾는 동안 잠근다.
    searching: Mutex<()>,
}

/// `turn/start` 가 저장했고 아직 실행하지 않은 턴이다.
struct PendingTurn {
    thread_id: String,
    turn_id: String,
    session_id: String,
    session_started: bool,
    cwd: String,
    prompt: UserInput,
    settings: TurnSettings,
    stop: Arc<AtomicBool>,
}

/// 답한 뒤에 상태를 잠그지 않고 할 일이다.
enum Pending {
    Turn(PendingTurn),
    Search {
        connection: u64,
        id: serde_json::Value,
        search: Search,
    },
}

impl ClaudeGatewayUpstream {
    /// `directory` 는 이 host 전용 폴더이다. 없으면 만든다. `claude_config_dir` 은 Claude Code 의 설정 폴더이다.
    pub fn open(
        directory: &Path,
        claude_config_dir: PathBuf,
        prompt_suggestions: bool,
    ) -> Result<Self> {
        Self::with_worker(
            directory,
            claude_config_dir,
            ClaudeCliWorkerAdapter::new(conversation_policy(), WorkerStopSignal::default()),
            prompt_suggestions,
        )
    }

    fn with_worker(
        directory: &Path,
        claude_config_dir: PathBuf,
        worker: ClaudeCliWorkerAdapter,
        prompt_suggestions: bool,
    ) -> Result<Self> {
        Ok(Self {
            host: Arc::new(ClaudeHost {
                directory: directory.to_path_buf(),
                worker,
                prompt_suggestions,
                state: Mutex::new(HostState::open(
                    directory,
                    ClaudeRecords::new(claude_config_dir.clone()),
                )?),
                searching: Mutex::new(()),
            }),
            claude_config_dir,
            started_at: chrono::Utc::now().to_rfc3339(),
            generation: watch::channel(0).0,
        })
    }

    /// 이 PC 의 Claude Code 대화에서 말만 읽는 길이다. 만들 때는 기록을 읽지 않는다.
    pub fn talks(&self) -> ClaudeTalks {
        let records = ClaudeRecords::new(self.claude_config_dir.clone());
        ClaudeTalks::new(self.host.clone(), records)
    }
}

/// `wire::thread_session` 이 클라이언트에 같은 정책을 알린다.
fn conversation_policy() -> WorkerExecutionPolicy {
    WorkerExecutionPolicy {
        approval: ConversationRuntimeApprovalPolicy::OnRequest,
        sandbox: ConversationRuntimeSandboxPolicy::WorkspaceWrite {
            network_access: None,
            writable_roots: None,
            writable_roots_truncated: false,
            exclude_tmpdir_env_var: None,
            exclude_slash_tmp: None,
        },
    }
}

impl GatewayUpstreamPort for ClaudeGatewayUpstream {
    /// 앱을 닫아도 턴은 이어진다. Gateway 는 그 턴이 끝날 때까지 유휴가 아니다.
    fn has_pending_work(&self) -> bool {
        self.host.state().has_running_turns()
    }

    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        let (gateway_side, host_side) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
        tokio::spawn(serve_connection(host_side, self.host.clone()));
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

    /// 실행 중인 턴을 멈추고, 턴이 `claude` 를 끝내고 결과를 저장할 때까지 기다린다.
    fn shutdown(&self) {
        self.host.state().close();
        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        while self.host.state().has_running_turns() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

async fn serve_connection(stream: tokio::io::DuplexStream, host: Arc<ClaudeHost>) {
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let websocket = match tokio_tungstenite::accept_async_with_config(stream, Some(config)).await {
        Ok(websocket) => websocket,
        Err(error) => {
            tracing::warn!(error = %error, "claude host inner handshake failed");
            return;
        }
    };
    let (mut sink, mut source) = websocket.split();
    let (outbox, mut outgoing) = mpsc::unbounded_channel::<String>();
    let connection = host.state().connect(outbox);
    loop {
        tokio::select! {
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    // Claude 의 기록 파일은 수십 MB 일 수 있다. 읽는 동안 Gateway 의 다른 접속을 막지 않는다.
                    let handler = host.clone();
                    let pending = tokio::task::spawn_blocking(move || {
                        handler.state().handle_text(connection, text.as_str())
                    });
                    if let Ok(Some(pending)) = pending.await {
                        let host = host.clone();
                        std::thread::spawn(move || host.run(pending));
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            Some(text) = outgoing.recv() => {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        }
    }
    host.state().disconnect(connection);
}

impl ClaudeHost {
    fn state(&self) -> MutexGuard<'_, HostState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self, pending: Pending) {
        match pending {
            Pending::Turn(turn) => self.run_turn(&turn),
            Pending::Search {
                connection,
                id,
                search,
            } => {
                // 기록 하나가 200 MB 를 넘기도 한다. 한 번에 하나만 훑어 메모리에 하나만 올린다.
                let one = self.searching.lock();
                let found = search.run(|| self.state().wants_search(connection, &id));
                drop(one);
                self.state().answer_search(connection, &id, found);
            }
        }
    }

    fn run_turn(&self, turn: &PendingTurn) {
        let mut items = ItemReader::new(turn.cwd.clone());
        let mut suggestion = None;
        let (status, error) = match self.stream_turn(turn, &mut items, &mut suggestion) {
            Ok(ConversationTurnTerminalOutcome::Completed) => (TurnStatus::Completed, None),
            Ok(ConversationTurnTerminalOutcome::Interrupted) => (TurnStatus::Interrupted, None),
            Ok(outcome) => (TurnStatus::Failed, Some(outcome.status_error_summary())),
            // 시작 중에 멈춘 실행도 오류로 끝난다.
            Err(_) if turn.stop.load(Ordering::Relaxed) => (TurnStatus::Interrupted, None),
            Err(error) => (TurnStatus::Failed, Some(format!("{error:#}"))),
        };
        let mut state = self.state();
        state.apply_items(turn, items.finish());
        state.end_turn(turn, status, error);
        if let Some(suggestion) = suggestion.filter(|_| status == TurnStatus::Completed) {
            state.suggest_prompt(turn, &suggestion);
        }
    }

    fn stream_turn(
        &self,
        turn: &PendingTurn,
        items: &mut ItemReader,
        suggestion: &mut Option<String>,
    ) -> Result<ConversationTurnTerminalOutcome> {
        let approvals = ApprovalInbox::open(&self.directory, &turn.turn_id)?;
        let mut command = self.worker.command(
            &Turn {
                cwd: &turn.cwd,
                evidence_root: None,
                prompt: &turn.prompt.text,
                service_name: "akra-desktop",
                session: if turn.session_started {
                    Session::Resumed {
                        session_id: &turn.session_id,
                        developer_instructions: Some(CONVERSATION_INSTRUCTION),
                    }
                } else {
                    Session::New {
                        developer_instructions: CONVERSATION_INSTRUCTION,
                    }
                },
                environment: Vec::new(),
                continuation_permit: None,
                approvals: Some(&approvals),
                user_settings: Some(&turn.settings.terminal),
            },
            &turn.session_id,
        )?;
        command.arg("--include-partial-messages");
        command.args(&turn.settings.arguments);
        // 글 입력은 그림을 싣지 못한다.
        let stdin = if turn.prompt.images.is_empty() {
            turn.prompt.text.clone()
        } else {
            command.args(["--input-format", "stream-json"]);
            turn.prompt.stream_json()
        };
        if self.prompt_suggestions {
            // 값을 받을 수 있는 옵션이다. 뒤의 인자를 값으로 읽지 않게 마지막에 둔다.
            command.arg("--prompt-suggestions");
        }
        let stop = || turn.stop.load(Ordering::Relaxed);
        let mut process = ClaudeProcess::spawn(command, &stdin)?;
        let identity = TurnIdentity {
            session_id: turn.session_id.clone(),
            thread_id: turn.thread_id.clone(),
            turn_id: turn.turn_id.clone(),
        };
        self.worker
            .wait_for_init(&mut process, &turn.cwd, &identity, &stop)?;
        let mut last_result = None;
        let mut session_started = turn.session_started;
        // 답이 끝나 제안만 남았을 때 있다. 그 뒤의 중단과 시간 초과는 끝난 답을 바꾸지 않는다.
        let mut suggestion_deadline: Option<Instant> = None;
        loop {
            if suggestion_deadline.is_some_and(|deadline| stop() || Instant::now() >= deadline) {
                process.stop();
                return Ok(ConversationTurnTerminalOutcome::Completed);
            }
            if stop() {
                process.stop();
                return Ok(ConversationTurnTerminalOutcome::Interrupted);
            }
            let line = match process.next()? {
                ProcessOutput::Line(line) => line,
                // 앞의 줄을 다 읽은 뒤에 묻는다. 그래야 카드가 가리키는 아이템이 이미 화면에 있다.
                ProcessOutput::Idle => {
                    for request in approvals.take() {
                        let item_id = items.open_tool(&request.tool, &request.input);
                        self.state().ask(turn, item_id, request);
                    }
                    continue;
                }
                ProcessOutput::Ended(status) => {
                    return Ok(terminal_outcome(last_result, status, &turn.session_id));
                }
            };
            let Ok(value) = serde_json::from_slice(&line) else {
                continue;
            };
            for event in stream::parse_value(&value) {
                match event {
                    ClaudeEvent::Result(result) => {
                        let answered = result.outcome == ConversationTurnTerminalOutcome::Completed
                            && result.session_id == turn.session_id;
                        suggestion_deadline = (self.prompt_suggestions && answered)
                            .then(|| Instant::now() + SUGGESTION_TIMEOUT);
                        last_result = Some(result);
                    }
                    ClaudeEvent::PromptSuggestion(text)
                        if self.prompt_suggestions && value["session_id"] == turn.session_id =>
                    {
                        *suggestion = Some(text);
                    }
                    _ => {}
                }
            }
            let events = items.read(&value);
            if events.is_empty() {
                continue;
            }
            // 답이 이어진다. 앞의 결과와 제안은 이 턴의 끝이 아니다.
            suggestion_deadline = None;
            *suggestion = None;
            let mut state = self.state();
            if !session_started {
                session_started = true;
                state.session_started(&turn.thread_id);
            }
            state.apply_items(turn, events);
        }
    }
}
