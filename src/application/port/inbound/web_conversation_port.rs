//! Local clients use this port to control task-bound web conversations.

use anyhow::Result;

pub(crate) const STATUS: &str = "akra/gateway/control/status";
pub(crate) const SUBMIT: &str = "akra/web-conversation/submit";
pub(crate) const READ: &str = "akra/web-conversation/read";
pub(crate) const INTERRUPT: &str = "akra/web-conversation/interrupt";
pub(crate) const REQUEST_APPROVAL: &str = "akra/web-conversation/request-approval";

pub use crate::application::port::outbound::interactive_turn_runtime_port::{
    WebConversationApprovalRequest, WebConversationTarget, WebConversationThread,
    WebConversationTurnReceipt, WebConversationTurnRequest,
};

pub(crate) trait WebConversationPort: Send + Sync {
    fn submit(&self, request: WebConversationTurnRequest) -> Result<WebConversationTurnReceipt>;
    fn read(&self, thread_id: &str) -> Result<WebConversationThread>;
    fn interrupt(&self, thread_id: &str, turn_id: &str) -> Result<()>;
    fn request_approval(&self, request: WebConversationApprovalRequest) -> Result<()>;
}
