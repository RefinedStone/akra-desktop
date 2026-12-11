//! Plan 40. The decision boundary has no clock, storage or provider dependency.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Task {
    pub id: String,
    pub title: String,
    pub depends_on: Vec<String>,
    pub acceptance_criteria: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Phase {
    Planning,
    Review,
    Queued,
    Running,
    Verify,
    Paused,
    Blocked,
    Uncertain,
    Stopping,
    Stopped,
    Done,
    Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Wait,
    Inspect,
    Hold(&'static str),
    Continue,
    Verify,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Activity {
    pub available: bool,
    pub terminal: bool,
    pub calls: u64,
    pub tool_at: Option<i64>,
    pub response_at: Option<i64>,
    pub pending: bool,
    pub running: bool,
    pub progress_at: Option<i64>,
    pub observed_at: i64,
    pub approval: bool,
    pub reason: Option<String>,
    pub account_match: String,
    pub room_match: Option<bool>,
    pub draft: Option<bool>,
    pub retry_at: Option<i64>,
    pub phase: String,
    pub delivery: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Missing,
    NotSent,
    DriverMissing,
    StopUnknown,
    Conflict,
    Live,
    Stopped,
    Failed,
    Complete { answer: String, exact: bool },
}

#[derive(Clone, Debug)]
pub(crate) struct Room {
    pub target: Option<crate::domain::goal_orchestration::model::ExecutionTarget>,
    pub thread_id: String,
    pub host: String,
    pub cwd: String,
    pub remote: bool,
    pub last: Option<String>,
    pub busy: bool,
    pub backend: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Sample {
    pub state: Outcome,
    pub activity: Activity,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Evidence {
    Pass,
    Fail(String),
    Pending,
    NeedsReview,
}
mod recovery;
pub(crate) use recovery::*;
mod continuation;
pub(crate) use continuation::*;
mod queue;
pub(crate) use queue::*;
