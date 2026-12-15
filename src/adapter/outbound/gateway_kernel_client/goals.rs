//! Same ChatGPT host as ADE, via an owner-checked Gateway. No arbitrary endpoint,
//! credentials, fallback host, local journal access, or retry on a lost response.
use super::{CONNECT_TIMEOUT, answer, response, send};
use crate::adapter::goal_protocol::{Request, VERSION};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::WebSocketStream;

pub(crate) fn request(request: Request) -> Result<Value> {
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

fn find<'a>(snapshot: &'a Value, id: &str) -> Result<&'a Value> {
    snapshot["goals"]
        .as_array()
        .context("invalid goal snapshot")?
        .iter()
        .find(|g| g["id"] == id)
        .context("goal not found in the host response")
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

pub(crate) async fn over_socket<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    request: Request,
) -> Result<Value> {
    // A legacy host can ignore requestKey and model selection. Never probe with a write.
    let capabilities = call(socket, 1, "goal/capabilities", json!({}))
        .await
        .context("goal controls require a compatible Gateway")?;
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
