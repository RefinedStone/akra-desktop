use super::GatewayKernelClientRuntime;
use super::commands::{GatewayCommands, Mutation, MutationOutcome};
use crate::core::app::{
    AppEvent, ConversationSnapshot, SessionCatalogReadySnapshot, SessionCatalogSnapshot,
};

impl GatewayKernelClientRuntime {
    pub(super) fn apply_stop(&mut self, outcome: MutationOutcome) -> Vec<AppEvent> {
        if let Some(commands) = &mut self.commands {
            commands.finish_stop(&outcome);
        }
        self.snapshot.revision = self.snapshot.revision.saturating_add(1);
        let message = match outcome {
            MutationOutcome::Accepted(id) => format!("Gateway accepted stop operation {id}"),
            MutationOutcome::Refused(reason) => reason,
            _ => "Gateway stop outcome unknown; it was not replayed".to_string(),
        };
        vec![AppEvent::GatewayCommandStatus(message)]
    }

    pub(super) fn apply_mutation(
        &mut self,
        outcome: MutationOutcome,
        accepted_prompt: Option<(String, String)>,
    ) -> Vec<AppEvent> {
        let recovering_before = self
            .commands
            .as_ref()
            .is_some_and(GatewayCommands::needs_thread_selection);
        let completed = self
            .commands
            .as_mut()
            .and_then(|commands| commands.finish(&outcome));
        self.snapshot.revision = self.snapshot.revision.saturating_add(1);
        let steer_completion = match &completed {
            Some(Mutation::SteerTurn {
                request,
                correlation,
            }) => {
                let result = match &outcome {
                    MutationOutcome::Steered(_) => {
                        if self.selected_history_thread() == Some(request.thread_id.as_str()) {
                            self.history_refresh_requested = true;
                        }
                        Ok(crate::domain::conversation::ConversationTurnSteerReceipt {
                            turn_id: request.expected_turn_id.clone(),
                        })
                    }
                    MutationOutcome::Refused(reason) => Err(reason.clone()),
                    _ => Err("Gateway steering outcome unknown; the draft was kept and the command was not replayed".to_string()),
                };
                Some(AppEvent::TurnSteerCompleted {
                    correlation: *correlation,
                    result,
                })
            }
            _ => None,
        };
        let message = match outcome {
            MutationOutcome::Accepted(id) => format!("Gateway accepted operation {id}"),
            MutationOutcome::Steered(id) => format!("Gateway completed steering operation {id}"),
            MutationOutcome::ThreadStarted(thread) => {
                let Some(Mutation::StartThread { selection_generation, .. }) = completed else {
                    return Vec::new();
                };
                let should_select =
                    self.synchronized && selection_generation == self.conversation.selection_generation();
                let mut events = Vec::new();
                if !self.snapshot.session_catalog.lists_thread(&thread.thread_id) {
                    self.started_threads.remember(thread.clone());
                    let catalog = self.started_threads.project_catalog(self.snapshot.session_catalog.clone());
                    if catalog != self.snapshot.session_catalog {
                        events.push(AppEvent::SessionCatalogChanged(catalog.clone()));
                        self.snapshot.session_catalog = catalog;
                    }
                }
                if should_select {
                    self.conversation.cancel();
                    self.snapshot.conversation = ConversationSnapshot::Ready(thread);
                    self.refresh_conversation_activity();
                    events.push(AppEvent::ConversationChanged {
                        correlation: None,
                        snapshot: self.snapshot.conversation.clone(),
                    });
                } else {
                    events.push(AppEvent::GatewayCommandStatus("Thread created; open Sessions to select it".to_string()));
                }
                return events;
            }
            MutationOutcome::RecoveryCatalog(catalog) => {
                if !self.synchronized {
                    return Vec::new();
                }
                self.snapshot.session_catalog = self.started_threads.project_catalog(
                    SessionCatalogSnapshot::Ready(SessionCatalogReadySnapshot::from_catalog(catalog))
                );
                return vec![AppEvent::SessionCatalogChanged(self.snapshot.session_catalog.clone())];
            }
            MutationOutcome::RecoveryUnavailable => {
                "Thread creation outcome unknown. Could not list scoped sessions; reopen Sessions to try the read again.".to_string()
            }
            MutationOutcome::Refused(reason) => reason,
            MutationOutcome::Unknown => {
                if !recovering_before
                    && self.commands.as_ref().is_some_and(GatewayCommands::needs_thread_selection)
                {
                    self.snapshot.session_catalog = SessionCatalogSnapshot::Idle;
                    self.conversation.cancel();
                    return vec![
                        AppEvent::SessionCatalogChanged(self.snapshot.session_catalog.clone()),
                        AppEvent::GatewayCommandStatus("Creation outcome unknown; Ctrl+O to select".to_string()),
                    ];
                }
                "Gateway command outcome unknown; refresh before trying again. It was not replayed".to_string()
            }
        };
        let mut events = vec![AppEvent::GatewayCommandStatus(message)];
        events.extend(steer_completion);
        if let Some((thread_id, prompt)) = accepted_prompt {
            if self.selected_history_thread() == Some(thread_id.as_str()) {
                self.history_refresh_requested = true;
            }
            events.push(AppEvent::GatewayPromptAccepted { thread_id, prompt });
        }
        events
    }
}
