//! 실제 `claude` 를 부르지 않는다. Gateway 와 같은 방법(`open_session` 위의 WebSocket)으로 붙고, 응답과 알림은
//! Codex v2 스키마로 검사한다.
use crate::domain::host_text::HostText;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;

use super::super::tests::{Fixture, INIT, SUCCESS};
use super::*;

type Client = WebSocketStream<Box<dyn GatewayUpstreamStream>>;

struct Host {
    fixture: Fixture,
    upstream: ClaudeGatewayUpstream,
}

impl Host {
    fn new(body: &str) -> Self {
        let fixture = Fixture::new(body);
        let upstream = open(&fixture, false);
        Self { fixture, upstream }
    }

    fn with_suggestions(body: &str) -> Self {
        let fixture = Fixture::new(body);
        let upstream = open(&fixture, true);
        Self { fixture, upstream }
    }

    /// Gateway 를 다시 시작한 것과 같다.
    fn reopen(&mut self) {
        self.upstream = open(&self.fixture, false);
    }

    /// Gateway 가 턴을 끝내지 못하고 죽은 것과 같다: 저장소를 지금 그대로 남기고 닫는다.
    fn crash(&self) {
        let store = self.fixture.root.0.join("host/store.jsonl");
        let bytes = std::fs::read(&store).unwrap();
        self.upstream.shutdown();
        std::fs::write(store, bytes).unwrap();
    }

    async fn connect(&self) -> Client {
        let stream = self.upstream.open_session().unwrap();
        tokio_tungstenite::client_async("ws://localhost/rpc", stream)
            .await
            .unwrap()
            .0
    }

    /// 가짜 `claude` 는 인자를 먼저 남기고 stdin 을 남긴다. 그래서 이 뒤에는 인자도 읽을 수 있다.
    async fn claude_received(&self, prompt: &str) {
        let path = self.fixture.root.0.join("stdin");
        let deadline = Instant::now() + Duration::from_secs(20);
        while std::fs::read_to_string(&path).ok().as_deref() != Some(prompt) {
            assert!(Instant::now() < deadline, "claude did not get `{prompt}`");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn start_thread(&self, client: &mut Client) -> String {
        let params = json!({ "cwd": self.fixture.cwd() });
        assert_schema("ThreadStartParams", &params);
        let started = request(client, "thread/start", params).await;
        assert_schema("ThreadStartResponse", &started["result"]);
        assert_eq!(notification(client).await["method"], "thread/started");
        started["result"]["thread"]["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

fn open(fixture: &Fixture, prompt_suggestions: bool) -> ClaudeGatewayUpstream {
    let mut worker =
        ClaudeCliWorkerAdapter::new(conversation_policy(), WorkerStopSignal::default());
    worker.executable = fixture.adapter.executable.clone();
    let root = &fixture.root.0;
    let config = root.join("claude-config");
    ClaudeGatewayUpstream::with_worker(&root.join("host"), config, worker, prompt_suggestions)
        .unwrap()
}

async fn next_message(client: &mut Client) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(20), client.next())
        .await
        .expect("the host must answer in time")
        .unwrap()
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

async fn notification(client: &mut Client) -> Value {
    let mut message = next_message(client).await;
    message.as_object_mut().unwrap().remove("jsonrpc");
    assert_schema("ServerNotification", &message);
    message
}

async fn request(client: &mut Client, method: &str, params: Value) -> Value {
    let request = json!({ "id": 1, "method": method, "params": params });
    client
        .send(Message::text(request.to_string()))
        .await
        .unwrap();
    let response = next_message(client).await;
    assert_eq!(
        response["id"], 1,
        "the response must come first: {response}"
    );
    response
}

fn text_turn(thread_id: &str, text: &str) -> Value {
    json!({ "threadId": thread_id, "input": [{ "type": "text", "text": text, "text_elements": [] }] })
}

async fn start_turn(client: &mut Client, thread_id: &str, text: &str) -> String {
    let started = request(client, "turn/start", text_turn(thread_id, text)).await;
    assert_schema("TurnStartResponse", &started["result"]);
    started["result"]["turn"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// 턴이 끝나고 스레드 상태가 바뀔 때까지의 알림이다.
async fn until_turn_ends(client: &mut Client) -> Vec<Value> {
    let mut notifications = Vec::new();
    loop {
        notifications.push(notification(client).await);
        if notifications.last().unwrap()["method"] == "turn/completed" {
            notifications.push(notification(client).await);
            return notifications;
        }
    }
}

fn ended_turn(notifications: &[Value]) -> &Value {
    &notifications[notifications.len() - 2]["params"]["turn"]
}

fn assert_schema(definition: &str, value: &Value) {
    let root: Value = serde_json::from_str(include_str!(
        "../../../../../../../schema/codex_app_server_protocol.v2.schemas.json"
    ))
    .unwrap();
    let schema = json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "$ref": format!("#/definitions/{definition}"),
        "definitions": root["definitions"],
    });
    let validator = jsonschema::draft7::new(&schema).unwrap();
    let errors: Vec<String> = validator
        .iter_errors(value)
        .map(|error| format!("{error} at {}", error.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{definition}: {errors:?}\n{value}");
}

/// 로그의 인자는 한 줄에 하나이다.
fn argument(args: &str, name: &str) -> String {
    let mut lines = args.lines();
    lines.find(|line| *line == name).expect(name);
    lines.next().unwrap().to_string()
}

/// JSON 한 줄을 내보내는 셸 명령이다.
fn emit(value: Value) -> String {
    format!("cat <<'LINE'\n{value}\nLINE")
}

fn assistant(block: Value) -> String {
    emit(json!({
        "type": "assistant", "parent_tool_use_id": null, "uuid": "u",
        "message": { "id": "m", "content": [block] },
    }))
}

fn tool_result(id: &str, content: Value, is_error: bool) -> Value {
    json!({
        "type": "user", "parent_tool_use_id": null,
        "message": { "content": [{
            "type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error,
        }]},
    })
}

fn text_delta(text: &str) -> Value {
    json!({
        "type": "stream_event", "parent_tool_use_id": null,
        "event": { "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } },
    })
}

#[tokio::test]
async fn a_conversation_streams_items_resumes_its_session_and_survives_a_restart() {
    let body = [
        INIT.to_string(),
        emit(text_delta("Hel")),
        emit(text_delta("lo")),
        assistant(json!({ "type": "text", "text": "Hello" })),
        assistant(
            json!({ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }),
        ),
        emit(json!({
            "type": "stream_event", "parent_tool_use_id": null,
            "event": { "type": "message_delta", "delta": { "stop_reason": "tool_use" } },
        })),
        emit(tool_result("t1", json!("a.txt"), false)),
        assistant(json!({ "type": "tool_use", "id": "t2", "name": "Edit",
            "input": { "file_path": "/w/a.txt", "old_string": "one", "new_string": "two" } })),
        emit(tool_result("t2", json!("ok"), false)),
        SUCCESS.to_string(),
    ]
    .join("\n");
    let mut host = Host::new(&body);
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    start_turn(&mut client, &thread_id, "say hello").await;
    let notifications = until_turn_ends(&mut client).await;

    let methods: Vec<&str> = notifications
        .iter()
        .map(|notification| notification["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "thread/settings/updated",
            "thread/status/changed",
            "turn/started",
            "item/started",
            "item/completed",
            "item/started",
            "item/agentMessage/delta",
            "item/agentMessage/delta",
            "item/completed",
            "item/started",
            // 메시지가 끝나면 그 글이 답인지 과정인지 안다.
            "item/completed",
            "item/completed",
            "item/started",
            "item/completed",
            "turn/completed",
            "thread/status/changed",
        ]
    );
    let turn = ended_turn(&notifications);
    assert_eq!(turn["status"], "completed");
    let items = turn["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["content"][0]["text"], "say hello");
    assert_eq!(items[1]["text"], "Hello");
    assert_eq!(items[1]["phase"], "commentary");
    assert_eq!(items[2]["aggregatedOutput"], "a.txt");
    assert_eq!(items[3]["changes"][0]["diff"], "-one\n+two\n");
    assert_eq!(
        notifications.last().unwrap()["params"]["status"]["type"],
        "idle"
    );

    let args = host.fixture.logged("args");
    let session_id = argument(&args, "--session-id");
    assert_eq!(host.fixture.logged("stdin"), "say hello");
    assert!(args.contains("--include-partial-messages"));
    assert!(args.contains("--restricted"));
    assert!(!args.contains("--model") && !args.contains("--effort"));

    host.reopen();
    let mut client = host.connect().await;
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_schema("ThreadListResponse", &list["result"]);
    assert_eq!(list["result"]["data"][0]["preview"], "say hello");
    let resumed = request(
        &mut client,
        "thread/resume",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_schema("ThreadResumeResponse", &resumed["result"]);
    assert_eq!(resumed["result"]["model"], "terminal");
    assert_eq!(&resumed["result"]["thread"]["turns"][0], turn);

    start_turn(&mut client, &thread_id, "again").await;
    assert_eq!(
        ended_turn(&until_turn_ends(&mut client).await)["status"],
        "completed"
    );
    let args = host.fixture.logged("args");
    assert_eq!(argument(&args, "--resume"), session_id);
    assert!(
        args.contains("Akra Desktop"),
        "the instruction must return on every turn"
    );

    let page = json!({ "threadId": thread_id, "limit": 1 });
    let first = request(&mut client, "thread/turns/list", page).await;
    assert_schema("ThreadTurnsListResponse", &first["result"]);
    let page =
        json!({ "threadId": thread_id, "limit": 1, "cursor": first["result"]["nextCursor"] });
    let last = request(&mut client, "thread/turns/list", page).await;
    assert_eq!(&last["result"]["data"][0], turn);
    assert_eq!(last["result"]["nextCursor"], Value::Null);
}

/// 이 host 의 턴은 사용자의 설정 파일을 읽지 않는다. 그래도 터미널에서 저장한 모델과 수준으로 실행한다.
#[tokio::test]
async fn a_turn_uses_the_model_of_the_terminal_or_the_one_chosen_in_the_conversation() {
    let mut host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    let config = host.fixture.root.0.join("claude-config");
    std::fs::create_dir_all(&config).unwrap();
    let save = |settings: Value| {
        std::fs::write(config.join("settings.json"), settings.to_string()).unwrap()
    };
    save(json!({ "model": "claude-opus-5-6", "modelSettings": {
        "claude-opus-5-6": { "effortLevel": "xhigh" }, "claude-opus-5-5": { "effortLevel": "high" },
        "claude-fable-5-2": { "effortLevel": "a value of a later version" },
    }, "permissions": { "allow": ["Bash"] } }));

    let mut client = host.connect().await;
    let list = request(&mut client, "model/list", json!({})).await;
    assert_schema("ModelListResponse", &list["result"]);
    let models: Vec<_> = list["result"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| {
            (
                model["model"].as_str().unwrap(),
                model["defaultReasoningEffort"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        models,
        [
            ("terminal", "xhigh"),
            ("opus", "xhigh"),
            ("sonnet", "medium"),
            ("haiku", "medium"),
            ("fable", "medium")
        ]
    );

    let thread_id = host.start_thread(&mut client).await;
    let resume = json!({ "threadId": thread_id });
    let turn = |model: Option<&str>, effort: Option<&str>| {
        let mut params = text_turn(&thread_id, "hello");
        params["model"] = json!(model);
        params["effort"] = json!(effort);
        params
    };
    // 고른 것, 화면에 보일 것, 그 턴의 인자이다. 고른 것은 다음 턴에도 이어진다. 터미널 줄을 고르면 고정한 것이 없다.
    for (chosen, shown, fixed) in [
        (turn(None, None), ("terminal", "xhigh"), ["", ""]),
        (
            turn(Some("sonnet"), Some("low")),
            ("sonnet", "low"),
            ["sonnet", "low"],
        ),
        (turn(None, None), ("sonnet", "low"), ["sonnet", "low"]),
        (
            turn(Some("terminal"), Some("low")),
            ("terminal", "low"),
            ["", "low"],
        ),
        (
            turn(None, Some("xhigh")),
            ("terminal", "xhigh"),
            ["", "xhigh"],
        ),
        (
            turn(Some("terminal"), None),
            ("terminal", "xhigh"),
            ["", ""],
        ),
    ] {
        host.reopen();
        let mut client = host.connect().await;
        request(&mut client, "turn/start", chosen).await;
        let notifications = until_turn_ends(&mut client).await;
        let settings = &notifications[0]["params"]["threadSettings"];
        assert_eq!(
            (settings["model"].as_str(), settings["effort"].as_str()),
            (Some(shown.0), Some(shown.1))
        );
        let args = host.fixture.logged("args");
        let flag = |name: &str| match args.lines().any(|line| line == name) {
            true => argument(&args, name),
            false => String::new(),
        };
        assert_eq!([flag("--model"), flag("--effort")], fixed);
        // Claude 는 저장한 값에서 모델마다 수준을 고른다. 그 밖의 사용자 설정은 넘기지 않는다.
        let given: Value = serde_json::from_str(&argument(&args, "--settings")).unwrap();
        assert_eq!(given["model"], "claude-opus-5-6");
        assert_eq!(
            given["modelSettings"],
            json!({ "claude-opus-5-6": { "effortLevel": "xhigh" }, "claude-opus-5-5": { "effortLevel": "high" } })
        );
        assert_eq!(given["sandbox"]["failIfUnavailable"], true);
        assert_eq!(given["permissions"]["allow"], Value::Null);
        let resumed = request(&mut client, "thread/resume", resume.clone()).await;
        assert_eq!(
            (
                resumed["result"]["model"].as_str(),
                resumed["result"]["reasoningEffort"].as_str()
            ),
            (Some(shown.0), Some(shown.1))
        );
    }

    // 고정한 것이 없으면 터미널에서 바꾼 값을 바로 따른다. 모델을 저장하지 않았으면 수준을 안다고 하지 않는다.
    let efforts = json!({ "claude-opus-5-6": { "effortLevel": "low" } });
    for (saved, effort) in [
        (
            json!({ "model": "opus", "modelSettings": efforts }),
            json!("low"),
        ),
        (json!({ "modelSettings": efforts }), Value::Null),
    ] {
        save(saved);
        let mut client = host.connect().await;
        let resumed = request(&mut client, "thread/resume", resume.clone()).await;
        assert_schema("ThreadResumeResponse", &resumed["result"]);
        assert_eq!(resumed["result"]["model"], "terminal");
        assert_eq!(resumed["result"]["reasoningEffort"], effort);
        let list = request(&mut client, "model/list", json!({})).await;
        assert_eq!(list["result"]["data"][0]["defaultReasoningEffort"], "low");
    }
}

#[tokio::test]
async fn a_picture_goes_to_claude_and_stays_in_the_conversation() {
    let mut host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let picture = json!({ "type": "image", "url": "data:image/png;base64,aGk=" });
    let mut params = text_turn(&thread_id, "look");
    params["input"]
        .as_array_mut()
        .unwrap()
        .push(picture.clone());
    assert_schema("TurnStartParams", &params);
    request(&mut client, "turn/start", params).await;
    let notifications = until_turn_ends(&mut client).await;
    let shown = ended_turn(&notifications)["items"][0]["content"].clone();
    assert_eq!((&shown[0]["text"], &shown[1]), (&json!("look"), &picture));

    let args = host.fixture.logged("args");
    assert_eq!(argument(&args, "--input-format"), "stream-json");
    let sent: Value = serde_json::from_str(&host.fixture.logged("stdin")).unwrap();
    let block = json!({ "type": "image", "source": {
        "type": "base64", "media_type": "image/png", "data": "aGk=",
    }});
    let content = json!([{ "type": "text", "text": "look" }, block]);
    assert_eq!(sent["message"]["content"], content);

    host.reopen();
    let mut client = host.connect().await;
    let resume = json!({ "threadId": thread_id });
    let resumed = request(&mut client, "thread/resume", resume).await;
    assert_schema("ThreadResumeResponse", &resumed["result"]);
    let turn = &resumed["result"]["thread"]["turns"][0];
    assert_eq!(turn["items"][0]["content"], shown);

    let only = json!({ "threadId": thread_id, "input": [picture] });
    request(&mut client, "turn/start", only).await;
    until_turn_ends(&mut client).await;
    let sent: Value = serde_json::from_str(&host.fixture.logged("stdin")).unwrap();
    assert_eq!(sent["message"]["content"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_screen_that_opens_during_the_answer_reads_the_text_so_far() {
    let body = [
        INIT.to_string(),
        emit(text_delta("Hel")),
        emit(text_delta("lo")),
        "exec sleep 30".to_string(),
    ]
    .join("\n");
    let host = Host::new(&body);
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    start_turn(&mut client, &thread_id, "say hello").await;
    while notification(&mut client).await["params"]["delta"] != "lo" {}

    let mut late = host.connect().await;
    let turns = request(
        &mut late,
        "thread/turns/list",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_schema("ThreadTurnsListResponse", &turns["result"]);
    let turn = &turns["result"]["data"][0];
    assert_eq!(turn["status"], "inProgress");
    assert_eq!(turn["items"][1]["text"], "Hello");
    host.upstream.shutdown();
}

#[tokio::test]
async fn a_reconnected_screen_learns_that_a_turn_it_does_not_show_has_ended() {
    let host = Host::new(&format!("{INIT}\n{WAITING_TURN}\n{SUCCESS}"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    start_turn(&mut client, &thread_id, "work").await;
    host.claude_received("work").await;
    drop(client);

    // 다시 붙은 화면은 다른 대화를 보고 있어서 이 대화를 다시 구독하지 않는다.
    let mut reconnected = host.connect().await;
    let listed = request(&mut reconnected, "thread/list", json!({})).await;
    assert_eq!(listed["result"]["data"][0]["status"]["type"], "active");
    std::fs::write(Path::new(&host.fixture.cwd()).join("finish"), "").unwrap();
    let ended = notification(&mut reconnected).await;
    assert_eq!(ended["method"], "thread/status/changed");
    assert_eq!(ended["params"]["threadId"], thread_id.as_str());
    assert_eq!(ended["params"]["status"]["type"], "idle");
}

const SUGGESTION: &str = r#"printf '{"type":"prompt_suggestion","suggestion":"run the tests","uuid":"u","session_id":"%s"}\n' "$session""#;

fn answer() -> String {
    assistant(json!({ "type": "text", "text": "Hello" }))
}

#[tokio::test]
async fn a_suggestion_follows_the_end_of_its_completed_turn() {
    // 문서는 `result` 와의 순서를 정하지 않는다.
    for tail in [
        [SUCCESS, SUGGESTION].join("\n"),
        [SUGGESTION, SUCCESS].join("\n"),
    ] {
        let host = Host::with_suggestions(&[INIT, &answer(), &tail].join("\n"));
        let mut client = host.connect().await;
        let thread_id = host.start_thread(&mut client).await;
        let turn_id = start_turn(&mut client, &thread_id, "hello").await;
        let notifications = until_turn_ends(&mut client).await;
        assert_eq!(ended_turn(&notifications)["status"], "completed");
        assert_eq!(
            next_message(&mut client).await,
            json!({
                "jsonrpc": "2.0", "method": "akra/claude/promptSuggestion",
                "params": { "threadId": thread_id, "turnId": turn_id, "suggestion": "run the tests" },
            })
        );
        let args = host.fixture.logged("args");
        assert!(args.lines().any(|line| line == "--prompt-suggestions"));
    }
}

#[tokio::test]
async fn no_suggestion_is_asked_for_or_shown_without_an_opt_in_or_a_completed_turn() {
    let off = Host::new(&[INIT, &answer(), SUGGESTION, SUCCESS].join("\n"));
    let failed = Host::with_suggestions(&[INIT, &answer(), SUGGESTION, "exit 1"].join("\n"));
    let foreign = SUGGESTION.replace("$session", "another-session");
    let foreign = Host::with_suggestions(&[INIT, &answer(), &foreign, SUCCESS].join("\n"));
    // 제안 뒤에 답이 이어지면 그 제안은 낡았다.
    let resumed = [INIT, &answer(), SUCCESS, SUGGESTION, &answer(), SUCCESS].join("\n");
    let resumed = Host::with_suggestions(&resumed);
    for (host, asked, status) in [
        (off, false, "completed"),
        (failed, true, "failed"),
        (foreign, true, "completed"),
        (resumed, true, "completed"),
    ] {
        let mut client = host.connect().await;
        let thread_id = host.start_thread(&mut client).await;
        start_turn(&mut client, &thread_id, "hello").await;
        let notifications = until_turn_ends(&mut client).await;
        assert_eq!(ended_turn(&notifications)["status"], status);
        let args = host.fixture.logged("args");
        assert_eq!(
            args.lines().any(|line| line == "--prompt-suggestions"),
            asked
        );
        // 응답이 바로 다음에 오므로 그 앞에 제안이 없다.
        request(&mut client, "thread/list", json!({})).await;
    }
}

#[tokio::test]
async fn a_suggestion_that_never_comes_does_not_hold_or_fail_the_finished_answer() {
    let host = Host::with_suggestions(&[INIT, &answer(), SUCCESS, "exec sleep 30"].join("\n"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let started = Instant::now();
    start_turn(&mut client, &thread_id, "hello").await;
    let notifications = until_turn_ends(&mut client).await;
    assert_eq!(ended_turn(&notifications)["status"], "completed");
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(!host.upstream.has_pending_work());
}

#[tokio::test]
async fn an_interrupt_while_only_the_suggestion_is_missing_keeps_the_finished_answer() {
    let host = Host::with_suggestions(&[INIT, &answer(), SUCCESS, "exec sleep 30"].join("\n"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let turn_id = start_turn(&mut client, &thread_id, "hello").await;
    // 사용자 메시지와 답이다.
    for _ in 0..2 {
        while notification(&mut client).await["method"] != "item/completed" {}
    }
    // `result` 는 답 바로 뒤에 온다. 그것을 읽을 시간을 준다.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let started = Instant::now();
    let interrupt = json!({ "threadId": thread_id, "turnId": turn_id });
    request(&mut client, "turn/interrupt", interrupt).await;
    let notifications = until_turn_ends(&mut client).await;
    assert_eq!(ended_turn(&notifications)["status"], "completed");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn an_interrupt_stops_claude_and_the_next_turn_can_run() {
    let host = Host::new(&format!("{INIT}\nexec sleep 30"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let turn_id = start_turn(&mut client, &thread_id, "wait").await;
    for _ in 0..5 {
        notification(&mut client).await;
    }
    let second = request(&mut client, "turn/start", text_turn(&thread_id, "more")).await;
    assert!(
        second["error"]["message"]
            .as_str()
            .unwrap()
            .contains("already running")
    );
    assert!(host.upstream.has_pending_work());
    host.claude_received("wait").await;

    let interrupt = json!({ "threadId": thread_id, "turnId": turn_id });
    let interrupted = request(&mut client, "turn/interrupt", interrupt).await;
    assert_schema("TurnInterruptResponse", &interrupted["result"]);
    let notifications = until_turn_ends(&mut client).await;
    assert_eq!(ended_turn(&notifications)["status"], "interrupted");
    assert!(!host.upstream.has_pending_work());
    let cut_session = argument(&host.fixture.logged("args"), "--session-id");

    // 답을 시작하지 못한 실행은 이을 기록이 없을 수 있다. 다음 턴은 다른 id 의 새 세션이다.
    host.write_record(&cut_session, &[user_line("u1", None, "sdk-cli", "wait")]);
    start_turn(&mut client, &thread_id, "once more").await;
    host.claude_received("once more").await;
    assert_ne!(
        argument(&host.fixture.logged("args"), "--session-id"),
        cut_session
    );
    host.upstream.shutdown();
    assert!(
        !host.upstream.has_pending_work(),
        "shutdown must end the running turn"
    );
}

#[tokio::test]
async fn a_new_conversation_that_starts_in_a_terminal_goes_on_in_desktop() {
    let host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let read = json!({ "threadId": thread_id, "includeTurns": true });
    let before = request(&mut client, "thread/read", read.clone()).await;
    let thread = &before["result"]["thread"];
    assert_eq!(thread["akraRecorded"], false);
    let session_id = thread["sessionId"].as_str().unwrap();

    // Desktop 이 연 터미널의 `claude --session-id <sessionId>` 가 쓴 기록이다.
    let said = [
        user_line("u1", None, "cli", "from the terminal"),
        answer_line("a1", "u1", "cli", "terminal answer"),
    ];
    host.write_record(session_id, &said);
    let after = request(&mut client, "thread/read", read).await;
    let thread = &after["result"]["thread"];
    assert_eq!(thread["akraRecorded"], true);
    assert_eq!(thread["turns"][0]["items"][1]["text"], "terminal answer");
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_eq!(list["result"]["data"].as_array().unwrap().len(), 1);

    start_turn(&mut client, &thread_id, "from Desktop").await;
    host.claude_received("from Desktop").await;
    assert_eq!(
        argument(&host.fixture.logged("args"), "--resume"),
        session_id
    );
}

#[tokio::test]
async fn a_failed_start_is_a_failed_turn_with_the_reason() {
    let host = Host::new("echo 'No conversation found' >&2\nexit 1");
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    start_turn(&mut client, &thread_id, "hello").await;
    let notifications = until_turn_ends(&mut client).await;
    let turn = ended_turn(&notifications);
    assert_eq!(turn["status"], "failed");
    let message = turn["error"]["message"].as_str().unwrap();
    assert!(message.contains("No conversation found"), "{message}");
    assert_eq!(
        notifications.last().unwrap()["params"]["status"]["type"],
        "systemError"
    );
}

#[tokio::test]
async fn a_missing_sandbox_is_said_in_the_words_of_akra() {
    // Claude 2.1.358 이 native Windows 에서 준 결과이다. 그 글은 Akra 에 없는 설정을 바꾸라고 한다.
    let host = Host::new(
        r#"printf '{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"%s","errors":["Set sandbox.failIfUnavailable=false"],"startup_failure_reason":"sandbox_required_unavailable"}\n' "$session"; exit 1"#,
    );
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    start_turn(&mut client, &thread_id, "hello").await;
    let notifications = until_turn_ends(&mut client).await;
    let turn = ended_turn(&notifications);
    assert_eq!(turn["status"], "failed");
    assert_eq!(turn["error"]["message"], HostText::NoSandbox.english());
    assert_eq!(turn["error"]["hostText"], json!({"code": "no_sandbox"}));
    assert_eq!(turn["error"]["codexErrorInfo"], "sandboxError");
}

#[tokio::test]
async fn requests_that_the_host_cannot_honor_are_refused() {
    let host = Host::new("exit 1");
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let image =
        |url: &str| json!({ "threadId": thread_id, "input": [{ "type": "image", "url": url }] });
    let mut model = text_turn(&thread_id, "hello");
    model["model"] = json!("--resume");
    let mut effort = text_turn(&thread_id, "hello");
    effort["effort"] = json!("extreme");
    for (method, params, code) in [
        ("thread/start", json!({}), -32602),
        ("thread/start", json!({ "cwd": "relative" }), -32602),
        ("turn/start", image("data:,"), -32602),
        ("turn/start", image("https://example.com/a.png"), -32602),
        (
            "turn/start",
            image("data:image/svg+xml;base64,aGk="),
            -32602,
        ),
        ("turn/start", text_turn(&thread_id, " "), -32602),
        ("turn/start", model, -32602),
        ("turn/start", effort, -32602),
        ("turn/start", text_turn("unknown", "hello"), -32602),
        ("turn/steer", text_turn(&thread_id, "hello"), -32601),
    ] {
        let response = request(&mut client, method, params).await;
        assert_eq!(response["error"]["code"], code, "{response}");
    }
    assert_eq!(host.fixture.logged("args"), "", "claude must not run");
}

#[tokio::test]
async fn a_turn_that_a_dead_gateway_left_open_is_failed_after_the_restart() {
    let mut host = Host::new(&format!("{INIT}\nexec sleep 30"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    start_turn(&mut client, &thread_id, "wait").await;
    host.crash();
    // 끊긴 마지막 줄은 버리고 다음 기록은 살린다.
    let store = host.fixture.root.0.join("host/store.jsonl");
    let mut bytes = std::fs::read(&store).unwrap();
    bytes.extend(b"{\"record\":\"tu");
    std::fs::write(store, bytes).unwrap();

    for _ in 0..2 {
        host.reopen();
        let mut client = host.connect().await;
        let read = json!({ "threadId": thread_id, "includeTurns": true });
        let read = request(&mut client, "thread/read", read).await;
        assert_schema("ThreadReadResponse", &read["result"]);
        let turn = &read["result"]["thread"]["turns"][0];
        assert_eq!(turn["status"], "failed");
        assert_eq!(turn["items"].as_array().unwrap().len(), 1);
        assert!(
            turn["error"]["message"]
                .as_str()
                .unwrap()
                .contains("started again")
        );
    }
}

#[test]
fn a_denied_or_unanswered_tool_never_looks_successful() {
    let mut reader = ItemReader::new("/w".to_string());
    let use_tool = |id: &str, name: &str| {
        json!({
            "type": "assistant", "parent_tool_use_id": null,
            "message": { "content": [{
                "type": "tool_use", "id": id, "name": name, "input": { "command": "x", "pattern": "y" },
            }]},
        })
    };
    for value in [
        use_tool("denied", "Bash"),
        use_tool("search", "Grep"),
        use_tool("open", "Bash"),
        json!({ "type": "system", "subtype": "permission_denied", "tool_use_id": "denied" }),
    ] {
        reader.read(&value);
    }
    let completed = |events: Vec<items::ItemEvent>| match events.as_slice() {
        [items::ItemEvent::Completed(item)] => item.clone(),
        other => panic!("{other:?}"),
    };
    let denied = completed(reader.read(&tool_result("denied", json!("no"), true)));
    assert_eq!(denied["status"], "declined");
    let blocks = json!([{ "type": "text", "text": "a" }, { "type": "image" }]);
    let search = completed(reader.read(&tool_result("search", blocks, false)));
    assert_eq!(
        (&search["tool"], &search["success"]),
        (&json!("Grep"), &json!(true))
    );
    assert_eq!(search["contentItems"][0]["text"], "a");
    assert_eq!(completed(reader.finish())["status"], "failed");

    let mut nested = use_tool("nested", "Bash");
    nested["parent_tool_use_id"] = json!("parent");
    assert!(reader.read(&nested).is_empty());
}

#[test]
fn the_text_of_a_message_is_the_answer_unless_the_message_ends_with_a_tool() {
    let mut reader = ItemReader::new("/w".to_string());
    let event = |event: Value| json!({ "type": "stream_event", "event": event });
    let text = |text: &str| json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": text } });
    let said = |text: &str| json!({ "type": "assistant", "message": { "stop_reason": null, "content": [{ "type": "text", "text": text }] } });
    let ends =
        |reason: &str| json!({ "type": "message_delta", "delta": { "stop_reason": reason } });
    let mut items = Vec::new();
    // Claude Code 2.1.358 의 순서이다: 글이 끝난 뒤에 메시지가 왜 끝났는지 온다.
    for line in [
        event(json!({ "type": "message_start" })),
        event(text("looking")),
        said("looking"),
        event(ends("tool_use")),
        // 다시 시도한 요청이다. 앞의 글은 끝을 모른다.
        event(json!({ "type": "message_start" })),
        event(text("lost")),
        said("lost"),
        event(json!({ "type": "message_start" })),
        event(text("done")),
        said("done"),
        event(ends("end_turn")),
    ] {
        items.extend(reader.read(&line));
    }
    let mut turn: Vec<Value> = Vec::new();
    for item in items {
        if let items::ItemEvent::Completed(item) = item {
            turn.retain(|known| known["id"] != item["id"]);
            turn.push(item);
        }
    }
    let phases: Vec<_> = turn
        .iter()
        .map(|item| (item["text"].as_str().unwrap(), item["phase"].as_str()))
        .collect();
    assert_eq!(
        phases,
        [
            ("looking", Some("commentary")),
            ("lost", None),
            ("done", Some("final_answer"))
        ]
    );
}

#[test]
fn a_command_keeps_its_description_and_a_read_picture_is_a_viewed_image() {
    let mut reader = ItemReader::new("/w".to_string());
    let mut started = |id: &str, name: &str, input: Value| {
        let block = json!({ "type": "tool_use", "id": id, "name": name, "input": input });
        let line = json!({ "type": "assistant", "message": { "content": [block] } });
        match reader.read(&line).as_slice() {
            [items::ItemEvent::Started(item)] => item.clone(),
            other => panic!("{other:?}"),
        }
    };
    let input = json!({ "command": "ls", "description": "List files" });
    assert_eq!(started("c", "Bash", input)["akraTitle"], "List files");
    for (id, path) in [
        ("p", "/w/shot.PNG"),
        ("broken", "/w/gone.png"),
        ("t", "/w/png"),
    ] {
        let item = started(id, "Read", json!({ "file_path": path }));
        assert_eq!(item["type"], "dynamicToolCall");
    }
    // 권한 요청에 설명이 없어도 열린 명령을 찾는다.
    let asked = json!({ "command": "ls" });
    assert_eq!(reader.open_tool("Bash", &asked), Some("c"));
    let mut completed = |id: &str, failed: bool| {
        let result = tool_result(id, json!("a result"), failed);
        match reader.read(&result).as_slice() {
            [items::ItemEvent::Completed(item)] => item.clone(),
            other => panic!("{other:?}"),
        }
    };
    let picture = completed("p", false);
    assert_eq!(
        (&picture["type"], &picture["path"]),
        (&json!("imageView"), &json!("/w/shot.PNG"))
    );
    let broken = completed("broken", true);
    assert_eq!(broken["status"], "failed");
    assert_eq!(broken["contentItems"][0]["text"], "a result");
    assert_eq!(completed("t", false)["type"], "dynamicToolCall");
}

const SESSION: &str = "0b7f2d1c-0000-4000-8000-000000000001";

fn record_line(id: &str, parent: Option<&str>, entrypoint: &str, rest: Value) -> Value {
    let mut line = json!({
        "uuid": id, "parentUuid": parent, "entrypoint": entrypoint, "isSidechain": false,
        "timestamp": "2026-12-01T00:00:00.000Z",
    });
    line.as_object_mut()
        .unwrap()
        .extend(rest.as_object().unwrap().clone());
    line
}

fn user_line(id: &str, parent: Option<&str>, entrypoint: &str, text: &str) -> Value {
    record_line(
        id,
        parent,
        entrypoint,
        json!({ "type": "user", "message": { "role": "user", "content": text } }),
    )
}

fn answer_line(id: &str, parent: &str, entrypoint: &str, text: &str) -> Value {
    record_line(
        id,
        Some(parent),
        entrypoint,
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } }),
    )
}

impl Host {
    fn write_record(&self, session_id: &str, lines: &[Value]) {
        let directory = self.fixture.root.0.join("claude-config/projects/-work");
        std::fs::create_dir_all(&directory).unwrap();
        let text: String = lines
            .iter()
            .map(|line| {
                let mut line = line.clone();
                line["cwd"] = json!(self.fixture.cwd());
                format!("{line}\n")
            })
            .collect();
        std::fs::write(directory.join(format!("{session_id}.jsonl")), text).unwrap();
    }
}

fn turn_texts(turns: &Value) -> Vec<&str> {
    turns["result"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|turn| turn["items"][0]["content"][0]["text"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn a_terminal_conversation_is_listed_read_and_continued() {
    let host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    let mut lines = vec![
        user_line("u1", None, "cli", "terminal secret"),
        answer_line("a1", "u1", "cli", "terminal answer"),
        json!({ "type": "ai-title", "aiTitle": "A title", "sessionId": SESSION }),
    ];
    host.write_record(SESSION, &lines);
    let worker = "0b7f2d1c-0000-4000-8000-000000000002";
    host.write_record(worker, &[user_line("w1", None, "sdk-cli", "a worker")]);
    let thread_id = format!("claude-{SESSION}");
    let mut client = host.connect().await;

    let list = request(&mut client, "thread/list", json!({})).await;
    assert_schema("ThreadListResponse", &list["result"]);
    let threads = list["result"]["data"].as_array().unwrap();
    assert_eq!(threads.len(), 1, "a worker is not a conversation: {list}");
    assert_eq!(threads[0]["id"], thread_id.as_str());
    assert_eq!(threads[0]["name"], "A title");
    let link = |number: u32| {
        json!({ "type": "pr-link", "sessionId": SESSION, "prNumber": number,
            "prUrl": format!("https://github.com/acme/app/pull/{number}"), "prRepository": "acme/app" })
    };
    let mut linked = lines.clone();
    linked.extend([link(7), link(8), link(7)]);
    host.write_record(SESSION, &linked);
    let read = request(&mut client, "thread/read", json!({ "threadId": thread_id })).await;
    assert_schema("ThreadReadResponse", &read["result"]);
    assert_eq!(
        read["result"]["thread"]["akraPullRequests"],
        json!([
            "https://github.com/acme/app/pull/7",
            "https://github.com/acme/app/pull/8"
        ])
    );
    let mut away = lines.clone();
    away.push(record_line(
        "s1",
        Some("a1"),
        "cli",
        json!({ "type": "system", "subtype": "away_summary", "content": "It is built" }),
    ));
    host.write_record(SESSION, &away);
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_schema("ThreadListResponse", &list["result"]);
    let listed = &list["result"]["data"][0];
    assert_eq!(listed["akraRecap"], "It is built");
    // 기록은 지금 바뀌었고, 마지막 말은 2026-12-01 에 했다.
    assert_eq!(listed["recencyAt"], 1_796_083_200);
    assert_ne!(listed["updatedAt"], listed["recencyAt"]);
    away.push(record_line(
        "q1",
        Some("s1"),
        "cli",
        json!({ "type": "attachment", "attachment": {
            "type": "queued_command", "origin": { "kind": "human" }, "prompt": "one more thing" } }),
    ));
    host.write_record(SESSION, &away);
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_eq!(list["result"]["data"][0]["akraRecap"], Value::Null);
    host.write_record(SESSION, &lines);
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_eq!(list["result"]["data"][0]["akraRecap"], Value::Null);
    let read = json!({ "threadId": format!("claude-{worker}") });
    let hidden = request(&mut client, "thread/read", read).await;
    assert!(hidden["error"].is_object());
    let outside = json!({ "threadId": "claude-../-work/x" });
    let refused = request(&mut client, "thread/read", outside).await;
    assert!(refused["error"].is_object());

    let resume = json!({ "threadId": thread_id });
    let resumed = request(&mut client, "thread/resume", resume).await;
    assert_schema("ThreadResumeResponse", &resumed["result"]);
    let turn = &resumed["result"]["thread"]["turns"][0];
    assert_eq!(turn["items"][1]["text"], "terminal answer");

    start_turn(&mut client, &thread_id, "from Desktop").await;
    let ended = until_turn_ends(&mut client).await;
    assert_eq!(ended_turn(&ended)["status"], "completed");
    assert_eq!(argument(&host.fixture.logged("args"), "--resume"), SESSION);
    let store = std::fs::read_to_string(host.fixture.root.0.join("host/store.jsonl")).unwrap();
    assert!(
        store.contains("from Desktop") && !store.contains("terminal"),
        "the text of the terminal must stay in the record: {store}"
    );

    // Claude 는 이 host 의 턴도 기록에 쓴다. 그다음 다른 도구와 사용자가 이어 간다.
    let started_at = store
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|line| line["startedAtMs"].as_i64())
        .unwrap();
    let at = |mut line: Value, seconds: i64| {
        let time = chrono::DateTime::from_timestamp_millis(started_at + seconds * 1000).unwrap();
        line["timestamp"] = json!(time.to_rfc3339());
        line
    };
    let script = user_line("u3", Some("u2"), "sdk-cli", "from another script");
    let terminal = user_line("u4", Some("u3"), "cli", "back in the terminal");
    lines.extend([
        at(user_line("u2", Some("a1"), "sdk-cli", "from Desktop"), 0),
        at(script, 3600),
        at(terminal, 7200),
    ]);
    host.write_record(SESSION, &lines);
    let page = json!({ "threadId": thread_id, "sortDirection": "asc" });
    let turns = request(&mut client, "thread/turns/list", page.clone()).await;
    assert_schema("ThreadTurnsListResponse", &turns["result"]);
    let whole = [
        "terminal secret",
        "from Desktop",
        "from another script",
        "back in the terminal",
    ];
    assert_eq!(turn_texts(&turns), whole);

    // 터미널에서 Desktop 의 턴 앞으로 되돌리면 Claude 는 그 턴을 모른다.
    let rewound = user_line("u5", Some("a1"), "cli", "another way");
    lines.push(at(rewound, 10_800));
    host.write_record(SESSION, &lines);
    let turns = request(&mut client, "thread/turns/list", page).await;
    assert_eq!(turn_texts(&turns), ["terminal secret", "another way"]);
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_eq!(list["result"]["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["result"]["data"][0]["name"], "A title");
}

#[tokio::test]
async fn a_failed_turn_that_the_terminal_continued_is_not_failed_in_the_list() {
    let host = Host::new("exit 1");
    let mut lines = vec![user_line("u1", None, "cli", "from the terminal")];
    host.write_record(SESSION, &lines);
    let thread_id = format!("claude-{SESSION}");
    let mut client = host.connect().await;
    start_turn(&mut client, &thread_id, "from Desktop").await;
    until_turn_ends(&mut client).await;
    host.write_record(SESSION, &lines);
    // 터미널을 열기만 해도 기록이 바뀐다. 실패한 대화도 마지막으로 일한 때로 놓는다.
    let record = format!("claude-config/projects/-work/{SESSION}.jsonl");
    let file = std::fs::File::options()
        .write(true)
        .open(host.fixture.root.0.join(record))
        .unwrap();
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(7_200))
        .unwrap();
    let list = request(&mut client, "thread/list", json!({})).await;
    let failed = &list["result"]["data"][0];
    assert_eq!(failed["status"]["type"], "systemError");
    let now = chrono::Utc::now().timestamp();
    assert!(failed["updatedAt"].as_i64().unwrap() > now);
    assert!((now - 60..=now).contains(&failed["recencyAt"].as_i64().unwrap()));

    let mut next = user_line("u2", Some("u1"), "cli", "back in the terminal");
    let later = chrono::Utc::now() + chrono::Duration::hours(1);
    next["timestamp"] = json!(later.to_rfc3339());
    lines.push(next);
    host.write_record(SESSION, &lines);
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_eq!(list["result"]["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["result"]["data"][0]["status"]["type"], "idle");
    let read = json!({ "threadId": thread_id });
    let read = request(&mut client, "thread/read", read).await;
    assert_eq!(read["result"]["thread"]["status"]["type"], "idle");
}

#[tokio::test]
async fn a_cut_turn_that_the_terminal_continued_before_the_restart_is_not_failed_in_the_list() {
    let mut host = Host::new(&format!("{INIT}\nexec sleep 30"));
    let mut lines = vec![user_line("u1", None, "cli", "from the terminal")];
    host.write_record(SESSION, &lines);
    let thread_id = format!("claude-{SESSION}");
    let mut client = host.connect().await;
    start_turn(&mut client, &thread_id, "from Desktop").await;
    host.crash();

    let mut next = user_line("u2", Some("u1"), "cli", "while the Gateway was down");
    next["timestamp"] = json!(chrono::Utc::now().to_rfc3339());
    lines.push(next);
    host.write_record(SESSION, &lines);
    // 파일의 시각은 초 단위로 비교한다. 다시 시작한 때가 기록보다 뒤여야 한다.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    host.reopen();
    let mut client = host.connect().await;
    let list = request(&mut client, "thread/list", json!({})).await;
    assert_eq!(list["result"]["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["result"]["data"][0]["status"]["type"], "idle");
}

#[tokio::test]
async fn a_conversation_with_a_long_first_prompt_is_listed_and_read() {
    let host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    let long = "x".repeat(2 << 20);
    host.write_record(SESSION, &[user_line("u1", None, "cli", &long)]);
    let mut client = host.connect().await;

    let list = request(&mut client, "thread/list", json!({})).await;
    let preview = list["result"]["data"][0]["preview"].as_str().unwrap();
    assert_eq!(preview.len(), 512);
    let page = json!({ "threadId": format!("claude-{SESSION}") });
    let turns = request(&mut client, "thread/turns/list", page).await;
    assert_eq!(turn_texts(&turns)[0].len(), long.len());
}

#[tokio::test]
async fn a_search_finds_what_was_said_and_not_what_a_tool_wrote() {
    let host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    let output = |id: &str| {
        let result = json!([{ "type": "tool_result", "tool_use_id": "t", "content": "a needle" }]);
        let message = json!({ "type": "user", "message": { "role": "user", "content": result } });
        record_line(id, Some("a1"), "cli", message)
    };
    let said = [
        user_line("u1", None, "cli", "terminal"),
        answer_line("a1", "u1", "cli", "The \"Needle\"\nis here, ÜBER"),
        output("r1"),
    ];
    host.write_record(SESSION, &said);
    let other = "0b7f2d1c-0000-4000-8000-000000000003";
    let tools = [user_line("u1", None, "cli", "terminal"), output("r1")];
    host.write_record(other, &tools);
    let worker = "0b7f2d1c-0000-4000-8000-000000000002";
    host.write_record(worker, &[user_line("w1", None, "sdk-cli", "a needle")]);
    let mut client = host.connect().await;

    let search = async |client: &mut _, term: &str| {
        let params = json!({ "searchTerm": term, "limit": 20, "sortKey": "updated_at" });
        let found = request(client, "thread/search", params).await;
        let data = found["result"]["data"].as_array();
        data.map(|data| {
            data.iter()
                .map(|hit| (hit["thread"]["id"].clone(), hit["snippet"].clone()))
                .collect::<Vec<_>>()
        })
    };
    let hit = (
        json!(format!("claude-{SESSION}")),
        json!("The \"Needle\" is here, ÜBER"),
    );
    assert_eq!(search(&mut client, "needle").await, Some(vec![hit.clone()]));
    assert_eq!(search(&mut client, "über").await, Some(vec![hit.clone()]));
    assert_eq!(search(&mut client, "\"NEEDLE\"").await, Some(vec![hit]));
    assert_eq!(search(&mut client, "TERMINAL").await.unwrap().len(), 2);
    assert_eq!(search(&mut client, "nothing").await, Some(Vec::new()));
    assert_eq!(search(&mut client, " ").await, None);
}

#[tokio::test]
async fn a_newer_search_replaces_the_one_that_waits() {
    let host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    host.write_record(SESSION, &[user_line("u1", None, "cli", "a needle")]);
    let mut client = host.connect().await;
    let mut other = host.connect().await;
    // 다른 검색이 도는 동안이다.
    let (ready, is_ready) = std::sync::mpsc::channel();
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let busy = host.upstream.host.clone();
    std::thread::spawn(move || {
        let _one = busy.searching.lock();
        ready.send(()).unwrap();
        let _ = finished.recv();
    });
    is_ready.recv().unwrap();
    let ask = async |client: &mut Client, id: u64| {
        let params = json!({ "searchTerm": "needle" });
        let message = json!({ "id": id, "method": "thread/search", "params": params });
        client
            .send(Message::text(message.to_string()))
            .await
            .unwrap();
        // 이 답이 왔으면 앞의 검색도 받았다.
        request(client, "thread/loaded/list", json!({})).await;
    };
    ask(&mut client, 7).await;
    ask(&mut other, 7).await;
    ask(&mut client, 8).await;
    finish.send(()).unwrap();

    let mut answers = [
        next_message(&mut client).await,
        next_message(&mut client).await,
    ];
    answers.sort_by_key(|answer| answer["id"].as_u64());
    assert_eq!(answers[0]["error"]["code"], -32602);
    assert_eq!(answers[1]["result"]["data"].as_array().unwrap().len(), 1);
    // 다른 창의 검색은 그대로이다.
    let found = next_message(&mut other).await;
    assert_eq!(found["result"]["data"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_conversation_that_is_open_in_a_terminal_refuses_a_turn() {
    let host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    host.write_record(SESSION, &[user_line("u1", None, "cli", "hello")]);
    let sessions = host.fixture.root.0.join("claude-config/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let open = json!({
        "pid": std::process::id(), "sessionId": SESSION, "entrypoint": "cli",
        "status": "waiting", "waitingFor": "permission prompt", "statusUpdatedAt": 5, "promptedAt": 4,
    });
    let entry = sessions.join("1.json");
    std::fs::write(&entry, open.to_string()).unwrap();
    // 끝난 프로세스의 남은 파일과 `claude -p` 는 터미널이 아니다.
    let mut ended = open.clone();
    ended["pid"] = json!(u32::MAX - 1);
    ended["sessionId"] = json!("ended");
    std::fs::write(sessions.join("2.json"), ended.to_string()).unwrap();
    let mut worker = open.clone();
    worker["entrypoint"] = json!("sdk-cli");
    worker["sessionId"] = json!("worker");
    std::fs::write(sessions.join("3.json"), worker.to_string()).unwrap();
    let thread_id = format!("claude-{SESSION}");
    let mut client = host.connect().await;

    let loaded = request(&mut client, "thread/loaded/list", json!({})).await;
    assert_schema("ThreadLoadedListResponse", &loaded["result"]);
    let mut terminals = loaded["result"]["akraTerminals"].clone();
    let recorded_at = terminals[0]["recordedAtMs"].take();
    assert!(recorded_at.as_i64().is_some_and(|at| at > 0));
    assert_eq!(
        terminals,
        json!([{
            "threadId": thread_id, "status": "waiting", "waitingFor": "permission prompt",
            "statusAtMs": 5, "promptedAtMs": 4, "recordedAtMs": null,
        }])
    );
    let refused = request(&mut client, "turn/start", text_turn(&thread_id, "hi")).await;
    let message = refused["error"]["message"].as_str().unwrap();
    assert!(message.contains("open in another Claude Code"), "{message}");
    let text = &refused["error"]["data"]["hostText"];
    assert_eq!(text["code"], "open_elsewhere");
    assert!(message.contains(text["values"][0].as_str().unwrap()));
    assert!(!host.upstream.has_pending_work());
    let read = json!({ "threadId": thread_id });
    let opened = request(&mut client, "thread/read", read.clone()).await;
    assert_eq!(
        opened["result"]["thread"]["akraOpenPid"],
        std::process::id()
    );

    std::fs::remove_file(entry).unwrap();
    let loaded = request(&mut client, "thread/loaded/list", json!({})).await;
    assert_eq!(loaded["result"]["akraTerminals"], json!([]));
    let closed = request(&mut client, "thread/read", read).await;
    assert_schema("ThreadReadResponse", &closed["result"]);
    assert_eq!(closed["result"]["thread"]["akraOpenPid"], Value::Null);
    start_turn(&mut client, &thread_id, "hi").await;
    let ended = until_turn_ends(&mut client).await;
    assert_eq!(ended_turn(&ended)["status"], "completed");
}

/// Claude Code 처럼 `--settings` 의 `PermissionRequest` hook 을 실행한다. 프로그램 대신 그 본문을 부른다.
fn run_permission_hook(
    args: &str,
    cwd: &str,
    tool: &str,
    input: Value,
) -> std::thread::JoinHandle<Value> {
    let settings: Value = serde_json::from_str(&argument(args, "--settings")).unwrap();
    let hook = &settings["hooks"]["PermissionRequest"][0]["hooks"][0];
    assert_eq!(hook["type"], "command");
    assert_eq!(hook["args"][0], PERMISSION_COMMAND);
    let directory = PathBuf::from(hook["args"][1].as_str().unwrap());
    let request = json!({ "hook_event_name": "PermissionRequest", "cwd": cwd, "tool_name": tool, "tool_input": input });
    std::thread::spawn(move || {
        let mut output = Vec::new();
        ask_permission(&directory, request.to_string().as_bytes(), &mut output).unwrap();
        serde_json::from_slice(&output).unwrap_or(Value::Null)
    })
}

/// 승인 요청이 올 때까지의 알림을 버리고 그 요청을 돌려준다.
async fn approval_request(client: &mut Client) -> Value {
    loop {
        let mut message = next_message(client).await;
        if message["id"].is_string() {
            message.as_object_mut().unwrap().remove("jsonrpc");
            let schema: Value = serde_json::from_str(include_str!(
                "../../../../../../../schema/codex_app_server_protocol.server_request.schema.json"
            ))
            .unwrap();
            let validator = jsonschema::draft7::new(&schema).unwrap();
            assert!(validator.is_valid(&message), "{message}");
            return message;
        }
    }
}

/// hook 이 받은 결정이다. 결정 없이 끝나면 `null` 이다. 기다리는 동안 host 가 답을 처리하게 한다.
async fn decision(hook: std::thread::JoinHandle<Value>) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !hook.is_finished() {
        assert!(Instant::now() < deadline, "the hook must end");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    hook.join().unwrap()["hookSpecificOutput"]["decision"]["behavior"].clone()
}

async fn decide(client: &mut Client, request: &Value, decision: &str) {
    let answer = json!({ "id": request["id"], "result": { "decision": decision } });
    client
        .send(Message::text(answer.to_string()))
        .await
        .unwrap();
}

async fn until_resolved(client: &mut Client, request: &Value) {
    loop {
        let message = notification(client).await;
        if message["method"] == "serverRequest/resolved" {
            assert_eq!(message["params"]["requestId"], request["id"]);
            return;
        }
    }
}

const WAITING_TURN: &str = r#"printf '{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"curl example.com"}},{"type":"tool_use","id":"t2","name":"Write","input":{"file_path":"/x/.git/hooks/a","content":"b"}}]}}\n'
tries=0; while [ ! -e "$PWD/finish" ] && [ $tries -lt 600 ]; do sleep 0.1; tries=$((tries+1)); done"#;

#[tokio::test]
async fn a_permission_request_waits_for_the_user_in_every_window() {
    let host = Host::new(&format!("{INIT}\n{WAITING_TURN}\n{SUCCESS}"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let turn_id = start_turn(&mut client, &thread_id, "fetch").await;
    host.claude_received("fetch").await;
    let args = host.fixture.logged("args");
    let curl = json!({ "command": "curl example.com", "description": "Fetch" });

    let hook = run_permission_hook(&args, "/w", "Bash", curl.clone());
    let asked = approval_request(&mut client).await;
    assert_eq!(asked["method"], "item/commandExecution/requestApproval");
    assert_eq!(asked["params"]["reason"], HostText::Unsandboxed.english());
    assert_eq!(asked["params"]["hostText"], json!({"code": "unsandboxed"}));
    assert_eq!(asked["params"]["command"], "curl example.com");
    assert_eq!(asked["params"]["turnId"], turn_id.as_str());
    assert_eq!(asked["params"]["itemId"], "t1");
    assert_eq!(asked["params"]["cwd"], "/w");

    // 나중에 연 창도 같은 요청을 받고, 어느 창에서 답해도 두 카드가 닫힌다.
    let mut other = host.connect().await;
    let resume = json!({ "threadId": thread_id });
    let resumed = request(&mut other, "thread/resume", resume).await;
    assert_eq!(resumed["result"]["approvalPolicy"], "on-request");
    assert_eq!(approval_request(&mut other).await["id"], asked["id"]);
    // 쓰기를 끈 창의 오류는 결정이 아니다. 요청은 남는다.
    let error = json!({ "id": asked["id"], "error": { "code": -32601, "message": "read-only" } });
    client.send(Message::text(error.to_string())).await.unwrap();
    let still = request(
        &mut client,
        "thread/resume",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert!(still["result"].is_object());
    assert_eq!(approval_request(&mut client).await["id"], asked["id"]);
    decide(&mut other, &asked, "acceptForSession").await;
    until_resolved(&mut client, &asked).await;
    until_resolved(&mut other, &asked).await;
    assert_eq!(decision(hook).await, "allow");

    // 같은 폴더의 같은 명령은 다시 묻지 않는다. 다른 폴더의 명령과 다른 요청은 묻는다.
    let hook = run_permission_hook(&args, "/w", "Bash", curl.clone());
    assert_eq!(decision(hook).await, "allow");
    let hook = run_permission_hook(&args, "/w/sub", "Bash", curl);
    let asked = approval_request(&mut client).await;
    assert_eq!(asked["params"]["cwd"], "/w/sub");
    decide(&mut client, &asked, "decline").await;
    assert_eq!(decision(hook).await, "deny");
    let write = json!({ "file_path": "/x/.git/hooks/a", "content": "b" });
    let hook = run_permission_hook(&args, "/w", "Write", write);
    let asked = approval_request(&mut client).await;
    assert_eq!(asked["method"], "item/fileChange/requestApproval");
    assert_eq!(asked["params"]["itemId"], "t2");
    decide(&mut client, &asked, "decline").await;
    assert_eq!(decision(hook).await, "deny");

    // 답하지 않은 요청은 턴과 함께 끝난다. hook 은 결정을 내지 않는다.
    let hook = run_permission_hook(&args, "/w", "Bash", json!({ "command": "unanswered" }));
    let asked = approval_request(&mut client).await;
    std::fs::write(Path::new(&host.fixture.cwd()).join("finish"), "").unwrap();
    until_resolved(&mut client, &asked).await;
    assert_eq!(decision(hook).await, Value::Null);
    let ended = until_turn_ends(&mut client).await;
    assert_eq!(ended_turn(&ended)["status"], "completed");
}

#[tokio::test]
async fn claude_cannot_write_its_own_answer() {
    let host = Host::new(&format!("{INIT}\n{SUCCESS}"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    start_turn(&mut client, &thread_id, "hi").await;
    until_turn_ends(&mut client).await;

    let args = host.fixture.logged("args");
    let settings: Value = serde_json::from_str(&argument(&args, "--settings")).unwrap();
    let directory = host.fixture.root.0.join("host").canonicalize().unwrap();
    let directory = directory.display().to_string();
    let sandbox = &settings["sandbox"];
    assert_eq!(sandbox["enabled"], true);
    assert_eq!(sandbox["allowUnsandboxedCommands"], true);
    assert_eq!(sandbox["filesystem"]["denyWrite"], json!([directory]));
    let rule = format!("Edit(/{directory}/**)");
    assert_eq!(settings["permissions"]["deny"], json!([rule]));
}

#[tokio::test]
async fn an_interrupt_withdraws_the_request_and_a_late_answer_allows_nothing() {
    let host = Host::new(&format!("{INIT}\n{WAITING_TURN}\n{SUCCESS}"));
    let mut client = host.connect().await;
    let thread_id = host.start_thread(&mut client).await;
    let command = json!({ "command": "curl example.com" });

    for (index, prompt) in ["first", "second"].into_iter().enumerate() {
        start_turn(&mut client, &thread_id, prompt).await;
        host.claude_received(prompt).await;
        let args = host.fixture.logged("args");
        let hook = run_permission_hook(&args, "/w", "Bash", command.clone());
        // 첫 턴의 늦은 허용이 남았으면 둘째 턴은 묻지 않는다.
        let asked = approval_request(&mut client).await;
        let interrupt = json!({ "id": index + 10, "method": "turn/interrupt", "params": { "threadId": thread_id } });
        client
            .send(Message::text(interrupt.to_string()))
            .await
            .unwrap();
        decide(&mut client, &asked, "acceptForSession").await;
        assert_eq!(decision(hook).await, Value::Null);
        loop {
            let message = next_message(&mut client).await;
            if message["method"] == "turn/completed" {
                assert_eq!(message["params"]["turn"]["status"], "interrupted");
                break;
            }
        }
        assert_eq!(
            notification(&mut client).await["method"],
            "thread/status/changed"
        );
    }
}
