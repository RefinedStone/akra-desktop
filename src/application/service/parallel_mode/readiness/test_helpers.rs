use super::*;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::service::parallel_mode::{
    remote_branch_name, try_parallel_mode_integration_branch_for_repo, try_push_remote_name,
};
use crate::domain::parallel_mode::{
    ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot, ParallelModeCapabilityState,
};

pub(crate) fn detect_git_repo_root(workspace_dir: &str) -> Option<String> {
    GitParallelModeRuntimeAdapter::new().detect_git_repo_root(workspace_dir)
}

pub(crate) fn inspect_akra_branch(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
) -> ParallelModeCapabilitySnapshot {
    let push_remote = match try_push_remote_name(repo_root) {
        Ok(push_remote) => push_remote,
        Err(detail) => {
            return ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::AkraBranch,
                ParallelModeCapabilityState::Blocked,
                detail,
                Some(
                    "repair the explicit push remote setting before enabling parallel mode"
                        .to_string(),
                ),
            );
        }
    };
    let integration_branch = match try_parallel_mode_integration_branch_for_repo(repo_root) {
        Ok(integration_branch) => integration_branch,
        Err(detail) => {
            return ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::AkraBranch,
                ParallelModeCapabilityState::Blocked,
                detail,
                Some(
                    "repair the explicit integration branch setting before enabling parallel mode"
                        .to_string(),
                ),
            );
        }
    };
    let remote_branch = remote_branch_name(push_remote.as_str(), &integration_branch);
    if runtime.command_succeeds(
        "git",
        &[
            "-C",
            repo_root,
            "ls-remote",
            "--exit-code",
            "--heads",
            push_remote.as_str(),
            &format!("refs/heads/{integration_branch}"),
        ],
    ) {
        return ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::AkraBranch,
            ParallelModeCapabilityState::Ready,
            format!("{remote_branch} is available"),
            None,
        );
    }

    ParallelModeCapabilitySnapshot::new(
        ParallelModeCapabilityKey::AkraBranch,
        ParallelModeCapabilityState::Blocked,
        format!("required remote integration branch `{remote_branch}` is unavailable"),
        Some(format!(
            "create `{integration_branch}` on remote `{push_remote}` explicitly, then fetch it before enabling parallel mode"
        )),
    )
}

pub(crate) fn inspect_push_remote(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
) -> ParallelModeCapabilitySnapshot {
    /*
    Remote absence is degraded, not blocked, because local-only inspection and
    pool supervision can still run. The distributor will later surface a harder
    delivery failure only if a commit-ready result actually needs GitHub push.
    */
    let push_remote = match try_push_remote_name(repo_root) {
        Ok(push_remote) => push_remote,
        Err(detail) => {
            return ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::PushRemote,
                ParallelModeCapabilityState::Blocked,
                detail,
                Some("repair the explicit push remote setting".to_string()),
            );
        }
    };
    let Some(push_url) = runtime.run_command(
        "git",
        &[
            "-C",
            repo_root,
            "remote",
            "get-url",
            "--push",
            push_remote.as_str(),
        ],
        None,
    ) else {
        return ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::PushRemote,
            ParallelModeCapabilityState::Degraded,
            format!("push remote `{}` is not configured", push_remote),
            Some(
                "add a push remote or keep supersession in local-only inspection mode".to_string(),
            ),
        );
    };

    let credential_detail = if let Some((host, path)) = parse_https_remote(&push_url) {
        /*
        credential fill is a local probe for the exact host/path distributor push
        will hit. It catches the common "remote exists but no noninteractive
        credential is configured" case before a network push is attempted.
        */
        let Some(credentials) = runtime.run_command_with_stdin(
            "git",
            &["credential", "fill"],
            &format!("protocol=https\nhost={host}\npath={path}\n\n"),
        ) else {
            return ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::PushRemote,
                ParallelModeCapabilityState::Degraded,
                "git credentials are not available for the push remote",
                Some(
                    "restore push credentials before relying on distributor automation".to_string(),
                ),
            );
        };
        let Some(username) = credentials.lines().find_map(|line| {
            line.strip_prefix("username=")
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        }) else {
            return ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::PushRemote,
                ParallelModeCapabilityState::Degraded,
                "push remote exists but no username was resolved",
                Some(
                    "restore repository credentials before relying on distributor automation"
                        .to_string(),
                ),
            );
        };
        Some(format!("credential user: {username}"))
    } else {
        None
    };

    if let Some(current_branch) =
        runtime.run_command("git", &["-C", repo_root, "branch", "--show-current"], None)
    {
        let refspec = format!("HEAD:refs/heads/{current_branch}");
        if runtime.command_succeeds(
            "git",
            &[
                "-C",
                repo_root,
                "push",
                "--dry-run",
                push_remote.as_str(),
                refspec.as_str(),
            ],
        ) {
            let suffix = credential_detail
                .map(|detail| format!(" / {detail}"))
                .unwrap_or_default();
            return ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::PushRemote,
                ParallelModeCapabilityState::Ready,
                format!("push dry-run succeeded for `{current_branch}`{suffix}"),
                None,
            );
        }
        return ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::PushRemote,
            ParallelModeCapabilityState::Degraded,
            format!("git push --dry-run failed for `{current_branch}` to `{push_url}`"),
            Some("repair git push credentials or remote branch permissions".to_string()),
        );
    }

    let detail = credential_detail
        .map(|detail| format!("push remote is configured ({detail})"))
        .unwrap_or_else(|| {
            format!(
                "push remote `{push_url}` is configured but no branch was available for dry-run"
            )
        });
    ParallelModeCapabilitySnapshot::new(
        ParallelModeCapabilityKey::PushRemote,
        ParallelModeCapabilityState::Ready,
        detail,
        None,
    )
}

pub(crate) fn inspect_gh_binary(
    runtime: &dyn ParallelModeRuntimePort,
) -> ParallelModeCapabilitySnapshot {
    match runtime.find_executable("gh") {
        Some(path) => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GhBinary,
            ParallelModeCapabilityState::Ready,
            format!("gh found at {}", path.display()),
            None,
        ),
        None => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GhBinary,
            ParallelModeCapabilityState::Degraded,
            "trusted gh is not installed on PATH",
            Some("install GitHub CLI in a trusted executable location".to_string()),
        ),
    }
}

pub(crate) fn inspect_gh_auth(
    runtime: &dyn ParallelModeRuntimePort,
    gh_binary: &ParallelModeCapabilitySnapshot,
    repo_root: Option<&str>,
) -> ParallelModeCapabilitySnapshot {
    if gh_binary.state != ParallelModeCapabilityState::Ready {
        /*
        Auth depends on an executable path. Returning degraded here preserves the
        dependency chain in the popup: first fix the missing command/script, then
        rerun readiness for credential status.
        */
        return ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GhAuth,
            ParallelModeCapabilityState::Degraded,
            "gh auth is unavailable until the gh binary is installed",
            Some("install gh first, then run `gh auth login`".to_string()),
        );
    }
    let auth_succeeded =
        runtime.find_executable("gh").is_some() && runtime.gh_auth_status(repo_root);
    match auth_succeeded {
        true => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GhAuth,
            ParallelModeCapabilityState::Ready,
            "GitHub automation authentication succeeded",
            None,
        ),
        false => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GhAuth,
            ParallelModeCapabilityState::Degraded,
            "GitHub automation is not authenticated for this workspace",
            Some("verify gh auth or local git GitHub credentials".to_string()),
        ),
    }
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
