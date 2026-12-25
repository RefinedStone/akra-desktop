//! The delegated chat driver of the local Desktop connection, offered to other hosts as a port
//! (plan 37 §5.2). It sends the plan 29 reverse RPC without a delegation ledger job, so it carries no
//! result callback. Delegation jobs keep their own path in `delegation.rs`.

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::delegation::Delegations;
use crate::application::port::outbound::agent_backend_port::{AgentBackendPort, Observation};
use crate::application::port::outbound::chat_page_driver_port::{
    ApprovalOutcome, ChatPageApproval, ChatPageDriverPort, ChatPageResult, ChatPageStatus,
    ChatPageStopScope, ChatPageStopState, ChatPageSubmit, NOT_CONNECTED,
};
use crate::domain::delegation::ChatSession;

impl ChatPageDriverPort for Delegations {
    fn web_host_id(&self) -> Option<String> {
        Delegations::web_host_id(self)
    }

    fn stop_host_id(&self) -> Option<String> {
        Delegations::stop_host_id(self)
    }

    fn account_id(&self) -> BoxFuture<'_, Option<String>> {
        Box::pin(Delegations::account_id(self))
    }

    fn status<'a>(&'a self, expected_account_id: Option<&'a str>) -> BoxFuture<'a, ChatPageStatus> {
        Box::pin(async move {
            if !self.has_driver() {
                return ChatPageStatus::unavailable(NOT_CONNECTED);
            }
            let params = expected_account_id
                .map_or_else(|| json!({}), |id| json!({"expectedAccountId": id}));
            self.call("status", params)
                .await
                .unwrap_or_else(|_| ChatPageStatus::unavailable("desktop_unavailable"))
        })
    }

    fn submit<'a>(&'a self, request: ChatPageSubmit<'a>) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(async move {
            let params = submit_params(&request);
            if let Some(host) = request.expected_web_host_id {
                self.submit_from_web_host(params, host).await
            } else {
                self.call("submit", params).await
            }
        })
    }

    fn observe<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<Observation>> {
        AgentBackendPort::observe(self, request_id)
    }

    fn read_result<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<ChatPageResult>> {
        Box::pin(async move { self.call("readResult", json!({"jobId": request_id})).await })
    }

    fn stop<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<()>> {
        AgentBackendPort::stop(self, request_id)
    }

    fn stop_bound<'a>(
        &'a self,
        scope: &'a ChatPageStopScope,
        account_id: &'a str,
    ) -> BoxFuture<'a, Result<ChatPageStopState>> {
        Box::pin(self.stop_page_turn(scope, account_id))
    }

    fn resolve_approval<'a>(
        &'a self,
        approval: ChatPageApproval<'a>,
    ) -> BoxFuture<'a, Result<ApprovalOutcome>> {
        Box::pin(self.resolve_page_approval(approval))
    }
}

fn submit_params(request: &ChatPageSubmit<'_>) -> Value {
    let mut params = json!({
        "jobId": request.request_id,
        "instruction": request.instruction,
        "session": match request.session {
            ChatSession::New => json!({"mode": "new"}),
            ChatSession::Continue { chat_url } => json!({"mode": "continue", "chatUrl": chat_url}),
        },
    });
    if let Some(previous) = request.previous_goal_turn {
        params["previousGoalTurn"] = json!(previous);
    }
    if let Some(account) = request.expected_account_id {
        params["expectedAccountId"] = json!(account);
    }
    if request.expected_web_host_id.is_some() {
        params["requireAccountMatch"] = json!(true);
    }
    if let Some(scope) = request.stop_scope {
        params["boundStopScope"] = json!(scope);
    }
    if let Some(model) = request.model {
        params["model"] = json!(model);
    }
    if let Some(effort) = request.effort {
        params["effort"] = json!(effort);
    }
    if let Some(connector) = request.connector {
        params["connector"] = json!({"name": connector.name, "appId": connector.app_id});
    }
    if !request.images.is_empty() {
        params["attachments"] = request
            .images
            .iter()
            .map(|image| json!({"mimeType": image.mime_type, "data": image.data}))
            .collect();
    }
    params
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use super::*;
    use crate::application::port::outbound::chat_page_driver_port::{
        ChatPageConnector, ChatPageImage,
    };

    #[tokio::test]
    async fn without_a_local_driver_the_status_says_not_connected() {
        let delegations = Delegations::default();
        let status = ChatPageDriverPort::status(&delegations, None).await;
        assert_eq!(status.backend.status.reason.as_deref(), Some(NOT_CONNECTED));
    }

    #[test]
    fn driver_status_preserves_the_retry_time() {
        let status: ChatPageStatus = serde_json::from_value(json!({
            "state": "unavailable", "reason": "rate_limited",
            "accountMatch": "match", "retryAt": 30_000
        }))
        .unwrap();
        assert_eq!(
            status.backend.status.reason.as_deref(),
            Some("rate_limited")
        );
        assert_eq!(status.retry_at, Some(30_000));
    }

    #[tokio::test]
    async fn submit_sends_the_session_without_a_delegation_callback() {
        let delegations = Arc::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = delegations.connection(outbox);
        let _ = driver.request(json!(1), "akra/delegationDriver/register");
        let session = ChatSession::Continue {
            chat_url: "https://chatgpt.com/c/00000000-0000-0000-0000-000000000001".into(),
        };
        let model = "model-switcher-gpt-6-thinking";
        let submit = {
            let delegations = delegations.clone();
            let session = session.clone();
            tokio::spawn(async move {
                ChatPageDriverPort::submit(
                    delegations.as_ref(),
                    ChatPageSubmit {
                        expected_web_host_id: None,
                        stop_scope: ChatPageStopScope::new("host", "hash", "thread", "goal-turn-1")
                            .as_ref(),
                        request_id: "goal-turn-1",
                        previous_goal_turn: Some("prior"),
                        instruction: "hello",
                        session: &session,
                        expected_account_id: Some("account"),
                        model: Some(model),
                        effort: Some(2),
                        connector: Some(&ChatPageConnector {
                            name: "Akra Tunnel".into(),
                            app_id: "connector_fixture".into(),
                        }),
                        images: &[ChatPageImage {
                            mime_type: "image/png".into(),
                            data: "iVBORw0KGgo=".into(),
                        }],
                    },
                )
                .await
            })
        };
        let tokio_tungstenite::tungstenite::Message::Text(text) =
            messages.recv().await.expect("a reverse request")
        else {
            panic!("expected a text frame");
        };
        let request: Value = serde_json::from_str(text.as_str()).unwrap();
        assert_eq!(request["method"], "akra/delegationDriver/submit");
        assert_eq!(
            request["params"],
            json!({
                "jobId": "goal-turn-1","instruction": "hello", "previousGoalTurn":"prior",
                "boundStopScope": {"version": 1, "webHostId": "host", "accountFingerprint": "hash",
                    "threadId": "thread", "turnId": "goal-turn-1"},
                "session": {"mode": "continue", "chatUrl": "https://chatgpt.com/c/00000000-0000-0000-0000-000000000001"},
                "expectedAccountId": "account", "model": "model-switcher-gpt-6-thinking", "effort": 2,
                "connector": {"name": "Akra Tunnel", "appId": "connector_fixture"},
                "attachments": [{"mimeType": "image/png", "data": "iVBORw0KGgo="}],
            })
        );
        let (id, response) = super::super::delegation::response(
            &json!({"jsonrpc": "2.0", "id": request["id"], "result": {"delivery": "sending", "phase": "unknown"}})
                .to_string(),
        )
        .unwrap();
        driver.answer(id, response);
        let observation = submit.await.unwrap().unwrap();
        assert_eq!(
            observation.delivery,
            crate::domain::delegation::Delivery::Sending
        );
    }
}
