use crate::domain::project_context::repository_address::RepositoryAddress;
use crate::domain::work_context::path_observation::ObservedFileChange;
use anyhow::Result;

/*
 * 스레드 기록에서 글만 읽는 경계이다 (plan 22). 작업 컨텍스트 수집기가 쓴다. 모델을 부르지 않는 조회이다.
 */

/// 스레드 아이템 하나에서 꺼낸 글이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadTextFragment {
    /// 글이 나온 아이템의 id 이다. 다시 읽어도 같다.
    pub item_id: String,
    /// 누가 쓴 글인지이다: `user`, `agent`, `tool`.
    pub source: String,
    pub text: String,
    /// 그 말을 한 때이다 (Unix 밀리초). 원본에 없으면 없다. `TalkSourcePort` 만 채운다.
    pub said_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThreadTextPage {
    /// 오래된 것부터이다.
    pub fragments: Vec<ThreadTextFragment>,
    /// 가장 새 아이템의 id 이다. 새 아이템이 없으면 `None` 이다.
    pub newest_item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompletedTurnEvidence {
    pub thread_cwd: String,
    pub fragments: Vec<ThreadTextFragment>,
    /// The file change item identifier remains an immutable observation coordinate.
    pub changes: Vec<(String, ObservedFileChange)>,
}

pub trait ThreadTranscriptPort: Send + Sync {
    /// `after_item_id` 뒤에 생긴 아이템의 글을 읽는다. `None` 이면 스레드 전체를 읽는다.
    fn text_after(&self, thread_id: &str, after_item_id: Option<&str>) -> Result<ThreadTextPage>;

    fn completed_turn_evidence(
        &self,
        _thread_id: &str,
        _turn_id: &str,
    ) -> Result<CompletedTurnEvidence> {
        anyhow::bail!("completed turn evidence is unavailable")
    }
}

/// 읽을 수 있는 대화 하나이다. 폴더를 저장소나 프로젝트로 묶지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talk {
    pub id: String,
    /// 원본에 적힌 작업 폴더이다. 지금은 없는 폴더일 수 있다.
    pub cwd: String,
    /// 그 폴더의 저장소가 쓰던 원격 주소로 원본에 적힌 것이다. Claude 의 원본에는 없다.
    pub repository: Option<RepositoryAddress>,
    /// 마지막으로 바뀐 때이다 (Unix 초).
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TalkPage {
    /// 오래된 것부터이다. `source` 는 `user` 와 `agent` 뿐이다. 말이 없는 구간이면 비어 있다.
    /// `item_id` 는 이 대화 안에서 하나뿐이다. 원본의 id 그대로가 아닐 수 있고, 뜻은 구현만 안다.
    pub fragments: Vec<ThreadTextFragment>,
    /// 여기까지 읽었다. 받은 그대로 저장했다가 다음에 넘긴다. 뜻은 구현만 안다. `None` 이면 다음에 처음부터 읽는다.
    pub position: Option<String>,
    /// 지금 더 읽을 것이 남았다.
    pub more: bool,
}

/// 대화의 원본에서 사람과 AI 의 말만 읽는다 (plan 65-D1 §5). 원본마다 구현이 하나이다. 읽기만 하고 모델을 부르지 않는다.
pub trait TalkSourcePort: Send + Sync {
    /// 최근에 바뀐 대화부터 모두 준다. 보관한 대화와 AI 가 다른 AI 에게 시킨 대화는 없다.
    ///
    /// 이 PC 의 기록 파일을 여는 구현은 하나를 열기 전마다 `go_on` 을 본다. 거짓이면 더 열지 않고 오류로 끝낸다.
    fn talks(&self, go_on: &dyn Fn() -> bool) -> Result<Vec<Talk>>;

    /// `position` 뒤의 말을 오래된 것부터 읽는다. `None` 이면 처음부터이다. 한 번에 읽는 양에는 상한이 있다. `more` 가
    /// 거짓이 될 때까지 이어서 부른다. 끝까지 읽은 뒤에 같은 자리로 부르면 그 뒤에 생긴 말만 온다.
    ///
    /// 자리의 아이템이 원본에서 없어졌으면 (대화를 되돌렸을 때) 처음부터 다시 준다. 그때 같은 말은 `item_id` 가 같다.
    fn talk_after(&self, talk_id: &str, position: Option<&str>) -> Result<TalkPage>;

    /// 말 하나의 지금 글이다. 원본에 없으면 `None` 이다. 바로 읽지 못하는 구현은 처음부터 한 쪽씩 읽다가 찾으면 멈춘다. 쪽마다
    /// `go_on` 을 보고, 거짓이면 더 읽지 않고 오류로 끝낸다.
    fn item_text(
        &self,
        talk_id: &str,
        item_id: &str,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Option<String>> {
        let mut position = None;
        loop {
            anyhow::ensure!(go_on(), "the talk is not read any more");
            let page = self.talk_after(talk_id, position.as_deref())?;
            let item = page.fragments.into_iter().find(|it| it.item_id == item_id);
            if let Some(item) = item {
                return Ok(Some(item.text));
            }
            if !page.more || page.position == position {
                return Ok(None);
            }
            position = page.position;
        }
    }
}
