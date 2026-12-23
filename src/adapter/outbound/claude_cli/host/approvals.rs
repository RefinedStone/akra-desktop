//! Claude 의 권한 요청을 사용자에게 묻는다 (plan 17 R7 C3). Claude Code 는 물어야 할 때 `PermissionRequest` hook 으로
//! 이 프로그램을 실행한다 (`akra-gateway`, 또는 Gateway 를 품은 `akra`). 그 프로세스는 턴의 폴더에 요청 파일을 쓰고 답 파일을 기다린다. host 는 요청을 승인 카드로
//! 보내고 답을 쓴다. 답이 없으면 hook 은 결정을 내지 않고, `--permission-prompts none` 이 그 호출을 거절한다.
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::super::new_uuid;
use crate::private_directory::ensure_private_directory;

/// 숨은 명령이다. 인자는 턴의 폴더 하나이다.
pub(crate) const PERMISSION_COMMAND: &str = "claude-permission-request";
const APPROVALS_DIRECTORY: &str = "approvals";
const REQUEST_SUFFIX: &str = ".request.json";
const ANSWER_SUFFIX: &str = ".answer.json";
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// 사용자가 자리를 비울 수 있다. hook 의 기본값은 10분이다.
const HOOK_TIMEOUT_SECONDS: u64 = 24 * 60 * 60;
const DENIED: &str = "The user denied this request in Akra Desktop.";

/// 턴 하나의 요청이 오가는 폴더이다. 버리면 폴더를 지우고, 기다리던 hook 은 끝난다.
pub(in crate::adapter::outbound::claude_cli) struct ApprovalInbox {
    host_directory: PathBuf,
    directory: PathBuf,
}

/// Claude 가 허락을 기다리는 도구 호출이다.
pub(super) struct ToolRequest {
    pub tool: String,
    pub input: Value,
    /// 명령이 실행될 폴더이다. Claude 의 앞 명령이 `cd` 로 바꿀 수 있어서 턴의 작업 폴더와 다를 수 있다.
    pub cwd: Option<String>,
    answer_path: PathBuf,
}

impl ApprovalInbox {
    pub(super) fn open(host_directory: &Path, turn_id: &str) -> Result<Self> {
        let parent = host_directory.join(APPROVALS_DIRECTORY);
        let directory = parent.join(turn_id);
        ensure_private_directory(&parent)?;
        ensure_private_directory(&directory)?;
        Ok(Self {
            // 쓰기 금지는 실제 경로에 걸어야 한다. `$AKRA_HOME` 이 심볼릭 링크 아래에 있을 수 있다.
            host_directory: host_directory.canonicalize()?,
            directory,
        })
    }

    /// 앞선 Gateway 가 남긴 요청이다. 그 턴은 끝났다.
    pub(super) fn remove_stale(host_directory: &Path) {
        let _ = std::fs::remove_dir_all(host_directory.join(APPROVALS_DIRECTORY));
    }

    /// 명령이 sandbox 밖에서 실행하겠다고 물을 수 있게 하고, 물음을 이 폴더로 보낸다.
    pub(in crate::adapter::outbound::claude_cli) fn configure(
        &self,
        settings: &mut Value,
    ) -> Result<()> {
        let program = std::env::current_exe().context("the Akra executable is unknown")?;
        settings["sandbox"]["allowUnsandboxedCommands"] = json!(true);
        // 작업 폴더가 이 폴더를 품을 수 있다. 그때도 Claude 가 스스로 답을 쓰지 못한다.
        settings["sandbox"]["filesystem"]["denyWrite"] = json!([self.host_directory]);
        settings["permissions"] =
            json!({ "deny": [format!("Edit(/{}/**)", posix_path(&self.host_directory))] });
        settings["hooks"] = json!({ "PermissionRequest": [{ "hooks": [{
            "type": "command",
            "command": program,
            "args": [PERMISSION_COMMAND, self.directory],
            "timeout": HOOK_TIMEOUT_SECONDS,
        }] }] });
        Ok(())
    }

    /// 새 요청이다. 요청마다 한 번만 돌려준다.
    pub(super) fn take(&self) -> Vec<ToolRequest> {
        let entries = std::fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten();
        entries
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let id = name.strip_suffix(REQUEST_SUFFIX)?;
                let mut hook: Value =
                    serde_json::from_slice(&std::fs::read(entry.path()).ok()?).unwrap_or_default();
                std::fs::remove_file(entry.path()).ok()?;
                Some(ToolRequest {
                    tool: hook["tool_name"].as_str().unwrap_or("unknown").to_string(),
                    input: hook["tool_input"].take(),
                    cwd: hook["cwd"].as_str().map(str::to_string),
                    answer_path: self.directory.join(format!("{id}{ANSWER_SUFFIX}")),
                })
            })
            .collect()
    }
}

impl Drop for ApprovalInbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

impl ToolRequest {
    pub(super) fn answer(&self, allow: bool) {
        let decision = if allow {
            json!({ "behavior": "allow" })
        } else {
            json!({ "behavior": "deny", "message": DENIED })
        };
        let output = json!({
            "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision },
        });
        if let Err(error) = write_whole(&self.answer_path, output.to_string().as_bytes()) {
            // 턴이 방금 끝났으면 폴더가 없다.
            tracing::warn!(error = %error, "claude host could not answer a permission request");
        }
    }

    pub(super) fn command(&self) -> Option<&str> {
        self.input["command"].as_str()
    }

    pub(super) fn edited_path(&self) -> Option<&str> {
        if !matches!(self.tool.as_str(), "Edit" | "Write" | "NotebookEdit") {
            return None;
        }
        let input = &self.input;
        input["file_path"]
            .as_str()
            .or(input["notebook_path"].as_str())
    }

    /// "이 세션 동안 허용" 이 다시 묻지 않는 범위이다: 같은 폴더의 같은 명령, 같은 파일, 또는 같은 입력.
    pub(super) fn scope(&self) -> String {
        let target = self.command().or(self.edited_path());
        let target = target.map_or_else(|| self.input.to_string(), str::to_string);
        let cwd = self.cwd.as_deref().unwrap_or_default();
        format!("{}\n{cwd}\n{target}", self.tool)
    }
}

/// hook 프로세스의 본문이다. 답이 오거나 턴이 끝날 때까지 기다린다.
pub(crate) fn ask_permission(
    directory: &Path,
    mut hook_input: impl Read,
    mut hook_output: impl Write,
) -> Result<()> {
    let mut request = Vec::new();
    hook_input.read_to_end(&mut request)?;
    let id = new_uuid();
    write_whole(&directory.join(format!("{id}{REQUEST_SUFFIX}")), &request)?;
    let answer = directory.join(format!("{id}{ANSWER_SUFFIX}"));
    loop {
        match std::fs::read(&answer) {
            Ok(decision) => return Ok(hook_output.write_all(&decision)?),
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
            Err(_) if !directory.is_dir() => return Ok(()),
            Err(_) => std::thread::sleep(POLL_INTERVAL),
        }
    }
}

/// 읽는 쪽이 덜 쓴 파일을 보지 않게 한다.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    let partial = path.with_extension("partial");
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path)?;
    Ok(())
}

/// Claude 의 권한 규칙은 `C:\\Users` 를 `/c/Users` 로 쓴다.
fn posix_path(path: &Path) -> String {
    let path = path.display().to_string();
    let path = path.trim_start_matches(r"\\?\").replace('\\', "/");
    match path.split_once(':') {
        Some((drive, rest)) if drive.len() == 1 => format!("/{}{rest}", drive.to_lowercase()),
        _ => path,
    }
}
