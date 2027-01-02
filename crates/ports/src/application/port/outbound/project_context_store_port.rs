//! M2 정본 장부 경계. 순위나 원본 읽기를 구현하지 않는다.
use crate::domain::project_context::*;

#[derive(Debug)]
pub enum ProjectContextStoreError {
    Stale,
    SecretInText,
    Storage(anyhow::Error),
}
impl std::fmt::Display for ProjectContextStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => f.write_str("project_context_stale"),
            Self::SecretInText => f.write_str("project_context_secret_in_text"),
            Self::Storage(error) => write!(f, "{error:#}"),
        }
    }
}
impl std::error::Error for ProjectContextStoreError {}
pub type StoreResult<T> = Result<T, ProjectContextStoreError>;

pub trait ProjectContextStorePort: Send + Sync {
    /// 파일이 없으면 기본 OFF. 읽기 실패를 켜짐으로 해석하지 않는다.
    fn status(&self) -> StoreResult<ContextStatus>;
    /// 잠금을 더하기만 한다. 장부에 없는 id 가 있으면 `Stale` 이고 아무것도 바꾸지 않는다. M7 이 `add_projects` 를 먼저 부른다.
    /// `claude_talks` 는 켜져 있을 때만 남는다.
    fn configure(
        &self,
        enabled: bool,
        locked_projects: &[String],
        claude_talks: bool,
    ) -> StoreResult<ContextStatus>;
    fn projects(&self) -> StoreResult<Vec<Project>>;
    fn project(&self, id: &str) -> StoreResult<Option<Project>>;
    /// 장부에 없는 프로젝트만 넣고, 있는 행은 건드리지 않는다. 모으기 (M16) 의 늦은 쓰기가 사람이 방금 건 잠금을 풀지 못한다.
    /// 잊은 프로젝트도 넣지 않는다. 처음 세대로 다시 넣으면 잊기 전에 시작한 쓰기가 통과한다.
    fn add_projects(&self, projects: &[Project]) -> StoreResult<()>;
    /// 자리는 장부의 것을 그대로 둔다. 부르는 쪽이 읽은 뒤에 모으기가 더했을 수 있다.
    fn save_project(&self, project: &Project, expected_generation: u64) -> StoreResult<()>;
    /// 자리 하나를 더한다. 경로만 알던 저장소의 식별자이면 그 경로의 자리를 바꾼다. 잠금은 지금의 것을 그대로 둔다.
    /// 잊은 식별자는 더하지 않고, 다른 프로젝트가 아는 식별자는 잠긴 프로젝트에만 더한다. 잊은 프로젝트이면 그 식별자도 잊은
    /// 것으로 적는다.
    fn add_place(&self, project_id: &str, place: &ProjectPlace) -> StoreResult<()>;
    /// `allowed_projects` 는 `TalkSearch` 의 것과 같다: 비어 있으면 결과도 비어 있다.
    fn pieces(&self, allowed_projects: &[String]) -> StoreResult<Vec<Piece>>;
    fn piece(&self, reference: &PieceRef) -> StoreResult<Option<Piece>>;
    /// 덮인 앞 조각과 새 조각은 같은 거래로 남긴다. expected_generation 이 다르면 쓰지 않는다.
    fn save_piece(
        &self,
        piece: &Piece,
        covers: Option<&PieceRef>,
        expected_generation: u64,
    ) -> StoreResult<()>;
    fn delete_piece(&self, reference: &PieceRef, expected_generation: u64) -> StoreResult<()>;
    /// 같은 attempt 와 piece 는 한 번만 기록한다. 모든 세대를 한 거래에서 견준다.
    fn save_lends(&self, lends: &[Lend], generations: &[ProjectGeneration]) -> StoreResult<()>;
    fn lends(&self, reference: &PieceRef) -> StoreResult<Vec<Lend>>;
    fn attempt_lends(&self, attempt_ids: &[String]) -> StoreResult<Vec<Lend>>;
    /// 이름, 조각, 말, 빌림은 지우고 원본 id 와 증가한 세대만 남긴다.
    fn forget(
        &self,
        project_id: &str,
        expected_generation: u64,
        source_ids: &[String],
    ) -> StoreResult<ForgottenProject>;
    fn forgotten(&self) -> StoreResult<Vec<ForgottenProject>>;
    /// 잊은 뒤에 그 저장소에서 한 대화의 원본 id 를 표식에 더한다. 잊은 프로젝트가 아니면 아무것도 바꾸지 않는다.
    fn forget_talks(&self, project_id: &str, source_ids: &[String]) -> StoreResult<()>;
    /// 모으기 (M16) 만 부른다. 켜짐은 바꾸지 않는다: 끈 뒤에 늦게 온 쓰기가 다시 켜지 못한다.
    fn save_progress(&self, progress: &ReadProgress) -> StoreResult<()>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectGeneration {
    pub project_id: String,
    pub generation: u64,
}
