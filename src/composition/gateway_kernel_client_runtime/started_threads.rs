use std::collections::BTreeMap;

use crate::core::app::{
    ConversationReadySnapshot, SessionCatalogReadySnapshot, SessionCatalogSnapshot,
};
use crate::domain::recent_sessions::{RecentSessions, SessionCatalog, SessionCatalogTier};
use crate::domain::session_summary::SessionSummary;

/// The provider can acknowledge an empty thread before it can list or read it.
/// Retain those receipts in this workspace client until its catalog lists them.
#[derive(Default)]
pub(super) struct StartedThreads(
    BTreeMap<String, (Box<ConversationReadySnapshot>, SessionSummary)>,
);

impl StartedThreads {
    pub(super) fn remember(&mut self, thread: Box<ConversationReadySnapshot>) {
        let summary = SessionSummary {
            id: thread.thread_id.clone(),
            name: Some(thread.title.clone()),
            cwd: thread.workspace_directory.clone(),
            source: "akra-kernel".into(),
            preview: String::new(),
            model_provider: String::new(),
            updated_at_epoch: chrono::Utc::now().timestamp(),
            status_type: String::new(),
            path: String::new(),
            git_branch: None,
        };
        self.0.insert(summary.id.clone(), (thread, summary));
    }

    pub(super) fn get(&self, thread_id: &str) -> Option<Box<ConversationReadySnapshot>> {
        self.0.get(thread_id).map(|(thread, _)| thread.clone())
    }

    pub(super) fn project_catalog(
        &self,
        snapshot: SessionCatalogSnapshot,
    ) -> SessionCatalogSnapshot {
        if self.0.is_empty() {
            return snapshot;
        }
        let (tier, mut sessions) = match snapshot {
            SessionCatalogSnapshot::Ready(ready) => match ready.catalog.as_ref() {
                SessionCatalog::Ready {
                    tier,
                    recent_sessions,
                } => (*tier, recent_sessions.clone()),
                SessionCatalog::Unsupported(_) | SessionCatalog::Partial(_) => {
                    return SessionCatalogSnapshot::Ready(ready);
                }
            },
            SessionCatalogSnapshot::Idle | SessionCatalogSnapshot::Loading => (
                SessionCatalogTier::ProviderBackedCatalog,
                RecentSessions {
                    items: Vec::new(),
                    warnings: Vec::new(),
                    next_cursor: None,
                },
            ),
            SessionCatalogSnapshot::Failed { .. } => return snapshot,
        };
        let catalog_ids = sessions
            .items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let missing = self
            .0
            .iter()
            .filter(|(id, _)| !catalog_ids.contains(id.as_str()))
            .map(|(_, (_, summary))| summary.clone())
            .collect::<Vec<_>>();
        sessions.items.extend(missing);
        SessionCatalogSnapshot::Ready(SessionCatalogReadySnapshot::from_catalog(
            SessionCatalog::ready(tier, sessions),
        ))
    }

    pub(super) fn forget_listed(&mut self, snapshot: &SessionCatalogSnapshot) {
        self.0.retain(|id, _| !snapshot.lists_thread(id));
    }
}
