//! Desktop 의 Claude host 를 등록한다 (plan 17 R7 C3). 기본은 꺼짐이다. Gateway 가 시작할 때 한 번 읽는다:
//! 환경 변수 `AKRA_CLAUDE_HOST` 가 `1`/`true` 이거나, 플래그 파일 `$AKRA_HOME/claude-host/enabled` 가 있다.
use std::path::PathBuf;
use std::sync::Arc;

use crate::adapter::outbound::claude_cli::ClaudeGatewayUpstream;
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamPort;

/// Gateway 의 host id 이다 (`/host/claude`). Desktop 의 `CLAUDE_HOST` 와 같아야 한다.
const CLAUDE_HOST_ID: &str = "claude";
const ENABLE_ENV: &str = "AKRA_CLAUDE_HOST";

/// 저장소를 열지 못하면 Gateway 는 이 host 없이 시작한다. Codex 대화는 계속 되어야 한다.
pub(crate) fn build_host() -> Option<(String, Arc<dyn GatewayUpstreamPort>)> {
    let directory = crate::configuration::akra_home_dir()
        .ok()?
        .join("claude-host");
    let enabled = std::env::var_os(ENABLE_ENV).is_some_and(|value| value == "1" || value == "true")
        || directory.join("enabled").exists();
    if !enabled {
        return None;
    }
    match ClaudeGatewayUpstream::open(&directory, claude_config_dir()) {
        Ok(host) => Some((CLAUDE_HOST_ID.to_string(), Arc::new(host))),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "claude host is not available");
            None
        }
    }
}

/// Claude Code 와 같은 규칙이다. 폴더를 모르면 빈 경로이고, 터미널의 대화가 없는 것과 같다.
fn claude_config_dir() -> PathBuf {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os(home)?).join(".claude")))
        .unwrap_or_default()
}
