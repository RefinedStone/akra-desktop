//! The local Desktop's delegated ChatGPT page, addressed by one request id per send (plan 37 §5.2).
//! The driver lives only on the local host connection (plan 29 reverse RPC). A request id is durable in
//! the driver: the same id never sends a second draft.

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::application::port::outbound::agent_backend_port::Observation;
use crate::domain::delegation::{ChatBackendStatus, ChatSession};

/// `status` reason when no Desktop driver is registered on the local host connection.
pub const NOT_CONNECTED: &str = "desktop_not_connected";

pub struct ChatPageSubmit<'a> {
    pub request_id: &'a str,
    /// A managed follow-up must still be directed at this exact prior user turn.
    pub previous_goal_turn: Option<&'a str>,
    pub instruction: &'a str,
    pub session: &'a ChatSession,
    /// The account of the bearer token. The driver refuses to continue a chat of another account.
    pub expected_account_id: Option<&'a str>,
    /// The registration that passed this request's account check.
    pub expected_web_host_id: Option<&'a str>,
    /// Binds this turn to its scope: afterwards only `stop_bound` can stop it (#3787).
    pub stop_scope: Option<&'a ChatPageStopScope>,
    /// The typed model and effort input of the driver. `None` keeps the page's current choice.
    pub model: Option<&'a str>,
    pub effort: Option<u32>,
    /// The ChatGPT app to mention before sending (plan 37 C1, C2). `None` sends without an app.
    pub connector: Option<&'a ChatPageConnector>,
    /// Images the page uploads before typing (plan 37 §7.2). Empty sends text only.
    pub images: &'a [ChatPageImage],
}

/// The one turn that a bound stop may reach. The Web Host proves each part again in the task that clicks (#3787).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPageStopScope {
    version: u8,
    web_host_id: String,
    account_fingerprint: String,
    thread_id: String,
    turn_id: String,
}

impl ChatPageStopScope {
    /// `None` when an ID has a form that the driver refuses. The turn is then sent without a scope.
    pub fn new(
        web_host_id: &str,
        account_fingerprint: &str,
        thread_id: &str,
        turn_id: &str,
    ) -> Option<Self> {
        [web_host_id, thread_id, turn_id]
            .into_iter()
            .all(is_stop_scope_id)
            .then(|| Self {
                version: 1,
                web_host_id: web_host_id.to_owned(),
                account_fingerprint: account_fingerprint.to_owned(),
                thread_id: thread_id.to_owned(),
                turn_id: turn_id.to_owned(),
            })
    }

    pub fn web_host_id(&self) -> &str {
        &self.web_host_id
    }

    pub fn account_fingerprint(&self) -> &str {
        &self.account_fingerprint
    }

    pub fn turn_id(&self) -> &str {
        &self.turn_id
    }
}

pub fn is_stop_scope_id(id: &str) -> bool {
    (1..=256).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// What a bound stop did. Only `Stopped` confirms the end of the turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatPageStopState {
    Stopped,
    /// The open approval prompt ended. The page still shows the card.
    ApprovalCancelled,
    /// The click was possible, but its result is unknown.
    Unconfirmed,
    /// An earlier request used the one stop of this turn.
    Replayed,
    // The remaining states changed nothing on the page.
    Stale,
    Expired,
    Denied,
    Unsupported,
}

#[derive(Debug, Deserialize)]
pub struct ChatPageStopReceipt {
    pub state: ChatPageStopState,
}

/// One image of a send. The Desktop driver checks the bytes again and writes the file the page uploads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatPageImage {
    /// `image/png`, `image/jpeg`, `image/webp` or `image/gif`.
    pub mime_type: String,
    /// Standard base64 of the image bytes.
    pub data: String,
}

/// A ChatGPT app (connector), as the page's mention picker names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPageConnector {
    pub name: String,
    pub app_id: String,
}

/// One choice for a ChatGPT tool approval card (plan 37 B9). "Always allow" does not exist here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    AllowOnce,
    Deny,
}

/// `clicked` is true once a click started; a `reason` with it means the result is unknown.
#[derive(Debug, Deserialize)]
pub struct ApprovalOutcome {
    pub clicked: bool,
    pub reason: Option<String>,
}

pub struct ChatPageApproval<'a> {
    pub request_id: &'a str,
    pub card_id: &'a str,
    pub decision: ApprovalDecision,
    pub expected_account_id: Option<&'a str>,
    pub expected_web_host_id: Option<&'a str>,
    pub confirmation: Option<ChatPageApprovalConfirmation<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPageApprovalConfirmation<'a> {
    pub app: &'a str,
    pub tool: Option<&'a str>,
    pub details: Option<&'a str>,
    pub expires_at_ms: i64,
}

/// The collected DOM result and the durable marker identifying its exact user message.
#[derive(Debug, Deserialize)]
pub struct ChatPageResult {
    pub text: String,
    #[serde(default)]
    pub marker: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPageStatus {
    #[serde(flatten)]
    pub backend: ChatBackendStatus,
    pub retry_at: Option<i64>,
}

impl ChatPageStatus {
    pub fn unavailable(reason: &str) -> Self {
        Self {
            backend: ChatBackendStatus::unavailable(reason),
            retry_at: None,
        }
    }
}

pub trait ChatPageDriverPort: Send + Sync {
    fn web_host_id(&self) -> Option<String>;
    /// The lasting identity of the Web Host profile. `None`: this host cannot bind a stop to one turn.
    fn stop_host_id(&self) -> Option<String> {
        None
    }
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
    /// Stops the turn of this scope only. A repeat is safe: the driver clicks at most once for a turn.
    fn stop_bound<'a>(
        &'a self,
        scope: &'a ChatPageStopScope,
        account_id: &'a str,
    ) -> BoxFuture<'a, Result<ChatPageStopState>>;
    /// Clicks Allow once or Deny of the card the request showed last, bound to the current account.
    /// Never retried: after a failure the click is unknown.
    fn resolve_approval<'a>(
        &'a self,
        approval: ChatPageApproval<'a>,
    ) -> BoxFuture<'a, Result<ApprovalOutcome>>;
}
