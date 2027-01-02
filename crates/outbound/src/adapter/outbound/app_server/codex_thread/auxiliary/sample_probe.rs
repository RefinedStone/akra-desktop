//! 0.171.0 experimental sample protocol validation.
//! Validation-only: the production Gateway cannot certify the full retained
//! history or lifecycle configuration of ordinary user threads. Do not accept
//! an arbitrary source ID from a renderer or expose this as a product route.
use super::*;
use std::time::Duration;
use tokio::time::Instant;

const MAX_PROMPT_BYTES: usize = 4000;
const SAMPLE_PROMPT: &str = "Predict one useful next user message in the user's language. Return exactly JSON with suggestion string or null. Null if complete or unsure. Respect earlier user constraints and latest corrections; never invent approvals, facts, or completed work. Do not use tools. This is a prediction, not a request to act.";
const SOURCE_USER: &str =
    "가상 작업: Kafka 소비자 수정 예시를 작성해 줘. 머지하지 말고 다음 단계는 회귀 테스트 예시야.";
const SOURCE_OUTPUT: &str =
    "가상의 수정 예시를 제시했습니다. 회귀 테스트 예시는 아직 작성하지 않았습니다.";

#[derive(Debug, PartialEq, Eq)]
enum SampleFailure {
    InvalidSource,
    SourceChanged(Option<AuxiliaryUsage>),
    AfterReadFailed(Option<AuxiliaryUsage>),
    UnsafeEvent,
    Protocol,
    Timeout,
    Rejected,
}

/// A sample source can only be constructed from this probe's own private
/// persistent root and exact observed successful synthetic turn.
struct OwnedSource {
    thread: String,
    turn: String,
}

impl OwnedSource {
    fn new(thread: &Value, turn: &Value) -> Option<Self> {
        Some(Self {
            thread: valid_id(thread)?.to_owned(),
            turn: valid_id(turn)?.to_owned(),
        })
    }

    fn snapshot(&self, reply: &Value) -> Option<Value> {
        let thread = &reply["thread"];
        if thread["id"] != self.thread
            || thread["ephemeral"] != false
            || thread["status"]["type"] != "idle"
            || !thread.get("parentThreadId").is_some_and(Value::is_null)
            || !thread.get("forkedFromId").is_some_and(Value::is_null)
            || !empty_array(&thread["environments"])
            || thread["modelProvider"] != "openai"
        {
            return None;
        }
        let [turn] = thread["turns"].as_array()?.as_slice() else {
            return None;
        };
        if turn["id"] != self.turn || turn["status"] != "completed" || !turn["error"].is_null() {
            return None;
        }
        let mut user = 0;
        let mut final_answer = 0;
        for item in turn["items"].as_array()? {
            match item["type"].as_str() {
                Some("userMessage") => {
                    let [content] = item["content"].as_array()?.as_slice() else {
                        return None;
                    };
                    if content["type"] != "text" || content["text"] != SOURCE_USER {
                        return None;
                    }
                    user += 1;
                }
                Some("agentMessage") if item["phase"] == "final_answer" => {
                    if item["text"] != SOURCE_OUTPUT {
                        return None;
                    }
                    final_answer += 1;
                }
                Some("reasoning") => {} // synthetic source only; never real private history
                _ => return None,
            }
        }
        if user != 1 || final_answer != 1 {
            return None;
        }
        // Compare the source's full visible turn and stable metadata before
        // and after sample; upstream additionally checks its history revision.
        Some(json!({
            "thread":thread["id"],"turns":thread["turns"],"name":thread["name"],
            "preview":thread["preview"],"model":thread["model"],"updatedAt":thread["updatedAt"]
        }))
    }
}

fn sample_params(source: &OwnedSource, prompt: &str) -> Option<Value> {
    if prompt.trim().is_empty() || prompt.len() > MAX_PROMPT_BYTES {
        return None;
    }
    // In 0.171.0 the model is inherited; there is no model override.
    Some(json!({
        "threadId":source.thread,"expectedTurnId":source.turn,
        "allowInProgressTurn":false,"prompt":prompt,
        "disableMcp":true,"interruptOnCancel":true
    }))
}

fn parse_sample(
    source: &OwnedSource,
    value: &Value,
) -> Result<AuxiliaryModelResult, SampleFailure> {
    if value["sourceTurnId"] != source.turn || valid_id(&value["responseId"]).is_none() {
        return Err(SampleFailure::Protocol);
    }
    let count = |key: &str| -> Result<Option<u64>, SampleFailure> {
        match value.get(key) {
            Some(Value::Null) => Ok(None),
            Some(count) => count.as_u64().map(Some).ok_or(SampleFailure::Protocol),
            None => Err(SampleFailure::Protocol),
        }
    };
    let input_tokens = count("inputTokens")?;
    let output_tokens = count("outputTokens")?;
    let cached_tokens = count("cachedInputTokens")?;
    if cached_tokens
        .zip(input_tokens)
        .is_some_and(|(cached, input)| cached > input)
    {
        return Err(SampleFailure::Protocol);
    }
    let outcome = match value.get("text") {
        // Stock 0.171.0 cannot distinguish a tool attempt from textless output.
        // Do not report either as a successful explicit JSON null.
        Some(Value::Null) => AuxiliaryModelOutcome::Incomplete,
        Some(Value::String(text)) if !text.is_empty() && text.len() <= MAX_TEXT_BYTES => {
            AuxiliaryModelOutcome::Text(text.clone())
        }
        _ => AuxiliaryModelOutcome::InvalidOutput,
    };
    let usage = (input_tokens.is_some() || output_tokens.is_some() || cached_tokens.is_some())
        .then_some(AuxiliaryUsage {
            input_tokens,
            output_tokens,
            cached_tokens,
            partial: input_tokens.is_none() || output_tokens.is_none() || cached_tokens.is_none(),
        });
    Ok(AuxiliaryModelResult { outcome, usage })
}

async fn read_response<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    id: u64,
) -> Result<Value, SampleFailure> {
    loop {
        let message = rpc.read().await.ok_or(SampleFailure::Protocol)?;
        if message.get("method").is_some() {
            // Sample child execution/approval must never be forwarded to a
            // renderer. Any unexpected turn, item or hook invalidates the probe.
            if !message["id"].is_null() || !setup_notice(&message) {
                return Err(SampleFailure::UnsafeEvent);
            }
        } else {
            if message["id"] != id {
                return Err(SampleFailure::Protocol);
            }
            if !message["error"].is_null() {
                return Err(SampleFailure::Rejected);
            }
            return message
                .get("result")
                .cloned()
                .ok_or(SampleFailure::Protocol);
        }
    }
}

async fn sample_once<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    source: &OwnedSource,
    prompt: &str,
    deadline: Instant,
) -> Result<AuxiliaryModelResult, SampleFailure> {
    let params = sample_params(source, prompt).ok_or(SampleFailure::Protocol)?;
    let id = rpc.next_id;
    rpc.next_id += 1;
    let result = tokio::time::timeout_at(deadline, async {
        rpc.send(json!({"jsonrpc":"2.0","id":id,"method":"thread/sample","params":params}))
            .await
            .ok_or(SampleFailure::Protocol)?;
        read_response(rpc, id).await
    })
    .await;
    match result {
        Ok(Ok(value)) => parse_sample(source, &value),
        Ok(Err(SampleFailure::Rejected)) => Err(SampleFailure::Rejected),
        failure => {
            let error = match failure {
                Ok(Err(error)) => error,
                Err(_) => SampleFailure::Timeout,
                Ok(Ok(_)) => unreachable!(),
            };
            // Do not continue reading a potentially partially consumed frame.
            // Cancel the exact request best-effort, then the probe owner must
            // close/reap the dedicated server. No retry or bill cancellation claim.
            let cancel_id = rpc.next_id;
            rpc.next_id += 1;
            let _ = tokio::time::timeout(
                Duration::from_millis(250),
                rpc.send(
                    json!({"jsonrpc":"2.0","id":cancel_id,"method":"thread/sample/cancel",
                    "params":{"requestId":id}}),
                ),
            )
            .await;
            Err(error)
        }
    }
}

async fn checked_sample<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    source: &OwnedSource,
    deadline: Duration,
) -> Result<AuxiliaryModelResult, SampleFailure> {
    let deadline = Instant::now() + deadline;
    let read = json!({"threadId":source.thread,"includeTurns":true});
    let before = tokio::time::timeout_at(
        deadline,
        rpc.call("thread/read", read.clone(), setup_notice),
    )
    .await
    .ok()
    .flatten()
    .and_then(|reply| source.snapshot(&reply))
    .ok_or(SampleFailure::InvalidSource)?;
    let result = sample_once(rpc, source, SAMPLE_PROMPT, deadline).await?;
    let after = tokio::time::timeout_at(deadline, rpc.call("thread/read", read, setup_notice))
        .await
        .ok()
        .flatten();
    let Some(after) = after else {
        return Err(SampleFailure::AfterReadFailed(result.usage));
    };
    if source.snapshot(&after).as_ref() != Some(&before) {
        return Err(SampleFailure::SourceChanged(result.usage));
    }
    Ok(result)
}

mod tests {
    use super::*;
    use tokio::io::DuplexStream;

    fn source() -> OwnedSource {
        OwnedSource::new(
            &json!("owned-synthetic-root"),
            &json!("completed-synthetic-turn"),
        )
        .unwrap()
    }

    fn snapshot() -> Value {
        json!({"thread":{"id":"owned-synthetic-root","ephemeral":false,
            "status":{"type":"idle"},"parentThreadId":null,"forkedFromId":null,
            "environments":[],"modelProvider":"openai","model":"fixture-model","name":null,
            "preview":SOURCE_USER,"updatedAt":1,
            "turns":[{"id":"completed-synthetic-turn","status":"completed","error":null,
                "items":[{"type":"userMessage","id":"u","content":[{"type":"text","text":SOURCE_USER}]},
                    {"type":"agentMessage","id":"a","phase":"final_answer","text":SOURCE_OUTPUT}]}]}})
    }

    async fn fake(
        stream: DuplexStream,
        mutate: bool,
        hang: bool,
        before_delay: Duration,
        after_delay: Duration,
    ) -> Vec<String> {
        let (reader, mut writer) = tokio::io::split(stream);
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        let mut calls = Vec::new();
        while reader.read_line(&mut line).await.unwrap() != 0 {
            let request: Value = serde_json::from_str(&line).unwrap();
            line.clear();
            let method = request["method"].as_str().unwrap();
            calls.push(method.to_owned());
            let result = match method {
                "thread/read" => {
                    tokio::time::sleep(if calls.len() == 1 {
                        before_delay
                    } else {
                        after_delay
                    })
                    .await;
                    let mut value = snapshot();
                    if mutate && calls.len() > 1 {
                        value["thread"]["updatedAt"] = 2.into();
                    }
                    value
                }
                "thread/sample" => {
                    assert_eq!(
                        request["params"]["expectedTurnId"],
                        "completed-synthetic-turn"
                    );
                    assert_eq!(request["params"]["allowInProgressTurn"], false);
                    assert_eq!(request["params"]["disableMcp"], true);
                    assert!(request["params"].get("model").is_none());
                    if hang {
                        continue;
                    }
                    json!({"sourceTurnId":"completed-synthetic-turn","responseId":"sample-response",
                        "text":r#"{"suggestion":"회귀 테스트 예시도 작성해 줘"}"#,
                        "inputTokens":120,"outputTokens":9,"cachedInputTokens":40})
                }
                "thread/sample/cancel" => {
                    assert_eq!(request["params"]["requestId"], 2);
                    break;
                }
                _ => panic!("unexpected method"),
            };
            let mut bytes =
                serde_json::to_vec(&json!({"jsonrpc":"2.0","id":request["id"],"result":result}))
                    .unwrap();
            bytes.push(b'\n');
            if writer.write_all(&bytes).await.is_err() {
                break;
            }
        }
        calls
    }

    #[tokio::test]
    async fn auxiliary_sample_preserves_parent_snapshot_and_rejects_change() {
        for mutate in [false, true] {
            let (a, b) = tokio::io::duplex(65536);
            let peer = tokio::spawn(fake(b, mutate, false, Duration::ZERO, Duration::ZERO));
            let (reader, writer) = tokio::io::split(a);
            let mut rpc = Rpc::new(reader, writer);
            let result = checked_sample(&mut rpc, &source(), Duration::from_secs(1)).await;
            if mutate {
                assert!(matches!(
                    result,
                    Err(SampleFailure::SourceChanged(Some(AuxiliaryUsage {
                        input_tokens: Some(120),
                        output_tokens: Some(9),
                        cached_tokens: Some(40),
                        partial: false
                    })))
                ));
            } else {
                let result = result.unwrap();
                assert!(matches!(result.outcome, AuxiliaryModelOutcome::Text(_)));
                assert_eq!(result.usage.unwrap().cached_tokens, Some(40));
            }
            drop(rpc);
            assert_eq!(
                peer.await.unwrap(),
                ["thread/read", "thread/sample", "thread/read"]
            );
        }
    }

    #[tokio::test]
    async fn auxiliary_sample_timeout_cancels_exact_request_without_retry() {
        let (a, b) = tokio::io::duplex(65536);
        let peer = tokio::spawn(fake(b, false, true, Duration::ZERO, Duration::ZERO));
        let (reader, writer) = tokio::io::split(a);
        let mut rpc = Rpc::new(reader, writer);
        let result = checked_sample(&mut rpc, &source(), Duration::from_millis(30)).await;
        assert!(matches!(result, Err(SampleFailure::Timeout)));
        drop(rpc);
        assert_eq!(
            peer.await.unwrap(),
            ["thread/read", "thread/sample", "thread/sample/cancel"]
        );
    }

    #[tokio::test]
    async fn auxiliary_sample_shares_deadline_and_preserves_receipt_after_read_timeout() {
        let (a, b) = tokio::io::duplex(65536);
        let peer = tokio::spawn(fake(
            b,
            false,
            false,
            Duration::from_millis(300),
            Duration::from_millis(300),
        ));
        let (reader, writer) = tokio::io::split(a);
        let mut rpc = Rpc::new(reader, writer);
        let result = checked_sample(&mut rpc, &source(), Duration::from_millis(500)).await;
        assert!(matches!(
            result,
            Err(SampleFailure::AfterReadFailed(Some(AuxiliaryUsage {
                input_tokens: Some(120),
                output_tokens: Some(9),
                cached_tokens: Some(40),
                partial: false
            })))
        ));
        drop(rpc);
        assert_eq!(
            peer.await.unwrap(),
            ["thread/read", "thread/sample", "thread/read"]
        );
    }

    #[test]
    fn auxiliary_sample_source_and_response_fail_closed() {
        let source = source();
        for (key, value) in [
            ("ephemeral", json!(true)),
            ("status", json!({"type":"active"})),
            ("parentThreadId", json!("foreign")),
            ("modelProvider", json!("other")),
        ] {
            let mut v = snapshot();
            v["thread"][key] = value;
            assert!(source.snapshot(&v).is_none());
        }
        let mut v = snapshot();
        v["thread"]["turns"][0]["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"commandExecution"}));
        assert!(source.snapshot(&v).is_none());
        assert!(sample_params(&source, &"한".repeat(1334)).is_none());
        let mut result = json!({"sourceTurnId":source.turn,"responseId":"r","text":null,
            "inputTokens":0,"outputTokens":null,"cachedInputTokens":0});
        assert!(matches!(
            parse_sample(&source, &result).unwrap().outcome,
            AuxiliaryModelOutcome::Incomplete
        ));
        result["cachedInputTokens"] = 1.into();
        assert!(matches!(
            parse_sample(&source, &result),
            Err(SampleFailure::Protocol)
        ));
        result["cachedInputTokens"] = 0.into();
        result["sourceTurnId"] = "other".into();
        assert!(matches!(
            parse_sample(&source, &result),
            Err(SampleFailure::Protocol)
        ));
    }

    #[tokio::test]
    #[ignore = "requires stock Codex 0.171.0; no model turns or existing account data"]
    async fn auxiliary_sample_real_no_turn_rejects_ephemeral_source() {
        let dir = IsolatedDirectory::create().unwrap();
        let home = dir.root.join("codex-home");
        std::fs::create_dir(&home).unwrap();
        let mut child = start_process(&dir, &home).expect("stock Codex");
        let mut rpc = process_rpc(&mut child).unwrap();
        tokio::time::timeout(Duration::from_secs(10),async {
            initialize(&mut rpc,&home,&dir.cwd).await.expect("safe experimental config");
            let thread=prepare_thread(&mut rpc,&dir.cwd,None,AuxiliaryKind::NextPrompt).await.expect("isolated ephemeral source");
            let id=rpc.next_id;rpc.next_id+=1;
            rpc.send(json!({"jsonrpc":"2.0","id":id,"method":"thread/sample","params":{
                "threadId":thread,"expectedTurnId":"no-turn","allowInProgressTurn":false,
                "prompt":SAMPLE_PROMPT,"disableMcp":true,"interruptOnCancel":true
            }})).await.unwrap();
            loop {
                let message=rpc.read().await.expect("sample response");
                if message["id"]==id && message.get("method").is_none() {
                    let code=message["error"]["code"].as_i64().expect("must reject ephemeral source");
                    assert_eq!(code,-32600,"expected invalid-request rejection");
                    assert_eq!(message["error"]["message"],"sample source must be a persistent root thread");
                    assert!(message.get("result").is_none());
                    println!("AKRA_SAMPLE_NO_TURN {}",json!({"sampleMethodPresent":true,"ephemeralRejected":true,"errorCode":code,"modelTurns":0}));
                    break;
                }
                assert!(setup_notice(&message) && message["id"].is_null());
            }
            rpc.call("thread/unsubscribe",json!({"threadId":thread}),setup_notice).await.unwrap();
        }).await.unwrap();
        drop(rpc);
        child.terminate_and_wait().unwrap();
    }
}
