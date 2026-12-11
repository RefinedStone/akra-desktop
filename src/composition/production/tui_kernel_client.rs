//! Production TUI startup through the local Gateway.

use anyhow::{Context, Result};

use crate::composition::gateway_kernel_client_runtime::GatewayKernelClientRuntime;
use crate::core::native_client_port::NativeClientPort;

pub(crate) fn build_tui_gateway_client() -> Result<Box<dyn NativeClientPort>> {
    let workspace = std::env::current_dir().context("resolve the TUI workspace")?;
    super::gateway_startup::start_local_gateway()?;
    Ok(Box::new(GatewayKernelClientRuntime::attach(
        workspace.display().to_string(),
    )?))
}
