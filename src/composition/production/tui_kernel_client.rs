//! Production TUI startup through the local Gateway.

use anyhow::{Context, Result};

use crate::composition::gateway_kernel_client_runtime::GatewayKernelClientRuntime;
use crate::core::native_client_port::NativeClientPort;

pub(crate) fn build_tui_gateway_client() -> Result<(
    Box<dyn NativeClientPort>,
    std::sync::Arc<dyn crate::composition::clipboard_image_probe::ClipboardImageProbeTrigger>,
)> {
    let workspace = std::env::current_dir().context("resolve the TUI workspace")?;
    super::gateway_startup::start_local_gateway()?;
    let client = Box::new(GatewayKernelClientRuntime::attach(
        workspace.display().to_string(),
    )?) as Box<dyn NativeClientPort>;
    // Attach the clipboard worker only to this terminal client, never to
    // repository-kernel assembly or its background lifetime.
    let clipboard = crate::composition::clipboard_image_probe::CompositionClipboardImageProbeTrigger::new_shared(
        std::sync::Arc::new(
            crate::adapter::outbound::clipboard::PlatformClipboardImageAdapter::new(),
        ),
    );
    Ok((client, clipboard))
}
