//! shim host 의 통합 시험이다. Gateway 와 같은 방법(`open_session` 위 WebSocket client 핸드셰이크)으로 붙는다.
//! 모델 턴과 네트워크가 없다. 응답과 알림은 Codex v2 스키마로 검사한다.

use std::path::PathBuf;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::ChatgptShimGatewayUpstream;
use super::host::FAKE_AGENT_TEXT;
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamStream,
};

type Client = WebSocketStream<Box<dyn GatewayUpstreamStream>>;

fn temp_directory(name: &str) -> PathBuf {
    let directory = crate::test_utils::platform_safe_temp_dir()
        .join(format!("akra-chatgpt-shim-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    directory
}

async fn connect(upstream: &ChatgptShimGatewayUpstream) -> Client {
    let stream = upstream.open_session().expect("open session");
    let (client, _) = tokio_tungstenite::client_async("ws://localhost/rpc", stream)
        .await
        .expect("the gateway-side handshake must succeed");
    client
}

async fn next_message(client: &mut Client) -> Value {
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

async fn request(client: &mut Client, id: u64, method: &str, params: Value) -> Value {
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
fn schema_errors(definition: &str, value: &Value) -> Vec<String> {
    let root: Value = serde_json::from_str(include_str!(
        "../../../../schema/codex_app_server_protocol.v2.schemas.json"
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

fn assert_schema(definition: &str, value: &Value) {
    let errors = schema_errors(definition, value);
    assert!(
        errors.is_empty(),
        "{definition} violations: {errors:?}\nvalue: {value}"
    );
}

fn assert_notification_schema(notification: &Value) {
    let mut wire = notification.clone();
    wire.as_object_mut().unwrap().remove("jsonrpc");
    assert_schema("ServerNotification", &wire);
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

async fn start_thread(client: &mut Client, id: u64) -> String {
    let started = request(client, id, "thread/start", json!({})).await;
    assert_schema("ThreadStartResponse", &started["result"]);
    let notification = next_message(client).await;
    assert_eq!(notification["method"], json!("thread/started"));
    assert_notification_schema(&notification);
    started["result"]["thread"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// 가짜 턴 하나를 보내고 응답과 알림을 모두 받는다.
async fn run_fake_turn(client: &mut Client, id: u64, thread_id: &str, text: &str) -> Vec<Value> {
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
            return notifications;
        }
    }
}

#[tokio::test]
async fn a_fake_turn_emits_items_and_completes_with_schema_conformant_messages() {
    let directory = temp_directory("turn");
    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
    let mut client = connect(&upstream).await;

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
    assert_eq!(ids, ["chatgpt-thinking", "chatgpt-pro"]);
    assert_eq!(data[0]["isDefault"], json!(true));
    assert_eq!(data[0]["defaultReasoningEffort"], json!("medium"));

    let thread_id = start_thread(&mut client, 3).await;
    let notifications = run_fake_turn(&mut client, 4, &thread_id, "hello").await;
    let methods: Vec<&str> = notifications
        .iter()
        .map(|notification| notification["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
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
    assert_eq!(items[1]["text"], json!(FAKE_AGENT_TEXT));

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
    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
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
    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
    let mut client = connect(&upstream).await;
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

    let params = json!({ "threadId": thread_id, "input": input, "model": "chatgpt-thinking", "effort": "high" });
    assert_schema("TurnStartParams", &params);
    let started = request(&mut client, 6, "turn/start", params).await;
    assert_schema("TurnStartResponse", &started["result"]);
    let store = std::fs::read_to_string(directory.join("store.jsonl")).unwrap();
    let turn: Value = store
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|record| record["record"] == json!("turn"))
        .unwrap();
    assert_eq!(
        turn["driverInput"],
        json!({ "model": "model-switcher-gpt-6-thinking", "effort": 2 })
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn model_choice_survives_other_threads_and_gateway_restart() {
    let directory = temp_directory("thread-model-inheritance");
    let thread_a;
    {
        let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
        let mut client = connect(&upstream).await;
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
            while next_message(&mut client).await["method"] != json!("turn/completed") {}
        }
    }
    {
        let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
        let mut client = connect(&upstream).await;
        let resumed = request(
            &mut client,
            5,
            "thread/resume",
            json!({"threadId":thread_a}),
        )
        .await;
        assert_eq!(resumed["result"]["model"], json!("chatgpt-pro"));
        run_fake_turn(&mut client, 6, &thread_a, "inherited").await;
        let store = std::fs::read_to_string(directory.join("store.jsonl")).unwrap();
        let turn = store
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|record| record["record"] == "turn" && record["threadId"] == thread_a)
            .last()
            .unwrap();
        assert_eq!(
            turn["driverInput"],
            json!({"model":"model-switcher-gpt-6-pro"})
        );
    }
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn threads_survive_a_gateway_restart() {
    let directory = temp_directory("restart");
    let (list_before, read_before) = {
        let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
        let mut client = connect(&upstream).await;
        let thread_id = start_thread(&mut client, 1).await;
        run_fake_turn(&mut client, 2, &thread_id, "first").await;
        run_fake_turn(&mut client, 3, &thread_id, "second").await;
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

    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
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
        let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
        let mut client = connect(&upstream).await;
        start_thread(&mut client, 1).await
    };
    let store = directory.join("store.jsonl");
    let mut text = std::fs::read_to_string(&store).unwrap();
    text.push_str("{\"record\":\"turn\",\"id\":");
    std::fs::write(&store, text).unwrap();

    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
    let mut client = connect(&upstream).await;
    run_fake_turn(&mut client, 1, &thread_id, "after crash").await;
    drop(client);
    drop(upstream);

    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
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
    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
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

    run_fake_turn(&mut writer, 2, &thread_id, "hi").await;
    let first = next_message(&mut watcher).await;
    assert_eq!(first["method"], json!("turn/started"));
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_record_after_a_failed_partial_write_is_kept() {
    // 열린 저장소의 쓰기가 줄 중간에서 끊긴 경우이다. 다음 기록은 조각과 섞이지 않고, 다시 열어도 남는다.
    use super::store::{ChatgptShimStore, StoreRecord, ThreadRecord};
    let directory = temp_directory("partial-write");
    let thread = |id: &str| {
        StoreRecord::Thread(ThreadRecord {
            id: id.to_string(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".to_string(),
            preview: String::new(),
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

#[test]
fn a_turn_left_in_progress_by_the_previous_run_reads_as_interrupted() {
    use super::store::{ChatgptShimStore, StoreRecord, ThreadRecord, TurnRecord};
    let directory = temp_directory("unfinished-turn");
    let mut store = ChatgptShimStore::open(&directory).unwrap();
    store
        .append(StoreRecord::Thread(ThreadRecord {
            id: "thread".to_string(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".to_string(),
            preview: String::new(),
        }))
        .unwrap();
    store
        .append(StoreRecord::Turn(TurnRecord {
            id: "turn".to_string(),
            thread_id: "thread".to_string(),
            status: "inProgress".to_string(),
            started_at: 1,
            completed_at: None,
            duration_ms: None,
            error: None,
            driver_input: None,
        }))
        .unwrap();
    drop(store);

    let reopened = ChatgptShimStore::open(&directory).unwrap();
    assert_eq!(reopened.threads()[0].turns[0].record.status, "interrupted");
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_line_cut_inside_a_utf8_character_drops_only_that_line() {
    use super::store::{ChatgptShimStore, StoreRecord, ThreadRecord};
    let directory = temp_directory("utf8-cut");
    let mut store = ChatgptShimStore::open(&directory).unwrap();
    store
        .append(StoreRecord::Thread(ThreadRecord {
            id: "kept".to_string(),
            created_at: 1,
            updated_at: 1,
            cwd: "/".to_string(),
            preview: "한글".to_string(),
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
    let upstream = ChatgptShimGatewayUpstream::open(&directory).unwrap();
    let mut client = connect(&upstream).await;
    let thread_id = start_thread(&mut client, 1).await;
    let mut ids = Vec::new();
    for (id, text) in [(2, "first"), (3, "second"), (4, "third")] {
        let notifications = run_fake_turn(&mut client, id, &thread_id, text).await;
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
    run_fake_turn(&mut client, 7, &thread_id, "newer").await;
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
fn store_failures_keep_completion_and_read_state_consistent() {
    use super::host::ChatgptShimState;
    for (name, writes, expected_status, restarted_status) in [
        ("item", 1, "failed", "failed"),
        ("finish", 3, "completed", "interrupted"),
        ("preview", 4, "completed", "completed"),
    ] {
        let directory = temp_directory(name);
        let mut state = ChatgptShimState::open(&directory).unwrap();
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let connection = state.connect(sender);
        let mut call = |state: &mut ChatgptShimState, id: u64, method: &str, params: Value| {
            state.handle_text(
                connection,
                &json!({"id": id, "method": method, "params": params}).to_string(),
            );
            let mut messages = Vec::new();
            while let Ok(message) = receiver.try_recv() {
                messages.push(serde_json::from_str::<Value>(&message).unwrap());
            }
            messages
        };
        let thread = call(&mut state, 1, "thread/start", json!({}));
        let thread_id = thread[0]["result"]["thread"]["id"].clone();
        state.fail_append_after(writes);
        let messages = call(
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
        let completion: Vec<_> = messages
            .iter()
            .filter(|message| message["method"] == "turn/completed")
            .collect();
        assert_eq!(completion.len(), 1, "{name}");
        let ended = &completion[0]["params"]["turn"];
        assert_eq!(ended["status"], json!(expected_status), "{name}");
        assert_notification_schema(completion[0]);
        if name == "item" {
            assert!(
                !messages
                    .iter()
                    .any(|message| message["method"] == "item/started")
            );
        }
        let read = call(
            &mut state,
            3,
            "thread/read",
            json!({"threadId": thread_id, "includeTurns": true}),
        );
        assert_eq!(&read[0]["result"]["thread"]["turns"][0], ended, "{name}");
        drop(state);
        let mut reopened = ChatgptShimState::open(&directory).unwrap();
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let connection = reopened.connect(sender);
        reopened.handle_text(connection, &json!({"id":4,"method":"thread/read","params":{"threadId":thread_id,"includeTurns":true}}).to_string());
        let read: Value = serde_json::from_str(&receiver.try_recv().unwrap()).unwrap();
        assert_eq!(
            read["result"]["thread"]["turns"][0]["status"],
            json!(restarted_status),
            "{name}"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
