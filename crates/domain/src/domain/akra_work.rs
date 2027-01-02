//! Akra 에게 맡긴 일의 값이다 (plan 65 V1, #4436). 저장소를 넘으므로 Gateway 의 사용자 장부가 가진다.
//! 영수증 뒤의 순서와 예산, 맡길 곳은 이 폴더에서 정한다 (#4441).
//! 시각은 모두 epoch 밀리초이다. id 는 장부에서 하나뿐인 불투명한 글자이다.

pub mod attempt;
mod budget;
pub mod engine;
pub mod next;
pub mod observation;
pub mod pull_facts;
pub mod pull_link;
pub mod pull_merge;
pub mod repository;
pub mod routing;
pub mod share;
pub mod sheet;
pub mod speech;
pub mod watch;

use serde::{Deserialize, Serialize};

use attempt::PullRef;
use engine::ModelChoice;
use sheet::SheetPart;

/// 이룰 문장 하나이다. 정할 것, 일 조각, 예산이 여기에 딸린다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Work {
    pub id: String,
    /// 장부의 쓰기 판이다. 저장할 때 견준다. 기획의 버전 (`revision`) 과 다르다.
    pub version: u64,
    /// 화면에 보이는 프로젝트의 이름이다.
    pub project: String,
    /// 옛 일은 이름이 맞아도 프로젝트에 잇지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<speech::ProjectKey>,
    /// 저장소가 없는 일 (바깥 조사) 이면 없다.
    pub repository: Option<WorkRepository>,
    pub goal: String,
    /// 이룬 것을 확인하는 방법이다. 모르면 없다.
    pub check: Option<String>,
    /// 기획과 문장의 지금 버전이다. 바뀔 때마다 커진다.
    pub revision: u64,
    pub stage: WorkStage,
    pub decisions: Vec<Decision>,
    pub chunks: Vec<Chunk>,
    /// 아직 답하지 않은 물음이다. 답하면 빠진다.
    pub questions: Vec<Question>,
    /// 오른쪽 한 장이다. 비어 있으면 화면은 `stage` 만 보인다.
    pub sheet: Vec<SheetPart>,
    pub budget: Budget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkRepository {
    /// 저장소의 고유 id 이다. 이름이 바뀌어도 같다. 안을 해석하지 않는다.
    pub id: repository::GithubRepositoryId,
    /// 이 컴퓨터의 폴더이다.
    pub workspace: repository::WorkFolder,
    /// 합쳐도 되는 개발 브랜치이다.
    pub base_branch: repository::BaseBranch,
}

/// 일의 고비이다. 한 장의 구성은 이것과 사용자의 말에만 바뀐다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkStage {
    Deciding,
    Doing,
    /// 일 조각이 모두 끝나 합친 것을 처음부터 다시 본다.
    Checking,
    Done,
    /// 사람이 그만두게 했다.
    Stopped,
}

/// 기획의 정할 것 하나와 그 답이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub id: String,
    /// 사람이 보는 물음이다. 답한 뒤에도 답의 뜻과 함께 남는다.
    pub ask: String,
    /// 조사할 때 쓴 말이 다르면 다음 기획이 같은 결정을 찾을 때만 쓴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research_ask: Option<String>,
    /// V2 에서 빌린 결정이다. 없으면 예전 장부와 같은 값이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub borrowed: Option<crate::domain::project_context::PieceRef>,
    /// 없으면 아직 정하지 않았다: `research` 는 조사 중, `person` 은 사람을 기다린다.
    pub answer: Option<String>,
    pub by: DecidedBy,
    pub source: Option<String>,
    pub check: Option<String>,
    /// 이 답이 마지막으로 바뀐 기획의 버전이다.
    pub revision: u64,
    /// 잠긴 프로젝트에서 온 답이다. dot 에게 보내는 글에 넣지 않는다.
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DecidedBy {
    /// 지난 결정이다.
    Past,
    Research,
    Person,
}

/// 일 조각이다. PR 하나 크기이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Chunk {
    pub id: String,
    pub title: String,
    /// 만드는 봇에게 줄 할 일이다.
    pub task: String,
    /// 먼저 끝나야 하는 조각의 id 이다.
    pub needs: Vec<String>,
    /// 지킬 결정의 id 이다.
    pub keeps: Vec<String>,
    pub expected_lines: u32,
    pub model: Option<ModelChoice>,
    /// 이 조각의 할 일이나 지킬 결정이 마지막으로 바뀐 기획의 버전이다. 시도의 `revision` 을 이것과 견준다: 관계없는
    /// 결정이 바뀌어도 하던 조각은 그대로 간다.
    pub revision: u64,
    pub state: ChunkState,
    /// 사용자에게 보이는 한 줄이다 (고치는 까닭, 뺀 까닭).
    pub note: Option<String>,
    /// 지금 만드는 시도의 id 이다. 다른 시도의 결과는 진행을 바꾸지 못한다.
    pub attempt_id: Option<String>,
    /// 지금 시도에 이은 PR 이다. 후보는 넣지 않는다.
    pub pull: Option<PullRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChunkState {
    Waiting,
    Building,
    Checking,
    Fixing,
    Merged,
    Dropped,
}

/// 사람에게 묻는 것이다. 답하지 않아도 말할 수 있다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Question {
    pub id: String,
    /// 답이 채울 결정이다. 결정이 아닌 물음 (예산, 되돌릴 수 없는 일) 이면 없다.
    pub decision_id: Option<String>,
    pub text: String,
    pub options: Vec<QuestionOption>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
}

/// 문장 하나의 예산이다. 다시 시키기, 넘기기, 다시 나누기, 재시작이 모두 이것 하나를 쓴다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Budget {
    /// 앞으로 부르거나 보낼 수 있는 횟수이다.
    pub sends_left: u32,
    pub until: i64,
}

/// 대화의 말 하나이다. 모델을 부르기 전에 적는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Said {
    /// 장부가 1부터 붙이는 번호이다. 적기 전에는 0 이다.
    pub number: u64,
    pub who: Speaker,
    pub text: String,
    pub at: i64,
    pub work_id: Option<String>,
    /// 말할 때 열려 있던 폴더이다.
    pub workspace: Option<String>,
    /// Akra 의 말이 답하는 말의 번호이다. 비어 있으면 Akra 가 먼저 말했다. 사람의 말에는 늘 비어 있다.
    pub answers: Vec<u64>,
    /// 답할 때 읽은 조각의 스냅샷이다. 지금 조각을 다시 조회하지 않는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_pieces: Vec<crate::domain::project_context::ReadPiece>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_candidates: Vec<crate::domain::project_context::ProjectCandidate>,
    /// 사람이 후보의 단추로 고른 프로젝트이다. 듣기는 요청이 아니라 장부를 읽으므로 말과 함께 남긴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// 그 단추로 물은 말의 번호이다. 옛 장부의 고른 말에는 없다. Akra 의 말에 있으면 늦은 출처를 잇는 앞의 답의 번호이다: 화면은 그
    /// 답의 바로 뒤에 두고, 일의 선택을 바꾸지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_number: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Speaker {
    Me,
    Akra,
}

#[cfg(test)]
mod pull_test_support;
