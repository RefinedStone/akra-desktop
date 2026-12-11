use serde::Deserialize;
use serde_json::{Value, json};

use super::session::control_error;
use crate::application::port::outbound::interactive_turn_runtime_port::{
    WebConversationTarget, WebConversationThread, WebConversationTurnReceipt,
    WebConversationTurnRequest,
};
use crate::application::service::conversation_service::ConversationService;
use crate::domain::conversation::ConversationMessageKind;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadThread {
    thread_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InterruptTurn {
    thread_id: String,
    turn_id: String,
}

pub(super) fn handle(
    service: Option<&ConversationService>,
    id: Value,
    method: &str,
    text: &str,
) -> String {
    let unsupported = match method {
        "akra/web-conversation/submit"
        | "akra/web-conversation/read"
        | "akra/web-conversation/interrupt" => None,
        "akra/web-conversation/steer" => Some("active web turns do not accept steering"),
        "akra/web-conversation/fork" => Some("web conversations do not support forks"),
        _ => Some("unknown web conversation method"),
    };
    if let Some(reason) = unsupported {
        return control_error(id, -32601, reason);
    }
    let Some(service) = service else {
        return control_error(id, -32001, "web conversations are disabled");
    };
    let Ok(mut request) = serde_json::from_str::<Value>(text) else {
        return control_error(id, -32602, "invalid web conversation parameters");
    };
    let params = request["params"].take();
    let invalid_params =
        || control_error(id.clone(), -32602, "invalid web conversation parameters");
    let result = match method {
        "akra/web-conversation/submit" => {
            let Ok(request) = serde_json::from_value::<WebConversationTurnRequest>(params) else {
                return invalid_params();
            };
            submit(service, request).and_then(|receipt| Ok(serde_json::to_value(receipt)?))
        }
        "akra/web-conversation/read" => {
            let Ok(request) = serde_json::from_value::<ReadThread>(params) else {
                return invalid_params();
            };
            if request.thread_id.trim().is_empty() {
                return invalid_params();
            }
            service.load_web_thread(&request.thread_id).map(thread_view)
        }
        "akra/web-conversation/interrupt" => {
            let Ok(request) = serde_json::from_value::<InterruptTurn>(params) else {
                return invalid_params();
            };
            if request.thread_id.trim().is_empty() || request.turn_id.trim().is_empty() {
                return invalid_params();
            }
            service
                .request_turn_interrupt(&request.thread_id, &request.turn_id)
                .map(|()| json!({"accepted": true}))
        }
        _ => unreachable!("unknown methods were rejected above"),
    };
    match result {
        Ok(value) => json!({"jsonrpc":"2.0", "id":id, "result":value}).to_string(),
        Err(error) => control_error(id, -32000, &error.to_string()),
    }
}

fn submit(
    service: &ConversationService,
    mut request: WebConversationTurnRequest,
) -> anyhow::Result<WebConversationTurnReceipt> {
    if let WebConversationTarget::New {
        workspace, task_id, ..
    } = &mut request.target
    {
        anyhow::ensure!(
            std::path::Path::new(workspace.as_str()).is_absolute(),
            "expected an absolute workspace"
        );
        let target = crate::composition::production::repository_kernel_target(workspace)?;
        crate::composition::task_usage::validate_task(&target.workspace_root, task_id)?;
        *workspace = target.workspace_root;
    }
    service.submit_web_turn(request)
}

fn thread_view(thread: WebConversationThread) -> Value {
    let snapshot = thread.snapshot;
    let messages: Vec<Value> = snapshot.messages.into_iter().map(|message| {
        let kind = match message.kind {
            ConversationMessageKind::User => "user",
            ConversationMessageKind::Agent => "agent",
            ConversationMessageKind::Tool => "tool",
            ConversationMessageKind::Status => "status",
        };
        json!({"kind":kind, "text":message.text, "phase":message.phase, "itemId":message.item_id})
    }).collect();
    json!({
        "threadId": snapshot.thread_id,
        "title": snapshot.title,
        "workspace": (!snapshot.cwd.is_empty()).then_some(snapshot.cwd),
        "repositoryWorkspace": thread.repository_workspace,
        "taskId": thread.task_id,
        "provider": thread.provider,
        "toolHost": thread.tool_host,
        "pendingApproval": thread.pending_approval,
        "turns": thread.turns,
        "messages": messages,
        "warnings": snapshot.warnings,
    })
}
