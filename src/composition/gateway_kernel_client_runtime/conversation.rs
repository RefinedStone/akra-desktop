//! Read Codex-owned history without acquiring a writer or running a local kernel.

use std::sync::{Arc, mpsc};

use anyhow::{Context, Result, ensure};

use crate::adapter::outbound::app_server::ThreadHistoryUnmaterialized;
use crate::application::port::outbound::interactive_turn_runtime_port::InteractiveTurnRuntimePort;
use crate::core::app::session::workspace_contains;
use crate::core::app::{
    AppEvent, ConversationLoadCorrelation, ConversationReadySnapshot, ConversationSnapshot,
};

use super::{ClientUpdate, GatewayKernelClientRuntime};

impl GatewayKernelClientRuntime {
    pub(super) fn load_conversation(&mut self, thread_id: String) -> Vec<AppEvent> {
        self.history_refresh_requested = false;
        self.history_refreshed_at = None;
        let workspace = self
            .started_threads
            .workspace(&thread_id)
            .or_else(|| self.snapshot.session_catalog.thread_cwd(&thread_id))
            .map(str::to_owned);
        let (snapshot, correlation) = match self.conversation.load(thread_id, workspace) {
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
        };
        self.snapshot.revision = self.snapshot.revision.saturating_add(1);
        self.snapshot.conversation = snapshot;
        self.refresh_conversation_activity();
        vec![AppEvent::ConversationChanged {
            correlation,
            snapshot: self.snapshot.conversation.clone(),
        }]
    }

    pub(super) fn finish_conversation_load(
        &mut self,
        correlation: ConversationLoadCorrelation,
        result: Result<ConversationReadySnapshot>,
    ) -> Vec<AppEvent> {
        let Some(refresh) = self.conversation.finish(&correlation) else {
            return Vec::new();
        };
        if refresh {
            let ConversationSnapshot::Ready(current) = &self.snapshot.conversation else {
                return Vec::new();
            };
            if current.thread_id != correlation.requested_thread_id {
                return Vec::new();
            }
            if let Err(error) = &result {
                tracing::warn!(%error, "TUI Gateway history refresh failed");
                return vec![AppEvent::GatewayCommandStatus(
                    "Gateway history refresh failed; keeping the displayed conversation"
                        .to_string(),
                )];
            }
        }
        let thread_id = &correlation.requested_thread_id;
        self.snapshot.revision = self.snapshot.revision.saturating_add(1);
        self.snapshot.conversation = match result {
            Ok(ready) => {
                self.started_threads.mark_history_read(thread_id);
                ConversationSnapshot::Ready(Box::new(ready))
            }
            Err(error) => match error
                .downcast_ref::<ThreadHistoryUnmaterialized>()
                .filter(|missing| missing.matches_thread(thread_id))
                .and_then(|_| self.started_threads.receipt(thread_id))
            {
                Some(receipt) => ConversationSnapshot::Ready(Box::new(receipt.clone())),
                None => {
                    tracing::warn!(%error, %thread_id, "TUI Gateway history read failed");
                    ConversationSnapshot::Failed {
                        message: format!("{error:#}"),
                    }
                }
            },
        };
        if !refresh
            && matches!(self.snapshot.conversation, ConversationSnapshot::Ready(_))
            && let Some(commands) = &mut self.commands
        {
            commands.confirm_thread_selection();
        }
        self.refresh_conversation_activity();
        vec![AppEvent::ConversationChanged {
            correlation: Some(correlation),
            snapshot: self.snapshot.conversation.clone(),
        }]
    }
}

pub(super) struct GatewayConversationClient {
    requests: mpsc::Sender<HistoryRead>,
    generation: u64,
    selection_generation: u64,
    active: Option<ConversationLoadCorrelation>,
    refreshing: bool,
}

struct HistoryRead {
    correlation: ConversationLoadCorrelation,
    workspace: Option<String>,
}

impl GatewayConversationClient {
    pub(super) fn new(
        reader: Arc<dyn InteractiveTurnRuntimePort>,
        updates: mpsc::Sender<ClientUpdate>,
    ) -> Result<Self> {
        let (requests, incoming) = mpsc::channel::<HistoryRead>();
        crate::kernel::core_effect_worker::try_spawn_worker_with_panic_fallback(
            move || {
                for HistoryRead {
                    correlation,
                    workspace,
                } in incoming
                {
                    let result = reader
                        .load_conversation_snapshot(&correlation.requested_thread_id)
                        .and_then(|snapshot| {
                            ensure!(
                                snapshot.thread_id == correlation.requested_thread_id,
                                "conversation provider returned a different thread"
                            );
                            if let Some(scope) = &workspace {
                                ensure!(
                                    workspace_contains(scope, &snapshot.cwd)
                                        && workspace_contains(&snapshot.cwd, scope),
                                    "conversation provider returned a different workspace"
                                );
                            }
                            Ok(ConversationReadySnapshot::from(snapshot))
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
            selection_generation: 0,
            active: None,
            refreshing: false,
        })
    }

    pub(super) fn load(
        &mut self,
        thread_id: String,
        workspace: Option<String>,
    ) -> Result<ConversationLoadCorrelation> {
        self.cancel();
        self.selection_generation = self
            .selection_generation
            .checked_add(1)
            .context("conversation selection generation exhausted")?;
        self.start_read(thread_id, workspace, false)
    }

    pub(super) fn refresh(&mut self, thread_id: String, workspace: String) -> Result<()> {
        ensure!(
            self.active.is_none(),
            "a conversation read is already pending"
        );
        self.start_read(thread_id, Some(workspace), true)
            .map(|_| ())
    }

    fn start_read(
        &mut self,
        thread_id: String,
        workspace: Option<String>,
        refresh: bool,
    ) -> Result<ConversationLoadCorrelation> {
        self.generation = self
            .generation
            .checked_add(1)
            .context("conversation load generation exhausted")?;
        let correlation = ConversationLoadCorrelation::new(self.generation, thread_id);
        self.requests
            .send(HistoryRead {
                correlation: correlation.clone(),
                workspace,
            })
            .context("the TUI conversation reader stopped")?;
        self.active = Some(correlation.clone());
        self.refreshing = refresh;
        Ok(correlation)
    }

    pub(super) fn finish(&mut self, correlation: &ConversationLoadCorrelation) -> Option<bool> {
        if self.active.as_ref() != Some(correlation) {
            return None;
        }
        self.active = None;
        Some(self.refreshing)
    }

    pub(super) fn active_thread(&self) -> Option<&str> {
        self.active
            .as_ref()
            .map(|active| active.requested_thread_id.as_str())
    }

    pub(super) fn cancel(&mut self) {
        self.active = None;
    }

    pub(super) fn selection_generation(&self) -> u64 {
        self.selection_generation
    }

    pub(super) fn invalidate_selection(&mut self) {
        self.cancel();
        self.selection_generation = self.selection_generation.saturating_add(1);
    }
}
