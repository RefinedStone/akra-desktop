//! 저장한 기록을 Codex v2 app-server 의 JSON 모양으로 바꾼다. 모양은
//! `schema/codex_app_server_protocol.v2.schemas.json` 을 따른다 (적합성 시험: `tests.rs`).

use serde_json::{Value, json};

use super::store::{StoredThread, StoredTurn};

/// `Thread.modelProvider` 와 `thread/start` 응답의 공급자 이름이다.
pub(super) const MODEL_PROVIDER: &str = "chatgpt";
/// `model/list` 의 고정 모델이다. 실제 목록은 B6 이 채운다.
pub(super) const MODEL_ID: &str = "chatgpt-thinking";
/// `Thread.cliVersion` 이다. Codex 가 아니라 이 shim 이 만든 thread 임을 보인다.
pub(super) const SHIM_VERSION: &str = concat!("akra-chatgpt-shim/", env!("CARGO_PKG_VERSION"));

pub(super) fn thread(thread: &StoredThread, include_turns: bool) -> Value {
    let record = &thread.record;
    let turns: Vec<Value> = if include_turns {
        thread.turns.iter().map(turn).collect()
    } else {
        Vec::new()
    };
    json!({
        "id": record.id,
        "sessionId": record.id,
        "preview": record.preview,
        "ephemeral": false,
        "modelProvider": MODEL_PROVIDER,
        "createdAt": record.created_at,
        "updatedAt": record.updated_at,
        "status": thread_status(thread),
        "cwd": record.cwd,
        "cliVersion": SHIM_VERSION,
        "source": "appServer",
        "name": null,
        "turns": turns,
    })
}

/// `active` while a turn runs. `systemError` when the last turn failed, so Desktop shows the failure.
pub(super) fn thread_status(thread: &StoredThread) -> Value {
    match thread.turns.last().map(|turn| turn.record.status.as_str()) {
        Some("inProgress") => json!({ "type": "active", "activeFlags": [] }),
        Some("failed") => json!({ "type": "systemError" }),
        _ => json!({ "type": "idle" }),
    }
}

pub(super) fn turn(turn: &StoredTurn) -> Value {
    let record = &turn.record;
    json!({
        "id": record.id,
        "items": turn.items,
        "status": record.status,
        "startedAt": record.started_at,
        "completedAt": record.completed_at,
        "durationMs": record.duration_ms,
        "error": record.error.as_ref().map(|message| json!({ "message": message })),
    })
}

/// `thread/start` 와 `thread/resume` 의 응답이다. 승인과 sandbox 는 Codex 의 것이 아니다. 도구는 ChatGPT 쪽에서
/// 실행되므로 sandbox 는 `externalSandbox` 로 알린다 (plan 37 §8).
pub(super) fn thread_session(thread_value: Value, cwd: &str) -> Value {
    json!({
        "thread": thread_value,
        "model": MODEL_ID,
        "modelProvider": MODEL_PROVIDER,
        "cwd": cwd,
        "approvalPolicy": "never",
        "approvalsReviewer": "user",
        "sandbox": { "type": "externalSandbox" },
    })
}

pub(super) fn model_list() -> Value {
    json!({
        "data": [{
            "id": MODEL_ID,
            "model": MODEL_ID,
            "displayName": "ChatGPT Thinking",
            "description": "ChatGPT PoC host (plan 37). Fixed entry until B6.",
            "hidden": false,
            "isDefault": true,
            "defaultReasoningEffort": "medium",
            "supportedReasoningEfforts": [
                { "reasoningEffort": "medium", "description": "ChatGPT default" },
            ],
        }],
        "nextCursor": null,
    })
}

pub(super) fn initialize(home: &str) -> Value {
    json!({
        "userAgent": SHIM_VERSION,
        "codexHome": home,
        "platformFamily": std::env::consts::FAMILY,
        "platformOs": std::env::consts::OS,
    })
}

pub(super) fn user_message(id: &str, input: &Value) -> Value {
    json!({ "type": "userMessage", "id": id, "content": input })
}

pub(super) fn agent_message(id: &str, text: &str) -> Value {
    json!({ "type": "agentMessage", "id": id, "text": text })
}

pub(super) fn notification(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

pub(super) fn result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub(super) fn error(id: &Value, code: i64, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
