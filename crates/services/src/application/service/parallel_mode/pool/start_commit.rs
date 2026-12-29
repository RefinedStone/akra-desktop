use crate::application::port::outbound::github_automation_port::GithubAutomationPort;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::service::parallel_mode::FreshPoolIntegrationTargetProof;
use crate::application::service::parallel_mode::readiness::run_command_with_runtime;

pub(in crate::application::service::parallel_mode) fn validate_start_commit_sha(
    commit_sha: Option<&str>,
) -> Result<(), String> {
    if commit_sha.is_some_and(|sha| {
        !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Err("start commit must be a full 40- or 64-character hexadecimal SHA; integration fallback is not allowed".into());
    }
    Ok(())
}

pub(in crate::application::service::parallel_mode) fn fetch_start_commit(
    github: &dyn GithubAutomationPort,
    runtime: &dyn ParallelModeRuntimePort,
    target: &FreshPoolIntegrationTargetProof,
    requested: Option<&str>,
) -> Result<Option<String>, String> {
    validate_start_commit_sha(requested)?;
    let Some(requested) = requested else {
        return Ok(None);
    };
    let sha = requested.to_ascii_lowercase();
    let fetched = github.fetch_commit_for_delivery_target(
        &target.repo_root, &target.push_remote, &target.credential_redacted_push_url, &sha,
    ).map_err(|error| format!("start commit `{sha}` could not be fetched: {error}; integration fallback is not allowed"))?;
    let commit_ref = format!("{sha}^{{commit}}");
    let resolved = run_command_with_runtime(
        runtime,
        "git",
        [
            "-C",
            &target.repo_root,
            "rev-parse",
            "--verify",
            &commit_ref,
        ],
        None,
    );
    if fetched != sha || resolved.as_deref() != Some(sha.as_str()) {
        return Err(format!(
            "start commit `{sha}` is unavailable or is not the exact fetched commit; integration fallback is not allowed"
        ));
    }
    Ok(Some(sha))
}
