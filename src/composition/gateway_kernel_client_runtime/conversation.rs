//! Read Codex-owned history without acquiring a writer or running a local kernel.

use std::sync::{Arc, mpsc};

use anyhow::{Context, Result, ensure};

use crate::application::port::outbound::interactive_turn_runtime_port::InteractiveTurnRuntimePort;
use crate::core::app::{
    AppEvent, ConversationLoadCorrelation, ConversationReadySnapshot, ConversationSnapshot,
};

use super::{ClientUpdate, GatewayKernelClientRuntime};

impl GatewayKernelClientRuntime {
    pub(super) fn load_conversation(&mut self, thread_id: String) -> Vec<AppEvent> {
        let (snapshot, correlation) = if let Some(thread) = self.started_threads.get(&thread_id) {
            self.conversation.invalidate_selection();
            if let Some(commands) = &mut self.commands {
                commands.confirm_thread_selection();
            }
            (ConversationSnapshot::Ready(thread), None)
        } else {
            match self.conversation.load(thread_id) {
                Ok(correlation) => (ConversationSnapshot::Loading, Some(correlation)),
                Err(error) => {
                    tracing::warn!(%error, "TUI conversation read could not start");
                    (
                        ConversationSnapshot::Failed {
                            message: format!("{error:#}"),
                        },
                        None,
                    )
                }
            }
        };
        self.snapshot.revision = self.snapshot.revision.saturating_add(1);
        self.snapshot.conversation = snapshot;
        self.refresh_conversation_activity();
        vec![AppEvent::ConversationChanged {
            correlation,
            snapshot: self.snapshot.conversation.clone(),
        }]
    }
}

pub(super) struct GatewayConversationClient {
    requests: mpsc::Sender<ConversationLoadCorrelation>,
    generation: u64,
    active: Option<ConversationLoadCorrelation>,
}

impl GatewayConversationClient {
    pub(super) fn new(
        reader: Arc<dyn InteractiveTurnRuntimePort>,
        updates: mpsc::Sender<ClientUpdate>,
    ) -> Result<Self> {
        let (requests, incoming) = mpsc::channel::<ConversationLoadCorrelation>();
        super::super::core_effect_worker::try_spawn_worker_with_panic_fallback(
            move || {
                for correlation in incoming {
                    let result = reader
                        .load_conversation_snapshot(&correlation.requested_thread_id)
                        .and_then(|snapshot| {
                            ensure!(
                                snapshot.thread_id == correlation.requested_thread_id,
                                "conversation provider returned a different thread"
                            );
                            Ok(ConversationReadySnapshot::from(snapshot))
                        })
                        .map_err(|error| {
                            tracing::warn!(
                                %error,
                                thread_id = %correlation.requested_thread_id,
                                "TUI Gateway history read failed"
                            );
                            format!("{error:#}")
                        });
                    if updates
                        .send(ClientUpdate::ConversationLoaded {
                            correlation,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            },
            || tracing::warn!("TUI Gateway history worker stopped unexpectedly"),
        )
        .context("failed to start the TUI conversation reader")?;
        Ok(Self {
            requests,
            generation: 0,
            active: None,
        })
    }

    pub(super) fn load(&mut self, thread_id: String) -> Result<ConversationLoadCorrelation> {
        self.cancel();
        self.generation = self
            .generation
            .checked_add(1)
            .context("conversation load generation exhausted")?;
        let correlation = ConversationLoadCorrelation::new(self.generation, thread_id);
        self.requests
            .send(correlation.clone())
            .context("the TUI conversation reader stopped")?;
        self.active = Some(correlation.clone());
        Ok(correlation)
    }

    pub(super) fn finish(&mut self, correlation: &ConversationLoadCorrelation) -> bool {
        if self.active.as_ref() != Some(correlation) {
            return false;
        }
        self.active = None;
        true
    }

    pub(super) fn cancel(&mut self) {
        self.active = None;
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn invalidate_selection(&mut self) {
        self.cancel();
        self.generation = self.generation.saturating_add(1);
    }
}
