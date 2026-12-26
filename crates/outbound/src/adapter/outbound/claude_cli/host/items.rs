//! stream-json 의 줄을 Codex v2 `ThreadItem` 으로 바꾼다.
use std::collections::HashMap;

use serde_json::{Value, json};

use super::super::new_uuid;

/// 도구 출력은 화면에 보일 만큼만 둔다. 모델이 받은 전체 출력은 Claude 의 기록에 있다.
const MAX_OUTPUT_CHARS: usize = 64 * 1024;

#[derive(Debug, PartialEq)]
pub(super) enum ItemEvent {
    Started(Value),
    TextDelta { item_id: String, delta: String },
    Completed(Value),
}

pub(super) struct ItemReader {
    cwd: String,
    /// 조각으로 받고 있는 답이다. 블록은 차례로 오므로 하나만 열려 있다.
    open_text: Option<(String, String)>,
    /// 끝나지 않은 메시지의 글이다. 실행 중에는 메시지가 끝나야 답인지 과정인지 안다.
    said: Vec<Value>,
    open_tools: HashMap<String, Value>,
    denied: Vec<String>,
}

impl ItemReader {
    pub(super) fn new(cwd: String) -> Self {
        Self {
            cwd,
            open_text: None,
            said: Vec::new(),
            open_tools: HashMap::new(),
            denied: Vec::new(),
        }
    }

    pub(super) fn read(&mut self, value: &Value) -> Vec<ItemEvent> {
        // 하위 에이전트의 글과 도구는 이 대화의 아이템이 아니다.
        if !value["parent_tool_use_id"].is_null() {
            return Vec::new();
        }
        let blocks = || value["message"]["content"].as_array().into_iter().flatten();
        match value["type"].as_str() {
            Some("stream_event") => self.partial(&value["event"]),
            Some("assistant") => {
                let phase = answer_phase(&value["message"]["stop_reason"]);
                blocks()
                    .flat_map(|block| self.assistant_block(block, phase))
                    .collect()
            }
            Some("user") => blocks()
                .filter_map(|block| self.tool_result(block))
                .collect(),
            Some("system") if value["subtype"] == "permission_denied" => {
                self.denied
                    .extend(value["tool_use_id"].as_str().map(str::to_string));
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// 턴이 끝났는데 닫히지 않은 아이템을 닫는다. 결과를 못 받은 도구는 성공으로 보이지 않게 한다.
    pub(super) fn finish(&mut self) -> Vec<ItemEvent> {
        let mut events: Vec<ItemEvent> = self
            .close_text(None)
            .map(ItemEvent::Completed)
            .into_iter()
            .collect();
        for (_, mut item) in self.open_tools.drain() {
            item["status"] = json!("failed");
            events.push(ItemEvent::Completed(item));
        }
        events
    }

    /// 결과를 기다리는 도구의 아이템 id 이다. 권한 요청에는 도구의 id 가 없다.
    pub(super) fn open_tool(&self, tool: &str, input: &Value) -> Option<&str> {
        let same = |id: &str, item: &Value| {
            let block = json!({ "id": id, "name": tool, "input": input });
            let mut asked = tool_item(&block, &self.cwd);
            // 설명은 화면의 글일 뿐이다. 권한 요청의 입력에 설명이 없어도 같은 명령이다.
            if item["type"] == "commandExecution" && asked["type"] == item["type"] {
                asked["akraTitle"] = item["akraTitle"].clone();
            }
            asked == *item
        };
        let (id, _) = self.open_tools.iter().find(|(id, item)| same(id, item))?;
        Some(id)
    }

    fn partial(&mut self, event: &Value) -> Vec<ItemEvent> {
        if event["type"] == "message_start" {
            self.said.clear();
        }
        if event["type"] == "message_delta"
            && let Some(phase) = answer_phase(&event["delta"]["stop_reason"])
        {
            return self
                .said
                .drain(..)
                .map(|item| ItemEvent::Completed(with_phase(item, Some(phase))))
                .collect();
        }
        if event["type"] != "content_block_delta" || event["delta"]["type"] != "text_delta" {
            return Vec::new();
        }
        let delta = event["delta"]["text"].as_str().unwrap_or_default();
        if delta.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        let (item_id, text) = self.open_text.get_or_insert_with(|| {
            let id = new_uuid();
            events.push(ItemEvent::Started(agent_message(&id, "")));
            (id, String::new())
        });
        text.push_str(delta);
        events.push(ItemEvent::TextDelta {
            item_id: item_id.clone(),
            delta: delta.to_string(),
        });
        events
    }

    /// `text` 는 완성된 블록의 글이다. 없으면 지금까지 받은 조각으로 닫는다.
    fn close_text(&mut self, text: Option<&str>) -> Option<Value> {
        let (id, partial) = self.open_text.take()?;
        Some(agent_message(&id, text.unwrap_or(&partial)))
    }

    fn assistant_block(&mut self, block: &Value, phase: Option<&str>) -> Vec<ItemEvent> {
        let whole =
            |item: Value| vec![ItemEvent::Started(item.clone()), ItemEvent::Completed(item)];
        match block["type"].as_str() {
            Some("text") => {
                let text = block["text"].as_str().unwrap_or_default();
                let open = self.close_text(Some(text));
                if open.is_none() && text.is_empty() {
                    return Vec::new();
                }
                let streamed = open.is_some();
                let item = with_phase(
                    open.unwrap_or_else(|| agent_message(&new_uuid(), text)),
                    phase,
                );
                if phase.is_none() {
                    self.said.push(item.clone());
                }
                if streamed {
                    vec![ItemEvent::Completed(item)]
                } else {
                    whole(item)
                }
            }
            Some("thinking") => match block["thinking"].as_str() {
                Some(text) if !text.trim().is_empty() => whole(json!({
                    "type": "reasoning", "id": new_uuid(), "summary": [text], "content": [],
                })),
                _ => Vec::new(),
            },
            Some("tool_use") => {
                let item = tool_item(block, &self.cwd);
                self.open_tools.insert(
                    block["id"].as_str().unwrap_or_default().to_string(),
                    item.clone(),
                );
                vec![ItemEvent::Started(item)]
            }
            _ => Vec::new(),
        }
    }

    fn tool_result(&mut self, block: &Value) -> Option<ItemEvent> {
        let id = block["tool_use_id"].as_str()?;
        let mut item = self.open_tools.remove(id)?;
        let failed = block["is_error"] == Value::Bool(true);
        // 읽은 그림만 본 그림이 된다. 읽지 못했으면 도구 호출로 남아서 오류를 보인다.
        if let Some(path) = item["arguments"]["file_path"]
            .as_str()
            .filter(|path| !failed && item["tool"] == "Read" && is_picture(path))
        {
            return Some(ItemEvent::Completed(json!({
                "type": "imageView", "id": id, "path": path, "status": "completed",
            })));
        }
        let output = result_text(&block["content"]);
        let dynamic = item["type"] == "dynamicToolCall";
        item["status"] = json!(
            match (failed, self.denied.iter().any(|denied| denied == id)) {
                // dynamicToolCall 에는 `declined` 가 없다.
                (true, true) if !dynamic => "declined",
                (true, _) => "failed",
                (false, _) => "completed",
            }
        );
        if dynamic {
            item["success"] = json!(!failed);
            item["contentItems"] = json!([{ "type": "inputText", "text": output }]);
        } else if item["type"] == "commandExecution" {
            item["aggregatedOutput"] = json!(output);
        }
        Some(ItemEvent::Completed(item))
    }
}

fn agent_message(id: &str, text: &str) -> Value {
    json!({ "type": "agentMessage", "id": id, "text": text })
}

/// 메시지가 도구를 부르며 끝났으면 그 글은 과정이고, 아니면 답이다. 화면은 답이 있는 턴의 과정을 접는다.
fn answer_phase(stop_reason: &Value) -> Option<&'static str> {
    match stop_reason.as_str()? {
        "tool_use" | "pause_turn" => Some("commentary"),
        _ => Some("final_answer"),
    }
}

fn with_phase(mut item: Value, phase: Option<&str>) -> Value {
    if let Some(phase) = phase {
        item["phase"] = json!(phase);
    }
    item
}

fn tool_item(block: &Value, cwd: &str) -> Value {
    let id = &block["id"];
    let input = &block["input"];
    let field = |name: &str| input[name].as_str();
    match (
        block["name"].as_str().unwrap_or_default(),
        field("file_path").or(field("notebook_path")),
    ) {
        // `akraTitle` 은 Claude 가 명령에 붙인 짧은 설명이다. Codex 의 아이템에는 없다.
        ("Bash" | "PowerShell", _) if field("command").is_some() => json!({
            "type": "commandExecution", "id": id, "command": field("command"), "cwd": cwd,
            "commandActions": [], "status": "inProgress", "akraTitle": field("description"),
        }),
        ("Edit", Some(path)) => file_change(
            id,
            path,
            json!({ "type": "update", "move_path": null }),
            replaced_lines(
                field("old_string").unwrap_or_default(),
                field("new_string").unwrap_or_default(),
            ),
        ),
        // shortcut: Write 는 새 내용만 준다. 있던 파일을 덮어써도 새 파일로 보인다. 앞 내용이 필요하면 실행 전에 읽는다.
        ("Write", Some(path)) => file_change(
            id,
            path,
            json!({ "type": "add" }),
            field("content").unwrap_or_default().to_string(),
        ),
        ("NotebookEdit", Some(path)) => file_change(
            id,
            path,
            json!({ "type": "update", "move_path": null }),
            replaced_lines("", field("new_source").unwrap_or_default()),
        ),
        (tool, _) => json!({
            "type": "dynamicToolCall", "id": id, "tool": tool, "arguments": input, "status": "inProgress",
        }),
    }
}

/// 화면이 파일에서 그릴 수 있는 그림이다. 도구의 결과에 있는 그림은 옮기지 않는다.
fn is_picture(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default();
    ["png", "jpg", "jpeg", "gif", "webp"]
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
}

fn file_change(id: &Value, path: &str, kind: Value, diff: String) -> Value {
    json!({
        "type": "fileChange", "id": id, "status": "inProgress",
        "changes": [{ "path": path, "kind": kind, "diff": diff }],
    })
}

/// 줄 번호를 모르므로 덩어리 머리줄을 만들지 않는다. 화면은 그런 변경을 줄 그대로 그린다.
fn replaced_lines(old: &str, new: &str) -> String {
    let prefixed = |prefix: char, text: &str| {
        text.lines()
            .map(|line| format!("{prefix}{line}\n"))
            .collect::<String>()
    };
    prefixed('-', old) + &prefixed('+', new)
}

fn result_text(content: &Value) -> String {
    let text = match content {
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.as_str().unwrap_or_default().to_string(),
    };
    match text.char_indices().nth(MAX_OUTPUT_CHARS) {
        Some((end, _)) => format!("{}\n… (Akra 가 뒤를 줄였습니다)", &text[..end]),
        None => text,
    }
}
