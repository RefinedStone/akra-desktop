//! Desktop 의 Claude host 를 등록한다 (plan 17 R7 C3). 이 PC 에 Claude Code 의 대화 기록이 있으면 등록한다. Desktop 은
//! 사용자가 켜기 전에는 이 host 에 접속하지 않는다. 그 전에는 기록을 읽지 않는다. Gateway 가 시작할 때 한 번 정한다:
//! 환경 변수 `AKRA_CLAUDE_HOST` 가 `0`/`false` 이면 등록하지 않고, `1`/`true` 이거나 플래그 파일
//! `$AKRA_HOME/claude-host/enabled` 가 있으면 기록이 없어도 등록한다.
//! 다음 입력 제안(#3392)은 기본이 꺼짐이고 따로 켠다: `AKRA_CLAUDE_PROMPT_SUGGESTIONS`, `prompt-suggestions`.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) use crate::adapter::outbound::claude_cli::PERMISSION_COMMAND;
use crate::adapter::outbound::claude_cli::{ClaudeGatewayUpstream, ask_permission};
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamPort;
use crate::application::port::outbound::thread_transcript_port::TalkSourcePort;

/// Gateway 의 host id 이다 (`/host/claude`). Desktop 의 `CLAUDE_HOST` 와 같아야 한다.
const CLAUDE_HOST_ID: &str = "claude";
const ENABLE_ENV: &str = "AKRA_CLAUDE_HOST";
const SUGGESTIONS_ENV: &str = "AKRA_CLAUDE_PROMPT_SUGGESTIONS";

pub(crate) struct ClaudeHost {
    /// host 의 id 와 그 host 이다.
    pub(crate) host: (String, Arc<dyn GatewayUpstreamPort>),
    /// 프로젝트 맥락이 읽는 말이다. 사람이 동의하기 전에는 부르지 않는다 (#4585).
    pub(crate) talks: Arc<dyn TalkSourcePort>,
}

/// 저장소를 열지 못하면 Gateway 는 이 host 없이 시작한다. Codex 대화는 계속 되어야 한다.
pub(crate) fn build_host() -> Option<ClaudeHost> {
    let directory = crate::configuration::akra_home_dir()
        .ok()?
        .join("claude-host");
    let enabled = |env: &str, file: &str| {
        chosen(std::env::var_os(env).as_deref()).unwrap_or(false) || directory.join(file).exists()
    };
    let config = claude_config_dir();
    if chosen(std::env::var_os(ENABLE_ENV).as_deref()) == Some(false)
        || !(enabled(ENABLE_ENV, "enabled") || has_conversations(&config))
    {
        return None;
    }
    let suggestions = enabled(SUGGESTIONS_ENV, "prompt-suggestions");
    match ClaudeGatewayUpstream::open(&directory, config, suggestions) {
        Ok(host) => Some(ClaudeHost {
            talks: Arc::new(host.talks()),
            host: (CLAUDE_HOST_ID.to_string(), Arc::new(host)),
        }),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "claude host is not available");
            None
        }
    }
}

/// 켜거나 끄는 값이 아니면 정하지 않은 것이다.
fn chosen(value: Option<&OsStr>) -> Option<bool> {
    match value?.to_str()? {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

/// 폴더를 모르면 빈 경로이다. 그때 지금 폴더의 `projects` 를 보지 않는다.
fn has_conversations(claude_config_dir: &Path) -> bool {
    claude_config_dir.is_absolute() && claude_config_dir.join("projects").is_dir()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_offered_where_claude_code_was_used() {
        let config = crate::test_utils::platform_safe_temp_dir()
            .join(format!("akra-claude-offer-{}", std::process::id()));
        assert!(!has_conversations(&config));
        std::fs::create_dir_all(config.join("projects")).unwrap();
        assert!(has_conversations(&config));
        std::fs::remove_dir_all(&config).unwrap();
        assert!(!has_conversations(Path::new("")));
        let chosen = |value: &str| super::chosen(Some(OsStr::new(value)));
        assert_eq!(
            [chosen("true"), chosen("0"), chosen("")],
            [Some(true), Some(false), None]
        );
    }
}
