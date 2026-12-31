//! 새 말의 바로 앞에서 주고받은 말이다 (#4752). "네" 는 이것 없이는 무엇에 대한 답인지 알 수 없다. 자료일 뿐 새 말이 아니므로
//! 번호를 주지 않는다: 봇은 `heard` 에 넣을 수 없고, 정한 말로 남길 수도 없다.
use serde::Serialize;

use super::super::unclean::{Locks, Projects};
use super::{MAX_INPUT, cut, records};
use crate::domain::akra_work::{Said, Speaker};

const MAX_ASKED: usize = 1000;
const MAX_AKRA: usize = 500;

pub(super) const RULE: &str = " before는 messages의 첫 말 바로 앞에서 주고받은 말이고, 이미 들은 자료이다. 새 말이 아니다. asked는 사람의 말이고 akra는 Akra가 거기에 한 답이다. akra가 없으면 지금은 보일 수 없는 답이다. 새 말이 akra의 물음에 답하거나 asked를 이어서 하는 말이면 continues를 참으로 적는다. 그때는 ‘네’, ‘이대로’, ‘그것’이 가리키는 것을 before에서 찾고, 둘을 합친 뜻으로 action을 고른다. asked의 변경을 기획하라는 답이면 다시 묻지 말고 plan을 고른다. 새 말이 다른 이야기이면 continues를 거짓으로 적고 before로 답하거나 일을 만들지 않는다.";

/// 일 없이 한 마지막 답이다. 장부에는 봇이 인용한 것만 남으므로, 무엇을 보고 쓴 답인지는 여기에만 있다.
///
/// shortcut: Gateway 를 다시 켜면 잃는다. 그때는 Akra 의 답을 빼고 사람의 말만 준다. 자주 나면 `Said` 에 적는다.
pub(super) struct Told {
    pub number: u64,
    /// 그 답이 들은 사람의 말이다. 앞의 말에 이어진 말이었으면 그 앞의 말도 있다: 두 번 되물어도 처음의 부탁이 남는다.
    pub speech: String,
    /// 그 답을 쓴 봇이 받은 글의 프로젝트이다.
    pub saw: Projects,
}

#[derive(Serialize)]
pub(super) struct Before {
    asked: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    akra: Option<String>,
    /// 자르지 않은 `asked` 이다. 기획의 목표에는 이것이 들어간다. Akra 의 글은 넣지 않는다: 목표는 사람의 말로 여겨 잠금을 보지
    /// 않고 보낸다.
    #[serde(skip)]
    pub speech: String,
    /// `akra` 를 쓴 봇이 본 프로젝트이다.
    #[serde(skip)]
    pub saw: Projects,
}

impl Before {
    /// 바로 앞이 일 없이 한 Akra 의 답일 때만 있다. 그보다 더 거슬러 가지 않는다. 일이 있는 말과 후보를 고른 말은 무엇에 대한 답인지
    /// 이미 안다.
    pub(super) fn of(
        history: &[Said],
        first: &Said,
        told: Option<&Told>,
        locks: &Locks<'_>,
    ) -> Option<Self> {
        if first.work_id.is_some() || first.project_id.is_some() {
            return None;
        }
        let mut earlier = history.iter().filter(|it| {
            it.number < first.number && it.workspace == first.workspace && !records::is_note(it)
        });
        let answer = earlier.next_back().filter(|it| {
            it.who == Speaker::Akra && it.work_id.is_none() && !it.answers.is_empty()
        })?;
        let told = told.filter(|it| it.number == answer.number);
        let speech = told.map_or_else(
            || {
                let asked = history
                    .iter()
                    .filter(|it| answer.answers.contains(&it.number));
                asked.map(|it| &*it.text).collect::<Vec<_>>().join("\n")
            },
            |it| it.speech.clone(),
        );
        // 너무 길어 듣지 않은 말로 일을 만들지 않는다.
        if speech.chars().count() > MAX_INPUT {
            return None;
        }
        let shown = told.filter(|it| !locks.hides(&it.saw));
        Some(Self {
            asked: cut(&speech, MAX_ASKED),
            akra: shown.map(|_| cut(&answer.text, MAX_AKRA)),
            speech,
            saw: shown.map(|it| it.saw.clone()).unwrap_or_default(),
        })
    }
}
