//! Desktop 의 Claude host 를 등록한다 (plan 17 R7 C3). 기본은 꺼짐이다. Gateway 가 시작할 때 한 번 읽는다:
//! 환경 변수 `AKRA_CLAUDE_HOST` 가 `1`/`true` 이거나, 플래그 파일 `$AKRA_HOME/claude-host/enabled` 가 있다.
//! 다음 입력 제안(#3392)도 같은 방법으로 따로 켠다: `AKRA_CLAUDE_PROMPT_SUGGESTIONS`, `prompt-suggestions`.
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) use crate::adapter::outbound::claude_cli::PERMISSION_COMMAND;
use crate::adapter::outbound::claude_cli::{ClaudeGatewayUpstream, ask_permission};
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamPort;

/// Gateway 의 host id 이다 (`/host/claude`). Desktop 의 `CLAUDE_HOST` 와 같아야 한다.
const CLAUDE_HOST_ID: &str = "claude";
const ENABLE_ENV: &str = "AKRA_CLAUDE_HOST";
const SUGGESTIONS_ENV: &str = "AKRA_CLAUDE_PROMPT_SUGGESTIONS";

/// 저장소를 열지 못하면 Gateway 는 이 host 없이 시작한다. Codex 대화는 계속 되어야 한다.
pub(crate) fn build_host() -> Option<(String, Arc<dyn GatewayUpstreamPort>)> {
    let directory = crate::configuration::akra_home_dir()
        .ok()?
        .join("claude-host");
    let enabled = |env: &str, file: &str| {
        std::env::var_os(env).is_some_and(|value| value == "1" || value == "true")
            || directory.join(file).exists()
    };
    if !enabled(ENABLE_ENV, "enabled") {
        return None;
    }
    let suggestions = enabled(SUGGESTIONS_ENV, "prompt-suggestions");
    match ClaudeGatewayUpstream::open(&directory, claude_config_dir(), suggestions) {
        Ok(host) => Some((CLAUDE_HOST_ID.to_string(), Arc::new(host))),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "claude host is not available");
            None
        }
    }
}

/// Claude Code 가 hook 으로 실행한 이 프로그램이 사용자의 답을 stdout 으로 준다.
pub(crate) fn run_permission_request(directory: &Path) -> anyhow::Result<()> {
    ask_permission(directory, std::io::stdin(), std::io::stdout())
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
