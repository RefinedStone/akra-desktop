//! Provider-neutral effect boundaries for the Plan 40 coordinator.

use anyhow::Result;
use futures_util::future::BoxFuture;

use crate::domain::goal_orchestration::model::{
    ExecutionBinding, ExecutionObservation, IntentKind, TaskVerification,
};

/// Only the owner of the committed dispatch claim may submit this request.
pub struct GoalDispatch<'a> {
    pub binding: &'a ExecutionBinding,
    pub claim_revision: u64,
    pub kind: IntentKind,
    pub instruction: &'a str,
}

pub trait GoalExecutionPort: Send + Sync {
    /// Repeating a request key must reconcile the prior send. Conflicting input is rejected.
    /// A transport response does not settle delivery. Reconcile it through the observation port.
    fn submit<'a>(&'a self, request: GoalDispatch<'a>) -> BoxFuture<'a, Result<()>>;
    /// A successful stop request still needs a matching observation to confirm termination.
    fn stop<'a>(&'a self, binding: &'a ExecutionBinding) -> BoxFuture<'a, Result<()>>;
}

pub trait GoalObservationPort: Send + Sync {
    /// Reading an unknown request or a lost channel must not send anything.
    fn observe<'a>(
        &'a self,
        binding: &'a ExecutionBinding,
    ) -> BoxFuture<'a, Result<ExecutionObservation>>;
}

pub trait GoalVerificationPort: Send + Sync {
    /// Return evidence for the requested attempt. Model output alone cannot pass verification.
    fn verify<'a>(
        &'a self,
        binding: &'a ExecutionBinding,
    ) -> BoxFuture<'a, Result<TaskVerification>>;
}

#[cfg(test)]
mod tests;
