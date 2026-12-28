//! Filesystem enumeration and the job-owned persistent index are one outbound boundary.
use crate::domain::storage_analysis::*;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

pub trait StorageAnalysisPort: Send + Sync {
    fn live_children(&self, _query: &StorageLiveQuery) -> Result<StorageLivePage> {
        Err(anyhow::anyhow!("storage_live_unavailable"))
    }
    fn prioritize(&self, _job_id: &str, _node_id: &str) -> Result<StoragePriorityResult> {
        Err(anyhow::anyhow!("storage_live_unavailable"))
    }
    fn list_volumes(&self) -> Result<Vec<StorageVolume>>;
    fn scan(
        &self,
        request: &ScanRequest,
        cancelled: &AtomicBool,
        progress: &(dyn Fn(ScanProgress) + Sync),
    ) -> Result<StorageSnapshot>;
    fn snapshot(&self, snapshot_id: &str) -> Result<StorageSnapshot>;
    fn get_node(
        &self,
        snapshot_id: &str,
        node_id: &str,
        scope_root_id: Option<&str>,
    ) -> Result<StorageNode>;
    fn list_children(&self, query: &StorageQuery) -> Result<StoragePage<StorageNode>>;
    fn list_files(&self, query: &StorageQuery) -> Result<StoragePage<StorageNode>>;
    fn find_hotspots(
        &self,
        query: &StorageQuery,
        thresholds: &HotspotThresholds,
    ) -> Result<StoragePage<StorageHotspot>>;
    fn cleanup_candidates(&self, _snapshot_id: &str, _limit: usize) -> Result<StorageCleanup> {
        Err(anyhow::anyhow!("storage_cleanup_unavailable"))
    }
    fn ancestors(
        &self,
        snapshot_id: &str,
        node_id: &str,
        scope_root_id: Option<&str>,
    ) -> Result<Vec<StorageNode>>;
    fn is_descendant(&self, snapshot_id: &str, node_id: &str, root_id: &str) -> Result<bool>;
    fn reveal_path(&self, snapshot_id: &str, node_id: &str) -> Result<PathBuf>;
    fn cleanup(&self, snapshot_id: &str) -> Result<()>;
}
