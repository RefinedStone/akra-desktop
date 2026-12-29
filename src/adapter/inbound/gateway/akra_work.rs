//! dot 에게 던지기와 그 기록이다 (plan 65, #4446). 받아서 일의 호스트를 부르기만 한다. dots 가 꺼져 있으면 호스트가 없고,
//! 요청은 다른 `akra/dots/*` 처럼 모르는 method 이다. 요청과 답에는 방에 보낸 글이 있으므로 녹화하지 않는다 (plan 25 §3.1).
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkHostPort, AkraWorkRequestError, DOTS_LOOK_METHOD, DOTS_THROW_METHOD, DOTS_THROWS_METHOD,
};

const JSON_RPC_METHOD_NOT_FOUND: i64 = -32601;
/// 요청을 거절했다. 이 요청은 dot 에게 아무것도 보내지 않았다.
const REFUSED: i64 = -32000;

#[derive(Deserialize)]
struct Params {
    #[serde(default)]
    params: Value,
}

pub(super) fn is_method(method: &str) -> bool {
    matches!(
        method,
        DOTS_THROW_METHOD | DOTS_THROWS_METHOD | DOTS_LOOK_METHOD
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
        Err(AkraWorkRequestError::Unsupported) => (
            JSON_RPC_METHOD_NOT_FOUND,
            format!("unknown gateway method `{method}`"),
        ),
    };
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string()
}
