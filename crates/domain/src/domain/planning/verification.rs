//! Compatibility path for independent host verification facts.
#[cfg(any(test, feature = "test-support"))]
pub use akra_verification::verification::TaskVerificationStream;
pub use akra_verification::verification::validate_time;
pub use akra_verification::verification::{
    TaskVerificationAttempt, TaskVerificationCurrentState, TaskVerificationExecutionManifest,
    TaskVerificationExecutionOutcome, TaskVerificationNotRunReason, TaskVerificationObservation,
    TaskVerificationPhase, TaskVerificationReceipt, TaskVerificationRecipe, TaskVerificationResult,
};
