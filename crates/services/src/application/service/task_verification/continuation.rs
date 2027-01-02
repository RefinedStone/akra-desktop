pub use akra_verification::continuation::TaskVerificationContinuation;

pub(crate) fn with_verification_commit<T>(
    continuation: &dyn TaskVerificationContinuation,
    operation: impl FnOnce() -> T,
) -> Option<T> {
    let mut operation = Some(operation);
    let mut value = None;
    let admitted = continuation.with_current_commit(&mut || {
        if let Some(operation) = operation.take() {
            value = Some(operation());
        }
    });
    admitted.then_some(value).flatten()
}
