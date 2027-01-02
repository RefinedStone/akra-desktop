//! 끊긴 연결 뒤의 복구를 로컬 가짜 app-server 로 확인한다. 실제 계정과 모델은 쓰지 않는다.
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::super::runtime::SharedAppServerRuntime;
use super::super::{InteractiveTurnRuntimePort, PlanningThreadLauncher, SharedAppServer};
use super::{AppServerConnectionConfig, AppServerExecutionPolicy, CodexAppServerAdapter};
use crate::application::port::conversation_stream::{
    ConversationStreamEvent, conversation_stream_channel,
};
use crate::domain::conversation::ConversationTurnOptions;
use crate::domain::turn_terminal::ConversationTurnTerminalOutcome;

/// `codex app-server proxy` 처럼 stdio 로 WebSocket 을 말하게 한다. JSON 한 줄이 text 메시지 하나이다.
const WEBSOCKET_STDIO: &str = r#"
import base64, hashlib, struct, sys

class WebSocketStdio:
    def __init__(self):
        self.source, self.sink, self.pending = sys.stdin.buffer, sys.stdout.buffer, ""
        key = ""
        while header := self.source.readline().strip().decode():
            if header.lower().startswith("sec-websocket-key:"):
                key = header.split(":", 1)[1].strip()
        digest = hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
        self.sink.write(b"HTTP/1.1 101 Switching Protocols\r\nSec-WebSocket-Accept: " + base64.b64encode(digest) + b"\r\n\r\n")
        self.sink.flush()

    def __iter__(self):
        return self

    def __next__(self):
        head = self.source.read(2)
        if len(head) < 2 or head[0] & 15 == 8:
            raise StopIteration
        size = head[1] & 127
        if size == 126:
            size = struct.unpack(">H", self.source.read(2))[0]
        elif size == 127:
            size = struct.unpack(">Q", self.source.read(8))[0]
        mask = self.source.read(4)
        return bytes(byte ^ mask[index % 4] for index, byte in enumerate(self.source.read(size))).decode()

    def write(self, text):
        self.pending += text

    def flush(self):
        body, self.pending = self.pending.strip().encode(), ""
        if body:
            size = bytes([len(body)]) if len(body) < 126 else bytes([126]) + struct.pack(">H", len(body))
            self.sink.write(b"\x81" + size + body)
            self.sink.flush()

sys.stdin = sys.stdout = WebSocketStdio()
"#;

struct FakeAppServer {
    adapter: CodexAppServerAdapter,
    script: PathBuf,
}

impl FakeAppServer {
    fn start(scenario: &str) -> Self {
        Self::start_script(scenario, super::fake_codex_script())
    }

    /// Gateway 의 app-server 를 함께 쓰는 adapter 이다. 연결마다 가짜 proxy 가 하나 뜬다.
    fn start_shared(scenario: &str) -> Self {
        let script = format!("{WEBSOCKET_STDIO}{}", super::fake_codex_script());
        let mut fake = Self::start_script(scenario, &script);
        fake.adapter = fake
            .adapter
            .clone()
            .through_shared_app_server(SharedAppServer::Upstream("fixture".to_string()));
        fake
    }

    fn start_script(scenario: &str, body: &str) -> Self {
        let program = if cfg!(windows) { "python" } else { "python3" };
        let interpreter = Command::new(program)
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .unwrap();
        assert!(interpreter.status.success());
        let script = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-recovery-{}-{}.py",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::write(&script, body).unwrap();
        let mut environment = vec![
            ("AKRA_FAKE_APP_SERVER_SCENARIO".into(), scenario.into()),
            (
                "AKRA_FAKE_APP_SERVER_MARKER".into(),
                script.with_extension("marker").into_os_string(),
            ),
            (
                "AKRA_FAKE_APP_SERVER_LOG".into(),
                script.with_extension("log").into_os_string(),
            ),
            (
                "AKRA_CONFORMANCE_CWD".into(),
                std::env::current_dir().unwrap().into_os_string(),
            ),
            ("PYTHONIOENCODING".into(), "utf-8".into()),
        ];
        if let Some(path) = std::env::var_os("PATH") {
            environment.push(("PATH".into(), path));
        }
        let config = AppServerConnectionConfig::default()
            .with_test_process(
                String::from_utf8(interpreter.stdout).unwrap().trim(),
                environment,
            )
            .with_test_script(&script);
        Self {
            adapter: CodexAppServerAdapter::with_configs(
                "recovery",
                "fixture",
                config,
                AppServerExecutionPolicy::default(),
            ),
            script,
        }
    }

    fn requests(&self) -> Vec<Value> {
        std::fs::read_to_string(self.script.with_extension("log"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Drop for FakeAppServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.script.with_extension("marker"));
        let _ = std::fs::remove_file(self.script.with_extension("log"));
        let _ = std::fs::remove_file(&self.script);
    }
}

#[test]
fn a_failed_stream_on_the_shared_app_server_interrupts_its_turn_over_a_new_connection() {
    let fake = FakeAppServer::start_shared("stream_contract_violation");
    let cwd = std::env::current_dir().unwrap();
    let (sender, receiver) = conversation_stream_channel();

    let error = fake
        .adapter
        .run_new_thread_stream(
            cwd.to_str().unwrap(),
            "prompt",
            &[],
            ConversationTurnOptions::default(),
            sender,
        )
        .expect_err("an unscoped item must fail the stream");

    let turn_id = receiver
        .try_iter()
        .find_map(|event| match event {
            ConversationStreamEvent::TurnStarted { turn_id, .. } => Some(turn_id),
            _ => None,
        })
        .expect("the turn was started");
    let requests = fake.requests();
    let methods = requests
        .iter()
        .map(|request| request["method"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        methods,
        [
            "initialize",
            "initialized",
            "thread/start",
            "turn/start",
            "initialize",
            "initialized",
            "turn/interrupt",
            // The interrupt answer is not proof, so the turn is read until it shows its end.
            "thread/read",
            "thread/read",
        ]
    );
    let interrupt = &requests[6]["params"];
    assert_eq!(interrupt["threadId"], "started-thread");
    assert_eq!(interrupt["turnId"], turn_id.as_str());
    assert!(
        error
            .to_string()
            .contains(&format!("turn {turn_id} has ended")),
        "{error:#}"
    );
}

#[test]
fn a_shared_turn_that_ends_as_unknown_is_stopped_over_a_new_connection() {
    let fake = FakeAppServer::start_shared("non_retry_error_without_end");
    let cwd = std::env::current_dir().unwrap();
    let (sender, _receiver) = conversation_stream_channel();

    let receipt = fake
        .adapter
        .run_new_thread_stream(
            cwd.to_str().unwrap(),
            "prompt",
            &[],
            ConversationTurnOptions::default(),
            sender,
        )
        .expect("the grace period ends with an unknown receipt");

    assert!(matches!(
        receipt.outcome,
        ConversationTurnTerminalOutcome::Unknown { .. }
    ));
    let requests = fake.requests();
    let interrupt = requests
        .iter()
        .find(|request| request["method"] == "turn/interrupt")
        .expect("no terminal event was seen, so the turn must be stopped");
    assert_eq!(interrupt["params"]["turnId"], receipt.turn_id.as_str());
    assert_eq!(requests.last().unwrap()["method"], "thread/read");
    let notices = fake.adapter.shared_runtime.lock().unwrap().take_notices();
    let ended = format!("turn {} has ended", receipt.turn_id);
    assert!(
        notices.iter().any(|notice| notice.contains(&ended)),
        "{notices:?}"
    );
}

#[test]
fn a_shared_turn_without_proof_of_its_end_is_stopped_again_before_the_next_turn() {
    let fake = FakeAppServer::start_shared("stream_contract_violation_unreadable");
    let cwd = std::env::current_dir().unwrap();
    let (sender, _receiver) = conversation_stream_channel();
    let error = fake
        .adapter
        .run_new_thread_stream(
            cwd.to_str().unwrap(),
            "prompt",
            &[],
            ConversationTurnOptions::default(),
            sender,
        )
        .expect_err("an unscoped item must fail the stream");
    assert!(
        error.to_string().contains("may still be running"),
        "{error:#}"
    );
    let first_run = fake.requests().len();

    let (sender, receiver) = conversation_stream_channel();
    fake.adapter
        .run_turn_stream(
            "started-thread",
            "prompt",
            &[],
            ConversationTurnOptions::default(),
            sender,
        )
        .expect_err("an unscoped item must fail the stream");

    let requests = fake.requests();
    let interrupted = |requests: &[Value]| {
        requests
            .iter()
            .filter(|request| request["method"] == "turn/interrupt")
            .map(|request| request["params"].clone())
            .collect::<Vec<_>>()
    };
    let next_start = first_run
        + requests[first_run..]
            .iter()
            .position(|request| request["method"] == "turn/start")
            .expect("the next turn starts");
    let first_turn = interrupted(&requests[..first_run]);
    assert_eq!(first_turn.len(), 1);
    assert_eq!(interrupted(&requests[first_run..next_start]), first_turn);
    assert!(receiver.try_iter().any(|event| matches!(
        event,
        ConversationStreamEvent::StatusUpdated { text } if text.contains("may still be running")
    )));
}

#[test]
fn a_failed_planning_turn_on_the_shared_app_server_is_stopped_by_its_interrupt() {
    let fake = FakeAppServer::start_shared("stream_contract_violation_ephemeral");
    let cwd = std::env::current_dir().unwrap();
    let (sender, _receiver) = conversation_stream_channel();

    let error = fake
        .adapter
        .run_hidden_planning_thread(cwd.to_str().unwrap(), "prompt", None, None, sender, None)
        .expect_err("an unscoped item must fail the stream");

    assert!(error.to_string().contains("has ended"), "{error:#}");
    assert!(fake.adapter.lock_unfinished_shared_turns().is_empty());
    let methods = fake.requests();
    let methods = methods.iter().map(|request| &request["method"]);
    let after_interrupt = methods.skip_while(|method| *method != "turn/interrupt");
    assert_eq!(
        after_interrupt.collect::<Vec<_>>(),
        ["turn/interrupt", "thread/read", "thread/read"],
        "the end is confirmed only after the thread is no longer active"
    );
}

#[test]
fn a_shared_connection_that_was_dropped_while_idle_is_replaced_before_the_next_turn() {
    let fake = FakeAppServer::start_shared("slow_client_disconnected_once");
    let cwd = std::env::current_dir().unwrap();
    let (sender, _receiver) = conversation_stream_channel();
    fake.adapter
        .run_new_thread_stream(
            cwd.to_str().unwrap(),
            "first",
            &[],
            ConversationTurnOptions::default(),
            sender,
        )
        .expect("the first turn ends before the connection is dropped");

    let (sender, _receiver) = conversation_stream_channel();
    fake.adapter
        .run_turn_stream(
            "started-thread",
            "second",
            &[],
            ConversationTurnOptions::default(),
            sender,
        )
        .expect("the next turn uses a new connection");

    let requests = fake.requests();
    let count = |method: &str| {
        requests
            .iter()
            .filter(|request| request["method"] == method)
            .count()
    };
    assert_eq!(count("initialize"), 2);
    assert_eq!(count("turn/start"), 2, "each turn starts one time");
}

#[test]
fn a_failed_shared_connection_is_replaced_before_the_next_turn() {
    let fake = FakeAppServer::start("invalid_utf8_once");
    let mut runtime = SharedAppServerRuntime::default();
    runtime.ensure_connected(&fake.adapter).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.connection_mut().unwrap().is_alive().is_ok() {
        assert!(
            Instant::now() < deadline,
            "the bad line must fail the connection"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    runtime
        .ensure_connected(&fake.adapter)
        .expect("a failed connection must be replaced like an exited one");

    assert!(runtime.connection_mut().unwrap().is_alive().unwrap());
    let notices = runtime.take_notices();
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("connection failed")),
        "{notices:?}"
    );
}
