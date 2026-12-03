//! Dedicated, ephemeral Codex delegation. The sandbox permits local reads.
//! This is not an all-tools-off backend for untrusted review inputs.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::approval::AppServerApprovalBroker;
use super::connection::{
    AppServerApprovalMode, AppServerConnection, AppServerConnectionConfig,
    AppServerTurnInterruptSignal,
};
use super::{AppServerEventSender, AppServerEventTrySendError, protected_thread_workspace};
use crate::application::port::conversation_stream::ConversationStreamEvent;
use crate::application::port::outbound::issue_account_quota_port::IssueAccountQuota;
use crate::domain::delegation::{Delivery, EndReason};
use crate::domain::turn_terminal::{ConversationTurnErrorInfo, ConversationTurnTerminalOutcome};

pub(super) mod account_limits;
mod driver;
pub(crate) use driver::CodexThreadDriver;

const MAX_TEXT_BYTES: usize = 1_048_576;
const AUTH_UNAVAILABLE: &str = "codex_auth_unavailable";
const UNAVAILABLE: &str = "codex_unavailable";
const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Default)]
pub(crate) struct CodexThreadBackend {
    #[cfg(test)]
    fixture: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CodexThreadOutcome {
    Complete(String),
    End {
        reason: EndReason,
        delivery: Delivery,
    },
}

pub(crate) struct CodexThreadRequest<'a> {
    pub model: Option<&'a str>,
    pub developer_instructions: &'a str,
    pub text: &'a str,
    pub output_schema: Option<Value>,
}

impl CodexThreadBackend {
    pub(crate) fn read_account_quota(&self) -> IssueAccountQuota {
        let Ok(directory) = IsolatedDirectory::create() else {
            return IssueAccountQuota::Unknown;
        };
        match self.connect_authenticated(&directory) {
            Ok((mut connection, _)) => connection.read_account_quota(),
            Err(_) => IssueAccountQuota::Unknown,
        }
    }
    #[cfg(test)]
    fn probe(&self) -> Result<()> {
        let directory = IsolatedDirectory::create()?;
        let signal = AppServerTurnInterruptSignal::default();
        let mut connection = self.connect(&directory, signal)?;
        ensure!(
            !subscription_available(&mut connection, &directory.cwd)?,
            "fresh test profile unexpectedly authenticated"
        );
        prepare_thread(&mut connection, &directory.cwd, None, "")?;
        Ok(())
    }

    pub(crate) fn readiness(&self) -> std::result::Result<(), &'static str> {
        let directory = IsolatedDirectory::create().map_err(|_| UNAVAILABLE)?;
        let (mut connection, _) = self.connect_authenticated(&directory)?;
        prepare_thread(&mut connection, &directory.cwd, None, "").map_err(|_| UNAVAILABLE)?;
        Ok(())
    }

    fn connect_authenticated(
        &self,
        directory: &IsolatedDirectory,
    ) -> std::result::Result<(AppServerConnection, AppServerTurnInterruptSignal), &'static str>
    {
        let signal = AppServerTurnInterruptSignal::default();
        let mut connection = self
            .connect(directory, signal.clone())
            .map_err(|_| UNAVAILABLE)?;
        if !subscription_available(&mut connection, &directory.cwd).unwrap_or(false) {
            return Err(AUTH_UNAVAILABLE);
        }
        Ok((connection, signal))
    }

    #[cfg(all(test, unix))]
    pub(crate) fn run(
        &self,
        request: CodexThreadRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
        on_started: impl FnOnce(),
    ) -> CodexThreadOutcome {
        self.run_authorized(request, cancellation, timeout, None, on_started)
    }

    pub(crate) fn run_authorized(
        &self,
        request: CodexThreadRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
        authorization: Option<
            &dyn crate::application::port::agent_action::AgentActionAuthorization,
        >,
        on_started: impl FnOnce(),
    ) -> CodexThreadOutcome {
        use CodexThreadOutcome::{Complete, End};
        use Delivery::{NotSent, Observed, Uncertain};
        if request.text.len() > MAX_TEXT_BYTES
            || request.developer_instructions.len() > MAX_TEXT_BYTES
        {
            return End {
                reason: EndReason::Rejected,
                delivery: NotSent,
            };
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .unwrap_or_else(Instant::now);
        let stopped = || cancellation.load(Ordering::Acquire) || Instant::now() >= deadline;
        if stopped() {
            return End {
                reason: EndReason::Interrupted,
                delivery: NotSent,
            };
        }
        let prepared = (|| {
            let directory = IsolatedDirectory::create()?;
            let (mut connection, signal) = self
                .connect_authenticated(&directory)
                .map_err(anyhow::Error::msg)?;
            let thread = prepare_thread(
                &mut connection,
                &directory.cwd,
                request.model,
                request.developer_instructions,
            )?;
            Ok::<_, anyhow::Error>((connection, directory, signal, thread))
        })();
        let Ok((mut connection, directory, signal, thread)) = prepared else {
            return End {
                reason: EndReason::Unavailable,
                delivery: NotSent,
            };
        };
        if stopped() {
            return End {
                reason: EndReason::Interrupted,
                delivery: NotSent,
            };
        }
        let sink = FinalText::default();
        let outcome = std::thread::scope(|scope| {
            let (done, receiver) = std::sync::mpsc::channel::<()>();
            let signal_ref = &signal;
            scope.spawn(move || {
                loop {
                    if stopped() {
                        signal_ref.request_stop_all_sessions();
                        break;
                    }
                    if !matches!(
                        receiver.recv_timeout(POLL),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            });
            let _done = done;
            let mut params = json!({
                "threadId": thread,
                "cwd": directory.cwd,
                "input": [{"type":"text","text":request.text,"textElements":[]}],
                "approvalPolicy":"never",
                "sandboxPolicy":{"type":"readOnly","networkAccess":false}
            });
            if let Some(schema) = request.output_schema {
                params["outputSchema"] = schema;
            }
            // Only Issue Assessment supplies binding authorization; manual delegation stays independent.
            // Read before acquiring the binding guard so a slow quota read cannot hold a pause open.
            if authorization.is_some() {
                let reason = match connection.read_account_quota() {
                    IssueAccountQuota::Allowed => None,
                    IssueAccountQuota::Exhausted => Some(EndReason::Quota),
                    IssueAccountQuota::Unknown => Some(EndReason::Unavailable),
                };
                if let Some(reason) = reason {
                    return End {
                        reason,
                        delivery: NotSent,
                    };
                }
            }
            let action_guard = match authorization
                .map(|authorization| authorization.acquire())
                .transpose()
            {
                Ok(guard) => guard,
                Err(_) => {
                    return End {
                        reason: EndReason::Interrupted,
                        delivery: NotSent,
                    };
                }
            };
            if stopped()
                || action_guard
                    .as_ref()
                    .is_some_and(|guard| guard.validate().is_err())
            {
                return End {
                    reason: EndReason::Interrupted,
                    delivery: NotSent,
                };
            }
            let Ok(started) = connection.start_isolated_turn(params, &sink, &signal) else {
                return End {
                    reason: EndReason::Interrupted,
                    delivery: Uncertain,
                };
            };
            if started.turn.id.is_empty() || started.turn.id.len() > 4096 {
                return End {
                    reason: EndReason::Unknown,
                    delivery: Uncertain,
                };
            }
            on_started();
            drop(action_guard);
            let Ok(receipt) =
                connection.wait_for_turn_stream(&thread, &started.turn.id, &signal, 0, &sink)
            else {
                return End {
                    reason: EndReason::Interrupted,
                    delivery: Observed,
                };
            };
            match receipt.outcome {
                ConversationTurnTerminalOutcome::Completed
                    if receipt.is_completed_and_confirmed() && !stopped() =>
                {
                    match sink.0.take() {
                        Some(text) if !text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES => {
                            Complete(text)
                        }
                        _ => End {
                            reason: EndReason::ResultInvalid,
                            delivery: Observed,
                        },
                    }
                }
                ConversationTurnTerminalOutcome::Completed if stopped() => End {
                    reason: EndReason::Interrupted,
                    delivery: Observed,
                },
                ConversationTurnTerminalOutcome::Interrupted => End {
                    reason: EndReason::Interrupted,
                    delivery: Observed,
                },
                ConversationTurnTerminalOutcome::Failed { error } => End {
                    reason: classify(error.info.as_ref()),
                    delivery: Observed,
                },
                _ => End {
                    reason: EndReason::Unknown,
                    delivery: Observed,
                },
            }
        });
        // Kill and reap the subprocess before removing its workspace and private home.
        drop(connection);
        outcome
    }

    fn connect(
        &self,
        directory: &IsolatedDirectory,
        signal: AppServerTurnInterruptSignal,
    ) -> Result<AppServerConnection> {
        let codex_home = codex_home(directory)?;
        let connection = self.spawn(directory, &codex_home, &[], signal.clone())?;
        let (connection, disable) = configured_mcp_servers(connection, &directory.cwd)?;
        if disable.is_empty() {
            return Ok(connection);
        }
        // Kill the first process before the second one starts on the same Codex home.
        drop(connection);
        self.spawn(directory, &codex_home, &disable, signal)
    }

    fn spawn(
        &self,
        directory: &IsolatedDirectory,
        codex_home: &Path,
        disable: &[String],
        signal: AppServerTurnInterruptSignal,
    ) -> Result<AppServerConnection> {
        #[cfg(test)]
        let config = match &self.fixture {
            Some(fixture) => AppServerConnectionConfig::isolated_delegation_fixture(
                &directory.cwd,
                &directory.home,
                codex_home,
                disable,
                fixture,
            ),
            None => AppServerConnectionConfig::isolated_delegation(
                &directory.cwd,
                &directory.home,
                codex_home,
                disable,
            )?,
        };
        #[cfg(not(test))]
        let config = AppServerConnectionConfig::isolated_delegation(
            &directory.cwd,
            &directory.home,
            codex_home,
            disable,
        )?;
        let mut connection = AppServerConnection::spawn(
            "akra-codex-delegation".into(),
            env!("CARGO_PKG_VERSION").into(),
            config,
            Arc::new(AppServerApprovalBroker::default()),
            AppServerApprovalMode::Unattended,
            signal,
        )?;
        connection.initialize()?;
        Ok(connection)
    }
}

/// The user's Codex home, so delegation uses the same login as the Codex app (plan 29 D2, Q-D2-4).
/// Unit tests and the stock no-turn probe use an empty home that holds no login.
fn codex_home(directory: &IsolatedDirectory) -> Result<PathBuf> {
    #[cfg(test)]
    {
        let home = directory.root.join("codex-home");
        fs::create_dir_all(&home)?;
        Ok(home)
    }
    #[cfg(not(test))]
    {
        let _ = directory;
        super::cloud_upstream::codex_auth_path()?
            .parent()
            .map(Path::to_path_buf)
            .context("Codex home is unknown")
    }
}

/// `-c` values that switch off every MCP server the user's config enables. Codex merges tables,
/// so `mcp_servers={}` cannot remove them; each server is turned off by name.
fn configured_mcp_servers(
    mut connection: AppServerConnection,
    cwd: &Path,
) -> Result<(AppServerConnection, Vec<String>)> {
    let config = connection.isolated_request("config/read", json!({"cwd":cwd}))?;
    let mut disable = Vec::new();
    if let Some(servers) = config["config"]["mcp_servers"].as_object() {
        for (name, server) in servers {
            if server["enabled"] == false {
                continue;
            }
            // Codex splits override keys on `.` and does not read quotes.
            ensure!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                "an MCP server name cannot be switched off for delegation"
            );
            disable.push(format!("mcp_servers.{name}.enabled=false"));
        }
    }
    Ok((connection, disable))
}

fn prepare_thread(
    connection: &mut AppServerConnection,
    cwd: &Path,
    model: Option<&str>,
    instructions: &str,
) -> Result<String> {
    let workspace = protected_thread_workspace(cwd.to_str().context("invalid isolation path")?)?;
    let effective = connection.isolated_request("config/read", json!({"cwd":workspace.cwd}))?;
    let config = effective["config"]
        .as_object()
        .context("missing effective config")?;
    let empty_or = |field: &str, off: &dyn Fn(&Value) -> bool| {
        config.get(field).is_none_or(|value| {
            value.is_null()
                || value.as_object().is_some_and(serde_json::Map::is_empty)
                || off(value)
        })
    };
    let features = &effective["config"]["features"];
    ensure!(
        empty_or("mcp_servers", &|servers| servers.as_object().is_some_and(
            |servers| servers.values().all(|server| server["enabled"] == false)
        )) && empty_or("plugins", &|_| features["plugins"] == false)
            && empty_or("hooks", &|_| features["hooks"] == false),
        "incompatible configuration in isolated app-server"
    );
    let mut overrides = workspace.config;
    overrides.insert("web_search".into(), json!("disabled"));
    overrides.insert("sandbox_read_only".into(), json!({"network_access":false}));
    let mut params = json!({
        "cwd":workspace.cwd,
        "modelProvider":"openai",
        "sandbox":"read-only",
        "approvalPolicy":"never",
        "ephemeral":true,
        "developerInstructions":instructions,
        "config":overrides
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    let response = connection.isolated_request("thread/start", params)?;
    ensure!(
        response["cwd"]
            .as_str()
            .is_some_and(|applied| comparable_path(applied) == comparable_path_of(cwd))
            && response["approvalPolicy"] == "never"
            && response["sandbox"]["type"] == "readOnly"
            && !response["sandbox"]["networkAccess"]
                .as_bool()
                .unwrap_or(false)
            && response["modelProvider"] == "openai"
            && response["thread"].get("path").is_some_and(Value::is_null)
            && response["instructionSources"]
                .as_array()
                .is_none_or(|sources| sources.iter().all(|source| source
                    .as_str()
                    .is_some_and(|path| !Path::new(&comparable_path(path))
                        .starts_with(comparable_path_of(cwd))))),
        "app-server did not apply the isolated thread policy"
    );
    let thread_id = response["thread"]["id"]
        .as_str()
        .context("thread id missing")?;
    ensure!(
        !thread_id.is_empty() && thread_id.len() <= 4096,
        "invalid thread id"
    );
    // Without a limit Codex returns every server. A server the overrides switched off is still
    // listed, as `runtimeStatus: "disabled"` with nothing it can serve.
    let mcp = connection.isolated_request("mcpServerStatus/list", json!({"threadId":thread_id}))?;
    let empty = |value: &Value| {
        value.is_null()
            || value.as_array().is_some_and(Vec::is_empty)
            || value.as_object().is_some_and(serde_json::Map::is_empty)
    };
    ensure!(
        mcp["data"]
            .as_array()
            .is_some_and(|servers| servers.iter().all(|server| {
                server["runtimeStatus"] == "disabled"
                    && ["tools", "resources", "resourceTemplates"]
                        .iter()
                        .all(|field| empty(&server[*field]))
            }))
            && mcp["nextCursor"].is_null(),
        "MCP server available on isolated thread"
    );
    Ok(thread_id.to_owned())
}

/// Codex reports `C:\dir` for a cwd that Akra sent as `\\?\C:\dir`. Compare without the
/// verbatim prefix and, on Windows, without case.
fn comparable_path(path: &str) -> String {
    #[cfg(windows)]
    return path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .to_ascii_lowercase();
    #[cfg(not(windows))]
    return path.to_owned();
}

fn comparable_path_of(path: &Path) -> String {
    comparable_path(&path.to_string_lossy())
}

fn subscription_available(connection: &mut AppServerConnection, cwd: &Path) -> Result<bool> {
    let config = connection.isolated_request("config/read", json!({"cwd":cwd}))?;
    for feature in [
        "shell_tool",
        "unified_exec",
        "code_mode",
        "view_image",
        "apps",
        "plugins",
        "hooks",
        "memories",
    ] {
        ensure!(
            config["config"]["features"][feature] == false,
            "Codex did not switch off delegation tools"
        );
    }
    let account = connection
        .isolated_request("account/read", json!({"refreshToken":false}))
        .map_err(|_| anyhow::anyhow!(AUTH_UNAVAILABLE))?;
    Ok(account["account"]["type"] == "chatgpt")
}

#[derive(Default)]
struct FinalText(RefCell<Option<String>>);

impl AppServerEventSender for FinalText {
    fn try_send_prebounded(
        &self,
        event: ConversationStreamEvent,
    ) -> std::result::Result<(), AppServerEventTrySendError> {
        if let ConversationStreamEvent::AgentMessageCompleted { phase, text, .. } = event
            && phase
                .as_deref()
                .is_none_or(|phase| phase == "final" || phase == "final_answer")
        {
            self.0.replace(Some(text));
        }
        Ok(())
    }
}

fn classify(info: Option<&ConversationTurnErrorInfo>) -> EndReason {
    use ConversationTurnErrorInfo::*;
    match info {
        Some(UsageLimitExceeded | SessionBudgetExceeded) => EndReason::Quota,
        Some(ServerOverloaded | HttpConnectionFailed { .. } | InternalServerError) => {
            EndReason::Transient
        }
        Some(ResponseStreamDisconnected { .. }) => EndReason::Interrupted,
        Some(Unauthorized) => EndReason::NeedsHuman,
        Some(BadRequest | CyberPolicy | ContextWindowExceeded) => EndReason::Rejected,
        _ => EndReason::Unknown,
    }
}

struct IsolatedDirectory {
    root: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
}

impl IsolatedDirectory {
    fn create() -> Result<Self> {
        Self::create_beneath(&std::env::temp_dir())
    }

    fn create_beneath(temp: &Path) -> Result<Self> {
        let temp = super::normalize_absolute_workspace_path(temp);
        ensure!(temp.is_absolute(), "absolute isolation directory required");
        // The process reports its physical cwd. Keep HOME, the private profile and
        // protocol cwd on that same spelling when TMPDIR uses a macOS /var alias.
        let temp = fs::canonicalize(&temp)?;
        // A caller's TMPDIR must not make the isolated process discover repository config.
        for ancestor in temp.ancestors() {
            for marker in [".git", "AGENTS.md", "AGENTS.override.md"] {
                ensure!(
                    !ancestor.join(marker).try_exists()?,
                    "isolation parent has project metadata"
                );
            }
        }
        let root = temp.join(format!("akra-delegation-{:032x}", rand::random::<u128>()));
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder
        };
        #[cfg(not(unix))]
        let builder = fs::DirBuilder::new();
        builder.create(&root)?;
        let directory = Self {
            cwd: root.join("work"),
            home: root.join("home"),
            root,
        };
        crate::private_directory::ensure_private_directory(&directory.root)?;
        builder.create(&directory.cwd)?;
        builder.create(&directory.home)?;
        Ok(directory)
    }
}

impl Drop for IsolatedDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
pub(crate) use tests::Fixture as CodexThreadFixture;
