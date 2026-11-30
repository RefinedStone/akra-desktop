//! Stop is independent of ordinary replies, including a blocked approval or steering completion.

use std::sync::{Arc, mpsc};

use anyhow::{Context, Result};

use super::{MutationOutcome, send_once};
use crate::adapter::inbound::kernel_protocol::KernelCommand;
use crate::application::port::outbound::kernel_gateway_port::KernelGatewayPort;
use crate::composition::gateway_kernel_client_runtime::ClientUpdate;

pub(super) struct StopCommands {
    requests: mpsc::Sender<()>,
    pending: bool,
    unknown: bool,
}

impl StopCommands {
    pub(super) fn new(
        gateway: Arc<dyn KernelGatewayPort>,
        updates: mpsc::Sender<ClientUpdate>,
    ) -> Result<Self> {
        let (requests, incoming) = mpsc::channel();
        let stopped = updates.clone();
        crate::composition::core_effect_worker::try_spawn_worker_with_panic_fallback(
            move || {
                for () in incoming {
                    let outcome = send_once(gateway.as_ref(), KernelCommand::StopAll {});
                    if updates.send(ClientUpdate::StopFinished(outcome)).is_err() {
                        break;
                    }
                }
            },
            move || {
                tracing::warn!("TUI Gateway stop worker stopped unexpectedly");
                let _ = stopped.send(ClientUpdate::StopFinished(MutationOutcome::Unknown));
            },
        )
        .context("start the TUI Gateway stop worker")?;
        Ok(Self {
            requests,
            pending: false,
            unknown: false,
        })
    }

    pub(super) fn submit(&mut self) -> &'static str {
        if self.pending {
            return "A Gateway stop command is already awaiting a reply";
        }
        if self.unknown {
            return "Unknown stop outcome: command not sent again";
        }
        if self.requests.send(()).is_err() {
            return "The Gateway stop worker is unavailable; nothing was sent";
        }
        self.pending = true;
        "Waiting for Gateway stop acknowledgment"
    }

    pub(super) fn finish(&mut self, outcome: &MutationOutcome) {
        if self.pending && matches!(outcome, MutationOutcome::Unknown) {
            self.unknown = true;
        }
        self.pending = false;
    }
}
