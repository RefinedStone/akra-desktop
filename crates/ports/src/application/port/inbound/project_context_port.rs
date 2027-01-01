//! V2 공통 입구와 Gateway wire 계약 (#4560). M17 이 로컬 요청에 연결한다.
//! 꺼짐은 미지원과 다르다. 상태, 켜기, 프로젝트 목록은 꺼져 있어도 받아야 한다.
use crate::domain::project_context::{locked_names::LockedNames, *};
use futures_util::stream::{self, BoxStream, StreamExt};
use serde::{Deserialize, Serialize};

pub const PROJECT_STATUS_METHOD: &str = "akra/project/status";
pub const PROJECT_CONFIGURE_METHOD: &str = "akra/project/configure";
pub const PROJECT_READING_METHOD: &str = "akra/project/reading";
pub const PROJECT_CLAUDE_METHOD: &str = "akra/project/claude";
pub const PROJECT_LIST_METHOD: &str = "akra/project/list";
pub const PROJECT_FIND_METHOD: &str = "akra/project/find";
pub const PROJECT_LEND_METHOD: &str = "akra/project/lend";
pub const PROJECT_LENDS_METHOD: &str = "akra/project/lends";
pub const PROJECT_PIECE_PUT_METHOD: &str = "akra/project/piece/put";
pub const PROJECT_PIECE_EDIT_METHOD: &str = "akra/project/piece/edit";
pub const PROJECT_PIECE_PIN_METHOD: &str = "akra/project/piece/pin";
pub const PROJECT_PIECE_DELETE_METHOD: &str = "akra/project/piece/delete";
pub const PROJECT_LOCK_METHOD: &str = "akra/project/lock";
pub const PROJECT_FORGET_METHOD: &str = "akra/project/forget";
pub const PROJECT_CLEAR_INDEX_METHOD: &str = "akra/project/index/clear";
pub const PROJECT_MODEL_METHOD: &str = "akra/project/model";
/// 알림이다. params 는 `ProjectChanged` 이다. 설정, 목록, 읽은 만큼이 바뀌었으므로 다시 읽는다. 로컬 접속에만 보낸다.
pub const PROJECT_CHANGED_NOTIFICATION: &str = "akra/project/changed";
pub const PROJECT_DISABLED_CODE: &str = "project_context_disabled";
/// 대화의 목록을 주는 쪽이 답하지 않아서 바꾸지 않았다. 장부와 색인의 오류가 아니다.
pub const PROJECT_LIST_UNAVAILABLE_CODE: &str = "project_list_unavailable";

pub const PROJECT_METHODS: &[&str] = &[
    PROJECT_STATUS_METHOD,
    PROJECT_CONFIGURE_METHOD,
    PROJECT_READING_METHOD,
    PROJECT_CLAUDE_METHOD,
    PROJECT_LIST_METHOD,
    PROJECT_FIND_METHOD,
    PROJECT_LEND_METHOD,
    PROJECT_LENDS_METHOD,
    PROJECT_PIECE_PUT_METHOD,
    PROJECT_PIECE_EDIT_METHOD,
    PROJECT_PIECE_PIN_METHOD,
    PROJECT_PIECE_DELETE_METHOD,
    PROJECT_LOCK_METHOD,
    PROJECT_FORGET_METHOD,
    PROJECT_CLEAR_INDEX_METHOD,
    PROJECT_MODEL_METHOD,
];

pub fn is_project_method(method: &str) -> bool {
    PROJECT_METHODS.contains(&method)
}

/// M17 연결용 계약이다. false 는 미지원이 아니라 Disabled 로 거절한다.
pub fn available_when_disabled(method: &str) -> bool {
    matches!(
        method,
        PROJECT_STATUS_METHOD
            | PROJECT_CONFIGURE_METHOD
            | PROJECT_CLAUDE_METHOD
            | PROJECT_LIST_METHOD
            | PROJECT_MODEL_METHOD
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectContextError {
    Disabled,
    Stale,
    /// 새 조각이 `PutPieceRequest::covers` 를 저절로 덮을 수 없다. 넣지 않았다. 부르는 쪽이 두 글을 보이고 사람에게 묻는다.
    AskPerson,
    Refused(String),
    Storage(String),
}
impl std::fmt::Display for ProjectContextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => f.write_str(PROJECT_DISABLED_CODE),
            Self::Stale => f.write_str("project_context_stale"),
            Self::AskPerson => f.write_str("project_context_ask_person"),
            Self::Refused(reason) | Self::Storage(reason) => f.write_str(reason),
        }
    }
}
impl std::error::Error for ProjectContextError {}
pub type ContextResult<T> = Result<T, ProjectContextError>;

pub trait ProjectContextPort: Send + Sync {
    fn status(&self) -> ContextResult<ContextStatus>;
    /// 기존 홈에 저장한 값이 없으면 꺼짐이다. 새 홈은 Gateway가 시작할 때 Codex만 켜 둔다 (#4788).
    /// 사람이 켤 때는 초기 잠금도 한 번에 적용하며 실패하면 읽기를 시작하지 않는다.
    /// 목록에 없는 id 가 `locked_projects` 에 있으면 `Stale` 이고 아무것도 바꾸지 않는다. 조용히 버리면 사람은 잠근 줄 안다.
    /// `progress` 는 바꾸지 않는다. 처음 값이 `Reading` 이므로 처음 켜면 읽고, 멈춘 것은 다시 켜도 멈춰 있다.
    fn configure(&self, request: ConfigureRequest) -> ContextResult<ContextStatus>;
    /// 거짓이면 멈춘다. 참이면 읽지 않은 대화와 읽지 못한 대화만 읽는다. 그래서 이어 읽기, 읽지 못한 것만 다시
    /// 시도하기, 색인을 지운 뒤의 다시 읽기가 모두 이 요청이다.
    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus>;
    /// 이 PC 의 Claude Code 대화도 읽을지이다. 켜기 전에 답하면 목록에 그 프로젝트도 나오고, 글은 켠 뒤에 읽는다. 켠 뒤에
    /// 답하면 Claude Code 에서만 온 프로젝트를 잠근 채로 더한다. 나중에 처음 나온 것도 같다. 그만 읽어도 이미 읽은 것은 남는다.
    fn set_claude(&self, _read: bool) -> ContextResult<ContextStatus> {
        Err(ProjectContextError::Refused("claude_talks".into()))
    }
    /// 프로젝트는 M16 이 만들고 M7 은 전한다. 꺼져 있으면 폴더만 읽어 만들고 저장하지 않으며, 조각은 비운다. 사람이 켜기
    /// 전에 잠글 프로젝트를 고른다.
    fn list(&self) -> ContextResult<ListResponse>;
    /// 장부에 적힌 프로젝트이다. 잠금과 세대는 지금 값이다. 원본의 목록을 읽지 않으므로 답을 기다리는 사람이 있을 때 쓴다.
    /// 새로 생긴 프로젝트는 `list` 나 모으기가 장부에 적은 뒤에 나온다.
    fn known(&self) -> ContextResult<Vec<Project>>;
    /// 이미 받은 답의 출처만 확인한다. 새 대화나 프로젝트의 수집을 요청하지 않는다.
    fn known_for_display(&self) -> ContextResult<Vec<Project>> {
        self.known()
    }
    /// 화면에서 가리는 이름과 폴더이다. 지금 프로젝트라도 잠겼으면 가린다. 꺼져 있어도 답한다: 켜져 있을 때 받은 답에 이름이
    /// 남아 있다. 기본 구현은 켜져 있을 때만 답하므로 장부가 있는 곳은 다시 쓴다.
    fn locked_names(&self) -> ContextResult<LockedNames> {
        Ok(LockedNames::new(&self.known()?, None, &[]))
    }
    /// 잠금은 M7 이 M4 의 규칙으로 여기와 `lend` 에서만 계산한다. 부르는 쪽은 허용 목록을 만들지 않고 사람이 이번에
    /// 허락한 것만 전한다. 잠기지 않은 프로젝트와 `current_project` 는 허락이 없어도 찾는다.
    /// 찾지 못하는 잠긴 프로젝트의 이름과 폴더는 다른 프로젝트의 글에서도 가려서 준다 (#4692). `find_more` 와 `lend` 도 같다.
    fn find(&self, request: FindRequest) -> ContextResult<FindResponse>;
    /// 다시 들을 때이다. 새 검색어로 찾은 답에 원래 물음의 조각도 넣고, 토막을 많아야 20개 더한다.
    /// 새 토막과 지금의 잠금으로 다시 찾은 처음 토막을 번갈아 둔다. 전체 순위와 찾은 대화 안의 순위가 뒤따른다.
    /// 토막의 글은 합쳐 12,000자까지이다. 더한 자료의 프로젝트는 `candidates` 뒤에 붙는다.
    /// `current_project` 가 있으면 그 프로젝트 안의 순위에서 다섯 개를 따로
    /// `from_current` 에 준다. 기본 구현을 두지 않는다. 잇지 않은 곳이 조용히 `find` 로 답하지 않게 한다.
    fn find_more(&self, request: FindRequest) -> ContextResult<FindResponse>;
    /// 보낼 글의 스냅샷을 먼저 적고 돌려준다. 적지 못하면 보내지 않는다. 겹친 조각은 한 번만 답한다. 같은 시도에 이미
    /// 빌려준 조각은 그 뒤에 고쳤어도 처음 적은 것을 돌려준다.
    /// 허락이 필요한데 없는 조각은 빼고 돌려준다. 부르는 쪽은 빠진 조각을 보고 사람에게 묻는다. dot 에게는 잠긴
    /// `current_project` 도 허락이 필요하다.
    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse>;
    /// 이미 적은 빌림을 읽기만 한다. 구조 보기가 `WorkView::bots` 의 시도로 묻는다.
    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse>;
    /// 그 프로젝트의 지금 조각에 종류, 물음, 글이 모두 같은 것이 있으면 넣지 않고 있던 조각을 돌려준다. 오류가 아니다. 하나라도
    /// 다르면 새 조각이다 (`rules::same_piece`). 지난 대화의 인용은 `find` 가 가린 글이어도 원문으로 적고, 답에서는 다시 가린다.
    fn put_piece(&self, request: PutPieceRequest) -> ContextResult<Piece>;
    /// 답으로 그대로 보여 줄 인용이다. 원문에서도 양쪽 문장 경계를 확인할 때만 적는다.
    /// 보통 조각은 짧은 어구도 허용하므로 확인할 수 없는 구현은 거절한다.
    fn put_statement(&self, _request: PutPieceRequest) -> ContextResult<Piece> {
        Err(ProjectContextError::Refused("statement_unavailable".into()))
    }
    /// 가린 표시는 앞의 이름으로 되돌려 적는다. 표시의 수가 가린 이름의 수와 다르면 `hidden_names` 로 거절한다.
    fn edit_piece(&self, request: EditPieceRequest) -> ContextResult<Piece>;
    fn pin_piece(&self, request: PinPieceRequest) -> ContextResult<Piece>;
    fn delete_piece(&self, request: DeletePieceRequest) -> ContextResult<Empty>;
    fn lock(&self, request: LockRequest) -> ContextResult<Project>;
    fn forget(&self, request: ForgetRequest) -> ContextResult<ForgottenProject>;
    /// 지운 뒤에는 `Stopped` 이다. 지운 말을 저절로 다시 읽지 않는다. 전체 수는 그대로 둔다.
    fn clear_index(&self, request: ClearIndexRequest) -> ContextResult<ContextStatus>;
    /// 받은 검색 모델이다 (#4664). 파일은 Desktop 이 받고 지운다. 꺼져 있어도 답한다: 끈 뒤에도 모델을 지울 수 있다.
    /// `used` 가 거짓이면 모델을 놓고 벡터를 지운 뒤에 답한다. 참은 접속할 때마다 와도 된다. 없으면 묻기만 한다.
    fn model(&self, _request: ModelRequest) -> ContextResult<ModelStatus> {
        Err(ProjectContextError::Refused("search_model".into()))
    }
    /// 이 호출 뒤에 바뀔 때마다 하나가 온다. 조립한 맥락만 알린다.
    fn changes(&self) -> BoxStream<'static, ProjectChanged> {
        stream::pending().boxed()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectChanged {
    /// 이 접속이 듣기 시작한 뒤에 잠금, 잊기, 켜고 끄기가 바뀐 수이다. 앞의 알림과 같으면 모으기가 나아갔거나 조각이 바뀐
    /// 것이고, 화면은 보이던 이름을 가리지 않고 다시 읽는다. 여러 알림이 하나로 합쳐져도 수는 남는다.
    pub lock_changes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigureRequest {
    pub enabled: bool,
    /// 더할 잠금이다. 여기에 없는 프로젝트의 잠금을 풀지 않는다. 풀기는 `lock` 만 한다.
    pub locked_projects: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetReadingRequest {
    pub reading: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetClaudeRequest {
    pub read: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListResponse {
    pub projects: Vec<ListedProject>,
    pub pieces: Vec<ListedPiece>,
    /// 일의 폴더 가운데 `projects` 의 저장소도 잊은 저장소도 아니라고 확인한 것이다. 확인하지 못한 폴더는 넣지 않는다: 잠긴
    /// 저장소의 worktree 일 수 있다. 꺼져 있거나 옛 Gateway 이면 없다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_folders: Vec<String>,
    /// 잊은 프로젝트라서 대화를 모으지 않는 폴더 가운데 지금 있는 것이다 (#4714). 설정이 그 까닭을 보인다. 표식에는 경로가 없으므로
    /// 원본 대화의 폴더에서 온다. 하나도 없거나 옛 Gateway 이면 없다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forgotten_folders: Vec<String>,
}

impl ListResponse {
    /// 목록의 글은 원문이다. `find` 와 `lend` 가 준 글과 견주기 전에 같은 이름을 가린다.
    pub fn locked_names(&self, current: Option<&str>, granted: &[String]) -> LockedNames {
        let projects = self.projects.iter().map(|it| &it.project);
        LockedNames::new(projects, current, granted)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindRequest {
    pub query: String,
    pub terms: Vec<String>,
    pub current_project: Option<String>,
    /// 사람이 이번에 허락한 잠긴 프로젝트. 전체 허용 목록이 아니다. 비어 있으면 잠기지 않은 프로젝트와
    /// `current_project` 만 쓴다.
    pub granted_projects: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindResponse {
    pub candidates: Vec<ProjectCandidate>,
    /// 후보의 카드이다. 듣는 봇의 입력에 조각과 함께 넣는다. 글자 수의 상한과 `omitted` 는 카드도 센다.
    pub cards: Vec<ProjectCard>,
    pub pieces: Vec<ReadPiece>,
    pub excerpts: Vec<TalkExcerpt>,
    /// `find_more` 만 준다. 열린 프로젝트의 토막 가운데 `excerpts` 에 없는 것이다. 글이 넘치면 다른 모든 것보다 먼저 뺀다.
    /// 그 프로젝트가 `candidates` 에 없을 수 있다.
    #[serde(skip)]
    pub from_current: Vec<TalkExcerpt>,
    pub omitted: u64,
    /// 잠긴 프로젝트의 이름이나 내용 대신 존재만 알린다.
    pub has_locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContextRecipient {
    Local,
    Dot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LendRequest {
    pub work_id: String,
    pub attempt_id: String,
    pub current_project: Option<String>,
    pub recipient: ContextRecipient,
    pub pieces: Vec<PieceRef>,
    /// `FindRequest::granted_projects` 와 같은 뜻이다. 이번 보내기에만 쓰고 저장한 잠금을 풀지 않는다.
    pub granted_projects: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LendResponse {
    pub lends: Vec<Lend>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LendsRequest {
    pub attempt_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PutPieceRequest {
    pub piece: Piece,
    /// 같은 프로젝트에서 이 조각이 덮는다고 제안한 앞 조각의 id 이다. 덮어도 되는지는 M7 이 M4 의 규칙으로 정한다.
    pub covers: Option<String>,
    /// 잠긴 프로젝트에는 그것이 지금 프로젝트일 때만 적는다. 글을 받은 뒤에 사람이 잠갔을 수 있다.
    pub current_project: Option<String>,
    pub expected_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditPieceRequest {
    pub piece: PieceRef,
    pub ask: Option<String>,
    pub text: String,
    pub expected_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PinPieceRequest {
    pub piece: PieceRef,
    pub pinned: bool,
    pub expected_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeletePieceRequest {
    pub piece: PieceRef,
    pub expected_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LockRequest {
    pub project_id: String,
    pub locked: bool,
    pub expected_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForgetRequest {
    pub project_id: String,
    pub expected_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClearIndexRequest {
    pub project_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelRequest {
    #[serde(rename = "use", default, skip_serializing_if = "Option::is_none")]
    pub used: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelState {
    /// 파일이 없거나 놓기로 했다.
    #[default]
    Absent,
    /// 벡터가 없는 말이 남았다. Codex 가 쉴 때만 만든다.
    Making,
    Ready,
    /// 파일이 있지만 쓰지 못한다. 글자만으로 찾는다.
    Broken,
}

/// 벡터가 있는 말의 수와 전체 수이다. 모델이 없으면 세지 않는다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelStatus {
    pub state: ModelState,
    pub made: u64,
    pub total: u64,
}

#[cfg(test)]
mod tests;
