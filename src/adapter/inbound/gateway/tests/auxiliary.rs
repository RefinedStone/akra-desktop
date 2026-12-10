use super::*;
use crate::application::port::outbound::auxiliary_model_port::{
    AuxiliaryCapabilities, AuxiliaryKind, AuxiliaryModelOutcome, AuxiliaryModelPort,
    AuxiliaryModelResult, AuxiliaryUsage, AuxiliaryUsageProgress,
};
use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicUsize, Ordering};

struct FakeModel(AtomicUsize);
impl AuxiliaryModelPort for FakeModel {
    fn capabilities(&self) -> AuxiliaryCapabilities {
        AuxiliaryCapabilities {
            title: true,
            next_prompt: true,
            ..Default::default()
        }
    }
    fn complete<'a>(
        &'a self,
        kind: AuxiliaryKind,
        _: String,
        _: AuxiliaryUsageProgress,
    ) -> BoxFuture<'a, Option<AuxiliaryModelResult>> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            Some(AuxiliaryModelResult {
                outcome: AuxiliaryModelOutcome::Text(
                    match kind {
                        AuxiliaryKind::Title => r#"{"title":"candidate-private-fixture"}"#,
                        AuxiliaryKind::NextPrompt => r#"{"suggestion":"run regression checks"}"#,
                    }
                    .to_owned(),
                ),
                usage: Some(AuxiliaryUsage {
                    input_tokens: Some(20),
                    output_tokens: Some(4),
                    cached_tokens: None,
                    partial: false,
                }),
            })
        })
    }
}

struct ScriptedUpstream(Arc<EchoUpstream>);
impl GatewayUpstreamPort for ScriptedUpstream {
    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        let (gateway, upstream) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
        tokio::spawn(async move {
            let mut ws =
                tokio_tungstenite::accept_async_with_config(upstream, Some(websocket_config()))
                    .await
                    .unwrap();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(text.as_str()).unwrap();
                let result = match request["method"].as_str() {
                    Some("thread/start") => {
                        json!({"thread":{"id":"t","name":null,"preview":"","ephemeral":false}})
                    }
                    Some("turn/start") => json!({"turn":{"id":"u"}}),
                    _ => panic!("unexpected upstream request"),
                };
                if ws
                    .send(Message::text(
                        json!({"jsonrpc":"2.0","id":request["id"],"result":result}).to_string(),
                    ))
                    .await
                    .is_err()
                {
                    break;
                }
                if request["method"] == "turn/start" {
                    let end = json!({"jsonrpc":"2.0","method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":[{"id":"user","type":"userMessage","content":[{"type":"text","text":"fix Kafka","text_elements":[]}]},{"id":"a","type":"agentMessage","phase":"final_answer","text":"done"}]}}});
                    if ws.send(Message::text(end.to_string())).await.is_err() {
                        break;
                    }
                }
            }
        });
        Ok(Box::new(gateway))
    }
    fn snapshot(&self) -> GatewayUpstreamSnapshot {
        self.0.snapshot()
    }
    fn generation(&self) -> watch::Receiver<u64> {
        self.0.generation()
    }
    fn shutdown(&self) {}
}

async fn connect(
    service: Arc<ConversationAuxiliary>,
    recorder: Option<Arc<super::super::recorder::GatewayRecorder>>,
    remote: bool,
) -> (
    WebSocketStream<DuplexStream>,
    tokio::task::JoinHandle<Result<()>>,
) {
    let (client, gateway) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
    let session = tokio::spawn(run_session(
        gateway,
        GatewayHosts::new(
            Arc::new(ScriptedUpstream(EchoUpstream::new(true))),
            vec![("cloud".to_owned(), EchoUpstream::new(true))],
        ),
        Arc::new(crate::composition::repository_kernel::RepositoryKernelRegistry::default()),
        super::super::session::GatewayServices {
            auxiliary: Some(service),
            ..Default::default()
        },
        recorder,
    ));
    let url = if remote {
        "ws://localhost/host/cloud"
    } else {
        "ws://localhost/"
    };
    let (ws, _) =
        tokio_tungstenite::client_async_with_config(url, client, Some(websocket_config()))
            .await
            .unwrap();
    (ws, session)
}

#[tokio::test]
async fn auxiliary_wire_rejects_unobserved_remote_and_malformed_sources_without_recording() {
    let folder = KernelTestFolder::new("auxiliary-privacy");
    let recording = folder.path.join("recordings");
    let recorder = Arc::new(super::super::recorder::GatewayRecorder::create(&recording).unwrap());
    let model = Arc::new(FakeModel(AtomicUsize::new(0)));
    let service = Arc::new(ConversationAuxiliary::new(model.clone()));
    let (mut ws, session) = connect(service.clone(), Some(recorder), false).await;
    let request =
        json!({"kind":"title","threadId":"t","turnId":"u","user":"fix Kafka","assistant":null});
    let bad = json!({"kind":"title","threadId":"t","turnId":"u","user":"unobserved-private-fixture","assistant":null});
    assert_eq!(
        kernel_request(&mut ws, "forged", "akra/auxiliary/generate", bad.clone()).await["result"]["status"],
        "ineligible"
    );
    for raw in [
        r#"{"id":"batch","method":"akra/auxiliary/generate","method":"thread/list","params":{"user":"unobserved-private-fixture"}}"#.to_owned(),
        r#"[{"id":"batch","method":"akra/auxiliary/generate","params":{"user":"unobserved-private-fixture"}}]"#.to_owned(),
    ] {
        ws.send(Message::text(raw)).await.unwrap();
        assert_eq!(next_json_matching(&mut ws, |message| message["error"]["code"] == -32602).await["error"]["code"], -32602);
    }
    let mut oversized = request.clone();
    oversized["user"] = json!("x".repeat(25 * 1024));
    assert!(
        kernel_request(&mut ws, "large", "akra/auxiliary/generate", oversized).await["error"]
            .is_object()
    );
    assert_eq!(model.0.load(Ordering::SeqCst), 0);
    kernel_request(&mut ws, "new", "thread/start", json!({})).await;
    kernel_request(
        &mut ws,
        "start",
        "turn/start",
        json!({"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}),
    )
    .await;
    next_json_matching(&mut ws, |message| message["method"] == "turn/completed").await;
    assert_eq!(
        kernel_request(&mut ws, "wrong", "akra/auxiliary/generate", bad).await["result"]["status"],
        "ineligible"
    );
    let accepted =
        kernel_request(&mut ws, "title", "akra/auxiliary/generate", request.clone()).await;
    assert_eq!(accepted["result"]["candidate"], "candidate-private-fixture");
    assert_eq!(
        kernel_request(
            &mut ws,
            "repeat",
            "akra/auxiliary/generate",
            request.clone()
        )
        .await["result"]["status"],
        "ineligible"
    );
    let next = json!({"kind":"nextPrompt","threadId":"t","turnId":"u","user":"fix Kafka","assistant":"done"});
    assert_eq!(
        kernel_request(&mut ws, "next", "akra/auxiliary/generate", next).await["result"]["candidate"],
        "run regression checks"
    );
    let usage = kernel_request(&mut ws, "usage", "akra/auxiliary/usage", json!({})).await;
    assert_eq!(usage["result"]["scope"], "gatewayProcess");
    assert_eq!(usage["result"]["title"]["requests"], 4);
    assert_eq!(usage["result"]["title"]["providerEntries"], 1);
    assert_eq!(usage["result"]["title"]["outcomes"]["candidate"], 1);
    assert_eq!(usage["result"]["title"]["outcomes"]["ineligible"], 3);
    assert_eq!(
        usage["result"]["nextPrompt"]["inputTokens"]["knownTotal"],
        20
    );
    assert!(usage["result"]["nextPrompt"]["cachedTokens"]["knownTotal"].is_null());
    assert!(
        kernel_request(
            &mut ws,
            "invalid-usage",
            "akra/auxiliary/usage",
            json!({"unexpected":"private-usage-canary"})
        )
        .await["error"]
            .is_object()
    );
    ws.close(None).await.unwrap();
    drop(ws);
    tokio::time::timeout(TEST_TIMEOUT, session)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let recorded: String = std::fs::read_dir(&recording)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(recorded.contains("turn/start"));
    for private in [
        "akra/auxiliary/generate",
        "candidate-private-fixture",
        "unobserved-private-fixture",
        "run regression checks",
        "akra/auxiliary/usage",
        "private-usage-canary",
    ] {
        assert!(!recorded.contains(private));
    }
    let (mut remote, remote_session) = connect(service.clone(), None, true).await;
    assert!(
        kernel_request(&mut remote, "remote", "akra/auxiliary/generate", request).await["error"]
            .is_object()
    );
    assert!(
        kernel_request(&mut remote, "usage", "akra/auxiliary/usage", json!({})).await["error"]
            .is_object()
    );
    remote.close(None).await.unwrap();
    drop(remote);
    tokio::time::timeout(TEST_TIMEOUT, remote_session)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(model.0.load(Ordering::SeqCst), 2);
}

struct HeldModel {
    entered: tokio::sync::Notify,
    calls: AtomicUsize,
}

impl AuxiliaryModelPort for HeldModel {
    fn capabilities(&self) -> AuxiliaryCapabilities {
        AuxiliaryCapabilities {
            title: true,
            next_prompt: true,
            ..Default::default()
        }
    }
    fn complete<'a>(
        &'a self,
        _: AuxiliaryKind,
        _: String,
        progress: AuxiliaryUsageProgress,
    ) -> BoxFuture<'a, Option<AuxiliaryModelResult>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            progress.report(AuxiliaryUsage {
                input_tokens: Some(120),
                output_tokens: Some(4),
                cached_tokens: None,
                partial: true,
            });
            progress.report(AuxiliaryUsage {
                input_tokens: Some(120),
                output_tokens: Some(4),
                cached_tokens: None,
                partial: true,
            });
            self.entered.notify_one();
            // Deliberately never returns; closing the originating WebSocket
            // must drop the local future and its observation ticket.
            std::future::pending().await
        })
    }
}

async fn accept_fixture_turn(ws: &mut WebSocketStream<DuplexStream>) {
    kernel_request(ws, "new", "thread/start", json!({})).await;
    kernel_request(
        ws,
        "start",
        "turn/start",
        json!({"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}),
    )
    .await;
    next_json_matching(ws, |message| message["method"] == "turn/completed").await;
}

#[tokio::test]
async fn auxiliary_wire_shared_process_counts_busy_and_connection_cancelled() {
    let model = Arc::new(HeldModel {
        entered: tokio::sync::Notify::new(),
        calls: AtomicUsize::new(0),
    });
    let service = Arc::new(ConversationAuxiliary::new(model.clone()));
    let (mut first, first_session) = connect(service.clone(), None, false).await;
    let (mut second, second_session) = connect(service, None, false).await;
    accept_fixture_turn(&mut first).await;
    accept_fixture_turn(&mut second).await;
    let title =
        json!({"kind":"title","threadId":"t","turnId":"u","user":"fix Kafka","assistant":null});
    first
        .send(Message::text(
            json!({"jsonrpc":"2.0","id":"held","method":"akra/auxiliary/generate","params":title})
                .to_string(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(TEST_TIMEOUT, model.entered.notified())
        .await
        .unwrap();
    let next = json!({"kind":"nextPrompt","threadId":"t","turnId":"u","user":"fix Kafka","assistant":"done"});
    assert_eq!(
        kernel_request(&mut second, "busy", "akra/auxiliary/generate", next).await["result"]["status"],
        "busy"
    );
    assert_eq!(
        kernel_request(&mut second, "duplicate", "akra/auxiliary/generate", title).await["result"]
            ["status"],
        "alreadyAttempted"
    );
    let usage = kernel_request(&mut second, "before", "akra/auxiliary/usage", json!({})).await;
    assert_eq!(usage["result"]["title"]["requests"], 2);
    assert_eq!(usage["result"]["title"]["providerEntries"], 1);
    assert_eq!(usage["result"]["title"]["settledProviderEntries"], 0);
    assert_eq!(usage["result"]["title"]["outcomes"]["alreadyAttempted"], 1);
    assert_eq!(usage["result"]["nextPrompt"]["outcomes"]["busy"], 1);
    first.close(None).await.unwrap();
    drop(first);
    tokio::time::timeout(TEST_TIMEOUT, first_session)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let settled = tokio::time::timeout(TEST_TIMEOUT, async {
        loop {
            let result =
                kernel_request(&mut second, "after", "akra/auxiliary/usage", json!({})).await;
            if result["result"]["title"]["outcomes"]["cancelled"] == 1 {
                break result;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(settled["result"]["title"]["settledProviderEntries"], 1);
    assert_eq!(settled["result"]["title"]["inputTokens"]["knownTotal"], 120);
    assert_eq!(settled["result"]["title"]["inputTokens"]["knownCalls"], 1);
    assert_eq!(settled["result"]["title"]["inputTokens"]["partialCalls"], 1);
    assert_eq!(settled["result"]["title"]["outputTokens"]["knownTotal"], 4);
    assert_eq!(model.calls.load(Ordering::SeqCst), 1);
    second.close(None).await.unwrap();
    drop(second);
    tokio::time::timeout(TEST_TIMEOUT, second_session)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

// #3402 review: a person's title regeneration that met a busy slot keeps its one try.
#[tokio::test]
async fn busy_title_regeneration_can_be_asked_again() {
    let model = Arc::new(HeldModel {
        entered: tokio::sync::Notify::new(),
        calls: AtomicUsize::new(0),
    });
    let service = Arc::new(ConversationAuxiliary::new(model.clone()));
    let (mut first, first_session) = connect(service.clone(), None, false).await;
    let (mut second, second_session) = connect(service, None, false).await;
    accept_fixture_turn(&mut first).await;
    accept_fixture_turn(&mut second).await;
    let next = json!({"kind":"nextPrompt","threadId":"t","turnId":"u","user":"fix Kafka","assistant":"done"});
    first
        .send(Message::text(
            json!({"jsonrpc":"2.0","id":"held","method":"akra/auxiliary/generate","params":next})
                .to_string(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(TEST_TIMEOUT, model.entered.notified())
        .await
        .unwrap();
    let regenerate =
        json!({"kind":"title","threadId":"t","turnId":"u","user":"fix Kafka","assistant":"done"});
    assert_eq!(
        kernel_request(
            &mut second,
            "busy",
            "akra/auxiliary/generate",
            regenerate.clone()
        )
        .await["result"]["status"],
        "busy"
    );
    first.close(None).await.unwrap();
    drop(first);
    tokio::time::timeout(TEST_TIMEOUT, first_session)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    tokio::time::timeout(TEST_TIMEOUT, async {
        loop {
            let usage =
                kernel_request(&mut second, "usage", "akra/auxiliary/usage", json!({})).await;
            if usage["result"]["nextPrompt"]["outcomes"]["cancelled"] == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    second
        .send(Message::text(
            json!({"jsonrpc":"2.0","id":"again","method":"akra/auxiliary/generate","params":regenerate})
                .to_string(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(TEST_TIMEOUT, model.entered.notified())
        .await
        .unwrap();
    assert_eq!(model.calls.load(Ordering::SeqCst), 2);
    second.close(None).await.unwrap();
    drop(second);
    tokio::time::timeout(TEST_TIMEOUT, second_session)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
