#[cfg(test)]
use super::{
    remote_branch_name, try_parallel_mode_integration_branch_for_repo, try_push_remote_name,
};
#[cfg(test)]
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::application::service::planning::{
    PlanningApplicationProjection, PlanningRuntimeProjection, PlanningRuntimeWorkspaceStatus,
};
use crate::domain::parallel_mode::{
    ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot, ParallelModeCapabilityState,
};

/*
readiness의 첫 단계는 현재 workspace가 git repository 안에 있는지 찾는 것이다. 병렬 모드는 git
worktree와 branch를 강하게 전제하므로, repo root가 없으면 나머지 capability는 모두 prerequisite
blocked 상태가 된다.
*/
pub(super) fn detect_git_repo_root_with_runtime(
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
) -> Option<String> {
    runtime.detect_git_repo_root(workspace_dir)
}

#[cfg(test)]
pub(super) fn detect_git_repo_root(workspace_dir: &str) -> Option<String> {
    GitParallelModeRuntimeAdapter::new().detect_git_repo_root(workspace_dir)
}

/*
git worktree capability는 이 repository가 `git worktree list --porcelain`을 실행할 수 있는지
확인한다. pool slot은 모두 git worktree로 만들어지므로, 이 명령이 실패하면
slot provision/reconcile/inspection 전체가 신뢰할 수 없다.
*/
pub(super) fn inspect_git_worktree(
    runtime: &dyn ParallelModeRuntimePort,
    repo_root: &str,
) -> ParallelModeCapabilitySnapshot {
    match runtime.run_command(
        "git",
        &["-C", repo_root, "worktree", "list", "--porcelain"],
        None,
    ) {
        Some(_) => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GitWorktree,
            ParallelModeCapabilityState::Ready,
            "git worktree support is available",
            None,
        ),
        None => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::GitWorktree,
            ParallelModeCapabilityState::Blocked,
            "git worktree commands are unavailable in this repository",
            Some("upgrade git or repair the repository worktree metadata".to_string()),
        ),
    }
}

/*
The following remote/GitHub probes are retained only as deterministic service-level test fixtures.
Production readiness authority is `GithubAutomationAdapter::inspect_readiness`; source-repository
credential helpers, dry-run pushes, and legacy gh probes must not be compiled into this service path.

akra branch capability는 pool baseline이 될 표준 integration branch가 configured push remote에
실제로 존재하는지 확인한다. 로컬 remote-tracking ref는 stale할 수 있으므로 readiness는
`ls-remote`를 사용한다. Akra는 현재 HEAD에서 integration branch를 암묵적으로 만들거나 push하지
않으며, 원격 branch가 없으면 운영자가 명시적으로 준비할 때까지 병렬 모드를 막는다.
*/
#[cfg(test)]
pub(super) fn inspect_akra_branch(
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

/*
push remote capability는 distributor가 source branch와 integration branch를 원격에 push할 수
있는지를 미리 진단한다. HTTPS credential fill은 빠른 로컬 credential probe로 사용하고, 현재
branch가 있으면 기본적으로 `git push --dry-run`까지 실행해 SSH/HTTPS/로컬 remote 모두 같은
git push 경로로 확인한다. degraded는 병렬 모드 자체를 완전히 막지는 않지만, delivery 자동화가
나중에 blocked될 수 있음을 supervisor에 보여 준다.
*/
#[cfg(test)]
pub(super) fn inspect_push_remote(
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

/*
이 legacy readiness 경로는 trusted `gh` CLI 존재만 확인한다. production GitHub delivery의 embedded
helper capability는 `GithubAutomationAdapter`가 별도로 판정하며, repository script를 실행 경로로
사용하지 않는다.
*/
#[cfg(test)]
pub(super) fn inspect_gh_binary(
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

/*
GitHub auth capability는 실제로 PR 생성/조회/close 같은 GitHub API 작업을 할 수 있는지 확인한다.
trusted `gh`가 있으면 `gh auth status`를 사용한다.
binary capability가 ready가 아니면 auth도 degraded로 두어 원인 체인이 화면에 드러나게 한다.
*/
#[cfg(test)]
pub(super) fn inspect_gh_auth(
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
/*
planning capability는 병렬 mode가 배정할 queue와 official completion ledger를 신뢰할 수 있는지
확인한다. workspace가 없거나 invalid면 blocked이고, ready 상태에서는 task가 있든 없든 병렬
모드의 나머지 capability 판단을 계속할 수 있다.
*/
pub(super) fn inspect_planning(
    runtime_projection: &PlanningRuntimeProjection,
) -> ParallelModeCapabilitySnapshot {
    inspect_planning_projection(&PlanningApplicationProjection::from_runtime_projection(
        runtime_projection,
    ))
}

/*
planning application projection은 admin/TUI/CLI가 공유하는 read model이다. parallel readiness가
이 projection을 받을 수 있으면 inbound adapter가 runtime projection 내부를 다시 읽지 않아도 된다.
*/
pub(super) fn inspect_planning_projection(
    projection: &PlanningApplicationProjection,
) -> ParallelModeCapabilitySnapshot {
    if !projection.workspace_present {
        /*
        workspace_present is checked before workspace_status because an absent
        planning tree cannot offer repair-specific validation detail. The next
        action should point to initialization, not generic planning repair.
        */
        return ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Blocked,
            "planning workspace is not initialized",
            Some(
                "run `akra doctor <workspace>` to inspect the workspace; initialize planning before enabling parallel mode"
                    .to_string(),
            ),
        );
    }
    match projection.workspace_status {
        PlanningRuntimeWorkspaceStatus::Uninitialized => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Blocked,
            "planning workspace is not initialized",
            Some(
                "run `akra doctor <workspace>` to inspect the workspace; initialize planning before enabling parallel mode"
                    .to_string(),
            ),
        ),
        PlanningRuntimeWorkspaceStatus::Invalid => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Blocked,
            projection
                .status_detail
                .as_deref()
                .unwrap_or("planning validation failed"),
            Some("repair planning state before enabling parallel mode".to_string()),
        ),
        PlanningRuntimeWorkspaceStatus::ReadyNoTask => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Ready,
            projection
                .queue_summary
                .as_deref()
                .unwrap_or("planning workspace is ready with no queue head"),
            None,
        ),
        PlanningRuntimeWorkspaceStatus::ReadyWithTask => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::Planning,
            ParallelModeCapabilityState::Ready,
            projection
                .queue_summary
                .as_deref()
                .unwrap_or("planning workspace is ready"),
            None,
        ),
    }
}

/*
authority store capability는 planning 문서 mirror와 repo-scoped shadow store가 동기화되어 있는지
확인한다. 병렬 agent는 slot worktree에서 작업하지만 planning authority는 canonical repo root
기준으로 session/queue/lease projection을 읽으므로, shadow store parity가 깨지면 supervisor와
distributor가 다른 현실을 볼 수 있다.

git repository와 planning capability가 ready가 아니면 이 검사를 미루고 prerequisite blocked를
반환한다. 선행 조건이 없을 때 store parity 실패처럼 보이는 가짜 오류를 줄이기 위해서다.
*/
pub(super) fn inspect_authority_store(
    planning_authority: &dyn PlanningAuthorityPort,
    workspace_dir: &str,
    git_repository: &ParallelModeCapabilitySnapshot,
    planning: &ParallelModeCapabilitySnapshot,
) -> ParallelModeCapabilitySnapshot {
    if git_repository.state != ParallelModeCapabilityState::Ready {
        /*
        Authority store inspection needs a stable repository root. Without git,
        calling into the planning authority would produce misleading store errors
        that are really repository-location failures.
        */
        return blocked_prerequisite_capability(
            ParallelModeCapabilityKey::AuthorityStore,
            "waiting for git repository detection",
            "enter a git repository first",
        );
    }
    if planning.state != ParallelModeCapabilityState::Ready {
        /*
        Store parity only matters after planning files are usable. When planning is
        invalid or missing, the more useful recovery path is to repair planning
        first and let the authority mirror bootstrap/resync afterward.
        */
        return blocked_prerequisite_capability(
            ParallelModeCapabilityKey::AuthorityStore,
            "waiting for planning readiness",
            "repair or initialize planning before inspecting authority parity",
        );
    }
    match planning_authority.inspect_shadow_store(workspace_dir) {
        Ok(inspection) => {
            let canonical_root = inspection.location.canonical_repo_root;
            let document_count = inspection.mirrored_document_count;
            /*
            Bootstrapped, in-sync, and resynced are all Ready because the adapter
            has produced a coherent shadow store by the time inspection returns.
            Resynced keeps a sample parity issue only as operator context.
            */
            let detail = match inspection.sync_state {
                crate::domain::planning::PlanningAuthorityShadowStoreSyncState::Bootstrapped => {
                    format!(
                        "shadow store bootstrapped from {document_count} mirrored documents / canonical root: {canonical_root}"
                    )
                }
                crate::domain::planning::PlanningAuthorityShadowStoreSyncState::InSync => {
                    format!(
                        "shadow store in sync across {document_count} mirrored documents / canonical root: {canonical_root}"
                    )
                }
                crate::domain::planning::PlanningAuthorityShadowStoreSyncState::Resynced => {
                    let sample = inspection
                        .parity_issue_examples
                        .first()
                        .map(|example| format!(" / sample: {example}"))
                        .unwrap_or_default();
                    format!(
                        "shadow store resynced {} parity issue(s) across {document_count} mirrored documents / canonical root: {canonical_root}{sample}",
                        inspection.parity_issue_count,
                    )
                }
            };
            ParallelModeCapabilitySnapshot::new(
                ParallelModeCapabilityKey::AuthorityStore,
                ParallelModeCapabilityState::Ready,
                detail,
                None,
            )
        }
        Err(error) => ParallelModeCapabilitySnapshot::new(
            ParallelModeCapabilityKey::AuthorityStore,
            ParallelModeCapabilityState::Degraded,
            format!("shadow store inspection failed: {error}"),
            Some("inspect the repo-scoped authority store and rerun readiness".to_string()),
        ),
    }
}

/*
prerequisite blocked capability는 어떤 capability가 자기 검사를 할 수 없을 때 쓰는 공통 helper다.
예를 들어 git repo root가 없으면 worktree, push remote, authority store는 각자 실패를 추측하지
않고 "git repository detection을 기다림"이라고 표시한다.
*/
pub(super) fn blocked_prerequisite_capability(
    key: ParallelModeCapabilityKey,
    detail: &str,
    next_action: &str,
) -> ParallelModeCapabilitySnapshot {
    ParallelModeCapabilitySnapshot::new(
        key,
        ParallelModeCapabilityState::Blocked,
        detail,
        Some(next_action.to_string()),
    )
}

/*
credential fill에는 protocol, host, path를 분리해 넘겨야 하므로 HTTPS remote URL을 간단히
파싱한다. SSH remote는 credential helper가 아니라 `git push --dry-run`으로 검증한다.
*/
#[cfg(test)]
pub(super) fn parse_https_remote(push_url: &str) -> Option<(String, String)> {
    let stripped = push_url.trim().strip_prefix("https://")?;
    let mut parts = stripped.splitn(2, '/');
    let host = parts.next()?.trim();
    let path = parts.next()?.trim();
    /*
    The path intentionally keeps the full owner/repo suffix, including `.git` if
    present, because `git credential fill` keys credentials by host plus path.
    */
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some((host.to_string(), path.to_string()))
}

/*
readiness와 pool helper의 low-level command 실행은 interactive prompt를 꺼야 한다.
`GIT_TERMINAL_PROMPT=0`, null stderr/stdout 정책을 통해 capability check가 사용자 입력을 기다리며
TUI를 멈추지 않게 한다. 값이 필요한 경우에는 `run_command`, 성공 여부만 필요한 경우에는 이
함수를 사용한다.
*/
pub(super) fn command_succeeds_with_runtime<const N: usize>(
    runtime: &dyn ParallelModeRuntimePort,
    program: &str,
    args: [&str; N],
) -> bool {
    runtime.command_succeeds(program, &args)
}

/*
run_command는 readiness와 git helper가 짧은 stdout 값을 얻을 때 쓰는 공통 wrapper다. 명령이
실패하거나 stdout이 비어 있으면 None을 반환해 호출자가 capability degraded/blocked를 명시적으로
선택하게 한다. stderr는 숨겨 capability 화면에 raw command noise가 섞이지 않게 한다.
*/
pub(super) fn run_command_with_runtime<const N: usize>(
    runtime: &dyn ParallelModeRuntimePort,
    program: &str,
    args: [&str; N],
    current_dir: Option<&str>,
) -> Option<String> {
    runtime.run_command(program, &args, current_dir)
}

#[cfg(test)]
pub(super) fn command_succeeds<const N: usize>(program: &str, args: [&str; N]) -> bool {
    GitParallelModeRuntimeAdapter::new().command_succeeds(program, &args)
}

#[cfg(test)]
pub(super) fn run_command<const N: usize>(
    program: &str,
    args: [&str; N],
    current_dir: Option<&str>,
) -> Option<String> {
    GitParallelModeRuntimeAdapter::new().run_command(program, &args, current_dir)
}
