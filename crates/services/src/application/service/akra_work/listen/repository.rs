pub use crate::application::port::outbound::akra_work_project_port::RepositoryIssue;

pub(in crate::application::service::akra_work) trait Guidance {
    fn guidance(self) -> &'static str;
}

impl Guidance for RepositoryIssue {
    fn guidance(self) -> &'static str {
        match self {
            Self::Ambiguous => "원래 저장소가 여러 곳입니다. 사용할 폴더를 하나만 남겨 주세요.",
            Self::Changed => {
                "저장소나 합칠 브랜치가 바뀌었습니다. 원래 저장소와 브랜치를 확인해 주세요."
            }
            Self::ProjectUnavailable => "프로젝트를 다시 확인하고 선택해 주세요.",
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
