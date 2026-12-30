//! 실행한 폴더만 현재 프로젝트로 보낸다. 잠금 판단은 Gateway 뒤의 find 가 한다.
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::{Instant, timeout, timeout_at};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

use crate::application::port::inbound::project_context_port::{
    FindRequest, FindResponse, PROJECT_FIND_METHOD, PROJECT_LIST_METHOD,
};
use crate::domain::project_context::{ListedProject, ProjectPlace};

pub(super) const USAGE: &str = "Usage: akra project find --query <text> --json";

pub(super) fn run(args: &[OsString], stdout: &mut impl Write) -> Result<i32> {
    if matches!(args, [flag] if super::is_help_flag(flag)) {
        writeln!(stdout, "{USAGE}")?;
        return Ok(0);
    }
    // 공통 출력 처리가 끝의 --json 을 먼저 떼기도 한다.
    let args = args
        .strip_suffix(&[OsString::from("--json")])
        .unwrap_or(args);
    let [command, flag, query] = args else {
        bail!("{USAGE}");
    };
    ensure!(command == "find" && flag == "--query", "{USAGE}");
    let query = query
        .to_str()
        .filter(|text| !text.trim().is_empty())
        .context(USAGE)?;
    let cwd = std::env::current_dir()?.canonicalize()?;
    #[cfg(windows)]
    let cwd = std::path::PathBuf::from(crate::trusted_executable::windows_process_argument_path(
        &cwd,
    )?);
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(find(query, &cwd))?;
    serde_json::to_writer(&mut *stdout, &result)?;
    writeln!(stdout)?;
    Ok(0)
}

// M5 가 저장한 실제 경로와 정확히 일치하는 자리만 인정한다. 다른 프로젝트의
// 폴더를 열거나, 같은 경로를 가리키는 두 프로젝트 중 하나를 임의로 고르지 않는다.
fn current_project(cwd: &Path, projects: &[ListedProject]) -> Option<String> {
    let mut matches = projects.iter().filter(|entry| {
        entry.project.places.iter().any(|place| {
            let root = match place {
                ProjectPlace::Repository { workspace, .. } => workspace,
                ProjectPlace::Folder { path } => path,
            };
            Path::new(root) == cwd
        })
    });
    let current = matches.next()?;
    matches.next().is_none().then(|| current.project.id.clone())
}

#[derive(Deserialize)]
struct Projects {
    projects: Vec<ListedProject>,
}

async fn find(query: &str, cwd: &Path) -> Result<FindResponse> {
    // 이미 떠 있는 로컬 Gateway 의 같은 연결에서만 목록을 읽고 찾는다.
    let endpoint = crate::gateway_endpoint::client_endpoint()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let stream = crate::private_ipc::connect_owner_checked(&endpoint, deadline).await?;
    let (mut socket, _) = timeout_at(
        deadline,
        tokio_tungstenite::client_async_with_config(
            "ws://localhost/host/akra-control",
            stream,
            Some(super::super::gateway::websocket_config()),
        ),
    )
    .await??;
    timeout(Duration::from_secs(60), async {
        let list: Projects = request(&mut socket, 1, PROJECT_LIST_METHOD, json!({})).await?;
        let params = FindRequest {
            query: query.to_owned(),
            terms: Vec::new(),
            current_project: current_project(cwd, &list.projects),
            granted_projects: Vec::new(),
        };
        request(&mut socket, 2, PROJECT_FIND_METHOD, json!(params)).await
    })
    .await
    .context("project search timed out")?
}

#[derive(Deserialize)]
struct Reply<T> {
    id: Option<Value>,
    result: Option<T>,
    error: Option<Value>,
}

async fn request<T: DeserializeOwned>(
    socket: &mut WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>,
    id: u64,
    method: &str,
    params: Value,
) -> Result<T> {
    let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
    socket.send(Message::text(frame.to_string())).await?;
    while let Some(message) = socket.next().await {
        let Message::Text(text) = message? else {
            continue;
        };
        // 목록의 조각은 읽어 들이지 않는다. 잘못된 응답의 원문도 오류에 싣지 않는다.
        let reply: Reply<T> =
            serde_json::from_str(&text).map_err(|_| anyhow::anyhow!("invalid project response"))?;
        if reply.id.as_ref().is_none_or(|received| received != id) {
            continue;
        }
        if let Some(error) = reply.error {
            bail!(
                "{}",
                error["message"]
                    .as_str()
                    .unwrap_or("project request failed")
            );
        }
        return reply.result.context("missing project response");
    }
    bail!("project connection closed")
}
