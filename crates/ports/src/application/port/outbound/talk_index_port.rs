//! M3 의 지울 수 있는 색인 경계. 원본 읽기 port 와 다른 계약이다.
use super::project_context_store_port::StoreResult;
use crate::domain::project_context::*;

pub trait TalkIndexPort: Send + Sync {
    /// checkpoint 와 같은 세대의 항목을 한 거래로 넣는다. source/item/provider 가 같으면 겹치지 않는다.
    fn put(&self, talks: &[IndexedTalk], checkpoint: &TalkCheckpoint) -> StoreResult<()>;
    fn checkpoint(
        &self,
        provider: TalkProvider,
        source_id: &str,
    ) -> StoreResult<Option<TalkCheckpoint>>;
    /// 모든 대화의 checkpoint 이다. 한 때의 것을 한 번에 읽는다. 대화를 모두 볼 때는 `checkpoint` 를 대화마다 부르지 않는다.
    fn checkpoints(&self) -> StoreResult<Vec<TalkCheckpoint>>;
    /// 허용 목록을 질의 조건에 적용한다. 목록 밖의 글은 점수 계산에도 들어가지 않는다.
    fn find(&self, request: &TalkSearch) -> StoreResult<Vec<TalkMatch>>;
    /// 검색어마다 색인의 낱말로 나누고, 같은 범위에서 드문 만큼 무게를 준다. 조각을 토막과 같은 기준으로 견줄 때 쓴다.
    /// 목록 밖의 글은 무게에도 들어가지 않는다. 답의 순서는 `terms` 와 같고, 색인에 담지 않는 낱말의 자리는 비어 있다.
    fn weigh(
        &self,
        allowed_projects: &[String],
        terms: &[String],
    ) -> StoreResult<Vec<Vec<TalkTerm>>>;
    fn source_ids(&self, project_id: &str) -> StoreResult<Vec<String>>;
    /// 잊기를 반영하고 이전 세대의 늦은 put 도 거절한다.
    fn forget(&self, forgotten: &ForgottenProject) -> StoreResult<()>;
    /// 색인만 지운다. None 은 전체이고 정본 장부를 지우지 않는다.
    fn clear(&self, project_id: Option<&str>) -> StoreResult<()>;
}
/// 말의 뜻을 나타내는 벡터의 자리이다. 이 컴퓨터의 모델이 뒤에서 만든다. 없어도 `TalkIndexPort::find` 는 글자로 답한다.
/// 말을 지우거나 바꾸면 그 벡터도 같은 거래에서 지워진다.
pub trait TalkVectorPort: Send + Sync {
    /// 아직 벡터가 없는 말이다. 최근 말부터 `limit` 개까지 준다. 글은 비밀을 뺀 것이다.
    fn without_vectors(&self, limit: usize) -> StoreResult<Vec<TalkText>>;
    /// 한 말의 벡터는 모두 함께 넣는다. 읽은 뒤에 지우거나 바꾼 말의 것은 넣지 않는다.
    fn put_vectors(&self, talks: &[TalkVectors]) -> StoreResult<()>;
    /// 색인에 적힌 모델의 표지가 이것과 다르면 벡터를 모두 지우고 이 표지를 적는다. 같으면 아무것도 바꾸지 않는다.
    fn keep_vectors_of(&self, mark: &str) -> StoreResult<()>;
    /// 벡터가 있는 말의 수와 전체 수이다. 빈 말은 세지 않는다.
    fn count_vectors(&self) -> StoreResult<(u64, u64)>;
    /// 모든 벡터를 지운다. 말은 남고, 다시 만들 수 있다.
    fn clear_vectors(&self) -> StoreResult<()>;
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TalkText {
    pub id: i64,
    pub text: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TalkVectors {
    pub talk: TalkText,
    pub windows: Vec<TalkWindow>,
}
/// 말의 `start` 번째 글자부터의 창 하나이다.
#[derive(Clone, Debug, PartialEq)]
pub struct TalkWindow {
    pub start: usize,
    pub vector: Vec<f32>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TalkSearch {
    /// 잠금까지 계산한 전체 허용 목록이다. 비어 있으면 결과도 비어 있다. 요청의 `granted_projects` 와 뜻이 다르다.
    pub allowed_projects: Vec<String>,
    pub terms: Vec<String>,
    /// 물은 말의 벡터이다. 있고 말의 벡터도 거의 다 있으면 글자의 순위와 뜻의 순위를 합친다. 아니면 글자만으로 찾는다.
    pub meaning: Option<Vec<f32>>,
    /// 있으면 이 대화 안에서만 찾고, 낱말이 드문 정도도 그 안에서만 센다. 허용 목록을 넓히지 않는다.
    pub talks: Option<Vec<TalkKey>>,
    pub limit: usize,
    pub excerpt_chars: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TalkKey {
    pub provider: TalkProvider,
    pub source_id: String,
}
/// 색인에 넣는 낱말이다. 한글은 이어진 두 글자이다.
#[derive(Clone, Debug, PartialEq)]
pub struct TalkTerm {
    pub text: String,
    pub weight: f64,
    /// 허용한 대화에 이 낱말이 있다. 없으면 찾아도 나오는 토막이 없다.
    pub in_talks: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TalkMatch {
    pub excerpt: TalkExcerpt,
    /// 높을수록 좋은 유한한 값이다. 낮을수록 좋은 색인 점수는 여기에 담기 전에 뒤집는다.
    pub score: f64,
}
