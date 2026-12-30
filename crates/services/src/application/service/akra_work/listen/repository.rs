//! Only stable error categories cross the host boundary. Neither provider
//! output nor the user's credentials belong in the conversation or prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryIssue {
    NoFolder,
    NotGit,
    NotGitHub,
    CliUnavailable,
    LoginRequired,
    ReadFailed,
    BranchUnreadable,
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
            Self::BranchUnreadable => "akra_base_branch_unreadable",
        })
    }
}

impl std::error::Error for RepositoryIssue {}

impl RepositoryIssue {
    pub(super) fn guidance(self) -> &'static str {
        match self {
            Self::NoFolder => "프로젝트 폴더를 선택한 뒤 다시 말씀해 주세요.",
            Self::NotGit => {
                "선택한 폴더에서 Git 저장소를 찾지 못했습니다. 작업할 저장소의 폴더를 열어 주세요."
            }
            Self::NotGitHub => {
                "이 폴더와 연결된 GitHub 저장소를 찾지 못했습니다. Git 원격 저장소 주소를 확인해 주세요."
            }
            Self::CliUnavailable => {
                "GitHub CLI(gh)를 실행할 수 없습니다. 신뢰할 수 있는 위치에 설치한 뒤 Gateway를 다시 시작해 주세요."
            }
            Self::LoginRequired => {
                "Gateway에서 GitHub 로그인을 확인할 수 없습니다. 터미널에서 `gh auth status --hostname github.com`으로 확인하고 필요하면 `gh auth login --hostname github.com`으로 로그인해 주세요. 이미 로그인했다면 앱을 시작하는 환경에 AKRA_GITHUB_TOKEN 또는 GH_TOKEN을 설정하고 앱과 Gateway를 다시 시작해 주세요. 토큰은 대화에 적지 마세요."
            }
            Self::ReadFailed => {
                "GitHub 저장소를 확인하지 못했습니다. 네트워크 연결과 저장소 읽기 권한을 확인한 뒤 다시 말씀해 주세요."
            }
            Self::BranchUnreadable => {
                "작업을 합칠 브랜치를 확인하지 못했습니다. 프로젝트의 Akra 설정을 확인해 주세요."
            }
        }
    }
}
