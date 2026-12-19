//! The local Desktop's delegated ChatGPT page, addressed by one request id per send (plan 37 §5.2).
//! The driver lives only on the local host connection (plan 29 reverse RPC). A request id is durable in
//! the driver: the same id never sends a second draft.

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::application::port::outbound::agent_backend_port::Observation;
use crate::domain::delegation::{ChatBackendStatus, ChatSession};

/// `status` reason when no Desktop driver is registered on the local host connection.
pub(crate) const NOT_CONNECTED: &str = "desktop_not_connected";

pub(crate) struct ChatPageSubmit<'a> {
    pub request_id: &'a str,
    /// A managed follow-up must still be directed at this exact prior user turn.
    pub previous_goal_turn: Option<&'a str>,
    pub instruction: &'a str,
    pub session: &'a ChatSession,
    /// The account of the bearer token. The driver refuses to continue a chat of another account.
    pub expected_account_id: Option<&'a str>,
    /// The registration that passed this request's account check.
    pub expected_web_host_id: Option<&'a str>,
    /// The typed model and effort input of the driver. `None` keeps the page's current choice.
    pub model: Option<&'a str>,
    pub effort: Option<u32>,
    /// The ChatGPT app to mention before sending (plan 37 C1, C2). `None` sends without an app.
    pub connector: Option<&'a ChatPageConnector>,
    /// Images the page uploads before typing (plan 37 §7.2). Empty sends text only.
    pub images: &'a [ChatPageImage],
}

/// One image of a send. The Desktop driver checks the bytes again and writes the file the page uploads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChatPageImage {
    /// `image/png`, `image/jpeg`, `image/webp` or `image/gif`.
    pub mime_type: String,
    /// Standard base64 of the image bytes.
    pub data: String,
}

/// A ChatGPT app (connector), as the page's mention picker names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatPageConnector {
    pub name: String,
    pub app_id: String,
}

/// One choice for a ChatGPT tool approval card (plan 37 B9). "Always allow" does not exist here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ApprovalDecision {
    AllowOnce,
    Deny,
}

/// `clicked` is true once a click started; a `reason` with it means the result is unknown.
#[derive(Debug, Deserialize)]
pub(crate) struct ApprovalOutcome {
    pub clicked: bool,
    pub reason: Option<String>,
}

pub(crate) struct ChatPageApproval<'a> {
    pub request_id: &'a str,
    pub card_id: &'a str,
    pub decision: ApprovalDecision,
    pub expected_account_id: Option<&'a str>,
    pub expected_web_host_id: Option<&'a str>,
    pub confirmation: Option<ChatPageApprovalConfirmation<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatPageApprovalConfirmation<'a> {
    pub app: &'a str,
    pub tool: Option<&'a str>,
    pub details: Option<&'a str>,
    pub expires_at_ms: i64,
}

/// The collected DOM result and the durable marker identifying its exact user message.
#[derive(Debug, Deserialize)]
pub(crate) struct ChatPageResult {
    pub text: String,
    #[serde(default)]
    pub marker: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatPageStatus {
    #[serde(flatten)]
    pub backend: ChatBackendStatus,
    pub retry_at: Option<i64>,
}

impl ChatPageStatus {
    pub(crate) fn unavailable(reason: &str) -> Self {
        Self {
            backend: ChatBackendStatus::unavailable(reason),
            retry_at: None,
        }
    }
}

pub(crate) trait ChatPageDriverPort: Send + Sync {
    fn web_host_id(&self) -> Option<String>;
    /// The ChatGPT account of the bearer token, if known.
    fn account_id(&self) -> BoxFuture<'_, Option<String>>;
    /// Driver readiness and the page account comparison. Never fails: an unreachable driver is
    /// `unavailable` with a reason.
    fn status<'a>(&'a self, expected_account_id: Option<&'a str>) -> BoxFuture<'a, ChatPageStatus>;
    fn submit<'a>(&'a self, request: ChatPageSubmit<'a>) -> BoxFuture<'a, Result<Observation>>;
    fn observe<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<Observation>>;
    /// The collected answer and its identity. Older drivers omit the marker.
    fn read_result<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<ChatPageResult>>;
    fn stop<'a>(&'a self, request_id: &'a str) -> BoxFuture<'a, Result<()>>;
    /// Clicks Allow once or Deny of the card the request showed last, bound to the current account.
    /// Never retried: after a failure the click is unknown.
    fn resolve_approval<'a>(
        &'a self,
        approval: ChatPageApproval<'a>,
    ) -> BoxFuture<'a, Result<ApprovalOutcome>>;
}
