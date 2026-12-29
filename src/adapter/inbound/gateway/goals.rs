//! `goal/*` 요청을 목표 호스트로 보낸다 (#3927). 목표를 실행하는 host 의 접속에서만 받는다. 다른 host 의 메시지는
//! 그대로 중계한다. 이 host 의 대화는 녹화하지 않으므로 목표 요청과 답도 녹화하지 않는다 (plan 25 §3.1).

use std::sync::Arc;

use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::application::port::inbound::goal_host_port::{
    GoalHostPort, GoalRequest, GoalRequestError,
};
use crate::domain::goal::GoalText;

const PREFIX: &str = "goal/";
/// 목표가 바뀌었다는 신호이다 (#3929). 내용은 없다. 클라이언트가 목록을 다시 읽는다.
const CHANGED: &str = r#"{"jsonrpc":"2.0","method":"goal/changed","params":{}}"#;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// 목표를 실행하는 host 의 id 와 그 목표 호스트이다.
pub(super) type GoalRoute = (String, Arc<dyn GoalHostPort>);

#[derive(Deserialize)]
struct WireRequest {
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
}

/// 목표 요청이면 답을 맡고 true 를 돌려준다. 느린 검증이 이 접속의 대화를 막지 않게 따로 처리한다.
pub(super) fn accept(
    goals: &Arc<dyn GoalHostPort>,
    text: &str,
    outbox: &mpsc::Sender<Message>,
) -> bool {
    let Some(request) = parse(text) else {
        return false;
    };
    let (goals, outbox) = (goals.clone(), outbox.clone());
    super::lifecycle::spawn(async move {
        let answer = match GoalRequest::parse(&request.method, request.params) {
            Ok(command) => goals.request(command).await,
            Err(error) => Err(error),
        };
        let reply = reply(request.id, &request.method, answer);
        let _ = outbox.send(Message::text(reply)).await;
    });
    true
}

/// 목표가 바뀔 때마다 이 접속에 알린다.
pub(super) async fn announce(mut changes: BoxStream<'static, ()>, outbox: &mpsc::Sender<Message>) {
    while changes.next().await.is_some() && outbox.send(Message::text(CHANGED)).await.is_ok() {}
}

fn parse(text: &str) -> Option<WireRequest> {
    // 대화 메시지는 클 수 있다. 목표 이름이 없고 이스케이프도 없으면 JSON 을 해석하지 않는다.
    if !text.contains(PREFIX) && !text.contains('\\') {
        return None;
    }
    serde_json::from_str(text)
        .ok()
        .filter(|request: &WireRequest| request.method.starts_with(PREFIX))
}

fn reply(id: Value, method: &str, answer: Result<Value, GoalRequestError>) -> String {
    let (code, message) = match answer {
        Ok(result) => return json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
        Err(GoalRequestError::Refused(reason)) => {
            let (message, own) = GoalText::sent(&reason);
            let mut error = json!({"code": INVALID_PARAMS, "message": message});
            if let Some(own) = own {
                error["data"] = json!({"goalText": own});
            }
            return json!({"jsonrpc":"2.0","id":id,"error":error}).to_string();
        }
        Err(GoalRequestError::Unsupported) => (
            METHOD_NOT_FOUND,
            format!("the ChatGPT PoC host does not support `{method}`"),
        ),
    };
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_goal_requests_leave_the_conversation_relay() {
        for relayed in [
            r#"{"jsonrpc":"2.0","id":1,"method":"turn/start","params":{"input":"goal/control"}}"#,
            r#"{"jsonrpc":"2.0","method":"goal/control","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":2,"result":{"text":"goal/control"}}"#,
            "goal/ is not JSON",
        ] {
            assert!(parse(relayed).is_none(), "{relayed}");
        }
        let request =
            parse(r#"{"id":3,"method":"goal\/control","params":{"action":"list"}}"#).unwrap();
        assert_eq!(request.method, "goal/control");
        assert_eq!(request.params["action"], "list");
    }

    #[test]
    fn a_refusal_of_the_kernel_is_sent_as_a_code_and_english() {
        let refused = GoalRequestError::Refused("목표를 찾을 수 없습니다.".into());
        let reply: Value =
            serde_json::from_str(&reply(json!(4), "goal/control", Err(refused))).unwrap();
        assert_eq!(
            reply["error"],
            json!({"code": INVALID_PARAMS, "message": "The goal was not found.",
                "data": {"goalText": {"code": "goal_not_found"}}})
        );
    }

    #[test]
    fn a_refusal_keeps_the_error_code_of_the_goal_contract() {
        let refused = reply(
            json!(4),
            "goal/plan",
            Err(GoalRequestError::Refused("stale".into())),
        );
        let unknown = reply(json!(5), "goal/nope", Err(GoalRequestError::Unsupported));
        let [refused, unknown] =
            [refused, unknown].map(|text| serde_json::from_str::<Value>(&text).unwrap());
        assert_eq!(refused["error"], json!({"code":-32602,"message":"stale"}));
        assert_eq!(unknown["error"]["code"], json!(-32601));
    }
}
