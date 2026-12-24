//! The clock that the goal host and the delegation host share (#3930). Each host says when it looks again:
//! work on its way is observed every `OBSERVE_MS`, a stored deadline waits for its time, and everything else
//! waits for a wake-up. A lost wake-up costs `SAFETY_MS` at most.
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::AbortHandle;

pub(super) const OBSERVE_MS: i64 = 2_000;
const SAFETY_MS: i64 = 30_000;

/// How long a host can wait for `next`. `None`: only a wake-up moves the work.
pub(super) fn wait_until(next: Option<i64>, now: i64) -> Duration {
    let wait = next.unwrap_or(i64::MAX).saturating_sub(now);
    Duration::from_millis(wait.clamp(OBSERVE_MS, SAFETY_MS).unsigned_abs())
}

/// Runs `step` until the host is dropped. A step returns how long the next one can wait.
pub(super) fn run<H, F>(
    host: Weak<H>,
    wake: Arc<Notify>,
    step: impl Fn(Arc<H>) -> F + Send + 'static,
) -> AbortHandle
where
    H: Send + Sync + 'static,
    F: Future<Output = Duration> + Send,
{
    tokio::spawn(async move {
        while let Some(host) = host.upgrade() {
            let wait = step(host).await;
            let _ = tokio::time::timeout(wait, wake.notified()).await;
        }
    })
    .abort_handle()
}
