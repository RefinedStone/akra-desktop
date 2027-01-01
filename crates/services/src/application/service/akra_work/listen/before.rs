//! 새 말의 바로 앞에서 주고받은 말이다 (#4752). "네" 는 이것 없이는 무엇에 대한 답인지 알 수 없다. 자료일 뿐 새 말이 아니므로
//! 번호를 주지 않는다: 봇은 `heard` 에 넣을 수 없고, 정한 말로 남길 수도 없다.
use std::sync::PoisonError;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use super::super::unclean::{Locks, Projects};
use super::records::{self, Question};
use super::{ListenContext, ListenService, MAX_INPUT, cut};
use crate::application::port::inbound::project_context_port::ProjectContextPort;
use crate::domain::akra_work::{Said, Speaker};
use crate::domain::project_context::Project;
use crate::domain::project_context::locked_names::LockedNames;

const MAX_ASKED: usize = 1000;
const MAX_AKRA: usize = 500;

pub(super) const RULE: &str = " before는 messages의 첫 말 바로 앞에서 주고받은 말이고, 이미 들은 자료이다. 새 말이 아니다. asked는 사람의 말이고 akra는 Akra가 거기에 한 답이다. akra가 없으면 지금은 보일 수 없는 답이다. 새 말이 akra의 물음에 답하거나 asked를 이어서 하는 말이면 continues를 참으로 적는다. 그때는 ‘네’, ‘이대로’, ‘그것’이 가리키는 것을 before에서 찾고, 둘을 합친 뜻으로 action을 고른다. asked의 변경을 기획하라는 답이면 다시 묻지 말고 plan을 고른다. 새 말이 다른 이야기이면 continues를 거짓으로 적고 before로 답하거나 일을 만들지 않는다.";

/// 일 없이 한 마지막 답이다. 장부에는 봇이 인용한 것만 남으므로, 무엇을 보고 쓴 답인지는 여기에만 있다.
///
/// shortcut: Gateway 를 다시 켜면 잃는다. 그때는 Akra 의 답을 빼고 사람의 말만 준다. 자주 나면 `Said` 에 적는다.
pub(super) struct Told {
    pub number: u64,
    /// 먼저 대기 안내만 적어서 같은 번호를 가리키는 다음 말에 답이 온다.
    pub waiting: bool,
    /// 그 답이 들은 사람의 말이다. 앞의 말에 이어진 말이었으면 그 앞의 말도 있다: 두 번 되물어도 처음의 부탁이 남는다.
    pub speech: String,
    /// 그 답을 쓴 봇이 받은 글의 프로젝트이다.
    pub saw: Projects,
    pub generations: Vec<(String, u64)>,
}

#[derive(Serialize)]
pub(super) struct Before {
    asked: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    akra: Option<String>,
    /// 잠긴 이름을 가린, 자르지 않은 `akra` 이다.
    #[serde(skip)]
    masked: String,
    /// 자르지 않은 `asked` 이다. 기획의 목표에는 이것이 들어간다. Akra 의 글은 넣지 않는다: 목표는 사람의 말로 여겨 잠금을 보지
    /// 않고 보낸다.
    #[serde(skip)]
    pub speech: String,
    /// `akra` 를 쓴 봇이 본 프로젝트이다.
    #[serde(skip)]
    pub saw: Projects,
    /// V2는 직전 답의 출처만 들고 간다. V3는 물음과 함께 보관한 세대를 직접 대조한다.
    #[serde(skip)]
    generations: Vec<(String, u64)>,
}

/// 번호를 주지 않는 앞 대화와 그 답을 허용할 때만 이 필드를 요구한다.
pub(super) fn schema(mut schema: Value, with_before: bool) -> Value {
    if with_before {
        let turn = &mut schema["$defs"]["Turn"];
        turn["properties"]["continues"] = json!({"type": "boolean"});
        turn["required"]
            .as_array_mut()
            .unwrap()
            .push("continues".into());
    }
    schema
}

/// 기획 목표에는 사람이 말한 원문만 잇는다. Akra의 물음은 넣지 않는다.
pub(super) fn join(speech: &str, words: &str) -> String {
    format!("{speech}\n{words}")
}

pub(super) fn previous<'a>(
    history: impl DoubleEndedIterator<Item = &'a Said>,
    first: &Said,
) -> Option<&'a Said> {
    if first.work_id.is_some() || first.project_id.is_some() {
        return None;
    }
    history
        .rev()
        .find(|it| it.number < first.number && !records::is_note(it))
        .filter(|it| it.who == Speaker::Akra && it.work_id.is_none() && !it.answers.is_empty())
}

impl Before {
    pub(super) fn new(
        speech: String,
        answer: &str,
        shown: Option<(Projects, LockedNames)>,
    ) -> Option<Self> {
        if speech.is_empty() || speech.chars().count() > MAX_INPUT {
            return None;
        }
        let masked = shown.as_ref().map(|(_, names)| names.mask(answer));
        Some(Self {
            asked: cut(&speech, MAX_ASKED),
            akra: masked.as_ref().map(|it| cut(it, MAX_AKRA)),
            masked: masked.unwrap_or_default(),
            speech,
            saw: shown.map(|(saw, _)| saw).unwrap_or_default(),
            generations: vec![],
        })
    }

    pub(super) fn same_sources(&self, known: &[Project]) -> bool {
        records::same_sources(&self.generations, known, &self.saw)
    }

    /// 만든 뒤에 잠근 프로젝트의 이름이 없다. 읽지 못하면 거짓이다.
    pub(super) fn may_send(&self, port: Option<&dyn ProjectContextPort>) -> bool {
        let names = || port.map_or_else(|| Ok(LockedNames::default()), |it| it.locked_names());
        let same = |names: LockedNames| names.mask(&self.masked) == self.masked;
        self.akra.is_none() || names().is_ok_and(same)
    }
}

impl ListenService {
    /// 바로 앞이 일 없이 한 Akra 의 답일 때만 있다. 그보다 더 거슬러 가지 않는다. 일이 있는 말과 후보를 고른 말은 무엇에 대한 답인지
    /// 이미 안다.
    pub(super) fn before(
        &self,
        context: &ListenContext,
        history: &[Said],
        first: &Said,
        wait: Duration,
    ) -> Option<Before> {
        let answer = previous(
            history.iter().filter(|it| it.workspace == first.workspace),
            first,
        )?;
        let told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let told = told.get(&first.workspace);
        let told = told.filter(|it| it.number == answer.number);
        let speech = told.map_or_else(|| asked(history, answer), |it| it.speech.clone());
        let shown = told.and_then(|it| Some((it.saw.clone(), self.names(context, it, wait)?)));
        // 출처가 늦은 답은 먼저 대기 안내로 질문을 닫는다. 이번 말보다 먼저 확인된 그 답만 잇는다.
        let mut text = &answer.text;
        if told.is_some_and(|it| it.waiting)
            && let Some(note) = history.iter().find(|it| {
                it.number > answer.number
                    && it.number < first.number
                    && it.workspace == first.workspace
                    && it.question_number == Some(answer.number)
                    && records::is_note(it)
            })
        {
            text = &note.text;
        }
        let mut before = Before::new(speech, text, shown)?;
        if let Some(told) = told.filter(|_| before.akra.is_some()) {
            before.generations.clone_from(&told.generations);
        }
        Some(before)
    }

    /// 본 프로젝트가 모두 열려 있으면 Akra 의 답에서 가릴 이름이다. 말하기만 한 프로젝트는 화면처럼 이름만 가린다. 장부가 답하지
    /// 않으면 기다리지 않고 없는 것으로 본다.
    fn names(&self, context: &ListenContext, told: &Told, wait: Duration) -> Option<LockedNames> {
        let Some(port) = &context.past else {
            return told.saw.is_empty().then(LockedNames::default);
        };
        let saw = told.saw.clone();
        let generations = told.generations.clone();
        let names = self.records.call(port, wait, move |port| {
            if !saw.is_empty() {
                let locks = Locks::for_listening(Some(port));
                if locks.hides(&saw)
                    || !records::same_sources(&generations, locks.projects()?, &saw)
                {
                    return Ok(None);
                }
            }
            port.locked_names().map(Some)
        });
        names?.ok()?
    }
}

/// 이 답이 들은 사람의 말이다. 단추로 고른 말의 글은 프로젝트의 이름이므로 그 단추가 묻던 말이다.
fn asked(history: &[Said], answer: &Said) -> String {
    let asked = history
        .iter()
        .filter(|it| answer.answers.contains(&it.number));
    let asked = asked.filter_map(|it| Question::of(history, it));
    asked.map(|it| it.text).collect::<Vec<_>>().join("\n")
}
