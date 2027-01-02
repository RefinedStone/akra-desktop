//! 병렬 작업자, 계획 작업자, Desktop 대화의 턴을 수정하지 않은 `claude` CLI 로 실행한다 (plan 17 R7).
//! 실행 한 번이 턴 하나이다. 로그인은 `claude` 가 맡고, Akra 는 그 자격 증명을 읽지 않는다.
mod host;
mod planning;
mod process;
mod stream;

#[cfg(all(test, unix))]
mod tests;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde_json::json;

use self::host::ApprovalInbox;
pub use self::host::{ClaudeGatewayUpstream, ClaudeTalks, PERMISSION_COMMAND, ask_permission};
pub(crate) use self::planning::ClaudePlanningThreadLauncher;
use self::process::{ClaudeProcess, ProcessOutput};
use self::stream::{ClaudeEvent, ClaudeResult, ClaudeToolUse};
use super::app_server::{
    WorkerExecutionPolicy, WorkerStopSignal, new_uuid, verified_evidence_root,
};
use crate::application::port::conversation_stream::{
    ConversationStreamEvent, ConversationStreamSender,
};
use crate::application::port::outbound::parallel_agent_worker_port::{
    ParallelAgentWorkerPort, ParallelAgentWorkerResumeRequest,
    ParallelAgentWorkerStartAuthorization, ParallelAgentWorkerStreamRequest,
};
use crate::domain::conversation::{ConversationToolActivity, ConversationToolActivityKind};
use crate::domain::conversation_runtime_envelope::{
    ConversationRuntimeApprovalPolicy, ConversationRuntimeConfigurationObservation,
    ConversationRuntimeConfigurationRequest, ConversationRuntimeEnvelope,
    ConversationRuntimeLaunchEnvironment, ConversationRuntimeObservedValue,
    ConversationRuntimeRequestedValue, ConversationRuntimeSandboxPolicy,
};
use crate::domain::parallel_agent_profile::{claude_session_id, claude_thread_id};
use crate::domain::planning::{PostTurnContinuationPermit, canonical_active_planning_file_path};
use crate::domain::terminal_bridge_attachment::{
    TerminalBridgeAttachmentMode, TerminalBridgeAttachmentProfile, TerminalBridgeRecoveryAnchor,
};
use crate::domain::turn_terminal::{
    ConversationTurnApplicationDelivery, ConversationTurnApplicationDeliveryFailure,
    ConversationTurnObservations, ConversationTurnTerminalOutcome, ConversationTurnTerminalReceipt,
    ConversationTurnTerminalUncertainty,
};

/// `claude` 가 첫 `init` 을 보낼 때까지 기다리는 시간이다. 사용자의 시작 hook 이 앞에 돌 수 있다.
const INIT_TIMEOUT: Duration = Duration::from_secs(60);
/// 프로젝트 설정을 읽지 않으므로 저장소의 지시 파일도 자동으로 들어오지 않는다.
const REPOSITORY_GUIDE_INSTRUCTION: &str = "Before you change files, read AGENTS.md and CLAUDE.md in the working directory when they exist, and follow them.";
const NO_SANDBOX: &str = "이 컴퓨터의 Claude Code 가 sandbox 를 켤 수 없어서 턴을 시작하지 않았습니다. Akra 는 sandbox 없이 명령을 실행하지 않습니다.";

pub struct ClaudeCliWorkerAdapter {
    /// 시험만 정한다. 없으면 실행할 때 PATH 에서 찾는다. `claude` 가 없어도 Codex 작업자는 돌아야 한다.
    executable: Option<PathBuf>,
    policy: WorkerExecutionPolicy,
    stop: WorkerStopSignal,
    init_timeout: Duration,
}

enum Session<'a> {
    New {
        developer_instructions: &'a str,
    },
    /// 이어 갈 수 없는 세션이다. Claude 가 기록 파일을 남기지 않는다.
    Ephemeral {
        developer_instructions: &'a str,
    },
    Resumed {
        session_id: &'a str,
        /// 시스템 프롬프트의 덧붙임은 세션에 남지 않는다. 필요하면 턴마다 다시 준다.
        developer_instructions: Option<&'a str>,
    },
}

struct Turn<'a> {
    cwd: &'a str,
    evidence_root: Option<&'a Path>,
    prompt: &'a str,
    service_name: &'a str,
    session: Session<'a>,
    environment: Vec<(&'a str, &'a str)>,
    continuation_permit: Option<PostTurnContinuationPermit>,
    /// 지켜보는 사람이 있을 때만 있다. 없으면 물어야 하는 호출은 거절된다.
    approvals: Option<&'a ApprovalInbox>,
    /// `--restricted` 인 실행에도 쓸 사용자의 설정이다. 권한을 넓히는 값은 부르는 쪽이 넣지 않는다.
    user_settings: Option<&'a serde_json::Value>,
}

impl Turn<'_> {
    fn superseded(&self) -> bool {
        self.continuation_permit
            .as_ref()
            .is_some_and(|permit| !permit.is_current())
    }
}

struct TurnIdentity {
    session_id: String,
    thread_id: String,
    turn_id: String,
}

impl ClaudeCliWorkerAdapter {
    pub fn new(policy: WorkerExecutionPolicy, stop: WorkerStopSignal) -> Self {
        Self {
            executable: None,
            policy,
            stop,
            init_timeout: INIT_TIMEOUT,
        }
    }

    fn run(
        &self,
        turn: Turn<'_>,
        event_sender: &ConversationStreamSender,
        start_authorization: Option<&dyn ParallelAgentWorkerStartAuthorization>,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let result = self.run_turn(&turn, event_sender, start_authorization);
        if let Err(error) = &result {
            let _ = event_sender.send(ConversationStreamEvent::Failed {
                message: error.to_string(),
            });
        }
        result
    }

    fn run_turn(
        &self,
        turn: &Turn<'_>,
        event_sender: &ConversationStreamSender,
        start_authorization: Option<&dyn ParallelAgentWorkerStartAuthorization>,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let session_id = match turn.session {
            Session::New { .. } | Session::Ephemeral { .. } => new_uuid(),
            Session::Resumed { session_id, .. } => session_id.to_string(),
        };
        let identity = TurnIdentity {
            thread_id: claude_thread_id(&session_id),
            turn_id: new_uuid(),
            session_id,
        };
        let command = self.command(turn, &identity.session_id)?;
        let watch = self.stop.watch();
        let stop = || watch.requested(&identity.thread_id, &identity.turn_id) || turn.superseded();
        if stop() {
            bail!("claude worker was stopped before its launch");
        }

        // 프로세스 시작이 곧 턴 시작이다. 시작 허가를 `init` 을 볼 때까지 쥔다.
        let action_guard = start_authorization
            .map(|authorization| authorization.acquire())
            .transpose()?;
        if let Some(guard) = &action_guard {
            guard.validate()?;
        }
        let mut process = ClaudeProcess::spawn(command, turn.prompt)?;
        let model = self.wait_for_init(&mut process, turn.cwd, &identity, &stop)?;
        self.send_started_events(turn, &identity, model, event_sender)?;
        drop(action_guard);

        let (outcome, changed_planning_file_paths) =
            stream_turn(&mut process, &identity, &stop, event_sender)?;
        let receipt =
            ConversationTurnTerminalReceipt::new(identity.thread_id, identity.turn_id, outcome)
                .with_observations(ConversationTurnObservations::new(
                    changed_planning_file_paths,
                ))
                .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed);
        Ok(deliver_terminal(receipt, event_sender))
    }

    fn command(&self, turn: &Turn<'_>, session_id: &str) -> Result<Command> {
        let cwd = Path::new(turn.cwd);
        if !cwd.is_absolute() {
            bail!("claude worker workspace must be absolute");
        }
        let executable = match &self.executable {
            Some(executable) => executable.clone(),
            None => crate::trusted_executable::resolve_operator_program("claude", cwd)
                .map_err(|error| anyhow!("failed to find a native `claude` CLI: {error:#}"))?,
        };
        let mut command = Command::new(executable);
        super::app_server::connection::configure_hub_app_server_process_environment(
            &mut command,
            ["CLAUDE_CONFIG_DIR".to_string()],
        );
        super::app_server::connection::configure_worker_akra_cli_environment(&mut command);
        command
            // Akra 를 Claude Code 안에서 띄웠을 때 작업자가 자기를 그 세션의 자식으로 보지 않게 한다.
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CODE_ENTRYPOINT")
            // Codex 는 이 키를 도구에 주지 않는다. Claude 의 셸 명령은 환경을 물려받으므로 아예 넘기지 않는다.
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            // 백그라운드 작업은 시간 제한에 잘려도 종료 코드가 0 이다. 그러면 덜 끝난 작업이 완료로 보인다.
            .env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
            .current_dir(cwd)
            .args(["-p", "--output-format", "stream-json", "--verbose"])
            // Monitor 는 위의 환경 변수로 꺼지지 않는 백그라운드 도구이다.
            .args(["--strict-mcp-config", "--disallowedTools", "Monitor"])
            // 물어야 하는 호출은 기다리지 않고 거절한다. `approvals` 의 hook 은 그 앞에서 사용자에게 묻는다.
            .args(["--permission-prompts", "none"])
            .args(self.permission_args(turn)?)
            .envs(turn.environment.iter().copied());
        let with_guide = |instructions: &str| {
            [
                "--append-system-prompt".to_string(),
                format!("{instructions}\n\n{REPOSITORY_GUIDE_INSTRUCTION}"),
            ]
        };
        match turn.session {
            Session::New {
                developer_instructions,
            } => command
                .args(["--session-id", session_id])
                .args(with_guide(developer_instructions)),
            Session::Ephemeral {
                developer_instructions,
            } => command
                .args(["--no-session-persistence", "--session-id", session_id])
                .args(["--append-system-prompt", developer_instructions]),
            Session::Resumed {
                developer_instructions,
                ..
            } => command
                .args(["--resume", session_id])
                .args(developer_instructions.map(with_guide).into_iter().flatten()),
        };
        Ok(command)
    }

    /// 저장소의 설정은 항상 읽지 않는다. 저장소가 hook 이나 권한을 넣지 못하게 한다 (Codex 의 untrusted 프로젝트).
    /// 권한이 좁은 정책은 `--restricted` 로 사용자 설정도 읽지 않는다. 사용자의 허용 규칙이 정책을 넓히지 못한다.
    fn permission_args(&self, turn: &Turn<'_>) -> Result<Vec<String>> {
        let args = |values: &[&str]| values.iter().map(|value| value.to_string()).collect();
        Ok(match &self.policy.sandbox {
            ConversationRuntimeSandboxPolicy::DangerFullAccess
                if self.policy.approval == ConversationRuntimeApprovalPolicy::Never =>
            {
                args(&[
                    "--setting-sources",
                    "user",
                    "--permission-mode",
                    "bypassPermissions",
                ])
            }
            ConversationRuntimeSandboxPolicy::DangerFullAccess => args(&[
                "--setting-sources",
                "user",
                "--permission-mode",
                "acceptEdits",
            ]),
            ConversationRuntimeSandboxPolicy::WorkspaceWrite { .. } => {
                let evidence_root = verified_evidence_root(turn.evidence_root)?;
                let mut args: Vec<String> = args(&[
                    "--restricted",
                    "--tools",
                    "Bash,Read,Grep,Glob,Edit,Write,NotebookEdit",
                    "--permission-mode",
                    "acceptEdits",
                ]);
                if let Some(root) = &evidence_root {
                    args.extend(["--add-dir".to_string(), root.clone()]);
                }
                let mut settings = json!({
                    "sandbox": {
                        "enabled": true,
                        "failIfUnavailable": true,
                        "autoAllowBashIfSandboxed": true,
                        "allowUnsandboxedCommands": false,
                        "filesystem": { "allowWrite": evidence_root.iter().collect::<Vec<_>>() },
                        "network": { "strictAllowlist": true },
                    }
                });
                if let Some(approvals) = turn.approvals {
                    approvals.configure(&mut settings)?;
                }
                let user = turn.user_settings.and_then(|user| user.as_object());
                for (name, value) in user.into_iter().flatten() {
                    settings[name] = value.clone();
                }
                args.extend(["--settings".to_string(), settings.to_string()]);
                args
            }
            // 모르는 정책은 가장 좁은 권한으로 실행한다.
            _ => args(&[
                "--restricted",
                "--tools",
                "Read,Grep,Glob",
                "--permission-mode",
                "dontAsk",
            ]),
        })
    }

    fn wait_for_init(
        &self,
        process: &mut ClaudeProcess,
        cwd: &str,
        identity: &TurnIdentity,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<String>> {
        let deadline = Instant::now() + self.init_timeout;
        loop {
            if stop() {
                bail!("claude worker was stopped before its turn started");
            }
            if Instant::now() >= deadline {
                bail!("claude did not start its session in time");
            }
            match process.next()? {
                ProcessOutput::Line(line) => {
                    for event in stream::parse_line(&line) {
                        match event {
                            ClaudeEvent::Init {
                                session_id,
                                cwd: observed_cwd,
                                model,
                            } => {
                                if session_id != identity.session_id {
                                    bail!("claude started a different session");
                                }
                                process::ensure_same_directory(cwd, &observed_cwd)?;
                                return Ok(model);
                            }
                            ClaudeEvent::Result(_) if stream::sandbox_unavailable(&line) => {
                                bail!(NO_SANDBOX);
                            }
                            ClaudeEvent::Result(ClaudeResult { outcome, .. }) => {
                                bail!(
                                    "claude ended before its turn started: {}",
                                    outcome.status_error_summary()
                                );
                            }
                            _ => {}
                        }
                    }
                }
                ProcessOutput::Idle => {}
                ProcessOutput::Ended(status) => {
                    return Err(anyhow!(
                        "claude exited before its turn started ({}): {}",
                        exit_label(status),
                        process.stderr_head()
                    ));
                }
            }
        }
    }

    fn send_started_events(
        &self,
        turn: &Turn<'_>,
        identity: &TurnIdentity,
        model: Option<String>,
        event_sender: &ConversationStreamSender,
    ) -> Result<()> {
        let mode = match turn.session {
            Session::New { .. } | Session::Ephemeral { .. } => {
                TerminalBridgeAttachmentMode::ProviderLaunch
            }
            Session::Resumed { .. } => TerminalBridgeAttachmentMode::ProviderReattach,
        };
        let request = ConversationRuntimeConfigurationRequest {
            model_provider: ConversationRuntimeRequestedValue::Value("anthropic".to_string()),
            cwd: ConversationRuntimeRequestedValue::Value(turn.cwd.to_string()),
            approval_policy: ConversationRuntimeRequestedValue::Value(self.policy.approval.clone()),
            sandbox: ConversationRuntimeRequestedValue::Value(self.policy.sandbox.clone()),
            ..Default::default()
        };
        let applied = ConversationRuntimeConfigurationObservation {
            model: model.map_or(
                ConversationRuntimeObservedValue::Missing,
                ConversationRuntimeObservedValue::Observed,
            ),
            cwd: ConversationRuntimeObservedValue::Observed(turn.cwd.to_string()),
            ..Default::default()
        };
        for event in [
            ConversationStreamEvent::attachment_observed(TerminalBridgeAttachmentProfile::new(
                mode,
                TerminalBridgeRecoveryAnchor::ProviderThreadId,
            )),
            ConversationStreamEvent::ThreadPrepared {
                thread_id: identity.thread_id.clone(),
                title: turn.service_name.to_string(),
                cwd: turn.cwd.to_string(),
                runtime_envelope: Box::new(ConversationRuntimeEnvelope::prepared(
                    request.clone(),
                    applied,
                    ConversationRuntimeLaunchEnvironment::unknown(),
                    ConversationRuntimeObservedValue::Missing,
                )),
            },
            ConversationStreamEvent::TurnStarted {
                turn_id: identity.turn_id.clone(),
                runtime_request: Box::new(request),
            },
        ] {
            send(event_sender, event)?;
        }
        Ok(())
    }
}

/// 프로세스가 끝날 때까지 읽는다. 결과가 여러 번 오면 마지막 것이 턴의 결과이다.
fn stream_turn(
    process: &mut ClaudeProcess,
    identity: &TurnIdentity,
    stop: &dyn Fn() -> bool,
    event_sender: &ConversationStreamSender,
) -> Result<(ConversationTurnTerminalOutcome, Vec<String>)> {
    let mut last_result = None;
    let mut planning_paths = Vec::new();
    let mut message = PendingMessage::default();
    loop {
        if stop() {
            process.stop();
            message.send(event_sender)?;
            return Ok((ConversationTurnTerminalOutcome::Interrupted, planning_paths));
        }
        let line = match process.next()? {
            ProcessOutput::Line(line) => line,
            ProcessOutput::Idle => continue,
            ProcessOutput::Ended(status) => {
                message.send(event_sender)?;
                return Ok((
                    terminal_outcome(last_result, status, &identity.session_id),
                    planning_paths,
                ));
            }
        };
        for event in stream::parse_line(&line) {
            if !matches!(&event, ClaudeEvent::Text { message_id, .. } if *message_id == message.id)
            {
                message.send(event_sender)?;
            }
            match event {
                ClaudeEvent::Result(result) => last_result = Some(result),
                ClaudeEvent::Init { .. } | ClaudeEvent::PromptSuggestion(_) => {}
                ClaudeEvent::Text {
                    message_id,
                    item_id,
                    text,
                } => message.add(message_id, item_id, text),
                ClaudeEvent::Tool { item_id, use_ } => {
                    if let ClaudeToolUse::FileChange(path) = &use_
                        && let Some(path) = canonical_active_planning_file_path(path)
                        && !planning_paths.iter().any(|known| known == path)
                    {
                        planning_paths.push(path.to_string());
                    }
                    send(event_sender, tool_activity(item_id, use_))?;
                }
                ClaudeEvent::Retrying {
                    attempt,
                    max_retries,
                } => send_status(
                    event_sender,
                    format!("Claude API retry {attempt}/{max_retries}"),
                )?,
                ClaudeEvent::PermissionDenied { tool_name } => send_status(
                    event_sender,
                    format!("Claude worker policy denied `{tool_name}`"),
                )?,
            }
        }
    }
}

/// 아직 끝나지 않은 메시지의 글이다. 받는 쪽은 마지막 메시지만 쓰므로, 블록마다 보내면 앞 블록의 명령을 잃는다.
#[derive(Default)]
struct PendingMessage {
    id: String,
    item_id: String,
    blocks: Vec<String>,
}

impl PendingMessage {
    fn add(&mut self, id: String, item_id: String, text: String) {
        if self.blocks.is_empty() {
            self.id = id;
            self.item_id = item_id;
        }
        self.blocks.push(text);
    }

    fn send(&mut self, event_sender: &ConversationStreamSender) -> Result<()> {
        let message = std::mem::take(self);
        if message.blocks.is_empty() {
            return Ok(());
        }
        send(
            event_sender,
            ConversationStreamEvent::AgentMessageCompleted {
                item_id: message.item_id,
                phase: None,
                // 코드 블록의 닫는 줄 뒤에 다음 블록의 글이 붙지 않게 한다.
                text: message.blocks.join("\n"),
            },
        )
    }
}

/// 결과와 종료 코드가 함께 성공을 말할 때만 완료이다. 어긋나면 완료로 꾸미지 않는다.
fn terminal_outcome(
    result: Option<ClaudeResult>,
    status: Option<ExitStatus>,
    session_id: &str,
) -> ConversationTurnTerminalOutcome {
    let uncertain = |detail: String| ConversationTurnTerminalOutcome::Unknown {
        reason: ConversationTurnTerminalUncertainty::protocol_inconsistency(detail),
        observed_error: None,
    };
    let Some(result) = result else {
        return uncertain(format!(
            "claude ended without a result ({})",
            exit_label(status)
        ));
    };
    if result.session_id != session_id {
        return uncertain("claude reported a result for a different session".to_string());
    }
    if result.outcome == ConversationTurnTerminalOutcome::Completed
        && !status.is_some_and(|status| status.success())
    {
        return uncertain(format!(
            "claude reported success but did not exit cleanly ({})",
            exit_label(status)
        ));
    }
    result.outcome
}

fn exit_label(status: Option<ExitStatus>) -> String {
    status.map_or_else(|| "still running".to_string(), |status| status.to_string())
}

fn tool_activity(item_id: String, use_: ClaudeToolUse) -> ConversationStreamEvent {
    let (kind, text, file_change_count) = match use_ {
        ClaudeToolUse::Command(command) => {
            (ConversationToolActivityKind::CommandExecution, command, 0)
        }
        ClaudeToolUse::FileChange(path) => (ConversationToolActivityKind::FileChange, path, 1),
    };
    ConversationStreamEvent::ToolActivity {
        activity: ConversationToolActivity {
            kind,
            item_id: Some(item_id),
            text,
            display_label: None,
            file_change_count,
        },
    }
}

fn send_status(event_sender: &ConversationStreamSender, text: String) -> Result<()> {
    send(
        event_sender,
        ConversationStreamEvent::StatusUpdated { text },
    )
}

fn send(event_sender: &ConversationStreamSender, event: ConversationStreamEvent) -> Result<()> {
    event_sender
        .send(event)
        .map_err(|_| anyhow!("claude worker event was not admitted by the application"))
}

fn deliver_terminal(
    receipt: ConversationTurnTerminalReceipt,
    event_sender: &ConversationStreamSender,
) -> ConversationTurnTerminalReceipt {
    let event = ConversationStreamEvent::TurnTerminal {
        receipt: receipt.clone(),
    };
    match event_sender.send(event) {
        Ok(()) => receipt,
        Err(_) => {
            receipt.with_application_delivery(ConversationTurnApplicationDelivery::Unconfirmed(
                ConversationTurnApplicationDeliveryFailure::Disconnected,
            ))
        }
    }
}

/// `--resume` 에 넣는 값이다. UUID 가 아니면 CLI 가 이름이나 파일 경로로 풀이할 수 있다.
fn is_session_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

impl ParallelAgentWorkerPort for ClaudeCliWorkerAdapter {
    fn run_authorized_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: ConversationStreamSender,
        start_authorization: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> Result<ConversationTurnTerminalReceipt> {
        self.run(new_turn(&request), &event_sender, Some(start_authorization))
    }

    fn run_isolated_resumed_thread_stream(
        &self,
        request: ParallelAgentWorkerResumeRequest<'_>,
        event_sender: ConversationStreamSender,
        start_authorization: &dyn ParallelAgentWorkerStartAuthorization,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let session_id = claude_session_id(request.thread_id)
            .filter(|session_id| is_session_uuid(session_id))
            .ok_or_else(|| anyhow!("claude continuation requires its exact session id"))?;
        self.run(
            Turn {
                cwd: request.cwd,
                evidence_root: request.evidence_incoming_root,
                prompt: request.prompt,
                service_name: request.service_name,
                session: Session::Resumed {
                    session_id,
                    developer_instructions: Some(request.developer_instructions),
                },
                environment: Vec::new(),
                continuation_permit: None,
                approvals: None,
                user_settings: None,
            },
            &event_sender,
            Some(start_authorization),
        )
    }

    fn run_isolated_new_thread_stream(
        &self,
        request: ParallelAgentWorkerStreamRequest<'_>,
        event_sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        self.run(new_turn(&request), &event_sender, None)
    }
}

fn new_turn<'a>(request: &ParallelAgentWorkerStreamRequest<'a>) -> Turn<'a> {
    Turn {
        cwd: request.cwd,
        evidence_root: request.evidence_incoming_root,
        prompt: request.prompt,
        service_name: request.service_name,
        session: Session::New {
            developer_instructions: request.developer_instructions,
        },
        environment: Vec::new(),
        continuation_permit: None,
        approvals: None,
        user_settings: None,
    }
}
