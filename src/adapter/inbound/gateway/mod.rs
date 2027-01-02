//! akra-gateway: 데스크톱 앱 같은 로컬 클라이언트를 codex app-server 에 중계하는 상주 데몬이다
//! (docs/plan/17-akra-desktop P1). 클라이언트 접속마다 upstream 연결을 하나씩 열고 메시지를 바꾸지 않고
//! 전달한다. `akra/*` 메서드만 Gateway 가 직접 답한다.
//!
//! 순수 중계는 application use case 가 아니므로 inbound port 없이 composition 이 조립한 outbound port 를
//! 쓴다. Telegram 입구가 `TelegramBotPort` 를 쓰는 것과 같은 구조이다.

mod akra_work;
mod auxiliary_sources;
mod change_notices;
mod chat_page_driver;
mod chats;
mod confirmation;
mod context;
mod delegation;
pub(crate) use delegation::{DelegationRoute, Delegations};
mod conversation_workspace;
mod dots;
mod engine_settings;
mod evidence_preview;
mod git;
mod git_operator;
mod goals;
mod hosts;
mod issue;
mod issue_draft;
mod kernel;
mod lifecycle;
mod listener;
mod mcp;
mod provider_credentials;
mod recorder;
mod restart;
mod router;
mod session;
pub(super) use session::websocket_config;
mod storage_context;
#[cfg(test)]
pub(crate) mod tests;
mod turn_activity;
mod turn_context;
mod web_conversation;

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use self::hosts::GatewayHosts;
use self::listener::GatewayListener;
pub(crate) use self::mcp::GatewayMcpHub;
use self::recorder::GatewayRecorder;
use crate::composition::repository_kernel::RepositoryKernelRegistry;
use crate::composition::{claude_host, production};
use crate::gateway_endpoint::{INSTANCE_LOCK_FILE_NAME, RUN_DIRECTORY_NAME};

const USAGE: &str = "\
Usage: akra-gateway

Runs the Akra gateway daemon. Local clients connect over WebSocket on a
user-private endpoint and are relayed to a Gateway-owned codex app-server.

  unix:    $AKRA_HOME/run/gateway.sock
  Windows: \\\\.\\pipe\\akra-gateway-<user SID>-<authority profile ID>

Options:
  -h, --help        Show this help
  --print-endpoint  Print the local endpoint without starting or changing the profile
  --stop            Ask the local daemon to exit. Prints stopped, or busy when it goes on
";
/// macOS 의 `sun_path` 는 NUL 을 포함해 104 바이트이다.
#[cfg(unix)]
const MAX_UNIX_SOCKET_PATH_BYTES: usize = 103;
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(100);
/// 한가한 커널을 찾는 간격이다. 커널은 한가한 시간(10분)이 지난 뒤 이 간격 안에 내려간다.
const KERNEL_IDLE_SWEEP_INTERVAL: Duration = Duration::from_secs(30);
pub(crate) const EMBEDDED_GATEWAY_COMMAND: &str = "__gateway-daemon";

#[derive(Debug, PartialEq, Eq)]
enum GatewayCommand {
    Run,
    Help,
    PrintEndpoint,
    Stop,
    DesktopAgentBridge,
    DesktopAgentConnect(String),
    DesktopBrowserBridge,
    DesktopConfirmationBridge,
    DesktopRestoreBridge,
    DesktopBackupPreview,
    DesktopBackupExport,
    DesktopEvidencePreview,
    DesktopEvidenceReview(crate::domain::planning::evidence::HumanEvidenceDecision),
    AuxiliaryKeySet,
    AuxiliaryKeyClear,
    ProviderCredentialPrompt,
    ProviderCredentialMigration,
}

pub async fn run_from_env() -> Result<()> {
    run_with_args(std::env::args().skip(1).collect()).await
}

pub async fn run_with_args(args: Vec<String>) -> Result<()> {
    match args.as_slice() {
        [command] if command == "desktop-runtime-bridge" => {
            return super::desktop_runtime_bridge::serve().await;
        }
        [command] if command == "desktop-runtime-call" => {
            return super::desktop_runtime_bridge::forward_stdio().await;
        }
        [command, rest @ ..] if command == "web-runtime" => {
            let args = rest
                .iter()
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>();
            let result = super::desktop_runtime_bridge::command(&args).await?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        _ => {}
    }
    if args.len() != 1 && args.iter().any(|arg| arg == "--print-endpoint") {
        bail!("--print-endpoint must be used alone");
    }
    if let [cmd, rest @ ..] = args.as_slice()
        && cmd == "git-operator"
    {
        return git_operator::run(rest, &mut std::io::stdout());
    }
    if let [command, from, to] = args.as_slice()
        && command == "desktop-chat-home-rename"
    {
        return production::publish_chat_home_entry(Path::new(from), Path::new(to))
            .map_err(Into::into);
    }
    if let [command, directory] = args.as_slice()
        && command == claude_host::PERMISSION_COMMAND
    {
        return claude_host::run_permission_request(Path::new(directory));
    }
    match parse_args(&args)? {
        GatewayCommand::Help => {
            print!("{USAGE}");
            return Ok(());
        }
        GatewayCommand::PrintEndpoint => {
            let endpoint = crate::gateway_endpoint::client_endpoint()?;
            anyhow::ensure!(
                !endpoint.contains(['\r', '\n']),
                "Gateway endpoint cannot be printed as one line"
            );
            println!("{endpoint}");
            return Ok(());
        }
        GatewayCommand::Stop => {
            let answer = match tokio::task::spawn_blocking(production::stop_local_gateway).await? {
                Ok(_) => "stopped",
                Err(error) if error.code == "gateway_busy" => "busy",
                Err(error) => return Err(error.into()),
            };
            println!("{answer}");
            return Ok(());
        }
        GatewayCommand::DesktopAgentBridge => {
            return super::desktop_agent_bridge::run().await;
        }
        GatewayCommand::DesktopAgentConnect(endpoint) => {
            return super::desktop_agent_bridge::connect(&endpoint).await;
        }
        GatewayCommand::DesktopBrowserBridge => {
            return super::desktop_browser_bridge::run().await;
        }
        GatewayCommand::DesktopConfirmationBridge => {
            return super::desktop_confirmation_bridge::run().await;
        }
        GatewayCommand::DesktopBackupPreview => return super::desktop_backup_preview::run(),
        GatewayCommand::DesktopBackupExport => {
            return super::desktop_restore_bridge::backup_export::run().await;
        }
        GatewayCommand::DesktopRestoreBridge => {
            return super::desktop_restore_bridge::run().await;
        }
        GatewayCommand::DesktopEvidencePreview => {
            return evidence_preview::show(None);
        }
        GatewayCommand::DesktopEvidenceReview(decision) => {
            return evidence_preview::show(Some(decision));
        }
        GatewayCommand::AuxiliaryKeySet => {
            return tokio::task::spawn_blocking(
                crate::composition::conversation_auxiliary::set_key_from_stdin,
            )
            .await
            .map_err(|_| anyhow::anyhow!("auxiliary credential input unavailable"))?;
        }
        GatewayCommand::AuxiliaryKeyClear => {
            return tokio::task::spawn_blocking(
                crate::composition::conversation_auxiliary::clear_key,
            )
            .await
            .map_err(|_| anyhow::anyhow!("auxiliary credential removal unavailable"))?;
        }
        GatewayCommand::ProviderCredentialPrompt => {
            return tokio::task::spawn_blocking(|| {
                super::provider_credential_prompt::run(
                    crate::composition::provider_credentials::native_input(),
                )
            })
            .await
            .map_err(|_| anyhow::anyhow!("provider credential input unavailable"))?;
        }
        GatewayCommand::ProviderCredentialMigration => {
            let profile = crate::composition::provider_credentials::profile()?;
            return super::provider_credential_migration::run(profile.id, profile.runtime).await;
        }
        GatewayCommand::Run => {}
    }
    let akra_home = crate::configuration::akra_home_dir()?;
    let run_dir = akra_home.join(RUN_DIRECTORY_NAME);
    let instance_lock = start_instance(
        &akra_home,
        crate::configuration::current_process_config().is_some(),
        crate::composition::project_context::enable_initial_context,
    )?;
    leave_start_folder(&run_dir)?;
    let providers = crate::composition::provider_credentials::build()?;
    let recovering = providers.credentials.clone();
    tokio::task::spawn_blocking(move || recovering.recover())
        .await
        .map_err(|_| anyhow::anyhow!("provider credential recovery unavailable"))??;
    providers.owner.prepare_endpoint().await?;
    let validating = providers.work.clone();
    let migration = super::provider_credential_migration::start(
        providers.profile.id.clone(),
        providers.profile.runtime.clone(),
        providers.credentials.clone(),
        Arc::new(move |reference, url| {
            use crate::application::port::outbound::provider_work_port::ProviderLinkPort;
            validating.validate_link(&crate::domain::provider_work::ProviderLinkRequest {
                connection: reference.clone(),
                url: url.to_owned(),
            })
        }),
    )?;
    let recorder = GatewayRecorder::from_env(&akra_home)?.map(Arc::new);
    let listener = GatewayListener::bind(&run_dir, &providers.profile.id)?;
    let production::GatewayBackend {
        host_recovered,
        goals,
        upstream,
        other_hosts,
        web_conversation,
        kernels,
        mcp_hub,
        work_context,
        providers,
        git_graph,
        git_operations,
        turn_activity,
        project_context,
        conversation_workspaces,
        issue_handoff,
        dots,
        akra_work,
        chats,
        issue_drafts,
        delegations,
        engine_settings,
    } = production::build_gateway_backend(&run_dir, providers)?;
    println!("akra-gateway listening on {}", listener.endpoint());
    let _ = std::io::stdout().flush();
    tracing::info!(
        endpoint = %listener.endpoint(),
        recording = recorder.is_some(),
        "akra_gateway_started"
    );

    // `local` 과, 켜졌으면 dots `cloud` 호스트이다 (plan 25 G0, D-19).
    if !other_hosts.is_empty() {
        tracing::info!(
            hosts = ?other_hosts.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            "akra_gateway_extra_hosts"
        );
    }
    let hosts = GatewayHosts::new(upstream, other_hosts);
    let stopping_credentials = providers.credentials.clone();
    let stop = serve(
        listener,
        host_recovered,
        hosts.clone(),
        kernels.clone(),
        session::GatewayServices {
            stop: None,
            mcp_hub: Some(mcp_hub.clone()),
            work_context: Some(work_context),
            project_context: Some(project_context.clone()),
            providers: Some(providers),
            auxiliary: None,
            configured_auxiliary: Some(Arc::default()),
            web_conversation,
            delegations,
            engine_settings: Some(engine_settings),
            goals,
            git_graph: Some(git_graph),
            git_operations: Some(git_operations),
            turn_activity: Some(turn_activity),
            conversation_workspaces: Some(conversation_workspaces),
            issue_handoff: Some(issue_handoff),
            dots,
            akra_work,
            chats,
            issue_drafts: Some(issue_drafts),
        },
        recorder,
        idle_interval(),
    )
    .await;
    let _ = tokio::task::spawn_blocking(move || project_context.shutdown()).await;
    let _ = tokio::task::spawn_blocking(move || stopping_credentials.shutdown()).await;
    migration.shutdown().await;
    finish_gateway(hosts, kernels, mcp_hub, instance_lock, stop).await;
    tracing::info!("akra_gateway_stopped");
    Ok(())
}

async fn finish_gateway(
    hosts: GatewayHosts,
    kernels: Arc<RepositoryKernelRegistry>,
    mcp_hub: Arc<GatewayMcpHub>,
    instance_lock: File,
    stop: Option<lifecycle::PendingStop>,
) {
    stop_backend(hosts, kernels, mcp_hub).await;
    // Stop is confirmed only after repository locks, backend and instance lock are released.
    // 같은 순간에 fork 한 자식이 exec 까지 이 파일을 쥘 수 있으므로, 닫기만 하면 잠금이 남는다.
    if let Err(error) = instance_lock.unlock() {
        tracing::warn!(error = %error, "gateway instance lock release failed");
    }
    if let Some(stop) = stop {
        stop.confirm().await;
    }
}

/// 커널을 먼저 멈추고 그 뒤에 upstream app-server 를 멈춘다. 커널의 app-server 연결과 병렬 작업 턴은 upstream 을
/// 쓴다. 접속 작업이 목록을 아직 쥐고 있어도 커널은 멈춘다. main은 ExitCode를 반환하여 진단 로그를 flush한다.
/// Tokio runtime의 drop은 남은 blocking 작업의 종료를 기다리므로 각 backend의 제한된 종료 계약을 유지한다.
async fn stop_backend(
    hosts: GatewayHosts,
    kernels: Arc<RepositoryKernelRegistry>,
    mcp_hub: Arc<GatewayMcpHub>,
) {
    if let Err(error) = tokio::task::spawn_blocking(move || kernels.shutdown()).await {
        tracing::warn!(error = %error, "repository kernel shutdown failed");
    }
    // MCP hub 엔진은 Gateway upstream 과 별개인 app-server 이다.
    let _ = tokio::task::spawn_blocking(move || mcp_hub.shutdown()).await;
    let _ = tokio::task::spawn_blocking(move || hosts.shutdown()).await;
}

fn parse_args(args: &[String]) -> Result<GatewayCommand> {
    match args {
        [] => Ok(GatewayCommand::Run),
        [flag] if flag == "--print-endpoint" => Ok(GatewayCommand::PrintEndpoint),
        [flag] if flag == "--stop" => Ok(GatewayCommand::Stop),
        [command] if command == "desktop-agent-bridge" => Ok(GatewayCommand::DesktopAgentBridge),
        [command, endpoint] if command == "desktop-agent-connect" => {
            Ok(GatewayCommand::DesktopAgentConnect(endpoint.clone()))
        }
        [command] if command == "desktop-browser-bridge" => {
            Ok(GatewayCommand::DesktopBrowserBridge)
        }
        [command] if command == "desktop-confirmation-bridge" => {
            Ok(GatewayCommand::DesktopConfirmationBridge)
        }
        [command] if command == "desktop-backup-preview" => {
            Ok(GatewayCommand::DesktopBackupPreview)
        }
        [command] if command == "desktop-backup-export" => Ok(GatewayCommand::DesktopBackupExport),
        [command] if command == "desktop-restore-bridge" => {
            Ok(GatewayCommand::DesktopRestoreBridge)
        }
        [command, decision] if command == "desktop-evidence-review" => {
            use crate::domain::planning::evidence::HumanEvidenceDecision;
            let verdict = match decision.as_str() {
                "pass" => HumanEvidenceDecision::Pass,
                "fail" => HumanEvidenceDecision::Fail,
                _ => bail!("unknown evidence review decision"),
            };
            Ok(GatewayCommand::DesktopEvidenceReview(verdict))
        }
        [command] if command == "desktop-evidence-preview" => {
            Ok(GatewayCommand::DesktopEvidencePreview)
        }
        [command] if command == "auxiliary-key-set" => Ok(GatewayCommand::AuxiliaryKeySet),
        [command] if command == "auxiliary-key-clear" => Ok(GatewayCommand::AuxiliaryKeyClear),
        [command] if command == "provider-credential-prompt" => {
            Ok(GatewayCommand::ProviderCredentialPrompt)
        }
        [command] if command == "provider-credential-migration" => {
            Ok(GatewayCommand::ProviderCredentialMigration)
        }
        [flag] if flag == "-h" || flag == "--help" => Ok(GatewayCommand::Help),
        [unsupported, ..] => bail!("unsupported argument: {unsupported}\n\n{USAGE}"),
    }
}

/// 데몬은 처음 시작한 클라이언트의 폴더보다 오래 산다. 그 폴더에 머물면 Windows 는 worktree 를 지우지 못하고,
/// Unix 는 지운 뒤의 Git 명령이 모두 실패한다. 상대 경로로 정한 진단 위치는 이 앞에서 이미 정해졌다.
fn leave_start_folder(run_dir: &Path) -> Result<()> {
    // 자식 프로세스가 물려받는 폴더이므로 확장 경로(`\\?\`)를 쓰지 않는다. cmd.exe 가 거절한다.
    #[cfg(windows)]
    let run_dir = crate::trusted_executable::windows_process_argument_path(run_dir)?;
    crate::trusted_executable::leave_start_folder(Path::new(&run_dir))
        .context("failed to leave the Gateway start folder")
}

/// 실행 폴더가 생기기 전에는 빈 홈인지 읽기만 한다. 실행 잠금을 얻은 Gateway 만
/// 자기 실행 폴더와 잠금 파일 외에 아무것도 생기지 않았는지 확인하고 서비스를 만들기 전에 설정을 쓴다.
pub(crate) fn start_instance(
    home: &Path,
    configured: bool,
    initialize: impl FnOnce(&Path),
) -> Result<File> {
    let empty = configured
        && std::fs::symlink_metadata(home).is_ok_and(|m| m.is_dir())
        && std::fs::read_dir(home).is_ok_and(|mut entries| entries.next().is_none());
    let run = home.join(RUN_DIRECTORY_NAME);
    crate::private_directory::ensure_private_directory(&run)?;
    let owner = acquire_instance_lock(&run)?;
    if empty && only_entry(home, RUN_DIRECTORY_NAME) && only_entry(&run, INSTANCE_LOCK_FILE_NAME) {
        initialize(home);
    }
    Ok(owner)
}

fn only_entry(folder: &Path, name: &str) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut entries| {
        matches!(entries.next(), Some(Ok(item)) if item.file_name() == name)
            && entries.next().is_none()
    })
}

/// 같은 프로필의 두 번째 Gateway 는 시작하지 않는다. 잠금은 프로세스가 끝나면 OS 가 푼다.
fn acquire_instance_lock(run_dir: &Path) -> Result<File> {
    let path = run_dir.join(INSTANCE_LOCK_FILE_NAME);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("failed to open `{}`", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            bail!(
                "another akra-gateway is already running (lock `{}`)",
                path.display()
            )
        }
        Err(std::fs::TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("failed to lock `{}`", path.display()))
        }
    }
}

struct IdleNotification(tokio::sync::Notify);

impl std::task::Wake for IdleNotification {
    fn wake(self: Arc<Self>) {
        self.0.notify_one();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.notify_one();
    }
}

fn register_idle_notification(kernels: &RepositoryKernelRegistry) -> Arc<IdleNotification> {
    let notification = Arc::new(IdleNotification(tokio::sync::Notify::new()));
    kernels.notify_when_idle(std::task::Waker::from(notification.clone()));
    notification
}

// Only the idle sweep clock is replaceable. IPC and read deadlines still use real time.
trait IdleClock {
    fn wait(&mut self) -> impl std::future::Future<Output = ()> + Send;
    fn now(&self) -> Instant;
}

impl IdleClock for tokio::time::Interval {
    async fn wait(&mut self) {
        self.tick().await;
    }

    fn now(&self) -> Instant {
        Instant::now()
    }
}

fn idle_interval() -> tokio::time::Interval {
    let mut interval = tokio::time::interval(KERNEL_IDLE_SWEEP_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    interval
}

async fn serve(
    mut listener: GatewayListener,
    host_recovered: bool,
    hosts: GatewayHosts,
    kernels: Arc<RepositoryKernelRegistry>,
    mut services: session::GatewayServices,
    recorder: Option<Arc<GatewayRecorder>>,
    mut idle_sweep: impl IdleClock,
) -> Option<lifecycle::PendingStop> {
    let mut sessions = tokio::task::JoinSet::new();
    let (stop_sender, mut stops) = tokio::sync::mpsc::channel(1);
    services.stop = Some(stop_sender);
    let mut idle = lifecycle::IdleDeadline::default();
    let idle_notification = register_idle_notification(&kernels);
    // Discovery is blocking I/O; keep accepting clients and shutdown signals during recovery.
    let activity = lifecycle::Activity::default();
    let mut recovery = None;
    let mut restart = restart::start(
        kernels.clone(),
        crate::composition::issue_collection::build_restart_registry(),
    );
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => {
                sessions.detach_all();
                return None;
            }
            result = &mut restart, if recovery.is_none() => {
                recovery = Some(host_recovered && matches!(result, Ok(true)));
            }
            Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
            Some(reply) = stops.recv() => {
                // Only this loop accepts clients. Keep it paused between checking the last
                // session, proving inactivity and dropping the listener. Never evict a writer.
                while sessions.try_join_next().is_some() {}
                if sessions.len() == 1 && recovery == Some(true) && activity.is_idle()
                    && lifecycle::no_work(&hosts, &kernels, &services).await
                    && !reply.is_closed()
                {
                    return Some(lifecycle::PendingStop { reply, sessions });
                }
                let _ = reply.send(false);
            }
            () = idle_notification.0.notified() => {
                // A kernel just completed work, even if both adjacent sweeps were idle.
                idle = lifecycle::IdleDeadline::default();
                unload_idle_kernels(kernels.clone());
            }
            () = idle_sweep.wait() => {
                let inactive = sessions.is_empty() && recovery == Some(true) && activity.is_idle()
                    && lifecycle::no_work(&hosts, &kernels, &services).await;
                if idle.expired(idle_sweep.now(), inactive) {
                    return None;
                }
                unload_idle_kernels(kernels.clone());
                if let Some(mcp_hub) = services.mcp_hub.clone() {
                    tokio::task::spawn_blocking(move || mcp_hub.release_if_idle());
                }
            }
            accepted = listener.accept() => match accepted {
                Ok(connection) => {
                    idle = lifecycle::IdleDeadline::default();
                    let hosts = hosts.clone();
                    let kernels = kernels.clone();
                    let services = services.clone();
                    let recorder = recorder.clone();
                    sessions.spawn(activity.scope(async move {
                        if let Err(error) =
                            session::run_session(connection, hosts, kernels, services, recorder)
                                .await
                        {
                            tracing::debug!(error = %format!("{error:#}"), "gateway session failed");
                        }
                    }));
                }
                Err(error) => {
                    tracing::warn!(error = %error, "gateway accept failed");
                    tokio::time::sleep(ACCEPT_ERROR_BACKOFF).await;
                }
            },
        }
    }
}

/// 오래 한가한 커널을 내린다. 내리기는 호스트 스레드를 기다리므로 블로킹 스레드에서 한다.
fn unload_idle_kernels(kernels: Arc<RepositoryKernelRegistry>) {
    tokio::task::spawn_blocking(move || {
        for repository_key in kernels.unload_idle_kernels(Instant::now()) {
            tracing::info!(repository = %repository_key, "idle repository kernel unloaded");
        }
    });
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_close, ctrl_shutdown};
        match (ctrl_close(), ctrl_shutdown()) {
            (Ok(mut close), Ok(mut shutdown)) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = close.recv() => {}
                    _ = shutdown.recv() => {}
                }
            }
            _ => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
}

#[cfg(unix)]
fn ensure_endpoint_path_fits(path: &Path) -> Result<()> {
    let length = path.as_os_str().len();
    if length > MAX_UNIX_SOCKET_PATH_BYTES {
        bail!(
            "socket path `{}` is {length} bytes; the limit is {MAX_UNIX_SOCKET_PATH_BYTES}. Set AKRA_HOME to a shorter path",
            path.display()
        )
    }
    Ok(())
}

mod project_context;
