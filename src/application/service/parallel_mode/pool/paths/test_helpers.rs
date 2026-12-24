use super::*;
use crate::application::service::parallel_mode::pool::paths::{
    inspect_slot_git_status_with_runtime, worktree_paths_match_with_runtime,
};
use crate::application::service::parallel_mode::pool::*;
use std::path::{Path, PathBuf};

pub(crate) fn resolve_branch_head(repo_root: &str, branch_name: &str) -> Option<String> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    resolve_branch_head_with_runtime(&runtime, repo_root, branch_name)
}

pub(crate) fn inspect_slot_git_status(
    slot_path: &Path,
) -> Result<SlotGitStatus, SlotGitStatusInspectionError> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    inspect_slot_git_status_with_runtime(&runtime, slot_path)
}

pub(crate) fn resolve_git_dir(slot_path: &Path) -> Option<PathBuf> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    resolve_git_dir_with_runtime(&runtime, slot_path)
}

pub(crate) fn worktree_paths_match(left: &Path, right: &Path) -> bool {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    worktree_paths_match_with_runtime(&runtime, left, right)
}
