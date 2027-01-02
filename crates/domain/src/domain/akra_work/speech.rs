//! 사람의 말 하나를 여러 번 나누어 들어도 지워지거나 겹치지 않는 단위 (#4639).
use serde::{Deserialize, Serialize};

use super::{Said, Speaker};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectKey {
    pub id: String,
    /// 잊었다가 다시 만난 같은 이름과 id 의 프로젝트는 다른 프로젝트이다.
    pub generation: u64,
}

/// 말의 번호와 원문 순서이다. 순서는 1부터 시작한다. 모델이 답한 순서가 아니다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartId {
    pub number: u64,
    pub order: u32,
}

impl PartId {
    /// 잘못 맡긴 것을 고치면 같은 조각의 새 판에 별도의 일이 생긴다. 옛 said-N 과 겹치지 않는다.
    pub fn work_id(self, version: u64) -> String {
        format!("said-{}-{}-{version}", self.number, self.order)
    }

    pub fn plan_id(self, version: u64) -> String {
        format!("plan-{}-{}-{version}", self.number, self.order)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartCandidate {
    /// 이 물음을 만들 때의 세대를 보낸다. 고를 때 최신 세대로 바꾸지 않는다.
    pub project: ProjectKey,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpeechPart {
    pub id: PartId,
    /// 처음은 1. 고르기와 고쳐 맡기기 때마다 커진다.
    pub version: u64,
    pub text: String,
    /// 같은 말 안에 같은 글이 여러 번 있으면 몇 번째인지이다 (1부터).
    pub occurrence: u32,
    pub project: Option<ProjectKey>,
    pub state: PartState,
    pub work_id: Option<String>,
    /// 후보가 같은 물음 둘도 따로 남긴다. 답할 때에는 이 조각의 id 와 판을 보낸다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<PartCandidate>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PartState {
    Assigned,
    Answered,
    Asking,
    Unheard,
    Stopped,
}

impl PartState {
    pub fn finished(self) -> bool {
        matches!(self, Self::Assigned | Self::Answered | Self::Stopped)
    }
}

/// 저장한 조각이 하나라도 있으면 Akra 의 답에 말 번호가 있어도 그 조각들만 본다.
pub fn finished(number: u64, parts: &[SpeechPart]) -> bool {
    let mut found = false;
    for part in parts.iter().filter(|p| p.id.number == number) {
        found = true;
        if !part.state.finished() {
            return false;
        }
    }
    found
}

/// 옛 장부는 고쳐 쓰지 않는다. 지금까지의 답을 조각 하나의 처리 결과로 본다.
pub fn legacy_part(said: &Said, reply: Option<&Said>) -> SpeechPart {
    let reply = reply.filter(|s| s.who == Speaker::Akra && s.answers.contains(&said.number));
    SpeechPart {
        id: PartId {
            number: said.number,
            order: 1,
        },
        version: 1,
        text: said.text.clone(),
        occurrence: 1,
        project: None,
        state: match reply {
            Some(s) if !s.project_candidates.is_empty() => PartState::Asking,
            Some(s) if s.work_id.is_some() => PartState::Assigned,
            Some(_) => PartState::Answered,
            None => PartState::Unheard,
        },
        work_id: reply.and_then(|s| s.work_id.clone()),
        // 예전 후보에는 세대가 없다. 원래 Said 의 V2 선택으로만 답한다.
        candidates: Vec::new(),
    }
}
