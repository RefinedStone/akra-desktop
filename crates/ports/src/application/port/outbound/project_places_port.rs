//! 대화의 작업 폴더로 프로젝트의 첫 목록을 만드는 경계이다 (plan 65-D1 §3).
use std::collections::BTreeSet;

use super::thread_transcript_port::Talk;
use crate::domain::project_context::{Project, ProjectPlace};

/// 폴더에서 찾은 프로젝트 하나이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundProject {
    /// 폴더만 보고 만든 첫 값이다. 저장소가 그대로이면 `id` 는 다시 불러도 같다. 식별자가 생기면 `id` 는 바뀌고 자리의 경로는
    /// 그대로이다. 사람이 고친 것은 모르므로, `id` 나 자리가 같은 프로젝트가 장부에 있으면 장부의 것을 쓴다.
    pub project: Project,
    /// 이 프로젝트에 속하는 폴더이다. 받은 글 그대로라서 대화의 `cwd` 로 찾을 수 있다.
    pub folders: Vec<String>,
    /// 저장소에 식별자가 없던 때의 id 이다. 그때 잊은 표식에는 이 id 가 있다.
    pub old_ids: Vec<String>,
    /// 이제 저장소가 아닌 폴더에만 있다. 그 대화에 적힌 주소와 같은 주소의 저장소이다. 함께 준 프로젝트의 `project.id` 이다.
    pub candidates: Option<BTreeSet<String>>,
    /// 저장소에 식별자가 있지만 그대로 믿을 수 없다. 그래서 `project` 는 경로만 보고 만들었다.
    pub doubt: Option<IdentityDoubt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentityDoubt {
    /// 다른 사람이 바꿀 수 있다. Windows 에서 폴더를 복사하면 이렇게 된다. 식별자를 믿으면 이 프로젝트이다. 이것은 폴더를
    /// 잠그거나 잊게 할 수 있지만, 경로의 잠금이나 잊기를 풀 수는 없다. 어느 쪽에서 오든 잊은 것이 먼저, 그다음 잠긴 것이다.
    Shared(Project),
    /// 사용자의 것이 아니거나, 내용이 바르지 않거나, 읽지 못한다. 처음 보는 폴더이면 잠근 채로 더한다.
    Invalid,
}

/// 폴더 하나의 저장소이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundRepository {
    /// 이 저장소의 프로젝트가 가질 수 있는 id 이다: 지금 것과, 식별자가 없던 때의 것이다.
    pub ids: Vec<String>,
    /// 목록이 이 저장소에 주는 자리이다. 대표 checkout 이거나 공통 git 폴더이다.
    pub place: ProjectPlace,
}

/// 원본이 Codex 인지 Claude 인지 모른다. `identify` 가 아니면 읽기만 하고, 저장소 식별자를 만들지 않는다.
pub trait ProjectPlacesPort: Send + Sync {
    /// 처음 나온 폴더의 순서대로 준다. 받은 폴더는 꼭 한 프로젝트에 속한다. 빈 글만 빠진다.
    ///
    /// - 같은 저장소의 worktree 와 하위 폴더는 한 프로젝트이다. 자리는 대표 checkout 이다. 대표 checkout 이 없거나 (bare)
    ///   알 수 없으면 공통 git 폴더이다.
    /// - 저장소가 아닌 폴더는 그 경로가 자리이다. 읽지 못한 저장소도 그 경로가 자리이고, 상위 저장소에 넣지 않는다.
    /// - 없어진 폴더는 남은 상위 폴더의 저장소에 속한다. 그런 저장소가 없거나, 폴더가 남았어도 이제 저장소가 아니면 따로 주고,
    ///   원격 주소가 같은 저장소를 `candidates` 로 알린다. 그 폴더의 잠금을 먼저 보아야 하므로 여기서 넣지 않는다.
    /// - 통째로 복사한 저장소는 식별자가 같으므로 한 프로젝트이다. 믿을 수 없는 식별자로는 묶지 않고 `doubt` 로 알린다.
    /// - 남아 있는 저장소는 주소로 묶지 않는다. fork 와 따로 받은 복사본은 다른 프로젝트이다.
    ///
    /// 주소는 한 번에 받은 대화끼리만 견준다. 그래서 프로젝트를 이미 정한 대화도 함께 넘긴다. 폴더가 없어지면 답이 달라질 수
    /// 있으므로, 그 대화에는 답을 쓰지 않고 정한 프로젝트를 그대로 쓴다.
    fn projects(&self, talks: &[Talk]) -> Vec<FoundProject>;

    /// `folder` 가 시작인 저장소이다. worktree 이면 본래 저장소이다. 폴더가 없거나, 네트워크에 있거나, 저장소와 그 식별자를
    /// 읽지 못하면 없다.
    fn repository(&self, folder: &str) -> Option<FoundRepository>;

    /// 사람이 잠근 저장소의 자리이다. 식별자가 없으면 Akra 가 저장소를 열 때와 같은 것을 만든다: 이 port 에서 쓰기는 이것뿐이다.
    /// `repository` 가 모르는 폴더와, 만들지 못하는 저장소이면 없다.
    fn identify(&self, folder: &str) -> Option<ProjectPlace>;
}
