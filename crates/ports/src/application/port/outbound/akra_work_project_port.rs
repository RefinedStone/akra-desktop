//! 프로젝트 목록의 로컬 id 와 GitHub 의 id 는 같은 이름 공간이 아니다.
use crate::domain::akra_work::WorkRepository;
use crate::domain::akra_work::speech::ProjectKey;

pub trait AkraWorkProjectPort: Send + Sync {
    /// Gateway 가 켜진 뒤 잠금, 잊기와 맥락 켜기가 바뀐 횟수이다. 읽기와 쓰기의 앞뒤에서 확인한다.
    fn lock_changes(&self) -> u64;

    /// Only a previously registered checkout. Never fetch or resolve an id over the network.
    fn local(&self, _key: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        Err(RepositoryIssue::ProjectUnavailable)
    }

    /// 선택한 프로젝트의 원래 폴더 한 곳만 확인한다. 첫 값은 GitHub 의 owner/name 이다.
    /// 다시 읽을 때는 저장한 폴더, GitHub id 와 브랜치가 그대로여야 한다.
    fn resolve(
        &self,
        project: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue>;
}

/// Only stable error categories cross the host boundary. Neither provider
/// output nor the user's credentials belong in the conversation or prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryIssue {
    NoFolder,
    NotGit,
    NotGitHub,
    CliUnavailable,
    LoginRequired,
    ReadFailed,
    BranchUnreadable,
    Ambiguous,
    Changed,
    ProjectUnavailable,
}

impl std::fmt::Display for RepositoryIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoFolder => "akra_workspace_missing",
            Self::NotGit => "akra_workspace_not_git",
            Self::NotGitHub => "akra_repository_not_github",
            Self::CliUnavailable => "akra_github_cli_unavailable",
            Self::LoginRequired => "akra_github_login_required",
            Self::ReadFailed => "akra_repository_unreadable",
            Self::Ambiguous => "akra_repository_ambiguous",
            Self::Changed => "akra_repository_changed",
            Self::ProjectUnavailable => "akra_project_unavailable",
            Self::BranchUnreadable => "akra_base_branch_unreadable",
        })
    }
}

impl std::error::Error for RepositoryIssue {}
