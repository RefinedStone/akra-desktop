//! Shared startup of the local Gateway for terminal and command clients.

use std::fmt;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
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

/// All CLI routes reject mismatched targets, including reads and stored commands. Unit
/// tests use a non-listening address and must never spawn the harness as a daemon.
pub(crate) fn prepare_cli_gateway(launch: bool) -> Result<(), GatewayStartupFailure> {
    if launch && !cfg!(test) {
        start_local_gateway()?;
    } else if std::env::var_os("AKRA_GATEWAY_ENDPOINT").is_some() {
        local_endpoint()?;
    }
    Ok(())
}

fn local_endpoint() -> Result<String, GatewayStartupFailure> {
    let endpoint = crate::gateway_endpoint::client_endpoint()
        .map_err(|error| GatewayStartupFailure::new("endpoint_unavailable", error))?;
    if let Some(target) = std::env::var_os("AKRA_GATEWAY_ENDPOINT")
        && !target.is_empty()
        && target != std::ffi::OsStr::new(&endpoint)
    {
        return Err(GatewayStartupFailure::new(
            "non_local_target",
            anyhow!("the selected Gateway endpoint does not belong to the local profile"),
        ));
    }
    Ok(endpoint)
}

pub(crate) fn stop_local_gateway() -> Result<bool, GatewayStartupFailure> {
    let endpoint = local_endpoint()?;
    // Probe without connecting: our own readiness probe must not count as another live client.
    if !gateway_owner_present()
        .map_err(|error| GatewayStartupFailure::new("lock_unavailable", error))?
    {
        return Ok(false);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| GatewayStartupFailure::new("runtime_unavailable", error))?;
    runtime.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        let reply = tokio::time::timeout_at(deadline, request_stop(&endpoint, deadline))
            .await
            .map_err(|_| {
                GatewayStartupFailure::new(
                    "stop_timeout",
                    anyhow!("Gateway shutdown was not confirmed"),
                )
            })?
            .map_err(|error| GatewayStartupFailure::new("stop_unconfirmed", error))?;
        if !reply {
            return Err(GatewayStartupFailure::new(
                "gateway_busy",
                anyhow!("Gateway has connected clients, pending work or an active recovery"),
            ));
        }
        Ok(true)
    })
}

fn gateway_owner_present() -> Result<bool> {
    let path = crate::configuration::akra_home_dir()?
        .join(crate::gateway_endpoint::RUN_DIRECTORY_NAME)
        .join(crate::gateway_endpoint::INSTANCE_LOCK_FILE_NAME);
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

async fn request_stop(endpoint: &str, deadline: tokio::time::Instant) -> Result<bool> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let stream = crate::private_ipc::connect_owner_checked(endpoint, deadline).await?;
    let url = format!("ws://localhost{}", crate::gateway_endpoint::STOP_PATH);
    let (mut socket, _) = tokio_tungstenite::client_async(url, stream).await?;
    socket
        .send(Message::text(crate::gateway_endpoint::STOP_REQUEST))
        .await?;
    let reply = socket
        .next()
        .await
        .context("Gateway stopped without confirming shutdown")??;
    let value: serde_json::Value = serde_json::from_str(reply.to_text()?)?;
    anyhow::ensure!(
        value["jsonrpc"] == "2.0" && value["id"] == 1,
        "invalid stop response"
    );
    value["result"]["stopped"]
        .as_bool()
        .context("Gateway does not support confirmed shutdown")
}

pub(crate) fn start_local_gateway() -> Result<GatewayStartup, GatewayStartupFailure> {
    let endpoint = local_endpoint()?;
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

    let (executable, argument) = gateway_command()
        .map_err(|error| GatewayStartupFailure::new("executable_unavailable", error))?;
    let mut child = start_gateway(&executable, argument)
        .map_err(|error| GatewayStartupFailure::new("launch_failed", error))?;
    let startup = tokio::time::timeout(Duration::from_secs(10), async {
        let mut relaunched = false;
        // The winner of a concurrent launch may still be starting when our child exits.
        while !endpoint_ready(endpoint).await? {
            // The owner that refused our child may have been stopping. Start once more when it is gone.
            if !relaunched
                && matches!(child.try_wait(), Ok(Some(_)))
                && gateway_owner_present().is_ok_and(|present| !present)
            {
                child = start_gateway(&executable, argument)
                    .map_err(|error| GatewayStartupFailure::new("launch_failed", error))?;
                relaunched = true;
            }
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
    #[cfg(unix)]
    if exit.is_none() {
        // The daemon outlives the client. Reap it if it stops before the client exits.
        crate::kernel::core_effect_worker::try_spawn_worker_with_panic_fallback(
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

fn gateway_command() -> Result<(PathBuf, Option<&'static str>)> {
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
    Ok((
        executable,
        embedded.then_some(crate::adapter::inbound::gateway::EMBEDDED_GATEWAY_COMMAND),
    ))
}
