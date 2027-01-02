use super::{
    ConversationRuntimeSnapshot, ConversationSnapshot, PlanningParallelProjection,
    SessionCatalogSnapshot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSnapshot {
    pub revision: u64,
    pub session_catalog: SessionCatalogSnapshot,
    pub conversation: ConversationSnapshot,
    pub conversation_runtime: ConversationRuntimeSnapshot,
    pub planning_parallel: PlanningParallelProjection,
}

impl AppSnapshot {
    pub fn initial() -> Self {
        Self {
            revision: 0,
            session_catalog: SessionCatalogSnapshot::Idle,
            conversation: ConversationSnapshot::Idle,
            conversation_runtime: ConversationRuntimeSnapshot::initial(),
            planning_parallel: PlanningParallelProjection::initial(),
        }
    }
}
