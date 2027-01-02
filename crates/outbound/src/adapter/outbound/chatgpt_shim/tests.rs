//! shim host 의 통합 시험이다. Gateway 와 같은 방법(`open_session` 위 WebSocket client 핸드셰이크)으로 붙는다.
//! 모델 턴과 네트워크가 없다. ChatGPT 페이지는 가짜 driver, 대화 기록은 가짜 reader 이다. 응답과 알림은 Codex v2
//! 스키마로 검사한다.

mod approval;
mod bound_stop;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::SinkExt;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::test_support::*;
use crate::application::port::outbound::chat_page_driver_port::{ApprovalDecision, NOT_CONNECTED};
use crate::application::port::outbound::chats_port::{
    ChatContentKind, ChatRecord, ChatRecordMessage, ChatThought,
};
use crate::domain::delegation::{AccountMatch, ChatBackendStatus};

/// Plan 38 S4: each thread sends with the host fixed at `thread/start`, and refuses when it changed.
#[test]
fn each_thread_sends_with_its_own_tool_host_snapshot() {
    use super::host::{ChatgptShimState, PendingTurn};
    let directory = temp_directory("tool-host-per-thread");
    let mut state = ChatgptShimState::open(&directory).unwrap();
    state.tool_source = Some(tool_source(
        vec![
            tool_host("win", "app-win", "Windows", "local"),
            tool_host("mac", "app-mac", "Mac", "remote"),
        ],
        Some("win"),
    ));
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.connect(sender);
    let mut next = 0;
    let mut call =
        |state: &mut ChatgptShimState, method: &str, params: Value| -> (Value, Vec<PendingTurn>) {
            next += 1;
            let started = state.handle_text(
                connection,
                &json!({"id": next, "method": method, "params": params}).to_string(),
            );
            let mut response = Value::Null;
            while let Ok(message) = receiver.try_recv() {
                let message: Value = serde_json::from_str(&message).unwrap();
                if message["id"] == json!(next) {
                    response = message;
                }
            }
            (response, started)
        };
    let (list, _) = call(&mut state, "toolHost/list", json!({}));
    assert_eq!(
        list["result"],
        json!({"data": [
        {"id": "win", "label": "Windows", "location": "local"},
        {"id": "mac", "label": "Mac", "location": "remote"},
    ], "defaultToolHost": "win"})
    );
    let input = json!([{"type":"text","text":"hello","text_elements":[]}]);
    let mut thread = |state: &mut ChatgptShimState, params: Value| {
        let (response, _) = call(state, "thread/start", params);
        response["result"]["thread"]["id"]
            .as_str()
            .map(str::to_string)
    };
    let win = thread(&mut state, json!({})).unwrap();
    let mac = thread(&mut state, json!({"akraToolHost": "mac", "cwd": "/repo"})).unwrap();
    let none = thread(&mut state, json!({"akraToolHost": null})).unwrap();
    assert!(thread(&mut state, json!({"akraToolHost": "missing"})).is_none());

    // A remote thread does not take this PC's folder as its workspace.
    let (read, _) = call(&mut state, "thread/read", json!({"threadId": mac}));
    assert_eq!(
        read["result"]["thread"]["akraExecution"]["workspace"],
        Value::Null
    );
    assert_ne!(read["result"]["thread"]["cwd"], json!("/repo"));
    assert_eq!(
        read["result"]["thread"]["akraExecution"]["toolHost"]["location"],
        json!("remote")
    );
    let mut turn = |state: &mut ChatgptShimState, thread_id: &str| {
        let (response, started) = call(
            state,
            "turn/start",
            json!({"threadId": thread_id, "input": input}),
        );
        match started.into_iter().next() {
            Some(turn) => {
                // End the turn so the next turn of the thread may start.
                state.end_turn(&turn, "completed", None);
                Ok(turn
                    .tools
                    .and_then(|tools| tools.connector)
                    .map(|connector| connector.app_id))
            }
            None => Err(response["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_string()),
        }
    };
    assert_eq!(turn(&mut state, &win), Ok(Some("app-win".into())));
    assert_eq!(turn(&mut state, &mac), Ok(Some("app-mac".into())));
    assert_eq!(turn(&mut state, &none), Ok(None));

    // A label change still sends; an app ID change or a removed host refuses.
    state.tool_source = Some(tool_source(
        vec![
            tool_host("win", "app-win", "Windows 2", "local"),
            tool_host("mac", "app-mac-2", "Mac", "remote"),
        ],
        Some("win"),
    ));
    assert_eq!(turn(&mut state, &win), Ok(Some("app-win".into())));
    assert!(
        turn(&mut state, &mac)
            .unwrap_err()
            .starts_with("tool_host_changed")
    );
    state.tool_source = Some(tool_source(
        vec![tool_host("mac", "app-mac", "Mac", "remote")],
        None,
    ));
    assert!(
        turn(&mut state, &win)
            .unwrap_err()
            .starts_with("tool_host_removed")
    );
    assert_eq!(turn(&mut state, &none), Ok(None));
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_thread_without_a_recorded_tool_host_refuses_new_turns_but_stays_readable() {
    use super::host::ChatgptShimState;
    use super::store::{ChatgptShimStore, StoreRecord, ThreadRecord};
    let directory = temp_directory("tool-host-unrecorded");
    let mut store = ChatgptShimStore::open(&directory).unwrap();
    store
        .append(StoreRecord::Thread(ThreadRecord {
            initial_model: None,
            account_binding: None,
            task_scope: None,
            client_request: None,
            goal_account_hash: None,
            id: "legacy".to_string(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".to_string(),
            preview: String::new(),
            conversation_url: None,
            tool_host_recorded: false,
            tool_host: None,
        }))
        .unwrap();
    drop(store);
    let mut state = ChatgptShimState::open(&directory).unwrap();
    state.tool_source = Some(tool_source(
        vec![tool_host("win", "app-win", "Windows", "local")],
        Some("win"),
    ));
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.connect(sender);
    let mut call = |state: &mut ChatgptShimState, id: u64, method: &str, params: Value| {
        let started = state.handle_text(
            connection,
            &json!({"id": id, "method": method, "params": params}).to_string(),
        );
        assert!(started.is_empty());
        serde_json::from_str::<Value>(&receiver.try_recv().unwrap()).unwrap()
    };
    let refused = call(
        &mut state,
        1,
        "turn/start",
        json!({"threadId": "legacy", "input": [{"type":"text","text":"hi","text_elements":[]}]}),
    );
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("tool_host_unrecorded")
    );
    let read = call(&mut state, 2, "thread/read", json!({"threadId": "legacy"}));
    assert_eq!(read["result"]["thread"]["id"], json!("legacy"));
    assert_eq!(
        read["result"]["thread"]["akraExecution"]["recorded"],
        json!(false)
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn two_clients_replay_a_bound_web_request_without_scheduling_a_second_turn() {
    use super::host::ChatgptShimState;

    let directory = temp_directory("client-request-replay");
    let mut state = ChatgptShimState::open(&directory).unwrap();
    let (first_out, mut first_in) = tokio::sync::mpsc::unbounded_channel();
    let (second_out, mut second_in) = tokio::sync::mpsc::unbounded_channel();
    let first = state.connect(first_out);
    let second = state.connect(second_out);
    let call = |state: &mut ChatgptShimState,
                connection,
                outbox: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
                method,
                params: &Value| {
        let started = state.handle_text(
            connection,
            &json!({"id": 1, "method": method, "params": params}).to_string(),
        );
        let mut result = None;
        while let Ok(frame) = outbox.try_recv() {
            let value: Value = serde_json::from_str(&frame).unwrap();
            if value["id"] == 1 {
                result = Some(value);
            }
        }
        (result.expect("direct reply"), started)
    };
    let new_thread = json!({"requestKey": "kernel-thread-001"});
    let (created, _) = call(
        &mut state,
        first,
        &mut first_in,
        "thread/start",
        &new_thread,
    );
    let (reopened, _) = call(
        &mut state,
        second,
        &mut second_in,
        "thread/start",
        &new_thread,
    );
    let thread = created["result"]["thread"]["id"].as_str().unwrap();
    assert_eq!(reopened["result"]["thread"]["id"], thread);
    let turn = json!({
        "threadId": thread, "requestKey": "kernel-turn-0001",
        "input": [{"type":"text","text":"one turn","text_elements":[]}],
    });
    let (created, started) = call(&mut state, first, &mut first_in, "turn/start", &turn);
    assert_eq!(started.len(), 1);
    let (replayed, started) = call(&mut state, second, &mut second_in, "turn/start", &turn);
    assert!(started.is_empty());
    let turn_id = &created["result"]["turn"]["id"];
    assert!(turn_id.is_string());
    assert_eq!(&replayed["result"]["turn"]["id"], turn_id);
    let mut different = turn.clone();
    different["input"][0]["text"] = json!("different input");
    let (conflict, started) = call(&mut state, second, &mut second_in, "turn/start", &different);
    assert_eq!(conflict["error"]["code"], -32602);
    assert!(started.is_empty());
    drop(state);

    let mut state = ChatgptShimState::open(&directory).unwrap();
    let (outbox, mut inbox) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.connect(outbox);
    let (after_restart, started) = call(&mut state, connection, &mut inbox, "turn/start", &turn);
    assert_eq!(&after_restart["result"]["turn"]["id"], turn_id);
    assert!(started.is_empty());
    assert_eq!(state.unfinished_turns().len(), 1);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_bound_web_thread_rejects_a_different_matching_browser_and_bearer_account() {
    let directory = temp_directory("bound-web-account");
    let thread_id = {
        let shim = open_shim(&directory);
        let mut client = connect(&shim.upstream).await;
        let opened = request(
            &mut client,
            1,
            "thread/start",
            json!({"requestKey": "kernel-web-thread-001"}),
        )
        .await;
        let thread_id = opened["result"]["thread"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        // Consume the thread/started notification before the next direct reply.
        assert_eq!(next_message(&mut client).await["method"], "thread/started");
        run_turn(&mut client, 2, &thread_id, "first").await;
        assert_eq!(shim.driver.submits().len(), 1);
        thread_id
    };
    let mut changed = FakeDriver::new();
    changed.account = Some("account-2".into());
    let shim = open_shim_with(&directory, changed);
    let mut client = connect(&shim.upstream).await;
    run_turn(&mut client, 3, &thread_id, "next").await;
    assert!(shim.driver.submits().is_empty());
    let read = request(
        &mut client,
        4,
        "thread/read",
        json!({"threadId": thread_id, "includeTurns": true}),
    )
    .await;
    assert_eq!(
        read["result"]["thread"]["turns"][1]["error"]["message"],
        "web_execution_account_changed"
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn the_schema_check_rejects_a_wrong_shape() {
    // 적합성 시험이 실제로 검사하는지 확인한다: 필수 필드가 빠진 thread 와 모르는 알림은 통과하지 못한다.
    assert!(!schema_errors("ThreadStartResponse", &json!({ "thread": {} })).is_empty());
    assert!(
        !schema_errors(
            "ServerNotification",
            &json!({ "method": "turn/unknown", "params": {} })
        )
        .is_empty()
    );
}

#[tokio::test]
async fn a_new_chat_turn_sends_once_and_stores_the_record_answer() {
    let directory = temp_directory("turn");
    let shim = open_shim(&directory);
    let upstream = &shim.upstream;
    let mut client = connect(upstream).await;

    let init = request(
        &mut client,
        1,
        "initialize",
        json!({ "clientInfo": { "name": "test", "version": "0" } }),
    )
    .await;
    assert!(
        init["result"]["userAgent"]
            .as_str()
            .unwrap()
            .starts_with("akra-chatgpt-shim/")
    );
    client
        .send(Message::text(
            json!({ "method": "initialized" }).to_string(),
        ))
        .await
        .unwrap();

    let models = request(&mut client, 2, "model/list", json!({})).await;
    assert_schema("ModelListResponse", &models["result"]);
    let data = models["result"]["data"].as_array().unwrap();
    let ids: Vec<&str> = data
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "chatgpt-legacy-gpt-6",
            "chatgpt-thinking",
            "chatgpt-pro",
            "chatgpt-page"
        ]
    );
    assert_eq!(data[0]["isDefault"], json!(true));
    assert_eq!(data[0]["defaultReasoningEffort"], json!("high"));

    let thread_id = start_thread(&mut client, 3).await;
    let notifications = run_turn(&mut client, 4, &thread_id, "hello").await;
    let methods: Vec<&str> = notifications
        .iter()
        .map(|notification| notification["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "thread/status/changed",
            "turn/started",
            "item/started",
            "item/completed",
            "item/started",
            "item/completed",
            "turn/completed",
        ]
    );
    let completed = notifications.last().unwrap();
    assert_eq!(completed["params"]["turn"]["status"], json!("completed"));
    let items = completed["params"]["turn"]["items"].as_array().unwrap();
    assert_eq!(items[0]["type"], json!("userMessage"));
    assert_eq!(items[0]["content"][0]["text"], json!("hello"));
    assert_eq!(items[1]["type"], json!("agentMessage"));
    assert_eq!(items[1]["text"], json!(RECORD_ANSWER));
    assert_eq!(items[1]["akraAnswerSource"], json!("conversationRecord"));
    let turn_id = completed["params"]["turn"]["id"].as_str().unwrap();
    assert_eq!(
        shim.driver.submits(),
        [(
            turn_id.to_string(),
            "hello".to_string(),
            json!({"mode": "new"})
        )],
        "one send per turn, keyed by the turn id"
    );
    assert_eq!(
        *shim.chats.reads.lock().unwrap(),
        ["00000000-0000-0000-0000-0000000000c1"],
        "the record is read once"
    );

    let read = request(
        &mut client,
        5,
        "thread/read",
        json!({ "threadId": thread_id, "includeTurns": true }),
    )
    .await;
    assert_schema("ThreadReadResponse", &read["result"]);
    assert_eq!(read["result"]["thread"]["preview"], json!("hello"));
    let turns = request(
        &mut client,
        6,
        "thread/turns/list",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_schema("ThreadTurnsListResponse", &turns["result"]);
    let listed_items = request(
        &mut client,
        7,
        "thread/items/list",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_schema("ThreadItemsListResponse", &listed_items["result"]);
    assert_eq!(listed_items["result"]["data"].as_array().unwrap().len(), 2);
    let list = request(&mut client, 8, "thread/list", json!({})).await;
    assert_schema("ThreadListResponse", &list["result"]);
    assert_eq!(list["result"]["data"].as_array().unwrap().len(), 1);
    let archived = request(&mut client, 15, "thread/list", json!({ "archived": true })).await;
    assert_eq!(archived["result"]["data"], json!([]));
    let resumed = request(
        &mut client,
        9,
        "thread/resume",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_schema("ThreadResumeResponse", &resumed["result"]);
    let interrupted = request(
        &mut client,
        10,
        "turn/interrupt",
        json!({ "threadId": thread_id, "turnId": completed["params"]["turn"]["id"] }),
    )
    .await;
    assert_schema("TurnInterruptResponse", &interrupted["result"]);
    let unsubscribed = request(
        &mut client,
        11,
        "thread/unsubscribe",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_schema("ThreadUnsubscribeResponse", &unsubscribed["result"]);
    assert_eq!(unsubscribed["result"]["status"], json!("unsubscribed"));
    // `thread/stop` 은 v2 스키마에 없다 (클라우드 host 의 허용 목록에만 있다). 빈 결과로 답한다.
    let stopped = request(
        &mut client,
        12,
        "thread/stop",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_eq!(stopped["result"], json!({}));
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn unsupported_methods_and_unknown_threads_get_json_rpc_errors() {
    let directory = temp_directory("errors");
    let upstream = open_shim(&directory).upstream;
    let mut client = connect(&upstream).await;
    let thread_id = start_thread(&mut client, 1).await;

    for (id, method) in [
        (2, "turn/steer"),
        (3, "thread/compact/start"),
        (4, "thread/fork"),
        (5, "thread/rollback"),
        (6, "command/exec"),
    ] {
        let refused = request(&mut client, id, method, json!({ "threadId": thread_id })).await;
        assert_eq!(
            refused["error"]["code"],
            json!(-32601),
            "{method}: {refused}"
        );
    }
    let unknown = request(&mut client, 7, "thread/read", json!({ "threadId": "nope" })).await;
    assert_eq!(unknown["error"]["code"], json!(-32602));
    let no_input = request(
        &mut client,
        8,
        "turn/start",
        json!({ "threadId": thread_id }),
    )
    .await;
    assert_eq!(no_input["error"]["code"], json!(-32602));
    for (id, input) in [
        (10, json!([])),
        (11, json!([null])),
        (12, json!([{ "type": "text" }])),
        (13, json!([{ "type": "unknown", "text": "x" }])),
        (
            16,
            json!([{"type":"text","text":"hello","text_elements":"bad"}]),
        ),
        (
            17,
            json!([{"type":"text","text":"hello","text_elements":[{"byteRange":{"start":-1,"end":2}}]}]),
        ),
        (
            18,
            json!([{"type":"image","url":"data:image/png;base64,AA==","detail":"invalid"}]),
        ),
        // An image needs text, a base64 data URL and a known type.
        (
            20,
            json!([{"type":"image","url":"data:image/png;base64,iVBORw=="}]),
        ),
        (
            21,
            json!([{"type":"text","text":"x"},{"type":"image","url":"https://example.com/a.png"}]),
        ),
        (
            22,
            json!([{"type":"text","text":"x"},{"type":"image","url":"data:image/svg+xml;base64,PHN2Zz4="}]),
        ),
        (
            23,
            json!([{"type":"text","text":"x"},{"type":"localImage","path":"C:/a.png"}]),
        ),
        // 125,001 emoji are 250,002 UTF-16 units: over the Desktop driver's limit.
        (
            19,
            json!([{"type":"text","text":"\u{1F600}".repeat(125_001),"text_elements":[]}]),
        ),
    ] {
        let refused = request(
            &mut client,
            id,
            "turn/start",
            json!({ "threadId": thread_id, "input": input }),
        )
        .await;
        assert_eq!(refused["error"]["code"], json!(-32602), "{input}");
    }
    let read = request(
        &mut client,
        14,
        "thread/read",
        json!({ "threadId": thread_id, "includeTurns": true }),
    )
    .await;
    assert_eq!(
        read["result"]["thread"]["turns"],
        json!([]),
        "a refused input must not be stored"
    );

    // shim 은 서버 요청을 보내지 않는다. 클라이언트의 응답(승인 등)은 버리고, 다음 요청에 바로 답한다.
    client
        .send(Message::text(
            json!({ "id": 99, "result": { "decision": "accept" } }).to_string(),
        ))
        .await
        .unwrap();
    let after = request(&mut client, 9, "model/list", json!({})).await;
    assert!(after.get("result").is_some());
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn turn_start_model_and_effort_are_stored_as_driver_input_or_refused_unsaved() {
    let directory = temp_directory("model-effort");
    let shim = open_shim(&directory);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let input = json!([{ "type": "text", "text": "hi", "text_elements": [] }]);

    for (id, model, effort) in [
        (2, json!("gpt-6-codex"), json!(null)),
        (3, json!("chatgpt-thinking"), json!("minimal")),
        (4, json!("chatgpt-pro"), json!("low")),
    ] {
        let params =
            json!({ "threadId": thread_id, "input": input, "model": model, "effort": effort });
        assert_schema("TurnStartParams", &params);
        let refused = request(&mut client, id, "turn/start", params).await;
        assert_eq!(refused["error"]["code"], json!(-32602), "{refused}");
    }
    let read = request(
        &mut client,
        5,
        "thread/read",
        json!({ "threadId": thread_id, "includeTurns": true }),
    )
    .await;
    assert_eq!(
        read["result"]["thread"]["turns"],
        json!([]),
        "a refused model must not be stored"
    );

    let params = json!({ "threadId": thread_id, "input": input, "model": "chatgpt-thinking", "effort": "xhigh" });
    assert_schema("TurnStartParams", &params);
    let started = request(&mut client, 6, "turn/start", params).await;
    assert_schema("TurnStartResponse", &started["result"]);
    let mut settings = None;
    loop {
        let event = next_frame(&mut client).await;
        if event["method"] == json!("thread/settings/updated") {
            assert_notification_schema(&event);
            settings = Some(event["params"]["threadSettings"].clone());
        }
        if event["method"] == json!("turn/completed") {
            assert_status_after(&mut client, &event).await;
            break;
        }
    }
    assert_eq!(
        shim.driver.model_choices.lock().unwrap().as_slice(),
        &[(Some("position:1".into()), Some(3))]
    );
    // The client learns the applied choice right away, so its picker keeps the current model and level.
    let settings = settings.expect("thread/settings/updated after turn/start");
    assert_eq!(settings["model"], json!("chatgpt-thinking"));
    assert_eq!(settings["effort"], json!("xhigh"));
    // Opening the thread again reports the stored choice, which the next turn inherits.
    let resumed = request(
        &mut client,
        7,
        "thread/resume",
        json!({ "threadId": thread_id, "excludeTurns": true }),
    )
    .await;
    assert_schema("ThreadResumeResponse", &resumed["result"]);
    assert_eq!(resumed["result"]["model"], json!("chatgpt-thinking"));
    assert_eq!(resumed["result"]["reasoningEffort"], json!("xhigh"));
    let store = std::fs::read_to_string(directory.join("store.jsonl")).unwrap();
    let turn: Value = store
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|record| record["record"] == json!("turn"))
        .unwrap();
    assert_eq!(
        turn["driverInput"],
        json!({ "model": "position:1", "effort": 3 })
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_store_written_before_the_picker_change_continues_its_threads() {
    let directory = temp_directory("legacy-picker-rows");
    let (pro_thread, thinking_thread);
    {
        let shim = open_shim(&directory);
        let mut client = connect(&shim.upstream).await;
        pro_thread = start_thread(&mut client, 1).await;
        thinking_thread = start_thread(&mut client, 2).await;
        let input = json!([{ "type": "text", "text": "hi", "text_elements": [] }]);
        for (id, thread, model, effort) in [
            (3, &pro_thread, "chatgpt-pro", "high"),
            (4, &thinking_thread, "chatgpt-thinking", "high"),
        ] {
            let params = json!({"threadId":thread,"input":input,"model":model,"effort":effort});
            let response = request(&mut client, id, "turn/start", params).await;
            assert!(response.get("result").is_some(), "{response}");
            loop {
                let event = next_message(&mut client).await;
                if event["method"] == json!("turn/completed") {
                    assert_status_after(&mut client, &event).await;
                    break;
                }
            }
        }
    }
    // Rewrite the stored choices in the row ids the page had before 2026-12-06.
    let path = directory.join("store.jsonl");
    let store = std::fs::read_to_string(&path).unwrap();
    let new_pro = r#""driverInput":{"model":"position:1","effort":4}"#;
    let new_thinking = r#""driverInput":{"model":"position:1","effort":2}"#;
    assert!(store.contains(new_pro), "{store}");
    assert!(store.contains(new_thinking), "{store}");
    let legacy = store
        .replace(
            new_pro,
            r#""driverInput":{"model":"model-switcher-gpt-6-pro"}"#,
        )
        .replace(
            new_thinking,
            r#""driverInput":{"model":"model-switcher-gpt-6-thinking","effort":2}"#,
        );
    std::fs::write(&path, legacy).unwrap();
    {
        let shim = open_shim(&directory);
        let mut client = connect(&shim.upstream).await;
        for (id, thread, model) in [
            (5, &pro_thread, "chatgpt-pro"),
            (6, &thinking_thread, "chatgpt-thinking"),
        ] {
            let resumed =
                request(&mut client, id, "thread/resume", json!({"threadId":thread})).await;
            assert_eq!(resumed["result"]["model"], json!(model));
        }
        run_turn(&mut client, 7, &pro_thread, "inherited").await;
        run_turn(&mut client, 8, &thinking_thread, "inherited").await;
        assert_eq!(
            shim.driver.model_choices.lock().unwrap().as_slice(),
            &[
                (Some("position:1".into()), Some(4)),
                (Some("position:1".into()), Some(2))
            ]
        );
    }
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn model_choice_survives_other_threads_and_gateway_restart() {
    let directory = temp_directory("thread-model-inheritance");
    let thread_a;
    {
        let shim = open_shim(&directory);
        let mut client = connect(&shim.upstream).await;
        thread_a = start_thread(&mut client, 1).await;
        let thread_b = start_thread(&mut client, 2).await;
        let input = json!([{ "type": "text", "text": "hi", "text_elements": [] }]);
        for (id, thread, model) in [
            (3, &thread_a, "chatgpt-pro"),
            (4, &thread_b, "chatgpt-thinking"),
        ] {
            let response = request(
                &mut client,
                id,
                "turn/start",
                json!({"threadId":thread,"input":input,"model":model}),
            )
            .await;
            assert!(response.get("result").is_some(), "{response}");
            loop {
                let event = next_message(&mut client).await;
                if event["method"] == json!("turn/completed") {
                    assert_status_after(&mut client, &event).await;
                    break;
                }
            }
        }
    }
    {
        let shim = open_shim(&directory);
        let mut client = connect(&shim.upstream).await;
        let resumed = request(
            &mut client,
            5,
            "thread/resume",
            json!({"threadId":thread_a}),
        )
        .await;
        assert_eq!(resumed["result"]["model"], json!("chatgpt-pro"));
        run_turn(&mut client, 6, &thread_a, "inherited").await;
        assert_eq!(
            shim.driver.model_choices.lock().unwrap().as_slice(),
            &[(Some("position:1".into()), Some(4))]
        );
        let store = std::fs::read_to_string(directory.join("store.jsonl")).unwrap();
        let turn = store
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .rfind(|record| record["record"] == "turn" && record["threadId"] == thread_a)
            .unwrap();
        assert_eq!(
            turn["driverInput"],
            json!({"model":"position:1","effort":4})
        );
    }
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn threads_survive_a_gateway_restart() {
    let directory = temp_directory("restart");
    let (list_before, read_before) = {
        let upstream = open_shim(&directory).upstream;
        let mut client = connect(&upstream).await;
        let thread_id = start_thread(&mut client, 1).await;
        run_turn(&mut client, 2, &thread_id, "first").await;
        run_turn(&mut client, 3, &thread_id, "second").await;
        let list = request(&mut client, 4, "thread/list", json!({})).await;
        let read = request(
            &mut client,
            5,
            "thread/read",
            json!({ "threadId": thread_id, "includeTurns": true }),
        )
        .await;
        (list["result"].clone(), read["result"].clone())
    };
    assert_eq!(read_before["thread"]["turns"].as_array().unwrap().len(), 2);

    let upstream = open_shim(&directory).upstream;
    let mut client = connect(&upstream).await;
    let list_after = request(&mut client, 1, "thread/list", json!({})).await;
    let thread_id = read_before["thread"]["id"].as_str().unwrap();
    let read_after = request(
        &mut client,
        2,
        "thread/read",
        json!({ "threadId": thread_id, "includeTurns": true }),
    )
    .await;
    assert_eq!(list_after["result"], list_before);
    assert_eq!(read_after["result"], read_before);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_broken_last_line_is_skipped_and_new_records_stay_readable() {
    let directory = temp_directory("broken");
    let thread_id = {
        let upstream = open_shim(&directory).upstream;
        let mut client = connect(&upstream).await;
        start_thread(&mut client, 1).await
    };
    let store = directory.join("store.jsonl");
    let mut text = std::fs::read_to_string(&store).unwrap();
    text.push_str("{\"record\":\"turn\",\"id\":");
    std::fs::write(&store, text).unwrap();

    let upstream = open_shim(&directory).upstream;
    let mut client = connect(&upstream).await;
    run_turn(&mut client, 1, &thread_id, "after crash").await;
    drop(client);
    drop(upstream);

    let upstream = open_shim(&directory).upstream;
    let mut client = connect(&upstream).await;
    let read = request(
        &mut client,
        1,
        "thread/read",
        json!({ "threadId": thread_id, "includeTurns": true }),
    )
    .await;
    assert_eq!(
        read["result"]["thread"]["turns"].as_array().unwrap().len(),
        1
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_second_connection_subscribed_by_resume_receives_turn_notifications() {
    let directory = temp_directory("subscribers");
    let upstream = open_shim(&directory).upstream;
    let mut writer = connect(&upstream).await;
    let mut watcher = connect(&upstream).await;
    let thread_id = start_thread(&mut writer, 1).await;
    request(
        &mut watcher,
        1,
        "thread/resume",
        json!({ "threadId": thread_id }),
    )
    .await;

    run_turn(&mut writer, 2, &thread_id, "hi").await;
    let first = next_message(&mut watcher).await;
    assert_eq!(first["method"], json!("thread/status/changed"));
    assert_eq!(first["params"]["status"]["type"], json!("active"));
    assert_eq!(
        next_message(&mut watcher).await["method"],
        json!("turn/started")
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_reconnected_screen_learns_that_a_turn_it_does_not_show_has_ended() {
    let directory = temp_directory("reconnected");
    let shim = open_shim(&directory);
    let working = json!({"delivery": "observed", "phase": "working"});
    shim.driver.script(std::iter::repeat_n(working, 10_000));
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let started = request(
        &mut client,
        2,
        "turn/start",
        json!({ "threadId": thread_id, "input": [{ "type": "text", "text": "long", "text_elements": [] }] }),
    )
    .await;
    drop(client);

    // 다시 붙은 화면은 다른 대화를 보고 있어서 이 대화를 다시 구독하지 않는다.
    let mut reconnected = connect(&shim.upstream).await;
    let listed = request(&mut reconnected, 1, "thread/list", json!({})).await;
    assert_eq!(
        listed["result"]["data"][0]["status"]["type"],
        json!("active")
    );
    request(
        &mut reconnected,
        2,
        "turn/interrupt",
        json!({ "threadId": thread_id, "turnId": started["result"]["turn"]["id"] }),
    )
    .await;
    let ended = next_message(&mut reconnected).await;
    assert_eq!(ended["method"], json!("thread/status/changed"));
    assert_eq!(ended["params"]["threadId"], json!(thread_id));
    assert_eq!(ended["params"]["status"]["type"], json!("idle"));
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_record_after_a_failed_partial_write_is_kept() {
    // 열린 저장소의 쓰기가 줄 중간에서 끊긴 경우이다. 다음 기록은 조각과 섞이지 않고, 다시 열어도 남는다.
    use super::store::{ChatgptShimStore, StoreRecord, ThreadRecord};
    let directory = temp_directory("partial-write");
    let thread = |id: &str| {
        StoreRecord::Thread(ThreadRecord {
            initial_model: None,
            account_binding: None,
            task_scope: None,
            client_request: None,
            goal_account_hash: None,
            id: id.to_string(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".to_string(),
            preview: String::new(),
            conversation_url: None,
            tool_host_recorded: false,
            tool_host: None,
        })
    };
    let mut store = ChatgptShimStore::open(&directory).unwrap();
    store.append(thread("first")).unwrap();
    let path = directory.join("store.jsonl");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(r#"{"record":"thread","id":"bro"#);
    std::fs::write(&path, text).unwrap();
    store.append(thread("second")).unwrap();

    let reopened = ChatgptShimStore::open(&directory).unwrap();
    let ids: Vec<&str> = reopened
        .threads()
        .iter()
        .map(|thread| thread.record.id.as_str())
        .collect();
    assert_eq!(ids, ["first", "second"]);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_restart_observes_the_same_request_id_and_never_sends_again() {
    use super::store::{ChatgptShimStore, ItemRecord, StoreRecord, ThreadRecord, TurnRecord};
    let directory = temp_directory("unfinished-turn");
    let mut store = ChatgptShimStore::open(&directory).unwrap();
    store
        .append(StoreRecord::Thread(ThreadRecord {
            initial_model: None,
            account_binding: None,
            task_scope: None,
            client_request: None,
            goal_account_hash: None,
            id: "thread".to_string(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".to_string(),
            preview: String::new(),
            conversation_url: None,
            tool_host_recorded: false,
            tool_host: None,
        }))
        .unwrap();
    store
        .append(StoreRecord::Turn(TurnRecord {
            client_request: None,
            web_host_id: None,
            stop_host_id: None,
            approval_clicks: Vec::new(),
            id: "turn".to_string(),
            thread_id: "thread".to_string(),
            status: "inProgress".to_string(),
            started_at: chrono::Utc::now().timestamp(),
            completed_at: None,
            duration_ms: None,
            error: None,
            stop_requested: false,
            send_started: false,
            send_observed: false,
            send_started_at_ms: None,
            driver_input: None,
            goal_input_hash: None,
        }))
        .unwrap();
    store
        .append(StoreRecord::Item(ItemRecord {
            thread_id: "thread".to_string(),
            turn_id: "turn".to_string(),
            item: json!({"type": "userMessage", "id": "user", "content": [{"type": "text", "text": "hi", "text_elements": []}]}),
        }))
        .unwrap();
    drop(store);

    let shim = open_shim(&directory);
    shim.driver
        .script([json!({"delivery": "observed", "phase": "working"})]);
    let mut client = connect(&shim.upstream).await;
    let turn = wait_for_turn_end(&mut client, "thread").await;
    assert_eq!(turn["status"], json!("completed"), "{turn}");
    assert_eq!(turn["items"][1]["text"], json!(RECORD_ANSWER));
    assert!(
        shim.driver.submits().is_empty(),
        "a restart never sends again"
    );
    let observed = shim.driver.observed.lock().unwrap().clone();
    assert!(
        !observed.is_empty() && observed.iter().all(|id| id == "turn"),
        "{observed:?}"
    );
    drop(client);
    drop(shim);

    // The answer and the conversation are on disk. Another restart has nothing to resume.
    let shim = open_shim(&directory);
    let mut client = connect(&shim.upstream).await;
    let read = request(
        &mut client,
        1,
        "thread/read",
        json!({"threadId": "thread", "includeTurns": true}),
    )
    .await;
    assert_eq!(
        read["result"]["thread"]["turns"][0]["status"],
        json!("completed")
    );
    assert!(shim.driver.observed.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&directory);
}

/// Reads the thread until its first turn has ended.
async fn wait_for_turn_end(client: &mut Client, thread_id: &str) -> Value {
    for id in 1000..1500 {
        let params = json!({"threadId": thread_id, "includeTurns": true});
        client
            .send(Message::text(
                json!({ "id": id, "method": "thread/read", "params": params }).to_string(),
            ))
            .await
            .unwrap();
        // The status of the thread reaches every connection, so it can come before the response.
        let read = loop {
            let message = next_message(client).await;
            if message["id"] == json!(id) {
                break message;
            }
        };
        let turn = read["result"]["thread"]["turns"][0].clone();
        if turn["status"] != json!("inProgress") {
            return turn;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the turn did not end");
}

#[test]
fn a_line_cut_inside_a_utf8_character_drops_only_that_line() {
    use super::store::{ChatgptShimStore, StoreRecord, ThreadRecord};
    let directory = temp_directory("utf8-cut");
    let mut store = ChatgptShimStore::open(&directory).unwrap();
    store
        .append(StoreRecord::Thread(ThreadRecord {
            initial_model: None,
            account_binding: None,
            task_scope: None,
            client_request: None,
            goal_account_hash: None,
            id: "kept".to_string(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".to_string(),
            preview: "한글".to_string(),
            conversation_url: None,
            tool_host_recorded: false,
            tool_host: None,
        }))
        .unwrap();
    let path = directory.join("store.jsonl");
    let mut bytes = std::fs::read(&path).unwrap();
    let cut = r#"{"record":"thread","id":"cut","preview":"한"#.as_bytes();
    bytes.extend_from_slice(&cut[..cut.len() - 1]);
    std::fs::write(&path, bytes).unwrap();

    let reopened = ChatgptShimStore::open(&directory).unwrap();
    assert_eq!(reopened.threads().len(), 1);
    assert_eq!(reopened.threads()[0].record.preview, "한글");
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn resume_excludes_turns_and_cursor_pages_remain_stable_after_new_turns() {
    let directory = temp_directory("cursor-pages");
    let upstream = open_shim(&directory).upstream;
    let mut client = connect(&upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let mut ids = Vec::new();
    for (id, text) in [(2, "first"), (3, "second"), (4, "third")] {
        let notifications = run_turn(&mut client, id, &thread_id, text).await;
        ids.push(notifications.last().unwrap()["params"]["turn"]["id"].clone());
    }
    let resumed = request(
        &mut client,
        5,
        "thread/resume",
        json!({"threadId": thread_id, "excludeTurns": true}),
    )
    .await;
    assert_schema("ThreadResumeResponse", &resumed["result"]);
    assert_eq!(resumed["result"]["thread"]["turns"], json!([]));
    let page = request(
        &mut client,
        6,
        "thread/turns/list",
        json!({"threadId": thread_id, "limit": 1, "sortDirection": "desc"}),
    )
    .await;
    assert_schema("ThreadTurnsListResponse", &page["result"]);
    assert_eq!(page["result"]["data"][0]["id"], ids[2]);
    let cursor = page["result"]["nextCursor"].clone();
    run_turn(&mut client, 7, &thread_id, "newer").await;
    let next = request(
        &mut client,
        8,
        "thread/turns/list",
        json!({"threadId": thread_id, "limit": 2, "sortDirection": "desc", "cursor": cursor}),
    )
    .await;
    assert_eq!(next["result"]["data"][0]["id"], ids[1]);
    assert_eq!(next["result"]["data"][1]["id"], ids[0]);
    assert_eq!(next["result"]["nextCursor"], Value::Null);
    let items = request(
        &mut client,
        9,
        "thread/items/list",
        json!({"threadId": thread_id, "turnId": ids[0], "limit": 1}),
    )
    .await;
    assert_schema("ThreadItemsListResponse", &items["result"]);
    assert_eq!(items["result"]["data"][0]["type"], json!("userMessage"));
    let next_item = request(
        &mut client, 10, "thread/items/list",
        json!({"threadId": thread_id, "turnId": ids[0], "limit": 1, "cursor": items["result"]["nextCursor"]}),
    ).await;
    assert_eq!(
        next_item["result"]["data"][0]["type"],
        json!("agentMessage")
    );
    assert_eq!(next_item["result"]["nextCursor"], Value::Null);
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn store_failures_end_the_turn_before_any_send() {
    use super::host::ChatgptShimState;
    for (name, writes, expected_status, sends) in
        [("item", 1, "failed", 0), ("preview", 2, "inProgress", 1)]
    {
        let directory = temp_directory(name);
        let mut state = ChatgptShimState::open(&directory).unwrap();
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let connection = state.connect(sender);
        let mut call = |state: &mut ChatgptShimState, id: u64, method: &str, params: Value| {
            let started = state.handle_text(
                connection,
                &json!({"id": id, "method": method, "params": params}).to_string(),
            );
            let mut messages = Vec::new();
            while let Ok(message) = receiver.try_recv() {
                messages.push(serde_json::from_str::<Value>(&message).unwrap());
            }
            (messages, started.len())
        };
        let (thread, _) = call(&mut state, 1, "thread/start", json!({}));
        let thread_id = thread[0]["result"]["thread"]["id"].clone();
        state.fail_append_after(writes);
        let (messages, started) = call(
            &mut state,
            2,
            "turn/start",
            json!({
                "threadId": thread_id, "input": [{"type":"text","text":"hello","text_elements":[]}]
            }),
        );
        assert_eq!(
            messages[0]["result"]["turn"]["status"],
            json!("inProgress"),
            "{name}"
        );
        assert_eq!(started, sends, "{name}");
        let (read, _) = call(
            &mut state,
            3,
            "thread/read",
            json!({"threadId": thread_id, "includeTurns": true}),
        );
        assert_eq!(
            read[0]["result"]["thread"]["turns"][0]["status"],
            json!(expected_status),
            "{name}"
        );
        if name == "item" {
            let completed: Vec<_> = messages
                .iter()
                .filter(|m| m["method"] == "turn/completed")
                .collect();
            assert_eq!(completed.len(), 1);
            assert_notification_schema(completed[0]);
            assert!(!messages.iter().any(|m| m["method"] == "item/started"));
        }
        let _ = std::fs::remove_dir_all(&directory);
    }
}

#[tokio::test]
async fn a_second_turn_continues_the_conversation_only_when_the_account_matches() {
    let directory = temp_directory("continue");
    let shim = open_shim(&directory);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    turn_end(&mut client, 2, &thread_id, "first").await;
    let second = turn_end(&mut client, 3, &thread_id, "second").await;
    assert_eq!(second["status"], json!("completed"));
    let submits = shim.driver.submits();
    assert_eq!(
        submits[1].2,
        json!({"mode": "continue", "chatUrl": CHAT_URL})
    );

    shim.driver.status.lock().unwrap().account_match = AccountMatch::Mismatch;
    let refused = turn_end(&mut client, 4, &thread_id, "third").await;
    assert_eq!(refused["status"], json!("failed"));
    let error = refused["error"]["message"].as_str().unwrap();
    assert!(
        error.contains("another account") && error.contains("Nothing was sent"),
        "{error}"
    );
    assert_eq!(
        shim.driver.submits().len(),
        2,
        "a mismatched account never sends"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn without_a_local_connection_the_turn_fails_with_a_clear_reason() {
    let directory = temp_directory("not-connected");
    let driver = FakeDriver::new();
    *driver.status.lock().unwrap() = ChatBackendStatus::unavailable(NOT_CONNECTED);
    let shim = open_shim_with(&directory, driver);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn = turn_end(&mut client, 2, &thread_id, "hello").await;
    assert_eq!(turn["status"], json!("failed"));
    let error = turn["error"]["message"].as_str().unwrap();
    assert!(error.contains("no local Desktop connection"), "{error}");
    assert!(shim.driver.submits().is_empty());
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn page_failures_and_limits_end_the_turn_failed_with_the_reason() {
    let directory = temp_directory("failure");
    let shim = open_shim(&directory);
    shim.driver.script([
        json!({"delivery": "accepted", "phase": "working"}),
        json!({"delivery": "observed", "phase": "failed", "reason": "usage_limit_exceeded", "retryAt": 1_800_000_000_000_i64}),
    ]);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn = turn_end(&mut client, 2, &thread_id, "hello").await;
    assert_eq!(turn["status"], json!("failed"));
    let error = turn["error"]["message"].as_str().unwrap();
    assert!(
        error.contains("usage_limit_exceeded") && error.contains("retry after 2027-01-15"),
        "{error}"
    );
    assert_eq!(turn["items"].as_array().unwrap().len(), 1, "no answer item");
    assert!(shim.chats.reads.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn interrupt_and_thread_stop_send_the_driver_stop() {
    let directory = temp_directory("stop");
    let shim = open_shim(&directory);
    let working = json!({"delivery": "observed", "phase": "working"});
    shim.driver
        .script(std::iter::repeat_n(working.clone(), 10_000));
    let mut client = connect(&shim.upstream).await;
    for (id, method) in [(2, "turn/interrupt"), (4, "thread/stop")] {
        let thread_id = start_thread(&mut client, id + 1000).await;
        let started = request(
            &mut client,
            id,
            "turn/start",
            json!({ "threadId": thread_id, "input": [{ "type": "text", "text": "long", "text_elements": [] }] }),
        )
        .await;
        let turn_id = started["result"]["turn"]["id"].clone();
        for expected in [
            "thread/status/changed",
            "turn/started",
            "item/started",
            "item/completed",
        ] {
            assert_eq!(next_message(&mut client).await["method"], json!(expected));
        }
        let read = request(
            &mut client,
            id + 200,
            "thread/read",
            json!({"threadId": thread_id}),
        )
        .await;
        assert_eq!(
            read["result"]["thread"]["status"],
            json!({"type": "active", "activeFlags": []}),
            "a running turn shows in reads"
        );
        let busy = request(
            &mut client,
            id + 100,
            "turn/start",
            json!({ "threadId": thread_id, "input": [{ "type": "text", "text": "again", "text_elements": [] }] }),
        )
        .await;
        assert_eq!(busy["error"]["code"], json!(-32602), "one turn at a time");
        let stopped = request(
            &mut client,
            id + 1,
            method,
            json!({"threadId": thread_id, "turnId": turn_id}),
        )
        .await;
        assert_eq!(stopped["result"], json!({}));
        let ended = loop {
            let message = next_message(&mut client).await;
            if message["method"] == json!("turn/completed") {
                assert_status_after(&mut client, &message).await;
                break message["params"]["turn"].clone();
            }
        };
        assert_eq!(ended["status"], json!("interrupted"), "{method}");
        assert_eq!(ended["id"], turn_id);
    }
    assert_eq!(shim.driver.stops.lock().unwrap().len(), 2);
    assert_eq!(shim.driver.submits().len(), 2);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn stale_later_or_truncated_records_fall_back_to_the_exact_driver_result() {
    for kind in ["stale", "later", "truncated"] {
        let directory = temp_directory(kind);
        let shim = open_shim(&directory);
        let mut record = ChatRecord {
            id: CHAT_URL.rsplit('/').next().unwrap().into(),
            title: "t".into(),
            messages: vec![
                record_message("user", &format!("{MARKER}\n\nhello")),
                record_message("assistant", "not the exact result"),
            ],
            truncated: kind == "truncated",
        };
        if kind == "stale" {
            record.messages[0].text = "previous turn".into();
        }
        if kind == "later" {
            record.messages.extend([
                record_message("user", "external turn"),
                record_message("assistant", "external answer"),
            ]);
        }
        *shim.chats.override_record.lock().unwrap() = Some(record);
        let mut client = connect(&shim.upstream).await;
        let thread_id = start_thread(&mut client, 1).await;
        let turn = turn_end(&mut client, 2, &thread_id, "hello").await;
        assert_eq!(turn["status"], "completed");
        assert_eq!(turn["items"][1]["text"], DOM_ANSWER);
        assert_eq!(turn["items"][1]["akraAnswerSource"], "dom");
        assert_eq!(shim.chats.reads.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&directory);
    }
}

#[tokio::test]
async fn only_visible_record_recap_is_stored_before_the_answer() {
    let directory = temp_directory("reasoning");
    let shim = open_shim(&directory);
    let thoughts = ChatRecordMessage {
        kind: ChatContentKind::Thoughts,
        text: String::new(),
        thoughts: vec![ChatThought {
            summary: "Planning".into(),
            content: "Describe the shape.".into(),
        }],
        end_turn: Some(false),
        ..record_message("assistant", "thoughts")
    };
    let recap = ChatRecordMessage {
        kind: ChatContentKind::ReasoningRecap,
        recipient: Some("all".into()),
        end_turn: Some(false),
        ..record_message("assistant", "Thought for 4 seconds")
    };
    *shim.chats.override_record.lock().unwrap() = Some(ChatRecord {
        id: CHAT_URL.rsplit('/').next().unwrap().into(),
        title: "t".into(),
        messages: vec![
            record_message("user", &format!("{MARKER}\n\nhello")),
            thoughts,
            recap,
            record_message("assistant", RECORD_ANSWER),
        ],
        truncated: false,
    });
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    // `run_turn` checks every notification against the v2 schema.
    let notifications = run_turn(&mut client, 2, &thread_id, "hello").await;
    let completed: Vec<&str> = notifications
        .iter()
        .filter(|notification| notification["method"] == "item/completed")
        .map(|notification| notification["params"]["item"]["type"].as_str().unwrap())
        .collect();
    assert_eq!(completed, ["userMessage", "reasoning", "agentMessage"]);
    let read = request(
        &mut client,
        3,
        "thread/read",
        json!({ "threadId": thread_id, "includeTurns": true }),
    )
    .await;
    assert_schema("ThreadReadResponse", &read["result"]);
    let items = &read["result"]["thread"]["turns"][0]["items"];
    assert_eq!(items.as_array().unwrap().len(), 3);
    assert_eq!(items[1]["summary"], json!(["Thought for 4 seconds"]));
    assert_eq!(items[2]["text"], RECORD_ANSWER);
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn replay_of_persisted_recap_does_not_emit_a_second_lifecycle() {
    use super::host::ChatgptShimState;
    let directory = temp_directory("recap-replay");
    let mut state = ChatgptShimState::open(&directory).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.connect(tx);
    state.handle_text(
        connection,
        &json!({"jsonrpc":"2.0","id":1,"method":"thread/start","params":{}}).to_string(),
    );
    let reply: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    let thread_id = reply["result"]["thread"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pending = state.handle_text(connection, &json!({"jsonrpc":"2.0","id":2,"method":"turn/start","params":{"threadId":thread_id,"input":[{"type":"text","text":"hello","text_elements":[]}]}}).to_string()).pop().unwrap();
    let recap = super::wire::reasoning("stable-recap", &["Thought for 4 seconds".into()]);
    state
        .add_item(&thread_id, &pending.turn_id, &recap)
        .unwrap();
    drop(state);
    let mut state = ChatgptShimState::open(&directory).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.connect(tx);
    state.handle_text(
        connection,
        &json!({"jsonrpc":"2.0","id":3,"method":"thread/resume","params":{"threadId":thread_id}})
            .to_string(),
    );
    let reply: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(reply["result"]["thread"]["turns"][0]["items"][1], recap);
    while rx.try_recv().is_ok() {}
    state
        .add_item(&thread_id, &pending.turn_id, &recap)
        .unwrap();
    assert!(
        rx.try_recv().is_err(),
        "persisted recap must not announce again"
    );
    drop(state);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn interrupt_during_record_read_never_publishes_the_answer() {
    let directory = temp_directory("interrupt-record");
    let shim = open_shim(&directory);
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    *shim.chats.read_gate.lock().unwrap() = Some((entered_tx, release_rx));
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let started = request(
        &mut client,
        2,
        "turn/start",
        json!({"threadId":thread_id,"input":[{"type":"text","text":"hello","text_elements":[]}]}),
    )
    .await;
    let turn_id = started["result"]["turn"]["id"].clone();
    for _ in 0..4 {
        next_message(&mut client).await;
    }
    tokio::time::timeout(Duration::from_secs(5), entered_rx)
        .await
        .unwrap()
        .unwrap();
    let stopped = request(
        &mut client,
        3,
        "turn/interrupt",
        json!({"threadId":thread_id,"turnId":turn_id}),
    )
    .await;
    assert_eq!(stopped["result"], json!({}));
    let _ = release_tx.send(());
    let ended = loop {
        let event = next_message(&mut client).await;
        assert_ne!(event["params"]["item"]["type"], "agentMessage");
        if event["method"] == "turn/completed" {
            break event["params"]["turn"].clone();
        }
    };
    assert_eq!(ended["status"], "interrupted");
    assert_eq!(ended["items"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_limited_record_read_stores_the_dom_answer_and_marks_it() {
    let directory = temp_directory("record-429");
    let shim = open_shim(&directory);
    *shim.chats.limited.lock().unwrap() = true;
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn = turn_end(&mut client, 2, &thread_id, "hello").await;
    assert_eq!(turn["status"], json!("completed"));
    let answer = &turn["items"][1];
    assert_eq!(answer["text"], json!(DOM_ANSWER));
    assert_eq!(answer["akraAnswerSource"], json!("dom"));
    assert!(
        answer["akraRecordError"]
            .as_str()
            .unwrap()
            .contains("limited"),
        "{answer}"
    );
    assert_schema("ThreadItem", answer);
    assert_eq!(
        shim.chats.reads.lock().unwrap().len(),
        1,
        "the record is read once, not retried"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn an_unconfirmed_send_is_observed_and_never_sent_again() {
    let directory = temp_directory("unconfirmed");
    let driver = FakeDriver::new();
    *driver.submit_fails.lock().unwrap() = true;
    driver.script([
        json!({"delivery": "uncertain", "phase": "unreachable"}),
        json!({"delivery": "observed", "phase": "working"}),
    ]);
    let shim = open_shim_with(&directory, driver);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn = turn_end(&mut client, 2, &thread_id, "hello").await;
    assert_eq!(turn["status"], json!("completed"));
    assert_eq!(shim.driver.submits().len(), 1, "no second send");
    let turn_id = turn["id"].as_str().unwrap();
    assert!(
        shim.driver
            .observed
            .lock()
            .unwrap()
            .iter()
            .all(|id| id == turn_id)
    );

    // A send the Desktop driver lost is not sent again either.
    *shim.driver.submit_fails.lock().unwrap() = false;
    shim.driver.script([
        json!({"delivery": "uncertain", "phase": "unreachable", "reason": "chat_job_missing"}),
    ]);
    let lost = turn_end(&mut client, 3, &thread_id, "again").await;
    assert_eq!(lost["status"], json!("failed"));
    assert!(
        lost["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not sent again")
    );
    assert_eq!(shim.driver.submits().len(), 2);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_send_the_page_did_not_click_ends_failed_without_waiting() {
    let directory = temp_directory("not-clicked");
    let shim = open_shim(&directory);
    // What the driver reports when the composer took the draft but no send button was found.
    shim.driver.script([
        json!({"delivery": "not_sent", "phase": "unknown", "recovery": "none", "resumes": 0}),
    ]);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let turn = turn_end(&mut client, 2, &thread_id, "hello").await;
    assert_eq!(turn["status"], json!("failed"));
    assert!(
        turn["error"]["message"]
            .as_str()
            .unwrap()
            .contains("did not send"),
        "{turn}"
    );
    assert_eq!(shim.driver.submits().len(), 1);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn refused_legacy_default_retries_the_same_model_and_effort() {
    let directory = temp_directory("legacy-retry");
    let shim = open_shim(&directory);
    shim.driver.script([json!({
        "delivery": "not_sent", "phase": "unknown", "reason": "chat_model_unconfirmed",
        "recovery": "none", "resumes": 0
    })]);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    assert_eq!(
        turn_end(&mut client, 2, &thread_id, "first").await["status"],
        "failed"
    );
    assert_eq!(
        super::lock(&shim.upstream.state).model_fallback(&thread_id),
        None
    );
    assert_eq!(
        turn_end(&mut client, 3, &thread_id, "retry").await["status"],
        "completed"
    );
    assert_eq!(
        shim.driver.model_choices.lock().unwrap().as_slice(),
        vec![(Some("legacy:gpt-6".into()), Some(2)); 2]
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_refused_model_choice_falls_back_to_the_page_model_on_the_next_turn() {
    let directory = temp_directory("model-fallback");
    let shim = open_shim(&directory);
    // A plan without the model picker: the page cannot apply High thinking and sends nothing.
    shim.driver.script([json!({
        "delivery": "not_sent", "phase": "unknown", "reason": "chat_model_unconfirmed",
        "recovery": "none", "resumes": 0
    })]);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let params = json!({
        "threadId": thread_id, "model": "chatgpt-thinking",
        "input": [{ "type": "text", "text": "first", "text_elements": [] }]
    });
    request(&mut client, 2, "turn/start", params).await;
    let refused = loop {
        let event = next_frame(&mut client).await;
        if event["method"] == json!("turn/completed") {
            assert_status_after(&mut client, &event).await;
            break event["params"]["turn"].clone();
        }
    };
    assert_eq!(refused["status"], json!("failed"));
    {
        let state = super::lock(&shim.upstream.state);
        assert_eq!(
            state.model_fallback(&thread_id).as_deref(),
            Some("chatgpt-poc · chatgpt-page")
        );
    }
    let sent = turn_end(&mut client, 3, &thread_id, "again").await;
    assert_eq!(sent["status"], json!("completed"), "{sent}");
    // An explicit choice leaves the page model again.
    let params = json!({
        "threadId": thread_id, "model": "chatgpt-thinking",
        "input": [{ "type": "text", "text": "chosen", "text_elements": [] }]
    });
    let started = request(&mut client, 4, "turn/start", params).await;
    assert_eq!(started["result"]["turn"]["status"], json!("inProgress"));
    loop {
        let event = next_frame(&mut client).await;
        if event["method"] == json!("turn/completed") {
            assert_status_after(&mut client, &event).await;
            break;
        }
    }
    assert_eq!(
        shim.driver.model_choices.lock().unwrap().as_slice(),
        &[
            (Some("position:1".into()), Some(2)),
            (None, None),
            (Some("position:1".into()), Some(2)),
        ]
    );
    let resumed = request(
        &mut client,
        5,
        "thread/resume",
        json!({ "threadId": thread_id, "excludeTurns": true }),
    )
    .await;
    assert_eq!(resumed["result"]["model"], json!("chatgpt-thinking"));
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn mapping_write_failure_blocks_followup_even_after_restart() {
    let directory = temp_directory("mapping-write-failure");
    let shim = open_shim(&directory);
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    // Start record, user item, preview, send intent succeed; the mapping append fails.
    super::lock(&shim.upstream.state).fail_append_after(4);
    let ended = turn_end(&mut client, 2, &thread_id, "first").await;
    assert_eq!(ended["status"], "failed");
    assert!(
        ended["error"]["message"]
            .as_str()
            .unwrap()
            .contains("conversation mapping")
    );
    assert_eq!(ended["items"].as_array().unwrap().len(), 1);
    assert_eq!(shim.driver.submits().len(), 1);
    drop(client);
    drop(shim);
    let reopened = open_shim(&directory);
    let mut client = connect(&reopened.upstream).await;
    let refused = request(
        &mut client,
        3,
        "turn/start",
        json!({"threadId":thread_id,"input":[{"type":"text","text":"next","text_elements":[]}]}),
    )
    .await;
    assert_eq!(refused["error"]["code"], -32602);
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no durable conversation mapping")
    );
    assert!(reopened.driver.submits().is_empty());
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn unconfirmed_stop_keeps_its_error_and_never_publishes_answer() {
    let directory = temp_directory("stop-unconfirmed");
    let shim = open_shim(&directory);
    *shim.driver.stop_fails.lock().unwrap() = true;
    shim.driver.script(std::iter::repeat_n(
        json!({"delivery":"observed","phase":"working","conversationUrl":CHAT_URL}),
        100,
    ));
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let started = request(
        &mut client,
        2,
        "turn/start",
        json!({"threadId":thread_id,"input":[{"type":"text","text":"hello","text_elements":[]}]}),
    )
    .await;
    for _ in 0..4 {
        next_message(&mut client).await;
    }
    let stopped = request(
        &mut client,
        3,
        "turn/interrupt",
        json!({"threadId":thread_id,"turnId":started["result"]["turn"]["id"]}),
    )
    .await;
    assert_eq!(stopped["result"], json!({}));
    let ended = loop {
        let event = next_message(&mut client).await;
        if event["method"] == "turn/completed" {
            break event["params"]["turn"].clone();
        }
    };
    assert_eq!(ended["status"], "interrupted");
    assert!(
        ended["error"]["message"]
            .as_str()
            .unwrap()
            .contains("did not confirm the stop")
    );
    assert_eq!(ended["items"].as_array().unwrap().len(), 1);
    assert_eq!(shim.driver.stops.lock().unwrap().len(), 5);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn tunnel_observation_binds_once_and_annotates_matching_requests_as_advisory() {
    use crate::application::port::outbound::chat_page_driver_port::ChatPageConnector;
    use crate::application::port::outbound::chats_port::ChatToolCall;
    let directory = temp_directory("observation");
    let observed = directory.join("observation-v1");
    std::fs::create_dir_all(&observed).unwrap();
    std::fs::write(observed.join("active.lock"), "").unwrap();
    let connector = ChatPageConnector {
        name: "Akra Tunnel".into(),
        app_id: "connector_tunnel".into(),
    };
    let source = super::ChatgptToolSource {
        tool_hosts: vec![super::tools::ChatgptToolHost {
            id: "default".into(),
            name: connector.name.clone(),
            app_id: connector.app_id.clone(),
            label: "Windows".into(),
            location: "local".into(),
            observation_directory: Some(observed.clone()),
        }],
        default_tool_host: Some("default".into()),
        connector: Some(connector),
        observation_directory: Some(observed.clone()),
    };
    let shim = open_shim_links(&directory, FakeDriver::new(), |links| {
        links.tools = Some(source)
    });
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;

    // First turn: no receipt yet, so a presenter permit is written and the message asks for akra_bind.
    turn_end(&mut client, 2, &thread_id, "first").await;
    let sent = &shim.driver.submits()[0].1;
    assert!(
        sent.starts_with("first\n\nAkra: before any other tool, call `akra_bind`"),
        "{sent}"
    );
    assert!(sent.contains(&format!("threadId `{thread_id}`")));
    let permit: Value = serde_json::from_str(
        &std::fs::read_to_string(observed.join(format!("permit-{thread_id}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(permit["sessionBinding"], "presenter");

    // The Tunnel bound the session and observed one call (times are after the second turn's start).
    let line = |seq: u64, event: &str, extra: Value| {
        let mut value = json!({
            "schemaVersion": 1, "trust": "localAdvisory", "threadId": thread_id,
            "mcpSessionFingerprint": "f", "expiresAt": 0, "seq": seq,
            "time": "2099-01-01T00:00:00Z", "event": event,
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        value.to_string()
    };
    std::fs::write(
        observed.join(format!("thread-{thread_id}.jsonl")),
        [
            line(1, "bound", json!({ "sessionBinding": "presenter" })),
            line(
                2,
                "tool.response",
                json!({
                    "traceId": "t", "tool": "exec_command", "durationMs": 3200,
                    "result": { "outcome": "process_failed", "exitCode": 2 },
                }),
            ),
        ]
        .join("\n"),
    )
    .unwrap();
    let call = |path: &str| ChatRecordMessage {
        tool_call: Some(ChatToolCall {
            recipient: "api_tool.call_tool".into(),
            input: String::new(),
            path: Some(path.to_string()),
            arguments: Some(json!({})),
        }),
        end_turn: Some(false),
        ..record_message("assistant", path)
    };
    let answer = |id: &str| record_message("tool", &format!("answer {id}"));
    *shim.chats.override_record.lock().unwrap() = Some(ChatRecord {
        id: CHAT_URL.rsplit('/').next().unwrap().into(),
        title: "t".into(),
        messages: vec![
            record_message("user", &format!("{MARKER}\n\nsecond")),
            call("connector_tunnel/akra_bind"),
            answer("bind"),
            // Another connector's call is not in the Tunnel receipt and must not block matching.
            call("connector_other/search"),
            answer("search"),
            call("connector_tunnel/exec_command"),
            // A message between a call and its answer does not hide the answer.
            record_message("assistant", "between"),
            answer("exec"),
            // ChatGPT blocked this call (2026-12-07): no tool answer, so the Tunnel never saw it.
            // It must not cost the executed call its result.
            call("connector_tunnel/link/exec_command"),
            record_message("assistant", RECORD_ANSWER),
        ],
        truncated: false,
    });

    // Second turn: the receipt exists, so no new binding; the request gets the advisory result.
    turn_end(&mut client, 3, &thread_id, "second").await;
    assert_eq!(shim.driver.submits()[1].1, "second");
    let read = request(
        &mut client,
        4,
        "thread/read",
        json!({ "threadId": thread_id, "includeTurns": true }),
    )
    .await;
    assert_schema("ThreadReadResponse", &read["result"]);
    let items = read["result"]["thread"]["turns"][1]["items"]
        .as_array()
        .unwrap()
        .clone();
    let tool = |name: &str| {
        items
            .iter()
            .find(|item| item["tool"] == name)
            .unwrap()
            .clone()
    };
    let blocked = items
        .iter()
        .rfind(|item| item["tool"] == "exec_command")
        .unwrap();
    assert_eq!(blocked["akraRecordAnswered"], false);
    assert!(blocked.get("akraObservation").is_none());
    assert!(
        blocked["akraNotice"]
            .as_str()
            .unwrap()
            .contains("has no tool response")
    );
    assert_eq!(blocked["akraNoticeText"][0]["code"], "tool_unanswered");
    assert!(tool("akra_bind").get("akraObservation").is_none());
    assert!(tool("search").get("akraObservation").is_none());
    let exec = tool("exec_command");
    assert_eq!(exec["akraExecution"], "chatgptExecutionUnverified");
    assert_eq!(
        exec["akraObservation"],
        json!({ "trust": "localAdvisory", "outcome": "process_failed", "durationMs": 3200, "exitCode": 2 })
    );
    let _ = std::fs::remove_dir_all(&directory);
}

/// A goal turn that a Gateway left in progress.
fn store_goal_turn(directory: &std::path::Path, account: &str, stop: bool, sent: bool) {
    use super::store::{ChatgptShimStore, StoreRecord, ThreadRecord, TurnRecord};
    use sha2::{Digest, Sha256};

    let mut store = ChatgptShimStore::open(directory).unwrap();
    store
        .append(StoreRecord::Thread(ThreadRecord {
            initial_model: None,
            account_binding: None,
            task_scope: None,
            client_request: None,
            goal_account_hash: Some(format!("{:x}", Sha256::digest(account.as_bytes()))),
            id: "thread".into(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".into(),
            preview: String::new(),
            conversation_url: Some(CHAT_URL.into()),
            tool_host_recorded: true,
            tool_host: None,
        }))
        .unwrap();
    store
        .append(StoreRecord::Turn(TurnRecord {
            client_request: None,
            web_host_id: None,
            stop_host_id: None,
            approval_clicks: Vec::new(),
            id: "goal-prior".into(),
            thread_id: "thread".into(),
            status: "inProgress".into(),
            started_at: chrono::Utc::now().timestamp(),
            completed_at: None,
            duration_ms: None,
            error: None,
            stop_requested: stop,
            send_started: sent,
            send_observed: false,
            send_started_at_ms: None,
            driver_input: None,
            goal_input_hash: None,
        }))
        .unwrap();
}

/// Runs the stored goal turn and gives its result.
async fn run_goal_turn(shim: &Shim) -> crate::domain::goal::Outcome {
    let state = shim.upstream.state.clone();
    let turn = state.lock().unwrap().unfinished_turns().pop().unwrap();
    super::turn::run(state.clone(), shim.upstream.links.clone(), turn).await;
    state
        .lock()
        .unwrap()
        .sample("thread", "goal-prior", 0)
        .state
}

#[tokio::test]
async fn an_account_check_without_an_answer_neither_drops_a_goal_answer_nor_its_stop() {
    use crate::domain::delegation::AccountMatch::{Match, Unknown};
    use crate::domain::goal::Outcome;

    let root = temp_directory("goal-slow-account");
    let complete = Outcome::Complete {
        answer: RECORD_ANSWER.into(),
        exact: true,
    };
    // The first check of a restarted turn comes before the page is observed.
    for (case, checks, result_failures, stop, expected, stops) in [
        ("before", vec![Unknown], 0, false, complete.clone(), 0),
        (
            "answer",
            vec![Match, Unknown],
            0,
            false,
            complete.clone(),
            0,
        ),
        ("result", vec![], 4, false, complete, 0),
        ("no result", vec![], 5, false, Outcome::Failed, 0),
        (
            "past the deadline",
            vec![Match, Unknown],
            0,
            false,
            Outcome::Failed,
            0,
        ),
        // The page is asked to stop, because a restart cannot prove the age of a card.
        ("card", vec![Match, Unknown], 0, false, Outcome::Failed, 1),
        ("stop", vec![Unknown], 0, true, Outcome::Stopped, 1),
        (
            "no stop",
            vec![Unknown; 5],
            0,
            true,
            Outcome::StopUnknown,
            0,
        ),
    ] {
        let directory = root.join(case);
        store_goal_turn(&directory, "account-1", stop, true);
        let shim = open_shim_links(&directory, FakeDriver::new(), |links| {
            if case == "past the deadline" {
                links.goal_deadline = Duration::ZERO;
            }
        });
        shim.driver.account_checks.lock().unwrap().extend(checks);
        *shim.driver.result_failures.lock().unwrap() = result_failures;
        if case == "card" {
            *shim.driver.card.lock().unwrap() =
                Some(json!({"id": "card", "app": "Akra Tunnel", "tool": "task_submit"}));
        }
        assert_eq!(run_goal_turn(&shim).await, expected, "{case}");
        assert_eq!(shim.driver.stops.lock().unwrap().len(), stops, "{case}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_late_stop_ends_a_restarted_goal_turn_with_a_stored_answer() {
    use super::store::{ChatgptShimStore, ItemRecord, StoreRecord};

    let directory = temp_directory("goal-late-stop");
    store_goal_turn(&directory, "account-1", false, true);
    ChatgptShimStore::open(&directory)
        .unwrap()
        .append(StoreRecord::Item(ItemRecord {
            thread_id: "thread".into(),
            turn_id: "goal-prior".into(),
            item: json!({"type": "agentMessage", "id": "answer", "text": "done"}),
        }))
        .unwrap();
    let shim = open_shim(&directory);
    shim.driver.status.lock().unwrap().account_match =
        crate::domain::delegation::AccountMatch::Unknown;
    let state = shim.upstream.state.clone();
    let stop = async {
        while *shim.driver.identity_queries.lock().unwrap() < 4 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        state.lock().unwrap().stop("thread", "goal-prior").unwrap();
    };
    let (outcome, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(run_goal_turn(&shim), stop)
    })
    .await
    .unwrap();
    assert_eq!(outcome, crate::domain::goal::Outcome::StopUnknown);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn an_open_goal_card_keeps_its_time_limit_while_the_account_is_unknown() {
    let directory = temp_directory("goal-card-unknown");
    let shim = open_shim_links(&directory, FakeDriver::new(), |links| {
        links.approval_window = Duration::from_millis(300);
    });
    let mut client = connect(&shim.upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    *shim.driver.card.lock().unwrap() =
        Some(json!({"id": "card", "app": "Akra Tunnel", "tool": "task_submit"}));
    let state = shim.upstream.state.clone();
    let turn = {
        let mut state = state.lock().unwrap();
        state
            .submit(&thread_id, "goal-card", "step", false)
            .unwrap();
        state.take_started().pop().unwrap()
    };
    let lose_account = async {
        while state.lock().unwrap().pending_approval(&thread_id).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        shim.driver.status.lock().unwrap().account_match =
            crate::domain::delegation::AccountMatch::Unknown;
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            super::turn::run(state.clone(), shim.upstream.links.clone(), turn),
            lose_account
        )
    })
    .await
    .unwrap();
    assert_eq!(shim.driver.stops.lock().unwrap().len(), 1);
    assert!(shim.driver.approvals.lock().unwrap().is_empty());
    let sample = state.lock().unwrap().sample(&thread_id, "goal-card", 0);
    assert_eq!(sample.state, crate::domain::goal::Outcome::Failed);
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn plan40_restart_does_not_apply_a_new_account_to_the_prior_attempt() {
    use crate::domain::goal::{GoalConflict, Outcome};

    let root = temp_directory("plan40-restart-binding");
    for (case, stop, sent, expected) in [
        (
            "changed",
            false,
            true,
            Outcome::Conflict(GoalConflict::Account),
        ),
        ("stop", true, true, Outcome::StopUnknown),
        ("unsent", false, false, Outcome::NotSent),
        ("same-account-unsent", false, false, Outcome::NotSent),
        ("missing", false, true, Outcome::DriverMissing),
        (
            "other-room",
            false,
            true,
            Outcome::Conflict(GoalConflict::Conversation),
        ),
    ] {
        let directory = root.join(case);
        let original = if matches!(case, "missing" | "same-account-unsent" | "other-room") {
            "account-1"
        } else {
            "other-account"
        };
        store_goal_turn(&directory, original, stop, sent);
        let shim = open_shim(&directory);
        match case {
            "missing" => shim.driver.script([
                json!({"delivery":"uncertain","phase":"unreachable","reason":"chat_job_missing"}),
            ]),
            "other-room" => shim.driver.script([
                json!({"delivery":"observed","phase":"working","conversationUrl":"https://chatgpt.com/c/00000000-0000-0000-0000-0000000000c2"}),
            ]),
            _ => {}
        }
        let state = shim.upstream.state.clone();
        let turn = state.lock().unwrap().unfinished_turns().pop().unwrap();
        super::turn::run(state.clone(), shim.upstream.links.clone(), turn).await;
        if !sent {
            assert_eq!(*shim.driver.identity_queries.lock().unwrap(), 0, "{case}");
        }
        assert!(shim.driver.submits().is_empty() && shim.driver.stops.lock().unwrap().is_empty());
        assert!(shim.chats.reads.lock().unwrap().is_empty());
        assert_eq!(
            shim.driver.observed.lock().unwrap().len(),
            usize::from(matches!(case, "missing" | "other-room"))
        );
        for _ in 0..2 {
            assert_eq!(
                state
                    .lock()
                    .unwrap()
                    .sample("thread", "goal-prior", 0)
                    .state,
                expected,
                "{case}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}
