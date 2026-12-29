// Path reference를 받아 caller가 String 변환 없이 workspace/slot path를 넘기게 한다.
use std::path::Path;

use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;

// UTC timestamp는 parallel mode record들이 서로 다른 process에서 생성되어도 비교 가능한 시간 언어이다.
use chrono::Utc;

// slot reset helper는 unstarted branch discard 전에 worktree를 akra baseline으로 되돌린다.
use super::pool::{
    PoolMutationLock, delete_cleaned_slot_branch_if_unchanged,
    inspect_slot_git_status_with_runtime, reset_slot_worktree_to_ref,
};
use super::readiness::run_command_with_runtime;

/*
directory creation은 pool root, lease root, slot parent처럼 여러 모듈에서 반복되는
작은 filesystem boundary이다. 이미 존재하면 성공으로 보고, 없으면 `create_dir_all`로 부모까지
만든다. 호출자는 이 함수를 통해 "디렉터리 보장"이라는 의도를 드러내고, 실패는 각 문맥에
맞는 메시지로 감싼다.
*/
// 이 helper는 "directory가 있으면 계속, 없으면 생성"이라는 pool setup의 공통 intent를 표현한다.
pub fn ensure_directory_exists(
    runtime: &dyn ParallelModeRuntimePort,
    path: &Path,
) -> std::io::Result<()> {
    runtime.ensure_directory_exists(path)
}

/*
current_timestamp는 lease/session/queue record의 공통 시간 포맷이다. RFC3339 UTC를
사용하면 문자열 정렬과 사람이 읽는 표시가 모두 안정적이고, 다른 모듈이 별도의 시간 포맷을
만들지 않아도 된다.
*/
// 이 함수는 parallel mode record들이 공유하는 timestamp serialization을 한곳에 고정한다.
pub fn current_timestamp() -> String {
    /*
    timestamp는 session detail history, distributor queue record, lease transition이 서로
    같은 시간 언어로 정렬되도록 하는 작은 contract이다. local timezone을 쓰지 않고 UTC RFC3339를
    쓰면 hidden worker, TUI, recovery process가 다른 환경에서 실행되어도 비교 가능한 문자열을
    공유한다.
    */
    // UTC now를 RFC3339 string으로 직렬화해 DB/store/log에 같은 형태로 저장한다.
    Utc::now().to_rfc3339()
}

/*
current_branch_name은 slot worktree와 integration worktree가 기대 branch에 있는지
확인하는 공통 git query이다. lease running 전이, cleanup pending 전이, distributor readiness
검사가 모두 이 함수를 통해 branch drift를 감지한다.
*/
// 이 함수는 worktree의 현재 git branch name을 조회해 lifecycle guard가 branch drift를 판단하게 한다.
pub(crate) fn current_branch_name(
    runtime: &dyn ParallelModeRuntimePort,
    worktree_path: &Path,
) -> Option<String> {
    /*
    `rev-parse --abbrev-ref HEAD`는 detached HEAD에서 `HEAD`를 돌려줄 수 있다. caller는
    이 값을 그대로 branch 이름처럼 믿지 않고, detached baseline인지 agent branch인지 각 문맥에서
    다시 판정해야 한다. 여기서는 git query를 표준화하고 실패를 `None`으로 접어 readiness와
    lifecycle guard가 같은 방식으로 branch unknown 상태를 처리하게 한다.
    */
    // command runner는 argv에 &str을 받으므로 Path display 값을 String으로 보관해 수명을 맞춘다.
    let worktree_path_string = worktree_path.display().to_string();
    run_command_with_runtime(
        runtime,
        "git",
        [
            "-C",
            worktree_path_string.as_str(),
            "rev-parse",
            "--abbrev-ref",
            "HEAD",
        ],
        None,
    )
}

/// Integration worktrees are detached, whereas a failed Git query is unknown.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum IntegrationWorktreeHead {
    Detached,
    Attached(String),
    Unknown,
}

fn classify_integration_worktree_head(branch: Option<&str>) -> IntegrationWorktreeHead {
    match branch {
        Some("HEAD") => IntegrationWorktreeHead::Detached,
        Some(branch) => IntegrationWorktreeHead::Attached(branch.to_string()),
        None => IntegrationWorktreeHead::Unknown,
    }
}

pub(crate) fn integration_worktree_head(
    runtime: &dyn ParallelModeRuntimePort,
    worktree_path: &Path,
) -> IntegrationWorktreeHead {
    classify_integration_worktree_head(current_branch_name(runtime, worktree_path).as_deref())
}

/*
unstarted slot branch discard는 lease 저장 실패나 stream startup failure처럼 agent가
아직 Running에 들어가기 전의 rollback 경로이다. 먼저 slot worktree를 baseline으로 되돌리고,
그 다음 repo에서 agent branch를 삭제한다. 실행 중 작업에 쓰는 cleanup과 달리, 여기서는
"결과가 없는 시작 실패"를 pool 오염 없이 되돌리는 것이 목적이다.
*/
// 이 rollback helper는 agent가 작업을 시작하기 전에 만들어진 slot branch만 폐기한다.
pub(in crate::application::service::parallel_mode) fn discard_unstarted_slot_branch(
    runtime: &dyn ParallelModeRuntimePort,
    // repo_root는 branch delete command를 실행할 canonical repository root이다.
    repo_root: &str,
    // slot_path는 reset 대상 worktree이다. branch 삭제 전에 먼저 baseline으로 되돌린다.
    slot_path: &Path,
    // branch_name은 unstarted agent branch 이름이다. Running 이후 branch를 넘기면 안 된다.
    branch_name: &str,
    // Never adopt a later ref tip as ours merely because it is clean.
    expected_start_oid: &str,
    // expected_baseline_oid는 caller가 exact remote transport로 동결한 reset 대상이다.
    expected_baseline_oid: &str,
    mutation_lock: &PoolMutationLock,
) -> bool {
    /*
    이 rollback은 "lease를 만들려 했지만 agent가 아직 작업을 시작하지 못한" 짧은 실패
    창에만 쓰인다. Running 이후의 cleanup은 official completion/distributor가 담당하고, 여기서
    그 branch를 삭제하면 실제 산출물을 잃을 수 있다. 그래서 이름도 discard_unstarted로 제한해
    호출자가 lifecycle 전제를 의식하게 한다.
    */
    if slot_path
        .parent()
        .is_none_or(|pool_root| mutation_lock.verify_pool_root(pool_root).is_err())
    {
        return false;
    }
    let Some(source_oid) = run_command_with_runtime(
        runtime,
        "git",
        [
            "-C",
            repo_root,
            "rev-parse",
            &format!("{branch_name}^{{commit}}"),
        ],
        None,
    ) else {
        return false;
    };
    if source_oid != expected_start_oid {
        return false;
    }
    let slot_path_string = slot_path.display().to_string();
    inspect_slot_git_status_with_runtime(runtime, slot_path)
        .is_ok_and(|status| status.is_clean_baseline())
        && current_branch_name(runtime, slot_path).as_deref() == Some(branch_name)
        && run_command_with_runtime(
            runtime,
            "git",
            ["-C", slot_path_string.as_str(), "rev-parse", "HEAD"],
            None,
        )
        .as_deref()
            == Some(source_oid.as_str())
        && reset_slot_worktree_to_ref(runtime, slot_path, expected_baseline_oid).succeeded()
        && inspect_slot_git_status_with_runtime(runtime, slot_path)
            .is_ok_and(|status| status.is_clean_baseline())
        && delete_cleaned_slot_branch_if_unchanged(runtime, repo_root, branch_name, &source_oid)
}

#[cfg(test)]
mod integration_worktree_head_tests {
    use super::*;

    #[test]
    fn detached_attached_and_unknown_are_distinct() {
        assert_eq!(
            classify_integration_worktree_head(Some("HEAD")),
            IntegrationWorktreeHead::Detached
        );
        assert_eq!(
            classify_integration_worktree_head(Some("prerelease")),
            IntegrationWorktreeHead::Attached("prerelease".to_string())
        );
        assert_eq!(
            classify_integration_worktree_head(None),
            IntegrationWorktreeHead::Unknown
        );
    }
}
