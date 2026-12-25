//! Gateway 의 `akra/mcp/*` 처리이다 (plan 21 2단계). Gateway 는 hub 엔진(hub 전용 codex app-server)을 유지하고,
//! `akra mcp` 클라이언트의 조회와 호출을 그 엔진으로 처리한다. 엔진 호출은 블로킹이므로 요청마다 블로킹 작업으로
//! 돌린다. 접속의 읽기 고리는 기다리지 않는다. 엔진은 요청을 하나씩 처리한다.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use super::recorder::{RecordDirection, SessionRecording};
use crate::application::port::inbound::mcp_write_approval_inbox_port::{
    McpWriteApprovalEvent, McpWriteApprovalInboxPort, McpWriteApprovalSubscription,
};
use crate::application::port::outbound::mcp_hub_backend_port::McpHubBackendPort;
use crate::domain::mcp_hub::{
    MCP_HUB_GATEWAY_CALL, MCP_HUB_GATEWAY_CATALOGS, MCP_HUB_GATEWAY_OTHER_HUB,
    MCP_HUB_GATEWAY_RELOAD, MCP_HUB_GATEWAY_STATUSES, MCP_HUB_GATEWAY_WRITE_APPROVAL_ANSWER,
    MCP_HUB_GATEWAY_WRITE_APPROVAL_REQUESTED, MCP_HUB_GATEWAY_WRITE_APPROVAL_RESOLVED,
};

pub(super) use crate::domain::mcp_hub::MCP_HUB_GATEWAY_METHOD_PREFIX as MCP_METHOD_PREFIX;
pub(super) use crate::domain::mcp_hub::MCP_HUB_GATEWAY_WRITE_APPROVAL_SUBSCRIBE as MCP_WRITE_APPROVAL_SUBSCRIBE;

const JSON_RPC_METHOD_NOT_FOUND: i64 = -32601;
const JSON_RPC_INVALID_PARAMS: i64 = -32602;
const MCP_HUB_ERROR: i64 = -32000;

/// Gateway 가 유지하는 hub 엔진과 그 hub 폴더이다. 다른 hub 폴더의 요청은 처리하지 않는다.
pub(crate) struct GatewayMcpHub {
    home: String,
    backend: Arc<dyn McpHubBackendPort>,
    write_approvals: Option<Arc<dyn McpWriteApprovalInboxPort>>,
}

impl GatewayMcpHub {
    pub(crate) fn new(home: String, backend: Arc<dyn McpHubBackendPort>) -> Self {
        Self {
            home,
            backend,
            write_approvals: None,
        }
    }

    pub(crate) fn with_write_approvals(
        mut self,
        approvals: Arc<dyn McpWriteApprovalInboxPort>,
    ) -> Self {
        self.write_approvals = Some(approvals);
        self
    }

    /// local 접속 하나가 쓰기 승인 요청을 받는다. 돌려준 값을 버리면(접속이 끝나면) 받지 않는다.
    fn subscribe_write_approvals(
        &self,
        outbox: mpsc::Sender<Message>,
    ) -> Option<McpWriteApprovalSubscription> {
        let approvals = self.write_approvals.as_ref()?;
        Some(approvals.subscribe(Box::new(move |event| {
            let notification = match event {
                McpWriteApprovalEvent::Requested {
                    id,
                    server,
                    tool,
                    arguments,
                } => json!({
                    "jsonrpc": "2.0",
                    "method": MCP_HUB_GATEWAY_WRITE_APPROVAL_REQUESTED,
                    "params": { "id": id, "server": server, "tool": tool, "arguments": arguments },
                }),
                McpWriteApprovalEvent::Resolved { id } => json!({
                    "jsonrpc": "2.0",
                    "method": MCP_HUB_GATEWAY_WRITE_APPROVAL_RESOLVED,
                    "params": { "id": id },
                }),
            };
            // A full outbox drops this notice; the request then times out and the tool does not run.
            let _ = outbox.try_send(Message::text(notification.to_string()));
        })))
    }

    /// `akra/mcp/writeApproval/subscribe` 의 답이다. 승인 카드를 띄우는 Desktop 만 이 요청을 보낸다. 쓰기 도구를
    /// 부르는 `akra mcp` 접속은 보내지 않으므로 승인자로 세지 않는다. 접속이 끝나면 `subscription` 도 끝난다.
    pub(super) fn subscribe_response(
        hub: Option<&Self>,
        id: Value,
        outbox: &mpsc::Sender<Message>,
        subscription: &mut Option<McpWriteApprovalSubscription>,
    ) -> String {
        *subscription = hub.and_then(|hub| hub.subscribe_write_approvals(outbox.clone()));
        json!({ "jsonrpc": "2.0", "id": id, "result": { "subscribed": subscription.is_some() } })
            .to_string()
    }

    /// Gateway 의 한가한 커널 정리 주기에 함께 부른다.
    pub(super) fn release_if_idle(&self) {
        self.backend.release_if_idle();
    }

    /// Gateway 가 멈출 때 엔진을 내린다.
    pub(super) fn shutdown(&self) {
        if let Err(error) = self.backend.reload() {
            tracing::warn!(error = %format!("{error:#}"), "MCP hub engine shutdown failed");
        }
    }
}

#[derive(Deserialize)]
struct RequestEnvelope {
    #[serde(default)]
    params: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HubParams {
    // `akra mcp` 는 자기 hub 폴더를 싣는다. Desktop 은 싣지 않고 자기 Gateway 의 hub 를 쓴다.
    #[serde(default)]
    hub_home: Option<String>,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    arguments: Option<Value>,
    /// 쓰기 승인 답의 요청 id 와 허락이다.
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    approve: Option<bool>,
}

/// 요청 하나를 블로킹 작업으로 처리하고 답을 접속의 보내기 함으로 보낸다.
pub(super) fn spawn_request(
    hub: Arc<GatewayMcpHub>,
    id: Value,
    method: String,
    text: String,
    outbox: mpsc::Sender<Message>,
    recording: Option<Arc<SessionRecording>>,
) {
    super::lifecycle::spawn(async move {
        let fallback_id = id.clone();
        let caller = outbox.clone();
        let response = super::lifecycle::spawn_blocking(move || {
            respond(&hub, id, &method, &text, &|| caller.is_closed())
        })
        .await
        .unwrap_or_else(|_| {
            error_response(fallback_id, MCP_HUB_ERROR, "the MCP hub request stopped")
        });
        if let Some(recording) = &recording {
            recording.record(RecordDirection::Gateway, &response);
        }
        let _ = outbox.send(Message::text(response)).await;
    });
}

fn respond(
    hub: &GatewayMcpHub,
    id: Value,
    method: &str,
    text: &str,
    caller_left: &dyn Fn() -> bool,
) -> String {
    let params = match serde_json::from_str::<RequestEnvelope>(text)
        .ok()
        .and_then(|envelope| serde_json::from_value::<HubParams>(envelope.params).ok())
    {
        Some(params) => params,
        None => return error_response(id, JSON_RPC_INVALID_PARAMS, "`params` must be an object"),
    };
    if params
        .hub_home
        .as_ref()
        .is_some_and(|hub_home| *hub_home != hub.home)
    {
        return error_response(
            id,
            MCP_HUB_GATEWAY_OTHER_HUB,
            "this gateway serves a different MCP hub",
        );
    }
    let result = match method {
        MCP_HUB_GATEWAY_CATALOGS => hub
            .backend
            .tool_catalogs()
            .map(|catalogs| json!({"catalogs":catalogs})),
        MCP_HUB_GATEWAY_STATUSES => hub
            .backend
            .server_statuses(params.server.as_deref())
            .and_then(|statuses| Ok(json!({ "statuses": serde_json::to_value(statuses)? }))),
        MCP_HUB_GATEWAY_CALL => {
            let (Some(server), Some(tool)) = (params.server, params.tool) else {
                return error_response(
                    id,
                    JSON_RPC_INVALID_PARAMS,
                    "`server` and `tool` are required",
                );
            };
            let arguments = params.arguments.unwrap_or_else(|| json!({}));
            hub.backend
                .call_tool_for(&server, &tool, arguments, caller_left)
        }
        MCP_HUB_GATEWAY_WRITE_APPROVAL_ANSWER => {
            let (Some(request), Some(approve), Some(approvals)) =
                (params.id, params.approve, hub.write_approvals.as_ref())
            else {
                return error_response(
                    id,
                    JSON_RPC_INVALID_PARAMS,
                    "`id` and `approve` are required",
                );
            };
            Ok(json!({ "accepted": approvals.answer(&request, approve) }))
        }
        MCP_HUB_GATEWAY_RELOAD => hub
            .backend
            .reload()
            .and_then(|()| hub.backend.invalidate_tool_catalogs())
            .map(|()| json!({})),
        _ => {
            return error_response(
                id,
                JSON_RPC_METHOD_NOT_FOUND,
                &format!("unknown gateway method `{method}`"),
            );
        }
    };
    match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
        Err(error) => error_response(id, MCP_HUB_ERROR, &format!("{error:#}")),
    }
}

fn error_response(id: Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::mcp_hub::{McpHubServerSpec, McpHubServerStatus, McpHubToolCatalog};
    use anyhow::Result;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeBackend {
        reloads: Mutex<usize>,
        invalidations: Mutex<usize>,
        calls: Mutex<Vec<(String, String, Value)>>,
        callers_left: Mutex<Vec<bool>>,
    }

    impl McpHubBackendPort for FakeBackend {
        fn tool_catalogs(&self) -> Result<Vec<McpHubToolCatalog>> {
            Ok(vec![McpHubToolCatalog {
                name: "cached".into(),
                tools: vec![],
            }])
        }
        fn invalidate_tool_catalogs(&self) -> Result<()> {
            *self.invalidations.lock().unwrap() += 1;
            Ok(())
        }
        fn registered_servers(&self) -> Result<Vec<McpHubServerSpec>> {
            Ok(vec![])
        }
        fn register_server(&self, _spec: &McpHubServerSpec) -> Result<()> {
            Ok(())
        }
        fn unregister_server(&self, _name: &str) -> Result<bool> {
            Ok(false)
        }
        fn server_statuses(&self, only: Option<&str>) -> Result<Vec<McpHubServerStatus>> {
            Ok(vec![McpHubServerStatus {
                name: only.unwrap_or("all").to_string(),
                auth: "oAuth".into(),
                connection: "connected".into(),
                tools: vec![],
                error: None,
            }])
        }
        fn call_tool(&self, server: &str, tool: &str, arguments: Value) -> Result<Value> {
            if tool == "explode" {
                anyhow::bail!("tool exploded");
            }
            self.calls
                .lock()
                .unwrap()
                .push((server.into(), tool.into(), arguments));
            Ok(json!({ "content": [] }))
        }
        fn call_tool_for(
            &self,
            server: &str,
            tool: &str,
            arguments: Value,
            caller_left: &dyn Fn() -> bool,
        ) -> Result<Value> {
            self.callers_left.lock().unwrap().push(caller_left());
            self.call_tool(server, tool, arguments)
        }
        fn login(&self, _server: &str, _on_url: &mut dyn FnMut(&str)) -> Result<()> {
            Ok(())
        }
        fn reload(&self) -> Result<()> {
            *self.reloads.lock().unwrap() += 1;
            Ok(())
        }
    }

    fn hub() -> (GatewayMcpHub, Arc<FakeBackend>) {
        let backend = Arc::new(FakeBackend::default());
        (
            GatewayMcpHub::new("/home/.akra/mcp-hub".into(), backend.clone()),
            backend,
        )
    }

    fn request(method: &str, params: Value) -> String {
        json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }).to_string()
    }

    fn answer(hub: &GatewayMcpHub, method: &str, params: Value) -> Value {
        let text = request(method, params);
        serde_json::from_str(&respond(hub, json!(7), method, &text, &|| false)).unwrap()
    }

    #[tokio::test]
    async fn a_call_knows_that_its_connection_closed() {
        let (hub, backend) = hub();
        let hub = Arc::new(hub);
        let call = |outbox| {
            let method = MCP_HUB_GATEWAY_CALL.to_string();
            let text = request(&method, json!({ "server": "notion", "tool": "search" }));
            spawn_request(hub.clone(), json!(7), method, text, outbox, None);
        };
        let (outbox, mut answers) = mpsc::channel(1);
        call(outbox.clone());
        answers.recv().await.unwrap();
        drop(answers);
        call(outbox);
        while backend.callers_left.lock().unwrap().len() < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(*backend.callers_left.lock().unwrap(), [false, true]);
    }

    #[test]
    fn statuses_and_calls_run_on_the_resident_backend() {
        let (hub, backend) = hub();
        let statuses = answer(
            &hub,
            MCP_HUB_GATEWAY_STATUSES,
            json!({ "hubHome": "/home/.akra/mcp-hub", "server": "notion" }),
        );
        assert_eq!(statuses["id"], 7);
        assert_eq!(statuses["result"]["statuses"][0]["name"], "notion");

        let call = answer(
            &hub,
            MCP_HUB_GATEWAY_CALL,
            json!({ "hubHome": "/home/.akra/mcp-hub", "server": "notion", "tool": "search", "arguments": { "query": "x" } }),
        );
        assert_eq!(call["result"], json!({ "content": [] }));
        assert_eq!(backend.calls.lock().unwrap()[0].2["query"], "x");

        let reload = answer(
            &hub,
            MCP_HUB_GATEWAY_RELOAD,
            json!({ "hubHome": "/home/.akra/mcp-hub" }),
        );
        assert_eq!(reload["result"], json!({}));
        assert_eq!(*backend.reloads.lock().unwrap(), 1);
        assert_eq!(*backend.invalidations.lock().unwrap(), 1);
        hub.shutdown();
        assert_eq!(*backend.reloads.lock().unwrap(), 2);
        assert_eq!(*backend.invalidations.lock().unwrap(), 1);
    }

    #[test]
    fn catalogs_do_not_claim_live_authentication_state() {
        let (hub, _) = hub();
        let result = answer(&hub, MCP_HUB_GATEWAY_CATALOGS, json!({}));
        assert_eq!(
            result["result"],
            json!({"catalogs":[{"name":"cached","tools":[]}]})
        );
    }

    #[test]
    fn requests_without_a_hub_home_use_this_gateway_hub() {
        let (hub, backend) = hub();
        let call = answer(
            &hub,
            MCP_HUB_GATEWAY_CALL,
            json!({ "server": "notion", "tool": "search", "arguments": {} }),
        );
        assert_eq!(call["result"], json!({ "content": [] }));
        assert_eq!(backend.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn other_hubs_missing_params_and_unknown_methods_are_rejected() {
        let (hub, backend) = hub();
        let other = answer(
            &hub,
            MCP_HUB_GATEWAY_CALL,
            json!({ "hubHome": "/other", "server": "a", "tool": "b" }),
        );
        assert_eq!(other["error"]["code"], MCP_HUB_GATEWAY_OTHER_HUB);
        let not_object = answer(&hub, MCP_HUB_GATEWAY_CALL, json!("not an object"));
        assert_eq!(not_object["error"]["code"], JSON_RPC_INVALID_PARAMS);
        let no_tool = answer(
            &hub,
            MCP_HUB_GATEWAY_CALL,
            json!({ "hubHome": "/home/.akra/mcp-hub", "server": "a" }),
        );
        assert_eq!(no_tool["error"]["code"], JSON_RPC_INVALID_PARAMS);
        let unknown = answer(
            &hub,
            "akra/mcp/other",
            json!({ "hubHome": "/home/.akra/mcp-hub" }),
        );
        assert_eq!(unknown["error"]["code"], JSON_RPC_METHOD_NOT_FOUND);
        assert!(backend.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn backend_errors_become_hub_errors() {
        let (hub, _) = hub();
        let failed = answer(
            &hub,
            MCP_HUB_GATEWAY_CALL,
            json!({ "hubHome": "/home/.akra/mcp-hub", "server": "a", "tool": "explode" }),
        );
        assert_eq!(failed["error"]["code"], MCP_HUB_ERROR);
        assert!(
            failed["error"]["message"]
                .as_str()
                .unwrap()
                .contains("tool exploded")
        );
    }
}
