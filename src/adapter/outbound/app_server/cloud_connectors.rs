//! 계정의 Akra Tunnel connector 를 ChatGPT 백엔드 REST 로 읽는다 (plan 38 S7). ChatGPT PoC shim 은 `tools.json`
//! 이 없을 때 이 목록을 tool host 로 쓴다.
//!
//! 두 단계로 읽는다 (2026-12-15 실계정 확인). 읽기만 한다.
//! 1. `POST /backend-api/aip/connectors/links/list_accessible` 에 `{"principals":[{"type":"USER","id":<사용자 ID>}]}`
//!    를 보내면 사용자가 연결한 connector 의 `{links: [...]}` 를 준다 (22개, 약 40 KB, 0.3초). 개인(`INDIVIDUAL`) MCP
//!    connector 만 남긴다.
//! 2. 그 connector 마다 `GET /backend-api/aip/connectors/{id}` 로 `tunnel_id` 를 본다 (한 건 약 0.3초). link 에는
//!    `tunnel_id` 가 없다. 개인 MCP connector 에는 tunnel 이 아닌 것도 있다.
//!
//! 계정의 모든 connector 를 주는 `POST .../connectors/list_accessible` 은 `tunnel_id` 를 바로 주지만 디렉터리 전체
//! (5094개, 25 MB, 첫 바이트까지 33초)라 쓰지 않는다. 공식 app-server 의 `app/list` 는 개인 connector 를 주지 않는다.
//!
//! 인증과 전송은 dot 목록(`cloud_dots.rs`)과 같다: `~/.codex/auth.json` 의 토큰을 curl 의 stdin config 로만 넘긴다.
//! shim 의 잠금 안에서 기다리지 않는다: 마지막 결과를 돌려주고 뒤에서 다시 읽는다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::cloud_dots::send_request;
use super::cloud_upstream::{CloudCredentials, load_credentials, user_id_from_token};
use crate::application::port::outbound::chat_page_driver_port::ChatPageConnector;

const LINKS_URL: &str = "https://chatgpt.com/backend-api/aip/connectors/links/list_accessible";
const CONNECTOR_URL_PREFIX: &str = "https://chatgpt.com/backend-api/aip/connectors/";
// 한 건의 connector 는 도구 schema 를 담아 약 120 KB 이다.
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONNECTOR_ID_LENGTH: usize = 128;
const REFRESH_AFTER: Duration = Duration::from_secs(5 * 60);
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(30);

pub(crate) struct CloudConnectorsRestAdapter {
    auth_path: PathBuf,
    /// 마지막으로 읽은 목록의 파일이다. Gateway 를 다시 시작해도 기존 thread 의 host 가 바로 보이게 한다.
    saved_path: PathBuf,
    /// 믿을 수 있는 curl 의 절대 경로이다. 찾지 못했으면 그 이유이다.
    curl: std::result::Result<PathBuf, String>,
    cache: Mutex<Cache>,
    read_done: Condvar,
}

#[derive(Default)]
struct Cache {
    connectors: Option<Vec<ChatPageConnector>>,
    next_read: Option<Instant>,
    reading: bool,
}

impl CloudConnectorsRestAdapter {
    /// `saved_path` 에 지난 목록이 있으면 그 목록으로 시작한다. 새 목록은 첫 `latest()` 가 뒤에서 읽는다.
    pub(crate) fn new(auth_path: PathBuf, saved_path: PathBuf) -> Arc<Self> {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let curl = crate::trusted_executable::resolve_native_from_current_path("curl", &cwd)
            .map_err(|error| error.to_string());
        let connectors = load_saved(&saved_path);
        Arc::new(Self {
            auth_path,
            saved_path,
            curl,
            cache: Mutex::new(Cache {
                connectors,
                ..Cache::default()
            }),
            read_done: Condvar::new(),
        })
    }

    /// 이미 읽은 목록을 가진 reader 이다. 네트워크와 파일을 쓰지 않는다.
    #[cfg(test)]
    pub(crate) fn with_connectors(connectors: Vec<ChatPageConnector>) -> Arc<Self> {
        let this = Self::new(
            PathBuf::from("unused-auth.json"),
            PathBuf::from("unused-saved.json"),
        );
        *this.cache.lock().unwrap() = Cache {
            connectors: Some(connectors),
            next_read: Some(Instant::now() + REFRESH_AFTER),
            reading: false,
        };
        this
    }

    /// 마지막으로 읽은 tunnel connector 이다. 기다리지 않는다. 읽은 적이 없거나 오래되었으면 뒤에서 다시 읽는다.
    /// 저장한 목록도 없고 한 번도 읽지 못했으면 `None` 이다.
    // shortcut: 계정이 바뀌어도 다음 읽기(최대 5분)까지 옛 목록을 준다. 계정 전환이 잦아지면 계정 ID 로 캐시를 나눈다.
    pub(crate) fn latest(self: &Arc<Self>) -> Option<Vec<ChatPageConnector>> {
        let mut cache = self.cache.lock().unwrap_or_else(|error| error.into_inner());
        let due = cache.next_read.is_none_or(|at| Instant::now() >= at);
        if due && !cache.reading {
            cache.reading = true;
            let this = Arc::clone(self);
            let spawned = std::thread::Builder::new()
                .name("chatgpt-connectors".into())
                .spawn(move || this.refresh());
            if spawned.is_err() {
                cache.reading = false;
            }
        }
        cache.connectors.clone()
    }

    /// 목록이 아직 없으면 첫 읽기를 `limit` 까지 기다린다. Gateway 시작 때 1번 부른다: 처음 켠 Gateway 의 첫
    /// `toolHost/list` 가 빈 목록을 받지 않게 한다 (Desktop 은 연결마다 1번만 묻는다).
    pub(crate) fn wait_for_first_list(self: &Arc<Self>, limit: Duration) {
        if self.latest().is_some() {
            return;
        }
        let cache = self.cache.lock().unwrap_or_else(|error| error.into_inner());
        let _ = self
            .read_done
            .wait_timeout_while(cache, limit, |cache| cache.reading);
    }

    fn refresh(&self) {
        let previous = {
            let cache = self.cache.lock().unwrap_or_else(|error| error.into_inner());
            cache.connectors.clone().unwrap_or_default()
        };
        let result = self.read(&previous);
        if let Ok(read) = &result
            && let Err(error) = save(&self.saved_path, &read.connectors)
        {
            tracing::warn!(error = %format!("{error:#}"), "chatgpt tunnel connectors could not be saved");
        }
        let mut cache = self.cache.lock().unwrap_or_else(|error| error.into_inner());
        cache.reading = false;
        match result {
            Ok(read) => {
                cache.connectors = Some(read.connectors);
                // A connector that failed to read is retried soon, as a whole failure is.
                let wait = if read.complete {
                    REFRESH_AFTER
                } else {
                    RETRY_AFTER_FAILURE
                };
                cache.next_read = Some(Instant::now() + wait);
            }
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "chatgpt tunnel connectors could not be read");
                cache.next_read = Some(Instant::now() + RETRY_AFTER_FAILURE);
            }
        }
        self.read_done.notify_all();
    }

    /// 연결 목록을 읽지 못하면 실패이다. connector 한 건을 읽지 못하면 그 connector 의 지난 항목을 남긴다: 잠깐의
    /// 실패가 기존 thread 를 `tool_host_removed` 로 만들지 않게 한다.
    fn read(&self, previous: &[ChatPageConnector]) -> Result<ConnectorRead> {
        let credentials = load_credentials(&self.auth_path)?;
        let user_id = user_id_from_token(&credentials.access_token)
            .context("codex auth token has no ChatGPT user id")?;
        let body = serde_json::json!({ "principals": [{ "type": "USER", "id": user_id }] });
        let links = send_request(
            &self.curl,
            &credentials,
            LINKS_URL,
            Some(&body.to_string()),
            "chatgpt connector links",
            MAX_RESPONSE_BYTES,
        )?;
        let ids = personal_mcp_connector_ids(&links)?;
        Ok(collect_tunnel_connectors(&ids, previous, |id| {
            self.read_connector(&credentials, id)
        }))
    }

    fn read_connector(
        &self,
        credentials: &CloudCredentials,
        id: &str,
    ) -> Result<Option<ChatPageConnector>> {
        let detail = send_request(
            &self.curl,
            credentials,
            &format!("{CONNECTOR_URL_PREFIX}{id}"),
            None,
            "chatgpt connector",
            MAX_RESPONSE_BYTES,
        )?;
        tunnel_connector(&detail)
    }
}

/// 한 번 읽은 결과이다. `complete` 가 거짓이면 connector 한 건 이상을 읽지 못해 지난 항목을 썼다.
#[derive(Debug, PartialEq, Eq)]
struct ConnectorRead {
    connectors: Vec<ChatPageConnector>,
    complete: bool,
}

fn collect_tunnel_connectors(
    ids: &[String],
    previous: &[ChatPageConnector],
    read_one: impl Fn(&str) -> Result<Option<ChatPageConnector>>,
) -> ConnectorRead {
    let mut read = ConnectorRead {
        connectors: Vec::new(),
        complete: true,
    };
    for id in ids {
        match read_one(id) {
            Ok(connector) => read.connectors.extend(connector),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "a chatgpt connector could not be read; its last entry is kept");
                read.complete = false;
                read.connectors
                    .extend(previous.iter().find(|c| &c.app_id == id).cloned());
            }
        }
    }
    read
}

/// 저장한 목록이다. 없거나 읽지 못하면 `None` 이다 (그때는 새로 읽는다).
fn load_saved(path: &Path) -> Option<Vec<ChatPageConnector>> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// 임시 파일에 쓰고 이름을 바꾼다. 중간에 끝나도 반쯤 쓴 파일을 남기지 않는다.
fn save(path: &Path, connectors: &[ChatPageConnector]) -> Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, serde_json::to_vec(connectors)?)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

#[derive(Deserialize)]
struct LinkList {
    links: Vec<LinkEntry>,
}

/// 사용자가 연결한 connector 하나이다. 쓰는 필드만 읽는다.
#[derive(Deserialize)]
struct LinkEntry {
    connector_id: String,
    #[serde(default)]
    connector_type: Option<String>,
    #[serde(default)]
    connector_distribution_channel: Option<String>,
}

/// 연결한 connector 중 개인(`INDIVIDUAL`) MCP connector 의 ID 이다. 같은 connector 의 link 가 여럿이면 한 번만
/// 남긴다. 주소의 한 조각으로 들어가므로 글자·숫자·`-`·`_` 가 아닌 ID 는 버린다.
// shortcut: 작업 공간에 공유된 tunnel connector 는 보지 않는다. 그런 계정이 나오면 배포 채널 조건을 넓힌다.
fn personal_mcp_connector_ids(body: &str) -> Result<Vec<String>> {
    let list: LinkList =
        serde_json::from_str(body).context("the chatgpt connector links response is not valid")?;
    let mut ids: Vec<String> = Vec::new();
    for link in list.links {
        if link.connector_type.as_deref() == Some("MCP")
            && link.connector_distribution_channel.as_deref() == Some("INDIVIDUAL")
            && is_safe_connector_id(&link.connector_id)
            && !ids.contains(&link.connector_id)
        {
            ids.push(link.connector_id);
        }
    }
    Ok(ids)
}

fn is_safe_connector_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_CONNECTOR_ID_LENGTH
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// 서비스의 connector 하나이다. 쓰는 필드만 읽는다.
#[derive(Deserialize)]
struct ConnectorEntry {
    id: String,
    name: String,
    #[serde(default)]
    tunnel_id: Option<String>,
}

/// `tunnel_id` 가 있으면 tunnel connector 이다. 이름은 ChatGPT 의 mention 이름(connector 이름)이다. link 이름이 아니다.
fn tunnel_connector(body: &str) -> Result<Option<ChatPageConnector>> {
    let entry: ConnectorEntry =
        serde_json::from_str(body).context("the chatgpt connector response is not valid")?;
    let tunnel = entry
        .tunnel_id
        .as_deref()
        .is_some_and(|id| !id.trim().is_empty());
    let named = !entry.id.trim().is_empty() && !entry.name.trim().is_empty();
    Ok((tunnel && named).then_some(ChatPageConnector {
        name: entry.name,
        app_id: entry.id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실계정 읽기 확인이다 (조회만, 모델 턴 없음). CI 는 네트워크·토큰이 없으므로 `#[ignore]` 이다.
    /// 수동 실행: `cargo test --lib cloud_connectors::tests::live_tunnel_connectors -- --ignored --nocapture`.
    /// connector 이름만 찍는다. 토큰과 ID 는 찍지 않는다.
    #[test]
    #[ignore = "real ChatGPT account and network; run manually"]
    fn live_tunnel_connectors() {
        let auth_path = super::super::cloud_upstream::chats_auth_path().unwrap();
        let reader = CloudConnectorsRestAdapter::new(auth_path, PathBuf::from("unused-saved.json"));
        let read = reader.read(&[]).unwrap();
        assert!(read.complete);
        let names: Vec<_> = read.connectors.iter().map(|c| c.name.as_str()).collect();
        println!("tunnel connectors: {names:?}");
    }

    fn connector(name: &str, app_id: &str) -> ChatPageConnector {
        ChatPageConnector {
            name: name.into(),
            app_id: app_id.into(),
        }
    }

    #[test]
    fn a_failed_connector_read_keeps_only_that_connector_from_the_last_list() {
        let ids = ["asdk_app_mac".to_string(), "asdk_app_win".to_string()];
        let previous = [
            connector("tunnel-mac", "asdk_app_mac"),
            connector("tunnel-win", "asdk_app_win"),
        ];
        let found = collect_tunnel_connectors(&ids, &previous, |id| match id {
            "asdk_app_mac" => Ok(Some(connector("tunnel-mac-renamed", "asdk_app_mac"))),
            _ => Err(anyhow::anyhow!("HTTP 502")),
        });
        assert_eq!(
            found,
            ConnectorRead {
                connectors: vec![
                    connector("tunnel-mac-renamed", "asdk_app_mac"),
                    connector("tunnel-win", "asdk_app_win"),
                ],
                complete: false,
            }
        );
        let first_read = collect_tunnel_connectors(&ids, &[], |_| Err(anyhow::anyhow!("down")));
        assert!(first_read.connectors.is_empty() && !first_read.complete);
        let all_read = collect_tunnel_connectors(&ids, &[], |id| Ok(Some(connector(id, id))));
        assert!(all_read.complete);
    }

    #[test]
    fn the_saved_list_is_the_starting_list() {
        let directory = std::env::temp_dir().join(format!(
            "akra-saved-connectors-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let saved = directory.join("discovered-tools.json");
        let list = vec![connector("tunnel-win", "asdk_app_win")];
        save(&saved, &list).unwrap();
        assert_eq!(load_saved(&saved), Some(list.clone()));

        let reader = CloudConnectorsRestAdapter::new(directory.join("missing-auth.json"), saved);
        // The background read fails (no auth file) and keeps the saved list.
        assert_eq!(reader.latest(), Some(list.clone()));
        reader.wait_for_first_list(Duration::from_secs(5));
        assert_eq!(reader.latest(), Some(list));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn the_first_wait_ends_when_the_first_read_fails() {
        let directory = std::env::temp_dir().join(format!(
            "akra-first-connectors-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let reader = CloudConnectorsRestAdapter::new(
            directory.join("missing-auth.json"),
            directory.join("discovered-tools.json"),
        );
        let started = Instant::now();
        reader.wait_for_first_list(Duration::from_secs(30));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(reader.latest(), None);
        assert!(!directory.join("discovered-tools.json").exists());
    }

    #[test]
    fn only_personal_mcp_links_are_candidates_once_each() {
        let body = r#"{"links":[
            {"connector_id":"asdk_app_mac","connector_name":"tunnel-mac","name":"akra-tunnel","connector_type":"MCP","connector_distribution_channel":"INDIVIDUAL"},
            {"connector_id":"asdk_app_mac","name":"second link","connector_type":"MCP","connector_distribution_channel":"INDIVIDUAL"},
            {"connector_id":"asdk_app_notion","connector_type":"MCP","connector_distribution_channel":"ECOSYSTEM_DIRECTORY"},
            {"connector_id":"connector_gmail","connector_type":"SERVICE","connector_distribution_channel":"DEFAULT_OAI_CATALOG"},
            {"connector_id":"../conversations","connector_type":"MCP","connector_distribution_channel":"INDIVIDUAL"},
            {"connector_id":"asdk_app_win","connector_type":"MCP","connector_distribution_channel":"INDIVIDUAL"}
        ]}"#;

        assert_eq!(
            personal_mcp_connector_ids(body).unwrap(),
            ["asdk_app_mac", "asdk_app_win"]
        );
        assert!(personal_mcp_connector_ids("{}").is_err());
        assert!(personal_mcp_connector_ids("<html>").is_err());
    }

    #[test]
    fn a_connector_is_a_tool_host_only_with_a_tunnel() {
        assert_eq!(
            tunnel_connector(
                r#"{"id":"asdk_app_win","name":"tunnel-win","tunnel_id":"tunnel_win","status":"ONLY_ME"}"#
            )
            .unwrap(),
            Some(ChatPageConnector {
                name: "tunnel-win".into(),
                app_id: "asdk_app_win".into(),
            })
        );
        for body in [
            r#"{"id":"asdk_app_mcp","name":"my server","tunnel_id":null}"#,
            r#"{"id":"asdk_app_mcp","name":"my server"}"#,
            r#"{"id":"asdk_app_blank","name":" ","tunnel_id":"tunnel_blank"}"#,
            r#"{"id":"asdk_app_empty","name":"empty","tunnel_id":""}"#,
        ] {
            assert_eq!(tunnel_connector(body).unwrap(), None, "{body}");
        }
        assert!(tunnel_connector(r#"{"detail":"Not Found"}"#).is_err());
    }
}
