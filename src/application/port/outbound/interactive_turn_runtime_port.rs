// app-server 실행, snapshot 조회, stop 요청은 모두 I/O 경계라 실패할 수 있다.
// application service는 구체 오류 타입보다 failure context 보존이 중요하므로 `anyhow::Result`를 그대로 사용한다.
use anyhow::Result;
use serde::{Deserialize, Serialize};

// `ConversationStreamEvent`는 outbound runtime이 TUI로 보내는 application-level stream contract이다.
// port는 app-server protocol event가 아니라 이 정규화된 enum만 노출한다.
use crate::application::port::conversation_stream::ConversationStreamSender;
// snapshot은 저장된 conversation read model이고, runtime control truth는 중단/제어의 실제 소유자를 나타낸다.
// 둘 다 TUI가 구체 adapter 타입을 몰라도 대화 화면과 제어 버튼을 구성하게 해 주는 domain 값이다.
use crate::domain::conversation::{
    ConversationApprovalDecision, ConversationRuntimeControlTruth, ConversationSnapshot,
    ConversationTurnOptions, ConversationTurnSteerReceipt, ConversationTurnSteerRequest,
};
pub use crate::domain::runtime_capabilities::{
    ConversationRuntimeCapabilities, RuntimeFeatureSupport,
};
use crate::domain::turn_terminal::ConversationTurnTerminalReceipt;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebConversationTurnRequest {
    pub request_id: String,
    pub target: WebConversationTarget,
    pub prompt: String,
    #[serde(default)]
    pub images: Vec<WebConversationImage>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub approval_handoff: Option<WebConversationApprovalHandoff>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebConversationApprovalHandoff {
    ChatgptPoc,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WebConversationTarget {
    New {
        /// Repository Kernel workspace that owns the task. Linked worktrees share it.
        workspace: String,
        task_id: String,
        tool_host_id: Option<String>,
        /// Worktree where the turn runs (#3732). Set by composition, never by the client.
        #[serde(skip)]
        execution_cwd: Option<String>,
    },
    Existing {
        thread_id: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebConversationImage {
    pub mime_type: String,
    pub data: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebConversationTurnReceipt {
    pub thread_id: String,
    pub turn_id: String,
    pub request_id: Option<String>,
    pub state: WebConversationTurnState,
    pub delivery: WebConversationDelivery,
    pub error: Option<String>,
    pub web_host_id: Option<String>,
    pub action_required: Option<WebConversationAction>,
    pub tool_observations: Vec<WebToolObservation>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebConversationDelivery {
    Queued,
    Unknown,
    Observed,
    NotSent,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebConversationAction {
    SignIn,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebToolObservation {
    pub item_id: String,
    pub app: String,
    pub tool: String,
    pub tool_host: Option<WebConversationToolHost>,
    pub record_answered: Option<bool>,
    pub execution: WebToolExecution,
    pub observation: Option<WebToolAdvisory>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WebToolExecution {
    ChatgptExecutionUnverified,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebToolAdvisory {
    pub trust: WebToolAdvisoryTrust,
    pub outcome: String,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WebToolAdvisoryTrust {
    LocalAdvisory,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebConversationTurnState {
    Running,
    Completed,
    Interrupted,
    Failed,
}

#[derive(Debug)]
pub struct WebConversationThread {
    pub snapshot: ConversationSnapshot,
    pub provider: String,
    pub task_id: Option<String>,
    pub repository_workspace: Option<String>,
    pub tool_host: Option<WebConversationToolHost>,
    pub turns: Vec<WebConversationTurnReceipt>,
    pub pending_approval: Option<WebConversationPendingApproval>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebConversationPendingApproval {
    pub approval_id: String,
    pub turn_id: String,
    pub app: String,
    pub tool: Option<String>,
    pub remaining_ms: u64,
    pub host: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebConversationApprovalRequest {
    pub thread_id: String,
    pub turn_id: String,
    pub approval_id: String,
    pub choice: WebConversationApprovalChoice,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebConversationApprovalChoice {
    AllowOnce,
    Deny,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebConversationToolHost {
    pub id: String,
    pub label: String,
    pub location: String,
}

// `InteractiveTurnRuntimePort`는 `ConversationService`가 outbound runtime에 요구하는 대화 실행 계약이다.
// 실제 구현은 Codex app-server adapter이지만, application 계층은 새 thread 실행, 기존 thread 실행, snapshot 조회,
// 전체 중단 요청이라는 사용 사례만 알고 있으면 된다.
//
// 이 trait가 `Send + Sync`인 이유는 TUI runtime이 background task와 UI event loop 사이에서 service를
// 복제해 사용하기 때문이다. port 구현은 여러 thread에서 공유되어도 안전해야 한다.
pub trait InteractiveTurnRuntimePort: Send + Sync {
    /// Accept a caller-keyed web turn without waiting for the browser to finish it.
    fn submit_web_turn(
        &self,
        _request: WebConversationTurnRequest,
    ) -> Result<WebConversationTurnReceipt> {
        anyhow::bail!("web conversation turns are not supported by this runtime")
    }

    fn load_web_thread(&self, _thread_id: &str) -> Result<WebConversationThread> {
        anyhow::bail!("web conversation threads are not supported by this runtime")
    }

    fn request_web_approval(&self, _request: WebConversationApprovalRequest) -> Result<()> {
        anyhow::bail!("web human approval is not supported by this runtime")
    }

    /// Read-only adapter contract; this does not connect or start a model turn.
    /// Implementors that omit it remain explicitly undeclared for compatibility.
    fn runtime_capabilities(&self) -> ConversationRuntimeCapabilities {
        ConversationRuntimeCapabilities::default()
    }

    // runtime control truth는 "stop all sessions"나 실행 상태 판단을 실제로 어느 runtime이 담당하는지
    // TUI에 알려 주는 값이다. AppRuntime은 이 값을 초기화 시 읽어 중단 버튼과 상태 문구의 근거로 삼는다.
    fn runtime_control_truth(&self) -> ConversationRuntimeControlTruth;

    // 저장된 conversation snapshot을 읽는다. TUI가 session list에서 thread를 열거나 background update를
    // 반영할 때, app-server/session store 세부사항 없이 thread_id 하나로 대화 read model을 요청하는 경계이다.
    fn load_conversation_snapshot(&self, thread_id: &str) -> Result<ConversationSnapshot>;

    // 현재 runtime이 관리하는 모든 interactive session에 중단을 요청한다.
    // Core effect를 실행하는 composition이 이 메서드를 호출하고, adapter는 app-server
    // connection/turn interrupt broadcast 구현을 소유한다.
    fn request_stop_all_sessions(&self) -> Result<()>;

    // 이 thread 의 이 턴 하나에만 중단을 요청한다 (#2304). 다른 턴은 멈추지 않는다.
    fn request_turn_interrupt(&self, _thread_id: &str, _turn_id: &str) -> Result<()> {
        anyhow::bail!("targeted turn interrupts are not supported by this runtime")
    }

    fn resolve_approval_request(
        &self,
        _approval_id: &str,
        _decision: ConversationApprovalDecision,
    ) -> Result<()> {
        anyhow::bail!("interactive approval decisions are not supported by this runtime")
    }

    /// 이 프로세스가 소유한 현재 worker stream binding만 조회한다. main이나 과거 턴은 반환하지 않는다.
    fn active_worker_turn_id(&self, _thread_id: &str) -> Result<Option<String>> {
        Ok(None)
    }

    fn steer_turn(
        &self,
        _request: ConversationTurnSteerRequest,
    ) -> Result<ConversationTurnSteerReceipt> {
        anyhow::bail!("active turn steering is not supported by this runtime")
    }

    // 아직 thread_id가 없는 새 대화를 시작하고 첫 prompt의 stream이 닫힐 때까지 실행한다.
    // `Ok`는 transport가 terminal receipt까지 도달했다는 뜻이며, turn 성공 여부는 receipt를 확인해야 한다.
    fn run_new_thread_stream(
        &self,
        // 새 app-server thread가 실행될 workspace directory이다.
        cwd: &str,
        // 사용자 prompt 또는 조립된 main-session prompt이다. adapter가 Codex protocol request로 매핑한다.
        prompt: &str,
        // prompt와 함께 `localImage` 입력으로 전송할 스테이징된 이미지 파일 경로이다.
        image_paths: &[String],
        // model/think 같은 operator-selected turn overrides이다.
        options: ConversationTurnOptions,
        // outbound runtime이 `ThreadPrepared`, `TurnStarted`, delta, tool activity, completion/failure를 보낼 채널이다.
        // sender 소유권을 넘기는 이유는 runtime worker가 호출 stack보다 오래 살아 있을 수 있기 때문이다.
        event_sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt>;

    /// Older runtimes may restore their own thread defaults but must not silently discard
    /// an explicit selection. A backend accepting one validates it on the same connection.
    fn run_turn_stream_with_overrides(
        &self,
        thread_id: &str,
        prompt: &str,
        image_paths: &[String],
        options: ConversationTurnOptions,
        overrides: Option<crate::domain::conversation::ConversationTurnSelection>,
        event_sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        if overrides.is_some() {
            anyhow::bail!(crate::domain::conversation::TURN_SELECTION_UNSUPPORTED);
        }
        self.run_turn_stream(thread_id, prompt, image_paths, options, event_sender)
    }

    // 이미 존재하는 conversation thread에 후속 prompt를 실행하고 닫힌 typed receipt를 반환한다.
    // 새 thread와 같은 event contract를 쓰므로 TUI 수신 루프는 두 실행 경로를 같은 reducer로 처리할 수 있다.
    fn run_turn_stream(
        &self,
        // app-server/session store가 알고 있는 conversation thread 식별자이다.
        thread_id: &str,
        // 기존 thread에 이어 붙일 prompt이다.
        prompt: &str,
        // 후속 turn에 `localImage` 입력으로 첨부할 스테이징된 이미지 파일 경로이다.
        image_paths: &[String],
        // model/think 같은 operator-selected turn overrides이다.
        options: ConversationTurnOptions,
        // 후속 turn의 stream event를 전달할 채널이다. 실패도 panic이 아니라 `Failed` 이벤트나 `Result` 오류로 표현된다.
        event_sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt>;
}
