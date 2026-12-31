//! V2 맥락의 값만 정의한다 (#4560). 저장, 순위, 잠금 판단과 원본 읽기는 후속 이슈이다.
//! id 와 source_ref 는 불투명한 주소이다. 시각은 epoch 밀리초이다.
pub mod locked_names;
pub mod repository_address;
pub mod rules;
use serde::{Deserialize, Serialize};

/// 이 PC 의 git 공용 폴더에 붙인 표지이다. GitHub 에서 온 값과 비교하지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocalRepositoryId(pub String);

impl From<String> for LocalRepositoryId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for LocalRepositoryId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub places: Vec<ProjectPlace>,
    pub locked: bool,
    /// 잊을 때 증가한다. 이전 세대의 늦은 읽기와 봇의 쓰기는 되살리지 못한다.
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ProjectPlace {
    Repository {
        repository_id: LocalRepositoryId,
        workspace: String,
    },
    Folder {
        path: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PieceKind {
    Decision,
    Fact,
    Method,
    State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Said,
    Talk,
    Commit,
    PullRequest,
    File,
    Document,
    Web,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PieceAuthor {
    Person {},
    Akra {},
    Bot { work_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Piece {
    pub id: String,
    pub project_id: String,
    pub kind: PieceKind,
    /// 결정의 물음이다. 다른 종류에는 없다. 결정의 필수 여부는 M4 가 검증한다.
    pub ask: Option<String>,
    pub text: String,
    pub source_kind: SourceKind,
    /// 대화는 원본의 대화와 아이템을 함께 가리킨다. 본문 자체가 아니다.
    pub source_ref: String,
    pub source_version: Option<String>,
    /// Akra 가 읽은 때이다.
    pub seen_at: i64,
    /// 그 말을 한 때이다. 원본이 주지 않으면 없다: 읽은 때로 채우지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said_at: Option<i64>,
    pub author: PieceAuthor,
    pub covered_by: Option<String>,
    pub pinned: bool,
}

/// 결정이 빌린 조각의 식별자이다. 출처 문구와 별개로 둔다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PieceRef {
    pub piece_id: String,
    pub project_id: String,
}

/// 출처를 읽어 본 결과의 표시이다. 판정과 다시 읽기는 M4/M7/M19 에서 한다.
/// 단순한 값 변환은 검증이 아니므로 Unchecked 이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PieceStatus {
    Unchecked,
    Current,
    NeedsReview,
    Checking,
    SourceMissing,
}

/// 목록의 프로젝트와 그 프로젝트의 대화 수이다. 수는 원본에서 센 조회 값이며 정본 Project 에 저장하지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListedProject {
    pub project: Project,
    pub talks: u64,
    /// 지운 worktree 의 대화인데 주소가 같은 저장소가 둘 이상이거나, 저장소의 식별자를 믿을 수 없다. 처음 볼 때 잠근 채로 더한다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repository_unclear: bool,
}

/// 목록의 조각과 출처 확인 상태이다. 상태는 조회 값이며 정본 Piece 에 저장하지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListedPiece {
    pub piece: Piece,
    pub status: PieceStatus,
}

/// 그때 읽은 글과 출처이다. 현재 조각을 다시 읽어서 과거의 답을 바꾸지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadPiece {
    pub kind: PieceKind,
    pub status: PieceStatus,
    pub piece_id: String,
    pub project_id: String,
    pub ask: Option<String>,
    pub text: String,
    pub source_kind: SourceKind,
    pub source_ref: String,
    pub source_version: Option<String>,
    /// Akra 가 읽은 때이다.
    pub seen_at: i64,
    /// 그 말을 한 때이다. 원본이 주지 않으면 없다: 읽은 때로 채우지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said_at: Option<i64>,
}

impl From<&Piece> for ReadPiece {
    fn from(piece: &Piece) -> Self {
        Self {
            kind: piece.kind,
            status: PieceStatus::Unchecked,
            piece_id: piece.id.clone(),
            project_id: piece.project_id.clone(),
            ask: piece.ask.clone(),
            text: piece.text.clone(),
            source_kind: piece.source_kind,
            source_ref: piece.source_ref.clone(),
            source_version: piece.source_version.clone(),
            seen_at: piece.seen_at,
            said_at: piece.said_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectCandidate {
    pub project_id: String,
    pub name: String,
}

/// 조각으로 만든 프로젝트 한 장이다. 정본이 아니므로 저장하지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectCard {
    pub project_id: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Lend {
    pub work_id: String,
    pub attempt_id: String,
    pub piece: ReadPiece,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextStatus {
    pub enabled: bool,
    pub progress: ReadProgress,
    /// 이 PC 의 Claude Code 대화도 읽어도 된다고 사람이 답했다 (#4585). 맥락을 끄면 없어진다.
    /// 예전 장부와 Gateway 에는 없다. 그때는 답하지 않은 것이다.
    #[serde(default)]
    pub claude_talks: bool,
}

/// 읽은 수로는 처음 켠 것과 사람이 멈춘 것을 구별할 수 없으므로 따로 남긴다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReadState {
    /// 읽을 것이 남아 이어 간다. 사용자의 턴을 기다리는 동안에도 같다. 처음 값이므로 처음 켜면 읽는다.
    #[default]
    Reading,
    /// 사람이 멈췄거나 색인을 지웠다. 사람이 다시 읽으라고 할 때까지 새 대화도 읽지 않는다.
    Stopped,
    /// 끝까지 읽었다. 새 대화가 생기면 모으기 (M16) 가 `Reading` 으로 바꾼다.
    Done,
}

/// 대화를 읽은 만큼이다. 화면의 단계는 이 값으로 알 수 있으므로 따로 두지 않는다 (D1 의 M1 계약).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadProgress {
    /// 켜기, 끄기, Gateway 의 끝은 이 값을 바꾸지 않는다: 다시 켜면 이 값대로 이어 간다.
    pub state: ReadState,
    pub read_talks: u64,
    /// 열지 못한 대화이다. `read_talks` 에 넣지 않는다. 다시 읽는 동안에도 열릴 때까지 남는다.
    pub failed_talks: u64,
    pub total_talks: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForgottenProject {
    pub project_id: String,
    pub generation: u64,
    /// 원본 id 만 남긴다. 원본의 글과 프로젝트 이름은 남기지 않는다.
    pub source_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TalkProvider {
    Codex,
    Claude,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TalkSpeaker {
    User,
    Agent,
}

/// 색인으로 넘기는 값이다. 원본을 읽는 port 자체와 독립적이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndexedTalk {
    pub project_id: String,
    pub generation: u64,
    pub provider: TalkProvider,
    pub source_id: String,
    pub item_id: String,
    pub speaker: TalkSpeaker,
    pub text: String,
    pub source_version: Option<String>,
    /// Akra 가 읽은 때이다.
    pub seen_at: i64,
    /// 그 말을 한 때이다. 원본이 주지 않으면 없다: 읽은 때로 채우지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TalkExcerpt {
    pub project_id: String,
    pub provider: TalkProvider,
    pub source_id: String,
    pub item_id: String,
    pub text: String,
    pub source_version: Option<String>,
    /// Akra 가 읽은 때이다.
    pub seen_at: i64,
    /// 그 말을 한 때이다. 원본이 주지 않으면 없다: 읽은 때로 채우지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TalkCheckpoint {
    pub project_id: String,
    pub generation: u64,
    pub provider: TalkProvider,
    pub source_id: String,
    /// 원본 port 가 발급한 불투명한 이어 읽기 값이다.
    pub cursor: Option<String>,
    pub complete: bool,
}
