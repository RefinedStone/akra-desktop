//! 위임 호스트의 입구이다 (#3930). Gateway 가 장부를 바꾼 뒤 알리고, 유휴 종료 전에 남은 일을 묻는다.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::application::port::outbound::delegation_store_port::DelegationStorePort;

pub trait DelegationHostPort: Send + Sync {
    /// Moves the jobs of this ledger from now on. Does nothing for a ledger that it already moves.
    /// Call it inside the async runtime.
    fn track(
        self: Arc<Self>,
        runtime: PathBuf,
        store: Arc<dyn DelegationStorePort>,
        workspace: String,
    );
    /// A request changed the ledger: look at once. A lost call costs one safety period.
    fn wake(&self, runtime: &Path);
    /// Read-only lifetime guard. A ledger that cannot be read is not evidence of idleness.
    fn has_pending_work(&self) -> bool;
}
