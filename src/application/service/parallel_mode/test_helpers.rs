use super::*;

pub(crate) fn try_parallel_mode_integration_branch_for_repo(
    repo_root: &str,
) -> Result<String, String> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    try_parallel_mode_integration_branch_for_repo_with_runtime(&runtime, repo_root)
}

pub(crate) fn try_push_remote_name(repo_root: &str) -> Result<String, String> {
    let runtime =
        crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter::new();
    try_push_remote_name_with_runtime(&runtime, repo_root)
}

pub(crate) fn local_branch_ref(branch_name: &str) -> String {
    format!("refs/heads/{branch_name}")
}
