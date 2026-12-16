//! Compose the two Gateway read paths without creating a local repository kernel.
use super::conversation::GatewayConversationClient;
use super::{ClientUpdate, GatewayKernelClientRuntime};
use crate::core::app::{AppSnapshot, SessionCatalogSnapshot};
use std::sync::mpsc;

impl GatewayKernelClientRuntime {
    pub(super) fn with_updates(
        workspace_directory: String,
        updates: mpsc::Receiver<ClientUpdate>,
        conversation: GatewayConversationClient,
    ) -> Self {
        let mut snapshot = AppSnapshot::initial();
        snapshot.session_catalog = SessionCatalogSnapshot::Loading;
        Self {
            workspace_directory,
            snapshot,
            thread_activity: Vec::new(),
            startup_generation: 0,
            startup_workspace: None,
            synchronized: false,
            history_refresh_requested: false,
            history_refreshed_at: None,
            refresh: None,
            updates,
            conversation,
            started_threads: Default::default(),
            commands: None,
        }
    }
}
