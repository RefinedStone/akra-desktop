//! Real local listener and shutdown path, private fake Codex process with no live turns.
use super::super::{GatewayListener, serve, session::GatewayServices};
use super::*;
use crate::adapter::outbound::app_server::thread_transcript::confirmed_idle;
use crate::gateway_endpoint::{STOP_PATH, STOP_REQUEST};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct LocalProcess {
    echo: Arc<EchoUpstream>,
    status: Arc<Mutex<Value>>,
    probes: Arc<AtomicUsize>,
    stopped: AtomicBool,
}

impl GatewayUpstreamPort for LocalProcess {
    fn has_pending_work(&self) -> bool {
        !confirmed_idle(self)
    }
    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        let (client, server) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
        let status = self.status.clone();
        let probes = self.probes.clone();
        tokio::spawn(async move {
            let Ok(mut ws) = tokio_tungstenite::accept_async(server).await else {
                return;
            };
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let call: Value = serde_json::from_str(text.as_str()).unwrap();
                let result = match call["method"].as_str() {
                    Some("initialize") => json!({}),
                    Some("initialized") => continue,
                    Some("thread/loaded/list") if call["params"]["cursor"].is_null() => {
                        json!({"data":[],"nextCursor":"more"})
                    }
                    Some("thread/loaded/list") if call["params"]["cursor"] == "more" => {
                        json!({"data":["local"],"nextCursor":null})
                    }
                    Some("thread/read") => {
                        assert_eq!(
                            call["params"],
                            json!({"threadId":"local","includeTurns":false})
                        );
                        probes.fetch_add(1, Ordering::SeqCst);
                        json!({"thread":{"id":"local","status":status.lock().unwrap().clone()}})
                    }
                    _ => panic!("unexpected activity probe"),
                };
                let response = json!({"jsonrpc":"2.0","id":call["id"],"result":result});
                if ws.send(Message::text(response.to_string())).await.is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(client))
    }
    fn snapshot(&self) -> GatewayUpstreamSnapshot {
        self.echo.snapshot()
    }
    fn generation(&self) -> watch::Receiver<u64> {
        self.echo.generation()
    }
    fn shutdown(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

async fn connect(
    endpoint: &str,
    path: &str,
) -> WebSocketStream<crate::private_ipc::PrivateIpcClientConnection> {
    let stream = crate::private_ipc::connect_owner_checked(
        endpoint,
        tokio::time::Instant::now() + TEST_TIMEOUT,
    )
    .await
    .unwrap();
    tokio_tungstenite::client_async(format!("ws://localhost{path}"), stream)
        .await
        .unwrap()
        .0
}

async fn stop(endpoint: &str) -> bool {
    let mut socket = connect(endpoint, STOP_PATH).await;
    socket.send(Message::text(STOP_REQUEST)).await.unwrap();
    let frame = socket.next().await.unwrap().unwrap();
    let response: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    response["result"]["stopped"].as_bool().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn last_relay_disconnect_does_not_kill_active_or_approval_waiting_local_process() {
    let folder = KernelTestFolder::new("idle");
    let profile = format!("{:064x}", rand::random::<u128>());
    let listener = GatewayListener::bind(&folder.path, &profile).unwrap();
    let endpoint = listener.endpoint();
    let process = Arc::new(LocalProcess {
        echo: EchoUpstream::new(true),
        status: Arc::new(Mutex::new(json!({"type":"active","activeFlags":[]}))),
        probes: Arc::default(),
        stopped: AtomicBool::new(false),
    });
    let hosts = GatewayHosts::new(process.clone(), vec![]);
    let server = tokio::spawn(async move {
        let stop = serve(
            listener,
            true,
            hosts.clone(),
            Arc::default(),
            GatewayServices::default(),
            None,
        )
        .await
        .unwrap();
        hosts.shutdown();
        stop.confirm().await;
    });
    tokio::time::timeout(TEST_TIMEOUT, async {
        let mut relay = connect(&endpoint, "/").await;
        relay
            .send(Message::text(
                json!({"jsonrpc":"2.0","method":"initialize","id":1,"params":{}}).to_string(),
            ))
            .await
            .unwrap();
        assert!(relay.next().await.unwrap().is_ok());
        relay.close(None).await.unwrap();
        drop(relay);
        for state in [
            json!({"type":"active","activeFlags":[]}),
            json!({"type":"active","activeFlags":["waitingOnApproval"]}),
            Value::Null,
        ] {
            *process.status.lock().unwrap() = state;
            let before = process.probes.load(Ordering::SeqCst);
            loop {
                assert!(!stop(&endpoint).await);
                assert!(!process.stopped.load(Ordering::SeqCst));
                if process.probes.load(Ordering::SeqCst) > before {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        *process.status.lock().unwrap() = json!({"type":"idle"});
        while !stop(&endpoint).await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        server.await.unwrap();
        assert!(process.stopped.load(Ordering::SeqCst));
    })
    .await
    .unwrap();
}
