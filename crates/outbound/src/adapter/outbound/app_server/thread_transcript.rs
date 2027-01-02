//! 스레드 기록에서 글을 읽는다 (plan 22). Gateway 의 upstream app-server 에 세션 하나를 열고
//! `thread/items/list` 를 새 것부터 읽는다. 이미 읽은 아이템을 만나면 멈춘다. 모델을 부르지 않는다.
//!
//! 사람과 AI 의 글, 실행한 명령, MCP 도구 인자만 읽는다. 명령 출력과 도구 결과는 읽지 않는다. 크고, 문서와
//! 무관한 주소가 많기 때문이다. 그림은 받지도 않는다(`deferImages`). 만든 그림 한 장이 몇 MB 라서, 그림이 수십 장인
//! 대화의 한 쪽은 수백 MB 가 된다. 이 인자는 실험 API 라서 이 세션만 그것을 켠다.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamStream,
};
use crate::application::port::outbound::thread_transcript_port::{
    CompletedTurnEvidence, ThreadTextFragment, ThreadTextPage, ThreadTranscriptPort,
};
use crate::domain::work_context::path_observation::ObservedFileChange;

mod talk;
pub(in crate::adapter::outbound) use self::talk::own_words;

const UPSTREAM_WEBSOCKET_URL: &str = "ws://localhost/rpc";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const PAGE_LIMIT: u64 = 100;
/// 한 번에 읽는 최대 쪽수이다. 넘으면 거기까지만 읽고, 가장 새 아이템을 읽은 위치로 남긴다.
/// shortcut: `text_after` 는 처음 여는 아주 긴 스레드의 최근 5,000 아이템만 본다. 끝까지 읽는 쪽은 `talk` 이다.
const MAX_PAGES: usize = 50;
const MAX_OBSERVED_TURN_PAGES: usize = 5;
/// 명령 출력이 든 아이템 한 쪽은 tungstenite 기본 한도(64 MiB)를 넘을 수 있다. Gateway 세션과 같은 값이다.
const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 256 << 20;

type Upstream = WebSocketStream<Box<dyn GatewayUpstreamStream>>;

pub struct AppServerThreadTranscript {
    upstream: Arc<dyn GatewayUpstreamPort>,
}

impl AppServerThreadTranscript {
    pub fn new(upstream: Arc<dyn GatewayUpstreamPort>) -> Self {
        Self { upstream }
    }
}

impl ThreadTranscriptPort for AppServerThreadTranscript {
    /// 블로킹 호출이다. Gateway 는 블로킹 작업에서 부른다. upstream 연결은 이 호출의 runtime 에 묶인다.
    fn text_after(&self, thread_id: &str, after_item_id: Option<&str>) -> Result<ThreadTextPage> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to start the thread transcript reader")?;
        runtime.block_on(read_text_after(
            self.upstream.as_ref(),
            thread_id,
            after_item_id,
        ))
    }

    fn completed_turn_evidence(
        &self,
        thread_id: &str,
        turn_id: &str,
    ) -> Result<CompletedTurnEvidence> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to start the context observation reader")?;
        runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(20),
                read_completed_turn(self.upstream.as_ref(), thread_id, turn_id),
            )
            .await
            .context("completed turn evidence timed out")?
        })
    }
}

async fn connect(upstream: &dyn GatewayUpstreamPort) -> Result<Upstream> {
    connect_for(upstream, "akra-work-context", true).await
}

async fn connect_for(
    upstream: &dyn GatewayUpstreamPort,
    client: &str,
    experimental_api: bool,
) -> Result<Upstream> {
    let stream = upstream.open_session()?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES));
    let (mut websocket, _response) =
        tokio_tungstenite::client_async_with_config(UPSTREAM_WEBSOCKET_URL, stream, Some(config))
            .await
            .context("upstream WebSocket handshake failed")?;
    request(
        &mut websocket,
        1,
        "initialize",
        json!({
            "clientInfo": { "name": client, "version": env!("CARGO_PKG_VERSION") },
            "capabilities": { "experimentalApi": experimental_api }
        }),
    )
    .await?;
    send(
        &mut websocket,
        &json!({ "jsonrpc": "2.0", "method": "initialized" }),
    )
    .await?;
    Ok(websocket)
}

/// Read-only catalog using the Gateway's actual local Codex host, never a
/// client-provided list or a second app-server process.
pub struct AppServerEngineModelCatalog {
    upstream: Arc<dyn GatewayUpstreamPort>,
}

impl AppServerEngineModelCatalog {
    pub fn new(upstream: Arc<dyn GatewayUpstreamPort>) -> Self {
        Self { upstream }
    }
}

impl crate::application::port::outbound::akra_work_store_port::EngineModelCatalogPort
    for AppServerEngineModelCatalog
{
    fn supports(&self, choice: &crate::domain::akra_work::engine::ModelChoice) -> Result<bool> {
        Ok(self.unsupported(&[choice])?.is_empty())
    }

    fn unsupported(
        &self,
        choices: &[&crate::domain::akra_work::engine::ModelChoice],
    ) -> Result<Vec<crate::domain::akra_work::engine::ModelChoice>> {
        if choices.is_empty() {
            return Ok(Vec::new());
        }
        let generation = self.upstream.generation();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let result = runtime.block_on(async {
            // Leave headroom for the settings RPC client deadline.
            tokio::time::timeout(Duration::from_secs(8), async {
                let mut ws =
                    connect_for(self.upstream.as_ref(), "akra-engine-settings", false).await?;
                let mut cursor = None;
                let mut seen = std::collections::BTreeSet::new();
                let mut matches = vec![(0, false); choices.len()];
                for id in 2..=11 {
                    let page: super::protocol::ModelListResponse = serde_json::from_value(
                        request(
                            &mut ws,
                            id,
                            "model/list",
                            json!({"cursor": cursor, "limit": 100, "includeHidden": false}),
                        )
                        .await?,
                    )?;
                    for entry in page.data {
                        for (choice, (count, supported)) in choices.iter().zip(&mut matches) {
                            if entry.model == choice.model {
                                *count += 1;
                                *supported = entry.hidden == Some(false)
                                    && entry
                                        .supported_reasoning_efforts
                                        .iter()
                                        .any(|effort| effort.reasoning_effort == choice.effort);
                            }
                        }
                    }
                    match page.next_cursor {
                        None => {
                            return Ok(choices
                                .iter()
                                .copied()
                                .zip(matches)
                                .filter(|(_, result)| *result != (1, true))
                                .map(|(choice, _)| choice.clone())
                                .collect());
                        }
                        Some(next) if !next.is_empty() && seen.insert(next.clone()) => {
                            cursor = Some(next)
                        }
                        _ => bail!("invalid model catalog cursor"),
                    }
                }
                bail!("model catalog exceeded page limit")
            })
            .await
        })??;
        anyhow::ensure!(
            matches!(generation.has_changed(), Ok(false)),
            "model catalog changed during read"
        );
        Ok(result)
    }
}

/// A relay disconnect is not a terminal turn receipt. Inspect only the live
/// local process, without subscribing, resuming, reading turns or calling a model.
/// Called from the listener's blocking worker, with admission already suspended.
pub fn confirmed_idle(upstream: &dyn GatewayUpstreamPort) -> bool {
    let generation = upstream.generation();
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    let observation = runtime.block_on(async {
        tokio::time::timeout(Duration::from_millis(1500), loaded_threads_idle(upstream)).await
    });
    matches!(observation, Ok(Ok(true))) && matches!(generation.has_changed(), Ok(false))
}

async fn loaded_threads_idle(upstream: &dyn GatewayUpstreamPort) -> Result<bool> {
    let mut ws = connect(upstream).await?;
    let mut cursor = None;
    let mut id = 1;
    for _ in 0..MAX_PAGES {
        let mut params = json!({"limit": PAGE_LIMIT});
        if let Some(next) = cursor.take() {
            params["cursor"] = next;
        }
        id += 1;
        let page = request(&mut ws, id, "thread/loaded/list", params).await?;
        let threads = page["data"].as_array().context("missing loaded threads")?;
        for entry in threads {
            let key = entry
                .as_str()
                .filter(|s| !s.is_empty())
                .context("missing thread id")?;
            id += 1;
            let state = request(
                &mut ws,
                id,
                "thread/read",
                json!({"threadId": key, "includeTurns": false}),
            )
            .await?;
            let thread = &state["thread"];
            // `systemError` means that the last turn failed. Only `active` runs or waits for an approval.
            let idle = matches!(
                thread["status"]["type"].as_str(),
                Some("idle" | "systemError" | "notLoaded")
            );
            if thread["id"].as_str() != Some(key) || !idle {
                return Ok(false);
            }
        }
        match page.get("nextCursor") {
            Some(Value::Null) => return Ok(true),
            None if threads.len() < PAGE_LIMIT as usize => return Ok(true),
            Some(Value::String(next)) if !next.is_empty() => cursor = Some(json!(next)),
            _ => return Ok(false),
        }
    }
    Ok(false)
}

async fn read_text_after(
    upstream: &dyn GatewayUpstreamPort,
    thread_id: &str,
    after_item_id: Option<&str>,
) -> Result<ThreadTextPage> {
    let mut websocket = connect(upstream).await?;
    let mut newest_first: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    for page_index in 0..MAX_PAGES {
        let mut params = json!({
            "threadId": thread_id, "limit": PAGE_LIMIT, "sortDirection": "desc", "deferImages": true
        });
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let page = request(
            &mut websocket,
            page_index as u64 + 2,
            "thread/items/list",
            params,
        )
        .await?;
        let entries = page
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let reached_known = collect_until_known(entries, after_item_id, &mut newest_first);
        cursor = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_string);
        if reached_known || cursor.is_none() {
            break;
        }
    }
    let _ = websocket.close(None).await;
    Ok(text_page(newest_first))
}

async fn read_completed_turn(
    upstream: &dyn GatewayUpstreamPort,
    thread_id: &str,
    turn_id: &str,
) -> Result<CompletedTurnEvidence> {
    let mut websocket = connect(upstream).await?;
    let response = request(
        &mut websocket,
        2,
        "thread/read",
        json!({"threadId": thread_id, "includeTurns": false}),
    )
    .await?;
    let thread = &response["thread"];
    anyhow::ensure!(
        thread["id"].as_str() == Some(thread_id),
        "unexpected context thread"
    );
    let mut evidence = CompletedTurnEvidence {
        thread_cwd: thread["cwd"]
            .as_str()
            .context("thread working directory is unavailable")?
            .to_owned(),
        ..Default::default()
    };
    let mut cursor: Option<String> = None;
    for page_index in 0..MAX_OBSERVED_TURN_PAGES {
        let mut params = json!({
            "threadId": thread_id, "turnId": turn_id, "limit": PAGE_LIMIT, "sortDirection": "asc", "deferImages": true
        });
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let page = request(
            &mut websocket,
            page_index as u64 + 3,
            "thread/items/list",
            params,
        )
        .await?;
        let items = page["data"]
            .as_array()
            .context("invalid context turn item list")?;
        for entry in items {
            if let Some(observed_turn) = entry["turnId"].as_str() {
                anyhow::ensure!(
                    observed_turn == turn_id,
                    "context item belongs to another turn"
                );
            }
            append_evidence(entry.get("item").unwrap_or(entry), &mut evidence)?;
        }
        let Some(next) = page["nextCursor"].as_str() else {
            return Ok(evidence);
        };
        anyhow::ensure!(
            cursor.as_deref() != Some(next),
            "repeated context turn cursor"
        );
        cursor = Some(next.to_owned());
    }
    bail!("context turn evidence exceeds the item page limit")
}

fn append_evidence(item: &Value, evidence: &mut CompletedTurnEvidence) -> Result<()> {
    match item["type"].as_str() {
        Some("userMessage" | "agentMessage") => {
            if let Some(fragment) = fragment_from_item(item) {
                evidence.fragments.push(fragment);
            }
        }
        Some("fileChange") if item["status"].as_str() == Some("completed") => {
            let id = item["id"].as_str().context("file change has no item id")?;
            for change in item["changes"]
                .as_array()
                .context("file change has no paths")?
            {
                anyhow::ensure!(
                    evidence.changes.len() < 128,
                    "context turn exceeds the file change limit"
                );
                let kind = &change["kind"];
                let path = change["path"].as_str().context("file change has no path")?;
                evidence.changes.push((
                    id.to_owned(),
                    ObservedFileChange {
                        path: path.to_owned(),
                        move_to: kind["move_path"].as_str().map(str::to_owned),
                        removed: kind["type"].as_str() == Some("delete"),
                    },
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// 새 것부터 온 아이템을 모은다. 이미 읽은 아이템을 만나면 그 앞까지만 모으고 true 를 돌려준다.
fn collect_until_known(
    entries: Vec<Value>,
    known_item_id: Option<&str>,
    items: &mut Vec<Value>,
) -> bool {
    for entry in entries {
        let item = entry.get("item").cloned().unwrap_or(entry);
        if known_item_id.is_some() && item.get("id").and_then(Value::as_str) == known_item_id {
            return true;
        }
        items.push(item);
    }
    false
}

fn text_page(newest_first: Vec<Value>) -> ThreadTextPage {
    let newest_item_id = newest_first
        .first()
        .and_then(|item| item.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let fragments = newest_first
        .iter()
        .rev()
        .filter_map(fragment_from_item)
        .collect();
    ThreadTextPage {
        fragments,
        newest_item_id,
    }
}

fn fragment_from_item(item: &Value) -> Option<ThreadTextFragment> {
    let text_field = |name: &str| item.get(name).and_then(Value::as_str).map(str::to_string);
    let (source, text) = match item.get("type").and_then(Value::as_str)? {
        "userMessage" => (
            "user",
            item.get("content")?
                .as_array()?
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "agentMessage" | "plan" => ("agent", text_field("text")?),
        "commandExecution" => ("tool", text_field("command")?),
        // 인자는 JSON 이다. 주소 찾기는 따옴표에서 끊으므로 글자 그대로 넘긴다.
        "mcpToolCall" => ("tool", item.get("arguments")?.to_string()),
        _ => return None,
    };
    if text.is_empty() {
        return None;
    }
    Some(ThreadTextFragment {
        item_id: text_field("id").unwrap_or_default(),
        source: source.to_string(),
        text,
        said_at: None,
    })
}

async fn send(websocket: &mut Upstream, message: &Value) -> Result<()> {
    websocket
        .send(Message::text(message.to_string()))
        .await
        .context("failed to send to the upstream app-server")
}

/// 요청 하나를 보내고 같은 id 의 응답을 기다린다. app-server 가 보내는 알림과 요청은 건너뛴다.
async fn request(websocket: &mut Upstream, id: u64, method: &str, params: Value) -> Result<Value> {
    send(
        websocket,
        &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
    )
    .await?;
    let wait = async {
        while let Some(message) = websocket.next().await {
            let Message::Text(text) = message.context("the upstream connection failed")? else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                continue;
            };
            if value.get("id").and_then(Value::as_u64) != Some(id) || value.get("method").is_some()
            {
                continue;
            }
            if let Some(error) = value.get("error") {
                let detail = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error");
                bail!("`{method}` failed: {detail}")
            }
            return Ok(value.get("result").cloned().unwrap_or(Value::Null));
        }
        bail!("the upstream closed before it answered `{method}`")
    };
    tokio::time::timeout(REQUEST_TIMEOUT, wait)
        .await
        .with_context(|| format!("the upstream did not answer `{method}` in time"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamSnapshot;

    #[test]
    fn context_turn_evidence_retains_completed_paths_without_patch_or_tool_output() {
        let mut evidence = CompletedTurnEvidence::default();
        for item in [
            json!({"id":"file","type":"fileChange","status":"completed","changes":[
                {"path":"src/old.rs","kind":{"type":"update","move_path":"src/new.rs"},"diff":"private patch"},
                {"path":"src/removed.rs","kind":{"type":"delete"},"diff":"private patch"}
            ]}),
            json!({"id":"failed","type":"fileChange","status":"failed","changes":[{"path":"failed.rs"}]}),
            json!({"id":"tool","type":"mcpToolCall","result":{"content":"private document"}}),
            json!({"id":"user","type":"userMessage","content":[{"type":"text","text":"https://github.com/acme/repo/issues/3"}]}),
        ] {
            append_evidence(&item, &mut evidence).unwrap();
        }
        assert_eq!(evidence.changes.len(), 2);
        assert_eq!(evidence.changes[0].0, "file");
        assert_eq!(evidence.changes[0].1.move_to.as_deref(), Some("src/new.rs"));
        assert!(evidence.changes[1].1.removed);
        assert_eq!(evidence.fragments.len(), 1);
        assert_eq!(
            evidence.fragments[0].text,
            "https://github.com/acme/repo/issues/3"
        );
    }

    fn entry(item: Value) -> Value {
        json!({ "turnId": "turn-1", "item": item })
    }

    #[test]
    fn items_stop_at_the_known_item_and_come_back_oldest_first() {
        let mut items = Vec::new();
        let reached = collect_until_known(
            vec![
                entry(
                    json!({ "type": "agentMessage", "id": "i3", "text": "done https://github.com/a/b/pull/1" }),
                ),
                entry(
                    json!({ "type": "userMessage", "id": "i2", "content": [{ "type": "text", "text": "fix it" }, { "type": "image" }] }),
                ),
                entry(json!({ "type": "agentMessage", "id": "i1", "text": "old" })),
            ],
            Some("i1"),
            &mut items,
        );
        assert!(reached);
        let page = text_page(items);
        assert_eq!(page.newest_item_id.as_deref(), Some("i3"));
        assert_eq!(
            page.fragments,
            vec![
                ThreadTextFragment {
                    item_id: "i2".into(),
                    source: "user".into(),
                    text: "fix it".into(),
                    said_at: None,
                },
                ThreadTextFragment {
                    item_id: "i3".into(),
                    source: "agent".into(),
                    text: "done https://github.com/a/b/pull/1".into(),
                    said_at: None,
                },
            ]
        );
    }

    #[test]
    fn commands_and_tool_arguments_are_read_but_outputs_are_not() {
        let mut items = Vec::new();
        let reached = collect_until_known(
            vec![
                entry(
                    json!({ "type": "mcpToolCall", "id": "i3", "arguments": { "id": "https://www.notion.so/x" }, "result": { "text": "https://secret.example" } }),
                ),
                entry(
                    json!({ "type": "commandExecution", "id": "i2", "command": "akra mcp call notion notion-fetch", "aggregatedOutput": "https://noise.example" }),
                ),
                entry(
                    json!({ "type": "reasoning", "id": "i1", "summary": ["https://ignored.example"] }),
                ),
            ],
            None,
            &mut items,
        );
        assert!(!reached);
        let page = text_page(items);
        assert_eq!(page.newest_item_id.as_deref(), Some("i3"));
        assert_eq!(page.fragments.len(), 2);
        assert_eq!(page.fragments[0].text, "akra mcp call notion notion-fetch");
        assert_eq!(
            page.fragments[1].text,
            r#"{"id":"https://www.notion.so/x"}"#
        );
        assert!(
            page.fragments
                .iter()
                .all(|fragment| fragment.source == "tool")
        );
    }

    #[test]
    fn an_empty_thread_has_no_marker() {
        assert_eq!(text_page(Vec::new()), ThreadTextPage::default());
    }

    /// 실제 서버처럼 그림을 빼는 인자를 실험 API 를 켠 세션에서만 받는다.
    struct PicturesUpstream;

    impl GatewayUpstreamPort for PicturesUpstream {
        fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
            let (client, server) = tokio::io::duplex(1 << 16);
            tokio::spawn(async move {
                let mut socket = tokio_tungstenite::accept_async(server).await.unwrap();
                let mut experimental = false;
                while let Some(Ok(Message::Text(text))) = socket.next().await {
                    let call: Value = serde_json::from_str(text.as_str()).unwrap();
                    let params = &call["params"];
                    let answer = match call["method"].as_str() {
                        Some("initialize") => {
                            experimental = params["capabilities"]["experimentalApi"] == true;
                            json!({ "result": {} })
                        }
                        Some("thread/read") => {
                            json!({ "result": { "thread": { "id": "t", "cwd": "/w" } } })
                        }
                        Some("thread/items/list")
                            if experimental && params["deferImages"] == true =>
                        {
                            let reference =
                                json!({ "turnId": "turn-1", "itemId": "i1", "index": 0 });
                            json!({ "result": { "nextCursor": null, "data": [
                                entry(json!({ "type": "imageGeneration", "id": "i2", "imageRef": reference })),
                                entry(json!({ "type": "userMessage", "id": "i1", "content": [
                                    { "type": "image", "imageRef": reference },
                                    { "type": "text", "text": "글" }
                                ] }))
                            ] } })
                        }
                        Some("thread/items/list") => json!({ "error": { "message": "refused" } }),
                        _ => continue,
                    };
                    let mut response = json!({ "jsonrpc": "2.0", "id": call["id"] });
                    response
                        .as_object_mut()
                        .unwrap()
                        .extend(answer.as_object().unwrap().clone());
                    let _ = socket.send(Message::text(response.to_string())).await;
                }
            });
            Ok(Box::new(client))
        }
        fn snapshot(&self) -> GatewayUpstreamSnapshot {
            unreachable!()
        }
        fn generation(&self) -> tokio::sync::watch::Receiver<u64> {
            tokio::sync::watch::channel(0).1
        }
        fn shutdown(&self) {}
    }

    #[test]
    fn the_history_is_read_without_its_pictures() {
        let transcript = AppServerThreadTranscript::new(Arc::new(PicturesUpstream));
        let page = transcript.text_after("t", None).unwrap();
        assert_eq!(page.fragments[0].text, "글");
        assert_eq!(page.newest_item_id.as_deref(), Some("i2"));
        let evidence = transcript.completed_turn_evidence("t", "turn-1").unwrap();
        assert_eq!(evidence.fragments[0].text, "글");
    }
    struct CatalogUpstream {
        generation: tokio::sync::watch::Sender<u64>,
        duplicate: bool,
        opens: std::sync::atomic::AtomicUsize,
    }

    impl GatewayUpstreamPort for CatalogUpstream {
        fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
            let (client, server) = tokio::io::duplex(1 << 16);
            self.opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let duplicate = self.duplicate;
            tokio::spawn(async move {
                let mut socket = tokio_tungstenite::accept_async(server).await.unwrap();
                while let Some(Ok(Message::Text(text))) = socket.next().await {
                    let call: Value = serde_json::from_str(&text).unwrap();
                    let result = match call["method"].as_str().unwrap() {
                        "initialize" => {
                            assert_eq!(call["params"]["capabilities"]["experimentalApi"], false);
                            json!({})
                        }
                        "initialized" => continue,
                        "model/list" => {
                            assert_eq!(call["params"]["includeHidden"], false);
                            let entry = json!({"model":"advertised","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"fresh-level"}]});
                            match call["params"]["cursor"].as_str() {
                                None => {
                                    json!({"data":if duplicate { vec![entry] } else { vec![] },"nextCursor":"next"})
                                }
                                Some("next") => json!({"data":[entry],"nextCursor":null}),
                                _ => panic!("unexpected cursor"),
                            }
                        }
                        other => panic!("unexpected model-calling or write method: {other}"),
                    };
                    socket
                        .send(Message::text(
                            json!({"jsonrpc":"2.0","id":call["id"],"result":result}).to_string(),
                        ))
                        .await
                        .unwrap();
                }
            });
            Ok(Box::new(client))
        }
        fn snapshot(&self) -> GatewayUpstreamSnapshot {
            unreachable!()
        }
        fn generation(&self) -> tokio::sync::watch::Receiver<u64> {
            self.generation.subscribe()
        }
        fn shutdown(&self) {}
    }

    #[test]
    fn engine_model_catalog_reads_all_pages_and_rejects_ambiguous_or_unlisted_choices() {
        use crate::application::port::outbound::akra_work_store_port::EngineModelCatalogPort;
        use crate::domain::akra_work::engine::ModelChoice;
        let choice = ModelChoice {
            model: "advertised".into(),
            effort: "fresh-level".into(),
        };
        for duplicate in [false, true] {
            let upstream = Arc::new(CatalogUpstream {
                generation: tokio::sync::watch::channel(0).0,
                duplicate,
                opens: Default::default(),
            });
            let catalog = AppServerEngineModelCatalog::new(upstream.clone());
            let other = ModelChoice {
                effort: "unlisted".into(),
                ..choice.clone()
            };
            let missing = catalog
                .unsupported(&[&choice, &other, &choice, &other])
                .unwrap();
            assert_eq!(missing.len(), if duplicate { 4 } else { 2 });
            assert!(missing.contains(&other));
            assert_eq!(upstream.opens.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert_eq!(catalog.supports(&choice).unwrap(), !duplicate);
            assert!(
                !catalog
                    .supports(&ModelChoice {
                        effort: "unlisted".into(),
                        ..choice.clone()
                    })
                    .unwrap()
            );
        }
    }
}
