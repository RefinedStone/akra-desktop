//! Keep the selected Gateway transcript current without changing its navigation generation.
use std::time::{Duration, Instant};

use super::GatewayKernelClientRuntime;
use crate::core::app::ConversationSnapshot;

const HISTORY_REFRESH_INTERVAL: Duration = Duration::from_millis(500);

impl GatewayKernelClientRuntime {
    pub(super) fn selected_history_thread(&self) -> Option<&str> {
        match &self.snapshot.conversation {
            ConversationSnapshot::Ready(ready) => Some(ready.thread_id.as_str()),
            ConversationSnapshot::Loading => self.conversation.active_thread(),
            _ => None,
        }
    }

    pub(super) fn refresh_history_if_due(&mut self, now: Instant) {
        if !self.synchronized || self.conversation.active_thread().is_some() {
            return;
        }
        let ConversationSnapshot::Ready(ready) = &self.snapshot.conversation else {
            return;
        };
        let running = self
            .thread_activity
            .iter()
            .any(|activity| activity.thread_id == ready.thread_id && activity.running);
        if !(self.history_refresh_requested || running)
            || self.history_refreshed_at.is_some_and(|previous| {
                now.saturating_duration_since(previous) < HISTORY_REFRESH_INTERVAL
            })
        {
            return;
        }
        self.history_refresh_requested = false;
        self.history_refreshed_at = Some(now);
        // The worker checks both identities, and finish rejects replies invalidated by navigation.
        if let Err(error) = self
            .conversation
            .refresh(ready.thread_id.clone(), ready.workspace_directory.clone())
        {
            tracing::warn!(%error, "TUI Gateway history refresh could not start");
        }
    }
}
