//! Shared startup of the local Gateway for terminal and command clients.

use std::fmt;
use std::io::{self, ErrorKind};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};

use crate::adapter::outbound::app_server::gateway_relay::{connect_with_retry, start_gateway};

pub(crate) struct GatewayStartup {
    pub(crate) endpoint: String,
    pub(crate) reused: bool,
}

#[derive(Debug)]
pub(crate) struct GatewayStartupFailure {
    pub(crate) code: &'static str,
    cause: anyhow::Error,
}

impl GatewayStartupFailure {
    fn new(code: &'static str, cause: impl Into<anyhow::Error>) -> Self {
        Self {
            code,
            cause: cause.into(),
        }
    }
}

impl fmt::Display for GatewayStartupFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:#}", self.cause)
    }
}

impl std::error::Error for GatewayStartupFailure {}

pub(crate) fn start_local_gateway() -> Result<GatewayStartup, GatewayStartupFailure> {
    let endpoint = crate::gateway_endpoint::client_endpoint()
        .map_err(|error| GatewayStartupFailure::new("endpoint_unavailable", error))?;
    let reused = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| GatewayStartupFailure::new("runtime_unavailable", error))?
        .block_on(ensure_gateway(&endpoint))?;
    Ok(GatewayStartup { endpoint, reused })
}

async fn endpoint_ready(endpoint: &str) -> Result<bool, GatewayStartupFailure> {
    match connect_with_retry(endpoint).await {
        Ok(_) => Ok(true),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(connection_failure(error)),
    }
}

fn connection_failure(error: io::Error) -> GatewayStartupFailure {
    let code = if error.kind() == ErrorKind::PermissionDenied {
        "access_denied"
    } else {
        "connection_failed"
    };
    GatewayStartupFailure::new(
        code,
        anyhow!(error).context("connect to the local Akra Gateway"),
    )
}

async fn ensure_gateway(endpoint: &str) -> Result<bool, GatewayStartupFailure> {
    if endpoint_ready(endpoint).await? {
        return Ok(true);
    }

    let mut command = gateway_command()
        .map_err(|error| GatewayStartupFailure::new("executable_unavailable", error))?;
    let mut child = start_gateway(&mut command)
        .map_err(|error| GatewayStartupFailure::new("launch_failed", error))?;
    let startup = tokio::time::timeout(Duration::from_secs(10), async {
        // The winner of a concurrent launch may still be starting when our child exits.
        while !endpoint_ready(endpoint).await? {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok::<_, GatewayStartupFailure>(())
    })
    .await;
    let exit = child.try_wait().map_err(|error| {
        GatewayStartupFailure::new(
            "process_check_failed",
            anyhow!(error).context("check the Akra Gateway process"),
        )
    })?;
    if exit.is_none() {
        // The daemon outlives the client. Reap it if it stops before the client exits.
        super::super::core_effect_worker::try_spawn_worker_with_panic_fallback(
            move || {
                if let Err(error) = child.wait() {
                    tracing::warn!(%error, "failed to reap the Akra Gateway process");
                }
            },
            || tracing::warn!("Akra Gateway process reaper stopped unexpectedly"),
        )
        .context("start the Akra Gateway process reaper")
        .map_err(|error| GatewayStartupFailure::new("process_reaper_failed", error))?;
    }
    match startup {
        Ok(result) => result.map(|()| exit.is_some()),
        Err(_) if exit.is_some() => Err(GatewayStartupFailure::new(
            "daemon_exited",
            anyhow!("the Akra Gateway exited before the local endpoint opened ({exit:?})"),
        )),
        Err(_) => Err(GatewayStartupFailure::new(
            "startup_timeout",
            anyhow!("the Akra Gateway did not open its local endpoint within 10 seconds"),
        )),
    }
}

fn gateway_command() -> Result<Command> {
    let name = format!("akra-gateway{}", std::env::consts::EXE_SUFFIX);
    let current = std::env::current_exe().context("resolve the Akra executable")?;
    let sibling = current.with_file_name(&name);
    let override_path = std::env::var_os("AKRA_GATEWAY_BIN")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from);
    let (executable, embedded) = match override_path {
        Some(path) => (path, false),
        None if sibling.is_file() => (sibling, false),
        None => (current, true),
    };
    let mut command = Command::new(&executable);
    if embedded {
        command.arg(crate::adapter::inbound::gateway::EMBEDDED_GATEWAY_COMMAND);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(command)
}
