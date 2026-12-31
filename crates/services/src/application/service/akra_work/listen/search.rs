//! 지금 찾은 기록으로 모자란 말은 봇이 낸 검색어로 다시 찾아 한 번 더 듣는다 (plan 65 §2.5, #4591). 이때만 토막을 더
//! 받는다. 잠금은 찾기의 것 그대로이다. 검색어는 찾는 데만 쓰고 봇에게 다시 보내지 않는다.
use std::collections::HashMap;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::{Action, Message, Turn, records};
use crate::application::port::inbound::project_context_port::*;
use crate::domain::project_context::{ContextStatus, ForgottenProject, Piece, Project};

/// 한 번 더 찾을 때의 낱말의 수와 한 낱말의 글자 수이다. 넘는 것은 버린다.
const MAX_TERMS: usize = 8;
const MAX_TERM_CHARS: usize = 40;

/// 다시 찾을 수 있는 말이 있을 때만 `records::instructions` 의 뒤에 붙인다.
pub(super) const RULE: &str = " search: 지난 일을 물었는데 records가 모자라 talk로 모른다고 답한 말만 적는다. number에 그 말의 번호를, terms에 다시 찾을 낱말을 적는다. 코드가 사람의 말 대신 terms로만 지난 기록을 찾아 한 번 더 묻는다. 그 일을 이야기할 때 썼을 만한 낱말을 한 칸에 하나씩 8개까지 적는다. 말의 핵심 낱말, 뜻이 같은 다른 낱말, 영어 이름을 함께 적고 조사와 흔한 말은 뺀다. cards나 records로 답했거나, 지난 일을 물은 말이 아니거나, 어느 프로젝트인지 물을 때는 search를 비운다.";

/// 다시 들을 때만 `records::instructions` 의 뒤에 붙인다. 더 주는 토막은 다른 프로젝트의 것일 수 있다.
pub(super) const MORE: &str = " excerpts에는 여러 프로젝트의 글이 섞여 있다. project가 그 글의 프로젝트이다. 말이 가리키는 프로젝트의 글을 먼저 쓴다. 다른 프로젝트의 글을 한 가지 일로 잇지 않는다. 다른 프로젝트의 글로 답하면 reply에 그 프로젝트의 name을 함께 적는다.";

// 답의 모양이다. 읽는 것은 `again` 이 한다. `///` 로 적으면 봇에게도 간다.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
#[allow(dead_code)]
pub(super) struct Answer {
    turns: Vec<records::Turn>,
    search: Vec<Search>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Search {
    number: u64,
    #[schemars(
        length(min = 1, max = MAX_TERMS),
        inner(length(min = 1, max = MAX_TERM_CHARS))
    )]
    terms: Vec<String>,
}

/// 찾을 말마다 그 말의 검색어이다. 한 답이 여러 말을 함께 들어도 섞지 않는다.
pub(super) type Terms = HashMap<String, Vec<String>>;

/// 다시 찾을 검색어이다. 비었으면 지금의 답으로 끝낸다. 언제 다시 부르는지는 여기서만 정한다: 처음부터 두 번 부르려면
/// `Reply` 도 답하지 않은 것으로 보고 `RULE` 에서 늘 적게 한다. 한 말에 많아야 두 번인 것은 부르는 쪽이 지킨다.
pub(super) fn again(turn: &Turn, search: &[Value], messages: &[Message]) -> Terms {
    let answered = match turn.action {
        Action::Reply => !turn.cites.is_empty(),
        // 어느 프로젝트인지 묻는 것은 더 찾아서 풀 일이 아니다.
        Action::Talk => turn.more.asks,
        Action::Decide | Action::Plan => true,
    };
    let mut again = Terms::new();
    if answered {
        return again;
    }
    let asked: Vec<_> = search
        .iter()
        .filter_map(|it| Search::deserialize(it).ok())
        .collect();
    for message in messages.iter().filter(|it| turn.heard.contains(&it.number)) {
        let words = asked.iter().filter(|it| it.number == message.number);
        let mut terms: Vec<String> = Vec::new();
        for word in words.flat_map(|it| &it.terms).map(|it| it.trim()) {
            let fits = !word.is_empty() && word.chars().count() <= MAX_TERM_CHARS;
            if fits && !terms.iter().any(|it| it == word) {
                terms.push(word.to_owned());
            }
        }
        terms.truncate(MAX_TERMS);
        if !terms.is_empty() {
            again.insert(message.speech().to_owned(), terms);
        }
    }
    again
}

/// 찾을 때만 검색어를 더하고 토막을 더 받는 맥락이다. 나머지는 그대로 전한다.
/// shortcut: `Reader::read` 가 검색어를 받지 않아 port 를 감싼다. `records.rs` 의 다른 고침이 합쳐지면 인자로 바꾼다.
struct Wider {
    past: Arc<dyn ProjectContextPort>,
    terms: Terms,
}

pub(super) fn wider(
    past: &Arc<dyn ProjectContextPort>,
    terms: Option<&Terms>,
) -> Arc<dyn ProjectContextPort> {
    match terms {
        None => past.clone(),
        Some(terms) => Arc::new(Wider {
            past: past.clone(),
            terms: terms.clone(),
        }),
    }
}

impl ProjectContextPort for Wider {
    fn find(&self, request: FindRequest) -> ContextResult<FindResponse> {
        // 검색어를 내지 않은 말은 처음처럼 그 말의 낱말로 찾는다.
        let Some(terms) = self.terms.get(&request.query).cloned() else {
            return self.past.find(request);
        };
        self.past.find_more(FindRequest { terms, ..request })
    }
    fn find_more(&self, request: FindRequest) -> ContextResult<FindResponse> {
        self.past.find_more(request)
    }
    fn status(&self) -> ContextResult<ContextStatus> {
        self.past.status()
    }
    fn configure(&self, request: ConfigureRequest) -> ContextResult<ContextStatus> {
        self.past.configure(request)
    }
    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus> {
        self.past.set_reading(reading)
    }
    fn set_claude(&self, reading: bool) -> ContextResult<ContextStatus> {
        self.past.set_claude(reading)
    }
    fn list(&self) -> ContextResult<ListResponse> {
        self.past.list()
    }
    fn known(&self) -> ContextResult<Vec<Project>> {
        self.past.known()
    }
    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
        self.past.lend(request)
    }
    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse> {
        self.past.lends(attempt_ids)
    }
    fn put_piece(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        self.past.put_piece(request)
    }
    fn edit_piece(&self, request: EditPieceRequest) -> ContextResult<Piece> {
        self.past.edit_piece(request)
    }
    fn pin_piece(&self, request: PinPieceRequest) -> ContextResult<Piece> {
        self.past.pin_piece(request)
    }
    fn delete_piece(&self, request: DeletePieceRequest) -> ContextResult<Empty> {
        self.past.delete_piece(request)
    }
    fn lock(&self, request: LockRequest) -> ContextResult<Project> {
        self.past.lock(request)
    }
    fn forget(&self, request: ForgetRequest) -> ContextResult<ForgottenProject> {
        self.past.forget(request)
    }
    fn clear_index(&self, request: ClearIndexRequest) -> ContextResult<ContextStatus> {
        self.past.clear_index(request)
    }
}
