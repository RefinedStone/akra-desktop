//! Real local listener and shutdown path, private fake Codex process with no live turns.
use super::super::{
    GatewayListener, IdleClock, acquire_instance_lock, finish_gateway, lifecycle::no_work, serve,
    session::GatewayServices,
};
use super::*;
use crate::adapter::outbound::app_server::thread_transcript::confirmed_idle;
use crate::application::port::inbound::goal_host_port::{
    GoalHostPort, GoalRequest, GoalRequestError,
};
use crate::composition::production::acquire_repository_kernel_lock;
use crate::composition::repository_kernel::{KERNEL_IDLE_UNLOAD_AFTER, RepositoryKernelRegistry};
use crate::gateway_endpoint::{STOP_PATH, STOP_REQUEST};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};

pub(super) struct LocalProcess {
    echo: Arc<EchoUpstream>,
    pub(super) status: Arc<Mutex<Value>>,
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

pub(super) fn local_process() -> Arc<LocalProcess> {
    Arc::new(LocalProcess {
        echo: EchoUpstream::new(true),
        status: Arc::new(Mutex::new(json!({"type":"active","activeFlags":[]}))),
        probes: Arc::default(),
        stopped: AtomicBool::new(false),
    })
}

pub(super) async fn connect(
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

pub(super) async fn stop(endpoint: &str) -> bool {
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
    let process = local_process();
    let hosts = GatewayHosts::new(process.clone(), vec![]);
    let server = tokio::spawn(async move {
        let stop = serve(
            listener,
            true,
            hosts.clone(),
            Arc::default(),
            GatewayServices::default(),
            None,
            super::super::idle_interval(),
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
        // The last turn failed, so nothing runs.
        *process.status.lock().unwrap() = json!({"type":"systemError"});
        while !stop(&endpoint).await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        server.await.unwrap();
        assert!(process.stopped.load(Ordering::SeqCst));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_client_that_sends_no_websocket_request_does_not_hold_a_session() {
    let (_silent_client, server) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
    let accepted = tokio::time::timeout(
        TEST_TIMEOUT,
        super::super::session::accept_client(server, Duration::from_millis(20)),
    )
    .await
    .expect("the handshake must have a time limit");
    let error = accepted.expect_err("a silent client is not a session");
    assert!(error.to_string().contains("timed out"), "{error:#}");
}

struct GoalsBetweenTurns(AtomicBool);

impl GoalHostPort for GoalsBetweenTurns {
    fn request(
        self: Arc<Self>,
        _: GoalRequest,
    ) -> futures_util::future::BoxFuture<'static, Result<Value, GoalRequestError>> {
        panic!("the idle check only reads")
    }
    fn changes(&self) -> futures_util::stream::BoxStream<'static, ()> {
        Box::pin(futures_util::stream::empty())
    }

    fn has_pending_work(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

// The ChatGPT host reports only its running turns. A goal between two turns has none (#3927).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_goal_that_waits_for_its_next_turn_keeps_the_gateway() {
    let process = local_process();
    *process.status.lock().unwrap() = json!({"type":"idle"});
    let hosts = GatewayHosts::new(process, vec![]);
    let goals = Arc::new(GoalsBetweenTurns(AtomicBool::new(true)));
    let services = GatewayServices {
        goals: Some(("chatgpt-poc".into(), goals.clone())),
        ..Default::default()
    };
    let kernels = Arc::default();
    assert!(!no_work(&hosts, &kernels, &services).await);
    goals.0.store(false, Ordering::SeqCst);
    assert!(no_work(&hosts, &kernels, &services).await);
}

// Acknowledge a virtual tick only when the listener has completed the sweep and
// polls for the next one. Dropping the clock at expiration closes the last reply.
type Step = (Instant, oneshot::Sender<()>);
struct ManualClock {
    requests: mpsc::Receiver<Step>,
    current: Option<Step>,
}

impl IdleClock for ManualClock {
    async fn wait(&mut self) {
        if let Some((_, done)) = self.current.take() {
            let _ = done.send(());
        }
        self.current = Some(
            self.requests
                .recv()
                .await
                .expect("clock controller dropped"),
        );
    }

    fn now(&self) -> Instant {
        self.current.as_ref().unwrap().0
    }
}

async fn sweep(clock: &mpsc::Sender<Step>, at: Instant) -> bool {
    let (done, complete) = oneshot::channel();
    clock.send((at, done)).await.unwrap();
    complete.await.is_ok()
}

#[test]
fn only_a_full_proven_idle_window_returns_profile_and_repository_locks() {
    // Keep the listener's background unload and the next idle read in FIFO order;
    // a legitimate try_lock conflict would conservatively restart the idle window.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(TEST_TIMEOUT * 3, verify_idle_teardown())
            .await
            .unwrap();
    });
}

async fn verify_idle_teardown() {
    let folder = KernelTestFolder::new("auto");
    let repository = KernelTestFolder::new("idle-repo");
    let workspace = repository.workspace();
    let profile = format!("{:064x}", rand::random::<u128>());
    let lock = acquire_instance_lock(&folder.path).unwrap();
    // A child that forks while the gateway stops keeps this open file until it runs exec.
    let _forked = lock.try_clone().unwrap();
    let listener = GatewayListener::bind(&folder.path, &profile).unwrap();
    let kernels = Arc::new(RepositoryKernelRegistry::default());
    let (client, _) = kernels.attach(&workspace).unwrap();
    drop(client);
    while !kernels.can_stop_gateway(Instant::now()) {
        tokio::task::yield_now().await;
    }
    let process = local_process();
    let hosts = GatewayHosts::new(process.clone(), vec![]);
    let (steps, requests) = mpsc::channel(1);
    let clock = ManualClock {
        requests,
        current: None,
    };
    let server = tokio::spawn(async move {
        let stop = serve(
            listener,
            true,
            hosts.clone(),
            kernels.clone(),
            GatewayServices::default(),
            None,
            clock,
        )
        .await;
        assert!(stop.is_none(), "no client requested a stop");
        finish_gateway(hosts, kernels, empty_mcp_hub(), lock, stop).await;
    });
    let assert_owned = || {
        assert!(!process.stopped.load(Ordering::SeqCst));
        assert!(acquire_instance_lock(&folder.path).is_err());
        assert!(acquire_repository_kernel_lock(&workspace).is_err());
    };
    let start = Instant::now();
    let window = KERNEL_IDLE_UNLOAD_AFTER;
    // Recovery is asynchronous. Start counting only once the listener actually
    // reached the local process with no sessions and a quiescent repository.
    while process.probes.load(Ordering::SeqCst) == 0 {
        assert!(sweep(&steps, start).await);
    }
    assert!(sweep(&steps, start + window).await);
    assert_owned();

    *process.status.lock().unwrap() = json!({"type":"idle"});
    let first = start + window + Duration::from_secs(1);
    assert!(sweep(&steps, first).await);
    *process.status.lock().unwrap() = json!({"type":"active","activeFlags":["waitingOnApproval"]});
    assert!(sweep(&steps, first + window).await);
    assert_owned();

    *process.status.lock().unwrap() = json!({"type":"idle"});
    let clean = first + window + Duration::from_secs(1);
    assert!(sweep(&steps, clean).await);
    assert!(sweep(&steps, clean + window - Duration::from_nanos(1)).await);
    assert_owned();
    assert!(!sweep(&steps, clean + window).await);
    server.await.unwrap();
    assert!(process.stopped.load(Ordering::SeqCst));
    let _next_owner = acquire_instance_lock(&folder.path).unwrap();
    let _next_kernel = acquire_repository_kernel_lock(&workspace).unwrap();
}
