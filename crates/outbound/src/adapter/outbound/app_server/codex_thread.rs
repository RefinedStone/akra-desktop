//! Dedicated, ephemeral Codex delegation. The sandbox permits local reads.
//! This is not an all-tools-off backend for untrusted review inputs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::approval::AppServerApprovalBroker;
use super::connection::{
    AppServerApprovalMode, AppServerConnection, AppServerConnectionConfig,
    AppServerTurnInterruptSignal, IsolatedTurnStartFailure, codex_command,
};
use super::gateway_upstream::read_codex_version;
use super::{AppServerEventSender, AppServerEventTrySendError, protected_thread_workspace};
use crate::application::port::conversation_stream::ConversationStreamEvent;
use crate::application::port::outbound::akra_work_bot_port::{AkraWorkBotPort, AkraWorkBotRequest};
use crate::application::port::outbound::issue_account_quota_port::IssueAccountQuota;
use crate::domain::akra_work::attempt::{ModelFailure, ModelFailureKind, Role};
use crate::domain::delegation::{Delivery, EndReason};
use crate::domain::turn_terminal::{ConversationTurnErrorInfo, ConversationTurnTerminalOutcome};
use crate::subprocess::command_output_with_timeout;

pub(super) mod account_limits;
pub mod auxiliary;
mod driver;
#[cfg(test)]
mod goal_contract;
pub use driver::CodexThreadDriver;

const MAX_TEXT_BYTES: usize = 1_048_576;
const AUTH_UNAVAILABLE: &str = "codex_auth_unavailable";
const UNAVAILABLE: &str = "codex_unavailable";
const CONFIG_INCOMPATIBLE: &str = "codex_config_incompatible";
/// 격리한 호출 (봇, 읽기 전용 위임, 이슈 판정) 이 받는 가장 낮은 Codex 이다. 옛 판은 `agents.enabled=false` 를 모르고, 그
/// 가운데 0.144.0 은 모델 목록이 정한 sub-agent 도구로 사용자의 agent 역할을 보낸다 (#4658). 보통 대화는 이 판을 보지 않는다.
const MIN_CODEX: [u32; 3] = [0, 145, 0];
/// 이 판부터 `isolatedDynamicTools` 를 안다. 봇의 요청에서 사용자의 전역 지시를 빼는 길은 이것뿐이다. 옛 판은 말없이 버린다.
const ISOLATING_CODEX: [u32; 3] = [0, 179, 0];
const GLOBAL_INSTRUCTIONS: [&str; 2] = ["AGENTS.md", "AGENTS.override.md"];
/// Codex 의 바탕글을 읽지 못할 때 봇이 받는 바탕글이다. 규칙은 봇마다의 `developerInstructions` 에 있다. 글을 바꾸면 봇의 답이
/// 바뀐다.
const BOT_BASE: &str = "너는 Akra의 봇이다. 사용자의 말 듣기, 기획, 일 나누기, 검토 가운데 지시받은 하나를 한다. 규칙은 뒤의 지시에 있다. 도구는 없다. 지정한 모양의 답 하나만 낸다.";
/// 상태의 까닭이다. 뒤에 지금 판을 붙인다. 화면은 이것을 나누어 할 일과 함께 보인다.
const CODEX_TOO_OLD: &str = "codex_too_old:";
const MAX_VERSION_CHARS: usize = 32;
const CODEX_MODELS_TIMEOUT: Duration = Duration::from_secs(10);
const CHATGPT_BASE_URL: &str = "https://chatgpt.com/backend-api/";
const DISABLED_FEATURES: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "code_mode",
    "view_image",
    "apps",
    "plugins",
    "hooks",
    "memories",
    "multi_agent",
    "multi_agent_v2",
    // 사용자가 켜 두면 Codex 가 위의 `multi_agent`, `code_mode`, `apps`, `memories` 를 차례로 다시 켠다.
    "enable_fanout",
    "code_mode_only",
    "connectors",
    "memory_tool",
];
const POLL: Duration = Duration::from_millis(25);

/// Codex 의 판과 부른 모델마다, 답한 모델과 그 바탕글이다.
type CodexBases = HashMap<(String, Option<String>), (String, String)>;

#[derive(Clone, Default)]
pub struct CodexThreadBackend {
    bases: Arc<Mutex<CodexBases>>,
    #[cfg(any(test, feature = "test-support"))]
    fixture: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CodexThreadOutcome {
    Complete(String),
    End {
        reason: EndReason,
        delivery: Delivery,
        terminal: bool,
    },
}

pub(crate) struct CodexThreadRequest<'a> {
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// 봇은 사용자의 전역 지시를 받지 않는다. 봇이 아니면 함께 간다.
    pub bot: bool,
    pub developer_instructions: &'a str,
    pub text: &'a str,
    pub output_schema: Option<Value>,
}

impl AkraWorkBotPort for CodexThreadBackend {
    fn tracks_dispatch(&self) -> bool {
        true
    }

    fn old_codex(&self) -> Option<String> {
        let home = crate::runtime_roots::codex_home().ok()?;
        old_codex_for_bots(&AppServerConnectionConfig::installed_codex(), &home)
    }

    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
    ) -> Result<String> {
        let turn = CodexThreadRequest {
            model: request.model.map(|choice| choice.model.as_str()),
            effort: request.model.map(|choice| choice.effort.as_str()),
            bot: true,
            developer_instructions: request.instructions,
            text: request.data,
            output_schema: Some(request.output_schema),
        };
        match self.run_authorized(turn, cancellation, timeout, None, || {}, |_| {}) {
            CodexThreadOutcome::Complete(text) => Ok(text),
            CodexThreadOutcome::End {
                reason,
                delivery,
                terminal,
            } => {
                let kind = match delivery {
                    Delivery::NotSent => ModelFailureKind::NotSent,
                    Delivery::Observed if terminal => ModelFailureKind::Failed,
                    _ => ModelFailureKind::Unknown,
                };
                Err(ModelFailure {
                    stage: Role::Read,
                    kind,
                    reason,
                }
                .into())
            }
        }
    }
}

impl CodexThreadBackend {
    pub(crate) fn read_account_quota(&self) -> IssueAccountQuota {
        let Ok(directory) = IsolatedDirectory::create() else {
            return IssueAccountQuota::Unknown;
        };
        match self.connect_authenticated(&directory) {
            Ok((mut connection, _, _)) => connection.read_account_quota(),
            Err(_) => IssueAccountQuota::Unknown,
        }
    }
    /// plan 43 §5.5 계량 가드의 읽기이다. 턴을 시작하지 않는다. 읽지 못하면 없다.
    pub fn read_usage(&self) -> Option<crate::domain::delegation::usage::UsageReading> {
        let directory = IsolatedDirectory::create().ok()?;
        let (mut connection, _, _) = self.connect_authenticated(&directory).ok()?;
        connection.read_usage()
    }
    #[cfg(test)]
    fn probe(&self) -> Result<()> {
        let directory = IsolatedDirectory::create()?;
        let signal = AppServerTurnInterruptSignal::default();
        let (mut connection, home) = self
            .connect(&directory, signal)
            .map_err(anyhow::Error::msg)?;
        ensure!(
            !subscription_available(&mut connection).map_err(anyhow::Error::msg)?,
            "fresh test profile unexpectedly authenticated"
        );
        prepare_thread(
            &mut connection,
            &directory.cwd,
            &home,
            None,
            false,
            None,
            "",
        )?;
        Ok(())
    }

    pub fn readiness(&self) -> std::result::Result<(), String> {
        let directory = IsolatedDirectory::create().map_err(|_| UNAVAILABLE)?;
        let (mut connection, _, home) = self.connect_authenticated(&directory)?;
        refuse_old_codex(&connection)?;
        prepare_thread(
            &mut connection,
            &directory.cwd,
            &home,
            None,
            false,
            None,
            "",
        )
        .map_err(|_| UNAVAILABLE)?;
        Ok(())
    }

    fn connect_authenticated(
        &self,
        directory: &IsolatedDirectory,
    ) -> std::result::Result<(AppServerConnection, AppServerTurnInterruptSignal, PathBuf), String>
    {
        let signal = AppServerTurnInterruptSignal::default();
        let (mut connection, home) = self.connect(directory, signal.clone())?;
        if !subscription_available(&mut connection)? {
            return Err(AUTH_UNAVAILABLE.into());
        }
        Ok((connection, signal, home))
    }

    #[cfg(all(test, unix))]
    pub(crate) fn run(
        &self,
        request: CodexThreadRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
        on_started: impl FnOnce(),
    ) -> CodexThreadOutcome {
        self.run_authorized(request, cancellation, timeout, None, on_started, |_| {})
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
        // The provider's own words. They can hold anything: redact them before they leave the adapter.
        on_failed: impl FnOnce(&str),
    ) -> CodexThreadOutcome {
        use CodexThreadOutcome::{Complete, End};
        use Delivery::{NotSent, Observed, Uncertain};
        if request.text.len() > MAX_TEXT_BYTES
            || request.developer_instructions.len() > MAX_TEXT_BYTES
        {
            return End {
                reason: EndReason::Rejected,
                delivery: NotSent,
                terminal: false,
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
                terminal: false,
            };
        }
        let prepared = (|| {
            let directory = IsolatedDirectory::create()?;
            let (mut connection, signal, home) = self
                .connect_authenticated(&directory)
                .map_err(anyhow::Error::msg)?;
            refuse_old_codex(&connection).map_err(anyhow::Error::msg)?;
            let thread = self.start_thread(&mut connection, &directory, &home, &request)?;
            Ok::<_, anyhow::Error>((connection, directory, signal, thread))
        })();
        let (mut connection, directory, signal, thread) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                on_failed(&format!("{error:#}"));
                return End {
                    reason: EndReason::Unavailable,
                    delivery: NotSent,
                    terminal: false,
                };
            }
        };
        if stopped() {
            return End {
                reason: EndReason::Interrupted,
                delivery: NotSent,
                terminal: false,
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
                "runtimeWorkspaceRoots":[],
                "environments":[],
                "sandboxPolicy":{"type":"readOnly","networkAccess":false}
            });
            if let Some(effort) = request.effort {
                params["effort"] = json!(effort);
            }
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
                        terminal: false,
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
                        terminal: false,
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
                    terminal: false,
                };
            }
            let turn_id = match connection.start_isolated_turn(params, &sink, &signal) {
                Err(IsolatedTurnStartFailure::NotSent) => {
                    return End {
                        reason: EndReason::Unavailable,
                        delivery: NotSent,
                        terminal: false,
                    };
                }
                Err(IsolatedTurnStartFailure::Refused) => {
                    return End {
                        reason: EndReason::Rejected,
                        delivery: NotSent,
                        terminal: false,
                    };
                }
                Ok(started) if !started.turn.id.is_empty() && started.turn.id.len() <= 4096 => {
                    Some(started.turn.id)
                }
                _ => {
                    // The isolated thread is unique to this call. Query the
                    // original attempt, never issue another turn/start.
                    match connection.read_thread(&thread, true) {
                        Ok(found) => found.thread.only_turn(),
                        Err(_) => {
                            // Stock ephemeral threads may only expose status.
                            // Even idle does not establish the missing turn's identity.
                            let _ = connection.read_thread(&thread, false);
                            None
                        }
                    }
                }
            };
            let Some(turn_id) = turn_id else {
                return End {
                    reason: EndReason::Unknown,
                    delivery: Uncertain,
                    terminal: false,
                };
            };
            on_started();
            drop(action_guard);
            let Ok(receipt) = connection.wait_for_turn_stream(&thread, &turn_id, &signal, 0, &sink)
            else {
                return End {
                    reason: EndReason::Interrupted,
                    delivery: Observed,
                    terminal: false,
                };
            };
            let terminal_confirmed = receipt.application_delivery
                == crate::domain::turn_terminal::ConversationTurnApplicationDelivery::Confirmed;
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
                            terminal: true,
                        },
                    }
                }
                ConversationTurnTerminalOutcome::Completed if stopped() => End {
                    reason: EndReason::Interrupted,
                    delivery: Observed,
                    terminal: terminal_confirmed,
                },
                ConversationTurnTerminalOutcome::Interrupted => End {
                    reason: EndReason::Interrupted,
                    delivery: Observed,
                    terminal: terminal_confirmed,
                },
                ConversationTurnTerminalOutcome::Failed { error } => {
                    on_failed(&error.summary());
                    End {
                        reason: classify(error.info.as_ref()),
                        delivery: Observed,
                        terminal: true,
                    }
                }
                _ => End {
                    reason: EndReason::Unknown,
                    delivery: Observed,
                    terminal: false,
                },
            }
        });
        // Kill and reap the subprocess before removing its workspace and private home.
        drop(connection);
        outcome
    }

    /// 전역 지시가 있는 사람의 봇만 격리한다. 격리하면 봇의 답이 나빠지므로 (#4691), 없는 사람의 요청은 바꾸지 않는다.
    /// 격리한 봇에게는 Codex 가 그 모델에 쓰는 바탕글을 그대로 준다. 어느 모델인지는 `thread/start` 가 답하므로, 기억한 글이 그
    /// 모델의 것이 아니면 한 번 더 시작한다. 글을 읽지 못해도 전역 지시는 가지 않는다.
    fn start_thread(
        &self,
        connection: &mut AppServerConnection,
        directory: &IsolatedDirectory,
        home: &Path,
        request: &CodexThreadRequest<'_>,
    ) -> Result<String> {
        let isolate = request.bot && has_global_instructions(connection, &directory.cwd, home)?;
        let asked = (
            connection.user_agent.clone(),
            request.model.map(str::to_owned),
        );
        let mut start = |base: Option<String>| {
            let rules = request.developer_instructions;
            let (cwd, base) = (&directory.cwd, base.as_deref());
            prepare_thread(
                connection,
                cwd,
                home,
                request.model,
                request.bot,
                base,
                rules,
            )
        };
        if !isolate {
            return Ok(start(None)?.0);
        }
        let bases = || self.bases.lock().unwrap_or_else(PoisonError::into_inner);
        let known = bases().get(&asked).cloned();
        let (known_model, known_text) = known.unzip();
        let (thread, model) = start(Some(bot_base(known_text.as_deref())))?;
        if model.is_none() || model == known_model {
            return Ok(thread);
        }
        let text = model
            .as_deref()
            .and_then(|model| self.codex_base(directory, home, model));
        if text.is_none() && known_model.is_none() {
            return Ok(thread); // 이미 짧은 글로 시작했다.
        }
        let base = bot_base(text.as_deref());
        if let Some(read) = model.zip(text) {
            bases().insert(asked, read);
        }
        Ok(start(Some(base))?.0)
    }

    /// 설치된 Codex 가 그 모델에 쓰는 바탕글이다. `debug` 는 바뀔 수 있는 명령이므로, 모양이 다르면 없는 것으로 본다.
    fn codex_base(
        &self,
        directory: &IsolatedDirectory,
        home: &Path,
        model: &str,
    ) -> Option<String> {
        let mut command = codex_command(&self.process(directory, home, &[]).ok()?).ok()?;
        command
            .args(["debug", "models"])
            .current_dir(&directory.cwd)
            .stdin(Stdio::null());
        let label = "codex debug models";
        let output = command_output_with_timeout(&mut command, label, CODEX_MODELS_TIMEOUT).ok()?;
        let listed: Value = serde_json::from_slice(&output.stdout).ok()?;
        let models = listed["models"].as_array()?;
        let found = models.iter().find(|listed| listed["slug"] == model)?;
        let text = found["base_instructions"].as_str()?;
        (!text.is_empty() && text.len() <= MAX_TEXT_BYTES).then(|| text.to_owned())
    }

    fn connect(
        &self,
        directory: &IsolatedDirectory,
        signal: AppServerTurnInterruptSignal,
    ) -> std::result::Result<(AppServerConnection, PathBuf), String> {
        let home = self.codex_home(directory).map_err(|_| UNAVAILABLE)?;
        // Read only the user's configuration, never the credential file. Known
        // enabled MCP servers are off before the very first process is spawned.
        // Effective config is still authoritative; unknown layers fail closed.
        let disable = configured_mcp_overrides(&home).map_err(|_| CONFIG_INCOMPATIBLE)?;
        let mut connection = self
            .spawn(directory, &home, &disable, signal)
            .map_err(|_| UNAVAILABLE)?;
        // 옛 판은 아래의 확인도 넘지 못할 수 있다. 그때에도 할 일은 Codex 를 올리는 것이다.
        let old = refuse_old_codex(&connection).err();
        read_checked_config(&mut connection, &directory.cwd)
            .and_then(|_| read_checked_features(&mut connection))
            .map_err(|reason| old.unwrap_or_else(|| reason.into()))?;
        Ok((connection, home))
    }

    #[cfg_attr(not(any(test, feature = "test-support")), allow(unused_variables))]
    fn codex_home(&self, directory: &IsolatedDirectory) -> Result<PathBuf> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fixture) = &self.fixture {
            let home = directory.root.join("codex-home");
            fs::create_dir_all(&home)?;
            if let Some(parent) = fixture.parent() {
                let config = parent.join("config.toml");
                if config.try_exists()? {
                    fs::copy(config, home.join("config.toml"))?;
                }
            }
            return Ok(home);
        }
        let home = crate::runtime_roots::codex_home()?;
        ensure!(home.is_absolute(), "Codex home must be absolute");
        Ok(home)
    }

    fn process(
        &self,
        directory: &IsolatedDirectory,
        codex_home: &Path,
        disable: &[String],
    ) -> Result<AppServerConnectionConfig> {
        let (cwd, home) = (&directory.cwd, &directory.home);
        #[cfg(any(test, feature = "test-support"))]
        if let Some(fixture) = &self.fixture {
            return Ok(AppServerConnectionConfig::isolated_delegation_fixture(
                cwd, home, codex_home, disable, fixture,
            ));
        }
        AppServerConnectionConfig::isolated_delegation(cwd, home, codex_home, disable)
    }

    fn spawn(
        &self,
        directory: &IsolatedDirectory,
        codex_home: &Path,
        disable: &[String],
        signal: AppServerTurnInterruptSignal,
    ) -> Result<AppServerConnection> {
        let config = self.process(directory, codex_home, disable)?;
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

/// 격리한 thread 에는 Codex 가 날짜를 넣지 않는다. "지난주" 를 풀려면 있어야 한다.
fn bot_base(codex: Option<&str>) -> String {
    let today = chrono::Local::now().format("%Y-%m-%d (UTC%:z)");
    format!("{}\n\n오늘은 {today}이다.", codex.unwrap_or(BOT_BASE))
}

/// Collect enabled server names without starting a discovery app-server.
/// Unknown effective layers are rejected later rather than retried around.
fn configured_mcp_overrides(home: &Path) -> Result<Vec<String>> {
    use std::collections::BTreeSet;
    let content = match fs::read_to_string(home.join("config.toml")) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let config: toml::Value = toml::from_str(&content).context("invalid Codex configuration")?;
    let mut names = BTreeSet::new();
    let mut collect = |section: &toml::Value| -> Result<()> {
        if let Some(servers) = section.get("mcp_servers") {
            let servers = servers.as_table().context("invalid MCP table")?;
            for (name, server) in servers {
                let server = server.as_table().context("invalid MCP server")?;
                if server.get("enabled").and_then(toml::Value::as_bool) == Some(false) {
                    continue;
                }
                ensure!(
                    !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                    "an MCP server name cannot be switched off for delegation"
                );
                names.insert(name.clone());
            }
        }
        Ok(())
    };
    collect(&config)?;
    if let Some(profiles) = config.get("profiles") {
        for profile in profiles
            .as_table()
            .context("invalid Codex profiles")?
            .values()
        {
            collect(profile)?;
        }
    }
    Ok(names
        .into_iter()
        .map(|name| format!("mcp_servers.{name}.enabled=false"))
        .collect())
}

fn read_checked_config(
    connection: &mut AppServerConnection,
    cwd: &Path,
) -> std::result::Result<Value, &'static str> {
    let effective = connection
        .isolated_request("config/read", json!({"cwd":cwd}))
        .map_err(|_| UNAVAILABLE)?;
    let config = &effective["config"];
    let disabled = config["mcp_servers"]
        .as_object()
        .is_some_and(|servers| servers.values().all(|server| server["enabled"] == false));
    if !disabled
        || !DISABLED_FEATURES
            .iter()
            .all(|feature| config["features"][*feature] == false)
        || config["skills"]["include_instructions"] != false
        || config["web_search"] != "disabled"
        || config["model_provider"] != "openai"
        || config["chatgpt_base_url"] != CHATGPT_BASE_URL
        // Unset is the only safe value: an explicit openai_base_url replaces the
        // ChatGPT backend and a subscription login then fails with 401.
        || !config["openai_base_url"].is_null()
    {
        return Err(CONFIG_INCOMPATIBLE);
    }
    Ok(config.clone())
}

/// 봇에게 보내지 않을 사용자의 글이 있는가? Codex 는 정하지 않은 설정을 null 로 답한다. 그렇게 답하지 않으면 있다고 본다.
fn has_global_instructions(
    connection: &mut AppServerConnection,
    cwd: &Path,
    home: &Path,
) -> Result<bool> {
    let config = read_checked_config(connection, cwd).map_err(anyhow::Error::msg)?;
    let set = |key| config.get(key) != Some(&Value::Null);
    Ok(set("instructions") || set("model_instructions_file") || has_global_file(home))
}

/// 읽지 못한 파일은 있다고 본다.
fn has_global_file(home: &Path) -> bool {
    GLOBAL_INSTRUCTIONS
        .iter()
        .any(|name| match fs::read(home.join(name)) {
            Ok(text) => !text.trim_ascii().is_empty(),
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        })
}

/// `config/read` 는 적은 값을 준다. Codex 는 그 뒤에 다른 설정을 보고 끈 기능을 다시 켤 수 있어, 맞춘 뒤의 값도 묻는다.
/// 이 값은 프로세스에 하나이므로 연결마다 한 번만 묻는다.
fn read_checked_features(
    connection: &mut AppServerConnection,
) -> std::result::Result<(), &'static str> {
    let listed = connection
        .isolated_request("experimentalFeature/list", json!({}))
        .map_err(|_| UNAVAILABLE)?;
    let features = listed["data"].as_array().ok_or(CONFIG_INCOMPATIBLE)?;
    // Codex 0.160 부터 `unified_exec` 은 끌 수 없다. 셸 도구는 `shell_tool=false` 가 뺀다.
    let back_on = features.iter().any(|feature| {
        feature["enabled"] != false
            && feature["name"]
                .as_str()
                .is_none_or(|name| name != "unified_exec" && DISABLED_FEATURES.contains(&name))
    });
    if features.is_empty() || !listed["nextCursor"].is_null() || back_on {
        return Err(CONFIG_INCOMPATIBLE);
    }
    Ok(())
}

fn prepare_thread(
    connection: &mut AppServerConnection,
    cwd: &Path,
    codex_home: &Path,
    model: Option<&str>,
    bot: bool,
    base: Option<&str>,
    instructions: &str,
) -> Result<(String, Option<String>)> {
    let workspace = protected_thread_workspace(cwd.to_str().context("invalid isolation path")?)?;
    read_checked_config(connection, Path::new(&workspace.cwd)).map_err(anyhow::Error::msg)?;
    let mut overrides = workspace.config;
    overrides.insert("web_search".into(), json!("disabled"));
    overrides.insert("sandbox_read_only".into(), json!({"network_access":false}));
    overrides.insert("agents".into(), json!({"enabled":false}));
    overrides.insert(
        "skills".into(),
        json!({"include_instructions":false, "config":every_skill_off(connection, &workspace.cwd)?}),
    );
    // 빈 `environments` 는 임시 폴더의 경로를 요청에서 뺀다. 그 경로에 OS 사용자 이름이 있다.
    let mut params = json!({
        "cwd":workspace.cwd,
        "modelProvider":"openai",
        "sandbox":"read-only",
        "approvalPolicy":"never",
        "ephemeral":true,
        "runtimeWorkspaceRoots":[],
        "environments":[],
        "developerInstructions":instructions,
        "config":overrides
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    if let Some(base) = base {
        params["baseInstructions"] = json!(base);
        params["isolatedDynamicTools"] = json!(true);
        params["dynamicTools"] = json!([]);
    }
    let response = connection.isolated_request("thread/start", params)?;
    ensure!(
        response["cwd"]
            .as_str()
            .is_some_and(|applied| comparable_path(applied) == comparable_path_of(cwd))
            && response["approvalPolicy"] == "never"
            && response["sandbox"]["type"] == "readOnly"
            && response["sandbox"]["networkAccess"] == false
            && response["modelProvider"] == "openai"
            && response["thread"].get("path").is_some_and(Value::is_null)
            && allowed_instruction_sources(&response["instructionSources"], codex_home),
        "app-server did not apply the isolated thread policy"
    );
    // 전역 지시를 하나라도 읽은 thread 에는 봇의 글을 보내지 않는다. 없다고 본 바로 뒤에 생긴 파일도 여기서 막는다.
    // 격리한 때에는 새 판은 적용했다고 답한다. 옛 판은 말없이 버린다.
    ensure!(
        !bot || response["instructionSources"] == json!([])
            && (base.is_none()
                || response["isolatedDynamicTools"] == true
                || old_codex(&connection.user_agent, ISOLATING_CODEX).is_some()),
        "codex_global_instructions"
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
    ensure!(
        disabled_mcp_status(&mcp),
        "MCP server available on isolated thread"
    );
    let model = response["model"].as_str().map(str::to_owned);
    Ok((thread_id.to_owned(), model))
}

/// 보내는 글에 `$이름` 이 있으면 Codex 는 목록을 끈 뒤에도 그 skill 의 경로와 본문을 요청에 넣는다. 한 번에 모두 끄는
/// 설정은 없으므로 찾은 것을 하나씩 끈다. 목록을 읽지 못하면 thread 를 시작하지 않는다.
fn every_skill_off(connection: &mut AppServerConnection, cwd: &str) -> Result<Vec<Value>> {
    let listed = connection.isolated_request("skills/list", json!({"cwds":[cwd]}))?;
    let skills = listed["data"][0]["skills"]
        .as_array()
        .context("skill list missing")?;
    skills
        .iter()
        .map(|skill| {
            let path = skill["path"].as_str().context("skill path missing")?;
            Ok(json!({"path":path, "enabled":false}))
        })
        .collect()
}

/// 부르기 전에 보는 옛 판이다. 답을 기억하지 않는다: Gateway 가 켜진 동안에도 판을 올리거나 내릴 수 있다.
pub(crate) fn installed_old_codex() -> Option<String> {
    old_codex_of(&AppServerConnectionConfig::installed_codex(), MIN_CODEX)
}

/// 봇은 전역 지시가 있으면 그것을 뺄 수 있는 판이어야 한다. 여기서 보면 시도를 쓰지 않고 쉰다.
fn old_codex_for_bots(config: &AppServerConnectionConfig, home: &Path) -> Option<String> {
    let global = has_global_file(home);
    old_codex_of(config, if global { ISOLATING_CODEX } else { MIN_CODEX })
}

fn old_codex_of(config: &AppServerConnectionConfig, min: [u32; 3]) -> Option<String> {
    old_codex(&read_codex_version(config)?, min)
}

fn refuse_old_codex(connection: &AppServerConnection) -> std::result::Result<(), String> {
    match old_codex(&connection.user_agent, MIN_CODEX) {
        Some(version) => Err(format!("{CODEX_TOO_OLD}{version}")),
        None => Ok(()),
    }
}

/// `codex-cli 0.144.0` 이나 `akra/0.144.0 (…)` 이 말하는 옛 판이다. 판을 읽지 못하거나 소스에서 만든 0.0.0 이면 옛 판으로
/// 보지 않는다. 그것이 사실은 옛 판이면 `agents.enabled=false` 를 역할로 읽어 `thread/start` 를 거절한다.
fn old_codex(told: &str, min: [u32; 3]) -> Option<String> {
    let mut words = told.split(['/', ' ']);
    let version = words.find(|word| word.starts_with(|c: char| c.is_ascii_digit()))?;
    let (numbers, ahead) = version
        .split_once('-')
        .map_or((version, false), |(numbers, _)| (numbers, true));
    let numbers: Vec<u32> = numbers.split('.').map_while(|it| it.parse().ok()).collect();
    let old = numbers.len() == min.len()
        && numbers != [0, 0, 0]
        && (numbers[..] < min[..] || (numbers == min && ahead));
    old.then(|| version.chars().take(MAX_VERSION_CHARS).collect())
}

fn disabled_mcp_status(mcp: &Value) -> bool {
    mcp["data"].as_array().is_some_and(|servers| {
        servers.iter().all(|server| {
            server["runtimeStatus"] == "disabled"
                && server["tools"]
                    .as_object()
                    .is_some_and(serde_json::Map::is_empty)
                && server["resources"].as_array().is_some_and(Vec::is_empty)
                && server["resourceTemplates"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
        })
    }) && mcp.get("nextCursor").is_some_and(Value::is_null)
}

/// Only the explicitly shared global instruction files may be loaded. Resolve
/// aliases to their existing physical files; reject other or malformed sources.
fn allowed_instruction_sources(sources: &Value, home: &Path) -> bool {
    let allowed: Vec<_> = GLOBAL_INSTRUCTIONS
        .into_iter()
        .filter_map(|name| fs::canonicalize(home.join(name)).ok())
        .collect();
    sources.as_array().is_some_and(|sources| {
        sources.iter().all(|source| {
            source.as_str().is_some_and(|source| {
                let path = Path::new(source);
                path.is_absolute()
                    && fs::canonicalize(path).is_ok_and(|canonical| allowed.contains(&canonical))
            })
        })
    })
}

/// Codex can report ordinary drive/UNC paths instead of verbatim Windows paths.
fn comparable_path(path: &str) -> String {
    #[cfg(windows)]
    {
        if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{unc}").to_ascii_lowercase();
        }
        path.strip_prefix(r"\\?\")
            .unwrap_or(path)
            .to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    path.to_owned()
}

fn comparable_path_of(path: &Path) -> String {
    comparable_path(&path.to_string_lossy())
}

fn subscription_available(
    connection: &mut AppServerConnection,
) -> std::result::Result<bool, &'static str> {
    let account = connection
        .isolated_request("account/read", json!({"refreshToken":false}))
        .map_err(|_| UNAVAILABLE)?;
    match account.get("account") {
        Some(Value::Null) => Ok(false),
        Some(value) if value["type"] == "chatgpt" => Ok(true),
        Some(value) if value["type"] == "apiKey" => Ok(false),
        _ => Err(UNAVAILABLE),
    }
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

#[cfg(all(unix, any(test, feature = "test-support")))]
pub mod test_support;
#[cfg(all(unix, any(test, feature = "test-support")))]
pub use test_support::Fixture as CodexThreadFixture;
