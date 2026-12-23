//! 저장한 기록을 Codex v2 app-server 의 JSON 모양으로 바꾼다. 시험이 v2 스키마로 검사한다.
use serde_json::{Value, json};

use super::store::{StoredThread, StoredTurn, TurnStatus};

const MODEL_PROVIDER: &str = "anthropic";
/// 첫 `init` 전에는 모델을 모른다. 사용자의 `claude` 기본 모델로 실행한다.
const DEFAULT_MODEL: &str = "claude";
const HOST_VERSION: &str = concat!("akra-claude-host/", env!("CARGO_PKG_VERSION"));

pub(super) fn initialize(home: &str) -> Value {
    json!({
        "userAgent": HOST_VERSION,
        "codexHome": home,
        "platformFamily": std::env::consts::FAMILY,
        "platformOs": std::env::consts::OS,
    })
}

pub(super) fn thread(thread: &StoredThread, include_turns: bool) -> Value {
    let record = &thread.record;
    let turns: Vec<Value> = thread
        .turns
        .iter()
        .filter(|_| include_turns)
        .map(turn)
        .collect();
    json!({
        "id": record.id,
        "sessionId": record.session_id,
        "preview": record.preview,
        "ephemeral": false,
        "modelProvider": MODEL_PROVIDER,
        "model": record.model,
        "createdAt": record.created_at,
        "updatedAt": record.updated_at,
        "status": thread_status(thread),
        "cwd": record.cwd,
        "cliVersion": HOST_VERSION,
        "source": "appServer",
        "name": thread.name,
        "turns": turns,
    })
}

pub(super) fn thread_status(thread: &StoredThread) -> Value {
    match thread.turns.last().map(|turn| turn.record.status) {
        Some(TurnStatus::InProgress) => json!({ "type": "active", "activeFlags": [] }),
        Some(TurnStatus::Failed) => json!({ "type": "systemError" }),
        _ => json!({ "type": "idle" }),
    }
}

pub(super) fn turn(turn: &StoredTurn) -> Value {
    let record = &turn.record;
    json!({
        "id": record.id,
        "items": turn.items,
        "status": record.status,
        "startedAt": record.started_at_ms / 1000,
        "completedAt": record.completed_at_ms.map(|at| at / 1000),
        "durationMs": record.completed_at_ms.map(|at| (at - record.started_at_ms).max(0)),
        "error": record.error.as_ref().map(|message| json!({ "message": message })),
    })
}

/// `thread/start` 와 `thread/resume` 의 응답이다. 정책은 `super::conversation_policy` 와 같아야 한다.
pub(super) fn thread_session(stored: &StoredThread, include_turns: bool) -> Value {
    json!({
        "thread": thread(stored, include_turns),
        "model": stored.record.model.as_deref().unwrap_or(DEFAULT_MODEL),
        "modelProvider": MODEL_PROVIDER,
        "cwd": stored.record.cwd,
        "approvalPolicy": "never",
        "approvalsReviewer": "user",
        "sandbox": { "type": "workspaceWrite", "writableRoots": [], "networkAccess": false },
    })
}

pub(super) fn user_message(id: &str, text: &str) -> Value {
    json!({
        "type": "userMessage", "id": id,
        "content": [{ "type": "text", "text": text, "text_elements": [] }],
    })
}

pub(super) fn notification(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}
