//! CLI access to empty Codex threads on the owner's local Gateway.

use std::path::Path;

use anyhow::{Context, Result, ensure};

use crate::adapter::outbound::app_server::{CodexAppServerAdapter, SharedAppServer};

pub(crate) use crate::adapter::outbound::app_server::{
    GatewayThreadCreationUnknown, InitialThreadSettings,
};

pub(crate) fn connect(workspace: &Path, create: bool) -> Result<(CodexAppServerAdapter, String)> {
    let workspace = std::path::absolute(workspace).context("select the workspace")?;
    ensure!(workspace.is_dir(), "workspace must be a directory");
    let workspace = workspace.to_str().context("workspace is not UTF-8")?;
    super::prepare_cli_gateway(create)?;
    let endpoint = crate::gateway_endpoint::client_endpoint()?;
    let relay_executable =
        std::env::current_exe().context("resolve the Gateway relay executable")?;
    Ok((
        CodexAppServerAdapter::from_environment("akra-cli", env!("CARGO_PKG_VERSION"))
            .through_shared_app_server(SharedAppServer::Relay {
                relay_executable,
                endpoint,
            }),
        workspace.to_owned(),
    ))
}
