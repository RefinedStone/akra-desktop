//! Gateway entry to optional auxiliary inference (titles, next prompts).
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub(crate) use crate::application::port::outbound::auxiliary_model_port::{
    AuxiliaryCapabilities, AuxiliaryKind, AuxiliaryUsage,
};

pub(crate) const MAX_FRAME_BYTES: usize = 24 * 1024;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AuxiliaryRequest {
    pub kind: AuxiliaryKind,
    pub thread_id: String,
    pub turn_id: String,
    pub user: String,
    pub assistant: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryResult {
    pub status: &'static str,
    pub candidate: Option<String>,
    pub usage: Option<AuxiliaryUsage>,
}
impl AuxiliaryResult {
    pub(crate) fn unavailable(status: &'static str) -> Self {
        Self {
            status,
            candidate: None,
            usage: None,
        }
    }
}

pub(crate) trait ConversationAuxiliaryPort: Send + Sync {
    fn capabilities(&self) -> AuxiliaryCapabilities;
    fn usage_snapshot(&self) -> Option<serde_json::Value>;
    /// Rejected at the connection boundary before any provider work.
    fn skipped(&self, kind: AuxiliaryKind, status: &'static str) -> AuxiliaryResult;
    /// The receipt is created at admission; dropping the future still records the request.
    fn generate_detached(
        self: Arc<Self>,
        request: AuxiliaryRequest,
    ) -> BoxFuture<'static, AuxiliaryResult>;
}
