//! The host supplies a scoped execution capability, never a generic shell.
use crate::domain::goal::{GoalVerificationSource, Room, Sample, Task, VerificationEvidence};
use anyhow::Result;
use serde_json::Value;

/// Admission requires durable attempt lookup, stable room identity and observable termination.
/// An adapter that cannot supply them can participate in a probe, never in dispatch.
pub(crate) trait GoalBackendPort {
    fn goal_support(&self) -> Result<()>;
}

pub(crate) trait GoalExecutorPort: GoalBackendPort {
    fn transfer(&mut self, from: &str, to: &str) -> Result<()>;
    fn room(&self, thread: &str) -> Result<Room>;
    fn submit(&mut self, thread: &str, key: &str, instruction: &str, planning: bool) -> Result<()>;
    fn sample(&self, thread: &str, key: &str, now: i64) -> Sample;
    fn stop(&mut self, thread: &str, key: &str) -> Result<()>;
}

pub(crate) struct VerifyGoalAttempt<'a> {
    pub request_id: &'a str,
    pub plan_version: u64,
    pub send_started_at: Option<i64>,
    pub expected_source: Option<&'a GoalVerificationSource>,
    pub now: i64,
}

pub(crate) trait GoalVerifierPort: Send + Sync {
    fn verify(
        &self,
        room: &Room,
        task: &Task,
        attempt: VerifyGoalAttempt<'_>,
        report: &str,
    ) -> VerificationEvidence;
    fn same_verification_source(&self, _room: &Room, _source: &GoalVerificationSource) -> bool {
        false
    }
    /// Optional snapshot of only the task's approved local artifact paths.
    fn artifact_digest(&self, _room: &Room, _task: &Task) -> Option<String> {
        None
    }
}

pub(crate) trait GoalControllerPort: Send + Sync {
    fn control(
        &self,
        executor: &mut dyn GoalExecutorPort,
        request: &Value,
        now: i64,
    ) -> Result<Value>;
    fn tick(&self, executor: &mut dyn GoalExecutorPort, now: i64) -> Result<()>;
    fn occupied(&self, manual_thread: Option<&str>) -> bool;
    fn publish(&self, params: &Value) -> Result<Value>;
}

use crate::domain::goal::Book;

#[derive(Debug)]
pub(crate) struct StaleGoalBook;

impl std::fmt::Display for StaleGoalBook {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("다른 창에서 목표가 변경됐습니다. 다시 확인하세요.")
    }
}

impl std::error::Error for StaleGoalBook {}

pub(crate) trait GoalStorePort: Send + Sync {
    fn load(&self) -> Result<Book>;
    /// Return StaleGoalBook when the journal generation changed after load.
    fn save(&self, book: &mut Book) -> Result<()>;
}

pub(crate) trait PublishGoalPort: Send + Sync {
    fn publish(
        &self,
        goal: &crate::domain::goal::Goal,
        repository: &str,
        confirmed: bool,
        selection: Option<&crate::domain::goal::PublicationSelection>,
    ) -> Result<Value>;
}
