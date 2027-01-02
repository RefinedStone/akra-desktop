use std::collections::HashSet;

use anyhow::Result;

use crate::domain::git_graph::{GitCommitDetail, GitGraphCommit, GitGraphRef, GitGraphWorktree};

/*
 * 저장소의 커밋 이력을 읽는 바깥 경계다 (plan 27 G1, G2). 읽기만 한다. 순서와 레인 배치는 정하지 않는다. git 이 준
 * 순서(자식이 부모보다 먼저)를 그대로 돌려준다.
 */

/// 한 시점의 ref 들이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHistoryRefs {
    /// 이 작업 트리의 HEAD 커밋이다. 커밋이 없는 저장소는 `None` 이다.
    pub head: Option<String>,
    /// 로컬 브랜치, 원격 브랜치, 태그, stash, 백업 ref 이다. git 이 준 순서이다.
    pub refs: Vec<GitGraphRef>,
    /// 저장소의 작업 트리들이다. 첫째가 대표 작업 트리이다.
    pub worktrees: Vec<GitGraphWorktree>,
    /// stash 가 스테이지와 추적하지 않는 파일을 담는 안쪽 커밋들이다. 사람이 만든 커밋이 아니므로 그래프에 그리지 않는다.
    pub stash_internals: Vec<String>,
}

/// 작업 트리의 끝나지 않은 일이다 (plan 27 §7.4 의 상태 띠).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitWorktreeProgress {
    /// 이 작업 트리의 끝나지 않은 작업의 이름이다 (`merge`, `rebase`, `cherry-pick`, `revert`, `bisect`).
    pub operation: Option<String>,
    /// 충돌이 풀리지 않은 파일 수이다.
    pub conflicted_files: usize,
    pub rewritten_remote: Option<String>,
}

pub trait GitHistoryPort: Send + Sync {
    fn filtered_page(
        &self,
        _cwd: &str,
        _filter: &crate::domain::git_graph::filter::GraphFilter,
        _refs: &GitHistoryRefs,
        _page: std::ops::Range<usize>,
    ) -> Result<Vec<GitGraphCommit>> {
        anyhow::bail!("graph filters unavailable")
    }
    fn matches_on_page(
        &self,
        _cwd: &str,
        _filter: &crate::domain::git_graph::filter::GraphFilter,
        _refs: &GitHistoryRefs,
        _rows: &[crate::domain::git_graph::GitGraphRow],
    ) -> Result<HashSet<String>> {
        anyhow::bail!("graph filters unavailable")
    }

    /// 저장소의 ref 들이다. 저장소가 아닌 폴더는 `None` 이다.
    fn read_refs(&self, repository_dir: &str) -> Result<Option<GitHistoryRefs>>;

    /// 모든 브랜치, 태그, stash, 백업 ref 에서 닿는 커밋을 날짜순으로 읽는다. 자식은 항상 부모보다 먼저 나온다.
    /// `include_head` 이면 HEAD 에서 닿는 커밋도 읽는다 (브랜치가 아닌 커밋을 체크아웃한 경우). 앞의 `skip` 개를
    /// 건너뛰고 `limit` 개까지 읽는다.
    fn read_commits(
        &self,
        repository_dir: &str,
        include_head: bool,
        skip: usize,
        limit: usize,
    ) -> Result<Vec<GitGraphCommit>>;

    /// 백업 ref 에서만 닿는 커밋들이다. 브랜치, 태그, HEAD(`include_head` 일 때)에서 닿는 커밋은 뺀다.
    fn read_backup_only_commits(
        &self,
        repository_dir: &str,
        include_head: bool,
    ) -> Result<HashSet<String>>;

    /// 이 작업 트리의 끝나지 않은 작업과 충돌 파일 수이다. 작업 트리의 파일은 읽지 않는다 (git 폴더와 index 만).
    fn read_worktree_progress(&self, repository_dir: &str) -> Result<GitWorktreeProgress>;

    /// 커밋 하나의 상세이다. `commit` 은 전체 sha 이다 (`is_git_commit_id`). 그 커밋이 없으면 `None` 이다.
    fn read_commit_detail(
        &self,
        repository_dir: &str,
        commit: &str,
    ) -> Result<Option<GitCommitDetail>>;
}
