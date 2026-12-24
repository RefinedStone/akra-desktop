use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;

pub(crate) fn detect_git_repo_root(workspace_dir: &str) -> Option<String> {
    GitParallelModeRuntimeAdapter::new().detect_git_repo_root(workspace_dir)
}

pub(crate) fn command_succeeds<const N: usize>(program: &str, args: [&str; N]) -> bool {
    GitParallelModeRuntimeAdapter::new().command_succeeds(program, &args)
}

pub(crate) fn run_command<const N: usize>(
    program: &str,
    args: [&str; N],
    current_dir: Option<&str>,
) -> Option<String> {
    GitParallelModeRuntimeAdapter::new().run_command(program, &args, current_dir)
}
