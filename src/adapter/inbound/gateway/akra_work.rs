//! Akra 대화 장부와 dot 시도를 Gateway 의 일 호스트에 보낸다.
//! 호스트가 없으면 모르는 method 이고, 대화나 dot 방의 글은 녹화하지 않는다.
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkHostPort, AkraWorkRequestError, DOTS_LOOK_METHOD, DOTS_THROW_METHOD,
    DOTS_THROWS_METHOD, WORK_ANSWER_METHOD, WORK_LISTEN_METHOD, WORK_PREPARE_METHOD,
    WORK_READ_METHOD, WORK_SAY_METHOD, WORK_STOP_METHOD, WORK_WATCH_METHOD,
};

const JSON_RPC_METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
/// 기존 dot 거절 또는 결과를 확인할 수 없는 작업 오류이다.
const REFUSED: i64 = -32000;

#[derive(Deserialize)]
struct Params {
    #[serde(default)]
    params: Value,
}

pub(super) fn is_method(method: &str) -> bool {
    matches!(
        method,
        DOTS_THROW_METHOD
            | DOTS_THROWS_METHOD
            | DOTS_LOOK_METHOD
            | WORK_ANSWER_METHOD
            | WORK_LISTEN_METHOD
            | WORK_READ_METHOD
            | WORK_SAY_METHOD
            | WORK_PREPARE_METHOD
            | WORK_WATCH_METHOD
            | WORK_STOP_METHOD
    )
}

/// 접속의 읽기 고리는 기다리지 않는다. 클라이언트가 떠나도 요청은 끝까지 간다.
pub(super) fn spawn_request(
    host: Arc<dyn AkraWorkHostPort>,
    id: Value,
    method: String,
    text: &str,
    outbox: mpsc::Sender<Message>,
) {
    let params = serde_json::from_str::<Params>(text).map_or(Value::Null, |request| request.params);
    super::lifecycle::spawn(async move {
        let answer = host.request(method.clone(), params).await;
        let _ = outbox.send(Message::text(reply(id, &method, answer))).await;
    });
}

fn reply(id: Value, method: &str, answer: Result<Value, AkraWorkRequestError>) -> String {
    let (code, message) = match answer {
        Ok(result) => return json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
        Err(AkraWorkRequestError::Refused(reason)) => (REFUSED, reason),
        Err(AkraWorkRequestError::InvalidParams(reason)) => (INVALID_PARAMS, reason),
        Err(AkraWorkRequestError::Unsupported) => (
            JSON_RPC_METHOD_NOT_FOUND,
            format!("unknown gateway method `{method}`"),
        ),
    };
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string()
}
