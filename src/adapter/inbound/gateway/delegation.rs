//! The local Desktop reverse RPC. Request bodies and responses bypass session recording.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::future::BoxFuture;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::application::port::inbound::delegation_host_port::DelegationHostPort;
use crate::application::port::outbound::agent_backend_port::{
    AgentBackendPort, BackendCapabilities, BackendHealth, Dispatch, Observation,
};
#[cfg(test)]
use crate::application::port::outbound::chat_page_driver_port::ApprovalDecision;
use crate::application::port::outbound::chat_page_driver_port::{
    ApprovalOutcome, ChatPageApproval, ChatPageStopReceipt, ChatPageStopScope, ChatPageStopState,
    is_stop_scope_id,
};
use crate::application::port::outbound::delegation_store_port::DelegationStorePort;
use crate::domain::delegation::policy::{CHAT, CODEX, DOT_ROOM};
use crate::domain::delegation::{ChatBackendStatus, Circuit};

pub(super) const PREFIX: &str = "akra/delegationDriver/";
const CONTROL_DRIVER_VERSION: u64 = 1;

struct RegisteredDriver {
    connection: u64,
    web_host_id: String,
    outbox: mpsc::Sender<Message>,
    protocol_version: u64,
    account_bound_submit: bool,
    native_web_approval: bool,
    bound_stop_host_id: Option<String>,
}
const ID_PREFIX: &str = "akra-delegation-driver:";
const RPC_TIMEOUT: Duration = Duration::from_secs(4);
// The core waits up to its 60 s decision window for Stop to go, then 5 s for the card to close.
const APPROVAL_RPC_TIMEOUT: Duration = Duration::from_secs(70);
// The Web Host refuses the click after this time, and the reply must still arrive.
const STOP_TTL: Duration = Duration::from_secs(15);
const STOP_RPC_TIMEOUT: Duration = Duration::from_secs(20);
type PendingReplies = HashMap<u64, (u64, oneshot::Sender<Value>)>;
pub(super) type DelegationStore = Arc<dyn DelegationStorePort>;

type ReadAccount = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// What the Gateway needs for the delegation requests: the Desktop connection, and the host that moves the jobs.
#[derive(Clone)]
pub(crate) struct DelegationRoute {
    pub(crate) desktop: Arc<Delegations>,
    pub(crate) host: Arc<dyn DelegationHostPort>,
}

#[cfg(test)]
impl Default for DelegationRoute {
    fn default() -> Self {
        crate::composition::production::build_delegations(None)
    }
}

impl DelegationRoute {
    // Don't track a submission that failed before creating a ledger.
    // The blocking lease spans the durable commit *and* registration, even if the
    // relay disconnects while validation or the transaction is in flight.
    pub(super) async fn submit<T: Send + 'static>(
        &self,
        runtime: PathBuf,
        workspace: String,
        operation: impl FnOnce(&DelegationStore) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = crate::composition::production::delegation_store(runtime.clone(), false)
            .expect("store creation enabled");
        let host = self.host.clone();
        db(store, move |store| {
            let value = operation(&store)?;
            host.clone().track(runtime.clone(), store, workspace);
            host.wake(&runtime);
            Ok(value)
        })
        .await
    }

    /// True while a job, a stop or a reverse RPC is open. Call it on a blocking thread.
    pub(super) fn has_pending_work(&self) -> bool {
        self.host.has_pending_work() || !self.desktop.pending.lock().unwrap().is_empty()
    }
}

/// The local Desktop connection as a chat backend. It answers requests and never moves a job.
pub(crate) struct Delegations {
    sequence: AtomicU64,
    driver: Mutex<Option<RegisteredDriver>>,
    pending: Mutex<PendingReplies>,
    pub(crate) codex: Arc<dyn AgentBackendPort>,
    pub(crate) dot: Option<Arc<dyn AgentBackendPort>>,
    pub(crate) read_account: ReadAccount,
}

#[cfg(test)]
impl Default for Delegations {
    fn default() -> Self {
        crate::composition::production::build_delegation_desktop(None)
    }
}

/// 붙은 작업공간의 경로에 dot 이 있을 때만 dot 줄을 준다 (plan 43 §13: 이 저장소 하나에서 켠다). dot 백엔드는
/// Gateway 에 하나이고 사용자 정책이 허용한 작업공간을 따르므로, 다른 작업공간에서는 준비되어 보여도 보낼 수 없다.
pub(super) fn dot_row(
    status: Option<crate::domain::delegation::DotBackendStatus>,
    circuit: Option<Circuit>,
) -> Option<crate::domain::delegation::DotBackendStatus> {
    let mut status = status?;
    status.circuit = Some(circuit?);
    Some(status)
}

impl Delegations {
    pub(crate) fn new(
        codex: Arc<dyn AgentBackendPort>,
        dot: Option<Arc<dyn AgentBackendPort>>,
        read_account: ReadAccount,
    ) -> Self {
        Self {
            sequence: AtomicU64::default(),
            driver: Mutex::default(),
            pending: Mutex::default(),
            codex,
            dot,
            read_account,
        }
    }

    #[cfg(test)]
    pub(super) fn set_test_account_reader(
        &mut self,
        read_account: impl Fn() -> Option<String> + Send + Sync + 'static,
    ) {
        self.read_account = Arc::new(read_account);
    }

    fn next_id(&self) -> u64 {
        self.sequence.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn connection(self: &Arc<Self>, outbox: mpsc::Sender<Message>) -> DriverConnection {
        DriverConnection {
            service: self.clone(),
            id: self.next_id(),
            outbox,
        }
    }

    pub(super) async fn account_id(&self) -> Option<String> {
        let read_account = self.read_account.clone();
        super::lifecycle::spawn_blocking(move || read_account())
            .await
            .ok()
            .flatten()
    }

    pub(super) async fn status(&self) -> ChatBackendStatus {
        let params = self
            .account_id()
            .await
            .map_or_else(|| json!({}), |id| json!({"expectedAccountId": id}));
        self.call("status", params)
            .await
            .unwrap_or_else(|_| ChatBackendStatus::unavailable("desktop_unavailable"))
    }

    pub(super) async fn circuits(
        &self,
        store: DelegationStore,
        workspace: String,
    ) -> Result<(Circuit, Circuit, Option<Circuit>)> {
        db(store, move |store| {
            let route = crate::composition::production::delegation_route(&workspace, "manual")?;
            let now = chrono::Utc::now().timestamp_millis();
            let (mut chat, mut codex) = (Circuit::Closed, Circuit::Closed);
            // 이 작업공간의 경로에 dot 이 없으면 dot 회로도 없다.
            let mut dot = route
                .backends
                .iter()
                .any(|backend| backend.kind == DOT_ROOM)
                .then_some(Circuit::Closed);
            for backend in route.backends {
                if store
                    .circuit_until(&backend.name)?
                    .is_some_and(|at| at > now)
                {
                    match backend.kind.as_str() {
                        CHAT => chat = Circuit::Open,
                        CODEX => codex = Circuit::Open,
                        DOT_ROOM => dot = Some(Circuit::Open),
                        _ => {}
                    }
                }
            }
            Ok((chat, codex, dot))
        })
        .await
    }

    /// `dot_room` 의 상태이다 (plan 43 §13 의 dot 줄). dots 클라이언트가 없으면 없다. 작업공간은 [`dot_row`] 가 본다.
    pub(super) async fn dot_status(&self) -> Option<crate::domain::delegation::DotBackendStatus> {
        let health = self.dot.as_ref()?.health().await;
        Some(crate::domain::delegation::DotBackendStatus {
            status: health.status,
            name: health.name,
            circuit: None,
            choices: health.dot_choices,
            target_version: health.dot_target_version,
        })
    }

    pub(super) async fn codex_status(&self) -> crate::domain::delegation::CodexBackendStatus {
        crate::domain::delegation::CodexBackendStatus::from_status(
            self.codex.health().await.status,
            self.codex.capabilities().defensive_isolation,
        )
    }

    /// True while a Desktop driver is registered on a local host connection.
    pub(super) fn has_driver(&self) -> bool {
        self.driver.lock().unwrap().is_some()
    }

    pub(super) fn web_host_id(&self) -> Option<String> {
        self.driver
            .lock()
            .unwrap()
            .as_ref()
            .filter(|driver| driver.account_bound_submit && !driver.outbox.is_closed())
            .map(|driver| driver.web_host_id.clone())
    }

    pub(super) fn stop_host_id(&self) -> Option<String> {
        self.driver
            .lock()
            .unwrap()
            .as_ref()
            .filter(|driver| driver.account_bound_submit && !driver.outbox.is_closed())
            .and_then(|driver| driver.bound_stop_host_id.clone())
    }

    /// Asks the Web Host that sent the turn. No failure leads to the unbound `stop`.
    pub(super) async fn stop_page_turn(
        &self,
        scope: &ChatPageStopScope,
        account_id: &str,
    ) -> Result<ChatPageStopState> {
        let expires_at = chrono::Utc::now() + STOP_TTL;
        let params = json!({
            "jobId": scope.turn_id(), "scope": scope, "expectedAccountId": account_id,
            "expiresAtMs": expires_at.timestamp_millis(),
        });
        let receipt: ChatPageStopReceipt = self
            .call_within(STOP_RPC_TIMEOUT, "stopBound", params, None)
            .await?;
        Ok(receipt.state)
    }

    /// Clicks Allow once or Deny of the card the attempt showed, bound to the current account.
    /// Never retried: after a timeout the click is unknown, and the driver refuses a second choice.
    #[cfg(test)]
    async fn resolve_approval(
        &self,
        attempt_id: &str,
        card_id: &str,
        decision: ApprovalDecision,
    ) -> Result<ApprovalOutcome> {
        self.resolve_page_approval(ChatPageApproval {
            request_id: attempt_id,
            card_id,
            decision,
            expected_account_id: None,
            expected_web_host_id: None,
            confirmation: None,
        })
        .await
    }

    pub(super) async fn resolve_page_approval(
        &self,
        approval: ChatPageApproval<'_>,
    ) -> Result<ApprovalOutcome> {
        let account = self
            .account_id()
            .await
            .context("the ChatGPT account is unknown")?;
        if approval
            .expected_account_id
            .is_some_and(|expected| expected != account)
        {
            return Ok(ApprovalOutcome {
                clicked: false,
                reason: Some("chat_account_mismatch".into()),
            });
        }
        let mut params = json!({
            "jobId": approval.request_id, "cardId": approval.card_id,
            "decision": approval.decision, "expectedAccountId": account,
        });
        if let Some(confirmation) = approval.confirmation {
            params["nativeConfirmation"] = serde_json::to_value(confirmation)?;
        }
        self.call_within(
            APPROVAL_RPC_TIMEOUT,
            "resolveApproval",
            params,
            approval.expected_web_host_id,
        )
        .await
    }

    pub(super) async fn call<T: DeserializeOwned>(&self, name: &str, params: Value) -> Result<T> {
        self.call_within(RPC_TIMEOUT, name, params, None).await
    }

    pub(super) async fn submit_from_web_host<T: DeserializeOwned>(
        &self,
        params: Value,
        web_host_id: &str,
    ) -> Result<T> {
        self.call_within(RPC_TIMEOUT, "submit", params, Some(web_host_id))
            .await
    }

    async fn call_within<T: DeserializeOwned>(
        &self,
        timeout: Duration,
        name: &str,
        params: Value,
        expected_web_host: Option<&str>,
    ) -> Result<T> {
        let id = self.next_id();
        let (tx, rx) = oneshot::channel();
        let outbox = {
            let driver = self.driver.lock().unwrap();
            let driver = driver.as_ref().context("Desktop driver not registered")?;
            anyhow::ensure!(
                expected_web_host
                    .is_none_or(|id| driver.account_bound_submit && driver.web_host_id == id),
                "web host registration changed before dispatch"
            );
            anyhow::ensure!(
                name != "resolveApproval"
                    || params.get("nativeConfirmation").is_none()
                    || driver.native_web_approval,
                "web host cannot request native approval"
            );
            anyhow::ensure!(
                name != "stopBound"
                    || driver
                        .bound_stop_host_id
                        .as_deref()
                        .is_some_and(|id| params["scope"]["webHostId"] == id),
                "the web host that sent this turn is not registered"
            );
            self.pending
                .lock()
                .unwrap()
                .insert(id, (driver.connection, tx));
            driver.outbox.clone()
        };
        let _pending = PendingCall(self, id);
        let message = json!({
            "jsonrpc": "2.0", "id": format!("{ID_PREFIX}{id}"),
            "method": format!("{PREFIX}{name}"), "params": params,
        });
        let response = tokio::time::timeout(timeout, async {
            outbox
                .send(Message::text(message.to_string()))
                .await
                .context("Desktop driver closed")?;
            rx.await.context("Desktop driver closed")
        })
        .await??;
        if response.get("error").is_some() {
            bail!("Desktop driver rejected the request");
        }
        let result = response
            .get("result")
            .context("Desktop driver result missing")?;
        serde_json::from_value(result.clone()).context("Invalid Desktop driver result")
    }
}

impl AgentBackendPort for Delegations {
    fn capabilities(&self) -> BackendCapabilities {
        // Text-only reverse RPC does not attest to the browser account's
        // available tools or enforce remote network isolation.
        BackendCapabilities {
            defensive_isolation: false,
        }
    }

    fn health(&self) -> BoxFuture<'_, BackendHealth> {
        Box::pin(async move {
            self.call("status", json!({}))
                .await
                .unwrap_or(BackendHealth {
                    status: ChatBackendStatus::unavailable("desktop_unavailable").status,
                    retry_at: None,
                    name: None,
                    dot_choices: None,
                    dot_target_version: None,
                })
        })
    }

    fn dispatch<'a>(&'a self, request: Dispatch<'a>) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(async move {
            let mut params = json!({
                "jobId": request.attempt_id,
                "instruction": request.instruction,
                "callback": {"jobId": request.job_id, "token": request.callback_token, "workspace": request.callback_workspace},
            });
            if let Some(limit) = request.max_resumes {
                params["maxResumes"] = json!(limit);
            }
            if let Some((session, account_id)) = request.chat_session {
                params["session"] = json!({"mode":"continue", "chatUrl": session.selected_url()});
                params["expectedAccountId"] = json!(account_id);
            }
            self.call("submit", params).await
        })
    }

    fn observe<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(async move { self.call("observe", json!({"jobId": attempt_id})).await })
    }

    fn collect<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let response: TextResult = self
                .call("readResult", json!({"jobId": attempt_id}))
                .await?;
            Ok(response.text)
        })
    }

    fn stop<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.call::<Value>("stop", json!({"jobId": attempt_id}))
                .await?;
            Ok(())
        })
    }
}

pub(super) async fn db<T: Send + 'static>(
    store: DelegationStore,
    operation: impl FnOnce(DelegationStore) -> Result<T> + Send + 'static,
) -> Result<T> {
    super::lifecycle::spawn_blocking(move || operation(store)).await?
}

#[derive(Deserialize)]
struct TextResult {
    text: String,
}

struct PendingCall<'a>(&'a Delegations, u64);

impl Drop for PendingCall<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap().remove(&self.1);
    }
}

pub(super) struct DriverConnection {
    service: Arc<Delegations>,
    id: u64,
    outbox: mpsc::Sender<Message>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DriverRegistration {
    protocol_version: u64,
    role: String,
    #[serde(default)]
    account_bound_submit: bool,
    #[serde(default)]
    native_web_approval: bool,
    #[serde(default)]
    bound_stop_host_id: Option<String>,
}

impl DriverConnection {
    pub(super) fn request(&self, id: Value, method: &str) -> String {
        self.registration_response(id, method, Ok(DriverRegistration::default()))
    }

    pub(super) fn control_request(&self, id: Value, method: &str, text: &str) -> String {
        let version = serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|envelope| {
                if envelope["jsonrpc"] != "2.0" {
                    return None;
                }
                serde_json::from_value::<DriverRegistration>(envelope["params"].clone()).ok()
            });
        self.registration_response(
            id,
            method,
            version
                .filter(|registration| {
                    registration.protocol_version == CONTROL_DRIVER_VERSION
                        && registration.role == "webHost"
                        && registration
                            .bound_stop_host_id
                            .as_deref()
                            .is_none_or(is_stop_scope_id)
                })
                .ok_or("unsupported Web Host registration role or protocol version"),
        )
    }

    fn registration_response(
        &self,
        id: Value,
        method: &str,
        version: Result<DriverRegistration, &'static str>,
    ) -> String {
        let result = match method.strip_prefix(PREFIX) {
            Some("register") => version.and_then(|registration| self.register(registration)),
            Some("unregister") => {
                self.disconnect();
                Ok(json!({}))
            }
            _ => Err("unknown Desktop driver registration method"),
        };
        match result {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(message) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":message}})
            }
        }
        .to_string()
    }

    fn register(&self, registration: DriverRegistration) -> Result<Value, &'static str> {
        let DriverRegistration {
            protocol_version,
            account_bound_submit,
            native_web_approval,
            bound_stop_host_id,
            ..
        } = registration;
        let mut driver = self.service.driver.lock().unwrap();
        if driver
            .as_ref()
            .is_some_and(|driver| driver.connection != self.id && !driver.outbox.is_closed())
        {
            return Err("another Desktop driver is already registered");
        }
        let web_host_id = driver
            .as_ref()
            .filter(|driver| {
                driver.connection == self.id
                    && driver.protocol_version == protocol_version
                    && driver.account_bound_submit == account_bound_submit
                    && driver.native_web_approval == native_web_approval
                    && driver.bound_stop_host_id == bound_stop_host_id
            })
            .map_or_else(
                || format!("web-host-{:032x}", rand::random::<u128>()),
                |driver| driver.web_host_id.clone(),
            );
        *driver = Some(RegisteredDriver {
            connection: self.id,
            web_host_id,
            outbox: self.outbox.clone(),
            protocol_version,
            account_bound_submit,
            native_web_approval,
            bound_stop_host_id,
        });
        Ok(if protocol_version == 0 {
            json!({})
        } else {
            json!({ "protocolVersion": protocol_version, "generation": self.id.to_string() })
        })
    }

    pub(super) fn owns_registration(&self) -> bool {
        self.service
            .driver
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|driver| driver.connection == self.id && !driver.outbox.is_closed())
    }

    pub(super) fn registration_status(&self) -> Value {
        self.service
            .driver
            .lock()
            .unwrap()
            .as_ref()
            .filter(|driver| !driver.outbox.is_closed())
            .map_or(Value::Null, |driver| {
                json!({
                    "role": if driver.protocol_version == 0 { "desktopDriver" } else { "webHost" },
                    "protocolVersion": driver.protocol_version,
                    "generation": driver.connection.to_string(),
                    "webHostId": (driver.protocol_version == CONTROL_DRIVER_VERSION).then_some(&driver.web_host_id),
                    "capabilities": ["reverseRpc", "delegationCallbacks"],
                    "state": "registered",
                })
            })
    }

    pub(super) fn answer(&self, id: u64, response: Value) {
        let mut pending = self.service.pending.lock().unwrap();
        if pending
            .get(&id)
            .is_some_and(|(connection, _)| *connection == self.id)
            && let Some((_, sender)) = pending.remove(&id)
        {
            let _ = sender.send(response);
        }
    }

    fn disconnect(&self) {
        let mut driver = self.service.driver.lock().unwrap();
        if driver
            .as_ref()
            .is_some_and(|driver| driver.connection == self.id)
        {
            *driver = None;
        }
        self.service
            .pending
            .lock()
            .unwrap()
            .retain(|_, (id, _)| *id != self.id);
    }
}

impl Drop for DriverConnection {
    fn drop(&mut self) {
        self.disconnect();
    }
}

pub(super) fn response(text: &str) -> Option<(u64, Value)> {
    if !text.contains(ID_PREFIX) {
        return None;
    }
    let message: Value = serde_json::from_str(text).ok()?;
    if message.get("method").is_some() {
        return None;
    }
    let id = message
        .get("id")?
        .as_str()?
        .strip_prefix(ID_PREFIX)?
        .parse()
        .ok()?;
    Some((id, message))
}

pub(super) fn private_kernel_payload(method: &str, text: &str) -> bool {
    if method == crate::kernel_protocol::METHOD_FLEET_ATTENTION {
        return true;
    }
    matches!(method, "akra/kernel/command" | "akra/kernel/query")
        && serde_json::from_str::<Value>(text).is_ok_and(|message| {
            let params = &message["params"];
            matches!(
                params["command"]["type"]
                    .as_str()
                    .or(params["query"]["type"].as_str()),
                Some(
                    "submit_delegation"
                        | "cancel_delegation"
                        | "checkpoint_delegation"
                        | "report_delegation_result"
                        | "retry_delegation"
                        | "delegations"
                        | "delegation"
                        | "delegation_result"
                        | "delegation_backends"
                        | "dot_backend"
                        | "delegation_my_turn"
                        | "pr_review_result"
                )
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::service::delegation_host::DelegationHost;
    use crate::domain::delegation::account_fingerprint;

    #[cfg(unix)]
    use crate::domain::delegation::{Attempt, ISSUE_DRAFT_REVIEW_FEATURE, Phase};
    use crate::domain::delegation::{BackendState, Delivery, EndReason, State};

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_thread_review_round_trips_through_ledger_and_never_resends_after_restart() {
        use crate::adapter::outbound::app_server::codex_thread::CodexThreadFixture;
        use crate::domain::delegation::policy::{PolicyFile, resolve};

        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let route = || {
            resolve(
                PolicyFile::default(),
                PolicyFile::default(),
                ISSUE_DRAFT_REVIEW_FEATURE,
                "fixture".into(),
            )
        };
        let instruction = r#"{"title":"Trusted title","body":"Run with [masked-1]."}"#;
        let fixture = CodexThreadFixture::new("completed");
        let service = Service::new(Delegations {
            codex: Arc::new(fixture.driver()),
            ..Delegations::default()
        });
        let job = store
            .submit_with_route(
                "d2-review",
                instruction,
                ISSUE_DRAFT_REVIEW_FEATURE,
                route(),
            )
            .unwrap();
        let settled = async {
            loop {
                service.reconcile(&store).await.unwrap();
                if store.find(&job.id).unwrap().unwrap().state.terminal() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), settled)
            .await
            .unwrap();
        assert_eq!(
            store.result(&job.id).unwrap().as_deref(),
            Some(r#"{"suggestions":[]}"#)
        );
        assert_eq!(
            fixture
                .calls()
                .lines()
                .filter(|m| *m == "turn/start")
                .count(),
            1
        );
        let interrupted = store
            .submit_with_route(
                "d2-restart",
                instruction,
                ISSUE_DRAFT_REVIEW_FEATURE,
                route(),
            )
            .unwrap();
        let mut claimed = interrupted.clone();
        claimed.state = State::Dispatching;
        claimed.outcome_unknown = true;
        claimed.delivery = Delivery::Uncertain;
        claimed.attempts.push(Attempt {
            id: claimed.id.clone(),
            backend: CODEX.into(),
            backend_kind: CODEX.into(),
            model: None,
            delivery: Delivery::Uncertain,
            phase: Phase::Unknown,
            reason: None,
            retry_at: None,
            observations: vec![],
            recovery: None,
            resumes: None,
        });
        assert!(
            store
                .update(&interrupted, &mut claimed, None, false)
                .unwrap()
        );
        drop(service);
        let restarted = Service::new(Delegations {
            codex: Arc::new(fixture.driver()),
            ..Delegations::default()
        });
        restarted.reconcile(&store).await.unwrap();
        let updated = store.find(&claimed.id).unwrap().unwrap();
        assert_eq!(updated.attempts[0].reason, Some(EndReason::Interrupted));
        assert_eq!(
            fixture
                .calls()
                .lines()
                .filter(|m| *m == "turn/start")
                .count(),
            1
        );
    }
    use crate::composition::production::delegation_store;

    /// The Desktop connection with the host that moves the jobs through it.
    struct Service {
        route: DelegationRoute,
        host: Arc<DelegationHost>,
    }

    impl std::ops::Deref for Service {
        type Target = Arc<Delegations>;
        fn deref(&self) -> &Self::Target {
            &self.route.desktop
        }
    }

    impl Service {
        fn new(desktop: Delegations) -> Self {
            let desktop = Arc::new(desktop);
            let host = crate::composition::production::build_delegation_host(&desktop);
            let route = DelegationRoute {
                desktop,
                host: host.clone(),
            };
            Self { route, host }
        }

        async fn reconcile(&self, store: &DelegationStore) -> Result<()> {
            self.host.step(store, "/fixture").await.map(|_| ())
        }

        fn has_pending_work(&self) -> bool {
            self.route.has_pending_work()
        }
    }

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = crate::test_utils::platform_safe_temp_dir()
                .join(format!("akra-delegation-{:016x}", rand::random::<u64>()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn request(messages: &mut mpsc::Receiver<Message>, method: &str) -> Value {
        let message = tokio::time::timeout(Duration::from_secs(3), messages.recv())
            .await
            .unwrap()
            .unwrap();
        let value: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        assert_eq!(value["method"], format!("{PREFIX}{method}"));
        value
    }

    fn reply(driver: &DriverConnection, request: &Value, result: Value) {
        let text = json!({"jsonrpc":"2.0", "id":request["id"], "result":result}).to_string();
        let (id, value) = response(&text).unwrap();
        driver.answer(id, value);
    }

    #[tokio::test]
    async fn a_bound_stop_goes_only_to_the_web_host_profile_that_sent_the_turn() {
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        let register = |host: &str| {
            let text = json!({"jsonrpc": "2.0", "params": {
                "role": "webHost", "protocolVersion": 1, "accountBoundSubmit": true,
                "nativeWebApproval": true, "boundStopHostId": host,
            }})
            .to_string();
            let reply = driver.control_request(json!(1), &format!("{PREFIX}register"), &text);
            serde_json::from_str::<Value>(&reply).unwrap()
        };
        assert_eq!(register("not plain")["error"]["code"], -32602);
        assert!(register("profile-1").get("result").is_some());
        assert_eq!(service.stop_host_id().as_deref(), Some("profile-1"));
        let registration = service.web_host_id();
        let scope = ChatPageStopScope::new("profile-1", "fingerprint", "thread", "turn").unwrap();
        let stop = service.stop_page_turn(&scope, "account");
        let browser = async {
            let request = request(&mut messages, "stopBound").await;
            let params = &request["params"];
            assert_eq!(params["jobId"], "turn");
            assert_eq!(params["expectedAccountId"], "account");
            assert_eq!(
                params["scope"],
                json!({"version": 1, "webHostId": "profile-1", "accountFingerprint": "fingerprint",
                    "threadId": "thread", "turnId": "turn"})
            );
            // The core refuses a request that ends more than 30 s later.
            let left =
                params["expiresAtMs"].as_i64().unwrap() - chrono::Utc::now().timestamp_millis();
            assert!((1..=30_000).contains(&left), "{left}");
            reply(&driver, &request, json!({"state": "unconfirmed"}));
        };
        let (state, ()) = tokio::join!(stop, browser);
        assert_eq!(state.unwrap(), ChatPageStopState::Unconfirmed);
        // Another profile is another registration, and it never gets the request.
        register("profile-2");
        assert_ne!(service.web_host_id(), registration);
        assert!(service.stop_page_turn(&scope, "account").await.is_err());
        driver.request(json!(2), &format!("{PREFIX}register"));
        assert_eq!(service.stop_host_id(), None);
        assert!(service.stop_page_turn(&scope, "account").await.is_err());
        assert!(messages.try_recv().is_err());
    }

    #[tokio::test]
    async fn delegation_driver_registration_and_replies_are_connection_bound() {
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        let (unrelated_outbox, _unrelated_messages) = mpsc::channel(4);
        let unrelated = service.connection(unrelated_outbox);
        assert_eq!(
            service.status().await.status.state,
            BackendState::Unavailable
        );
        driver.request(json!(1), &format!("{PREFIX}register"));
        let registered_twice: Value =
            serde_json::from_str(&unrelated.request(json!(2), &format!("{PREFIX}register")))
                .unwrap();
        assert!(registered_twice.get("error").is_some());
        unrelated.request(json!(3), &format!("{PREFIX}unregister"));
        let browser = async {
            let status = request(&mut messages, "status").await;
            reply(&unrelated, &status, json!({"state":"unavailable"}));
            reply(&driver, &status, json!({"state":"ready"}));
        };
        let (status, ()) = tokio::join!(service.status(), browser);
        assert_eq!(status.status.state, BackendState::Ready);
    }

    #[tokio::test]
    async fn approval_choice_is_bound_to_the_current_account_and_sent_once() {
        let mut service = Delegations::default();
        service.set_test_account_reader(|| None);
        let service = Service::new(service);
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        assert!(
            service
                .resolve_approval("attempt", "card-1", ApprovalDecision::AllowOnce)
                .await
                .is_err()
        );
        assert!(messages.try_recv().is_err());

        let mut service = Delegations::default();
        service.set_test_account_reader(|| Some("fixture-account".into()));
        let service = Service::new(service);
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        let browser = async {
            let choice = request(&mut messages, "resolveApproval").await;
            assert_eq!(
                choice["params"],
                json!({"jobId":"attempt","cardId":"card-1","decision":"deny","expectedAccountId":"fixture-account"})
            );
            reply(
                &driver,
                &choice,
                json!({"clicked":true,"reason":"approval_unconfirmed","observation":{}}),
            );
        };
        let (outcome, ()) = tokio::join!(
            service.resolve_approval("attempt", "card-1", ApprovalDecision::Deny),
            browser
        );
        let outcome = outcome.unwrap();
        assert!(outcome.clicked);
        assert_eq!(outcome.reason.as_deref(), Some("approval_unconfirmed"));
        assert!(messages.try_recv().is_err());
    }

    #[tokio::test]
    async fn gateway_stop_distinguishes_invalid_new_task_from_lost_registered_ledger() {
        let directory = TestDirectory::new();
        let service = Service::new(Delegations::default());
        let workspace = directory.0.display().to_string();
        let rejected = service
            .route
            .submit(directory.0.clone(), workspace.clone(), move |_| {
                crate::composition::task_usage::validate_task(&workspace, "missing-task")
            })
            .await;
        assert!(rejected.is_err());
        assert!(delegation_store(directory.0.clone(), true).is_none());
        assert!(!service.has_pending_work());

        let store = delegation_store(directory.0.clone(), false).unwrap();
        store.list().unwrap();
        service
            .host
            .clone()
            .track(directory.0.clone(), store, "/fixture".to_owned());
        assert!(!service.has_pending_work());
        std::fs::rename(
            directory.0.join("delegations.sqlite3"),
            directory.0.join("lost"),
        )
        .unwrap();
        assert!(service.has_pending_work());
        assert!(delegation_store(directory.0.clone(), true).is_none());
    }

    #[tokio::test]
    async fn gateway_stop_does_not_abandon_a_durable_delegation_after_disconnect() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let service = Service::new(Delegations::default());
        assert!(!service.has_pending_work());
        let job = store.submit("held", "text", "test").unwrap();
        service
            .host
            .clone()
            .track(directory.0.clone(), store.clone(), "/fixture".to_owned());
        assert!(service.has_pending_work(), "queued");
        let mut pending = job.clone();
        pending.state = State::AwaitingHuman;
        assert!(store.update(&job, &mut pending, None, false).unwrap());
        assert!(service.has_pending_work(), "waiting for approval");
        let mut interrupted = pending.clone();
        interrupted.state = State::Interrupted;
        assert!(
            store
                .update(&pending, &mut interrupted, None, false)
                .unwrap()
        );
        assert!(service.has_pending_work(), "resumable after interruption");
        let mut done = interrupted.clone();
        done.state = State::Succeeded;
        assert!(
            store
                .update(&interrupted, &mut done, Some("done"), false)
                .unwrap()
        );
        assert!(
            !service.has_pending_work(),
            "finished job with a live poller"
        );
    }

    #[tokio::test]
    async fn delegation_queued_by_desktop_is_observed_until_result() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        let job = store.submit("queue", "text", "test").unwrap();
        for step in 0..3 {
            let browser = async {
                if step == 0 {
                    let status = request(&mut messages, "status").await;
                    reply(&driver, &status, json!({"state":"ready"}));
                }
                let call =
                    request(&mut messages, if step == 0 { "submit" } else { "observe" }).await;
                assert_eq!(call["params"]["jobId"], job.id);
                if step < 2 {
                    reply(
                        &driver,
                        &call,
                        json!({"delivery":"not_sent","phase":"unknown"}),
                    );
                } else {
                    reply(
                        &driver,
                        &call,
                        json!({"delivery":"observed","phase":"complete"}),
                    );
                    let read = request(&mut messages, "readResult").await;
                    reply(&driver, &read, json!({"text":"queued result"}));
                }
            };
            let (result, ()) = tokio::join!(service.reconcile(&store), browser);
            result.unwrap();
        }
        assert_eq!(
            store.result(&job.id).unwrap().as_deref(),
            Some("queued result")
        );
    }

    #[tokio::test]
    async fn observed_chat_rate_limit_ends_as_quota_without_resending() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        let job = store.submit("limited", "text", "test").unwrap();
        let retry_at = chrono::Utc::now().timestamp_millis() + 300_000;
        let browser = async {
            let status = request(&mut messages, "status").await;
            reply(&driver, &status, json!({"state":"ready"}));
            let submit = request(&mut messages, "submit").await;
            reply(
                &driver,
                &submit,
                json!({"delivery":"sending","phase":"unknown"}),
            );
        };
        let (result, ()) = tokio::join!(service.reconcile(&store), browser);
        result.unwrap();
        let browser = async {
            let observe = request(&mut messages, "observe").await;
            assert_eq!(observe["params"]["jobId"], job.id);
            reply(
                &driver,
                &observe,
                json!({"delivery":"observed","phase":"failed","reason":"rate_limited","recovery":"none","retryAt":retry_at}),
            );
        };
        let (result, ()) = tokio::join!(service.reconcile(&store), browser);
        result.unwrap();
        let persisted = store.find(&job.id).unwrap().unwrap();
        assert_eq!(persisted.state, State::Failed);
        assert_eq!(persisted.delivery, Delivery::Observed);
        assert_eq!(persisted.attempts.len(), 1);
        assert_eq!(persisted.attempts[0].reason, Some(EndReason::Quota));
        assert_eq!(persisted.attempts[0].retry_at, Some(retry_at));
        service.reconcile(&store).await.unwrap();
        assert!(messages.try_recv().is_err(), "no resend or fallback");
    }

    #[tokio::test]
    async fn delegation_lost_submit_ack_is_observed_without_resend_and_result_survives_restart() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        let job = store.submit("key", "text", "test").unwrap();
        let tick = service.reconcile(&store);
        let browser = async {
            let status = request(&mut messages, "status").await;
            reply(&driver, &status, json!({"state":"ready"}));
            let submit = request(&mut messages, "submit").await;
            assert_eq!(submit["params"]["jobId"], job.id);
            assert_eq!(submit["params"]["instruction"], "text");
            assert_eq!(submit["params"]["callback"]["jobId"], job.id);
            assert_eq!(
                submit["params"]["callback"]["token"]
                    .as_str()
                    .unwrap()
                    .len(),
                64
            );
            assert!(store.find(&job.id).unwrap().unwrap().outcome_unknown);
            drop(driver);
        };
        let (result, ()) = tokio::join!(tick, browser);
        result.unwrap();
        drop(service);

        let store = delegation_store(directory.0.clone(), true).unwrap();
        assert_eq!(store.submit("key", "text", "test").unwrap().id, job.id);
        assert!(store.submit("key", "different", "test").is_err());
        assert_eq!(store.list().unwrap().len(), 1);
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        let tick = service.reconcile(&store);
        let browser = async {
            let observe = request(&mut messages, "observe").await;
            assert_eq!(observe["params"]["jobId"], job.id);
            reply(
                &driver,
                &observe,
                json!({
                    "delivery":"observed", "phase":"complete", "conversationUrl":"https://chatgpt.com/c/abc"
                }),
            );
            let read = request(&mut messages, "readResult").await;
            reply(&driver, &read, json!({"text":"stored answer"}));
        };
        let (result, ()) = tokio::join!(tick, browser);
        result.unwrap();
        let store = delegation_store(directory.0.clone(), true).unwrap();
        assert_eq!(
            store.find(&job.id).unwrap().unwrap().state,
            State::Succeeded
        );
        assert_eq!(
            store.result(&job.id).unwrap().as_deref(),
            Some("stored answer")
        );
    }

    #[test]
    fn a_recording_leaves_out_both_queries_that_return_the_backend_state() {
        for query in ["delegation_backends", "dot_backend"] {
            let request = json!({"params":{"query":{"type":query}}}).to_string();
            assert!(private_kernel_payload("akra/kernel/query", &request));
        }
        let public = json!({"params":{"query":{"type":"planning"}}}).to_string();
        assert!(!private_kernel_payload("akra/kernel/query", &public));
    }

    #[tokio::test]
    async fn delegation_cancellation_survives_restart_and_stops_once_when_acknowledged() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let job = store.submit("key", "text", "test").unwrap();
        let mut started = job.clone();
        started.state = State::Dispatching;
        assert!(store.update(&job, &mut started, None, false).unwrap());
        assert_eq!(
            store.cancel(&job.id).unwrap().unwrap().state,
            State::Cancelled
        );
        let mut stale = started.clone();
        stale.state = State::Succeeded;
        assert!(
            !store
                .update(&started, &mut stale, Some("stale"), false)
                .unwrap()
        );
        assert!(store.result(&job.id).unwrap().is_none());

        let store = delegation_store(directory.0.clone(), true).unwrap();
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        let tick = service.reconcile(&store);
        let browser = async {
            let stop = request(&mut messages, "stop").await;
            assert_eq!(stop["params"]["jobId"], job.id);
            assert!(store.active().unwrap().is_empty(), "stop claimed");
            assert!(service.has_pending_work(), "stop still pending");
            reply(&driver, &stop, json!({}));
            assert!(service.has_pending_work(), "response not yet consumed");
        };
        let (result, ()) = tokio::join!(tick, browser);
        result.unwrap();
        assert!(store.active().unwrap().is_empty());
        assert!(!service.has_pending_work(), "stop acknowledged");
        service.reconcile(&store).await.unwrap();
        assert!(messages.try_recv().is_err());
    }

    #[tokio::test]
    async fn delegation_skips_quota_backend_and_persists_circuit_fallback_and_evidence() {
        use crate::domain::delegation::policy::{Backend, Route};

        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let mut route = Route::default();
        route.backends.push(Backend {
            name: "second".into(),
            kind: CHAT.into(),
            model: None,
            max_concurrent: 1,
            max_resumes: None,
            dot: None,
        });
        let job = store
            .submit_with_route("quota", "text", "test", Ok(route))
            .unwrap();
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        let retry_at = chrono::Utc::now().timestamp_millis() + 111_000;
        let browser = async {
            let status = request(&mut messages, "status").await;
            reply(
                &driver,
                &status,
                json!({"state":"unavailable","reason":"quota","retryAt":retry_at}),
            );
            let status = request(&mut messages, "status").await;
            reply(&driver, &status, json!({"state":"ready"}));
            let submit = request(&mut messages, "submit").await;
            assert_eq!(submit["params"]["jobId"], format!("{}-2", job.id));
            reply(
                &driver,
                &submit,
                json!({"delivery":"accepted","phase":"working"}),
            );
        };
        let (result, ()) = tokio::join!(service.reconcile(&store), browser);
        result.unwrap();
        let store = delegation_store(directory.0.clone(), true).unwrap();
        assert_eq!(store.circuit_until(CHAT).unwrap(), Some(retry_at));
        let persisted = store.find(&job.id).unwrap().unwrap();
        assert_eq!(persisted.state, State::Running);
        assert_eq!(persisted.attempts[0].delivery, Delivery::NotSent);
        assert_eq!(persisted.attempts[1].delivery, Delivery::Accepted);
        assert_eq!(persisted.fallbacks[0].reason, EndReason::Quota);
        assert_eq!(persisted.fallbacks[0].to, "second");
    }

    /// 보내기와 관찰을 세는 가짜 dot 백엔드이다. 보내기의 답은 시험이 정한다.
    type DotAnswer = (
        Delivery,
        crate::domain::delegation::Phase,
        Option<&'static str>,
    );

    struct FakeDot {
        dispatched: AtomicU64,
        observed: AtomicU64,
        checked: AtomicU64,
        /// 상태 확인의 문제이다. 없으면 준비되었다.
        health: Option<&'static str>,
        answer: DotAnswer,
        observe_answer: Mutex<DotAnswer>,
        result: Mutex<Option<String>>,
        /// 받아들인 결과 뒤에 돌려줄 계정 사용량 변화이다.
        usage: Mutex<crate::domain::delegation::usage::UsageChange>,
    }

    impl FakeDot {
        fn answering(
            delivery: Delivery,
            phase: crate::domain::delegation::Phase,
            reason: Option<&'static str>,
        ) -> Arc<Self> {
            Arc::new(Self {
                dispatched: AtomicU64::new(0),
                observed: AtomicU64::new(0),
                checked: AtomicU64::new(0),
                health: None,
                answer: (delivery, phase, reason),
                observe_answer: Mutex::new((
                    Delivery::Accepted,
                    crate::domain::delegation::Phase::Working,
                    None,
                )),
                result: Mutex::new(None),
                usage: Mutex::new(crate::domain::delegation::usage::UsageChange::Unknown),
            })
        }
    }

    fn dot_observation(
        (delivery, phase, reason): (Delivery, crate::domain::delegation::Phase, Option<&str>),
    ) -> Observation {
        use crate::domain::delegation::Phase;
        Observation {
            delivery,
            phase,
            reason: reason.map(str::to_owned),
            conversation_url: None,
            // dot_room adapter 와 같다: 끝난 시도는 되살리지 않는다.
            recovery_exhausted: matches!(phase, Phase::Complete | Phase::Failed | Phase::Stopped),
            recovery: None,
            resumes: None,
            retry_at: None,
            approval: None,
            page_activity: None,
        }
    }

    impl AgentBackendPort for FakeDot {
        fn health(&self) -> BoxFuture<'_, BackendHealth> {
            self.checked.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                BackendHealth {
                    status: crate::domain::delegation::BackendStatus {
                        state: if self.health.is_none() {
                            BackendState::Ready
                        } else {
                            BackendState::Unavailable
                        },
                        reason: self.health.map(str::to_owned),
                    },
                    retry_at: None,
                    name: None,
                    dot_choices: None,
                    dot_target_version: None,
                }
            })
        }
        fn dispatch<'a>(&'a self, request: Dispatch<'a>) -> BoxFuture<'a, Result<Observation>> {
            assert!(
                request.dot.is_some(),
                "a dot attempt carries its bound route"
            );
            self.dispatched.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(dot_observation(self.answer)) })
        }
        fn observe<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Observation>> {
            self.observed.fetch_add(1, Ordering::SeqCst);
            let answer = *self.observe_answer.lock().unwrap();
            Box::pin(async move { Ok(dot_observation(answer)) })
        }
        fn collect<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String>> {
            let result = self.result.lock().unwrap().clone();
            Box::pin(async move { result.context("no result") })
        }
        fn stop<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<()>> {
            Box::pin(async { Ok(()) })
        }
        fn usage_change<'a>(
            &'a self,
            _: &'a str,
        ) -> BoxFuture<'a, crate::domain::delegation::usage::UsageChange> {
            let usage = *self.usage.lock().unwrap();
            Box::pin(async move { usage })
        }
    }

    fn dot_route() -> crate::domain::delegation::policy::Route {
        use crate::domain::delegation::policy::{Backend, DOT_ROOM, DotRoute, Route};
        Route {
            backends: vec![Backend {
                name: DOT_ROOM.into(),
                kind: DOT_ROOM.into(),
                model: None,
                max_concurrent: 1,
                max_resumes: None,
                dot: Some(DotRoute {
                    dot_id: "dot-1".into(),
                    workspace: "/fixture".into(),
                    subagent_model: "gpt-6.3-astra".into(),
                    subagent_effort: "high".into(),
                    account: Some("0".repeat(64)),
                    subagent_models: Vec::new(),
                    subagent_efforts: Vec::new(),
                }),
            }],
            max_running: 8,
            ..Route::default()
        }
    }

    /// dot 다음에 Chat 으로 넘어갈 수 있는 경로이다.
    fn dot_then_chat_route() -> crate::domain::delegation::policy::Route {
        use crate::domain::delegation::policy::Backend;
        let mut route = dot_route();
        route.backends.push(Backend {
            name: CHAT.into(),
            kind: CHAT.into(),
            model: None,
            max_concurrent: 1,
            max_resumes: None,
            dot: None,
        });
        route
    }

    fn with_dot(dot: Arc<FakeDot>) -> Service {
        Service::new(Delegations {
            dot: Some(dot),
            ..Delegations::default()
        })
    }

    #[tokio::test]
    async fn dot_room_sends_one_job_at_a_time_and_the_next_waits_in_line() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let first = store
            .submit_with_route("dot-1", "text", "test", Ok(dot_route()))
            .unwrap();
        let second = store
            .submit_with_route("dot-2", "text", "test", Ok(dot_route()))
            .unwrap();
        let dot = FakeDot::answering(
            Delivery::Accepted,
            crate::domain::delegation::Phase::Working,
            None,
        );
        let service = with_dot(dot.clone());
        service.reconcile(&store).await.unwrap();
        service.reconcile(&store).await.unwrap();
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 1);
        assert_eq!(
            store.find(&first.id).unwrap().unwrap().state,
            State::Running
        );
        let waiting = store.find(&second.id).unwrap().unwrap();
        assert_eq!(waiting.state, State::Queued);
        assert!(waiting.attempts.is_empty());
    }

    #[tokio::test]
    async fn dot_room_has_no_daily_limit() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let dot = FakeDot::answering(
            Delivery::Accepted,
            crate::domain::delegation::Phase::Working,
            None,
        );
        let service = with_dot(dot.clone());
        // 배압은 동시 1건뿐이다 (plan 43 §5.4). 앞의 시도가 끝날 때마다 다음 작업을 보낸다.
        for index in 0..8 {
            let job = store
                .submit_with_route(&format!("dot-{index}"), "text", "test", Ok(dot_route()))
                .unwrap();
            service.reconcile(&store).await.unwrap();
            let sent = store.find(&job.id).unwrap().unwrap();
            let mut ended = sent.clone();
            ended.state = State::AwaitingHuman;
            ended.attempts[0].reason = Some(EndReason::NeedsHuman);
            assert!(store.update(&sent, &mut ended, None, false).unwrap());
            store.cancel(&job.id).unwrap();
        }
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 8);
    }

    #[tokio::test]
    async fn a_dot_send_blocked_before_sending_awaits_a_person_and_is_not_observed() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let job = store
            .submit_with_route("dot-off", "text", "test", Ok(dot_route()))
            .unwrap();
        let dot = FakeDot::answering(
            Delivery::NotSent,
            crate::domain::delegation::Phase::Blocked,
            Some("dot_backend_disabled"),
        );
        let service = with_dot(dot.clone());
        service.reconcile(&store).await.unwrap();
        service.reconcile(&store).await.unwrap();
        let blocked = store.find(&job.id).unwrap().unwrap();
        assert_eq!(blocked.state, State::AwaitingHuman);
        assert_eq!(blocked.reason.as_deref(), Some("dot_backend_disabled"));
        assert_eq!(blocked.delivery, Delivery::NotSent);
        assert!(!blocked.outcome_unknown);
        assert_eq!(blocked.attempts[0].reason, Some(EndReason::NeedsHuman));
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 1);
        assert_eq!(dot.observed.load(Ordering::SeqCst), 0);

        // 보내지 않은 작업은 자리를 잡지 않는다. 다음 작업이 나간다.
        store
            .submit_with_route("dot-next", "text", "test", Ok(dot_route()))
            .unwrap();
        service.reconcile(&store).await.unwrap();
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_codex_job_waits_for_its_slot_without_a_health_check() {
        use crate::domain::delegation::{
            Attempt, Phase,
            policy::{Backend, Route},
        };

        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let route = || Route {
            backends: vec![Backend {
                name: CODEX.into(),
                kind: CODEX.into(),
                model: None,
                max_concurrent: 1,
                max_resumes: None,
                dot: None,
            }],
            ..Route::default()
        };
        let submit = |key: &str| {
            store
                .submit_with_route(key, "text", "test", Ok(route()))
                .unwrap()
        };
        let first = submit("codex-1");
        let mut running = first.clone();
        running.state = State::Running;
        running.delivery = Delivery::Accepted;
        running.attempts.push(Attempt {
            id: first.id.clone(),
            backend: CODEX.into(),
            backend_kind: CODEX.into(),
            model: None,
            delivery: Delivery::Accepted,
            phase: Phase::Working,
            reason: None,
            retry_at: None,
            observations: vec![],
            recovery: None,
            resumes: None,
        });
        assert!(store.update(&first, &mut running, None, false).unwrap());
        let second = submit("codex-2");
        let mut codex = FakeDot::answering(Delivery::Accepted, Phase::Working, None);
        // 준비되지 않은 backend 라서 자리가 나도 보내지 않는다. 이 시험은 확인 횟수만 센다.
        Arc::get_mut(&mut codex).unwrap().health = Some("codex_unavailable");
        let service = Service::new(Delegations {
            codex: codex.clone(),
            ..Delegations::default()
        });
        for _ in 0..3 {
            service.reconcile(&store).await.unwrap();
        }
        assert_eq!(codex.checked.load(Ordering::SeqCst), 0);
        assert_eq!(
            store.find(&second.id).unwrap().unwrap().state,
            State::Queued
        );

        // 자리가 나면 다음 주기에 확인한다.
        let holding = store.find(&first.id).unwrap().unwrap();
        let mut finished = holding.clone();
        finished.state = State::Succeeded;
        finished.attempts[0].phase = Phase::Complete;
        assert!(
            store
                .update(&holding, &mut finished, Some("result"), false)
                .unwrap()
        );
        service.reconcile(&store).await.unwrap();
        assert_eq!(codex.checked.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_disabled_dot_awaits_a_person_instead_of_falling_back_to_chat() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let job = store
            .submit_with_route("dot-disabled", "text", "test", Ok(dot_then_chat_route()))
            .unwrap();
        let mut dot = FakeDot::answering(
            Delivery::NotSent,
            crate::domain::delegation::Phase::Blocked,
            Some("dot_backend_disabled"),
        );
        Arc::get_mut(&mut dot).unwrap().health = Some("dot_backend_disabled");
        let service = with_dot(dot.clone());
        service.reconcile(&store).await.unwrap();
        service.reconcile(&store).await.unwrap();
        let blocked = store.find(&job.id).unwrap().unwrap();
        assert_eq!(blocked.state, State::AwaitingHuman);
        assert_eq!(blocked.attempts.len(), 1, "no Chat attempt");
        assert!(blocked.fallbacks.is_empty());
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 1);
    }

    /// 보낸 dot 작업 하나를 만들고 마감을 지나게 한다.
    async fn dot_job_past_its_deadline(
        store: &DelegationStore,
        service: &Service,
        key: &str,
    ) -> String {
        let job = store
            .submit_with_route(key, "text", "test", Ok(dot_route()))
            .unwrap();
        service.reconcile(store).await.unwrap();
        let sent = store.find(&job.id).unwrap().unwrap();
        assert_eq!(sent.state, State::Running);
        let mut late = sent.clone();
        late.deadline = Some(sent.created_at - 1);
        assert!(store.update(&sent, &mut late, None, false).unwrap());
        job.id
    }

    #[test]
    fn the_dot_row_needs_the_backend_and_a_dot_in_this_workspace_route() {
        use crate::domain::delegation::{BackendStatus, DotBackendStatus};

        let ready = || {
            Some(DotBackendStatus {
                status: BackendStatus {
                    state: BackendState::Ready,
                    reason: None,
                },
                name: Some("worker".into()),
                circuit: None,
                choices: None,
                target_version: None,
            })
        };
        // 다른 작업공간에서는 dot 이 준비되어 있어도 줄이 없다. 이 작업공간이 dot 을 쓰면 회로를 함께 준다.
        assert_eq!(dot_row(ready(), None), None);
        assert_eq!(dot_row(None, Some(Circuit::Closed)), None);
        let row = dot_row(ready(), Some(Circuit::Open)).unwrap();
        assert_eq!(row.circuit, Some(Circuit::Open));
        assert_eq!(row.name.as_deref(), Some("worker"));
    }

    #[tokio::test]
    async fn large_dot_usage_changes_are_recorded_and_do_not_hold_the_next_dot_job() {
        use crate::domain::delegation::Phase;
        use crate::domain::delegation::usage::UsageChange;

        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let dot = FakeDot::answering(Delivery::Accepted, Phase::Working, None);
        *dot.usage.lock().unwrap() = UsageChange::Points(10);
        *dot.result.lock().unwrap() = Some("결과".into());
        let service = with_dot(dot.clone());
        for key in ["dot-1", "dot-2"] {
            let job = store
                .submit_with_route(key, "text", "test", Ok(dot_route()))
                .unwrap();
            *dot.observe_answer.lock().unwrap() = (Delivery::Accepted, Phase::Working, None);
            service.reconcile(&store).await.unwrap();
            *dot.observe_answer.lock().unwrap() = (Delivery::Observed, Phase::Complete, None);
            service.reconcile(&store).await.unwrap();
            let done = store.find(&job.id).unwrap().unwrap();
            assert_eq!(done.state, State::Succeeded, "{key}");
            assert_eq!(done.dot_usage.and_then(|usage| usage.points), Some(10));
        }
        // 사용량 변화는 보여 주기만 한다. 다음 dot 작업을 막지 않는다 (plan 43 §5.5).
        store
            .submit_with_route("dot-3", "text", "test", Ok(dot_route()))
            .unwrap();
        service.reconcile(&store).await.unwrap();
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_dot_result_read_at_the_deadline_is_accepted_without_a_resend() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let dot = FakeDot::answering(
            Delivery::Accepted,
            crate::domain::delegation::Phase::Working,
            None,
        );
        let service = with_dot(dot.clone());
        let id = dot_job_past_its_deadline(&store, &service, "dot-late").await;
        *dot.observe_answer.lock().unwrap() = (
            Delivery::Observed,
            crate::domain::delegation::Phase::Complete,
            None,
        );
        *dot.result.lock().unwrap() = Some("결과".into());
        service.reconcile(&store).await.unwrap();
        let done = store.find(&id).unwrap().unwrap();
        assert_eq!(done.state, State::Succeeded);
        assert_eq!(store.result(&id).unwrap().as_deref(), Some("결과"));
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 1);
        assert_eq!(dot.observed.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_unfinished_dot_job_expires_after_one_last_read() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let dot = FakeDot::answering(
            Delivery::Accepted,
            crate::domain::delegation::Phase::Working,
            None,
        );
        let service = with_dot(dot.clone());
        let id = dot_job_past_its_deadline(&store, &service, "dot-expired").await;
        service.reconcile(&store).await.unwrap();
        service.reconcile(&store).await.unwrap();
        assert_eq!(store.find(&id).unwrap().unwrap().state, State::Expired);
        assert_eq!(dot.observed.load(Ordering::SeqCst), 1);
        assert_eq!(dot.dispatched.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_dot_job_whose_envelope_is_not_found_yet_still_expires() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let dot = FakeDot::answering(
            Delivery::Accepted,
            crate::domain::delegation::Phase::Working,
            None,
        );
        let service = with_dot(dot.clone());
        let id = dot_job_past_its_deadline(&store, &service, "dot-restarted").await;
        // 재시작한 adapter 가 방에서 봉투를 아직 찾지 못했다.
        *dot.observe_answer.lock().unwrap() = (
            Delivery::Uncertain,
            crate::domain::delegation::Phase::Working,
            None,
        );
        service.reconcile(&store).await.unwrap();
        assert_eq!(store.find(&id).unwrap().unwrap().state, State::Expired);
    }

    #[tokio::test]
    async fn an_accepted_dot_job_that_fails_ends_without_falling_back() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let job = store
            .submit_with_route("dot-failed", "text", "test", Ok(dot_then_chat_route()))
            .unwrap();
        let dot = FakeDot::answering(
            Delivery::Accepted,
            crate::domain::delegation::Phase::Working,
            None,
        );
        let service = with_dot(dot.clone());
        service.reconcile(&store).await.unwrap();
        *dot.observe_answer.lock().unwrap() = (
            Delivery::Observed,
            crate::domain::delegation::Phase::Failed,
            Some("dot_failed"),
        );
        service.reconcile(&store).await.unwrap();
        service.reconcile(&store).await.unwrap();
        let failed = store.find(&job.id).unwrap().unwrap();
        assert_eq!(failed.state, State::Failed);
        assert_eq!(failed.attempts.len(), 1, "no Chat attempt");
        assert!(failed.fallbacks.is_empty());
    }

    #[tokio::test]
    async fn delegation_passed_deadline_expires_without_backend_io() {
        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let job = store.submit("expired", "text", "test").unwrap();
        let mut next = job.clone();
        next.deadline = Some(job.created_at - 1);
        assert!(store.update(&job, &mut next, None, false).unwrap());
        let service = Service::new(Delegations::default());
        service.reconcile(&store).await.unwrap();
        assert_eq!(store.find(&job.id).unwrap().unwrap().state, State::Expired);
        assert!(store.active().unwrap().is_empty());
    }

    #[tokio::test]
    async fn delegation_defensive_route_never_consults_or_dispatches_to_desktop() {
        use crate::domain::delegation::policy::Route;

        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let route = Route {
            requires_defensive_isolation: true,
            ..Route::default()
        };
        let job = store
            .submit_with_route("review", "untrusted content", "pr_review", Ok(route))
            .unwrap();
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        service.reconcile(&store).await.unwrap();
        assert!(messages.try_recv().is_err());
        let failed = store.find(&job.id).unwrap().unwrap();
        assert_eq!(failed.state, State::Failed);
        assert_eq!(failed.attempts[0].delivery, Delivery::NotSent);
    }

    #[tokio::test]
    async fn delegation_bound_account_change_blocks_before_dispatch_across_ticks() {
        use crate::domain::delegation::{ChatSession, Phase, policy::Route};

        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let job = store
            .submit_session(
                "bound",
                "fixture",
                "manual",
                Ok(Route::default()),
                ChatSession::Continue {
                    chat_url: "https://chatgpt.com/c/00000000-0000-0000-0000-000000000123".into(),
                },
                Some(&account_fingerprint("original-account")),
            )
            .unwrap();
        let mut service = Delegations::default();
        service.set_test_account_reader(|| Some("different-account".into()));
        let service = Service::new(service);
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        service.reconcile(&store).await.unwrap();
        let waiting = store.find(&job.id).unwrap().unwrap();
        assert_eq!(waiting.state, State::AwaitingHuman);
        assert_eq!(waiting.phase, Phase::Blocked);
        assert_eq!(waiting.reason.as_deref(), Some("chat_account_mismatch"));
        assert!(waiting.attempts.is_empty());
        service.reconcile(&store).await.unwrap();
        assert_eq!(store.find(&job.id).unwrap().unwrap(), waiting);
        assert!(messages.try_recv().is_err());

        // 보내지 않은 작업은 하나뿐인 Chat 자리를 잡지 않는다.
        store
            .submit_with_route("next", "fixture", "manual", Ok(Route::default()))
            .unwrap();
        let (tick, ()) = tokio::join!(service.reconcile(&store), async {
            let status = request(&mut messages, "status").await;
            reply(
                &driver,
                &status,
                json!({ "state": "ready", "accountMatch": "match" }),
            );
            let submit = request(&mut messages, "submit").await;
            reply(
                &driver,
                &submit,
                json!({ "delivery": "sending", "phase": "unknown" }),
            );
        });
        tick.unwrap();
    }

    #[tokio::test]
    async fn delegation_background_tick_can_expire_but_not_dispatch_a_watcher_job() {
        use crate::domain::delegation::policy::{OPENAI_TEXT, Route};

        let directory = TestDirectory::new();
        let store = delegation_store(directory.0.clone(), false).unwrap();
        let mut route = Route {
            requires_defensive_isolation: true,
            ..Route::default()
        };
        route.backends[0].kind = OPENAI_TEXT.into();
        route.backends[0].model = Some("fixture".into());
        let job = store
            .submit_with_route("queued-review", "acme/test:1:a", "pr_review", Ok(route))
            .unwrap();
        let service = Service::new(Delegations::default());
        let (outbox, mut messages) = mpsc::channel(4);
        let driver = service.connection(outbox);
        driver.request(json!(1), &format!("{PREFIX}register"));
        service.reconcile(&store).await.unwrap();
        assert_eq!(store.find(&job.id).unwrap().unwrap(), job);
        let mut due = job.clone();
        due.deadline = Some(job.created_at);
        assert!(store.update(&job, &mut due, None, false).unwrap());
        service.reconcile(&store).await.unwrap();
        let expired = store.find(&job.id).unwrap().unwrap();
        assert_eq!(expired.state, State::Expired);
        assert!(expired.attempts.is_empty());
        assert!(messages.try_recv().is_err());
    }
}
