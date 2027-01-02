//! akra-gateway 의 upstream: Gateway 전용 `codex app-server --listen unix://…` 를 실행하고 감시한다 (P-02).
//! 클라이언트 세션마다 `codex app-server proxy --sock …` 자식 프로세스를 열고, 그 stdio 를 바이트
//! 스트림으로 돌려준다 (P-03, P-09). tokio 는 Windows 에서 unix 소켓 클라이언트를 제공하지 않으므로
//! macOS 와 Windows 가 같은 proxy 경로를 쓴다.

use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context as TaskContext, Poll};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tokio::io::{AsyncRead, AsyncWrite, Join, ReadBuf};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::watch;

use super::connection::{
    AppServerConnectionConfig, BoundedLineRead, MAX_STDERR_LINE_BYTES, app_server_command,
    codex_command, read_lossy_stderr_line,
};
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamReadiness, GatewayUpstreamSnapshot, GatewayUpstreamStream,
};
use crate::subprocess::{self, ManagedChild};

const UPSTREAM_SOCKET_FILE_NAME: &str = "codex-app-server.sock";
/// 지금 upstream 의 pid 를 적는 파일이다. Gateway 가 비정상 종료되면 다음 Gateway 가 남은 upstream 을 정리한다.
const UPSTREAM_PID_FILE_NAME: &str = "gateway-upstream.pid";
#[cfg(unix)]
const STALE_UPSTREAM_STOP_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(unix)]
const STALE_UPSTREAM_KILL_WAIT: Duration = Duration::from_secs(2);
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
const STALE_UPSTREAM_PS_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(all(unix, test, target_os = "macos"))]
const TRUSTED_PS_PATHS: &[&str] = &["/bin/ps", "/usr/bin/ps"];
#[cfg(all(
    unix,
    any(test, not(any(target_os = "linux", target_os = "macos"))),
    not(target_os = "macos")
))]
const TRUSTED_PS_PATHS: &[&str] = &["/usr/bin/ps", "/bin/ps"];
const UPSTREAM_READY_TIMEOUT: Duration = Duration::from_secs(10);
const UPSTREAM_POLL_INTERVAL: Duration = Duration::from_millis(250);
const CODEX_VERSION_TIMEOUT: Duration = Duration::from_secs(10);
const RESTART_BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const RESTART_BACKOFF_MAX: Duration = Duration::from_secs(30);
const RESTART_BACKOFF_RESET_AFTER: Duration = Duration::from_secs(60);
/// macOS 의 `sun_path` 는 NUL 을 포함해 104 바이트이다. 가장 짧은 한도에 맞춘다.
const MAX_UNIX_SOCKET_PATH_BYTES: usize = 103;

pub struct AppServerGatewayUpstream {
    shared: Arc<UpstreamShared>,
    supervisor: Mutex<Option<thread::JoinHandle<()>>>,
}

struct UpstreamShared {
    config: OnceLock<AppServerConnectionConfig>,
    socket_path: PathBuf,
    /// 떠 있는 app-server 의 버전이다. Codex 를 올리면 다시 시작할 때 바뀐다.
    codex_version: watch::Sender<Option<String>>,
    started_at: String,
    restarts: AtomicU64,
    generation: watch::Sender<u64>,
    readiness: watch::Sender<GatewayUpstreamReadiness>,
    stopping: AtomicBool,
    child: Mutex<Option<ManagedChild>>,
}

impl UpstreamShared {
    fn new(socket_path: PathBuf) -> Self {
        let (generation, _) = watch::channel(0);
        let (readiness, _) = watch::channel(GatewayUpstreamReadiness::Starting);
        Self {
            config: OnceLock::new(),
            socket_path,
            codex_version: watch::channel(None).0,
            started_at: chrono::Utc::now().to_rfc3339(),
            restarts: AtomicU64::new(0),
            generation,
            readiness,
            stopping: AtomicBool::new(false),
            child: Mutex::new(None),
        }
    }
}

impl AppServerGatewayUpstream {
    /// Start supervision without waiting for Codex. The caller owns the private run directory.
    pub fn start(run_dir: &Path) -> Result<Self> {
        let socket_path = run_dir.join(UPSTREAM_SOCKET_FILE_NAME);
        let shared = Arc::new(UpstreamShared::new(socket_path));
        let supervised = shared.clone();
        let supervisor = thread::Builder::new()
            .name("akra-gateway-upstream".to_string())
            .spawn(move || supervise_upstream(&supervised))
            .context("failed to start gateway upstream supervisor")?;
        Ok(Self {
            shared,
            supervisor: Mutex::new(Some(supervisor)),
        })
    }
}

impl AppServerGatewayUpstream {
    /// 데몬 커널이 이 upstream 에 붙을 소켓이다.
    pub fn kernel_socket(&self) -> super::SharedAppServer {
        super::SharedAppServer::Upstream(codex_socket_argument(&self.shared.socket_path))
    }
}

impl GatewayUpstreamPort for AppServerGatewayUpstream {
    fn has_pending_work(&self) -> bool {
        // No live child exists before startup or after an observed exit. A live
        // shared process, unlike its individual proxies, may retain approvals.
        if *self.shared.readiness.borrow() != GatewayUpstreamReadiness::Ready {
            return lock_child(&self.shared)
                .as_mut()
                .is_some_and(|child| !matches!(child.try_wait(), Ok(Some(_))));
        }
        !super::thread_transcript::confirmed_idle(self)
    }

    fn readiness(&self) -> watch::Receiver<GatewayUpstreamReadiness> {
        self.shared.readiness.subscribe()
    }

    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        if *self.shared.readiness.borrow() != GatewayUpstreamReadiness::Ready {
            bail!("codex app-server upstream is not ready")
        }
        let config = self
            .shared
            .config
            .get()
            .context("Codex executable is unavailable")?;
        let mut command = codex_command(config)?;
        command
            .arg("app-server")
            .arg("proxy")
            .arg("--sock")
            .arg(codex_socket_argument(&self.shared.socket_path))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = subprocess::spawn(&mut command)
            .context("failed to spawn `codex app-server proxy` for a gateway session")?;
        let stdin = child.take_stdin().context("proxy stdin was not piped")?;
        let stdout = child.take_stdout().context("proxy stdout was not piped")?;
        if let Some(stderr) = child.take_stderr() {
            log_child_stderr("codex app-server proxy", stderr);
        }
        let io = tokio::io::join(ChildStdout::from_std(stdout)?, ChildStdin::from_std(stdin)?);
        Ok(Box::new(ProxySessionStream { io, _child: child }))
    }

    fn snapshot(&self) -> GatewayUpstreamSnapshot {
        GatewayUpstreamSnapshot {
            codex_version: self.shared.codex_version.borrow().clone(),
            started_at: self.shared.started_at.clone(),
            restarts: self.shared.restarts.load(Ordering::SeqCst),
        }
    }

    fn generation(&self) -> watch::Receiver<u64> {
        self.shared.generation.subscribe()
    }

    fn shutdown(&self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        if let Some(supervisor) = self.supervisor.lock().unwrap().take() {
            let _ = supervisor.join();
            self.shared
                .readiness
                .send_replace(GatewayUpstreamReadiness::Unavailable);
            stop_child(&self.shared);
            let _ = std::fs::remove_file(&self.shared.socket_path);
        }
    }
}

impl Drop for AppServerGatewayUpstream {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// proxy 자식 프로세스의 stdio 이다. 필드 순서대로 drop 되므로 파이프를 먼저 닫고 프로세스를 정리한다.
struct ProxySessionStream {
    io: Join<ChildStdout, ChildStdin>,
    _child: ManagedChild,
}

impl AsyncRead for ProxySessionStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_read(context, buffer)
    }
}

impl AsyncWrite for ProxySessionStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(context, data)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(context)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(context)
    }
}

fn supervise_upstream(shared: &UpstreamShared) {
    if let Err(error) = ensure_socket_path_fits(&shared.socket_path) {
        tracing::warn!(%error, "gateway upstream socket cannot be used");
        shared
            .readiness
            .send_replace(GatewayUpstreamReadiness::Unavailable);
        return;
    }
    stop_stale_upstream(&shared.socket_path);
    let Some(config) = wait_for_codex(shared, || {
        AppServerConnectionConfig::from_environment().with_current_codex()
    }) else {
        return;
    };
    let config = shared.config.get_or_init(|| config);

    let mut backoff = RESTART_BACKOFF_INITIAL;
    let mut started = false;
    while !shared.stopping.load(Ordering::SeqCst) {
        match spawn_upstream(config, &shared.socket_path, &shared.stopping) {
            Ok(child) => {
                *lock_child(shared) = Some(child);
                shared
                    .codex_version
                    .send_replace(read_codex_version(config));
                if started {
                    shared.restarts.fetch_add(1, Ordering::SeqCst);
                }
                started = true;
                shared
                    .readiness
                    .send_replace(GatewayUpstreamReadiness::Ready);
                let running_since = Instant::now();
                wait_for_child_exit(shared);
                if shared.stopping.load(Ordering::SeqCst) {
                    return;
                }
                shared
                    .readiness
                    .send_replace(GatewayUpstreamReadiness::Unavailable);
                shared.generation.send_modify(|generation| *generation += 1);
                backoff = next_restart_backoff(backoff, running_since.elapsed());
                tracing::warn!("gateway upstream app-server exited; restarting");
            }
            Err(error) => {
                shared
                    .readiness
                    .send_replace(GatewayUpstreamReadiness::Unavailable);
                tracing::warn!(error = %format!("{error:#}"), "gateway upstream start failed");
            }
        }
        if sleep_unless_stopping(shared, backoff) {
            return;
        }
        backoff = next_restart_backoff(backoff, Duration::ZERO);
    }
}

/// Codex 가 없으면 다시 찾는다. 사람이 Codex 를 설치하면 Gateway 를 다시 시작하지 않아도 붙는다 (plan 57).
/// 정지 요청이 오면 `None` 이다.
fn wait_for_codex(
    shared: &UpstreamShared,
    mut find: impl FnMut() -> Result<AppServerConnectionConfig>,
) -> Option<AppServerConnectionConfig> {
    let mut backoff = RESTART_BACKOFF_INITIAL;
    loop {
        let error = match find() {
            Ok(config) => return Some(config),
            Err(error) => error,
        };
        if backoff == RESTART_BACKOFF_INITIAL {
            tracing::warn!(%error, "Codex is unavailable; looking for it again until it is installed");
        }
        shared
            .readiness
            .send_replace(GatewayUpstreamReadiness::Unavailable);
        if sleep_unless_stopping(shared, backoff) {
            return None;
        }
        backoff = next_restart_backoff(backoff, Duration::ZERO);
    }
}

fn wait_for_child_exit(shared: &UpstreamShared) {
    loop {
        if shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        let exited = match lock_child(shared).as_mut() {
            Some(child) => !matches!(child.try_wait(), Ok(None)),
            None => true,
        };
        if exited {
            return;
        }
        thread::sleep(UPSTREAM_POLL_INTERVAL);
    }
}

/// `true` 를 돌려주면 정지 요청이 들어온 것이다.
fn sleep_unless_stopping(shared: &UpstreamShared, duration: Duration) -> bool {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if shared.stopping.load(Ordering::SeqCst) {
            return true;
        }
        thread::sleep(UPSTREAM_POLL_INTERVAL.min(deadline - Instant::now()));
    }
    shared.stopping.load(Ordering::SeqCst)
}

fn stop_child(shared: &UpstreamShared) {
    if let Some(mut child) = lock_child(shared).take()
        && let Err(error) = child.terminate_and_wait()
    {
        tracing::warn!(error = %error, "failed to stop gateway upstream app-server");
    }
}

fn lock_child(shared: &UpstreamShared) -> std::sync::MutexGuard<'_, Option<ManagedChild>> {
    shared
        .child
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 오래 정상으로 돌았으면 처음 간격으로 돌아가고, 아니면 두 배씩 늘려 최대값에서 멈춘다.
fn next_restart_backoff(current: Duration, ran_for: Duration) -> Duration {
    if ran_for >= RESTART_BACKOFF_RESET_AFTER {
        return RESTART_BACKOFF_INITIAL;
    }
    (current * 2).min(RESTART_BACKOFF_MAX)
}

fn spawn_upstream(
    config: &AppServerConnectionConfig,
    socket_path: &Path,
    stopping: &AtomicBool,
) -> Result<ManagedChild> {
    remove_stale_socket(socket_path)?;
    let mut command = app_server_command(config)?;
    command
        .arg("--listen")
        .arg(format!("unix://{}", codex_socket_argument(socket_path)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = subprocess::spawn(&mut command)
        .context("failed to spawn gateway upstream `codex app-server --listen`")?;
    if let Some(stderr) = child.take_stderr() {
        log_child_stderr("codex app-server upstream", stderr);
    }
    if let Err(error) = std::fs::write(upstream_pid_path(socket_path), child.id().to_string()) {
        tracing::warn!(error = %error, "failed to record the gateway upstream pid");
    }
    wait_until_socket_ready(&mut child, socket_path, stopping)?;
    Ok(child)
}

fn upstream_pid_path(socket_path: &Path) -> PathBuf {
    socket_path.with_file_name(UPSTREAM_PID_FILE_NAME)
}

/*
 * 앞의 Gateway 가 비정상 종료되어 남은 upstream 을 끝낸다. Windows 는 job object 가 자식을 함께 끝내지만
 * macOS 는 upstream 이 고아로 남아 codex 소켓 잠금을 쥔다. 그러면 새 upstream 이 시작하지 못하고 Gateway 가
 * 바로 끝난다. 호출자는 단일 인스턴스 잠금을 이미 잡았으므로 기록된 upstream 은 살아 있는 Gateway 의 것이
 * 아니다. pid 재사용에 대비해 명령줄이 이 소켓의 app-server 일 때만 끝낸다.
 */
#[cfg(unix)]
fn stop_stale_upstream(socket_path: &Path) {
    let pid_path = upstream_pid_path(socket_path);
    let Ok(recorded) = std::fs::read_to_string(&pid_path) else {
        return;
    };
    let _ = std::fs::remove_file(&pid_path);
    let Ok(pid) = recorded.trim().parse::<libc::pid_t>() else {
        return;
    };
    if pid <= 1 || !process_serves_socket(pid, &codex_socket_argument(socket_path)) {
        return;
    }
    tracing::warn!(
        pid,
        "stopping a gateway upstream app-server left by a previous gateway"
    );
    // upstream 은 자기 프로세스 그룹의 리더이다 (`subprocess::spawn`). 그룹째 끝내서 손자도 정리한다.
    let target = if unsafe { libc::getpgid(pid) } == pid {
        -pid
    } else {
        pid
    };
    unsafe { libc::kill(target, libc::SIGTERM) };
    if wait_until_gone(pid, STALE_UPSTREAM_STOP_TIMEOUT) {
        return;
    }
    unsafe { libc::kill(target, libc::SIGKILL) };
    // 프로세스가 사라져야 codex 소켓 잠금이 풀린다. 새 upstream 을 그 뒤에 띄운다.
    let _ = wait_until_gone(pid, STALE_UPSTREAM_KILL_WAIT);
}

#[cfg(unix)]
fn wait_until_gone(pid: libc::pid_t, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if unsafe { libc::kill(pid, 0) } != 0 {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

#[cfg(not(unix))]
fn stop_stale_upstream(socket_path: &Path) {
    // Windows 의 job object 는 Gateway 가 끝날 때 upstream 도 끝낸다. 남은 기록만 지운다.
    let _ = std::fs::remove_file(upstream_pid_path(socket_path));
}

#[cfg(all(unix, any(test, not(any(target_os = "linux", target_os = "macos")))))]
fn trusted_ps_command(pid: libc::pid_t) -> Option<std::process::Command> {
    // Never consult PATH for a process-identification tool used before sending SIGTERM.
    let binary = TRUSTED_PS_PATHS
        .iter()
        .copied()
        .find(|candidate| Path::new(candidate).is_file())?;
    let mut command = std::process::Command::new(binary);
    command
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    Some(command)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn process_serves_socket(pid: libc::pid_t, socket_argument: &str) -> bool {
    let Some(mut command) = trusted_ps_command(pid) else {
        return false;
    };
    let Ok(output) = subprocess::command_output_with_timeout(
        &mut command,
        "trusted gateway upstream pid probe",
        STALE_UPSTREAM_PS_TIMEOUT,
    ) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let command_line = String::from_utf8_lossy(&output.stdout);
    command_line.contains("app-server") && command_line.contains(socket_argument)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
const MAX_PROCESS_ARGUMENT_BYTES: usize = 1024 * 1024;

// Read kernel-provided argument boundaries. A locale-rendered ps line can replace
// Unicode bytes and a substring match could identify a different socket.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn process_serves_socket(pid: libc::pid_t, socket_argument: &str) -> bool {
    let Some(arguments) = process_arguments(pid) else {
        return false;
    };
    let expected = format!("unix://{socket_argument}");
    arguments.iter().any(|argument| argument == b"app-server")
        && arguments
            .windows(2)
            .any(|pair| pair[0] == b"--listen" && pair[1] == expected.as_bytes())
}

#[cfg(target_os = "linux")]
fn process_arguments(pid: libc::pid_t) -> Option<Vec<Vec<u8>>> {
    if pid <= 0 {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(format!("/proc/{pid}/cmdline"))
        .ok()?
        .take((MAX_PROCESS_ARGUMENT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_PROCESS_ARGUMENT_BYTES || bytes.last() != Some(&0) {
        return None;
    }
    bytes.pop();
    Some(bytes.split(|byte| *byte == 0).map(<[u8]>::to_vec).collect())
}

#[cfg(target_os = "macos")]
fn process_arguments(pid: libc::pid_t) -> Option<Vec<Vec<u8>>> {
    if pid <= 0 {
        return None;
    }
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut bytes = vec![0u8; MAX_PROCESS_ARGUMENT_BYTES];
    let mut length = bytes.len();
    // KERN_PROCARGS2 returns argc, executable path, NUL padding, then argc
    // NUL-terminated argv values. No executable lookup, shell or locale is involved.
    let result = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            bytes.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 || length > bytes.len() {
        return None;
    }
    bytes.truncate(length);
    parse_macos_process_arguments(&bytes)
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_process_arguments(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let count_bytes: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    let count = usize::try_from(i32::from_ne_bytes(count_bytes)).ok()?;
    if count == 0 || count > bytes.len() {
        return None;
    }
    let mut rest = bytes.get(4..)?;
    let executable_end = rest.iter().position(|byte| *byte == 0)?;
    rest = &rest[executable_end..];
    let argv_start = rest.iter().position(|byte| *byte != 0)?;
    rest = &rest[argv_start..];
    let mut arguments = Vec::new();
    for _ in 0..count {
        let end = rest.iter().position(|byte| *byte == 0)?;
        arguments.push(rest[..end].to_vec());
        rest = &rest[end + 1..];
    }
    Some(arguments)
}

fn wait_until_socket_ready(
    child: &mut ManagedChild,
    socket_path: &Path,
    stopping: &AtomicBool,
) -> Result<()> {
    let deadline = Instant::now() + UPSTREAM_READY_TIMEOUT;
    loop {
        if stopping.load(Ordering::SeqCst) {
            bail!("gateway upstream is stopping");
        }
        if socket_path.exists() {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            bail!("gateway upstream app-server exited before listening ({status})")
        }
        if Instant::now() >= deadline {
            bail!(
                "gateway upstream app-server did not create `{}` within {}s",
                socket_path.display(),
                UPSTREAM_READY_TIMEOUT.as_secs()
            )
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn remove_stale_socket(socket_path: &Path) -> Result<()> {
    match std::fs::remove_file(socket_path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| {
            format!(
                "failed to remove stale upstream socket `{}`",
                socket_path.display()
            )
        }),
    }
}

fn ensure_socket_path_fits(socket_path: &Path) -> Result<()> {
    let length = codex_socket_argument(socket_path).len();
    if length > MAX_UNIX_SOCKET_PATH_BYTES {
        bail!(
            "socket path `{}` is {length} bytes; the limit is {MAX_UNIX_SOCKET_PATH_BYTES}. Set AKRA_HOME to a shorter path",
            socket_path.display()
        )
    }
    Ok(())
}

/// codex 에 넘길 소켓 경로이다. Windows 에서는 `unix://` URL 과 같은 형식이 되도록 `/` 로 바꾼다.
fn codex_socket_argument(socket_path: &Path) -> String {
    let text = socket_path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

pub(super) fn read_codex_version(config: &AppServerConnectionConfig) -> Option<String> {
    let mut command = codex_command(config).ok()?;
    command.arg("--version");
    let output = subprocess::command_output_with_timeout(
        &mut command,
        "codex --version",
        CODEX_VERSION_TIMEOUT,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text.trim();
    (!version.is_empty()).then(|| version.to_string())
}

fn log_child_stderr(label: &'static str, stderr: impl Read + Send + 'static) {
    let _ = thread::Builder::new()
        .name("akra-gateway-child-stderr".to_string())
        .spawn(move || {
            for_each_stderr_line(stderr, |line| {
                tracing::debug!(source = label, line = %line, "gateway child stderr");
            });
        });
}

/// UTF-8 이 아닌 줄(예: CP949)도 넘긴다. 거기서 멈추면 pipe 가 닫혀 자식의 다음 stderr 쓰기가 모두 실패한다.
fn for_each_stderr_line(stderr: impl Read, mut log: impl FnMut(&str)) {
    let mut reader = BufReader::new(stderr);
    while let Ok(BoundedLineRead::Line(line)) =
        read_lossy_stderr_line(&mut reader, MAX_STDERR_LINE_BYTES)
    {
        log(&line);
    }
}

#[cfg(test)]
mod shared_app_server_probe;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use super::{
        AppServerConnectionConfig, GatewayUpstreamReadiness, MAX_UNIX_SOCKET_PATH_BYTES,
        RESTART_BACKOFF_INITIAL, RESTART_BACKOFF_MAX, UpstreamShared, ensure_socket_path_fits,
        for_each_stderr_line, next_restart_backoff, wait_for_codex,
    };
    #[cfg(unix)]
    use super::{
        codex_socket_argument, process_serves_socket, stop_stale_upstream, trusted_ps_command,
        upstream_pid_path,
    };

    #[test]
    fn a_codex_installed_after_the_gateway_started_is_found() {
        let shared = UpstreamShared::new(PathBuf::from("unused.sock"));
        let mut attempts = 0;
        let found = wait_for_codex(&shared, || {
            attempts += 1;
            if attempts == 1 {
                anyhow::bail!("codex was not found")
            }
            Ok(AppServerConnectionConfig::default())
        });
        assert!(found.is_some());
        assert_eq!(attempts, 2);
        assert_eq!(
            *shared.readiness.borrow(),
            GatewayUpstreamReadiness::Unavailable
        );

        shared.stopping.store(true, Ordering::SeqCst);
        assert!(wait_for_codex(&shared, || anyhow::bail!("still missing")).is_none());
    }

    #[test]
    fn restart_backoff_doubles_until_the_cap_and_resets_after_a_healthy_run() {
        let mut backoff = RESTART_BACKOFF_INITIAL;
        let mut observed = Vec::new();
        for _ in 0..7 {
            backoff = next_restart_backoff(backoff, Duration::from_secs(1));
            observed.push(backoff.as_secs());
        }
        assert_eq!(observed, vec![2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(
            next_restart_backoff(RESTART_BACKOFF_MAX, Duration::from_secs(61)),
            RESTART_BACKOFF_INITIAL
        );
    }

    #[test]
    fn child_stderr_is_read_past_a_line_that_is_not_utf8() {
        // "\xC7\xD1" is CP949 for a Korean syllable and is not valid UTF-8.
        let stderr: &[u8] = b"before\n\xC7\xD1\nafter\n";
        let mut lines = Vec::new();
        for_each_stderr_line(stderr, |line| lines.push(line.to_string()));
        assert_eq!(lines, ["before", "\u{FFFD}\u{FFFD}", "after"]);
    }

    #[test]
    fn socket_path_longer_than_the_portable_limit_is_rejected() {
        let fits = PathBuf::from("/").join("a".repeat(MAX_UNIX_SOCKET_PATH_BYTES - 1));
        assert!(ensure_socket_path_fits(&fits).is_ok());

        let too_long = PathBuf::from("/").join("a".repeat(MAX_UNIX_SOCKET_PATH_BYTES));
        let error = ensure_socket_path_fits(&too_long).unwrap_err().to_string();
        assert!(error.contains("Set AKRA_HOME to a shorter path"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn stale_pid_probe_uses_absolute_ps_not_a_fake_path_executable() {
        use std::os::unix::fs::PermissionsExt;

        let run_dir = unique_run_dir();
        let fake_ps = run_dir.join("ps");
        let marker = run_dir.join("fake-ps-was-run");
        std::fs::write(&fake_ps, format!("#!/bin/sh\n: > '{}'\n", marker.display())).unwrap();
        std::fs::set_permissions(&fake_ps, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut command = trusted_ps_command(std::process::id() as libc::pid_t)
            .expect("system ps should be available at a trusted absolute path");
        assert!(std::path::Path::new(command.get_program()).is_absolute());
        command.env("PATH", &run_dir);
        let result = crate::subprocess::command_output_with_timeout(
            &mut command,
            "trusted ps path regression",
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(result.status.success());
        assert!(!marker.exists(), "fake PATH ps must never be invoked");
        let _ = std::fs::remove_dir_all(run_dir);
    }

    #[cfg(unix)]
    #[test]
    fn pid_probe_subprocess_does_not_wait_forever() {
        let mut blocked = std::process::Command::new("/bin/sh");
        blocked.args(["-c", "sleep 10"]);
        let started = std::time::Instant::now();
        let error = crate::subprocess::command_output_with_timeout(
            &mut blocked,
            "simulated stalled ps",
            Duration::from_millis(100),
        )
        .unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "stalled ps process must be terminated within the timeout"
        );
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    }

    #[test]
    fn macos_argument_buffer_preserves_boundaries_and_excludes_environment() {
        let mut bytes = 5i32.to_ne_bytes().to_vec();
        bytes.extend_from_slice(b"/usr/local/bin/codex\0\0");
        for arg in [
            "codex",
            "app-server",
            "",
            "--listen",
            "unix:///tmp/한글 space/server.sock",
        ] {
            bytes.extend_from_slice(arg.as_bytes());
            bytes.push(0);
        }
        bytes.extend_from_slice(b"SECRET=not-an-argument\0");
        let parsed = super::parse_macos_process_arguments(&bytes).unwrap();
        assert_eq!(parsed.len(), 5);
        assert!(parsed[2].is_empty());
        assert_eq!(parsed[4], "unix:///tmp/한글 space/server.sock".as_bytes());
        assert!(super::parse_macos_process_arguments(&bytes[..10]).is_none());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn actual_pid_probe_preserves_unicode_spaces_and_exact_socket_arguments() {
        for path in [
            "/tmp/ascii/server.sock",
            "/tmp/한글/server.sock",
            "/tmp/with spaces/server.sock",
        ] {
            let socket = format!("unix://{path}");
            let mut command = std::process::Command::new("/bin/sh");
            command
                .args(["-c", "sleep 30; :", "sh", "app-server", "--listen", &socket])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            let mut child = crate::subprocess::spawn(&mut command).unwrap();
            let pid = child.id() as libc::pid_t;
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !super::process_serves_socket(pid, path) && std::time::Instant::now() < deadline {
                std::thread::yield_now();
            }
            let matches = super::process_serves_socket(pid, path);
            let prefix_matches = super::process_serves_socket(pid, path.trim_end_matches(".sock"));
            let other_matches = super::process_serves_socket(pid, "/tmp/unrelated.sock");
            child.terminate_and_wait().unwrap();
            assert!(matches, "failed to identify {path}");
            assert!(!prefix_matches, "must not match a socket prefix");
            assert!(!other_matches, "must not match a different socket");
            assert!(
                !super::process_serves_socket(pid, path),
                "exited pid must not match"
            );
        }
    }

    /// 남은 upstream 대신 같은 명령줄 모양의 셸을 띄우고 pid 를 돌려준다. 바깥 셸이 바로 끝나므로 이 셸은 운영의
    /// 고아처럼 init(launchd) 이 거둔다. `set -m` 으로 자기 프로세스 그룹의 리더가 된다 (`subprocess::spawn` 과 같다).
    /// `exec` 하지 않아 명령줄이 남는다.
    #[cfg(unix)]
    fn spawn_orphan_fake_upstream(command_line_tail: &str) -> libc::pid_t {
        let output = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "set -m; /bin/sh -c 'sleep 30; :' sh app-server --listen \"$1\" >/dev/null 2>&1 & echo $!",
                "sh",
                command_line_tail,
            ])
            .output()
            .expect("fake upstream should start");
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .expect("the outer shell prints the fake upstream pid")
    }

    /// 셸이 fork 한 뒤 exec 하기 전에는 옛 명령줄이 보인다.
    #[cfg(unix)]
    fn wait_until_serving(pid: libc::pid_t, socket_argument: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !process_serves_socket(pid, socket_argument) {
            assert!(
                std::time::Instant::now() < deadline,
                "the fake upstream did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    fn process_is_alive(pid: libc::pid_t) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[cfg(unix)]
    fn unique_run_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "akra-gateway-upstream-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("run dir");
        path
    }

    #[cfg(unix)]
    #[test]
    fn a_recorded_upstream_for_this_socket_is_stopped_and_forgotten() {
        let run_dir = unique_run_dir();
        let socket_path = run_dir.join("codex-app-server.sock");
        let stale =
            spawn_orphan_fake_upstream(&format!("unix://{}", codex_socket_argument(&socket_path)));
        std::fs::write(upstream_pid_path(&socket_path), stale.to_string()).expect("pid file");
        wait_until_serving(stale, &codex_socket_argument(&socket_path));

        let started = std::time::Instant::now();
        stop_stale_upstream(&socket_path);

        assert!(!process_is_alive(stale), "the stale upstream must stop");
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "SIGTERM alone should stop it, without the SIGKILL fallback"
        );
        assert!(!upstream_pid_path(&socket_path).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_recorded_pid_of_another_program_is_left_alone() {
        let run_dir = unique_run_dir();
        let socket_path = run_dir.join("codex-app-server.sock");
        let other = spawn_orphan_fake_upstream("unix:///somewhere/else.sock");
        std::fs::write(upstream_pid_path(&socket_path), other.to_string()).expect("pid file");
        wait_until_serving(other, "/somewhere/else.sock");

        stop_stale_upstream(&socket_path);

        let survived = process_is_alive(other);
        unsafe { libc::kill(-other, libc::SIGKILL) };
        assert!(survived, "a reused pid must not be killed");
        assert!(!upstream_pid_path(&socket_path).exists());
    }
}
