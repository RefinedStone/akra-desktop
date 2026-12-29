//! Resume observations without replaying elapsed deadlines or forgetting reply provenance.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    /// The last completely recorded room page. Never inferred from wall-clock ordering.
    pub after_message: Option<String>,
    pub saw_dot_message: bool,
    /// Replies retain only provider metadata and parsed PR numbers, never instructions.
    pub replies: Vec<PullReply>,
    /// Number of the 5/15/45-minute deadlines already observed. Catch-up consumes all due ones.
    pub deadlines_seen: u8,
    /// Timed looks in a row whose result stayed unknown. The last allowed one uses up the deadline.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unread_looks: u8,
    /// Last provider completed-turn signal consumed; a reconnect may repeat the same value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_turn: Option<i64>,
    /// The receipt already requests one nudge, but no durable message reservation may exist yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_nudge: Option<PendingNudge>,
}

fn is_zero(count: &u8) -> bool {
    *count == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingNudge {
    pub ask: String,
    /// Local clock: earliest time to attempt the reservation, not a provider timestamp.
    pub ready_at: i64,
    /// Bounded retries of a proven pre-reservation local storage refusal.
    #[serde(default)]
    pub storage_retries: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PullReply {
    pub message_id: String,
    pub reply_to: String,
    pub replied_at: i64,
    pub number: u64,
}
