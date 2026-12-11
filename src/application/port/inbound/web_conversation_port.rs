//! Local clients use this port to control task-bound web conversations.

use anyhow::Result;

pub use crate::application::port::outbound::interactive_turn_runtime_port::{
    WebConversationApprovalRequest, WebConversationTarget, WebConversationThread, WebConversationTurnReceipt,
    WebConversationTurnRequest,
};

pub(crate) trait WebConversationPort: Send + Sync {
    fn submit(&self, request: WebConversationTurnRequest) -> Result<WebConversationTurnReceipt>;
    fn read(&self, thread_id: &str) -> Result<WebConversationThread>;
    fn interrupt(&self, thread_id: &str, turn_id: &str) -> Result<()>;
    fn request_approval(&self, request: WebConversationApprovalRequest) -> Result<()>;
}
