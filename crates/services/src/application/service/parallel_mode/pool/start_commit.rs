use crate::application::port::outbound::github_automation_port::GithubAutomationPort;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::service::parallel_mode::FreshPoolIntegrationTargetProof;
use crate::application::service::parallel_mode::readiness::{
    command_succeeds_with_runtime, run_command_with_runtime,
};

/// Fence a specific observed HEAD to its explicit start independently from the
/// full source range. The callers still verify that exact HEAD in their Git CAS.
pub(in crate::application::service::parallel_mode) fn ensure_start_ancestor(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
    start: Option<&str>,
    head: &str,
) -> Result<(), String> {
    if start.is_some_and(|start| {
        !command_succeeds_with_runtime(
            runtime,
            "git",
            ["-C", repo_root, "merge-base", "--is-ancestor", start, head],
        )
    }) {
        return Err("parallel worker HEAD is not descended from its explicit start commit".into());
    }
    Ok(())
}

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

/// Freeze the full source range before any slot mutation. A single merge-base
/// is required by the existing linear delivery contract.
pub(in crate::application::service::parallel_mode) fn freeze_start_source_base(
    runtime: &dyn ParallelModeRuntimePort,
    target: &FreshPoolIntegrationTargetProof,
    start_sha: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(start_sha) = start_sha else {
        return Ok(None);
    };
    let base = run_command_with_runtime(
        runtime,
        "git",
        [
            "-C",
            &target.repo_root,
            "merge-base",
            "--all",
            start_sha,
            &target.commit_sha,
        ],
        None,
    )
    .filter(|base| !base.is_empty() && validate_start_commit_sha(Some(base)).is_ok());
    base.map(Some).ok_or_else(|| {
        format!("start commit `{start_sha}` has no unique merge-base with the frozen integration target; integration fallback is not allowed")
    })
}
