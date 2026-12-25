//! Same ChatGPT host as ADE, via an owner-checked Gateway. No arbitrary endpoint,
//! credentials, fallback host, local journal access, or retry on a lost response.
use super::{CONNECT_TIMEOUT, ERROR_METHOD_NOT_FOUND, answer, response, send};
use crate::application::port::goal_protocol::{Request, VERSION};
use crate::domain::kernel_spec::KernelCallError;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::WebSocketStream;

pub fn request(request: Request) -> Result<Value> {
    let endpoint = crate::gateway_endpoint::client_endpoint()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let expires = tokio::time::Instant::now() + CONNECT_TIMEOUT;
            let mut socket = tokio::time::timeout_at(expires, async {
                let stream = crate::private_ipc::connect_owner_checked(&endpoint, expires).await?;
                let (socket, _) =
                    tokio_tungstenite::client_async("ws://localhost/host/chatgpt-poc", stream)
                        .await?;
                Ok::<_, anyhow::Error>(socket)
            })
            .await
            .context("goal Gateway connection timed out")?
            .context("goal Gateway unavailable")?;
            tokio::time::timeout(Duration::from_secs(30), over_socket(&mut socket, request))
                .await
                .context("goal response timed out; reconcile before retrying")?
        })
}

async fn call<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    id: i64,
    method: &str,
    params: Value,
) -> Result<Value> {
    send(socket, id, method, params).await?;
    answer(response(socket, id, &mut false).await?)
}

// Keep the numeric RPC code for machine callers, but never echo a host diagnostic
// (or its error data) in the narrower status view.
async fn call_status<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    id: i64,
    method: &str,
    params: Value,
) -> Result<Value> {
    call(socket, id, method, params).await.map_err(|error| {
        if let Some(rejection) = error.downcast_ref::<KernelCallError>() {
            let message = match rejection.code {
                ERROR_METHOD_NOT_FOUND => "goal status requires a compatible Gateway",
                _ => "Gateway refused goal status; check `akra web status`",
            };
            KernelCallError {
                code: rejection.code,
                message: message.to_owned(),
            }
            .into()
        } else {
            anyhow::anyhow!(
                "goal status Gateway reply unavailable or invalid; check `akra web status`"
            )
        }
    })
}

fn find<'a>(snapshot: &'a Value, id: &str) -> Result<&'a Value> {
    snapshot["goals"]
        .as_array()
        .context("invalid goal snapshot")?
        .iter()
        .find(|g| g["id"] == id)
        .context("goal not found in the host response")
}

// Project the same host snapshot as ADE, without forwarding a task, event, URL,
// free-text explanation, account or capacity token to a status reader.
fn status(snapshot: &Value, id: &str) -> Result<Value> {
    use crate::domain::goal::{Phase, RecoveryAction, RecoveryState};
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Recovery {
        state: RecoveryState,
        next_action: RecoveryAction,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fields<'a> {
        thread_id: &'a str,
        revision: u64,
        phase: Phase,
        index: usize,
        tasks: Vec<serde::de::IgnoredAny>,
        has_active: bool,
        process_unconfirmed: bool,
        pending_evidence: bool,
        recovery: Option<Recovery>,
    }

    let mut matches = snapshot["goals"]
        .as_array()
        .context("invalid goal snapshot")?
        .iter()
        .filter(|g| g["id"] == id);
    let selected = matches
        .next()
        .context("goal not found in the host response")?;
    ensure!(
        matches.next().is_none(),
        "ambiguous goal id in the host response"
    );
    let goal = Fields::deserialize(selected).map_err(|_| anyhow::anyhow!("invalid goal status"))?;
    ensure!(
        (1..=256).contains(&goal.thread_id.len())
            && goal
                .thread_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "invalid goal thread id"
    );
    let total = goal.tasks.len();
    let recovery = goal
        .recovery
        .map(|r| json!({"state":r.state,"nextAction":r.next_action}));
    Ok(json!({
        "id":id, "threadId":goal.thread_id, "revision":goal.revision, "phase":goal.phase,
        "completed":goal.index.min(total), "total":total, "hasActive":goal.has_active,
        "processUnconfirmed":goal.process_unconfirmed, "pendingEvidence":goal.pending_evidence,
        "recovery":recovery
    }))
}

async fn ready<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    id: i64,
    thread: &Value,
) -> Result<()> {
    let thread = thread
        .as_str()
        .filter(|v| !v.is_empty())
        .context("missing goal thread")?;
    let value = call(socket, id, "goal/readiness", json!({"threadId":thread})).await?;
    ensure!(
        value["state"] == "ready",
        "goal dispatch refused: {}",
        value["state"]
    );
    Ok(())
}

pub async fn over_socket<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    request: Request,
) -> Result<Value> {
    // A legacy host can ignore requestKey and model selection. Never probe with a write.
    let capabilities = if matches!(&request, Request::Status(_)) {
        call_status(socket, 1, "goal/capabilities", json!({})).await?
    } else {
        call(socket, 1, "goal/capabilities", json!({}))
            .await
            .context("goal controls require a compatible Gateway")?
    };
    ensure!(
        capabilities["version"] == VERSION && capabilities["backendId"] == "chatgpt-poc",
        "unsupported goal Gateway version or backend"
    );
    let params = match request {
        Request::Models => return call(socket, 2, "model/list", json!({})).await,
        Request::ToolHosts => return call(socket, 2, "toolHost/list", json!({})).await,
        Request::Threads => return call(socket, 2, "thread/list", json!({})).await,
        Request::Readiness(thread) => {
            return call(socket, 2, "goal/readiness", json!({"threadId":thread})).await;
        }
        Request::CreateThread(p) => {
            let result = call(socket, 2, "thread/start", p).await?;
            ensure!(
                result["thread"]["id"].is_string(),
                "missing created thread id"
            );
            return Ok(result);
        }
        Request::Thread(thread) => {
            let result = call(
                socket,
                2,
                "thread/resume",
                json!({"threadId":thread, "excludeTurns":true}),
            )
            .await?;
            ensure!(result["thread"]["id"] == thread, "unexpected goal thread");
            return Ok(result);
        }
        Request::Status(id) => {
            let result = call_status(socket, 2, "goal/control", json!({"action":"list"})).await?;
            return status(&result, &id);
        }
        Request::List | Request::Decisions(_) => {
            let result = call(socket, 2, "goal/control", json!({"action":"list"})).await?;
            ensure!(result["goals"].is_array(), "invalid goal snapshot");
            if let Request::Decisions(id) = request {
                let g = find(&result, &id)?;
                return Ok(
                    json!({"id":id, "threadId":g["threadId"], "revision":g["revision"],
                    "decisionQuestion":g["decisionQuestion"], "decisions":g.get("decisions").cloned().unwrap_or(json!([]))}),
                );
            }
            return Ok(result);
        }
        Request::Control(p) => p,
    };
    let plan = params["action"] == "plan";
    let id = params[if plan { "requestId" } else { "id" }]
        .as_str()
        .context("missing goal id")?
        .to_owned();
    if plan {
        // An older host ignores the field and would pass the person-checked criteria (#3706).
        ensure!(
            params["verified"] != true || capabilities["verifiedGoals"] == true,
            "this Gateway does not support verified goals; nothing was sent"
        );
        // The host validates and binds its private account in one admission. Two
        // requests would allow the browser and bearer to switch together between them.
        let result = call(socket, 2, "goal/plan", params).await?;
        find(&result, &id)?;
        return Ok(result);
    }
    let requires_ready = match params["action"].as_str() {
        Some("pause" | "stop" | "cancel" | "check") => false,
        Some("auto" | "autoHandoff") => params["enabled"] == true,
        _ => true,
    };
    if requires_ready {
        // A caller cannot substitute a different thread for the account check. The service,
        // not this snapshot, owns revision checks and replay of an already accepted key.
        let book = call(socket, 2, "goal/control", json!({"action":"list"})).await?;
        let goal = find(&book, &id)?;
        ready(socket, 3, &goal["threadId"]).await?;
        if params["action"] == "handoff" {
            ready(socket, 4, &params["threadId"]).await?;
        }
    }
    let result = call(socket, 5, "goal/control", params).await?;
    find(&result, &id)?;
    ensure!(
        result["replayed"].is_boolean(),
        "missing keyed goal receipt"
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    #[tokio::test]
    async fn a_verified_goal_is_never_sent_to_a_host_that_ignores_the_choice() {
        let (client, server) = tokio::io::duplex(4096);
        let host = tokio::spawn(async move {
            let mut socket = tokio_tungstenite::accept_async(server).await.unwrap();
            let asked = socket.next().await.unwrap().unwrap();
            let asked: Value = serde_json::from_str(asked.to_text().unwrap()).unwrap();
            assert_eq!(asked["method"], "goal/capabilities");
            let old = json!({"id": asked["id"],
                "result": {"version": VERSION, "backendId": "chatgpt-poc", "announcesChanges": true}});
            socket.send(Message::text(old.to_string())).await.unwrap();
            socket.next().await.and_then(|frame| frame.ok())
        });
        let (mut socket, _) = tokio_tungstenite::client_async("ws://localhost/rpc", client)
            .await
            .unwrap();
        let plan = json!({"action": "plan", "requestId": "one", "threadId": "t", "goal": "note",
            "auto": true, "verified": true});
        let refused = over_socket(&mut socket, Request::Control(plan)).await;
        assert!(
            refused
                .unwrap_err()
                .to_string()
                .contains("nothing was sent")
        );
        drop(socket);
        assert!(host.await.unwrap().is_none());
    }

    #[test]
    fn status_refuses_unknown_duplicate_or_malformed_matches_without_echoing_content() {
        let goal = json!({"id":"a", "threadId":"room-1", "phase":"paused", "revision":1,
            "hasActive":false, "processUnconfirmed":false, "pendingEvidence":false,
            "tasks":[], "index":0});
        let book = json!({"goals":[goal]});
        assert!(status(&book, "missing").is_err());
        assert!(status(&json!({"goals":[goal, goal]}), "a").is_err());
        let summary = status(&book, "a").unwrap();
        assert_eq!(summary["completed"], 0);
        assert_eq!(summary["total"], 0);
        assert_eq!(summary.get("recovery"), Some(&Value::Null));
        for (field, data) in [
            ("phase", json!("private")),
            ("threadId", json!("private details")),
            ("tasks", Value::Null),
            ("revision", json!(-1)),
            ("recovery", json!({"state":"private","nextAction":"review"})),
        ] {
            let mut malformed = book.clone();
            malformed["goals"][0][field] = data;
            let error = status(&malformed, "a").unwrap_err();
            assert!(!format!("{error:#}").contains("private"));
        }
    }
}
