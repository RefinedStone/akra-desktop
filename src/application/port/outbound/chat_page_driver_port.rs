//! The local Desktop's delegated ChatGPT page, addressed by one request id per send (plan 37 §5.2).
//! The driver lives only on the local host connection (plan 29 reverse RPC). A request id is durable in
//! the driver: the same id never sends a second draft.

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::Deserialize;

use crate::application::port::outbound::agent_backend_port::Observation;
use crate::domain::delegation::{ChatBackendStatus, ChatSession};

/// `status` reason when no Desktop driver is registered on the local host connection.
pub(crate) const NOT_CONNECTED: &str = "desktop_not_connected";

pub(crate) struct ChatPageSubmit<'a> {
    pub request_id: &'a str,
    pub instruction: &'a str,
    pub session: &'a ChatSession,
    /// The account of the bearer token. The driver refuses to continue a chat of another account.
    pub expected_account_id: Option<&'a str>,
    /// The typed model and effort input of the driver. `None` keeps the page's current choice.
    pub model: Option<&'a str>,
    pub effort: Option<u32>,
}

/// The collected DOM result and the durable marker identifying its exact user message.
#[derive(Debug, Deserialize)]
pub(crate) struct ChatPageResult {
    pub text: String,
    #[serde(default)]
    pub marker: Option<String>,
}

pub(crate) trait ChatPageDriverPort: Send + Sync {
    /// The ChatGPT account of the bearer token, if known.
    fn account_id(&self) -> BoxFuture<'_, Option<String>>;
    /// Driver readiness and the page account comparison. Never fails: an unreachable driver is
    /// `unavailable` with a reason.
    fn status<'a>(
        &'a self,
        expected_account_id: Option<&'a str>,
    ) -> BoxFuture<'a, ChatBackendStatus>;
    fn submit<'a>(&'a self, request: ChatPageSubmit<'a>) -> BoxFuture<'a, Result<Observation>>;
    fn observe<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<Observation>>;
    /// The collected answer and its identity. Older drivers omit the marker.
    fn read_result<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<ChatPageResult>>;
    fn stop<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<()>>;
}
