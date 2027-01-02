use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

use futures_util::SinkExt;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::io::DuplexStream;
use tokio::sync::oneshot;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::super::project_context::read_apart;
use super::super::session::CLIENT_CLOSE_FLUSH_TIMEOUT;
use super::super::{
    GatewayListener, idle_interval, recorder::GatewayRecorder, serve, session::GatewayServices,
};
use super::daemon_idle::{connect, local_process, stop};
use super::{
    EchoUpstream, GatewayHosts, KernelTestFolder, connect_with_recorder, connect_with_services,
    kernel_request, next_json_matching, next_text,
};
use crate::application::port::inbound::project_context_port::*;
use crate::composition::project_context::tests::{World, hold};
use crate::domain::project_context::{ContextStatus, ForgottenProject, Piece, Project};

static CONTRACT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/project_context_contract_v1.json"
    )))
    .unwrap()
});
const LOCAL: [&str; 2] = ["/", "/host/akra-control"];

fn example_project() -> Project {
    let listed = &CONTRACT["methods"]["list"]["result"]["projects"][0];
    serde_json::from_value(listed["project"].clone()).unwrap()
}

#[derive(Default)]
struct Probe {
    disabled: std::sync::atomic::AtomicBool,
    calls: Mutex<Vec<(&'static str, Value)>>,
    failure: Mutex<Option<ProjectContextError>>,
    known: Mutex<Option<ContextResult<Vec<Project>>>>,
    pause: Mutex<Option<(oneshot::Sender<()>, mpsc::Receiver<()>)>>,
}

impl Probe {
    fn services(self: &Arc<Self>) -> GatewayServices {
        GatewayServices {
            project_context: Some(self.clone()),
            ..Default::default()
        }
    }

    fn call<T: DeserializeOwned>(
        &self,
        key: &'static str,
        params: impl Serialize,
    ) -> ContextResult<T> {
        self.calls.lock().unwrap().push((key, json!(params)));
        if let Some(error) = self.failure.lock().unwrap().take() {
            return Err(error);
        }
        let pause = self.pause.lock().unwrap().take();
        if let Some((started, release)) = pause {
            started.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        Ok(serde_json::from_value(CONTRACT["methods"][key]["result"].clone()).unwrap())
    }
}

macro_rules! forward {
    ($method:ident, $key:literal, $request:ty, $response:ty) => {
        fn $method(&self, request: $request) -> ContextResult<$response> {
            self.call($key, request)
        }
    };
}

impl ProjectContextPort for Probe {
    fn status(&self) -> ContextResult<ContextStatus> {
        self.calls.lock().unwrap().push(("status", json!({})));
        Ok(ContextStatus {
            enabled: !self.disabled.load(std::sync::atomic::Ordering::Relaxed),
            ..Default::default()
        })
    }

    fn list(&self) -> ContextResult<ListResponse> {
        self.call("list", Empty {})
    }

    /// Gateway 는 이것을 밖에 열지 않는다. `lends` 의 잠긴 이름을 가릴 때만 부른다.
    fn known(&self) -> ContextResult<Vec<Project>> {
        let known = self.known.lock().unwrap().take();
        known.unwrap_or_else(|| Ok(vec![example_project()]))
    }

    /// 듣기만 부른다. Gateway 는 이것을 밖에 열지 않는다.
    fn find_more(&self, _: FindRequest) -> ContextResult<FindResponse> {
        unreachable!()
    }

    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus> {
        self.call("setReading", SetReadingRequest { reading })
    }

    fn set_claude(&self, read: bool) -> ContextResult<ContextStatus> {
        self.call("setClaude", SetClaudeRequest { read })
    }

    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse> {
        self.call("lends", json!({"attemptIds":attempt_ids}))
    }

    forward!(configure, "configure", ConfigureRequest, ContextStatus);
    forward!(find, "find", FindRequest, FindResponse);
    forward!(lend, "lend", LendRequest, LendResponse);
    forward!(put_piece, "putPiece", PutPieceRequest, Piece);
    forward!(edit_piece, "editPiece", EditPieceRequest, Piece);
    forward!(pin_piece, "pinPiece", PinPieceRequest, Piece);
    forward!(delete_piece, "deletePiece", DeletePieceRequest, Empty);
    forward!(lock, "lock", LockRequest, Project);
    forward!(forget, "forget", ForgetRequest, ForgottenProject);
    forward!(clear_index, "clearIndex", ClearIndexRequest, ContextStatus);
    forward!(model, "model", ModelRequest, ModelStatus);
}

#[tokio::test]
async fn both_local_routes_match_every_contract_request_and_response() {
    let methods = CONTRACT["methods"].as_object().unwrap();
    assert_eq!(methods.len(), PROJECT_METHODS.len());
    for path in LOCAL {
        let probe = Arc::new(Probe::default());
        let mut socket = connect_with_services(path, probe.services()).await;
        for (key, example) in methods {
            let method = example["method"].as_str().unwrap();
            probe.disabled.store(
                method == PROJECT_STATUS_METHOD,
                std::sync::atomic::Ordering::Relaxed,
            );
            let params = example["params"].clone();
            let reply = kernel_request(&mut socket, key, method, params.clone()).await;
            assert_eq!(reply["result"], example["result"], "{path} {key}: {reply}");
            let mut calls = probe.calls.lock().unwrap();
            assert_eq!(calls.pop(), Some((key.as_str(), params)), "{key}");
            assert!(calls.drain(..).all(|(name, _)| name == "status"));
        }
    }
}

/// 빌려준 뒤에 잠갔을 수 있다. 무엇이 잠겼는지 읽지 못하면 가리지 못한 글을 보내지 않고 거절한다.
#[tokio::test]
async fn an_earlier_loan_hides_a_locked_name_and_is_refused_when_the_locks_cannot_be_read() {
    let probe = Arc::new(Probe::default());
    let mut socket = connect_with_services("/", probe.services()).await;
    let lends = &CONTRACT["methods"]["lends"];
    let text = lends["result"]["lends"][0]["piece"]["text"].as_str();
    assert_eq!(text, Some("샘플은 로컬에 둔다."));
    let locked = Project {
        id: "p-locked".into(),
        name: "샘플".into(),
        locked: true,
        ..example_project()
    };
    let unreadable = ProjectContextError::Storage("private-error-text".into());
    let mut replies = vec![];
    for known in [Ok(vec![locked]), Err(unreadable)] {
        *probe.known.lock().unwrap() = Some(known);
        let params = lends["params"].clone();
        replies.push(kernel_request(&mut socket, "lends", PROJECT_LENDS_METHOD, params).await);
        assert!(probe.known.lock().unwrap().is_none());
    }
    let shown = &replies[0]["result"]["lends"][0]["piece"];
    assert_eq!(shown["text"], "(잠긴 프로젝트)은 로컬에 둔다.");
    assert_eq!(shown["ask"], "(잠긴 프로젝트) 저장 위치는?");
    assert_eq!(
        replies[1]["error"],
        json!({"code":-32603,"message":"project storage error"})
    );
    assert!(replies[1].get("result").is_none());
}

#[tokio::test]
async fn disabled_lists_only_folders_and_refuses_all_other_work() {
    let probe = Arc::new(Probe {
        disabled: true.into(),
        ..Default::default()
    });
    let mut socket = connect_with_services("/", probe.services()).await;
    for (key, example) in CONTRACT["methods"].as_object().unwrap() {
        let method = example["method"].as_str().unwrap();
        let reply = kernel_request(&mut socket, key, method, example["params"].clone()).await;
        match method {
            PROJECT_STATUS_METHOD | PROJECT_CONFIGURE_METHOD | PROJECT_CLAUDE_METHOD => {
                assert_eq!(reply["result"], example["result"])
            }
            // The user can delete the downloaded model while the context is off. No text is read with it then.
            PROJECT_MODEL_METHOD => assert_eq!(reply["result"], example["result"]),
            PROJECT_LIST_METHOD => {
                assert!(!example["result"]["pieces"].as_array().unwrap().is_empty());
                assert_eq!(reply["result"]["projects"], example["result"]["projects"]);
                assert_eq!(reply["result"]["pieces"], json!([]));
            }
            _ => assert_eq!(reply["error"], CONTRACT["disabled"]["error"], "{key}"),
        }
    }
    assert!(probe.calls.lock().unwrap().iter().all(|(key, _)| matches!(
        *key,
        "status" | "configure" | "setClaude" | "list" | "model"
    )));
}

#[tokio::test]
async fn remote_never_reaches_the_port_and_missing_port_is_unknown() {
    let probe = Arc::new(Probe::default());
    for (path, services) in [
        ("/host/cloud", probe.services()),
        ("/", GatewayServices::default()),
        ("/host/akra-control", GatewayServices::default()),
    ] {
        let mut socket = connect_with_services(path, services).await;
        for (key, example) in CONTRACT["methods"].as_object().unwrap() {
            let method = example["method"].as_str().unwrap();
            let reply = kernel_request(&mut socket, key, method, example["params"].clone()).await;
            assert_eq!(reply["error"]["code"], -32601, "{path} {key}");
            assert!(reply.get("result").is_none());
        }
    }
    assert!(probe.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn rejects_invalid_params_and_preserves_contract_errors() {
    let probe = Arc::new(Probe::default());
    let mut socket = connect_with_services("/", probe.services()).await;
    let reply = kernel_request(
        &mut socket,
        "bad",
        PROJECT_CONFIGURE_METHOD,
        json!({"enabled":true}),
    )
    .await;
    assert_eq!(reply["error"]["code"], -32602);
    assert!(probe.calls.lock().unwrap().is_empty());
    let put = &CONTRACT["methods"]["putPiece"];
    for (error, expected) in [
        (
            ProjectContextError::Stale,
            CONTRACT["stale"]["error"].clone(),
        ),
        (
            ProjectContextError::Refused(PROJECT_LIST_UNAVAILABLE_CODE.into()),
            CONTRACT["listUnavailable"]["error"].clone(),
        ),
        (
            ProjectContextError::Storage("private-error-text".into()),
            json!({"code":-32603,"message":"project storage error"}),
        ),
        (
            ProjectContextError::AskPerson,
            json!({"code":-32000,"message":"project_context_ask_person"}),
        ),
    ] {
        *probe.failure.lock().unwrap() = Some(error);
        let reply = kernel_request(
            &mut socket,
            "put",
            PROJECT_PIECE_PUT_METHOD,
            put["params"].clone(),
        )
        .await;
        assert_eq!(reply["error"], expected);
    }
}

#[tokio::test]
async fn recording_omits_requests_replies_and_rejected_frames() {
    let folder = KernelTestFolder::new("project-recording");
    let recorder = Arc::new(GatewayRecorder::create(&folder.path).unwrap());
    let probe = Arc::new(Probe::default());
    let mut socket = connect_with_recorder(
        "/",
        probe.services(),
        GatewayHosts::new(EchoUpstream::new(true), vec![]),
        Some(recorder),
    )
    .await;
    let find = &CONTRACT["methods"]["find"];
    let reply = kernel_request(
        &mut socket,
        "private-find",
        PROJECT_FIND_METHOD,
        find["params"].clone(),
    )
    .await;
    assert_eq!(reply["result"], find["result"]);
    let invalid = kernel_request(
        &mut socket,
        "private-error",
        PROJECT_FIND_METHOD,
        json!({"query":"private-input"}),
    )
    .await;
    assert_eq!(invalid["error"]["code"], -32602);
    for frame in [
        r#"{"id":1,"method":"akra/project/find","method":"thread/list","params":{"query":"private-input"}}"#,
        r#"{"id":1,"id":2,"method":"akra/project/find","params":{"query":"private-input"}}"#,
        r#"[{"id":1,"method":"akra\/project\/find","params":{"query":"private-input"}}]"#,
        r#"[{"method":"akra/project/find","params":{"query":"private-input"}},"akra/gateway/info"]"#,
        r#"[{"method":"akra\u002fproject\u002ffind","params":{"query":"private-input"}},"akra/gateway/info"]"#,
    ] {
        socket.send(Message::text(frame)).await.unwrap();
        let reply: Value = serde_json::from_str(&next_text(&mut socket).await).unwrap();
        assert_eq!(reply["error"]["code"], -32600);
        assert_eq!(reply["id"], Value::Null);
        assert!(!reply.to_string().contains("private-input"));
    }
    kernel_request(&mut socket, "recorded", "akra/gateway/info", json!({})).await;
    let recording: String = std::fs::read_dir(&folder.path)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(recording.lines().count(), 2, "{recording}");
    for line in recording.lines() {
        assert!(line.contains("recorded"));
    }
    assert!(!recording.contains(find["params"]["query"].as_str().unwrap()));
    assert!(!recording.contains(find["result"]["excerpts"][0]["text"].as_str().unwrap()));
}

#[tokio::test]
async fn a_blocked_find_or_list_does_not_block_the_same_connection() {
    for path in LOCAL {
        for key in ["find", "list"] {
            let probe = Arc::new(Probe::default());
            let (started, running) = oneshot::channel();
            let (release, wait) = mpsc::channel();
            *probe.pause.lock().unwrap() = Some((started, wait));
            let mut socket = connect_with_services(path, probe.services()).await;
            let example = &CONTRACT["methods"][key];
            let slow = json!({"id":"slow","method":example["method"],"params":example["params"]});
            socket.send(Message::text(slow.to_string())).await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), running)
                .await
                .unwrap()
                .unwrap();
            // 실제 서비스가 내부 상태를 잠가도 Gateway 자체의 응답은 독립적이어야 한다.
            if path == "/" {
                let info = tokio::time::timeout(
                    Duration::from_secs(5),
                    kernel_request(&mut socket, "info", "akra/gateway/info", json!({})),
                )
                .await
                .unwrap();
                assert_eq!(info["result"]["host"], "local");
            }
            let fast = tokio::time::timeout(
                Duration::from_secs(5),
                kernel_request(&mut socket, "fast", PROJECT_STATUS_METHOD, json!({})),
            )
            .await
            .unwrap();
            assert_eq!(fast["result"]["enabled"], true);
            release.send(()).unwrap();
            let done = next_json_matching(&mut socket, |value| value["id"] == "slow").await;
            assert_eq!(done["result"], example["result"]);
        }
    }
}

/// 앱은 접속을 닫고 곧바로 Gateway 를 끈다. 답을 받을 쪽이 없는 읽기는 기다리지 않고, 쓰기는 끝나야 끈다. 프로세스의
/// 끝도 읽기를 기다리지 않는다: `main` 은 Tokio 를 버리면서 블로킹 작업이 끝나기를 기다린다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_waits_for_a_write_but_not_for_a_read_of_a_client_that_left() {
    for (key, reads) in [("list", true), ("find", true), ("configure", false)] {
        let folder = KernelTestFolder::new("stop-read");
        let profile = format!("{:064x}", rand::random::<u128>());
        let gateway = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let entered = gateway.enter();
        let listener = GatewayListener::bind(&folder.path, &profile).unwrap();
        drop(entered);
        let endpoint = listener.endpoint();
        let process = local_process();
        *process.status.lock().unwrap() = json!({"type":"idle"});
        let hosts = GatewayHosts::new(process, vec![]);
        let probe = Arc::new(Probe::default());
        let (started, running) = oneshot::channel();
        let (release, wait) = mpsc::channel();
        *probe.pause.lock().unwrap() = Some((started, wait));
        let services = probe.services();
        let server = gateway.spawn(async move {
            let clock = idle_interval();
            let stop = serve(listener, true, hosts, Arc::default(), services, None, clock);
            stop.await.unwrap().confirm().await;
        });
        let mut client = connect(&endpoint, "/host/akra-control").await;
        let example = &CONTRACT["methods"][key];
        let slow = json!({"id":"slow","method":example["method"],"params":example["params"]});
        client.send(Message::text(slow.to_string())).await.unwrap();
        running.await.unwrap();
        client.close(None).await.unwrap();
        drop(client);

        let left = Instant::now();
        if !reads {
            // 접속은 이미 끝났다. 남은 쓰기만 막는다.
            tokio::time::sleep(CLIENT_CLOSE_FLUSH_TIMEOUT + Duration::from_millis(200)).await;
            assert!(!stop(&endpoint).await, "{key}");
            release.send(()).unwrap();
        }
        while !stop(&endpoint).await {
            assert!(left.elapsed() < Duration::from_secs(10), "{key}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if reads {
            assert!(left.elapsed() < CLIENT_CLOSE_FLUSH_TIMEOUT, "{key}");
        }
        server.await.unwrap();
        let ended = tokio::task::spawn_blocking(move || drop(gateway));
        let ended = tokio::time::timeout(Duration::from_secs(5), ended).await;
        ended.expect(key).unwrap();
        if reads {
            release.send(()).unwrap();
        }
    }
}

/// 멈춘 읽기가 상한만큼 있으면 더 시작하지 않고 곧바로 거절한다. 하나가 끝나면 다시 읽는다.
#[tokio::test]
async fn reads_that_hang_do_not_add_threads_without_end() {
    static PLACES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let hang = || {
        let (release, wait) = mpsc::channel::<()>();
        let read = move || {
            let _ = wait.recv();
            "read".to_owned()
        };
        (release, tokio::spawn(read_apart(&PLACES, read)))
    };
    let (first, second) = (hang(), hang());
    while PLACES.available_permits() > 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(read_apart(&PLACES, || unreachable!()).await, None);
    for (release, answer) in [first, second] {
        release.send(()).unwrap();
        assert_eq!(answer.await.unwrap().as_deref(), Some("read"));
        while PLACES.available_permits() == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let again = read_apart(&PLACES, || "again".to_owned()).await;
        assert_eq!(again.as_deref(), Some("again"));
    }
}

/// 조립한 맥락이다. 원본의 읽기가 멈춰 있어도 Gateway 는 새 요청에 답한다.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_source_does_not_block_the_gateway_while_collecting_or_listing() {
    let world = World::new();
    let services = GatewayServices {
        project_context: Some(world.context()),
        ..Default::default()
    };
    let mut socket = connect_with_services("/", services).await;
    let (held, release) = hold(&world.codex.reading);
    let on = json!({"enabled":true,"lockedProjects":[]});
    let on = prompt(&mut socket, PROJECT_CONFIGURE_METHOD, on).await;
    assert_eq!(on["result"]["enabled"], true, "{on}");
    held.recv_timeout(Duration::from_secs(10)).unwrap();
    let query = json!({"query":"환불","terms":[],"currentProject":null,"grantedProjects":[]});
    for (method, params) in [
        ("akra/gateway/info", json!({})),
        (PROJECT_STATUS_METHOD, json!({})),
        (PROJECT_LIST_METHOD, json!({})),
        (PROJECT_FIND_METHOD, query),
    ] {
        let reply = prompt(&mut socket, method, params).await;
        assert!(reply["result"].is_object(), "{method}: {reply}");
    }
    drop(release);
    world.collected(3);

    // 목록이 원본에서 멈춰 있어도 상태와 나머지는 답한다. 답의 순서는 정해져 있지 않다.
    let (held, release) = hold(&world.codex.listing);
    for (id, method) in [
        ("list", PROJECT_LIST_METHOD),
        ("status", PROJECT_STATUS_METHOD),
        ("info", "akra/gateway/info"),
    ] {
        let request = json!({"id":id,"method":method,"params":{}});
        socket
            .send(Message::text(request.to_string()))
            .await
            .unwrap();
        if id == "list" {
            held.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    }
    let mut waiting = vec!["status", "info"];
    let answers = async {
        while !waiting.is_empty() {
            let reply = next_json_matching(&mut socket, |value| !value["id"].is_null()).await;
            assert!(reply["result"].is_object(), "{reply}");
            assert!(waiting.iter().any(|id| reply["id"] == *id), "{reply}");
            waiting.retain(|id| reply["id"] != *id);
            if reply["id"] == "info" {
                assert_eq!(reply["result"]["host"], "local");
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), answers)
        .await
        .unwrap();
    drop(release);
    let list = next_json_matching(&mut socket, |value| value["id"] == "list").await;
    assert!(list["result"].is_object(), "{list}");
}

/// 조립한 맥락이다. 바꾼 접속과 다른 로컬 접속이 모두 듣고, 원격 접속과 녹화에는 가지 않는다.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_announced_to_local_connections_only() {
    let world = World::new();
    let services = || GatewayServices {
        project_context: Some(world.context()),
        ..Default::default()
    };
    let folder = KernelTestFolder::new("project-changed");
    let recorder = Arc::new(GatewayRecorder::create(&folder.path).unwrap());
    let hosts = GatewayHosts::new(EchoUpstream::new(true), vec![]);
    let mut remote = connect_with_services("/host/cloud", services()).await;
    let mut control = connect_with_services("/host/akra-control", services()).await;
    let mut local = connect_with_recorder("/", services(), hosts, Some(recorder)).await;
    // 답을 받았으면 접속이 듣고 있다.
    for socket in [&mut remote, &mut control, &mut local] {
        kernel_request(socket, "ready", PROJECT_STATUS_METHOD, json!({})).await;
    }
    let recorded = json!({"id":"recorded","method":"thread/list","params":{}});
    local
        .send(Message::text(recorded.to_string()))
        .await
        .unwrap();
    assert!(next_text(&mut local).await.contains("recorded"));
    world.turn_on();
    for socket in [&mut control, &mut local] {
        let changed = |value: &Value| value["method"] == CONTRACT["changed"]["method"];
        let mut notice = next_json_matching(socket, changed).await;
        notice.as_object_mut().unwrap().remove("jsonrpc");
        assert_eq!(notice, CONTRACT["changed"]);
    }
    world.collected(3);
    let request = json!({"jsonrpc":"2.0","id":"last","method":PROJECT_STATUS_METHOD,"params":{}});
    remote
        .send(Message::text(request.to_string()))
        .await
        .unwrap();
    let next: Value = serde_json::from_str(&next_text(&mut remote).await).unwrap();
    assert_eq!(next["id"], "last", "{next}");
    drop(local);
    let recording: String = std::fs::read_dir(&folder.path)
        .unwrap()
        .map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap())
        .collect();
    assert!(recording.contains("recorded"), "{recording}");
    assert!(
        !recording.contains(PROJECT_CHANGED_NOTIFICATION),
        "{recording}"
    );
}

async fn prompt(socket: &mut WebSocketStream<DuplexStream>, method: &str, params: Value) -> Value {
    let request = kernel_request(socket, "prompt", method, params);
    tokio::time::timeout(Duration::from_secs(5), request)
        .await
        .unwrap()
}
