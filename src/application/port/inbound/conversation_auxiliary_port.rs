//! Gateway entry to optional auxiliary inference (titles, next prompts).
use crate::domain::{issue_masking::IssueTextField, issue_secret_spans::secret_spans};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub(crate) use crate::application::port::outbound::auxiliary_model_port::{
    AuxiliaryCapabilities, AuxiliaryKind, AuxiliaryUsage,
};

pub(crate) const MAX_FRAME_BYTES: usize = 24 * 1024;
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AuxiliaryRequest {
    pub kind: AuxiliaryKind,
    pub thread_id: String,
    pub turn_id: String,
    pub user: String,
    pub assistant: Option<String>,
    #[serde(default)]
    pub check_task_evidence: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryResult {
    pub status: &'static str,
    pub candidate: Option<String>,
    pub usage: Option<AuxiliaryUsage>,
    #[serde(skip)]
    pub task_evidence: Option<AuxiliaryTaskEvidence>,
}

/// Current host verification totals for tasks linked to the trusted conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryTaskEvidence {
    pub planning_revision: i64,
    pub evidence_revision: u64,
    pub host_passed: usize,
    pub host_failed: usize,
}
impl AuxiliaryResult {
    pub(crate) fn unavailable(status: &'static str) -> Self {
        Self {
            status,
            candidate: None,
            usage: None,
            task_evidence: None,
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
        prior_users: Vec<String>,
        workspace: Option<String>,
    ) -> BoxFuture<'static, AuxiliaryResult>;

    fn evidence_matches<'a>(
        &'a self,
        workspace: &'a str,
        thread_id: &'a str,
        expected: AuxiliaryTaskEvidence,
    ) -> BoxFuture<'a, bool>;
}

pub(crate) const MAX_PRIOR_USERS: usize = 8;
const MAX_PRIOR_BYTES: usize = 4096;

/// Only previously observed, completed plain user turns may contribute.
pub(crate) fn valid_prior_users(users: &[String]) -> bool {
    users.len() <= MAX_PRIOR_USERS
        && users.iter().all(|text| safe_text(text, 4096))
        && serde_json::to_vec(users).is_ok_and(|data| data.len() <= MAX_PRIOR_BYTES)
}

pub(crate) fn unsafe_format(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}
pub(crate) fn safe_text(text: &str, limit: usize) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || text.len() > limit
        || trimmed.starts_with(['{', '['])
        || text
            .chars()
            .any(|c| unsafe_format(c) && !matches!(c, '\n' | '\r' | '\t' | '\u{200d}'))
        || !secret_spans(IssueTextField::Body, text).is_empty()
    {
        return false;
    }
    let lower = text.to_lowercase();
    // Conservative skip, not a claim of complete secret detection. No structured evidence,
    // fenced blocks, pasted tool payload, or explicitly sensitive input is accepted.
    ![
        "```",
        "~~~",
        "quotedcontext",
        "useoriginal",
        "manifestid",
        "vault",
        "bearer ",
        "password",
        "passwd",
        "api_key",
        "api key",
        "apikey",
        "secret",
        "token=",
        "token:",
        "비밀번호",
        "인증키",
        "개인정보",
        "개인 키",
        "private key",
        "credential",
        "복원 원문",
        "[removed]",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}
