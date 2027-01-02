//! 저장한 기록을 Codex v2 app-server 의 JSON 모양으로 바꾼다. 모양은
//! `schema/codex_app_server_protocol.v2.schemas.json` 을 따른다 (적합성 시험: `tests.rs`).

use crate::domain::goal::GoalText;
use crate::domain::host_text::HostText;
use serde_json::{Value, json};

use super::store::{StoredThread, StoredTurn};
use crate::application::port::outbound::agent_backend_port::ApprovalCard;

/// `Thread.modelProvider` 와 `thread/start` 응답의 공급자 이름이다.
pub(super) const MODEL_PROVIDER: &str = "chatgpt";
/// 기본 모델의 id 이다. 모델 목록은 `model.rs` 에 있다.
pub(super) const MODEL_ID: &str = "chatgpt-legacy-gpt-6";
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
        "akraExecution": execution(record),
    })
}

/// Where the thread's tools run (plan 38 §5.6). Desktop reads this, not `cwd`. `toolHost` is `null` for
/// a thread without tools; `recorded` is false for a thread from before S4. A remote thread has no
/// `workspace` on this PC.
fn execution(record: &super::store::ThreadRecord) -> Value {
    let remote = record
        .tool_host
        .as_ref()
        .is_some_and(|host| host.location == "remote");
    json!({
        "recorded": record.tool_host_recorded,
        "toolHost": record.tool_host.as_ref().map(|host| json!({
            "id": host.id, "label": host.label, "location": host.location,
        })),
        "workspace": (!remote).then_some(&record.cwd),
        "taskScope": record.task_scope,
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
        "akraWebHostId": record.web_host_id,
        "akraRequestId": record.client_request.as_ref().map(|request| &request.id),
        "akraDelivery": if record.send_observed { "observed" } else if record.send_started || record.client_request.is_none() {
            "unknown"
        } else if record.status == "inProgress" { "queued" } else { "not_sent" },
        "akraApprovalClicks": record.approval_clicks,
        "status": record.status,
        "startedAt": record.started_at,
        "completedAt": record.completed_at,
        "durationMs": record.duration_ms,
        "error": record.error.as_deref().map(|stored| {
            let (message, text) = GoalText::sent(stored);
            json!({ "message": message, "goalText": text })
        }),
    })
}

/// `thread/start` 와 `thread/resume` 의 응답이다. 승인과 sandbox 는 Codex 의 것이 아니다. 도구는 ChatGPT 쪽에서
/// 실행되므로 sandbox 는 `externalSandbox` 로 알린다 (plan 37 §8).
pub(super) fn thread_session(thread_value: Value, cwd: &str) -> Value {
    json!({
        "thread": thread_value,
        "model": thread_value["model"].as_str().unwrap_or(MODEL_ID),
        "modelProvider": MODEL_PROVIDER,
        "cwd": cwd,
        "approvalPolicy": "never",
        "approvalsReviewer": "user",
        "sandbox": { "type": "externalSandbox" },
    })
}

/// The thread's choice once `turn/start` stored it. The client then shows the model and level it applies.
pub(super) fn thread_settings_updated(
    thread_id: &str,
    cwd: &str,
    model: &str,
    effort: &str,
) -> Value {
    notification(
        "thread/settings/updated",
        json!({
            "threadId": thread_id,
            "threadSettings": {
                "model": model,
                "modelProvider": MODEL_PROVIDER,
                "effort": effort,
                "cwd": cwd,
                "approvalPolicy": "never",
                "approvalsReviewer": "user",
                "sandboxPolicy": { "type": "externalSandbox" },
                "collaborationMode": {
                    "mode": "default",
                    "settings": { "model": model, "reasoning_effort": effort },
                },
            },
        }),
    )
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

/// Never offer an approval whose visible description would be truncated.
pub(super) fn approval_details_fit(card: &ApprovalCard) -> bool {
    card.app.chars().count() <= 200
        && card.tool.as_ref().is_none_or(|s| s.chars().count() <= 200)
        && card
            .details
            .as_ref()
            .is_none_or(|s| s.chars().count() <= 2000)
}

/// A ChatGPT tool approval card as the elicitation request the Akra thread already draws (plan 37 §5.3, C3).
/// The form has no fields: accept is "Allow once", decline and cancel are "Deny". The card text is page text.
pub(super) fn tool_approval_request(
    request_id: &str,
    thread_id: &str,
    turn_id: &str,
    card: &ApprovalCard,
) -> Value {
    let app = clip(&card.app, 200);
    let lead = match card.tool.as_deref() {
        Some(tool) => HostText::CallTool.with(&[&app, &clip(tool, 200)]),
        None => HostText::UseApp.with(&[&app]),
    };
    let details = card
        .details
        .as_deref()
        .filter(|details| !details.trim().is_empty())
        .map(|details| clip(details, 2000));
    let note = HostText::CardAnswer.with(&[]);
    let message = [Some(lead.english()), details.clone(), Some(note.english())]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n\n");
    json!({
        "jsonrpc": "2.0",
        "id": request_id,
        "method": "mcpServer/elicitation/request",
        "params": {
            "threadId": thread_id,
            "turnId": turn_id,
            "serverName": app,
            "environmentId": null,
            "mode": "form",
            "_meta": null,
            "message": message,
            "akraMessage": { "lead": lead, "details": details, "note": note },
            "requestedSchema": { "type": "object", "properties": {} },
        },
    })
}

/// Page text is untrusted and unbounded. Cut it at a character boundary.
fn clip(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

pub(super) fn reasoning(id: &str, summary: &[String]) -> Value {
    json!({ "type": "reasoning", "id": id, "summary": summary, "content": [] })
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
