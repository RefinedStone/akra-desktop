//! Desktop 의 Claude host 를 등록한다 (plan 17 R7 C3). 기본은 꺼짐이다. Gateway 가 시작할 때 한 번 읽는다:
//! 환경 변수 `AKRA_CLAUDE_HOST` 가 `1`/`true` 이거나, 플래그 파일 `$AKRA_HOME/claude-host/enabled` 가 있다.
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
    match ClaudeGatewayUpstream::open(&directory) {
        Ok(host) => Some((CLAUDE_HOST_ID.to_string(), Arc::new(host))),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "claude host is not available");
            None
        }
    }
}
