//! Bound kernel requests and the compatibility WebSocket share the same shim store and runner.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::store::WebTaskScope;
use super::{ChatgptShimGatewayUpstream, lock, spawn_turns};
use crate::application::port::conversation_stream::ConversationStreamSender;
use crate::application::port::outbound::interactive_turn_runtime_port::{
    ConversationRuntimeCapabilities, InteractiveTurnRuntimePort, RuntimeFeatureSupport,
    WebConversationAction, WebConversationApprovalRequest, WebConversationTarget,
    WebConversationThread, WebConversationToolHost, WebConversationTurnReceipt,
    WebConversationTurnRequest, WebConversationTurnState, WebToolAdvisory, WebToolAdvisoryTrust,
    WebToolExecution, WebToolObservation,
};
use crate::domain::conversation::{
    ConversationControlSupport, ConversationRuntimeControlTruth, ConversationSnapshot,
    ConversationTurnOptions,
};
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;

impl ChatgptShimGatewayUpstream {
    fn runtime_request(
        &self,
        method: &str,
        params: Value,
        scope: Option<WebTaskScope>,
    ) -> Result<Value> {
        tokio::runtime::Handle::try_current()
            .context("web execution requires the Gateway runtime")?;
        self.resume_saved_turns();
        let (response, started) = lock(&self.state).handle_runtime_request(method, &params, scope);
        spawn_turns(&self.state, &self.links, started);
        response
    }
}

impl InteractiveTurnRuntimePort for ChatgptShimGatewayUpstream {
    fn runtime_capabilities(&self) -> ConversationRuntimeCapabilities {
        ConversationRuntimeCapabilities {
            runtime_namespace: "chatgpt-web".to_string(),
            start: RuntimeFeatureSupport::supported("web", "requires a bound request ID"),
            resume: RuntimeFeatureSupport::supported(
                "web",
                "requires the original account and tool host",
            ),
            interrupt: RuntimeFeatureSupport::supported(
                "turn",
                "requests a stop from the Web Host",
            ),
            steer: RuntimeFeatureSupport::Unsupported {
                reason: "active web turns do not accept steering".into(),
            },
            ..ConversationRuntimeCapabilities::default()
        }
    }

    fn runtime_control_truth(&self) -> ConversationRuntimeControlTruth {
        ConversationRuntimeControlTruth::new(
            ConversationControlSupport::ManualHandoff,
            ConversationControlSupport::RuntimeNative,
        )
    }

    fn submit_web_turn(
        &self,
        request: WebConversationTurnRequest,
    ) -> Result<WebConversationTurnReceipt> {
        let approval_handoff = request.approval_handoff.map(|handoff| match handoff {
            crate::application::port::outbound::interactive_turn_runtime_port::WebConversationApprovalHandoff::ChatgptPoc => "chatgpt_poc",
        });
        let thread_id = match request.target {
            WebConversationTarget::New {
                workspace,
                task_id,
                tool_host_id,
                execution_cwd,
            } => {
                anyhow::ensure!(
                    std::path::Path::new(&workspace).is_absolute(),
                    "expected an absolute workspace"
                );
                anyhow::ensure!(
                    !task_id.trim().is_empty() && task_id.len() <= 256,
                    "expected a task ID"
                );
                anyhow::ensure!(
                    tool_host_id.is_none() || approval_handoff.is_some(),
                    "tool turns require approvalHandoff: chatgpt_poc"
                );
                let cwd = execution_cwd.as_deref().unwrap_or(&workspace);
                let opened = self.runtime_request(
                    "thread/start",
                    json!({"cwd": cwd, "akraToolHost": tool_host_id, "requestKey": request.request_id}),
                    Some(WebTaskScope { task_id, workspace }),
                )?;
                opened["thread"]["id"]
                    .as_str()
                    .context("web thread missing")?
                    .to_owned()
            }
            WebConversationTarget::Existing { thread_id } => thread_id,
        };
        let mut input = vec![json!({"type": "text", "text": request.prompt, "text_elements": []})];
        input.extend(request.images.iter().map(|image| {
            json!({"type": "image", "url": format!("data:{};base64,{}", image.mime_type, image.data)})
        }));
        let mut params =
            json!({"threadId": thread_id, "requestKey": request.request_id, "input": input});
        if let Some(handoff) = approval_handoff {
            params["akraApprovalHandoff"] = json!(handoff);
        }
        if let Some(model) = request.model {
            params["model"] = json!(model);
        }
        if let Some(effort) = request.reasoning_effort {
            params["effort"] = json!(effort);
        }
        let result = self.runtime_request("turn/start", params, None)?;
        turn_receipt(&thread_id, &result["turn"])
    }

    fn load_conversation_snapshot(&self, thread_id: &str) -> Result<ConversationSnapshot> {
        Ok(self.load_web_thread(thread_id)?.snapshot)
    }

    fn load_web_thread(&self, thread_id: &str) -> Result<WebConversationThread> {
        let mut result = self.runtime_request(
            "thread/read",
            json!({ "threadId": thread_id, "includeTurns": true }),
            None,
        )?;
        let mut thread = result["thread"].take();
        let turns = thread["turns"]
            .as_array()
            .context("web turns missing")?
            .iter()
            .map(|turn| turn_receipt(thread_id, turn))
            .collect::<Result<_>>()?;
        let tool_host = serde_json::from_value(thread["akraExecution"]["toolHost"].take())?;
        let pending_approval = serde_json::from_value(thread["akraPendingApproval"].take())?;
        let task_scope: Option<WebTaskScope> =
            serde_json::from_value(thread["akraExecution"]["taskScope"].take())?;
        if thread["akraExecution"]["workspace"].is_null() {
            // Remote execution has no local workspace, even though the compatibility wire has a cwd.
            thread["cwd"] = json!("");
        }
        let (task_id, repository_workspace) = task_scope.map_or((None, None), |scope| {
            (Some(scope.task_id), Some(scope.workspace))
        });
        Ok(WebConversationThread {
            provider: super::wire::MODEL_PROVIDER.to_string(),
            snapshot: crate::adapter::outbound::app_server::decode_conversation_snapshot(thread)?,
            task_id,
            repository_workspace,
            tool_host,
            turns,
            pending_approval,
        })
    }

    fn request_stop_all_sessions(&self) -> Result<()> {
        bail!("web interrupts require a thread and turn ID")
    }

    fn request_web_approval(&self, request: WebConversationApprovalRequest) -> Result<()> {
        self.runtime_request(
            "approval/request",
            json!({"threadId":request.thread_id,"turnId":request.turn_id,
                "approvalId":request.approval_id,"choice":request.choice}),
            None,
        )?;
        Ok(())
    }

    fn request_turn_interrupt(&self, thread_id: &str, turn_id: &str) -> Result<()> {
        anyhow::ensure!(!turn_id.is_empty(), "web interrupts require a turn ID");
        self.runtime_request(
            "turn/interrupt",
            json!({"threadId": thread_id, "turnId": turn_id}),
            None,
        )?;
        Ok(())
    }

    fn run_new_thread_stream(
        &self,
        _: &str,
        _: &str,
        _: &[String],
        _: ConversationTurnOptions,
        _: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        bail!("web turns require the bound submission interface")
    }

    fn run_turn_stream(
        &self,
        _: &str,
        _: &str,
        _: &[String],
        _: ConversationTurnOptions,
        _: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        bail!("web turns require the bound submission interface")
    }
}

fn turn_receipt(thread_id: &str, turn: &Value) -> Result<WebConversationTurnReceipt> {
    let error = turn["error"]["message"].as_str();
    Ok(WebConversationTurnReceipt {
        thread_id: thread_id.to_owned(),
        turn_id: turn["id"].as_str().context("web turn missing")?.to_owned(),
        request_id: turn["akraRequestId"].as_str().map(str::to_owned),
        delivery: serde_json::from_value(turn["akraDelivery"].clone())?,
        state: match turn["status"].as_str() {
            Some("inProgress") => WebConversationTurnState::Running,
            Some("completed") => WebConversationTurnState::Completed,
            Some("interrupted") => WebConversationTurnState::Interrupted,
            Some("failed") => WebConversationTurnState::Failed,
            _ => bail!("unknown web turn state"),
        },
        error: error.map(str::to_owned),
        web_host_id: turn["akraWebHostId"].as_str().map(str::to_owned),
        action_required: (error == Some("web_execution_login_required"))
            .then_some(WebConversationAction::SignIn),
        tool_observations: turn["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(tool_observation)
            .collect(),
    })
}

fn tool_observation(item: &Value) -> Option<WebToolObservation> {
    if item["type"] != "mcpToolCall" || item["akraExecution"] != "chatgptExecutionUnverified" {
        return None;
    }
    let id = item["id"].as_str()?;
    let app = item["server"].as_str()?;
    let tool = item["tool"].as_str()?;
    let tool_host =
        serde_json::from_value::<Option<WebConversationToolHost>>(item["akraToolHost"].clone())
            .ok()
            .flatten()
            .filter(|host| matches!(host.location.as_str(), "local" | "remote"));
    let observation = &item["akraObservation"];
    let advisory = match observation["outcome"].as_str() {
        Some(
            outcome @ ("ok" | "process_failed" | "process_timeout" | "process_running"
            | "tool_error" | "protocol_error" | "exception"),
        ) if observation["trust"] == "localAdvisory"
            && item["akraRecordAnswered"] != false
            && tool_host
                .as_ref()
                .is_none_or(|host| host.location == "local") =>
        {
            Some(WebToolAdvisory {
                trust: WebToolAdvisoryTrust::LocalAdvisory,
                outcome: outcome.to_owned(),
                duration_ms: observation["durationMs"].as_u64(),
                exit_code: observation["exitCode"].as_i64(),
            })
        }
        _ => None,
    };
    Some(WebToolObservation {
        item_id: id.to_owned(),
        app: app.to_owned(),
        tool: tool.to_owned(),
        tool_host,
        record_answered: item["akraRecordAnswered"].as_bool(),
        execution: WebToolExecution::ChatgptExecutionUnverified,
        observation: advisory,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_tool_observations_show_advisory_facts_without_certifying_execution() {
        let mut item = json!({
            "type": "mcpToolCall", "id": "tool-1", "server": "fixture", "tool": "read",
            "akraExecution": "chatgptExecutionUnverified", "akraRecordAnswered": true,
            "akraToolHost": { "id":"windows", "label":"Windows", "location":"local" },
            "akraObservation": { "trust":"localAdvisory", "outcome":"ok", "durationMs":50, "exitCode":0 },
            "arguments": { "path": "fixture-sensitive-argument" },
            "result": { "token": "fixture-sensitive-token" },
        });
        let view = serde_json::to_value(tool_observation(&item).unwrap()).unwrap();
        assert_eq!(
            view,
            json!({
                "itemId":"tool-1", "app":"fixture", "tool":"read",
                "toolHost":{"id":"windows", "label":"Windows", "location":"local"},
                "recordAnswered":true, "execution":"chatgptExecutionUnverified",
                "observation":{"trust":"localAdvisory", "outcome":"ok", "durationMs":50, "exitCode":0},
            })
        );

        item["akraToolHost"]["location"] = json!("remote");
        assert!(tool_observation(&item).unwrap().observation.is_none());
        item["akraToolHost"]["location"] = json!("local");
        item["akraRecordAnswered"] = json!(false);
        assert!(tool_observation(&item).unwrap().observation.is_none());
        item["akraRecordAnswered"] = json!(true);
        item["akraObservation"]["trust"] = json!("verified");
        assert!(tool_observation(&item).unwrap().observation.is_none());
    }
}
