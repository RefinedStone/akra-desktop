//! 로컬 프로젝트 요청은 대화 본문을 담을 수 있다. upstream 과 녹화기를 거치지 않는다.
use std::sync::Arc;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

use crate::application::port::inbound::project_context_port::*;
use crate::domain::project_context::locked_names::LockedNames;

pub(super) const PREFIX: &str = "akra/project/";

/// Serde 는 배열도 구조체의 필드 순서로 읽는다. 라우터가 일괄 요청의 첫 항목을
/// 일반 요청의 id 로 받아 녹화하기 전에 검사한다. 본문 속의 예시는 검사하지 않는다.
pub(super) fn malformed_frame(text: &str) -> bool {
    if !text.contains(PREFIX) && !text.contains(r"\/") && !text.contains(r"\u") {
        return false;
    }
    #[derive(Deserialize)]
    struct Frame {
        #[serde(rename = "id")]
        _id: Option<serde::de::IgnoredAny>,
        method: Option<String>,
    }
    if text.trim_start().starts_with('[') {
        return serde_json::from_str::<Vec<Frame>>(text).map_or(true, |batch| {
            batch.iter().any(|frame| {
                frame
                    .method
                    .as_deref()
                    .is_some_and(|name| name.starts_with(PREFIX))
            })
        });
    }
    // 중복 id 나 method 로 일반 전달 경로에 빠지는 요청도 거절한다.
    serde_json::from_str::<Frame>(text).is_err()
}

/// 바꾸지 않는 요청이다. 목록이 찾은 프로젝트를 적는 것은 모으기의 `shutdown` 이 막는다.
fn only_reads(method: &str) -> bool {
    matches!(
        method,
        PROJECT_STATUS_METHOD | PROJECT_LIST_METHOD | PROJECT_FIND_METHOD | PROJECT_LENDS_METHOD
    )
}

/// 한꺼번에 도는 읽기의 상한이다. 멈춘 폴더를 기다리는 목록을 다시 물어도 스레드가 끝없이 늘지 않는다.
static READS: Semaphore = Semaphore::const_new(64);

/// Tokio 의 블로킹 작업이 아니다: 그러면 프로세스의 끝이 느린 읽기를 기다린다. 핸들은 버린다. 자리가 없으면 읽지 않는다.
pub(super) async fn read_apart(
    places: &'static Semaphore,
    read: impl FnOnce() -> String + Send + 'static,
) -> Option<String> {
    let place = places.try_acquire().ok()?;
    let (answered, answer) = oneshot::channel();
    let work = move || {
        let _place = place;
        let _ = answered.send(read());
    };
    // 스레드를 만들지 못했거나 읽다가 멈췄으면 보내는 쪽이 사라진다.
    let _ = std::thread::Builder::new()
        .name("akra-context-read".into())
        .spawn(work);
    answer.await.ok()
}

/// 목록은 네트워크 폴더를 읽을 수 있다. 상태 확인을 포함해 동기 호출은 읽기 고리 밖에서 한다.
/// 접속이 끝난 뒤의 읽기는 접속도 Gateway 도 붙잡지 않는다: 대화가 많으면 목록은 여러 초 걸리고, 그동안 `--stop` 이
/// 거절된다. 쓰기는 끝날 때까지 붙잡는다.
pub(super) fn spawn_request(
    port: Option<Arc<dyn ProjectContextPort>>,
    local: bool,
    id: Value,
    method: String,
    text: Utf8Bytes,
    outbox: mpsc::Sender<Message>,
) {
    let reads = only_reads(&method);
    let waiting = outbox.downgrade();
    let held = (!reads).then_some(outbox);
    let request = async move {
        let reply = if !local {
            super::router::refuse_kernel_on_remote_host(id, &method)
        } else if let Some(port) = port.filter(|_| is_project_method(&method)) {
            let fallback_id = id.clone();
            let answer = move || {
                let mut reply = json!({"jsonrpc":"2.0","id":id});
                match dispatch(port.as_ref(), &method, &text) {
                    Ok(value) => reply["result"] = value,
                    Err(error) => reply["error"] = error,
                }
                reply.to_string()
            };
            let reply = if reads {
                read_apart(&READS, answer).await
            } else {
                super::lifecycle::spawn_blocking(answer).await.ok()
            };
            reply.unwrap_or_else(|| {
                super::session::control_error(fallback_id, -32603, "project request failed")
            })
        } else {
            super::session::control_error(id, -32601, "unknown gateway method")
        };
        if let Some(outbox) = held.or_else(|| waiting.upgrade()) {
            let _ = outbox.send(Message::text(reply)).await;
        }
    };
    if reads {
        tokio::spawn(request);
    } else {
        super::lifecycle::spawn(request);
    }
}

fn params<T: DeserializeOwned>(text: &str) -> Result<T, Value> {
    #[derive(Deserialize)]
    struct Request<T> {
        params: T,
    }
    serde_json::from_str::<Request<T>>(text)
        .map(|request| request.params)
        .map_err(|_| json!({"code":-32602,"message":"invalid project parameters"}))
}

fn answer<T: serde::Serialize>(result: ContextResult<T>) -> Result<Value, Value> {
    result.map(|value| json!(value)).map_err(port_error)
}

fn port_error(error: ProjectContextError) -> Value {
    match error {
        ProjectContextError::Storage(_) => json!({"code":-32603,"message":"project storage error"}),
        _ => json!({"code":-32000,"message":error.to_string()}),
    }
}

fn dispatch(port: &dyn ProjectContextPort, method: &str, text: &str) -> Result<Value, Value> {
    if !available_when_disabled(method) && !port.status().map_err(port_error)?.enabled {
        return Err(port_error(ProjectContextError::Disabled));
    }
    match method {
        PROJECT_STATUS_METHOD => {
            params::<Empty>(text)?;
            answer(port.status())
        }
        PROJECT_CONFIGURE_METHOD => answer(port.configure(params(text)?)),
        PROJECT_READING_METHOD => {
            answer(port.set_reading(params::<SetReadingRequest>(text)?.reading))
        }
        PROJECT_CLAUDE_METHOD => answer(port.set_claude(params::<SetClaudeRequest>(text)?.read)),
        PROJECT_LIST_METHOD => {
            params::<Empty>(text)?;
            let enabled = port.status().map_err(port_error)?.enabled;
            let mut list = port.list().map_err(port_error)?;
            if !enabled {
                list.pieces.clear();
            }
            let names = list.locked_names(None, &[]);
            for listed in &mut list.pieces {
                names.hide_quote(&mut listed.piece);
            }
            Ok(json!(list))
        }
        PROJECT_FIND_METHOD => answer(port.find(params(text)?)),
        PROJECT_LEND_METHOD => answer(port.lend(params(text)?)),
        PROJECT_LENDS_METHOD => {
            let request: LendsRequest = params(text)?;
            let mut lent = port.lends(&request.attempt_ids).map_err(port_error)?;
            // 빌려준 뒤에 잠갔을 수 있다.
            let names = LockedNames::new(&port.known().map_err(port_error)?, None, &[]);
            for lend in &mut lent.lends {
                names.hide(&mut lend.piece);
            }
            Ok(json!(lent))
        }
        PROJECT_PIECE_PUT_METHOD => answer(port.put_piece(params(text)?)),
        PROJECT_PIECE_EDIT_METHOD => answer(port.edit_piece(params(text)?)),
        PROJECT_PIECE_PIN_METHOD => answer(port.pin_piece(params(text)?)),
        PROJECT_PIECE_DELETE_METHOD => answer(port.delete_piece(params(text)?)),
        PROJECT_LOCK_METHOD => answer(port.lock(params(text)?)),
        PROJECT_FORGET_METHOD => answer(port.forget(params(text)?)),
        PROJECT_CLEAR_INDEX_METHOD => answer(port.clear_index(params(text)?)),
        PROJECT_MODEL_METHOD => answer(port.model(params(text)?)),
        _ => Err(json!({"code":-32601,"message":"unknown gateway method"})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::project_context::{Lend, Project, ReadPiece, SourceKind};
    use crate::test_utils::project_context::FakeProjectContext;

    /// 잠그기 전에 적은 글이다. 장부에는 그대로 있다.
    #[test]
    fn the_screen_gets_no_locked_name_from_a_stored_quote_or_an_earlier_loan() {
        let context = FakeProjectContext::from_fixture();
        {
            let mut state = context.state.lock().unwrap();
            state.status.enabled = true;
            let mut other = state.listed.projects[0].clone();
            other.project = Project {
                id: "project-secret".into(),
                name: "sample-secret".into(),
                aliases: vec![],
                places: vec![],
                locked: true,
                ..other.project
            };
            state.listed.projects.push(other);
            let piece = &mut state.listed.pieces[0].piece;
            piece.source_kind = SourceKind::Talk;
            piece.text = "sample-secret 처럼 한다".into();
            let lent = Lend {
                work_id: "w-1".into(),
                attempt_id: "a-1".into(),
                piece: ReadPiece::from(&*piece),
                at: 1,
            };
            state.lends.push(lent);
        }
        let ask = |method, params: Value| {
            let answer = dispatch(&context, method, &json!({"params":params}).to_string());
            answer.unwrap()
        };
        let list = ask(PROJECT_LIST_METHOD, json!({}));
        assert_eq!(
            list["pieces"][0]["piece"]["text"],
            "(잠긴 프로젝트) 처럼 한다"
        );
        let lent = ask(PROJECT_LENDS_METHOD, json!({"attemptIds":["a-1"]}));
        assert_eq!(
            lent["lends"][0]["piece"]["text"],
            "(잠긴 프로젝트) 처럼 한다"
        );
        let last = context.state.lock().unwrap().listed.projects.len() - 1;
        context.state.lock().unwrap().listed.projects[last]
            .project
            .locked = false;
        let list = ask(PROJECT_LIST_METHOD, json!({}));
        assert_eq!(
            list["pieces"][0]["piece"]["text"],
            "sample-secret 처럼 한다"
        );
    }
}
