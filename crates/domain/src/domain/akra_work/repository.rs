//! 저장소의 서로 다른 이름 공간을 변환할 때는 해당 경계에서 값을 명시한다.
use serde::{Deserialize, Serialize};

/// GitHub 가 정한 불변 id 이다. 프로젝트 목록의 로컬 저장소 표지와 견줄 수 없다.
///
/// ```compile_fail
/// use akra_domain::domain::{akra_work::WorkRepository, project_context::ProjectPlace};
/// fn confused(work: &WorkRepository, place: &ProjectPlace) {
///     if let ProjectPlace::Repository { repository_id, .. } = place {
///         let _ = work.id == *repository_id;
///     }
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GithubRepositoryId(pub String);

impl From<&str> for GithubRepositoryId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

impl From<String> for GithubRepositoryId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkFolder(pub String);

impl From<&str> for WorkFolder {
    fn from(path: &str) -> Self {
        Self(path.to_owned())
    }
}

impl From<String> for WorkFolder {
    fn from(path: String) -> Self {
        Self(path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BaseBranch(pub String);

impl From<&str> for BaseBranch {
    fn from(branch: &str) -> Self {
        Self(branch.to_owned())
    }
}

impl From<String> for BaseBranch {
    fn from(branch: String) -> Self {
        Self(branch)
    }
}
