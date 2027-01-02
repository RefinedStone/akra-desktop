//! 클라이언트 접속 하나를 맡는다. 클라이언트와 WebSocket 핸드셰이크를 하고, upstream 연결 하나를 열어
//! 메시지를 양방향으로 그대로 중계한다 (P-03). 방향마다 작업을 하나만 두어 순서를 지킨다. ping/pong 은
//! 구간마다 tungstenite 가 처리하고, close 는 반대쪽으로 전파한다. upstream 이 다시 시작되면 close 1012 로
//! 클라이언트 접속을 닫는다.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};

use super::change_notices::ChangeNotices;
use super::chats::{CHATS_METHOD_PREFIX, spawn_request as spawn_chats_request};
use super::context::{
    CONTEXT_METHOD_PREFIX, remote_host_response as remote_context_response,
    spawn_request as spawn_context_request,
};
use super::dots::{DOTS_METHOD_PREFIX, DotWatches, spawn_request as spawn_dots_request};
use super::git::{GIT_METHOD_PREFIX, GitPorts, spawn_request as spawn_git_request};
use super::hosts::{GatewayHosts, LOCAL_HOST_ID, host_id_from_path};
use super::issue::{ISSUE_METHOD_PREFIX, spawn_request as spawn_issue_request};
use super::issue_draft::{is_issue_draft_method, spawn_request as spawn_issue_draft_request};
use super::kernel::{KERNEL_METHOD_PREFIX, KernelRequests, is_sensitive_issue_command};
use super::mcp::{
    GatewayMcpHub, MCP_METHOD_PREFIX, MCP_WRITE_APPROVAL_SUBSCRIBE,
    spawn_request as spawn_mcp_request,
};
use super::project_context;
use super::provider_credentials::{self, ProviderSession as CredentialSession};
use super::recorder::{GatewayRecorder, RecordDirection, SessionRecording};
use super::router::{
    ClientTextRoute, refuse_kernel_on_remote_host, respond_to_akra_request, route_client_text,
};
use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkHostPort, WORK_CHANGED_NOTIFICATION,
};
use crate::application::port::inbound::git_graph_port::GitGraphPort;
use crate::application::port::inbound::git_operation_port::GitOperationPort;
use crate::application::port::inbound::issue_draft_port::IssueDraftPort;
use crate::application::port::inbound::issue_handoff_port::IssueHandoffPort;
use crate::application::port::inbound::project_context_port::{
    PROJECT_CHANGED_NOTIFICATION, ProjectContextPort,
};
use crate::application::port::inbound::turn_activity_port::TurnActivityPort;
use crate::application::port::inbound::work_context_port::WorkContextPort;
use crate::application::port::outbound::chats_port::ChatsPort;
use crate::application::port::outbound::dots_port::DotsPort;
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamReadiness, GatewayUpstreamStream,
};
use crate::composition::repository_kernel::RepositoryKernelRegistry;
use crate::kernel_protocol::{is_confirmation_frame, is_confirmation_method};

/// proxy 는 바이트만 전달하므로 호스트 이름은 의미가 없다. app-server 의 WebSocket 경로이다.
const UPSTREAM_WEBSOCKET_URL: &str = "ws://localhost/rpc";
const CLIENT_OUTBOX_CAPACITY: usize = 256;
const CONTROL_PATH: &str = "/host/akra-control";
const INITIAL_UPSTREAM_WAIT: Duration = Duration::from_secs(30);
/// 접속한 클라이언트가 WebSocket 요청을 끝낼 때까지 기다리는 시간이다.
const CLIENT_HANDSHAKE_WAIT: Duration = Duration::from_secs(10);
type AuxiliaryService = Arc<
    dyn crate::application::port::inbound::conversation_auxiliary_port::ConversationAuxiliaryPort,
>;
pub(super) const CLIENT_CLOSE_FLUSH_TIMEOUT: Duration = Duration::from_secs(2);
/// `thread/resume` 응답은 긴 스레드의 모든 아이템(명령 출력 포함)을 담아 tungstenite 기본 한도(메시지 64 MiB,
/// 프레임 16 MiB)를 넘을 수 있다. 넘으면 읽기가 오류로 끝나 세션이 닫힌다.
/// shortcut: 고정 상한 256 MiB, 이보다 큰 스레드가 나오면 페이지 단위 읽기(excludeTurns, thread/items/list)로 바꾼다.
const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 256 << 20;

pub(in crate::adapter::inbound) fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES))
}

/// Gateway 가 직접 답하는 `akra/*` 서비스들이다. 없는 서비스의 메서드는 모르는 메서드로 답한다. 테스트는 필요한
/// 것만 채운다.
#[derive(Clone)]
#[cfg_attr(test, derive(Default))]
pub(super) struct GatewayServices {
    pub(super) stop: Option<mpsc::Sender<tokio::sync::oneshot::Sender<bool>>>,
    pub(super) auxiliary: Option<AuxiliaryService>,
    pub(super) configured_auxiliary: Option<Arc<OnceLock<Option<AuxiliaryService>>>>,
    pub(super) delegations: super::delegation::DelegationRoute,
    pub(super) engine_settings: Option<Arc<dyn crate::application::port::inbound::akra_work_host_port::EngineSettingsHostPort>>,
    /// 목표 호스트이다 (#3927). 그 host 의 접속이 보낸 `goal/*` 에만 답한다.
    pub(super) goals: Option<super::goals::GoalRoute>,
    pub(super) web_conversation: Option<Arc<dyn crate::application::port::inbound::web_conversation_port::WebConversationPort>>,
    pub(super) providers: Option<crate::composition::provider_credentials::ProviderServices>,
    pub(super) mcp_hub: Option<Arc<GatewayMcpHub>>,
    pub(super) work_context: Option<Arc<dyn WorkContextPort>>,
    pub(super) project_context: Option<Arc<dyn ProjectContextPort>>,
    /// 커밋 그래프이다 (plan 27). 이 기기의 저장소를 읽으므로 `local` 접속에만 답한다.
    pub(super) git_graph: Option<Arc<dyn GitGraphPort>>,
    /// git 작업 엔진이다 (plan 27 G3). `git_graph` 와 같은 `akra/git/*` 에서 답한다. `local` 접속에만 답한다.
    pub(super) git_operations: Option<Arc<dyn GitOperationPort>>,
    /// Gateway 가 넘기는 턴의 기록이다 (#2850). `local` 접속의 upstream 메시지로 채운다.
    pub(super) turn_activity: Option<Arc<dyn TurnActivityPort>>,
    pub(super) conversation_workspaces: Option<Arc<dyn crate::application::port::inbound::conversation_workspace_port::ConversationWorkspacePort>>,
    /// 이슈 인계의 공유본이다 (#2428). 이 기기의 정책 파일과 `gh` 를 쓰므로 `local` 접속에만 답한다.
    pub(super) issue_handoff: Option<Arc<dyn IssueHandoffPort>>,
    /// 이슈 초안이다 (#2426). 이 기기의 정책 파일과 `gh` 를 쓰므로 `local` 접속에만 답한다.
    pub(super) issue_drafts: Option<Arc<dyn IssueDraftPort>>,
    /// dots 가 켜졌을 때만 있다 (D-19). 없으면 `akra/dots/*` 는 모르는 method 이다.
    pub(super) dots: Option<Arc<dyn DotsPort>>,
    /// Akra 대화 장부와 dot 던지기이다. dots cloud 와 같은 조건으로 호스트를 켠다.
    pub(super) akra_work: Option<Arc<dyn AkraWorkHostPort>>,
    /// ChatGPT 개인 대화 조회이다. dots 와 같은 조건으로 켜진다 (D-19, plan 25). 없으면 `akra/chats/*` 는 모르는 method 이다.
    pub(super) chats: Option<Arc<dyn ChatsPort>>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AuxiliaryEnvelope {
    jsonrpc: String,
    id: serde_json::Value,
    method: String,
    params: crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryRequest,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AuxiliaryUsageEnvelope {
    jsonrpc: String,
    id: serde_json::Value,
    method: String,
    #[serde(default)]
    params: Option<EmptyAuxiliaryParams>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyAuxiliaryParams {}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AuxiliaryCheckEnvelope {
    jsonrpc: String,
    id: serde_json::Value,
    method: String,
    params: AuxiliaryCheckParams,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AuxiliaryCheckParams {
    context_token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionEnd {
    ClientClosed,
    UpstreamClosed,
    UpstreamRestarted,
}

/// 요청을 보내지 않는 접속도 세션 하나로 센다. 제한이 없으면 Gateway 가 끝나지 못한다.
pub(super) async fn accept_client<S>(
    client: S,
    wait: Duration,
) -> Result<(WebSocketStream<S>, String)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut request_path = String::new();
    // 오류 타입은 tungstenite 의 `Callback` 이 정한다. 이 콜백은 오류를 만들지 않는다.
    #[allow(clippy::result_large_err)]
    let read_path = |request: &Request, response: Response| {
        request_path = request.uri().path().to_string();
        Ok(response)
    };
    let websocket = tokio::time::timeout(
        wait,
        tokio_tungstenite::accept_hdr_async_with_config(
            client,
            read_path,
            Some(websocket_config()),
        ),
    )
    .await
    .context("client WebSocket handshake timed out")?
    .context("client WebSocket handshake failed")?;
    Ok((websocket, request_path))
}

pub(super) async fn run_session<S>(
    client: S,
    hosts: GatewayHosts,
    kernels: Arc<RepositoryKernelRegistry>,
    mut services: GatewayServices,
    recorder: Option<Arc<GatewayRecorder>>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (client_websocket, request_path) = accept_client(client, CLIENT_HANDSHAKE_WAIT).await?;
    if request_path == crate::gateway_endpoint::STOP_PATH {
        return super::lifecycle::stop_request(client_websocket, services.stop).await;
    }
    if request_path == CONTROL_PATH {
        return run_local_control(client_websocket, hosts, kernels, services).await;
    }
    let (mut client_sink, mut client_stream) = client_websocket.split();
    let host_id = host_id_from_path(&request_path);
    let Some(upstream) = hosts.find(host_id) else {
        let message = close_message(CloseCode::Policy, "unknown gateway host");
        close_client(&mut client_sink, &mut client_stream, message).await;
        return Ok(());
    };
    let is_local = host_id == LOCAL_HOST_ID;
    // 원격 대화는 디스크에 남기지 않는다 (plan 25 §3.1).
    let recording = is_local
        .then(|| open_recording(recorder.as_deref()))
        .flatten()
        .map(Arc::new);
    let record = |direction: RecordDirection, text: &str| {
        if let Some(recording) = &recording {
            recording.record(direction, text);
        }
    };
    let mut readiness = upstream.readiness();
    if *readiness.borrow() == GatewayUpstreamReadiness::Starting {
        let _ = tokio::time::timeout(
            INITIAL_UPSTREAM_WAIT,
            readiness.wait_for(|state| *state != GatewayUpstreamReadiness::Starting),
        )
        .await;
    }
    let mut generation = upstream.generation();
    generation.borrow_and_update();

    let upstream_websocket = match open_upstream(upstream.as_ref()).await {
        Ok(websocket) => websocket,
        Err(error) => {
            let message =
                close_message(CloseCode::Again, "codex app-server upstream is unavailable");
            close_client(&mut client_sink, &mut client_stream, message).await;
            return Err(error);
        }
    };
    let (mut upstream_sink, mut upstream_stream) = upstream_websocket.split();

    if is_local
        && let (Some(cache), Some(providers)) =
            (&services.configured_auxiliary, &services.providers)
    {
        services.auxiliary = cache
            .get_or_init(|| {
                crate::composition::conversation_auxiliary::configured(
                    providers.profile.id.clone(),
                    upstream.snapshot().codex_version.as_deref(),
                )
            })
            .clone();
    }
    // 클라이언트로 가는 메시지는 upstream 응답과 `akra/*` 응답 두 곳에서 오므로 쓰기 작업 하나로 모은다.
    let (outbox, writer) = start_client_writer(client_sink);
    let notices = change_notices(&services, is_local, &outbox);
    // Lives as long as this connection. The outbox can stay open longer, for the flush.
    let connection = Arc::new(());
    let goals = services
        .goals
        .clone()
        .filter(|(goal_host, _)| goal_host == host_id)
        .map(|(_, goals)| goals);
    let goal_changes = goals.as_ref().map(|goals| goals.changes());
    // 커널 요청은 따로 처리한다. 읽기 고리는 커널을 기다리지 않고 app-server 메시지를 계속 전달한다.
    let kernel_requests = is_local.then(|| {
        KernelRequests::start(
            kernels,
            outbox.clone(),
            recording.clone(),
            services.delegations.clone(),
        )
    });
    let storage_conversation = kernel_requests
        .as_ref()
        .map(KernelRequests::conversation_context);
    let turn_context = Arc::new(super::turn_context::TurnContext::default());
    let delegation_driver =
        is_local.then(|| services.delegations.desktop.connection(outbox.clone()));
    // 이 기기의 git 작업만 이 기록을 읽는다. 접속이 끝나면 관찰자가 이 접속의 기록을 지운다.
    let turn_activity = services
        .turn_activity
        .as_ref()
        .filter(|_| is_local)
        .map(|registry| {
            super::turn_activity::TurnActivityTracker::new(registry.clone().observe_connection())
        });

    let credential_session = services
        .providers
        .as_ref()
        .filter(|_| is_local)
        .map(|services| CredentialSession::start(services.clone(), outbox.clone()));

    let auxiliary_sources = services
        .auxiliary
        .as_ref()
        .filter(|_| is_local)
        .map(|service| {
            Arc::new(super::auxiliary_sources::AuxiliarySources::with_history(
                service.capabilities().next_prompt,
            ))
        });

    let client_to_upstream = async {
        // 이 접속이 보는 dot 방들이다. 접속이 끝나면 함께 멈춘다.
        let mut dot_watches = DotWatches::default();
        // 이 접속이 밝힌 MCP hub 쓰기 승인 구독이다 (#2830). Desktop 만 밝힌다. 접속이 끝나면 함께 끝난다.
        let mut mcp_write_approvals = None;
        let mut auxiliary_jobs = tokio::task::JoinSet::new();
        let mut context_previews = tokio::task::JoinSet::new();
        while let Some(result) = client_stream.next().await {
            while auxiliary_jobs.try_join_next().is_some() {}
            while context_previews.try_join_next().is_some() {}
            let message = match result {
                Ok(message) => message,
                Err(error) => {
                    tracing::warn!(error = %error, "gateway client read failed");
                    return SessionEnd::ClientClosed;
                }
            };
            match message {
                Message::Text(text) => {
                    if provider_credentials::malformed_provider_frame(text.as_str()) {
                        if outbox
                            .send(Message::text(provider_credentials::invalid_response(
                                serde_json::Value::Null,
                            )))
                            .await
                            .is_err()
                        {
                            return SessionEnd::ClientClosed;
                        }
                        continue;
                    }
                    if project_context::malformed_frame(&text) {
                        let error = control_error(Value::Null, -32600, "invalid project request");
                        if outbox.send(Message::text(error)).await.is_err() {
                            return SessionEnd::ClientClosed;
                        }
                        continue;
                    }
                    match route_client_text(text.as_str()) {
                        ClientTextRoute::Forward => {
                            if let Some((id, response)) = super::delegation::response(text.as_str())
                            {
                                if let Some(driver) = &delegation_driver {
                                    driver.answer(id, response);
                                }
                                continue;
                            }
                            if is_confirmation_frame(text.as_str()) {
                                let response = serde_json::json!({"jsonrpc":"2.0","id":null,"error":{"code":-32602,"message":"invalid human confirmation request"}});
                                if outbox
                                    .send(Message::text(response.to_string()))
                                    .await
                                    .is_err()
                                {
                                    return SessionEnd::ClientClosed;
                                }
                                continue;
                            }
                            if goals.as_ref().is_some_and(|goals| {
                                super::goals::accept(goals, text.as_str(), &outbox)
                            }) {
                                continue;
                            }
                            let (text, approved_context) = match turn_context
                                .prepare_forward(
                                    text.as_str(),
                                    storage_conversation.as_deref(),
                                    services.work_context.as_ref(),
                                )
                                .await
                            {
                                super::turn_context::ForwardedTurn::Plain => (text, false),
                                super::turn_context::ForwardedTurn::Approved(value) => {
                                    (value.into(), true)
                                }
                                super::turn_context::ForwardedTurn::Refused(error) => {
                                    if outbox.send(Message::text(error)).await.is_err() {
                                        return SessionEnd::ClientClosed;
                                    }
                                    continue;
                                }
                            };
                            if let Some(context) = &storage_conversation {
                                context.client_message(text.as_str());
                            }
                            if let Some(tracker) = &turn_activity {
                                tracker.client_message(text.as_str());
                            }
                            if let Some(invalidation) = auxiliary_sources
                                .as_ref()
                                .and_then(|sources| sources.client_message(text.as_str()))
                                && outbox
                                    .send(Message::text(invalidation.notification()))
                                    .await
                                    .is_err()
                            {
                                return SessionEnd::ClientClosed;
                            }
                            if !approved_context {
                                record(RecordDirection::Client, text.as_str());
                            }
                            if upstream_sink.send(Message::Text(text)).await.is_err() {
                                return SessionEnd::UpstreamClosed;
                            }
                        }
                        ClientTextRoute::AkraRequest { id, method } => {
                            // 요청과 답에 대화 본문이 있다. 미지원이나 거절도 양쪽 녹화보다 먼저 처리한다.
                            if method.starts_with(project_context::PREFIX) {
                                project_context::spawn_request(
                                    services.project_context.clone(),
                                    is_local,
                                    id,
                                    method,
                                    text,
                                    outbox.clone(),
                                );
                                continue;
                            }
                            if method == super::turn_context::PROPOSE {
                                let revision = turn_context.invalidate_preview();
                                if context_previews.is_empty() {
                                    let turn_context = turn_context.clone();
                                    let tracker = storage_conversation.clone();
                                    let service = services.work_context.clone();
                                    let outbox = outbox.clone();
                                    context_previews.spawn(super::lifecycle::tracked(async move {
                                        let reply = turn_context
                                            .propose(
                                                id,
                                                revision,
                                                text.as_str(),
                                                tracker.as_deref(),
                                                service.as_ref(),
                                            )
                                            .await;
                                        let _ = outbox.send(Message::text(reply)).await;
                                    }));
                                } else {
                                    let reply = super::turn_context::refusal(id);
                                    if outbox.send(Message::text(reply)).await.is_err() {
                                        return SessionEnd::ClientClosed;
                                    }
                                }
                                continue;
                            }
                            if method.starts_with("akra/auxiliary/") {
                                if !(id.as_u64().is_some()
                                    || id.as_str().is_some_and(|value| {
                                        !value.is_empty() && value.len() <= 128
                                    }))
                                {
                                    if outbox
                                        .send(Message::text(
                                            provider_credentials::invalid_response(
                                                serde_json::Value::Null,
                                            ),
                                        ))
                                        .await
                                        .is_err()
                                    {
                                        return SessionEnd::ClientClosed;
                                    }
                                    continue;
                                }
                                use crate::application::port::inbound::conversation_auxiliary_port::MAX_FRAME_BYTES;
                                let reply = if !is_local {
                                    Some(provider_credentials::unavailable_response(id.clone()))
                                } else if method == "akra/auxiliary/usage" {
                                    let valid =
                                        text.len() <= MAX_FRAME_BYTES
                                            && serde_json::from_str::<AuxiliaryUsageEnvelope>(
                                                text.as_str(),
                                            )
                                            .is_ok_and(|request| {
                                                request.jsonrpc == "2.0"
                                                    && request.id == id
                                                    && request.method == method
                                                    && request.params.is_some()
                                            });
                                    if !valid {
                                        Some(provider_credentials::invalid_response(id.clone()))
                                    } else if let Some(snapshot) = services
                                        .auxiliary
                                        .as_ref()
                                        .and_then(|service| service.usage_snapshot())
                                    {
                                        Some(serde_json::json!({"jsonrpc":"2.0","id":id,"result":snapshot}).to_string())
                                    } else {
                                        Some(provider_credentials::unavailable_response(id.clone()))
                                    }
                                } else if method == "akra/auxiliary/checkContext" {
                                    let request = (text.len() <= MAX_FRAME_BYTES)
                                        .then(|| {
                                            serde_json::from_str::<AuxiliaryCheckEnvelope>(
                                                text.as_str(),
                                            )
                                            .ok()
                                        })
                                        .flatten()
                                        .filter(|request| {
                                            request.jsonrpc == "2.0"
                                                && request.id == id
                                                && request.method == method
                                        });
                                    let Some(request) = request else {
                                        if outbox
                                            .send(Message::text(
                                                provider_credentials::invalid_response(id),
                                            ))
                                            .await
                                            .is_err()
                                        {
                                            return SessionEnd::ClientClosed;
                                        }
                                        continue;
                                    };
                                    let check = auxiliary_sources.as_ref().and_then(|sources| {
                                        sources.take_context_check(&request.params.context_token)
                                    });
                                    if let (
                                        Some(check),
                                        Some(service),
                                        Some(sources),
                                        Some(conversation),
                                    ) = (
                                        check,
                                        services.auxiliary.clone(),
                                        auxiliary_sources.clone(),
                                        storage_conversation.clone(),
                                    ) {
                                        let outbox = outbox.clone();
                                        auxiliary_jobs.spawn(super::lifecycle::tracked(async move {
                                            let current = || conversation.current().is_some_and(|scope| check.matches_scope(&scope))
                                                && sources.context_check_current(&check);
                                            let valid = current()
                                                && service.evidence_matches(&check.workspace, check.thread_id(), check.evidence).await
                                                && current();
                                            let _ = outbox.send(Message::text(serde_json::json!({"jsonrpc":"2.0","id":id,"result":valid}).to_string())).await;
                                        }));
                                        None
                                    } else {
                                        Some(serde_json::json!({"jsonrpc":"2.0","id":id,"result":false}).to_string())
                                    }
                                } else if method == "akra/auxiliary/generate" {
                                    let request = (text.len() <= MAX_FRAME_BYTES)
                                        .then(|| {
                                            serde_json::from_str::<AuxiliaryEnvelope>(text.as_str())
                                                .ok()
                                        })
                                        .flatten()
                                        .filter(|request| {
                                            request.jsonrpc == "2.0"
                                                && request.id == id
                                                && request.method == method
                                        });
                                    if let (Some(request), Some(service)) =
                                        (request, services.auxiliary.clone())
                                    {
                                        // Busy first: a request that cannot run now must not use its
                                        // once-per-source authorization (#3402 review).
                                        let authorized = auxiliary_jobs
                                            .is_empty()
                                            .then(|| {
                                                auxiliary_sources.as_ref().and_then(|sources| {
                                                    sources.authorize_generation(&request.params)
                                                })
                                            })
                                            .flatten();
                                        if !auxiliary_jobs.is_empty() {
                                            let result =
                                                service.skipped(request.params.kind, "busy");
                                            Some(serde_json::json!({"jsonrpc":"2.0","id":id,"result":result}).to_string())
                                        } else if let Some((prior_users, generation)) = authorized {
                                            let outbox = outbox.clone();
                                            let sources = auxiliary_sources.clone();
                                            let source = request.params.clone();
                                            let scope = source
                                                .check_task_evidence
                                                .then(|| {
                                                    storage_conversation
                                                        .as_ref()
                                                        .and_then(|tracker| tracker.current())
                                                        .filter(|scope| {
                                                            scope.thread_id == source.thread_id
                                                        })
                                                })
                                                .flatten();
                                            let workspace =
                                                scope.as_ref().and_then(|scope| scope.cwd.clone());
                                            let work = service.generate_detached(
                                                request.params,
                                                prior_users,
                                                workspace,
                                            );
                                            auxiliary_jobs.spawn(super::lifecycle::tracked(async move {
                                                let mut result = work.await;
                                                if result.status == "busy" && source.assistant.is_some()
                                                    && source.kind == crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryKind::Title
                                                    && let Some(sources) = sources.as_ref() {
                                                    sources.release_title_regeneration(&source);
                                                }
                                                if source.kind == crate::application::port::inbound::conversation_auxiliary_port::AuxiliaryKind::NextPrompt
                                                    && !sources.as_ref().is_some_and(|sources| sources.still_current(&source, generation)) {
                                                    result.candidate = None;
                                                    result.status = "ineligible";
                                                }
                                                let mut token = None;
                                                if let Some(evidence) = result.task_evidence.filter(|_| result.candidate.is_some()) {
                                                    token = scope.and_then(|scope| sources.as_ref()?.remember_context_check(&source, generation, scope, evidence));
                                                    if token.is_none() {
                                                        result.candidate = None;
                                                        result.status = "ineligible";
                                                    }
                                                }
                                                let mut reply = serde_json::json!({"jsonrpc":"2.0","id":id,"result":result});
                                                if let Some(token) = token {
                                                    reply["result"]["contextToken"] = serde_json::json!(token);
                                                }
                                                let _ = outbox.send(Message::text(reply.to_string())).await;
                                            }));
                                            None
                                        } else {
                                            let result =
                                                service.skipped(request.params.kind, "ineligible");
                                            Some(serde_json::json!({"jsonrpc":"2.0","id":id,"result":result}).to_string())
                                        }
                                    } else {
                                        Some(provider_credentials::unavailable_response(id.clone()))
                                    }
                                } else {
                                    Some(provider_credentials::unavailable_response(id.clone()))
                                };
                                if let Some(reply) = reply
                                    && outbox.send(Message::text(reply)).await.is_err()
                                {
                                    return SessionEnd::ClientClosed;
                                }
                                continue;
                            }
                            let sensitive_confirmation = is_confirmation_method(&method);
                            let sensitive_provider =
                                provider_credentials::is_provider_method(&method);
                            // 초안과 결정 답의 note에는 가리기 전의 로컬 글이 있다. 녹화에 남기지 않는다.
                            if !crate::kernel_protocol::is_extension_request(&method)
                                && !is_issue_draft_method(&method)
                                && !super::akra_work::is_method(&method)
                                && !is_sensitive_issue_command(&method, text.as_str())
                                && !sensitive_confirmation
                                && !sensitive_provider
                                && !method.starts_with(super::delegation::PREFIX)
                                && !super::delegation::private_kernel_payload(
                                    &method,
                                    text.as_str(),
                                )
                            {
                                record(RecordDirection::Client, text.as_str());
                            }
                            let mcp_hub_for_method = services
                                .mcp_hub
                                .as_ref()
                                .filter(|_| method.starts_with(MCP_METHOD_PREFIX));
                            let context_for_method = services
                                .work_context
                                .as_ref()
                                .filter(|_| method.starts_with(CONTEXT_METHOD_PREFIX));
                            let git_for_method = services
                                .git_graph
                                .as_ref()
                                .filter(|_| is_local && method.starts_with(GIT_METHOD_PREFIX));
                            let workspaces_for_method =
                                services.conversation_workspaces.as_ref().filter(|_| {
                                    is_local
                                        && method.starts_with(super::conversation_workspace::PREFIX)
                                });
                            let issue_for_method = services
                                .issue_handoff
                                .as_ref()
                                .filter(|_| is_local && method.starts_with(ISSUE_METHOD_PREFIX));
                            let dots_for_method = services
                                .dots
                                .as_ref()
                                .filter(|_| method.starts_with(DOTS_METHOD_PREFIX));
                            let chats_for_method = services
                                .chats
                                .as_ref()
                                .filter(|_| !is_local && method.starts_with(CHATS_METHOD_PREFIX));
                            let drafts_for_method = services
                                .issue_drafts
                                .as_ref()
                                .filter(|_| is_local && is_issue_draft_method(&method));
                            let immediate = if sensitive_provider {
                                match &credential_session {
                                    Some(session) => {
                                        session.request(
                                            id,
                                            method,
                                            text.as_str().to_owned(),
                                            outbox.clone(),
                                        );
                                        None
                                    }
                                    None => Some(provider_credentials::unavailable_response(id)),
                                }
                            } else if let Some(drafts) = drafts_for_method {
                                spawn_issue_draft_request(
                                    drafts.clone(),
                                    services.delegations.clone(),
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                );
                                None
                            } else if super::engine_settings::is_method(&method) {
                                match services.engine_settings.as_ref().filter(|_| is_local) {
                                    Some(settings) => {
                                        super::engine_settings::spawn_request(
                                            settings.clone(),
                                            id,
                                            method,
                                            text.as_str().into(),
                                            outbox.clone(),
                                        );
                                        None
                                    }
                                    None => Some(refuse_kernel_on_remote_host(id, &method)),
                                }
                            } else if method.starts_with(super::delegation::PREFIX) {
                                Some(match &delegation_driver {
                                    Some(driver) => driver.request(id, &method),
                                    None => refuse_kernel_on_remote_host(id, &method),
                                })
                            } else if method.starts_with(KERNEL_METHOD_PREFIX) {
                                match &kernel_requests {
                                    Some(kernel_requests) => kernel_requests
                                        .submit(id, method, text.as_str().to_string())
                                        .err(),
                                    None => Some(refuse_kernel_on_remote_host(id, &method)),
                                }
                            } else if !is_local && method.starts_with(CONTEXT_METHOD_PREFIX) {
                                Some(remote_context_response(id, &method))
                            } else if let Some(work) = services
                                .akra_work
                                .as_ref()
                                .filter(|_| super::akra_work::is_method(&method))
                            {
                                super::akra_work::spawn_request(
                                    work.clone(),
                                    id,
                                    method,
                                    text.as_str(),
                                    outbox.clone(),
                                );
                                None
                            } else if let Some(response) = dots_for_method.and_then(|dots| {
                                dot_watches.handle(
                                    dots.as_ref(),
                                    &id,
                                    &method,
                                    text.as_str(),
                                    &outbox,
                                )
                            }) {
                                Some(response)
                            } else if let Some(dots) = dots_for_method {
                                spawn_dots_request(
                                    dots.clone(),
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                );
                                None
                            } else if let Some(chats) = chats_for_method {
                                spawn_chats_request(
                                    chats.clone(),
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                );
                                None
                            } else if method == MCP_WRITE_APPROVAL_SUBSCRIBE {
                                Some(GatewayMcpHub::subscribe_response(
                                    services.mcp_hub.as_deref().filter(|_| is_local),
                                    id,
                                    &outbox,
                                    &mut mcp_write_approvals,
                                ))
                            } else if let Some(hub) = mcp_hub_for_method {
                                spawn_mcp_request(
                                    hub.clone(),
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                    Arc::downgrade(&connection),
                                    recording.clone(),
                                );
                                None
                            } else if let Some(workspaces) = workspaces_for_method {
                                super::conversation_workspace::spawn_request(
                                    workspaces.clone(),
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                );
                                None
                            } else if let Some(graph) = git_for_method {
                                spawn_git_request(
                                    GitPorts {
                                        graph: graph.clone(),
                                        operations: services.git_operations.clone(),
                                    },
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                    recording.clone(),
                                );
                                None
                            } else if let Some(handoff) = issue_for_method {
                                spawn_issue_request(
                                    handoff.clone(),
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                    recording.clone(),
                                );
                                None
                            } else if let Some(context) = context_for_method {
                                spawn_context_request(
                                    context.clone(),
                                    id,
                                    method,
                                    text.as_str().to_string(),
                                    outbox.clone(),
                                    recording.clone(),
                                );
                                None
                            } else {
                                let response = respond_to_akra_request(
                                    id,
                                    &method,
                                    host_id,
                                    &hosts.snapshots(),
                                );
                                if is_local && method == "akra/gateway/info" {
                                    if let (Some(service), Ok(mut value)) = (
                                        services.auxiliary.as_ref(),
                                        serde_json::from_str::<serde_json::Value>(&response),
                                    ) {
                                        if let Some(result) = value.get_mut("result") {
                                            let capabilities = service.capabilities();
                                            result["conversationAuxiliary"] =
                                                serde_json::json!(capabilities);
                                            if capabilities.next_prompt {
                                                result["conversationAuxiliary"]["checkTaskEvidence"] =
                                                    serde_json::json!(true);
                                            }
                                            Some(value.to_string())
                                        } else {
                                            Some(response)
                                        }
                                    } else {
                                        Some(response)
                                    }
                                } else {
                                    Some(response)
                                }
                            };
                            if let Some(response) = immediate {
                                if !sensitive_confirmation && !sensitive_provider {
                                    record(RecordDirection::Gateway, &response);
                                }
                                if outbox.send(Message::text(response)).await.is_err() {
                                    return SessionEnd::ClientClosed;
                                }
                            }
                        }
                        ClientTextRoute::AkraNotification { method } => {
                            if !is_confirmation_method(&method)
                                && !provider_credentials::is_provider_method(&method)
                            {
                                tracing::debug!(
                                    method,
                                    "ignored gateway notification without an id"
                                );
                            }
                        }
                    }
                }
                Message::Binary(bytes) => {
                    if upstream_sink.send(Message::Binary(bytes)).await.is_err() {
                        return SessionEnd::UpstreamClosed;
                    }
                }
                Message::Close(frame) => {
                    let _ = upstream_sink.send(Message::Close(frame)).await;
                    return SessionEnd::ClientClosed;
                }
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
        SessionEnd::ClientClosed
    };

    let upstream_to_client = async {
        while let Some(result) = upstream_stream.next().await {
            let message = match result {
                Ok(message) => message,
                Err(error) => {
                    tracing::warn!(error = %error, "gateway upstream read failed");
                    break;
                }
            };
            match message {
                Message::Text(_) | Message::Binary(_) => {
                    if let Message::Text(text) = &message {
                        if matches!(route_client_text(text.as_str()),
                            ClientTextRoute::AkraRequest { method, .. } | ClientTextRoute::AkraNotification { method }
                                if method.starts_with(super::delegation::PREFIX))
                        {
                            continue;
                        }
                        if let Some(context) = &storage_conversation {
                            context.upstream_message(text.as_str());
                        }
                        turn_context
                            .observe_acknowledgement(text.as_str(), services.work_context.as_ref())
                            .await;
                        if let Some(tracker) = &turn_activity {
                            tracker.upstream_message(text.as_str());
                        }
                        if let Some(invalidation) = auxiliary_sources
                            .as_ref()
                            .and_then(|sources| sources.upstream_message(text.as_str()))
                            && outbox
                                .send(Message::text(invalidation.notification()))
                                .await
                                .is_err()
                        {
                            return SessionEnd::ClientClosed;
                        }
                        record(RecordDirection::Gateway, text.as_str());
                    }
                    if outbox.send(message).await.is_err() {
                        return SessionEnd::ClientClosed;
                    }
                }
                Message::Close(frame) => {
                    let _ = outbox.send(Message::Close(frame)).await;
                    return SessionEnd::UpstreamClosed;
                }
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            }
        }
        let _ = outbox
            .send(close_message(
                CloseCode::Error,
                "codex app-server upstream closed",
            ))
            .await;
        SessionEnd::UpstreamClosed
    };

    let upstream_restarted = async {
        // 송신자가 사라져도(정지) 세션을 끝내야 하므로 결과와 관계없이 재시작으로 본다.
        let _ = generation.changed().await;
        SessionEnd::UpstreamRestarted
    };

    let announce_goals = async {
        if let Some(changes) = goal_changes {
            super::goals::announce(changes, &outbox).await;
        }
        std::future::pending().await
    };

    let end = tokio::select! {
        end = client_to_upstream => end,
        end = upstream_to_client => end,
        end = upstream_restarted => end,
        end = announce_goals => end,
    };
    drop(connection);
    if let Some(context) = &storage_conversation {
        context.invalidate();
    }
    drop(credential_session);
    drop(delegation_driver);
    // Kernel workers can hold additional outbox senders; stop them before flushing.
    if let Some(kernel_requests) = kernel_requests {
        kernel_requests.stop().await;
    }
    drop(notices);
    finish_client_writer(end, outbox, writer).await;
    tracing::debug!(?end, "gateway session ended");
    Ok(())
}

/// 프로젝트 맥락은 로컬 접속만 묻고 듣는다.
fn change_notices(
    services: &GatewayServices,
    is_local: bool,
    outbox: &mpsc::Sender<Message>,
) -> [Option<ChangeNotices>; 2] {
    let start = |changes, method| ChangeNotices::start(changes, method, outbox.clone());
    let work = services.akra_work.as_ref();
    let context = services.project_context.as_ref().filter(|_| is_local);
    [
        work.map(|work| {
            let changes = work.changes().map(|()| json!({}));
            start(changes.boxed(), WORK_CHANGED_NOTIFICATION)
        }),
        context.map(|context| {
            let changes = context.changes().map(|changed| json!(changed));
            start(changes.boxed(), PROJECT_CHANGED_NOTIFICATION)
        }),
    ]
}

/// The listener authenticates the local user and isolates the authority profile.
async fn run_local_control<S>(
    websocket: WebSocketStream<S>,
    hosts: GatewayHosts,
    kernels: Arc<RepositoryKernelRegistry>,
    services: GatewayServices,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sink, mut stream) = websocket.split();
    let (outbox, writer) = start_client_writer(sink);
    let notices = change_notices(&services, true, &outbox);
    let driver = services.delegations.desktop.connection(outbox.clone());
    let kernel = KernelRequests::start(kernels, outbox.clone(), None, services.delegations.clone());
    while let Some(Ok(message)) = stream.next().await {
        let Message::Text(text) = message else {
            if message.is_close() {
                break;
            }
            continue;
        };
        if project_context::malformed_frame(&text) {
            let error = control_error(Value::Null, -32600, "invalid project request");
            if outbox.send(Message::text(error)).await.is_err() {
                break;
            }
            continue;
        }
        let reply = match route_client_text(&text) {
            ClientTextRoute::AkraRequest { id, method }
                if method.starts_with(project_context::PREFIX) =>
            {
                project_context::spawn_request(
                    services.project_context.clone(),
                    true,
                    id,
                    method,
                    text,
                    outbox.clone(),
                );
                None
            }
            ClientTextRoute::AkraRequest { id, method }
                if method.starts_with(super::delegation::PREFIX) =>
            {
                Some(driver.control_request(id, &method, &text))
            }
            ClientTextRoute::AkraRequest { id, method }
                if method == crate::application::port::web_conversation_protocol::STATUS =>
            {
                let codex = hosts
                    .find(LOCAL_HOST_ID)
                    .map(|upstream| *upstream.readiness().borrow());
                let codex = match codex {
                    Some(GatewayUpstreamReadiness::Starting) => "starting",
                    Some(GatewayUpstreamReadiness::Ready) => "ready",
                    _ => "unavailable",
                };
                let account = if services.delegations.desktop.account_id().await.is_some() {
                    "identity_available"
                } else {
                    "auth_required"
                };
                let history = if services.chats.is_some() {
                    "cloud_auth_required"
                } else {
                    "disabled"
                };
                Some(
                    json!({
                        "jsonrpc": "2.0", "id": id, "result": {
                            "protocolVersion": 1,
                            "driver": driver.registration_status(),
                            "codex": codex,
                            "account": account,
                            "conversationHistory": history,
                        },
                    })
                    .to_string(),
                )
            }
            ClientTextRoute::AkraRequest { id, method }
                if method
                    .starts_with(crate::application::port::web_conversation_protocol::PREFIX) =>
            {
                let service = services.web_conversation.clone();
                let request_id = id.clone();
                Some(
                    super::lifecycle::spawn_blocking(move || {
                        super::web_conversation::handle(
                            service.as_deref(),
                            request_id,
                            &method,
                            &text,
                        )
                    })
                    .await
                    .unwrap_or_else(|_| {
                        control_error(id, -32603, "web conversation request failed")
                    }),
                )
            }
            // Passive CLI inspections must not open a Codex connection. Neither
            // branch permits an attach, arbitrary kernel call or issue mutation.
            ClientTextRoute::AkraRequest { id, method }
                if method == crate::kernel_protocol::METHOD_FLEET_ATTENTION =>
            {
                kernel.submit(id, method, text.to_string()).err()
            }
            ClientTextRoute::AkraRequest { id, method }
                if method == super::issue::ISSUE_HANDOFF_COPY_METHOD =>
            {
                if !super::issue::scoped_handoff(&text).await {
                    Some(control_error(id, -32602, "expected a scoped issue handoff"))
                } else if let Some(handoff) = &services.issue_handoff {
                    spawn_issue_request(
                        handoff.clone(),
                        id,
                        method,
                        text.to_string(),
                        outbox.clone(),
                        None,
                    );
                    None
                } else {
                    Some(control_error(id, -32601, "issue handoff unavailable"))
                }
            }
            // CLI 의 던지기이다. 호스트가 없으면 아래에서 모르는 method 로 답한다.
            ClientTextRoute::AkraRequest { id, method }
                if services.akra_work.is_some() && super::akra_work::is_method(&method) =>
            {
                if let Some(work) = services.akra_work.clone() {
                    super::akra_work::spawn_request(work, id, method, &text, outbox.clone());
                }
                None
            }
            ClientTextRoute::AkraRequest { id, method }
                if driver.owns_registration() && is_driver_callback(&method, &text) =>
            {
                kernel.submit(id, method, text.to_string()).err()
            }
            ClientTextRoute::AkraRequest { id, .. } => Some(control_error(
                id,
                -32601,
                "method is not available on the local control connection",
            )),
            ClientTextRoute::AkraNotification { .. } => None,
            ClientTextRoute::Forward => {
                if let Some((id, response)) = super::delegation::response(&text) {
                    driver.answer(id, response);
                    None
                } else {
                    serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|request| {
                            request.get("method")?.as_str()?;
                            Some(control_error(
                                request.get("id")?.clone(),
                                -32001,
                                "Codex requests require the local relay",
                            ))
                        })
                }
            }
        };
        if let Some(reply) = reply
            && outbox.send(Message::text(reply)).await.is_err()
        {
            break;
        }
    }
    drop(driver);
    kernel.stop().await;
    drop(notices);
    finish_client_writer(SessionEnd::ClientClosed, outbox, writer).await;
    Ok(())
}

fn is_driver_callback(method: &str, text: &str) -> bool {
    method == "akra/kernel/attach"
        || (method == "akra/kernel/command"
            && serde_json::from_str::<Value>(text).is_ok_and(|request| {
                matches!(
                    request["params"]["command"]["type"].as_str(),
                    Some("checkpoint_delegation" | "report_delegation_result")
                )
            }))
}

pub(super) fn control_error(id: Value, code: i32, message: &str) -> String {
    json!({
        "jsonrpc": "2.0", "id": id, "error": {
            "code": code, "message": message, "data": { "retryable": code == -32001 },
        },
    })
    .to_string()
}

fn start_client_writer<S>(
    mut sink: SplitSink<WebSocketStream<S>, Message>,
) -> (mpsc::Sender<Message>, tokio::task::JoinHandle<()>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (outbox, mut receiver) = mpsc::channel::<Message>(CLIENT_OUTBOX_CAPACITY);
    let writer = tokio::spawn(async move {
        while let Some(message) = receiver.recv().await {
            let closing = message.is_close();
            if sink.send(message).await.is_err() || closing {
                break;
            }
        }
        let _ = sink.close().await;
    });
    (outbox, writer)
}

/// The close enqueue and the writer flush share ONE bounded shutdown deadline.
/// A blocked client's transport can fill the outbox and stall both operations.
async fn finish_client_writer(
    end: SessionEnd,
    outbox: mpsc::Sender<Message>,
    mut writer: tokio::task::JoinHandle<()>,
) {
    let shutdown = async {
        if end == SessionEnd::UpstreamRestarted {
            let _ = outbox
                .send(close_message(
                    CloseCode::Restart,
                    "codex app-server upstream restarted",
                ))
                .await;
        }
        drop(outbox);
        let _ = (&mut writer).await;
    };
    if tokio::time::timeout(CLIENT_CLOSE_FLUSH_TIMEOUT, shutdown)
        .await
        .is_err()
    {
        // Dropping a JoinHandle only detaches the task. Abort and await it to
        // release the client sink even if its write operation never completes.
        writer.abort();
        let _ = writer.await;
    }
}

fn open_recording(recorder: Option<&GatewayRecorder>) -> Option<SessionRecording> {
    match recorder?.open_session() {
        Ok(recording) => Some(recording),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "gateway recording disabled for session");
            None
        }
    }
}

async fn open_upstream(
    upstream: &dyn GatewayUpstreamPort,
) -> Result<WebSocketStream<Box<dyn GatewayUpstreamStream>>> {
    let stream = upstream.open_session()?;
    let (websocket, _response) = tokio_tungstenite::client_async_with_config(
        UPSTREAM_WEBSOCKET_URL,
        stream,
        Some(websocket_config()),
    )
    .await
    .context("upstream WebSocket handshake failed")?;
    Ok(websocket)
}

/// 닫는 까닭을 클라이언트가 읽게 한다. 요청을 보내는 중인 클라이언트의 연결을 바로 버리면 쓰기가 먼저 실패해서
/// 닫힘 코드가 1006 으로 보인다 (Windows named pipe).
async fn close_client<S>(
    sink: &mut SplitSink<WebSocketStream<S>, Message>,
    stream: &mut SplitStream<WebSocketStream<S>>,
    message: Message,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let closed = async {
        let _ = sink.send(message).await;
        while let Some(Ok(_)) = stream.next().await {}
    };
    let _ = tokio::time::timeout(CLIENT_CLOSE_FLUSH_TIMEOUT, closed).await;
}

fn close_message(code: CloseCode, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

#[cfg(test)]
mod writer_shutdown_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use futures_util::{SinkExt, StreamExt};
    use tokio::io::AsyncWriteExt;
    use tokio::sync::{mpsc, oneshot};
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::Role;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

    use super::{
        CLIENT_CLOSE_FLUSH_TIMEOUT, SessionEnd, close_client, close_message, finish_client_writer,
    };

    #[tokio::test]
    async fn a_client_that_is_sending_still_reads_why_the_gateway_closes() {
        let (server, client) = tokio::io::duplex(1024);
        let server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let mut client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let (mut sink, mut stream) = server.split();
        client.send(Message::text("initialize")).await.unwrap();
        let closing = tokio::spawn(async move {
            let message = close_message(CloseCode::Again, "unavailable");
            close_client(&mut sink, &mut stream, message).await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !closing.is_finished(),
            "the connection stays until the client has read the reason"
        );

        let Some(Ok(Message::Close(Some(frame)))) = client.next().await else {
            panic!("the client must receive the close reason")
        };
        assert_eq!(frame.code, CloseCode::Again);
        while client.next().await.is_some() {}
        closing.await.unwrap();
    }

    struct WriterDropWitness(Arc<AtomicBool>);

    impl Drop for WriterDropWitness {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn full_outbox_and_blocked_client_writer_are_aborted_at_shutdown_deadline() {
        let (mut blocked_stream, _unread_client) = tokio::io::duplex(1);
        let (outbox, mut inbox) = mpsc::channel::<Message>(1);
        outbox.send(Message::text("queued")).await.unwrap();
        let dropped = Arc::new(AtomicBool::new(false));
        let writer_dropped = dropped.clone();
        let (writer_started, started) = oneshot::channel();
        let writer = tokio::spawn(async move {
            let _witness = WriterDropWitness(writer_dropped);
            let _ = writer_started.send(());
            // A client which never reads holds the writer here permanently.
            let _ = blocked_stream.write_all(&vec![0u8; 4096]).await;
            let _ = inbox.recv().await;
        });
        started.await.unwrap();
        let began = Instant::now();

        finish_client_writer(SessionEnd::UpstreamRestarted, outbox, writer).await;

        assert!(
            began.elapsed() <= CLIENT_CLOSE_FLUSH_TIMEOUT + Duration::from_secs(1),
            "session shutdown must include close enqueue and writer cancellation"
        );
        assert!(
            dropped.load(Ordering::SeqCst),
            "writer task must be aborted, not detached"
        );
    }
}
