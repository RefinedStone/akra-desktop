//! 대화의 작업 폴더로 프로젝트의 첫 목록을 만드는 경계이다 (plan 65-D1 §3).
use super::thread_transcript_port::Talk;
use crate::domain::project_context::Project;

/// 폴더에서 찾은 프로젝트 하나이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundProject {
    /// 폴더만 보고 만든 첫 값이다. 저장소가 그대로이면 `id` 는 다시 불러도 같다. 식별자가 생기면 `id` 는 바뀌고 자리의 경로는
    /// 그대로이다. 사람이 고친 것은 모르므로, `id` 나 자리가 같은 프로젝트가 장부에 있으면 장부의 것을 쓴다.
    pub project: Project,
    /// 이 프로젝트에 속하는 폴더이다. 받은 글 그대로라서 대화의 `cwd` 로 찾을 수 있다.
    pub folders: Vec<String>,
}

/// 원본이 Codex 인지 Claude 인지 모른다. 읽기만 하고, 저장소 식별자를 만들지 않는다.
pub trait ProjectPlacesPort: Send + Sync {
    /// 처음 나온 폴더의 순서대로 준다. 받은 폴더는 꼭 한 프로젝트에 속한다. 빈 글만 빠진다.
    ///
    /// - 같은 저장소의 worktree 와 하위 폴더는 한 프로젝트이다. 자리는 대표 checkout 이다. 대표 checkout 이 없거나 (bare)
    ///   알 수 없으면 공통 git 폴더이다.
    /// - 저장소가 아닌 폴더는 그 경로가 자리이다. 읽지 못한 저장소도 그 경로가 자리이고, 상위 저장소에 넣지 않는다.
    /// - 없어진 폴더는 남은 상위 폴더의 저장소에 속한다. 그런 저장소가 없으면, 남아 있는 폴더 가운데 원격 주소가 같은
    ///   저장소의 프로젝트가 꼭 하나일 때 거기에 속한다. 둘 이상이면 어느 복사본인지 모르므로 따로 둔다.
    /// - 남아 있는 폴더는 주소로 묶지 않는다. fork 와 따로 받은 복사본은 다른 프로젝트이다.
    ///
    /// 주소는 한 번에 받은 대화끼리만 견준다. 그래서 프로젝트를 이미 정한 대화도 함께 넘긴다. 폴더가 없어지면 답이 달라질 수
    /// 있으므로, 그 대화에는 답을 쓰지 않고 정한 프로젝트를 그대로 쓴다.
    fn projects(&self, talks: &[Talk]) -> Vec<FoundProject>;
}
