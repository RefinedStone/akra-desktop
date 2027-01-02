//! 저장한 기록을 Codex v2 app-server 의 JSON 모양으로 바꾼다. 시험이 v2 스키마로 검사한다.
use serde_json::{Value, json};

use super::super::NO_SANDBOX;
use super::PendingTurn;
use super::approvals::ToolRequest;
use super::input::UserInput;
use super::settings::TurnSettings;
use super::state::RESTARTED;
use super::store::{StoredThread, StoredTurn, TurnStatus};
use crate::domain::host_text::HostText;

const MODEL_PROVIDER: &str = "anthropic";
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
        // 목록에는 없다. 대화를 열거나 시작할 때 `thread_session` 이 채운다.
        "model": null,
        "createdAt": record.created_at,
        "updatedAt": record.updated_at,
        "recencyAt": thread.said_at,
        "status": thread_status(thread),
        "cwd": record.cwd,
        "cliVersion": HOST_VERSION,
        "source": "appServer",
        "name": thread.name,
        "akraRecap": thread.recap,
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
        // 화면은 이 이름을 보고 터미널로 가는 단추를 준다.
        "error": record.error.as_deref().map(turn_error),
    })
}

/// 저장한 글은 한국어이다. 아는 글이면 영어와 code 를 보내고, 다른 오류는 그대로 보낸다.
fn turn_error(stored: &str) -> Value {
    let text = match stored {
        RESTARTED => HostText::TurnInterrupted,
        NO_SANDBOX => HostText::NoSandbox,
        _ => return json!({ "message": stored, "codexErrorInfo": null }),
    };
    json!({
        "message": text.english(),
        "codexErrorInfo": (stored == NO_SANDBOX).then_some("sandboxError"),
        "hostText": text.with(&[]),
    })
}

/// `thread/start` 와 `thread/resume` 의 응답이다. 정책은 `super::conversation_policy` 와 같아야 한다.
pub(super) fn thread_session(
    stored: &StoredThread,
    include_turns: bool,
    settings: &TurnSettings,
) -> Value {
    let mut thread = thread(stored, include_turns);
    thread["model"] = json!(settings.model);
    thread["reasoningEffort"] = json!(settings.effort);
    json!({
        "thread": thread,
        "model": settings.model,
        "reasoningEffort": settings.effort,
        "modelProvider": MODEL_PROVIDER,
        "cwd": stored.record.cwd,
        "approvalPolicy": "on-request",
        "approvalsReviewer": "user",
        "sandbox": { "type": "workspaceWrite", "writableRoots": [], "networkAccess": false },
    })
}

/// 턴이 쓰는 값이다. 터미널에서 설정을 바꾸었을 수 있으므로 턴마다 알린다.
pub(super) fn settings_updated(thread_id: &str, cwd: &str, settings: &TurnSettings) -> Value {
    let model = &settings.model;
    notification(
        "thread/settings/updated",
        json!({
            "threadId": thread_id,
            "threadSettings": {
                "model": model,
                "modelProvider": MODEL_PROVIDER,
                "effort": settings.effort,
                "cwd": cwd,
                "approvalPolicy": "on-request",
                "approvalsReviewer": "user",
                "sandboxPolicy": { "type": "workspaceWrite", "writableRoots": [], "networkAccess": false },
                "collaborationMode": {
                    "mode": "default",
                    "settings": { "model": model, "reasoning_effort": settings.effort },
                },
            },
        }),
    )
}

pub(super) fn user_message(id: &str, input: &UserInput) -> Value {
    let text = (!input.text.is_empty())
        .then(|| json!({ "type": "text", "text": input.text, "text_elements": [] }));
    let images = input
        .images
        .iter()
        .map(|image| json!({ "type": "image", "url": image.url() }));
    json!({
        "type": "userMessage", "id": id,
        "content": text.into_iter().chain(images).collect::<Vec<_>>(),
    })
}

/// 승인 카드의 요청이다. 파일 변경은 같은 `item_id` 의 아이템이 내용을 보인다.
pub(super) fn approval_request(
    id: &str,
    turn: &PendingTurn,
    item_id: &str,
    request: &ToolRequest,
) -> Value {
    let mut params = json!({
        "threadId": turn.thread_id,
        "turnId": turn.turn_id,
        "itemId": item_id,
        "startedAtMs": chrono::Utc::now().timestamp_millis(),
    });
    let reason;
    let method = if let Some(path) = request.edited_path() {
        reason = HostText::EditFile.with(&[path]);
        "item/fileChange/requestApproval"
    } else {
        params["kind"] = json!("command");
        params["environmentId"] = Value::Null;
        params["command"] = json!(request.command());
        params["cwd"] = json!(request.cwd.as_ref().unwrap_or(&turn.cwd));
        // sandbox 안의 명령은 묻지 않고 실행한다. 그래서 묻는 명령은 밖에서 실행할 수 있다.
        reason = match request.command() {
            Some(_) => HostText::Unsandboxed.with(&[]),
            None => HostText::UseTool.with(&[&request.tool, &request.input.to_string()]),
        };
        "item/commandExecution/requestApproval"
    };
    params["reason"] = json!(reason.english());
    params["hostText"] = json!(reason);
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

pub(super) fn notification(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}
