//! 로컬 프로젝트 요청은 대화 본문을 담을 수 있다. upstream 과 녹화기를 거치지 않는다.
use std::sync::Arc;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

use crate::application::port::inbound::project_context_port::*;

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

/// 목록은 네트워크 폴더를 읽을 수 있다. 상태 확인을 포함해 동기 호출은 읽기 고리 밖에서 한다.
pub(super) fn spawn_request(
    port: Option<Arc<dyn ProjectContextPort>>,
    local: bool,
    id: Value,
    method: String,
    text: Utf8Bytes,
    outbox: mpsc::Sender<Message>,
) {
    super::lifecycle::spawn(async move {
        let reply = if !local {
            super::router::refuse_kernel_on_remote_host(id, &method)
        } else if let Some(port) = port.filter(|_| is_project_method(&method)) {
            let fallback_id = id.clone();
            super::lifecycle::spawn_blocking(move || {
                let mut reply = json!({"jsonrpc":"2.0","id":id});
                match dispatch(port.as_ref(), &method, &text) {
                    Ok(value) => reply["result"] = value,
                    Err(error) => reply["error"] = error,
                }
                reply.to_string()
            })
            .await
            .unwrap_or_else(|_| {
                super::session::control_error(fallback_id, -32603, "project request failed")
            })
        } else {
            super::session::control_error(id, -32601, "unknown gateway method")
        };
        let _ = outbox.send(Message::text(reply)).await;
    });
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
            Ok(json!(list))
        }
        PROJECT_FIND_METHOD => answer(port.find(params(text)?)),
        PROJECT_LEND_METHOD => answer(port.lend(params(text)?)),
        PROJECT_LENDS_METHOD => answer(port.lends(&params::<LendsRequest>(text)?.attempt_ids)),
        PROJECT_PIECE_PUT_METHOD => answer(port.put_piece(params(text)?)),
        PROJECT_PIECE_EDIT_METHOD => answer(port.edit_piece(params(text)?)),
        PROJECT_PIECE_PIN_METHOD => answer(port.pin_piece(params(text)?)),
        PROJECT_PIECE_DELETE_METHOD => answer(port.delete_piece(params(text)?)),
        PROJECT_LOCK_METHOD => answer(port.lock(params(text)?)),
        PROJECT_FORGET_METHOD => answer(port.forget(params(text)?)),
        PROJECT_CLEAR_INDEX_METHOD => answer(port.clear_index(params(text)?)),
        _ => Err(json!({"code":-32601,"message":"unknown gateway method"})),
    }
}
