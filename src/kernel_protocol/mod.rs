//! Akra 커널 응용 프로토콜 (plan 18 K3-1 의 v0, K4-1 부터 판 1). JSON-RPC `akra/kernel/*` 메서드의 직렬화 타입과, 그 타입과
//! core 타입 사이의 변환을 둔다. core 는 직렬화를 모르므로 변환은 이 모듈만 한다. 커널 호스트는
//! `src/kernel/kernel_host.rs` 이다. 전송(Gateway)은 K3-5 에서 붙인다.

use crate::application::port::inbound::planning_admin_port::PlanningAdminDraftKind;
use crate::application::port::inbound::stored_command_port::task_evidence::{
    PrepareTaskEvidenceRequest, RecordTaskEvidenceRequest, RequestTaskVerificationRequest,
    WaiveTaskCriterionRequest,
};
use crate::application::port::inbound::stored_command_port::{
    StoredCommand, StoredCommandOutcome, StoredCommandResult, StoredDirectionFields,
    StoredTaskFields,
};
use crate::domain::handed_work::{HandedWorkRequest, HandedWorkState, HandedWorkTerms};
use crate::domain::issue_automation::decision::{IssueDecisionOutcome, IssueDecisionState};
use crate::domain::issue_automation::intervention::IssueInterventionAction;
use crate::domain::kernel_event::IssueDecisionFactRecord;
pub use crate::domain::kernel_event::ReasonCode;
use crate::domain::kernel_event::{
    KernelCommandDescriptor, KernelEventPage, OperationReceipt, OperationStatus,
    RecordedKernelEvent,
};
pub use crate::domain::kernel_spec::OperationState;
use crate::domain::kernel_spec::{KernelCommandKind, spec_names};
use crate::domain::parallel_agent_profile::{ParallelAgentProfile, ParallelAgentProfileConfig};
use crate::domain::planning::evidence::TaskEvidenceStatus;
use crate::domain::task_usage::TaskUsageState;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::app::{
    AppCommand, AppEvent, AppSnapshot, ConversationRuntimeSnapshot, PlanningWorkspaceResetIntent,
    PlanningWorkspaceResetTarget, SESSION_CATALOG_PAGE_SIZE, SessionCatalogLoadIntent,
    SessionCatalogSnapshot, ThreadActivitySummary, ThreadPromptAdmission, ThreadPromptOutcome,
    ThreadPromptPreparationFailure, ThreadPromptSubmission, TurnSubmissionAdmission,
};
use crate::domain::conversation::{
    ConversationApprovalDecision, ConversationApprovalRequestIdentity, ConversationReasoningEffort,
    ConversationTurnOptions, ConversationTurnSteerRequest,
};
use crate::domain::parallel_mode::{
    ParallelModeAgentRosterState, ParallelModeQueueItemState, ParallelModeSupervisorSnapshot,
    ParallelModeSupervisorState, PrValidationOperatorState, PrValidationPhase,
};
use crate::domain::planning::{
    DirectionState, PriorityQueueTask, RuntimeProjection, RuntimeWorkspaceStatus, TaskStatus,
};
use crate::domain::recent_sessions::{SessionCatalog, SessionRenameRequest};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::sample_commands;

pub(crate) mod extensions;
mod handed_work;
use handed_work::{valid_attempt_id, valid_start_commit};
mod next;
use next::error_next;
pub use next::{NextStep, reason_next};

mod spec;
pub use spec::{KernelSpec, describe};

mod attention;
pub use attention::{AttentionCause, AttentionItem, AttentionSubject, AttentionSubjectKind};
pub(crate) use attention::{
    delivery_wait_items, issue_decision_attention, pr_creation_offer_item, snapshot_attention,
    terminal_turn_item,
};

mod task_acceptance;
pub use task_acceptance::{TaskAcceptanceChannel, TaskAcceptanceCriterion};
mod task_evidence;
pub use task_evidence::{
    PlanningCriterionEvidenceState, TaskCriterionWaiverReceiptState, TaskEvidencePreparedState,
    TaskEvidenceReceiptState, TaskEvidenceSourceKind, TaskEvidenceSourceState, TaskEvidenceState,
    TaskEvidenceTaskState,
};
mod task_list;
mod task_result;
pub use task_list::{PlanningTaskDetails, PlanningTaskList};
pub use task_result::{
    TaskResultDelivery, TaskResultDispatchBlock, TaskResultPrRelation, TaskResultPullRequest,
    TaskResultReadStatus, TaskResultSession, TaskResultState, TaskResultWorkOrder,
};
mod task_verification;
pub use task_verification::{TaskVerificationReceiptState, TaskVerificationState};

mod confirmation;
mod issue_automation;
mod issue_automation_policy;
mod issue_autonomy;
mod issue_binding_pause;
mod issue_decision;
mod issue_interaction;
mod issue_intervention;
pub use confirmation::{
    ConfirmationPrepareRequest, ConfirmationPrepareResponse, ConfirmationRegisterRequest,
    ConfirmationRegisterResponse, ConfirmedCommandRequest, HumanConfirmationSubmission,
    is_confirmation_frame, is_confirmation_method,
};
pub use issue_automation::{IssueAutomationMode, IssueAutomationState, IssueState, IssuesState};
pub use issue_automation_policy::IssueAutomationPolicyState;
pub use issue_autonomy::{IssueAutonomyLevel, IssueAutonomyState};
pub use issue_binding_pause::{IssueBindingPauseRequestedState, IssueBindingPauseState};
pub use issue_decision::{IssueDecisionChangedState, IssueDecisionRequestState};
pub use issue_intervention::{IssueInterventionReceiptState, IssueSteerDeliveryState};

/// 프로토콜 판이다. 전송 모양을 호환되지 않게 바꿀 때만 올린다. 필드를 더하는 것은 올리지 않는다. K4-1 에서
/// `describe` 의 답이 스펙 전체로 바뀌어 1 이 되었다.
pub const PROTOCOL_VERSION: u32 = 1;

pub const METHOD_ATTACH: &str = KernelMethodKind::Attach.name();
pub const METHOD_DESCRIBE: &str = KernelMethodKind::Describe.name();
pub const METHOD_COMMAND: &str = KernelMethodKind::Command.name();
pub const METHOD_CONFIRMATION_REGISTER: &str = KernelMethodKind::ConfirmationRegister.name();
pub const METHOD_CONFIRMATION_PREPARE: &str = KernelMethodKind::ConfirmationPrepare.name();
pub const METHOD_COMMAND_CONFIRMED: &str = KernelMethodKind::CommandConfirmed.name();
pub const METHOD_QUERY: &str = KernelMethodKind::Query.name();
pub(crate) const METHOD_FLEET_ATTENTION: &str = KernelMethodKind::FleetAttention.name();
pub(crate) use attention::{FleetAttention, FleetAttentionRequest};
pub(crate) const METHOD_EXTENSION_ATTACH: &str = KernelMethodKind::ExtensionAttach.name();
pub(crate) const METHOD_EXTENSION_DETACH: &str = KernelMethodKind::ExtensionDetach.name();
pub(crate) const METHOD_EXTENSION_LIST: &str = KernelMethodKind::ExtensionList.name();
pub(crate) const METHOD_EXTENSION_CALL: &str = KernelMethodKind::ExtensionCall.name();
pub(crate) const METHOD_EXTENSION_CHANGED: &str = KernelMethodKind::ExtensionChanged.name();
pub(crate) fn is_extension_request(method: &str) -> bool {
    matches!(
        method,
        METHOD_EXTENSION_LIST
            | METHOD_EXTENSION_CALL
            | METHOD_EXTENSION_ATTACH
            | METHOD_EXTENSION_DETACH
    )
}
pub const METHOD_EVENT: &str = KernelMethodKind::Event.name();
pub const METHOD_DETACH: &str = KernelMethodKind::Detach.name();

spec_names! {
    /// 프로토콜의 메서드이다.
    pub(crate) enum KernelMethodKind {
        Attach => "akra/kernel/attach",
            "Attach this connection to the kernel of the repository that owns the workspace folder.";
        Describe => "akra/kernel/describe",
            "Return this specification.";
        Command => "akra/kernel/command",
            "Send one command. The answer carries the rejection, if any, and the operation receipt.";
        ConfirmationRegister => "akra/kernel/confirmation/register",
            "Bind a main-owned private confirmation broker to this connection and attachment. The private session file never crosses the renderer.";
        ConfirmationPrepare => "akra/kernel/confirmation/prepare",
            "Read the server-owned action and shared display for a Desktop native confirmation. Requires a registered main connection and an idempotency key.";
        CommandConfirmed => "akra/kernel/command_confirmed",
            "Verify the exact main-approved action before sending the unchanged logical command. A normal command with the same key can recover a lost receipt without proof.";
        Query => "akra/kernel/query",
            "Read one current value or a page of the decision log.";
        FleetAttention => "akra/kernel/fleet_attention",
            "Read one existing repository kernel's attention without attaching or starting it. An unavailable repository is an error, not an empty list.";
        Event => "akra/kernel/event",
            "Notification from the kernel to an attached client.";
        ExtensionAttach => "akra/kernel/extensions/attach",
            "Attach to the local OS user extension host without changing the repository attachment.";
        ExtensionDetach => "akra/kernel/extensions/detach",
            "Detach from the local extension host without cancelling its jobs.";
        ExtensionList => "akra/kernel/extensions/list",
            "List statically registered extensions, standalone schemas and host-owned activation state.";
        ExtensionCall => "akra/kernel/extensions/call",
            "Call a versioned extension action in an attached repository or local user host.";
        ExtensionChanged => "akra/kernel/extensions/changed",
            "An extension changed. Read the current state from the same repository kernel.";
        Detach => "akra/kernel/detach",
            "Detach this connection. No event arrives after the answer.";
    }
}

/// JSON-RPC 의 잘못된 인자 오류 코드이다.
pub const ERROR_INVALID_PARAMS: i64 = KernelErrorKind::InvalidParams.code();
/// 이 판의 `akra/kernel/*` 메서드가 아니다.
pub const ERROR_METHOD_NOT_FOUND: i64 = KernelErrorKind::MethodNotFound.code();
/// 확인이 필요한 명령을 확인 없이 보냈다 (K-D1).
pub const ERROR_CONFIRMATION_REQUIRED: i64 = KernelErrorKind::ConfirmationRequired.code();
/// 이 접속은 아직 커널에 붙지 않았다. `akra/kernel/attach` 를 먼저 보낸다.
pub const ERROR_NOT_ATTACHED: i64 = KernelErrorKind::NotAttached.code();
/// 커널에 붙거나 닿지 못했다. 예: 다른 프로세스(TUI)가 그 저장소의 커널을 돌린다, 커널이 끝났다.
pub const ERROR_KERNEL_UNAVAILABLE: i64 = KernelErrorKind::KernelUnavailable.code();
/// 커널이 정한 시간 안에 답하지 않았다. 명령은 그 뒤에 처리될 수 있으므로, 클라이언트는 조회로 결과를 확인한다.
pub const ERROR_KERNEL_TIMEOUT: i64 = KernelErrorKind::KernelTimeout.code();
/// 이 `idempotency_key` 는 다른 명령에 이미 썼다 (plan 19 Q3-6). 명령마다 새 키를 만든다.
pub const ERROR_IDEMPOTENCY_KEY_REUSED: i64 = KernelErrorKind::IdempotencyKeyReused.code();
/// 이 커널은 기록이 없어서 재전송을 가릴 수 없다 (plan 19 Q3-6). 키가 있는 명령을 실행하지 않았다. 키 없이 보내면
/// 실행하지만 재전송은 다시 실행된다.
pub const ERROR_IDEMPOTENCY_UNAVAILABLE: i64 = KernelErrorKind::IdempotencyUnavailable.code();

spec_names! {
    /// 프로토콜이 내는 JSON-RPC 오류이다. 코드는 `code` 가 정한다.
    pub(crate) enum KernelErrorKind {
        InvalidParams => "invalid_params",
            "The request does not match the input schema.";
        MethodNotFound => "method_not_found",
            "The method is not an `akra/kernel/*` method of this protocol version.";
        ConfirmationRequired => "confirmation_required",
            "A destructive command came without `confirm: true`.";
        NotAttached => "not_attached",
            "This connection is not attached. Send `akra/kernel/attach` first.";
        KernelUnavailable => "kernel_unavailable",
            "The kernel cannot be reached. Another Akra process may run the kernel of that repository, or the kernel stopped.";
        KernelTimeout => "kernel_timeout",
            "The kernel did not answer in time. The command may still run; read the result with a query.";
        IdempotencyKeyReused => "idempotency_key_reused",
            "The `idempotency_key` was already used for a different command. Use a new key for each command.";
        IdempotencyUnavailable => "idempotency_unavailable",
            "This kernel has no decision log and cannot tell resends apart. The command did not run.";
    }
}

impl KernelErrorKind {
    pub(crate) const fn code(self) -> i64 {
        match self {
            Self::InvalidParams => -32602,
            Self::MethodNotFound => -32601,
            Self::ConfirmationRequired => -32010,
            Self::NotAttached => -32011,
            Self::KernelUnavailable => -32012,
            Self::KernelTimeout => -32013,
            Self::IdempotencyKeyReused => -32014,
            Self::IdempotencyUnavailable => -32015,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelProtocolError {
    pub code: i64,
    pub message: String,
}

impl KernelProtocolError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: ERROR_INVALID_PARAMS,
            message: message.into(),
        }
    }

    /// 확인이 필요한 명령을 확인 없이 보냈다 (K-D1, plan 18 K4-5). 커널이 실행하지 않았다.
    pub fn confirmation_required(command: &str) -> Self {
        Self {
            code: ERROR_CONFIRMATION_REQUIRED,
            message: format!("{command} deletes data; send \"confirm\": true"),
        }
    }

    pub fn idempotency_key_reused() -> Self {
        Self {
            code: ERROR_IDEMPOTENCY_KEY_REUSED,
            message: "idempotency_key was already used for a different command".to_string(),
        }
    }

    pub fn idempotency_unavailable() -> Self {
        Self {
            code: ERROR_IDEMPOTENCY_UNAVAILABLE,
            message:
                "this kernel has no decision log and cannot tell resends apart; the command did not run"
                    .to_string(),
        }
    }
}

// attach -------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachRequest {
    /// 커널을 고르는 작업 공간 루트이다.
    pub workspace: String,
    /// 진단용 클라이언트 이름이다 (예: `akra-desktop`).
    pub client_name: String,
    /// Command clients release an idle kernel without the durable-client grace period.
    #[serde(default)]
    pub transient: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachResponse {
    pub client_id: String,
    pub protocol_version: u32,
    /// 붙은 커널의 저장소 신원이다. 같은 저장소의 worktree 들은 같은 값을 받는다 (§3.4).
    pub kernel: String,
}

// command -----------------------------------------------------------------------------------------

/// 멱등 키의 최대 길이이다.
const MAX_IDEMPOTENCY_KEY_CHARS: usize = 128;
/// 명령 지문의 길이이다 (SHA-256 의 앞 16바이트를 16진수로 쓴다).
const FINGERPRINT_HEX_CHARS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommandRequest {
    pub command: KernelCommand,
    /*
     * 재전송을 가리는 키이다 (plan 19 Q3-6). 클라이언트가 명령마다 새로 만든다. 키의 범위는 저장소의 커널
     * 전체이므로(모든 클라이언트) 무작위 값(UUID 등)을 쓴다. 같은 키와 같은 명령을 다시 보내면 커널은 다시 실행하지
     * 않고 처음의 영수증을 답한다 (`operation.replayed`). 거절된 명령도 같다: 다시 하려면 새 키로 보낸다. 같은 키로
     * 다른 명령을 보내면 `ERROR_IDEMPOTENCY_KEY_REUSED` 이다. 커널은 그 명령의 기록이 남아 있는 동안 키를 기억한다.
     * 기록이 없는 커널은 키가 있는 명령을 실행하지 않고 `ERROR_IDEMPOTENCY_UNAVAILABLE` 로 답한다.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 128))]
    pub idempotency_key: Option<String>,
}

impl CommandRequest {
    /*
     * 커널이 이 명령을 기록할 때 쓰는 설명이다 (plan 19 Q3-6). 명령의 내용은 지문으로만 남는다. 읽기 명령
     * (스펙의 `effect: read`)은 기록하지 않으므로 `None` 이다. 그 명령은 바른 키가 있어도 그냥 실행한다. 잘못된
     * 키는 어느 명령이든 거절한다.
     */
    pub fn descriptor(&self) -> Result<Option<KernelCommandDescriptor>, KernelProtocolError> {
        let idempotency_key = self
            .idempotency_key
            .as_deref()
            .map(valid_idempotency_key)
            .transpose()?;
        let kind = self.command.kind();
        if kind == KernelCommandKind::RetryDelegation && idempotency_key.is_none() {
            return Err(KernelProtocolError::invalid_params(
                "retry_delegation requires idempotency_key".to_owned(),
            ));
        }
        if !kind.is_recorded() {
            return Ok(None);
        }
        let thread_id = match &self.command {
            KernelCommand::RenameSession { thread_id, .. }
            | KernelCommand::SubmitPrompt { thread_id, .. }
            | KernelCommand::SteerTurn { thread_id, .. } => thread_id.clone(),
            KernelCommand::LoadSessions {}
            | KernelCommand::StopAll {}
            | KernelCommand::EnableParallel {}
            | KernelCommand::DisableParallel {}
            | KernelCommand::DecideApproval { .. }
            | KernelCommand::SetAutoFollowMaxTurns { .. }
            | KernelCommand::PauseAutoFollow {}
            | KernelCommand::ResetPlanning { .. }
            | KernelCommand::RefreshPlanning {}
            | KernelCommand::RequestTaskVerification { .. }
            | KernelCommand::PrepareEvidence { .. }
            | KernelCommand::RecordEvidence { .. }
            | KernelCommand::WaiveCriterion { .. }
            | KernelCommand::CreateTask { .. }
            | KernelCommand::HandOverWork { .. }
            | KernelCommand::UpdateTask { .. }
            | KernelCommand::DeleteTask { .. }
            | KernelCommand::CreateDirection { .. }
            | KernelCommand::UpdateDirection { .. }
            | KernelCommand::DeleteDirection { .. }
            | KernelCommand::ExportPlanningFiles {}
            | KernelCommand::ApplyPlanningFiles {}
            | KernelCommand::PromoteDraft { .. }
            | KernelCommand::SaveParallelAgentProfiles { .. }
            | KernelCommand::SetIssueAutomationMode { .. }
            | KernelCommand::SetIssueAutonomy { .. }
            | KernelCommand::SetIssueBindingPaused { .. }
            | KernelCommand::RetryIssueAccountQuota { .. }
            | KernelCommand::DecidePrCreationOffer { .. }
            | KernelCommand::ApplyIssueCommentRequest { .. }
            | KernelCommand::AnswerIssueDecision { .. }
            | KernelCommand::AskIssueDecision { .. }
            | KernelCommand::HoldIssue { .. }
            | KernelCommand::ReleaseIssue { .. }
            | KernelCommand::SteerIssue { .. }
            | KernelCommand::TakeOverIssue { .. }
            | KernelCommand::RetriageIssue { .. }
            | KernelCommand::CancelIssueWork { .. }
            | KernelCommand::TrackIssue { .. }
            | KernelCommand::UntrackIssue { .. }
            | KernelCommand::SyncIssues {}
            | KernelCommand::SubmitDelegation { .. }
            | KernelCommand::CancelDelegation { .. }
            | KernelCommand::CheckpointDelegation { .. }
            | KernelCommand::ReportDelegationResult { .. }
            | KernelCommand::RetryDelegation { .. } => String::new(),
        };
        let json = serde_json::to_value(&self.command).map_err(|error| {
            KernelProtocolError::invalid_params(format!("command cannot be described: {error}"))
        })?;
        Ok(Some(KernelCommandDescriptor {
            command: kind,
            thread_id,
            fingerprint: fingerprint(&json),
            idempotency_key,
            confirmed: self.command.confirmed(),
            // 접속의 이름은 전송 계층(Gateway)이 안다. 거기서 넣는다.
            caller: None,
        }))
    }
}

fn valid_idempotency_key(key: &str) -> Result<String, KernelProtocolError> {
    let valid = !key.trim().is_empty()
        && key.chars().count() <= MAX_IDEMPOTENCY_KEY_CHARS
        && !key.chars().any(char::is_control);
    if !valid {
        return Err(KernelProtocolError::invalid_params(format!(
            "idempotency_key must be 1 to {MAX_IDEMPOTENCY_KEY_CHARS} characters without control characters"
        )));
    }
    Ok(key.to_string())
}

/*
 * 명령 내용의 지문이다. 기록에 내용 대신 남는다. 같은 명령은 binary 가 바뀌어도 같은 지문이어야 하므로, 키를 정렬한
 * JSON 글자로 만든다 (`serde_json` 의 맵 순서 설정에 기대지 않는다). 명령에 필드를 더하면 그 명령의 지문이 바뀐다.
 * 지문은 비밀이 아니다: 짧은 프롬프트는 추측해서 같은 지문인지 확인할 수 있다.
 */
fn fingerprint(command: &serde_json::Value) -> String {
    use sha2::{Digest, Sha256};
    let mut canonical = String::new();
    write_canonical_json(command, &mut canonical);
    let digest = Sha256::digest(canonical.as_bytes());
    let mut hex = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    hex.truncate(FINGERPRINT_HEX_CHARS);
    hex
}

/// 객체의 키를 정렬하고 공백 없이 쓴다.
fn write_canonical_json(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Object(fields) => {
            let mut names = fields.keys().collect::<Vec<_>>();
            names.sort_unstable();
            out.push('{');
            for (index, name) in names.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::Value::String(name.clone()).to_string());
                out.push(':');
                write_canonical_json(&fields[name], out);
            }
            out.push('}');
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandResponse {
    /// 커널이 명령을 처리했다. `false` 는 커널이 끝나서 명령을 넣지 못한 경우이다.
    pub processed: bool,
    /// 커널이 이 명령을 바로 거절한 이유이다 (`steer_turn`, `decide_approval`, 준비 전에 거절한 `submit_prompt`).
    /// `submit_prompt` 의 준비 뒤 진행과 거절은 `prompt_submission` 이벤트로 온다. 받아들인 명령의 결과는
    /// 이벤트(`thread_activity` 등)로 온다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection: Option<CommandRejection>,
    /// 명령의 영수증이다 (plan 19 Q3-6). 읽기 명령과 기록이 없는 커널은 영수증이 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<Operation>,
    /*
     * 성공한 저장 명령의 결과이다 (plan 18 K4-9d). 저장 명령은 실행이 끝난 뒤에 답한다. 그래서 이 값이 있으면
     * 그 연산은 이미 끝났다. 결과는 기록에 싣지 않는다: 같은 멱등 키로 다시 보낸 명령의 답에는 없다.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CommandResult>,
    /*
     * 저장 명령이 실패로 끝났을 때의 원인이다 (plan 18 K4-9d). 사람이 읽는 글이고 그 연산의 완료 기록의 `detail` 과
     * 같다. 저장 명령의 답은 셋 중 하나를 가진다: `result` (끝났다), `rejection` (거절되었다), `failure` (실패했다).
     * 영수증의 `state` 는 받을 때의 결과만 적으므로 끝을 적지 않는다.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// 저장 명령의 결과이다. 명령마다 모양이 하나이고 스펙의 그 명령 항목이 `result` 로 적는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CommandResult {
    TaskVerificationRequested {
        attempt_id: String,
        changed: bool,
    },
    EvidencePrepared {
        preparation: Box<TaskEvidencePreparedState>,
    },
    CriterionEvidenceRecorded {
        receipt: Box<TaskEvidenceReceiptState>,
        changed: bool,
    },
    CriterionWaived {
        receipt: Box<TaskCriterionWaiverReceiptState>,
        changed: bool,
    },
    DelegationSubmitted {
        delegation: crate::domain::delegation::Delegation,
    },
    DelegationCancelled {
        delegation: crate::domain::delegation::Delegation,
        /// Why the job was not cancelled (`already_sent`). Absent when it was cancelled.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refused: Option<String>,
    },
    DelegationCheckpointed {
        delegation: crate::domain::delegation::Delegation,
    },
    DelegationResultReported {
        delegation: crate::domain::delegation::Delegation,
    },
    DelegationRetried {
        delegation: crate::domain::delegation::Delegation,
    },
    IssueIntervened {
        receipt: Box<IssueInterventionReceiptState>,
    },
    IssueDecisionResolved {
        decision: Box<IssueDecisionFactRecord>,
        outcome: IssueDecisionOutcome,
        changed: bool,
        catalog_revision: u64,
        reason: Option<ReasonCode>,
    },
    /// 에이전트 질문이 열렸다. `changed: false` 는 같은 질문의 재전송이다.
    IssueDecisionRequested {
        decision: Box<IssueDecisionFactRecord>,
        changed: bool,
        catalog_revision: u64,
    },
    TaskCreated {
        task_id: String,
        planning_revision: i64,
    },
    /// 이 시도의 작업이다. 같은 시도를 다시 보내면 같은 작업이다.
    WorkHandedOver {
        task_id: String,
    },
    TaskUpdated {
        task_id: String,
        planning_revision: i64,
    },
    TaskDeleted {
        task_id: String,
        planning_revision: i64,
    },
    DirectionCreated {
        direction_id: String,
        planning_revision: i64,
    },
    DirectionUpdated {
        direction_id: String,
        planning_revision: i64,
    },
    DirectionDeleted {
        direction_id: String,
        /// 그 방향과 함께 지운 작업의 수이다.
        removed_task_count: usize,
        /// 참이면 기본 방향이라서 지우지 않았다.
        default_retained: bool,
        planning_revision: i64,
    },
    PlanningFilesExported {
        /// 파일을 쓴 작업 공간이다. 커널의 대표 checkout 이다.
        directory: String,
        /// 그 작업 공간 안의 경로이다.
        paths: Vec<String>,
    },
    PlanningFilesApplied {
        directory: String,
        paths: Vec<String>,
        planning_revision: i64,
    },
    /// 검사에 실패한 초안은 아무것도 바꾸지 않는다: `promoted_file_count` 가 0 이고 `planning_revision` 이 없다.
    DraftPromoted {
        promoted_file_count: usize,
        is_valid: bool,
        planning_revision: Option<i64>,
    },
    ParallelAgentProfilesSaved {
        /// 프로필 파일을 쓴 작업 공간이다. 커널의 대표 checkout 이다.
        directory: String,
    },
    IssueAutonomyChanged {
        command_id: String,
        changed: bool,
        autonomy: Box<IssueAutonomyState>,
    },
    IssueBindingPauseRequested {
        command: Box<IssueBindingPauseRequestedState>,
    },
    IssueAccountQuotaRetryRequested {
        accepted: bool,
    },
    /*
     * PR 생성 제안의 결정 결과이다 (#2819). `review` 는 등록했을 때의 방어 리뷰 시작 결과이다. `changed` 가 거짓이면
     * 이미 끝난 제안의 지금 상태이다. `revalidated` 이면 `revision` 의 새 제안을 다시 정해야 한다.
     */
    PrCreationOfferDecided {
        repository: String,
        number: u64,
        changed: bool,
        revision: u64,
        resolution: crate::domain::pr_creation_offer::PrCreationOfferResolution,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        review: Option<crate::domain::pr_creation_offer::PrFlowReview>,
    },
    IssueAutomationModeChanged {
        previous: Option<IssueAutomationMode>,
        mode: IssueAutomationMode,
        epoch: u64,
        revision: u64,
        changed: bool,
    },
}

impl CommandResult {
    fn from_stored(result: StoredCommandResult) -> Self {
        match result {
            StoredCommandResult::TaskVerificationRequested {
                attempt_id,
                changed,
            } => Self::TaskVerificationRequested {
                attempt_id,
                changed,
            },
            StoredCommandResult::EvidencePrepared { preparation } => Self::EvidencePrepared {
                preparation: Box::new((*preparation).into()),
            },
            StoredCommandResult::CriterionEvidenceRecorded { receipt, changed } => {
                Self::CriterionEvidenceRecorded {
                    receipt: Box::new(receipt.as_ref().into()),
                    changed,
                }
            }
            StoredCommandResult::CriterionWaived { receipt, changed } => Self::CriterionWaived {
                receipt: Box::new(receipt.as_ref().into()),
                changed,
            },
            StoredCommandResult::IssueIntervened { receipt } => Self::IssueIntervened {
                receipt: Box::new((*receipt).into()),
            },
            StoredCommandResult::IssueDecisionResolved {
                fact,
                outcome,
                changed,
                catalog_revision,
            } => Self::IssueDecisionResolved {
                reason: (fact.state == IssueDecisionState::Superseded)
                    .then_some(ReasonCode::DecisionSuperseded),
                decision: Box::new(fact.as_ref().into()),
                outcome,
                changed,
                catalog_revision,
            },
            StoredCommandResult::IssueDecisionRequested {
                fact,
                changed,
                catalog_revision,
            } => Self::IssueDecisionRequested {
                decision: Box::new(fact.as_ref().into()),
                changed,
                catalog_revision,
            },
            StoredCommandResult::TaskCreated {
                task_id,
                planning_revision,
            } => Self::TaskCreated {
                task_id,
                planning_revision,
            },
            StoredCommandResult::WorkHandedOver { task_id } => Self::WorkHandedOver { task_id },
            StoredCommandResult::TaskUpdated {
                task_id,
                planning_revision,
            } => Self::TaskUpdated {
                task_id,
                planning_revision,
            },
            StoredCommandResult::TaskDeleted {
                task_id,
                planning_revision,
            } => Self::TaskDeleted {
                task_id,
                planning_revision,
            },
            StoredCommandResult::DirectionCreated {
                direction_id,
                planning_revision,
            } => Self::DirectionCreated {
                direction_id,
                planning_revision,
            },
            StoredCommandResult::DirectionUpdated {
                direction_id,
                planning_revision,
            } => Self::DirectionUpdated {
                direction_id,
                planning_revision,
            },
            StoredCommandResult::DirectionDeleted {
                direction_id,
                removed_task_count,
                default_retained,
                planning_revision,
            } => Self::DirectionDeleted {
                direction_id,
                removed_task_count,
                default_retained,
                planning_revision,
            },
            StoredCommandResult::PlanningFilesExported { directory, paths } => {
                Self::PlanningFilesExported { directory, paths }
            }
            StoredCommandResult::PlanningFilesApplied {
                directory,
                paths,
                planning_revision,
            } => Self::PlanningFilesApplied {
                directory,
                paths,
                planning_revision,
            },
            StoredCommandResult::DraftPromoted {
                promoted_file_count,
                is_valid,
                planning_revision,
            } => Self::DraftPromoted {
                promoted_file_count,
                is_valid,
                planning_revision,
            },
            StoredCommandResult::ParallelAgentProfilesSaved { directory } => {
                Self::ParallelAgentProfilesSaved { directory }
            }
            StoredCommandResult::IssueAutonomyChanged {
                command_id,
                changed,
                autonomy,
            } => Self::IssueAutonomyChanged {
                command_id,
                changed,
                autonomy: Box::new(IssueAutonomyState::from_domain(&autonomy)),
            },
            StoredCommandResult::IssueAccountQuotaRetryRequested { accepted } => {
                Self::IssueAccountQuotaRetryRequested { accepted }
            }
            StoredCommandResult::PrCreationOfferDecided {
                repository,
                number,
                resolution,
                review,
                changed,
                revision,
                ..
            } => Self::PrCreationOfferDecided {
                repository,
                number,
                changed,
                revision,
                resolution,
                review,
            },
            StoredCommandResult::IssueBindingPauseRequested { command } => {
                Self::IssueBindingPauseRequested {
                    command: Box::new(command.as_ref().into()),
                }
            }
            StoredCommandResult::IssueAutomationModeChanged {
                previous,
                projection,
                changed,
            } => Self::IssueAutomationModeChanged {
                previous: previous.map(Into::into),
                mode: projection.state.config.mode.into(),
                epoch: projection.state.epoch,
                revision: projection.state.revision,
                changed,
            },
        }
    }

    /// 그 명령의 결과가 쓰는 `type` 값이다. 결과가 없는 명령은 `None` 이다. 스펙이 이 표로 명령 항목의
    /// `result` 스키마를 고른다.
    pub(crate) const fn name_for(kind: KernelCommandKind) -> Option<&'static str> {
        match kind {
            KernelCommandKind::RequestTaskVerification => Some("task_verification_requested"),
            KernelCommandKind::PrepareEvidence => Some("evidence_prepared"),
            KernelCommandKind::RecordEvidence => Some("criterion_evidence_recorded"),
            KernelCommandKind::WaiveCriterion => Some("criterion_waived"),
            KernelCommandKind::CreateTask => Some("task_created"),
            KernelCommandKind::HandOverWork => Some("work_handed_over"),
            KernelCommandKind::UpdateTask => Some("task_updated"),
            KernelCommandKind::DeleteTask => Some("task_deleted"),
            KernelCommandKind::CreateDirection => Some("direction_created"),
            KernelCommandKind::UpdateDirection => Some("direction_updated"),
            KernelCommandKind::DeleteDirection => Some("direction_deleted"),
            KernelCommandKind::ExportPlanningFiles => Some("planning_files_exported"),
            KernelCommandKind::ApplyPlanningFiles => Some("planning_files_applied"),
            KernelCommandKind::PromoteDraft => Some("draft_promoted"),
            KernelCommandKind::SaveParallelAgentProfiles => Some("parallel_agent_profiles_saved"),
            KernelCommandKind::SetIssueAutomationMode => Some("issue_automation_mode_changed"),
            KernelCommandKind::SetIssueAutonomy => Some("issue_autonomy_changed"),
            KernelCommandKind::SetIssueBindingPaused => Some("issue_binding_pause_requested"),
            KernelCommandKind::RetryIssueAccountQuota => {
                Some("issue_account_quota_retry_requested")
            }
            KernelCommandKind::DecidePrCreationOffer => Some("pr_creation_offer_decided"),
            KernelCommandKind::AnswerIssueDecision => Some("issue_decision_resolved"),
            KernelCommandKind::AskIssueDecision => Some("issue_decision_requested"),
            KernelCommandKind::HoldIssue
            | KernelCommandKind::ApplyIssueCommentRequest
            | KernelCommandKind::ReleaseIssue
            | KernelCommandKind::SteerIssue
            | KernelCommandKind::TakeOverIssue
            | KernelCommandKind::RetriageIssue
            | KernelCommandKind::CancelIssueWork
            | KernelCommandKind::TrackIssue
            | KernelCommandKind::UntrackIssue => Some("issue_intervened"),
            KernelCommandKind::SubmitDelegation => Some("delegation_submitted"),
            KernelCommandKind::CancelDelegation => Some("delegation_cancelled"),
            KernelCommandKind::CheckpointDelegation => Some("delegation_checkpointed"),
            KernelCommandKind::ReportDelegationResult => Some("delegation_result_reported"),
            KernelCommandKind::RetryDelegation => Some("delegation_retried"),
            KernelCommandKind::LoadSessions
            | KernelCommandKind::RenameSession
            | KernelCommandKind::SubmitPrompt
            | KernelCommandKind::SteerTurn
            | KernelCommandKind::StopAll
            | KernelCommandKind::EnableParallel
            | KernelCommandKind::DisableParallel
            | KernelCommandKind::DecideApproval
            | KernelCommandKind::SetAutoFollowMaxTurns
            | KernelCommandKind::PauseAutoFollow
            | KernelCommandKind::ResetPlanning
            | KernelCommandKind::RefreshPlanning
            | KernelCommandKind::SyncIssues => None,
        }
    }
}

/*
 * 명령의 영수증이다 (plan 19 Q3-6). `op_id` 는 커널이 그 명령을 받은 기록의 sequence 이다. 명령의 진행은 그 뒤의
 * 기록이다: `next` 대로 `history` 를 `after` 부터 읽거나, `sequence` 가 `op_id` 보다 큰 `recorded` 이벤트를 본다.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Operation {
    pub op_id: i64,
    /// 받아들임의 결과이다. 지금 상태는 `operation` 조회가 알린다 (plan 18 K4-4).
    pub state: OperationAdmission,
    pub next: OperationNext,
    /// 같은 멱등 키의 명령을 전에 받았다. 다시 실행하지 않았고, 처음의 결과를 답한다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replayed: bool,
}

/*
 * 영수증의 `state` 이다. 커널이 명령을 받을 때의 결과만 알린다. 연산의 지금 상태(`OperationState`)와 타입을 나눈다.
 * 그래서 스펙만 읽는 클라이언트가 영수증에는 이 두 값만 온다는 것을 안다.
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OperationAdmission {
    /// 커널이 명령을 받아들였다. 결과는 이벤트와 기록으로 온다.
    Accepted,
    /// 커널이 명령을 바로 거절했다. 이유는 `rejection` 에 있다.
    Rejected,
}

/// 영수증 뒤에 할 조회이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OperationNext {
    pub query: String,
    pub after: i64,
}

impl Operation {
    fn from_receipt(receipt: OperationReceipt) -> Self {
        Self {
            op_id: receipt.op_id,
            state: if receipt.rejection.is_some() {
                OperationAdmission::Rejected
            } else {
                OperationAdmission::Accepted
            },
            next: OperationNext {
                query: "history".to_string(),
                after: receipt.op_id,
            },
            replayed: receipt.replayed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandRejection {
    pub reason: ReasonCode,
    /// 사람이 읽는 설명이다. 판단에는 `reason` 을 쓴다.
    pub message: String,
    /// 다음 행동이다 (plan 18 K4-3). 스펙의 그 이유의 `next` 와 같다.
    pub next: Vec<NextStep>,
}

impl CommandResponse {
    /// 커널이 명령을 처리하며 낸 core 이벤트로 응답을 만든다. `None` 은 커널이 끝난 경우이다.
    pub fn from_core(events: Option<&[AppEvent]>) -> Self {
        let Some(events) = events else {
            return Self {
                processed: false,
                rejection: None,
                operation: None,
                result: None,
                failure: None,
            };
        };
        Self {
            processed: true,
            rejection: events
                .iter()
                .find_map(AppEvent::command_rejection)
                .map(CommandRejection::new),
            operation: None,
            result: None,
            failure: None,
        }
    }

    /*
     * 저장 명령의 끝을 붙인다 (plan 18 K4-9d). 성공이면 결과이고, 거절이면 이유와 그 실행이 댄 글이다.
     * 거절의 글은 이유의 설명이 아니라 실행기의 글이다: 두 revision 이나 데이터를 쥐 쪽을 적는다.
     */
    pub fn with_stored(mut self, outcome: Option<StoredCommandOutcome>) -> Self {
        match outcome {
            Some(StoredCommandOutcome::Done(result)) => {
                self.result = Some(CommandResult::from_stored(result));
            }
            Some(StoredCommandOutcome::Rejected(rejection)) => {
                self.rejection = Some(CommandRejection {
                    reason: rejection.reason,
                    message: rejection.message,
                    next: reason_next(rejection.reason),
                });
            }
            None => {}
        }
        self
    }

    /// 저장 명령이 실패로 끝났다. `detail` 은 그 연산의 완료 기록에 적은 원인과 같은 글이다.
    pub fn with_failed_stored_command(mut self, detail: String) -> Self {
        self.failure = Some(detail);
        self
    }

    /// 커널이 준 영수증을 붙인다. 영수증이 없으면(읽기 명령, 기록이 없는 커널) 그대로이다.
    pub fn with_operation(mut self, receipt: Option<OperationReceipt>) -> Self {
        self.operation = receipt.map(Operation::from_receipt);
        self
    }

    /// 같은 멱등 키의 명령을 다시 받았다. 실행하지 않고 처음의 결과로 답한다.
    pub fn replayed(receipt: OperationReceipt) -> Self {
        Self {
            processed: true,
            rejection: receipt.rejection.map(CommandRejection::new),
            operation: Some(Operation::from_receipt(receipt)),
            result: None,
            failure: None,
        }
    }
}

impl CommandRejection {
    fn new(reason: ReasonCode) -> Self {
        // 설명과 다음 행동은 이유의 표에서 온다. 스펙의 `reasons` 와 같은 값이다.
        Self {
            reason,
            message: reason.summary().to_string(),
            next: reason_next(reason),
        }
    }
}

/*
 * v0 명령이다. 화면 흐름 단계가 아니라 한 번에 끝나는 도메인 명령이다 (plan 18 §5.5). 원격 클라이언트는 보는
 * 자리를 바꾸지 않고 thread 나 승인 id 를 지정한다 (K3-3a). 프롬프트 제출은 준비와 제출을 하나로 한다 (K3-3b).
 */
/// 빈 글자와 공백만 있는 글자를 받지 않는 필드의 규칙이다. `non_blank` 가 같은 것을 검사한다.
const NON_BLANK: &str = r"\S";
// Unicode White_Space and Cc, the same sets rejected below. JSON Schema
// patterns use ECMAScript syntax, whose \s is not Rust's is_whitespace.
pub(crate) const TURN_MODEL_ID_PATTERN: &str =
    r"^[^\u0000-\u0020\u007f-\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$";
pub(crate) fn valid_turn_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= 256
        && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}

// Omission preserves the old command and its fingerprint. An explicit null is not a
// model/effort and must not silently turn a bad selection into the default command.
fn present_turn_option<'de, D, T>(input: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(input).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
// 필드가 없는 명령도 `{}` 로 둔다. serde 는 unit variant 의 모르는 필드를 거절하지 못한다.
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum KernelCommand {
    LoadSessions {},
    RenameSession {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        thread_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        name: String,
    },
    /// thread 에 프롬프트를 보낸다. 커널이 planning 조각을 붙여 준비한 뒤 턴을 제출한다.
    SubmitPrompt {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        thread_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        prompt: String,
        #[serde(
            default,
            deserialize_with = "present_turn_option",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "String", length(min = 1, max = 256), regex(pattern = TURN_MODEL_ID_PATTERN))]
        model: Option<String>,
        #[serde(
            default,
            deserialize_with = "present_turn_option",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "ConversationReasoningEffort")]
        effort: Option<ConversationReasoningEffort>,
    },
    SteerTurn {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        thread_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        expected_turn_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        prompt: String,
    },
    StopAll {},
    /// Explicit repository-pool control. Completion is accepted; parallel state follows asynchronously.
    EnableParallel {},
    DisableParallel {},
    DecideApproval {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        approval_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        server_request_id: String,
        decision: ApprovalDecision,
    },
    SetAutoFollowMaxTurns {
        value: usize,
    },
    PauseAutoFollow {},
    ResetPlanning {
        target: ResetTarget,
        /// 지우는 명령이라 `true` 가 아니면 거절한다 (K-D1).
        #[serde(default)]
        confirm: bool,
    },
    /// planning 큐를 다시 읽는다. 결과는 `planning` 이벤트로 온다.
    RefreshPlanning {},
    /// 5개 기준 좌표로 짧은 예약만 한다. 실행 입력과 결과는 호스트가 소유한다.
    RequestTaskVerification {
        #[schemars(length(min = 1, max = 128), regex(pattern = NON_BLANK))]
        request_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        task_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        criterion_id: String,
        #[schemars(regex(pattern = "^[a-f0-9]{64}$"))]
        scope_id: String,
        #[schemars(range(min = 1, max = 9007199254740991u64))]
        expected_acceptance_revision: u64,
    },
    /// host가 정한 artifact 경로와 현재 기준·lease·source에 결속된 시도를 준비한다.
    PrepareEvidence {
        #[schemars(length(min = 1, max = 128), regex(pattern = NON_BLANK))]
        request_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        task_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        criterion_id: String,
        #[schemars(regex(pattern = "^[a-f0-9]{64}$"))]
        scope_id: String,
        #[schemars(range(min = 1, max = 9007199254740991u64))]
        expected_acceptance_revision: u64,
    },
    /// 예약한 고정 경로의 artifact를 host가 관측한 뒤 불변 영수증을 기록한다.
    RecordEvidence {
        #[schemars(regex(pattern = "^[a-f0-9]{64}$"))]
        attempt_id: String,
        status: TaskEvidenceStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(max = 4096))]
        note: Option<String>,
    },
    /// 완료 기준의 정확한 판에 대한 면제다. 별도 검증된 native Human 확인이 필수다.
    WaiveCriterion {
        #[schemars(length(min = 1, max = 128), regex(pattern = NON_BLANK))]
        request_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        task_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        criterion_id: String,
        #[schemars(regex(pattern = "^[a-f0-9]{64}$"))]
        scope_id: String,
        #[schemars(range(min = 1, max = 9007199254740991u64))]
        expected_acceptance_revision: u64,
        #[schemars(length(min = 1, max = 4096), regex(pattern = NON_BLANK))]
        reason: String,
    },
    /// 사용자의 작업 만들기이다 (plan 18 K4-9d). 저장 명령이다: 커널이 떠 있지 않아도 실행된다.
    CreateTask {
        task: TaskFields,
    },
    /// Akra 의 일 조각 맡기기이다 (plan 65 C5). 저장 명령이지만 도는 커널이 받아야 봇이 시작한다.
    HandOverWork {
        #[schemars(length(min = 1, max = 512), regex(pattern = NON_BLANK))]
        attempt_id: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        title: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        task: String,
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        base_branch: String,
        /// A full commit SHA of the repository. Without it the work starts at the tip of the base branch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        start_commit_sha: Option<String>,
        /// Projects that the writers of the task saw. The work does not start once one of them is locked.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        seen_projects: Vec<String>,
        /// Projects that may be locked: the person allowed them for this work, or the project of this repository whose
        /// text the task holds. The work does not start once one of them is forgotten.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        granted_projects: Vec<String>,
    },
    /// 사용자의 작업 고치기이다. 작업의 필드 전체를 바꾼다. 보낸 쪽이 읽은 revision 이 필수이다.
    UpdateTask {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        task_id: String,
        task: TaskFields,
        expected_planning_revision: i64,
    },
    DeleteTask {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        task_id: String,
        expected_planning_revision: i64,
        /// 지우는 명령이라 `true` 가 아니면 거절한다 (K-D1).
        #[serde(default)]
        confirm: bool,
    },
    /// 사용자의 방향 만들기이다 (plan 18 K4-9d). 저장 명령이다.
    CreateDirection {
        direction: DirectionFields,
    },
    /// 사용자의 방향 고치기이다. 방향 전체를 바꾼다. 보낸 쪽이 읽은 revision 이 필수이다.
    UpdateDirection {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        direction_id: String,
        direction: DirectionFields,
        expected_planning_revision: i64,
    },
    /// 방향과 그 방향의 작업을 지운다. 기본 방향은 남는다.
    DeleteDirection {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        direction_id: String,
        expected_planning_revision: i64,
        /// 지우는 명령이라 `true` 가 아니면 거절한다 (K-D1).
        #[serde(default)]
        confirm: bool,
    },
    /// 저장된 지원 파일을 커널의 작업 공간에 편집용 파일로 쓴다 (plan 18 K4-9d). planning 데이터는 바뀌지 않는다.
    ExportPlanningFiles {},
    /// 내보낸 파일을 다시 읽어 저장한다. 내보낼 때 둔 revision 이 지금의 것과 다르면 거절된다.
    ApplyPlanningFiles {},
    /// 저장된 편집 초안을 기준 planning 으로 올린다. `expected_planning_revision` 은 초안을 만든 때의 revision 이다.
    PromoteDraft {
        #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
        draft_name: String,
        kind: PlanningAdminDraftKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction_id: Option<String>,
        expected_planning_revision: i64,
    },
    /// 병렬 에이전트 프로필을 바꾼다 (plan 18 K4-9b 의 9b-A). 빈 목록은 기본 프로필이다.
    SaveParallelAgentProfiles {
        profiles: Vec<ParallelAgentProfile>,
    },
    /// 이슈 관찰 모드만 바꾼다. 저장 성공 뒤에만 원격 수집을 허용한다.
    SetIssueAutomationMode {
        mode: IssueAutomationMode,
    },
    /// 파일 정책 상한 안의 실행 수준을 선택한다. 상향은 별도로 검증한 Desktop 확인이 필요하다.
    SetIssueAutonomy {
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
        level: IssueAutonomyLevel,
    },
    ApplyIssueCommentRequest {
        issue: crate::domain::kernel_event::IssueEventReference,
        comment_id: String,
    },
    SetIssueBindingPaused {
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
        #[schemars(length(min = 1, max = 512), regex(pattern = NON_BLANK))]
        binding_id: String,
        paused: bool,
        expected_revision: u64,
    },
    RetryIssueAccountQuota {
        lane: crate::application::port::outbound::issue_account_quota_port::IssueQuotaLane,
        expected_revision: u64,
    },
    /// 현재 기준과 맞는 열린 결정에 에이전트 답 하나를 저장한다. 사람 확인 증명을 받지 않는다.
    AnswerIssueDecision {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        criteria: Option<Vec<crate::domain::issue_automation::criteria::IssueWorkCriterion>>,
        #[schemars(length(min = 1, max = 128), regex(pattern = NON_BLANK))]
        decision_id: String,
        #[schemars(length(min = 1, max = 128), regex(pattern = NON_BLANK))]
        option: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(max = 4096))]
        note: Option<String>,
    },
    /// 실행 중인 이슈 작업의 에이전트가 선택형 질문을 연다. 이슈와 thread 는 서버가 branch 의 lease 에서 찾는다.
    AskIssueDecision {
        /// 질문하는 worktree 의 현재 Git branch 이다 (`git branch --show-current`).
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        branch: String,
        #[schemars(length(min = 1, max = 2048), regex(pattern = NON_BLANK))]
        question: String,
        #[schemars(length(min = 2, max = 32))]
        options: Vec<issue_decision::IssueQuestionOptionFields>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 1, max = 128), regex(pattern = NON_BLANK))]
        recommended: Option<String>,
    },
    HoldIssue {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
    },
    ReleaseIssue {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
    },
    SteerIssue {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
        #[schemars(length(min = 1, max = 65536), regex(pattern = NON_BLANK))]
        message: String,
    },
    TakeOverIssue {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
    },
    RetriageIssue {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
    },
    CancelIssueWork {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
        #[serde(default)]
        confirm: bool,
    },
    TrackIssue {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
    },
    UntrackIssue {
        issue: crate::domain::kernel_event::IssueEventReference,
        #[schemars(length(min = 1, max = 256), regex(pattern = NON_BLANK))]
        command_id: String,
    },
    /// Observe 모드에서 원격 읽기를 요청한다. 실행 완료 영수증을 만들지 않는다.
    SyncIssues {},
    SubmitDelegation {
        instruction: String,
        idempotency_key: String,
        #[serde(default)]
        session: crate::domain::delegation::ChatSession,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_callback: Option<crate::domain::delegation::DelegationParentCallback>,
        /// The Codex thread this request came from. Desktop shows the delegation at the end of that thread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_thread_id: Option<String>,
        /// Send only to backends of this kind (for example `dot_room`). Fails when the route has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backend: Option<String>,
        /// The dot subagent model and effort. Only with `backend: dot_room`. Empty fields use the policy defaults;
        /// values outside the user policy lists are rejected.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dot_settings: Option<crate::domain::delegation::DotSettings>,
        /// The `target_version` of `dot_backend` that the sender saw. Only with `backend: dot_room`. When the policy now
        /// binds another dot route, nothing is stored and the command fails with `dot_target_changed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_dot_target: Option<String>,
        /// Who sent the job, as the sender states it: `human` (Desktop) or `agent_turn` (a Codex turn through the CLI).
        /// Shown to people only; never used for permission.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<crate::domain::delegation::DelegationOrigin>,
    },
    CancelDelegation {
        id: String,
        /// Cancel only a job that was not sent yet (in line or held before sending). A job whose sending started is not
        /// cancelled; the answer carries it with `refused: already_sent`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        only_if_not_sent: bool,
    },
    CheckpointDelegation {
        id: String,
        token: String,
        message: String,
    },
    ReportDelegationResult {
        id: String,
        token: String,
        result: String,
    },
    RetryDelegation {
        id: String,
    },
    /// 기다리는 PR 생성 제안 하나를 그 판에서 정한다 (#2819).
    DecidePrCreationOffer {
        #[schemars(length(min = 3, max = 201), regex(pattern = NON_BLANK))]
        repository: String,
        #[schemars(range(min = 1))]
        number: u64,
        revision: u64,
        decision: PrCreationOfferDecision,
    },
}

/*
 * 방향의 필드이다 (plan 18 K4-9d). 만들기와 고치기가 같은 뜻으로 읽는다: 요약이 없으면 제목을 쓰고, 상태가 없으면
 * `active` 이다. 고치기는 방향 전체를 이 값으로 바꾼다.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DirectionFields {
    #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// 이 방향이 끝났는지 정하는 기준이다. 빈 줄이 아닌 값이 하나 이상이어야 한다. 실행기가 검사한다.
    pub success_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope_hints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_doc_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<PlanningDirectionState>,
}

impl DirectionFields {
    fn from_stored(direction: StoredDirectionFields) -> Self {
        Self {
            title: direction.title,
            summary: direction.summary,
            success_criteria: direction.success_criteria,
            scope_hints: direction.scope_hints,
            detail_doc_path: direction.detail_doc_path,
            state: direction.state.map(PlanningDirectionState::from_core),
        }
    }

    fn into_stored(self) -> Result<StoredDirectionFields, KernelProtocolError> {
        Ok(StoredDirectionFields {
            title: non_blank("direction.title", self.title)?,
            summary: self.summary,
            success_criteria: self.success_criteria,
            scope_hints: self.scope_hints,
            detail_doc_path: self.detail_doc_path,
            state: self.state.map(PlanningDirectionState::into_core),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanningDirectionState {
    Active,
    Paused,
    Done,
}

impl PlanningDirectionState {
    fn into_core(self) -> DirectionState {
        match self {
            Self::Active => DirectionState::Active,
            Self::Paused => DirectionState::Paused,
            Self::Done => DirectionState::Done,
        }
    }

    fn from_core(state: DirectionState) -> Self {
        match state {
            DirectionState::Active => Self::Active,
            DirectionState::Paused => Self::Paused,
            DirectionState::Done => Self::Done,
        }
    }
}

/*
 * 작업의 필드이다 (plan 18 K4-9d). 만들기에서 없는 값은 기본값이다. 고치기는 제목을 바꾼다. 이유와
 * 참조는 없으면 비우고, 방향·설명·상태·우선순위·완료 기준은 없으면 그대로 둔다.
 * 완료 기준은 null도 그대로 두고 빈 배열은 비운다. 기준 revision은 호스트만 만든다.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction_id: Option<String>,
    #[schemars(length(min = 1), regex(pattern = NON_BLANK))]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<Vec<TaskAcceptanceCriterion>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<PlanningTaskStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_priority: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_priority_delta: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
}

impl TaskFields {
    fn from_stored(task: StoredTaskFields) -> Self {
        Self {
            direction_id: task.direction_id,
            title: task.title,
            description: task.description,
            acceptance: task
                .acceptance
                .map(|criteria| criteria.into_iter().map(Into::into).collect()),
            status: task.status.map(PlanningTaskStatus::from_core),
            base_priority: task.base_priority,
            dynamic_priority_delta: task.dynamic_priority_delta,
            priority_reason: task.priority_reason,
            depends_on: task.depends_on,
            blocked_by: task.blocked_by,
        }
    }

    fn into_stored(self) -> Result<StoredTaskFields, KernelProtocolError> {
        Ok(StoredTaskFields {
            direction_id: self.direction_id,
            title: non_blank("task.title", self.title)?,
            description: self.description,
            acceptance: self
                .acceptance
                .map(|criteria| criteria.into_iter().map(Into::into).collect()),
            status: self.status.map(PlanningTaskStatus::into_core),
            base_priority: self.base_priority,
            dynamic_priority_delta: self.dynamic_priority_delta,
            priority_reason: self.priority_reason,
            depends_on: self.depends_on,
            blocked_by: self.blocked_by,
        })
    }
}

/// 커널이 명령으로 받는 입력이다. core 명령, 저장소 잠금을 쥔 쪽이 실행하는 저장 명령,
/// 또는 호스트의 이슈 관찰 요청이다.
#[derive(Debug, Clone, PartialEq)]
pub enum KernelCommandInput {
    Core(AppCommand),
    Parallel {
        workspace_directory: String,
        enabled: bool,
    },
    Stored(StoredCommand),
    SyncIssues,
    SubmitDelegation {
        instruction: String,
        idempotency_key: String,
        session: crate::domain::delegation::ChatSession,
        task_id: Option<String>,
        parent_callback: Option<crate::domain::delegation::DelegationParentCallback>,
        source_thread_id: Option<String>,
        backend: Option<String>,
        dot_settings: Option<crate::domain::delegation::DotSettings>,
        expected_dot_target: Option<String>,
        origin: Option<crate::domain::delegation::DelegationOrigin>,
    },
    CancelDelegation {
        id: String,
        only_if_not_sent: bool,
    },
    CheckpointDelegation {
        id: String,
        token: String,
        message: String,
    },
    ReportDelegationResult {
        id: String,
        token: String,
        result: String,
    },
    RetryDelegation {
        id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Accept,
    Decline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResetTarget {
    Queue,
    Directions,
    All,
}

impl KernelCommand {
    /// 이 명령의 종류이다. 이름과 성질은 domain 의 표가 가진다 (plan 18 K4-1).
    pub fn kind(&self) -> KernelCommandKind {
        match self {
            Self::LoadSessions {} => KernelCommandKind::LoadSessions,
            Self::RenameSession { .. } => KernelCommandKind::RenameSession,
            Self::SubmitPrompt { .. } => KernelCommandKind::SubmitPrompt,
            Self::SteerTurn { .. } => KernelCommandKind::SteerTurn,
            Self::StopAll {} => KernelCommandKind::StopAll,
            Self::EnableParallel {} => KernelCommandKind::EnableParallel,
            Self::DisableParallel {} => KernelCommandKind::DisableParallel,
            Self::DecideApproval { .. } => KernelCommandKind::DecideApproval,
            Self::SetAutoFollowMaxTurns { .. } => KernelCommandKind::SetAutoFollowMaxTurns,
            Self::PauseAutoFollow {} => KernelCommandKind::PauseAutoFollow,
            Self::ResetPlanning { .. } => KernelCommandKind::ResetPlanning,
            Self::RefreshPlanning {} => KernelCommandKind::RefreshPlanning,
            Self::RequestTaskVerification { .. } => KernelCommandKind::RequestTaskVerification,
            Self::PrepareEvidence { .. } => KernelCommandKind::PrepareEvidence,
            Self::RecordEvidence { .. } => KernelCommandKind::RecordEvidence,
            Self::WaiveCriterion { .. } => KernelCommandKind::WaiveCriterion,
            Self::CreateTask { .. } => KernelCommandKind::CreateTask,
            Self::HandOverWork { .. } => KernelCommandKind::HandOverWork,
            Self::UpdateTask { .. } => KernelCommandKind::UpdateTask,
            Self::DeleteTask { .. } => KernelCommandKind::DeleteTask,
            Self::CreateDirection { .. } => KernelCommandKind::CreateDirection,
            Self::UpdateDirection { .. } => KernelCommandKind::UpdateDirection,
            Self::DeleteDirection { .. } => KernelCommandKind::DeleteDirection,
            Self::ExportPlanningFiles {} => KernelCommandKind::ExportPlanningFiles,
            Self::ApplyPlanningFiles {} => KernelCommandKind::ApplyPlanningFiles,
            Self::PromoteDraft { .. } => KernelCommandKind::PromoteDraft,
            Self::SaveParallelAgentProfiles { .. } => KernelCommandKind::SaveParallelAgentProfiles,
            Self::SetIssueAutomationMode { .. } => KernelCommandKind::SetIssueAutomationMode,
            Self::SetIssueAutonomy { .. } => KernelCommandKind::SetIssueAutonomy,
            Self::SetIssueBindingPaused { .. } => KernelCommandKind::SetIssueBindingPaused,
            Self::RetryIssueAccountQuota { .. } => KernelCommandKind::RetryIssueAccountQuota,
            Self::DecidePrCreationOffer { .. } => KernelCommandKind::DecidePrCreationOffer,
            Self::ApplyIssueCommentRequest { .. } => KernelCommandKind::ApplyIssueCommentRequest,
            Self::AnswerIssueDecision { .. } => KernelCommandKind::AnswerIssueDecision,
            Self::AskIssueDecision { .. } => KernelCommandKind::AskIssueDecision,
            Self::HoldIssue { .. } => KernelCommandKind::HoldIssue,
            Self::ReleaseIssue { .. } => KernelCommandKind::ReleaseIssue,
            Self::SteerIssue { .. } => KernelCommandKind::SteerIssue,
            Self::TakeOverIssue { .. } => KernelCommandKind::TakeOverIssue,
            Self::RetriageIssue { .. } => KernelCommandKind::RetriageIssue,
            Self::CancelIssueWork { .. } => KernelCommandKind::CancelIssueWork,
            Self::TrackIssue { .. } => KernelCommandKind::TrackIssue,
            Self::UntrackIssue { .. } => KernelCommandKind::UntrackIssue,
            Self::SyncIssues {} => KernelCommandKind::SyncIssues,
            Self::SubmitDelegation { .. } => KernelCommandKind::SubmitDelegation,
            Self::CancelDelegation { .. } => KernelCommandKind::CancelDelegation,
            Self::CheckpointDelegation { .. } => KernelCommandKind::CheckpointDelegation,
            Self::ReportDelegationResult { .. } => KernelCommandKind::ReportDelegationResult,
            Self::RetryDelegation { .. } => KernelCommandKind::RetryDelegation,
        }
    }

    /// 클라이언트가 지우는 명령을 확인하고 보냈는가이다. 확인 필드가 없는 명령은 `false` 이다. 커널이 이 값과
    /// 스펙의 `effect` 로 명령을 받을지 정한다 (plan 18 K4-5). 이 adapter 는 검사하지 않는다.
    pub fn confirmed(&self) -> bool {
        match self {
            Self::ResetPlanning { confirm, .. }
            | Self::DeleteTask { confirm, .. }
            | Self::DeleteDirection { confirm, .. }
            | Self::CancelIssueWork { confirm, .. } => *confirm,
            Self::CreateTask { .. }
            | Self::HandOverWork { .. }
            | Self::RequestTaskVerification { .. }
            | Self::PrepareEvidence { .. }
            | Self::RecordEvidence { .. }
            | Self::WaiveCriterion { .. }
            | Self::UpdateTask { .. }
            | Self::CreateDirection { .. }
            | Self::UpdateDirection { .. }
            | Self::ExportPlanningFiles {}
            | Self::ApplyPlanningFiles {}
            | Self::PromoteDraft { .. }
            | Self::SaveParallelAgentProfiles { .. }
            | Self::SetIssueAutomationMode { .. }
            | Self::SetIssueAutonomy { .. }
            | Self::SetIssueBindingPaused { .. }
            | Self::RetryIssueAccountQuota { .. }
            | Self::DecidePrCreationOffer { .. }
            | Self::ApplyIssueCommentRequest { .. }
            | Self::AnswerIssueDecision { .. }
            | Self::AskIssueDecision { .. }
            | Self::HoldIssue { .. }
            | Self::ReleaseIssue { .. }
            | Self::SteerIssue { .. }
            | Self::TakeOverIssue { .. }
            | Self::RetriageIssue { .. }
            | Self::TrackIssue { .. }
            | Self::UntrackIssue { .. } => false,
            Self::LoadSessions {}
            | Self::RenameSession { .. }
            | Self::SubmitPrompt { .. }
            | Self::SteerTurn { .. }
            | Self::StopAll {}
            | Self::EnableParallel {}
            | Self::DisableParallel {}
            | Self::DecideApproval { .. }
            | Self::SetAutoFollowMaxTurns { .. }
            | Self::PauseAutoFollow {}
            | Self::RefreshPlanning {}
            | Self::SyncIssues {}
            | Self::SubmitDelegation { .. }
            | Self::CancelDelegation { .. }
            | Self::CheckpointDelegation { .. }
            | Self::ReportDelegationResult { .. }
            | Self::RetryDelegation { .. } => false,
        }
    }

    /*
     * 저장 명령을 보낼 명령으로 바꾼다 (`into_input` 의 반대). 입구의 조립이 쓴다 (plan 18 K4-9d). 지우는 명령의
     * `confirm` 은 `true` 이다: 입구가 사용자의 확인을 받은 뒤에 이 값을 만든다.
     */
    pub fn from_stored(command: StoredCommand) -> Self {
        match command {
            StoredCommand::RequestTaskVerification { request } => Self::RequestTaskVerification {
                request_id: request.request_id,
                task_id: request.task_id,
                criterion_id: request.criterion_id,
                scope_id: request.scope_id,
                expected_acceptance_revision: request.expected_acceptance_revision,
            },
            StoredCommand::PrepareEvidence { request } => Self::PrepareEvidence {
                request_id: request.request_id,
                task_id: request.task_id,
                criterion_id: request.criterion_id,
                scope_id: request.scope_id,
                expected_acceptance_revision: request.expected_acceptance_revision,
            },
            StoredCommand::RecordEvidence { request } => Self::RecordEvidence {
                attempt_id: request.attempt_id,
                status: request.status,
                note: request.note,
            },
            StoredCommand::WaiveCriterion { request } => Self::WaiveCriterion {
                request_id: request.request_id,
                task_id: request.task_id,
                criterion_id: request.criterion_id,
                scope_id: request.scope_id,
                expected_acceptance_revision: request.expected_acceptance_revision,
                reason: request.reason,
            },
            StoredCommand::InterveneIssue { request } => {
                issue_intervention::command_from_request(request)
            }
            StoredCommand::ApplyIssueCommentRequest { key } => Self::ApplyIssueCommentRequest {
                issue: (&key.issue).into(),
                comment_id: key.comment_id,
            },
            StoredCommand::CreateTask { task } => Self::CreateTask {
                task: TaskFields::from_stored(task),
            },
            StoredCommand::HandOverWork { work } => Self::HandOverWork {
                attempt_id: work.attempt_id,
                title: work.title,
                task: work.task,
                base_branch: work.terms.base_branch,
                start_commit_sha: work.terms.start_commit_sha,
                seen_projects: work.terms.seen_projects,
                granted_projects: work.terms.granted_projects,
            },
            StoredCommand::UpdateTask {
                task_id,
                task,
                expected_planning_revision,
            } => Self::UpdateTask {
                task_id,
                task: TaskFields::from_stored(task),
                expected_planning_revision,
            },
            StoredCommand::DeleteTask {
                task_id,
                expected_planning_revision,
            } => Self::DeleteTask {
                task_id,
                expected_planning_revision,
                confirm: true,
            },
            StoredCommand::CreateDirection { direction } => Self::CreateDirection {
                direction: DirectionFields::from_stored(direction),
            },
            StoredCommand::UpdateDirection {
                direction_id,
                direction,
                expected_planning_revision,
            } => Self::UpdateDirection {
                direction_id,
                direction: DirectionFields::from_stored(direction),
                expected_planning_revision,
            },
            StoredCommand::DeleteDirection {
                direction_id,
                expected_planning_revision,
            } => Self::DeleteDirection {
                direction_id,
                expected_planning_revision,
                confirm: true,
            },
            StoredCommand::ExportPlanningFiles => Self::ExportPlanningFiles {},
            StoredCommand::ApplyPlanningFiles => Self::ApplyPlanningFiles {},
            StoredCommand::PromoteDraft {
                draft_name,
                kind,
                direction_id,
                expected_planning_revision,
            } => Self::PromoteDraft {
                draft_name,
                kind,
                direction_id,
                expected_planning_revision,
            },
            StoredCommand::SaveParallelAgentProfiles { config } => {
                Self::SaveParallelAgentProfiles {
                    profiles: config.profiles,
                }
            }
            StoredCommand::SetIssueAutonomy { command_id, level } => {
                Self::SetIssueAutonomy { command_id, level }
            }
            StoredCommand::RetryIssueAccountQuota {
                lane,
                expected_revision,
            } => Self::RetryIssueAccountQuota {
                lane,
                expected_revision,
            },
            StoredCommand::DecidePrCreationOffer {
                repository,
                number,
                revision,
                decision,
                ..
            } => Self::DecidePrCreationOffer {
                repository,
                number,
                revision,
                decision: decision.into(),
            },
            StoredCommand::SetIssueBindingPaused {
                command_id,
                binding_id,
                paused,
                expected_revision,
            } => Self::SetIssueBindingPaused {
                command_id,
                binding_id,
                paused,
                expected_revision,
            },
            StoredCommand::SetIssueAutomationMode { mode } => {
                Self::SetIssueAutomationMode { mode: mode.into() }
            }
            StoredCommand::AnswerIssueDecision {
                criteria,
                decision_id,
                option,
                note,
            } => Self::AnswerIssueDecision {
                criteria,
                decision_id,
                option,
                note,
            },
            StoredCommand::AskIssueDecision { request } => Self::AskIssueDecision {
                branch: request.branch,
                question: request.question,
                options: request
                    .options
                    .into_iter()
                    .map(|option| issue_decision::IssueQuestionOptionFields {
                        id: option.id,
                        label: option.label,
                    })
                    .collect(),
                recommended: request.recommended,
            },
        }
    }

    /*
     * 커널이 받을 입력으로 바꾼다. 작업 공간은 attach 때 고른 커널의 것이다. 저장 명령은 작업 공간을 가지지
     * 않는다: 실행기가 커널의 저장소에 묶여 있다.
     */
    pub fn into_input(
        self,
        workspace_directory: &str,
    ) -> Result<KernelCommandInput, KernelProtocolError> {
        let stored = match self {
            Self::RequestTaskVerification {
                request_id,
                task_id,
                criterion_id,
                scope_id,
                expected_acceptance_revision,
            } => {
                let request = RequestTaskVerificationRequest {
                    request_id,
                    task_id,
                    criterion_id,
                    scope_id,
                    expected_acceptance_revision,
                };
                request
                    .validate()
                    .map_err(|error| KernelProtocolError::invalid_params(error.to_string()))?;
                StoredCommand::RequestTaskVerification { request }
            }
            Self::PrepareEvidence {
                request_id,
                task_id,
                criterion_id,
                scope_id,
                expected_acceptance_revision,
            } => {
                let request = PrepareTaskEvidenceRequest {
                    request_id,
                    task_id,
                    criterion_id,
                    scope_id,
                    expected_acceptance_revision,
                };
                request
                    .validate()
                    .map_err(|error| KernelProtocolError::invalid_params(error.to_string()))?;
                StoredCommand::PrepareEvidence { request }
            }
            Self::RecordEvidence {
                attempt_id,
                status,
                note,
            } => {
                let request = RecordTaskEvidenceRequest {
                    attempt_id,
                    status,
                    note,
                };
                request
                    .validate()
                    .map_err(|error| KernelProtocolError::invalid_params(error.to_string()))?;
                StoredCommand::RecordEvidence { request }
            }
            Self::WaiveCriterion {
                request_id,
                task_id,
                criterion_id,
                scope_id,
                expected_acceptance_revision,
                reason,
            } => {
                let request = WaiveTaskCriterionRequest {
                    request_id,
                    task_id,
                    criterion_id,
                    scope_id,
                    expected_acceptance_revision,
                    reason,
                };
                request
                    .validate()
                    .map_err(|error| KernelProtocolError::invalid_params(error.to_string()))?;
                StoredCommand::WaiveCriterion { request }
            }
            Self::EnableParallel {} => {
                return Ok(KernelCommandInput::Parallel {
                    workspace_directory: workspace_directory.to_string(),
                    enabled: true,
                });
            }
            Self::DisableParallel {} => {
                return Ok(KernelCommandInput::Parallel {
                    workspace_directory: workspace_directory.to_string(),
                    enabled: false,
                });
            }
            Self::HoldIssue { issue, command_id } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::Hold,
                workspace_directory,
            )?,
            Self::ApplyIssueCommentRequest { issue, comment_id } => {
                if comment_id.trim().is_empty()
                    || comment_id.len() > 256
                    || comment_id.chars().any(char::is_control)
                {
                    return Err(KernelProtocolError::invalid_params("invalid comment_id"));
                }
                let issue = KernelQuery::Issue { issue }
                    .issue_reference(workspace_directory)?
                    .ok_or_else(|| {
                        KernelProtocolError::invalid_params("invalid issue reference")
                    })?;
                StoredCommand::ApplyIssueCommentRequest {
                    key: crate::domain::issue_automation::comment_command::IssueCommentRequestKey {
                        issue,
                        comment_id,
                    },
                }
            }
            Self::ReleaseIssue { issue, command_id } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::Release,
                workspace_directory,
            )?,
            Self::SteerIssue {
                issue,
                command_id,
                message,
            } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::Steer { message },
                workspace_directory,
            )?,
            Self::TakeOverIssue { issue, command_id } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::TakeOver,
                workspace_directory,
            )?,
            Self::RetriageIssue { issue, command_id } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::Retriage,
                workspace_directory,
            )?,
            Self::CancelIssueWork {
                issue,
                command_id,
                confirm,
            } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::Cancel { confirm },
                workspace_directory,
            )?,
            Self::TrackIssue { issue, command_id } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::Track,
                workspace_directory,
            )?,
            Self::UntrackIssue { issue, command_id } => issue_intervention::into_stored(
                issue,
                command_id,
                IssueInterventionAction::Untrack,
                workspace_directory,
            )?,
            Self::SyncIssues {} => return Ok(KernelCommandInput::SyncIssues),
            Self::SubmitDelegation {
                instruction,
                idempotency_key,
                session,
                task_id,
                parent_callback,
                source_thread_id,
                backend,
                dot_settings,
                expected_dot_target,
                origin,
            } => {
                if let Some(kind) = &backend
                    && !crate::domain::delegation::policy::is_backend_kind(kind)
                {
                    return Err(KernelProtocolError::invalid_params(
                        "unknown delegation backend",
                    ));
                }
                if (dot_settings.is_some() || expected_dot_target.is_some())
                    && backend.as_deref() != Some(crate::domain::delegation::policy::DOT_ROOM)
                {
                    return Err(KernelProtocolError::invalid_params(
                        "dot_settings needs backend dot_room",
                    ));
                }
                if let Some(callback) = &parent_callback
                    && (callback.id.trim().is_empty()
                        || callback.id.len() > 128
                        || callback.token.len() != 64
                        || !callback.token.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(KernelProtocolError::invalid_params(
                        "invalid delegation parent callback",
                    ));
                }
                if let Some(task_id) = &task_id {
                    crate::domain::planning::evidence::validate_evidence_identifier(task_id)
                        .map_err(|_| {
                            KernelProtocolError::invalid_params("invalid delegation task identity")
                        })?;
                }
                if !session.valid() {
                    return Err(KernelProtocolError::invalid_params(
                        "invalid ChatGPT conversation URL",
                    ));
                }
                return Ok(KernelCommandInput::SubmitDelegation {
                    instruction,
                    idempotency_key,
                    session,
                    task_id,
                    parent_callback,
                    source_thread_id,
                    backend,
                    dot_settings,
                    expected_dot_target,
                    origin,
                });
            }
            Self::CancelDelegation {
                id,
                only_if_not_sent,
            } => {
                return Ok(KernelCommandInput::CancelDelegation {
                    id,
                    only_if_not_sent,
                });
            }
            Self::CheckpointDelegation { id, token, message } => {
                return Ok(KernelCommandInput::CheckpointDelegation { id, token, message });
            }
            Self::ReportDelegationResult { id, token, result } => {
                return Ok(KernelCommandInput::ReportDelegationResult { id, token, result });
            }
            Self::RetryDelegation { id } => {
                return Ok(KernelCommandInput::RetryDelegation { id });
            }
            Self::AnswerIssueDecision {
                criteria,
                decision_id,
                option,
                note,
            } => {
                issue_decision::validate_answer_input(&decision_id, &option, note.as_deref())?;
                issue_decision::validate_criteria_input(criteria.as_deref())?;
                StoredCommand::AnswerIssueDecision {
                    criteria,
                    decision_id,
                    option,
                    note,
                }
            }
            Self::AskIssueDecision {
                branch,
                question,
                options,
                recommended,
            } => StoredCommand::AskIssueDecision {
                request: issue_decision::ask_input(branch, question, options, recommended)?,
            },
            Self::SetIssueAutonomy { command_id, level } => {
                issue_autonomy::validate_input(&command_id)?;
                StoredCommand::SetIssueAutonomy { command_id, level }
            }
            Self::RetryIssueAccountQuota {
                lane,
                expected_revision,
            } => StoredCommand::RetryIssueAccountQuota {
                lane,
                expected_revision,
            },
            Self::DecidePrCreationOffer {
                repository,
                number,
                revision,
                decision,
            } => StoredCommand::DecidePrCreationOffer {
                repository: non_blank("repository", repository)?,
                number,
                revision,
                decision: decision.into(),
                evidence: None,
            },
            Self::SetIssueBindingPaused {
                command_id,
                binding_id,
                paused,
                expected_revision,
            } => {
                issue_binding_pause::validate_input(&command_id, &binding_id, expected_revision)?;
                StoredCommand::SetIssueBindingPaused {
                    command_id,
                    binding_id,
                    paused,
                    expected_revision,
                }
            }
            Self::SetIssueAutomationMode { mode } => {
                StoredCommand::SetIssueAutomationMode { mode: mode.into() }
            }
            Self::CreateTask { task } => StoredCommand::CreateTask {
                task: task.into_stored()?,
            },
            Self::HandOverWork {
                attempt_id,
                title,
                task,
                base_branch,
                start_commit_sha,
                seen_projects,
                granted_projects,
            } => StoredCommand::HandOverWork {
                work: HandedWorkRequest {
                    attempt_id: valid_attempt_id(&attempt_id)?.to_owned(),
                    title: non_blank("title", title)?,
                    task: non_blank("task", task)?,
                    terms: HandedWorkTerms {
                        base_branch: non_blank("base_branch", base_branch)?,
                        start_commit_sha: valid_start_commit(start_commit_sha)?,
                        seen_projects,
                        granted_projects,
                    },
                },
            },
            Self::UpdateTask {
                task_id,
                task,
                expected_planning_revision,
            } => StoredCommand::UpdateTask {
                task_id: non_blank("task_id", task_id)?,
                task: task.into_stored()?,
                expected_planning_revision,
            },
            Self::DeleteTask {
                task_id,
                expected_planning_revision,
                confirm: _,
            } => StoredCommand::DeleteTask {
                task_id: non_blank("task_id", task_id)?,
                expected_planning_revision,
            },
            Self::CreateDirection { direction } => StoredCommand::CreateDirection {
                direction: direction.into_stored()?,
            },
            Self::UpdateDirection {
                direction_id,
                direction,
                expected_planning_revision,
            } => StoredCommand::UpdateDirection {
                direction_id: non_blank("direction_id", direction_id)?,
                direction: direction.into_stored()?,
                expected_planning_revision,
            },
            Self::DeleteDirection {
                direction_id,
                expected_planning_revision,
                confirm: _,
            } => StoredCommand::DeleteDirection {
                direction_id: non_blank("direction_id", direction_id)?,
                expected_planning_revision,
            },
            Self::ExportPlanningFiles {} => StoredCommand::ExportPlanningFiles,
            Self::ApplyPlanningFiles {} => StoredCommand::ApplyPlanningFiles,
            Self::PromoteDraft {
                draft_name,
                kind,
                direction_id,
                expected_planning_revision,
            } => StoredCommand::PromoteDraft {
                draft_name: non_blank("draft_name", draft_name)?,
                kind,
                direction_id,
                expected_planning_revision,
            },
            Self::SaveParallelAgentProfiles { profiles } => {
                StoredCommand::SaveParallelAgentProfiles {
                    config: ParallelAgentProfileConfig { profiles },
                }
            }
            core => {
                return core
                    .into_core(workspace_directory)
                    .map(KernelCommandInput::Core);
            }
        };
        Ok(KernelCommandInput::Stored(stored))
    }

    /// core 가 처리하는 명령을 core 명령으로 바꾼다. 저장 명령은 `into_input` 이 먼저 가른다.
    fn into_core(self, workspace_directory: &str) -> Result<AppCommand, KernelProtocolError> {
        let command = match self {
            Self::LoadSessions {} => {
                AppCommand::LoadSessionCatalog(SessionCatalogLoadIntent::ensure_loaded(
                    SESSION_CATALOG_PAGE_SIZE,
                    workspace_directory,
                ))
            }
            Self::RenameSession { thread_id, name } => {
                AppCommand::RenameSession(SessionRenameRequest::new(
                    non_blank("thread_id", thread_id)?,
                    non_blank("name", name)?,
                ))
            }
            Self::SubmitPrompt {
                thread_id,
                prompt,
                model,
                effort,
            } => {
                if model.as_deref().is_some_and(|id| !valid_turn_model_id(id)) {
                    return Err(KernelProtocolError::invalid_params(
                        "model must be a nonempty model ID without whitespace (at most 256 characters)".to_string(),
                    ));
                }
                let turn_overrides =
                    (model.is_some() || effort.is_some()).then_some(ConversationTurnOptions {
                        model,
                        reasoning_effort: effort,
                    });
                AppCommand::SubmitThreadPrompt(Box::new(ThreadPromptSubmission {
                    turn_overrides,
                    workspace_directory: workspace_directory.to_string(),
                    thread_id: non_blank("thread_id", thread_id)?,
                    prompt: non_blank("prompt", prompt)?,
                    // 런타임이 명령을 기록한 뒤 연산 id 를 넣는다 (plan 18 K4-4).
                    op_id: None,
                }))
            }
            Self::SteerTurn {
                thread_id,
                expected_turn_id,
                prompt,
            } => AppCommand::SteerTurn(ConversationTurnSteerRequest {
                thread_id: non_blank("thread_id", thread_id)?,
                expected_turn_id: non_blank("expected_turn_id", expected_turn_id)?,
                prompt: non_blank("prompt", prompt)?,
            }),
            Self::StopAll {} => AppCommand::RequestStopAllSessions,
            Self::DecideApproval {
                approval_id,
                server_request_id,
                decision,
            } => AppCommand::SubmitApprovalDecision {
                request_identity: ConversationApprovalRequestIdentity {
                    approval_id: non_blank("approval_id", approval_id)?,
                    server_request_id: non_blank("server_request_id", server_request_id)?,
                },
                decision: match decision {
                    ApprovalDecision::Accept => ConversationApprovalDecision::Accept,
                    ApprovalDecision::Decline => ConversationApprovalDecision::Decline,
                },
            },
            Self::SetAutoFollowMaxTurns { value } => AppCommand::SetAutoFollowMaxTurns { value },
            Self::PauseAutoFollow {} => AppCommand::PausePostTurnContinuation,
            Self::ResetPlanning { target, confirm } => AppCommand::ResetPlanningWorkspace(
                PlanningWorkspaceResetIntent::new(
                    workspace_directory,
                    match target {
                        ResetTarget::Queue => PlanningWorkspaceResetTarget::Queue,
                        ResetTarget::Directions => PlanningWorkspaceResetTarget::Directions,
                        ResetTarget::All => PlanningWorkspaceResetTarget::All,
                    },
                )
                .with_confirmation(confirm),
            ),
            Self::RefreshPlanning {} => AppCommand::RefreshPlanningRuntime {
                workspace_directory: workspace_directory.to_string(),
            },
            Self::EnableParallel {}
            | Self::DisableParallel {}
            | Self::RequestTaskVerification { .. }
            | Self::PrepareEvidence { .. }
            | Self::RecordEvidence { .. }
            | Self::WaiveCriterion { .. }
            | Self::CreateTask { .. }
            | Self::HandOverWork { .. }
            | Self::UpdateTask { .. }
            | Self::DeleteTask { .. }
            | Self::CreateDirection { .. }
            | Self::UpdateDirection { .. }
            | Self::DeleteDirection { .. }
            | Self::ExportPlanningFiles {}
            | Self::ApplyPlanningFiles {}
            | Self::PromoteDraft { .. }
            | Self::SaveParallelAgentProfiles { .. }
            | Self::SetIssueAutomationMode { .. }
            | Self::SetIssueAutonomy { .. }
            | Self::SetIssueBindingPaused { .. }
            | Self::RetryIssueAccountQuota { .. }
            | Self::DecidePrCreationOffer { .. }
            | Self::ApplyIssueCommentRequest { .. }
            | Self::AnswerIssueDecision { .. }
            | Self::AskIssueDecision { .. }
            | Self::HoldIssue { .. }
            | Self::ReleaseIssue { .. }
            | Self::SteerIssue { .. }
            | Self::TakeOverIssue { .. }
            | Self::RetriageIssue { .. }
            | Self::CancelIssueWork { .. }
            | Self::TrackIssue { .. }
            | Self::UntrackIssue { .. }
            | Self::SyncIssues {}
            | Self::SubmitDelegation { .. }
            | Self::CancelDelegation { .. }
            | Self::CheckpointDelegation { .. }
            | Self::ReportDelegationResult { .. }
            | Self::RetryDelegation { .. } => {
                return Err(KernelProtocolError::invalid_params(
                    "a host or stored command is not a core command",
                ));
            }
        };
        Ok(command)
    }
}

/// 사람이 고른 PR 생성 제안의 결정이다 (#2819).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrCreationOfferDecision {
    // PR 흐름에 한 번 등록하고 방어 리뷰를 한 번 시작한다.
    Register,
    // 이 PR 의 제안만 닫는다.
    IgnoreOnce,
}

impl From<PrCreationOfferDecision> for crate::domain::pr_creation_offer::OfferDecision {
    fn from(decision: PrCreationOfferDecision) -> Self {
        match decision {
            PrCreationOfferDecision::Register => Self::Accept,
            PrCreationOfferDecision::IgnoreOnce => Self::IgnoreOnce,
        }
    }
}

impl From<crate::domain::pr_creation_offer::OfferDecision> for PrCreationOfferDecision {
    fn from(decision: crate::domain::pr_creation_offer::OfferDecision) -> Self {
        match decision {
            crate::domain::pr_creation_offer::OfferDecision::Accept => Self::Register,
            crate::domain::pr_creation_offer::OfferDecision::IgnoreOnce => Self::IgnoreOnce,
        }
    }
}

fn non_blank(field: &str, value: String) -> Result<String, KernelProtocolError> {
    if value.trim().is_empty() {
        return Err(KernelProtocolError::invalid_params(format!(
            "{field} must not be blank"
        )));
    }
    Ok(value)
}

// query -------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum KernelQuery {
    /// Newest first, at most 100. Each given field narrows the list: the Codex thread that sent the job, the backend
    /// kind chosen at submit, and `before_id` (the id of the last job of the previous page; pages follow ledger order).
    Delegations {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_thread_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backend: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_id: Option<String>,
    },
    Delegation {
        id: String,
    },
    DelegationResult {
        id: String,
    },
    DelegationBackends {},
    DotBackend {},
    DelegationMyTurn {},
    FeatureBindings {},
    PrReviewResult {
        #[schemars(range(min = 1, max = 9_007_199_254_740_991_u64))]
        number: u64,
    },
    Sessions {},
    AutoFollow {},
    ThreadActivity {},
    Planning {},
    /// 기존 list_tasks의 원본 필드와 같은 snapshot revision을 읽는다. 실행하지 않는다.
    ListTasks {},
    /// A task ID selects stored execution, evidence and immutable PR correlations.
    TaskResult {
        #[schemars(length(min = 1, max = 4096), regex(pattern = NON_BLANK))]
        task_id: String,
    },
    /// What became of one attempt that `hand_over_work` sent. It reads stored records and starts nothing.
    HandedWork {
        #[schemars(length(min = 1, max = 512), regex(pattern = NON_BLANK))]
        attempt_id: String,
    },
    TaskUsage {
        #[schemars(length(min = 1, max = 4096), regex(pattern = NON_BLANK))]
        task_id: String,
    },
    TaskEvidence {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 1, max = 256))]
        task_ids: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(min = 1, max = 4096), regex(pattern = NON_BLANK))]
        after_task_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(range(min = 1, max = 256))]
        limit: Option<usize>,
    },
    Parallel {},
    /// 사람이 지금 답해야 하는 일이다. 스냅샷의 원본에서 계산한다.
    Attention {},
    /*
     * 판단 사건 기록이다 (plan 19 Q3-3). `after` 보다 뒤의 사건을 기록 순서대로 최대 `limit` 개 준다. 처음에는
     * `after` 를 비운다. 답의 `next_after` 를 다음 조회의 `after` 로 보낸다.
     */
    History {
        #[serde(default)]
        after: Option<i64>,
        #[serde(default)]
        limit: Option<u32>,
    },
    /*
     * 연산 하나의 상태와 그 연산의 기록이다 (plan 18 K4-4). `op_id` 는 명령의 답에 있는 `operation.op_id` 이다.
     * 상태는 기록에서 계산한다. 명령이 언제 끝나는지는 스펙의 그 명령의 `completion` 이 알린다.
     */
    Operation {
        op_id: i64,
    },
    /// 저장된 관찰 모드, 수집 상태와 바인딩이다. 저장 읽기 실패는 unavailable이다.
    IssueAutomation {},
    /// 현재 효과 정책, 합성 출처와 확인할 파일 위치다. 조회는 파일을 만들거나 작업을 시작하지 않는다.
    IssueAutomationPolicy {},
    /// 현재 장부 목록이다. 답의 opaque next_after만 다음 조회에 돌려준다.
    Issues {
        #[serde(default)]
        after: Option<String>,
        #[serde(default)]
        #[schemars(range(min = 1, max = 100))]
        limit: Option<u16>,
    },
    /// 대표 workspace의 전체 안정 좌표 한 건이다. 표시 번호나 URL은 받지 않는다.
    Issue {
        issue: crate::domain::kernel_event::IssueEventReference,
    },
}

/// 기록 조회의 한 쪽 기본 크기이다.
const DEFAULT_HISTORY_LIMIT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryRequest {
    pub query: KernelQuery,
}

impl KernelQuery {
    pub fn task_usage_id(&self) -> Result<Option<&str>, KernelProtocolError> {
        if let Self::TaskUsage { task_id } = self {
            crate::domain::planning::evidence::validate_evidence_identifier(task_id)
                .map_err(|_| KernelProtocolError::invalid_params("invalid task_usage identity"))?;
            return Ok(Some(task_id));
        }
        Ok(None)
    }

    pub fn handed_attempt_id(&self) -> Result<Option<&str>, KernelProtocolError> {
        match self {
            Self::HandedWork { attempt_id } => valid_attempt_id(attempt_id).map(Some),
            _ => Ok(None),
        }
    }

    pub fn task_result_id(&self) -> Result<Option<&str>, KernelProtocolError> {
        if let Self::TaskResult { task_id } = self {
            crate::domain::planning::evidence::validate_evidence_identifier(task_id)
                .map_err(|_| KernelProtocolError::invalid_params("invalid task_result identity"))?;
            return Ok(Some(task_id));
        }
        Ok(None)
    }

    pub fn task_evidence_request(
        &self,
    ) -> Result<
        Option<
            crate::application::port::inbound::task_evidence_query_port::TaskEvidenceSnapshotQuery,
        >,
        KernelProtocolError,
    > {
        match self {
            Self::TaskEvidence {
                task_ids,
                after_task_id,
                limit,
            } => {
                task_evidence::query_request(task_ids.as_deref(), after_task_id.as_deref(), *limit)
                    .map(Some)
            }
            _ => Ok(None),
        }
    }

    /// 기록 조회이면 읽을 cursor 와 개수이다. 기록은 스냅샷이 아니라 커널의 사건 기록에서 읽는다.
    pub fn history_range(&self) -> Option<(i64, usize)> {
        match self {
            Self::History { after, limit } => Some((
                after.unwrap_or(0),
                limit.map_or(DEFAULT_HISTORY_LIMIT, |limit| limit as usize),
            )),
            _ => None,
        }
    }

    /// 연산 조회이면 그 연산 id 이다. 연산도 스냅샷이 아니라 커널의 사건 기록에서 읽는다.
    pub fn operation_id(&self) -> Option<i64> {
        match self {
            Self::Operation { op_id } => Some(*op_id),
            _ => None,
        }
    }

    /// 조회의 답은 같은 이름의 이벤트와 같은 모양이다. 클라이언트는 둘을 같은 코드로 그린다. 기록 조회와 연산
    /// 조회는 호출자가 기록에서 읽은 값(`history`, `operation`)을 그대로 담는다.
    pub fn answer(
        self,
        snapshot: &AppSnapshot,
        threads: &[ThreadActivitySummary],
        parallel: ParallelSource<'_>,
        history: Option<KernelEventPage>,
        operation: Option<OperationStatus>,
    ) -> KernelQueryAnswer {
        match self {
            Self::Sessions {} => {
                KernelQueryAnswer::Sessions(SessionsState::from_core(&snapshot.session_catalog))
            }
            Self::AutoFollow {} => KernelQueryAnswer::AutoFollow(AutoFollowSettings::from_core(
                &snapshot.conversation_runtime,
            )),
            Self::ThreadActivity {} => KernelQueryAnswer::ThreadActivity {
                threads: threads.iter().map(ThreadActivity::from_core).collect(),
            },
            Self::Planning {} => KernelQueryAnswer::Planning(PlanningState::from_core(
                &snapshot.planning_parallel.planning_runtime,
            )),
            Self::ListTasks {} => KernelQueryAnswer::ListTasks(PlanningTaskList::unavailable()),
            Self::TaskResult { task_id } => KernelQueryAnswer::TaskResult(Box::new(
                TaskResultState::unavailable(task_id.clone()),
            )),
            Self::HandedWork { attempt_id } => KernelQueryAnswer::HandedWork {
                attempt_id,
                work: None,
            },
            Self::TaskUsage { task_id } => {
                KernelQueryAnswer::TaskUsage(TaskUsageState::unavailable(task_id))
            }
            Self::TaskEvidence { .. } => {
                KernelQueryAnswer::TaskEvidence(TaskEvidenceState::unavailable())
            }
            Self::Parallel {} => KernelQueryAnswer::Parallel(ParallelState::from_core(parallel)),
            Self::Attention {} => KernelQueryAnswer::Attention {
                items: snapshot_attention(
                    &snapshot.planning_parallel.planning_runtime,
                    threads,
                    parallel
                        .supervisor
                        .and_then(|supervisor| supervisor.pr_validation.as_ref()),
                ),
            },
            Self::History { after, .. } => {
                KernelQueryAnswer::History(history.unwrap_or_else(|| KernelEventPage {
                    records: Vec::new(),
                    next_after: after.unwrap_or(0),
                    recorder: None,
                    stream: None,
                }))
            }
            Self::Operation { op_id } => {
                KernelQueryAnswer::Operation(operation.unwrap_or(OperationStatus {
                    op_id,
                    state: OperationState::Unknown,
                    records: Vec::new(),
                }))
            }
            // 이 값은 snapshot에 없다. 실제 저장 조회는 호스트/명령 전용 입구가 먼저 처리한다.
            Self::IssueAutomation {} => {
                KernelQueryAnswer::IssueAutomation(IssueAutomationState::unavailable())
            }
            Self::IssueAutomationPolicy {} => {
                KernelQueryAnswer::IssueAutomationPolicy(IssueAutomationPolicyState::unavailable())
            }
            Self::Issues { .. } => KernelQueryAnswer::Issues(IssuesState::unavailable()),
            Self::Issue { .. } => KernelQueryAnswer::Issue(IssueState::unavailable()),
            Self::Delegations { .. } => KernelQueryAnswer::Delegations {
                delegations: Vec::new(),
            },
            Self::Delegation { .. } => KernelQueryAnswer::Delegation { delegation: None },
            Self::DelegationResult { .. } => KernelQueryAnswer::DelegationResult { text: None },
            Self::DelegationMyTurn {} => KernelQueryAnswer::DelegationMyTurn { items: Vec::new() },
            Self::FeatureBindings {} => KernelQueryAnswer::FeatureBindings {
                repository: None,
                pr_review: Default::default(),
            },
            Self::PrReviewResult { number } => KernelQueryAnswer::PrReviewResult {
                number,
                review: None,
            },
            Self::DelegationBackends {} => KernelQueryAnswer::DelegationBackends {
                chatgpt_chat: crate::domain::delegation::ChatBackendStatus::unavailable(
                    "gateway_unavailable",
                ),
                codex_thread: crate::domain::delegation::CodexBackendStatus::gateway_unavailable(),
                dot_room: None,
            },
            Self::DotBackend {} => KernelQueryAnswer::DotBackend { dot_room: None },
        }
    }
}

spec_names! {
    /// 조회의 종류이다.
    pub(crate) enum KernelQueryKind {
        Delegations => "delegations", "List the 100 newest delegation jobs, optionally of one Codex thread, of one backend kind, or created before a time.";
        Delegation => "delegation", "Read one text-only delegation by ID.";
        DelegationResult => "delegation_result", "Read the stored text result for a delegation.";
        DelegationBackends => "delegation_backends", "Check the live Desktop chat backend.";
        DotBackend => "dot_backend", "Check only the dot message room backend of the attached repository. It does not start Codex.";
        DelegationMyTurn => "delegation_my_turn", "List delegations that require human attention.";
        FeatureBindings => "feature_bindings", "Read the attached repository's stored PR review mode.";
        PrReviewResult => "pr_review_result", "Read the latest stored review for a pull request in the attached repository.";
        Sessions => "sessions",
            "The session list of the workspace and its load state.";
        AutoFollow => "auto_follow",
            "The automatic follow-up settings. They are the same for every thread.";
        ThreadActivity => "thread_activity",
            "The threads that still have work: a running turn, a pending approval, or automatic follow-up.";
        Planning => "planning",
            "The planning queue and the first bounded page of current task evidence when available. Follow task_evidence.next_task_id with the task_evidence query to read later tasks.";
        ListTasks => "list_tasks",
            "Read all persisted tasks, including completed and cancelled tasks, with their editable fields and the planning revision from the same authority snapshot. This reuses the planning-tool list_tasks read and never starts work.";
        TaskResult => "task_result",
            "Read one exact persisted task ID with stored execution, delivery, host evidence and immutable work-order/PR lineage. Completed and cancelled tasks remain queryable after delivery-queue pruning. Missing or unavailable lineage is explicit; the query never starts work or infers external issue closure.";
        HandedWork => "handed_work",
            "What became of one attempt that hand_over_work sent: not_known, waiting, running, pull with the number and the head commit, or failed with a reason. It is read from stored records, so a restart does not change it. A missing work means that the records cannot be read; it does not mean not_known.";
        TaskUsage => "task_usage",
            "Read one task's observed token lower bound, exact operation/thread links and unobserved executions. Repeated cumulative snapshots are deduplicated. Missing usage is null; old unlinked delegations are repository-scoped gaps, not zero-cost task executions. This is not billing or a complete cost estimate.";
        TaskEvidence => "task_evidence",
            "Read current task acceptance scopes and host-observed evidence without creating attempts or artifacts. Choose explicit task_ids or after_task_id, never both. The default and maximum limit are 256; truncated and next_task_id describe later tasks. Unavailable source observations do not become Pass or Pending.";
        Parallel => "parallel",
            "The parallel mode state: pool, agents, merge queue, and pull request validation.";
        Attention => "attention",
            "Current unresolved demands from kernel activity, planning, PR validation, open decisions, terminal kernel turns and typed delivery evidence waits. Each item identifies a subject and source revision and gives a summary and next steps. Only a change to the underlying authority resolves a demand; reading, pinning or snoozing it does not change this list. Personal display preferences are not kernel execution controls.";
        History => "history",
            "A page of the decision log after a cursor. Send the answer's `next_after` as the next `after`. `recorder.degraded` means the kernel lost records and recovery is incomplete.";
        Operation => "operation",
            "The state of one operation and its records. `op_id` comes from the `operation` of a command answer.";
        IssueAutomation => "issue_automation",
            "The stored off/observe mode, binding, catalog revision and polling status. An unavailable store is explicit; an empty list is not substituted.";
        IssueAutomationPolicy => "issue_automation_policy",
            "The effective issue automation policy, authoritative merge provenance and known policy files in the representative workspace. Invalid policy is explicit and no file, work or execution grant is created.";
        Issues => "issues",
            "A page of the local issue ledger. The default limit is 50 and the maximum is 100. Return the opaque next_after as after; it is bound to the workspace and is separate from source-discovery cursors. Only a current shared observation contains disclosed title/body. Triage and groups are server projections; report counts cover the complete query scope, not just this page.";
        Issue => "issue",
            "One local issue selected by its full stable reference in the attached representative workspace. Ready, not_found and unavailable are distinct. The result contains only current disclosed content, stored assessment and global observation report; it never creates work.";
    }
}

/*
 * 조회의 답이다 (plan 18 K4-1). 이벤트 enum 에서 나눴다. 조회마다 답의 모양이 하나라서 스펙이 조회의 출력 스키마를
 * 이 타입에서 얻는다. 전송 모양은 이전과 같다: 같은 이름의 이벤트와 같고, `history` 는 조회에만 있다.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KernelQueryAnswer {
    Delegations {
        delegations: Vec<crate::domain::delegation::Delegation>,
    },
    Delegation {
        delegation: Option<crate::domain::delegation::Delegation>,
    },
    DelegationResult {
        text: Option<String>,
    },
    DelegationBackends {
        chatgpt_chat: crate::domain::delegation::ChatBackendStatus,
        #[serde(default = "crate::domain::delegation::CodexBackendStatus::gateway_unavailable")]
        codex_thread: crate::domain::delegation::CodexBackendStatus,
        /// The dot message room backend (plan 43). Absent while the dots cloud is off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dot_room: Option<crate::domain::delegation::DotBackendStatus>,
    },
    /// The dot row of a conversation (plan 43). Absent while the dots client is off or this repository's route has no dot.
    DotBackend {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dot_room: Option<crate::domain::delegation::DotBackendStatus>,
    },
    DelegationMyTurn {
        items: Vec<crate::domain::delegation::MyTurn>,
    },
    FeatureBindings {
        repository: Option<String>,
        pr_review: crate::domain::pr_review::ReviewMode,
    },
    PrReviewResult {
        number: u64,
        review: Option<crate::domain::pr_review::StoredPrReview>,
    },
    Sessions(SessionsState),
    AutoFollow(AutoFollowSettings),
    ThreadActivity {
        threads: Vec<ThreadActivity>,
    },
    Planning(PlanningState),
    ListTasks(PlanningTaskList),
    TaskResult(Box<TaskResultState>),
    HandedWork {
        attempt_id: String,
        /// Missing when the records cannot be read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        work: Option<HandedWorkState>,
    },
    TaskUsage(TaskUsageState),
    TaskEvidence(TaskEvidenceState),
    Parallel(ParallelState),
    Attention {
        items: Vec<AttentionItem>,
    },
    /// 사건 하나는 `sequence`, `recorded_at`, `event` 이고 `event.kind` 가 종류이다 (`turn_started` 등).
    History(KernelEventPage),
    /// 연산 하나의 상태와 그 연산의 기록이다 (plan 18 K4-4).
    Operation(OperationStatus),
    IssueAutomation(IssueAutomationState),
    IssueAutomationPolicy(IssueAutomationPolicyState),
    Issues(IssuesState),
    Issue(IssueState),
}

// event -------------------------------------------------------------------------------------------

/*
 * v0 이벤트는 굵은 단위이다 (plan 18 §5.5). 클라이언트가 지금 상태를 다시 그릴 수 있는 값을 통째로 보낸다.
 * 증분 스트림은 보내지 않는다. 같은 모양을 조회 결과로도 쓴다.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KernelEvent {
    Sessions(SessionsState),
    AutoFollow(AutoFollowSettings),
    ThreadActivity {
        threads: Vec<ThreadActivity>,
    },
    /// `submit_prompt` 의 진행이다. 턴이 시작되면 `thread_activity` 에도 나타난다.
    PromptSubmission(PromptSubmissionState),
    /// planning 큐가 바뀌었다 (K3-6).
    Planning(PlanningState),
    /// 병렬 작업 상태가 바뀌었다 (K3-6). 클라이언트가 붙어 있는 동안 커널이 감독 스냅샷을 주기적으로 새로 고친다.
    Parallel(ParallelState),
    /// 이 클라이언트에게 보낼 이벤트가 넘쳐 버렸다. 클라이언트는 조회로 다시 맞춘다.
    Resync,
    /*
     * 커널이 판단 사건 하나를 기록했다 (plan 19 Q3-3b). `sequence` 는 기록과 같으므로 `history` 의 cursor 로 쓴다.
     * `resync` 를 받으면 마지막으로 받은 `sequence` 를 `after` 로 `history` 를 읽어 빠진 사건을 채운다. 붙은 뒤
     * `history` 와 겹칠 수 있으므로 클라이언트는 `sequence` 로 겹침을 지운다.
     */
    Recorded(RecordedKernelEvent),
    /// 이슈 수집 상태가 바뀌었다. revision에 맞는 목록은 issues 조회로 다시 읽는다.
    Issues(IssueAutomationState),
    /// 결정 요청이나 해소가 같은 catalog 판에 저장되었다. 질문과 메모는 보내지 않는다.
    IssueDecision(IssueDecisionChangedState),
    /// 위임이 생기거나 상태가 바뀌었다 (plan 45 §5.7). 클라이언트는 `delegations` 를 다시 읽는다. 일의 값은 보내지 않는다.
    Delegations {
        revision: i64,
    },
}

/// `akra/kernel/event` 알림의 params 이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventNotification {
    pub event: KernelEvent,
}

spec_names! {
    /// 이벤트의 종류이다.
    pub(crate) enum KernelEventKind {
        Sessions => "sessions",
            "The session list or its load state changed.";
        AutoFollow => "auto_follow",
            "The automatic follow-up settings changed.";
        ThreadActivity => "thread_activity",
            "The set of threads with work changed. The event carries every such thread.";
        PromptSubmission => "prompt_submission",
            "Progress of a `submit_prompt` command: preparing, submitted, queued, rejected, or failed.";
        Planning => "planning",
            "The planning queue changed.";
        Parallel => "parallel",
            "The parallel mode state changed.";
        Resync => "resync",
            "Events for this client were dropped. Read the current values with queries and `history` after the last sequence seen.";
        Recorded => "recorded",
            "The kernel wrote one decision record. `sequence` is the cursor for `history`.";
        Issues => "issues",
            "The issue collection state or revision changed. Read issue_automation and issues to recover the local projection after an event gap.";
        IssueDecision => "issue_decision",
            "A decision request was created or resolved in the issue ledger. The event carries committed metadata only; read issue for current open requests.";
        Delegations => "delegations",
            "A delegation job was created or changed state, from any sender (Desktop, CLI, or a Codex turn). Read the delegations query again; the event carries only the ledger revision.";
    }
}

impl KernelEvent {
    /// 프로토콜로 내보낼 core 이벤트만 바꾼다. 나머지는 v0 에서 보내지 않는다.
    pub fn from_core(event: &AppEvent) -> Option<Self> {
        match event {
            AppEvent::SessionCatalogChanged(snapshot) => {
                Some(Self::Sessions(SessionsState::from_core(snapshot)))
            }
            AppEvent::ConversationRuntimeAuthorityChanged(runtime) => {
                Some(Self::AutoFollow(AutoFollowSettings::from_core(runtime)))
            }
            AppEvent::ThreadActivityChanged(threads) => Some(Self::ThreadActivity {
                threads: threads.iter().map(ThreadActivity::from_core).collect(),
            }),
            AppEvent::ThreadPromptAdmissionResolved {
                thread_id,
                admission,
            } => Some(Self::PromptSubmission(PromptSubmissionState::admitted(
                thread_id, admission,
            ))),
            AppEvent::ThreadPromptSubmitted { thread_id, outcome } => Some(Self::PromptSubmission(
                PromptSubmissionState::from_outcome(thread_id, outcome),
            )),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionsState {
    pub status: SessionsStatus,
    pub sessions: Vec<SessionEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionsStatus {
    Idle,
    Loading,
    Ready,
    Unavailable,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionEntry {
    pub thread_id: String,
    pub title: String,
    pub workspace: String,
    pub updated_at_epoch: i64,
}

impl SessionsState {
    pub fn from_core(snapshot: &SessionCatalogSnapshot) -> Self {
        let (status, sessions, message) = match snapshot {
            SessionCatalogSnapshot::Idle => (SessionsStatus::Idle, Vec::new(), None),
            SessionCatalogSnapshot::Loading => (SessionsStatus::Loading, Vec::new(), None),
            SessionCatalogSnapshot::Failed { message } => {
                (SessionsStatus::Failed, Vec::new(), Some(message.clone()))
            }
            SessionCatalogSnapshot::Ready(ready) => match ready.catalog.as_ref() {
                SessionCatalog::Ready {
                    recent_sessions, ..
                } => (
                    SessionsStatus::Ready,
                    recent_sessions
                        .items
                        .iter()
                        .map(|session| SessionEntry {
                            thread_id: session.id.clone(),
                            title: session.title(),
                            workspace: session.cwd.clone(),
                            updated_at_epoch: session.updated_at_epoch,
                        })
                        .collect(),
                    None,
                ),
                SessionCatalog::Unsupported(_) | SessionCatalog::Partial(_) => {
                    (SessionsStatus::Unavailable, Vec::new(), None)
                }
            },
        };
        Self {
            status,
            sessions,
            message,
        }
    }
}

/*
 * 자동 후속 설정이다. 설정은 모든 thread 에 같이 걸린다. thread 별 진행(자동 후속이 도는지, 턴, 승인)은
 * `thread_activity` 가 알린다. 보는 대화의 턴 상태는 TUI 화면용이라 v0 에서 보내지 않는다 (K3 §3.2).
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AutoFollowSettings {
    pub max_turns: usize,
    pub paused: bool,
}

impl AutoFollowSettings {
    pub fn from_core(runtime: &ConversationRuntimeSnapshot) -> Self {
        Self {
            max_turns: runtime.auto_follow.max_auto_turns,
            paused: runtime.auto_follow.continuation_paused,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ThreadActivity {
    pub thread_id: String,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalRequest>,
    pub auto_follow_active: bool,
}

/// 결정을 기다리는 승인 요청이다. `decide_approval` 에 두 id 를 그대로 보낸다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApprovalRequest {
    pub approval_id: String,
    pub server_request_id: String,
    pub summary: String,
    pub details: Vec<String>,
}

impl ThreadActivity {
    pub fn from_core(activity: &ThreadActivitySummary) -> Self {
        Self {
            thread_id: activity.thread_id.clone(),
            running: activity.running,
            active_turn_id: activity.active_turn_id.clone(),
            approval: activity.approval.as_ref().map(|request| ApprovalRequest {
                approval_id: request.approval_id.clone(),
                server_request_id: request.server_request_id.clone(),
                summary: request.summary.clone(),
                details: request.details.clone(),
            }),
            auto_follow_active: activity.auto_follow_active,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptSubmissionState {
    pub thread_id: String,
    pub status: PromptSubmissionStatus,
    /// `rejected`, `queued`, `failed`, `dropped` 의 이유 코드이다. 뜻은 스펙의 `reasons` 에 있다 (plan 18 K4-3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ReasonCode>,
    /// 그 이유 뒤의 다음 행동이다. 스펙의 그 이유의 `next` 와 같다. 이유가 없으면 비어 있고 보내지 않는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next: Vec<NextStep>,
    /// 준비가 큐에 만들거나 고친 planning 작업이다. 이 값이 있으면 같은 프롬프트를 다시 보내지 않는다. 다시 보내면
    /// 작업이 하나 더 생긴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// 사람이 읽는 설명이다. 판단에는 `reason` 을 쓴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PromptSubmissionStatus {
    /// 받아들였고 준비 중이다.
    Preparing,
    /// 준비가 끝나고 턴을 제출했다.
    Submitted,
    /// 준비가 만든 작업이 큐에 남았고 턴은 시작하지 않았다. 이유는 `reason`, 작업은 `task_id` 이다.
    Queued,
    /// 받아들이지 않았다. 이유는 `reason` 이다. planning 작업은 만들어지지 않았다.
    Rejected,
    /// 준비가 턴을 만들지 못했다. planning 작업은 만들어지지 않았다.
    Failed,
    /// 커널이 큐에 남긴 프롬프트를 내지 않고 끝냈다 (plan 18 K4-3). 이유는 `reason`, 작업은 `task_id` 이다.
    Dropped,
}

impl PromptSubmissionState {
    fn admitted(thread_id: &str, admission: &ThreadPromptAdmission) -> Self {
        if matches!(admission, ThreadPromptAdmission::AcceptedDirect) {
            return Self::progress(thread_id, PromptSubmissionStatus::Submitted);
        }
        let Some(reason) = admission.rejection() else {
            return Self::progress(thread_id, PromptSubmissionStatus::Preparing);
        };
        Self::stopped(thread_id, PromptSubmissionStatus::Rejected, reason, None)
    }

    fn from_outcome(thread_id: &str, outcome: &ThreadPromptOutcome) -> Self {
        match outcome {
            ThreadPromptOutcome::Submitted { admission, task_id } => {
                let reason = match admission {
                    TurnSubmissionAdmission::Accepted { .. } => {
                        return Self {
                            task_id: Some(task_id.clone()),
                            ..Self::progress(thread_id, PromptSubmissionStatus::Submitted)
                        };
                    }
                    TurnSubmissionAdmission::RejectedActive { .. } => {
                        ReasonCode::TurnStartedDuringPreparation
                    }
                    TurnSubmissionAdmission::RejectedStopPending { .. } => ReasonCode::StopPending,
                    TurnSubmissionAdmission::RejectedUnavailable => ReasonCode::Unavailable,
                };
                Self::stopped(
                    thread_id,
                    PromptSubmissionStatus::Queued,
                    reason,
                    Some(task_id.clone()),
                )
            }
            ThreadPromptOutcome::ParallelModeStarted { task_id } => Self::stopped(
                thread_id,
                PromptSubmissionStatus::Queued,
                ReasonCode::ParallelModeStarted,
                Some(task_id.clone()),
            ),
            ThreadPromptOutcome::PreparationFailed(failure) => {
                let (reason, detail) = match failure {
                    ThreadPromptPreparationFailure::TextMismatch => {
                        (ReasonCode::TextMismatch, None)
                    }
                    ThreadPromptPreparationFailure::BootstrapReviewRequired { draft_name } => (
                        ReasonCode::BootstrapReviewRequired,
                        Some(format!(
                            "planning bootstrap needs review / draft: {draft_name}"
                        )),
                    ),
                    ThreadPromptPreparationFailure::PlanningRefused { reason } => {
                        (ReasonCode::PlanningRefused, Some(reason.clone()))
                    }
                };
                // 이 두 이유는 설명 대신 초안 이름이나 원인을 싣는다. 사람이 그것을 보고 정한다.
                Self::stopped(thread_id, PromptSubmissionStatus::Failed, reason, None)
                    .with_detail(detail)
            }
            ThreadPromptOutcome::QueuedTaskFinished { task_id } => Self::stopped(
                thread_id,
                PromptSubmissionStatus::Dropped,
                ReasonCode::TaskFinished,
                Some(task_id.clone()),
            ),
            ThreadPromptOutcome::QueuedRejectedAgain { task_id } => Self::stopped(
                thread_id,
                PromptSubmissionStatus::Dropped,
                ReasonCode::RejectedAgain,
                Some(task_id.clone()),
            ),
        }
    }

    fn progress(thread_id: &str, status: PromptSubmissionStatus) -> Self {
        Self {
            thread_id: thread_id.to_string(),
            status,
            reason: None,
            next: Vec::new(),
            task_id: None,
            message: None,
        }
    }

    /// 이유의 설명 대신 그 일의 내용(초안 이름, 원인)을 싣는다. 내용이 없으면 그대로이다.
    fn with_detail(self, detail: Option<String>) -> Self {
        Self {
            message: detail.or(self.message),
            ..self
        }
    }

    /// 이유가 있는 상태이다. 설명과 다음 행동은 이유의 표에서 온다.
    fn stopped(
        thread_id: &str,
        status: PromptSubmissionStatus,
        reason: ReasonCode,
        task_id: Option<String>,
    ) -> Self {
        Self {
            thread_id: thread_id.to_string(),
            status,
            reason: Some(reason),
            next: reason_next(reason),
            task_id,
            message: Some(reason.summary().to_string()),
        }
    }
}

// planning ----------------------------------------------------------------------------------------

/*
 * planning 큐이다 (K3-6). 커널 작업 공간(저장소의 대표 checkout)의 planning 투영을 보낸다. 커널이 아직 읽지 않았으면
 * `uninitialized` 이다. 커널은 켜질 때 한 번 읽고, 그 뒤에는 `refresh_planning` 을 받으면 읽는다.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanningState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_evidence: Option<TaskEvidenceState>,
    pub status: PlanningStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_summary: Option<String>,
    /// `invalid` 의 원인이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    /// planning 이 자동 후속을 멈춘 이유이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_follow_pause_reason: Option<String>,
    /// 다음에 실행할 작업이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_task: Option<PlanningTask>,
    pub active_tasks: Vec<PlanningTask>,
    /// 아직 받아들이지 않은 후속 제안이다.
    pub proposed_tasks: Vec<PlanningTask>,
    pub skipped_tasks: Vec<SkippedPlanningTask>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanningStatus {
    /// planning 이 없거나 커널이 아직 읽지 않았다.
    Uninitialized,
    Invalid,
    ReadyWithoutTask,
    ReadyWithTask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanningTask {
    pub rank: usize,
    pub task_id: String,
    pub direction_title: String,
    pub title: String,
    pub status: PlanningTaskStatus,
    pub priority: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkippedPlanningTask {
    pub task_id: String,
    pub title: String,
    pub status: PlanningTaskStatus,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanningTaskStatus {
    Ready,
    Blocked,
    InProgress,
    Done,
    Cancelled,
    AwaitingUser,
    Proposed,
}

impl PlanningTaskStatus {
    fn into_core(self) -> TaskStatus {
        match self {
            Self::Ready => TaskStatus::Ready,
            Self::Blocked => TaskStatus::Blocked,
            Self::InProgress => TaskStatus::InProgress,
            Self::Done => TaskStatus::Done,
            Self::Cancelled => TaskStatus::Cancelled,
            Self::AwaitingUser => TaskStatus::AwaitingUser,
            Self::Proposed => TaskStatus::Proposed,
        }
    }

    fn from_core(status: TaskStatus) -> Self {
        match status {
            TaskStatus::Ready => Self::Ready,
            TaskStatus::Blocked => Self::Blocked,
            TaskStatus::InProgress => Self::InProgress,
            TaskStatus::Done => Self::Done,
            TaskStatus::Cancelled => Self::Cancelled,
            TaskStatus::AwaitingUser => Self::AwaitingUser,
            TaskStatus::Proposed => Self::Proposed,
        }
    }
}

impl PlanningTask {
    fn from_core(task: &PriorityQueueTask) -> Self {
        Self {
            rank: task.rank,
            task_id: task.task_id.clone(),
            direction_title: task.direction_title.clone(),
            title: task.task_title.clone(),
            status: PlanningTaskStatus::from_core(task.status),
            priority: task.combined_priority,
        }
    }
}

impl PlanningState {
    pub fn with_task_evidence(mut self, evidence: TaskEvidenceState) -> Self {
        self.task_evidence = Some(evidence);
        self
    }

    pub fn from_core(projection: &RuntimeProjection) -> Self {
        let queue = projection.queue_projection();
        let tasks = |pick: fn(
            &crate::domain::planning::PriorityQueueProjection,
        ) -> &Vec<PriorityQueueTask>| {
            queue
                .map(|queue| pick(queue).iter().map(PlanningTask::from_core).collect())
                .unwrap_or_default()
        };
        Self {
            task_evidence: None,
            status: match projection.workspace_status() {
                RuntimeWorkspaceStatus::Uninitialized => PlanningStatus::Uninitialized,
                RuntimeWorkspaceStatus::Invalid => PlanningStatus::Invalid,
                RuntimeWorkspaceStatus::ReadyNoTask => PlanningStatus::ReadyWithoutTask,
                RuntimeWorkspaceStatus::ReadyWithTask => PlanningStatus::ReadyWithTask,
            },
            revision: projection.planning_revision(),
            queue_summary: projection.queue_summary().map(str::to_string),
            failure_reason: projection.failure_reason().map(str::to_string),
            auto_follow_pause_reason: projection.auto_follow_pause_reason().map(str::to_string),
            next_task: queue
                .and_then(|queue| queue.next_task.as_ref())
                .or(projection.queue_head())
                .map(PlanningTask::from_core),
            active_tasks: tasks(|queue| &queue.active_tasks),
            proposed_tasks: tasks(|queue| &queue.proposed_tasks),
            skipped_tasks: queue
                .map(|queue| {
                    queue
                        .skipped_tasks
                        .iter()
                        .map(|task| SkippedPlanningTask {
                            task_id: task.task_id.clone(),
                            title: task.task_title.clone(),
                            status: PlanningTaskStatus::from_core(task.status),
                            reason: task.reason.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

// parallel ----------------------------------------------------------------------------------------

/// 커널 호스트가 모은 병렬 작업 상태이다. 호스트 타입을 모르게 하려고 값만 빌린다.
#[derive(Debug, Clone, Copy)]
pub struct ParallelSource<'a> {
    pub enabled: bool,
    pub supervisor: Option<&'a ParallelModeSupervisorSnapshot>,
    pub status: Option<&'a str>,
}

/*
 * 병렬 작업 상태이다 (K3-6). 감독 스냅샷은 TUI 의 병렬 화면과 같은 값이다. 상태 값(`state`, `phase`)은 정해진
 * 값이다 (K4-2). 전송되는 글자는 이전과 같다: TUI 의 표시 이름을 snake_case 로 쓴 것이다.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParallelState {
    pub enabled: bool,
    /// 병렬 제어부가 마지막으로 알린 상태 문구이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// 커널이 아직 감독 스냅샷을 읽지 않았으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supervisor: Option<ParallelSupervisor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParallelSupervisor {
    pub state: ParallelSupervisorState,
    pub pool: ParallelPool,
    pub agents: Vec<ParallelAgent>,
    /// 병합 큐의 머리 요약이다.
    pub merge_head: String,
    pub merge_queue: Vec<ParallelMergeItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_validation: Option<ParallelPrValidation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParallelSupervisorState {
    Prepare,
    Supervise,
    Recover,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParallelPool {
    pub configured: usize,
    pub idle: usize,
    pub leased: usize,
    pub running: usize,
    pub awaiting_cleanup: usize,
    pub blocked: usize,
    pub missing: usize,
    pub unavailable: usize,
    pub exhausted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParallelAgent {
    pub agent_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// 이 에이전트가 맡은 planning 작업이다. 커널이 lease 의 신원을 모르면 없다. 제목으로 짐작하지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub task_title: String,
    pub slot_id: String,
    pub branch: String,
    pub state: ParallelAgentState,
    pub duration: String,
    pub summary: String,
}

/// 에이전트의 상태이다 (plan 18 K4-2). domain 의 roster 상태와 같은 이름이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParallelAgentState {
    Starting,
    Running,
    CleanupPending,
    ReportedComplete,
    LedgerRefreshing,
    CommitReady,
    MergeQueued,
    Pushing,
    PrPending,
    MergePending,
    Integrating,
    OfficialRefreshRecoveryNeeded,
    Failed,
    // roster 가 만든 상태가 아니다. 커널이 만든 행에는 나오지 않는다. 문서 주석으로 쓰지 않는다: 문서 주석이 있는
    // variant 는 스키마에서 따로 나뉘어, 값의 목록이 하나의 `enum` 으로 나오지 않는다.
    Unknown,
}

impl ParallelAgentState {
    fn from_core(state: Option<ParallelModeAgentRosterState>) -> Self {
        use ParallelModeAgentRosterState as Roster;
        match state {
            None => Self::Unknown,
            Some(Roster::Starting) => Self::Starting,
            Some(Roster::Running) => Self::Running,
            Some(Roster::CleanupPending) => Self::CleanupPending,
            Some(Roster::ReportedComplete) => Self::ReportedComplete,
            Some(Roster::LedgerRefreshing) => Self::LedgerRefreshing,
            Some(Roster::CommitReady) => Self::CommitReady,
            Some(Roster::MergeQueued) => Self::MergeQueued,
            Some(Roster::Pushing) => Self::Pushing,
            Some(Roster::PrPending) => Self::PrPending,
            Some(Roster::MergePending) => Self::MergePending,
            Some(Roster::Integrating) => Self::Integrating,
            Some(Roster::OfficialRefreshRecoveryNeeded) => Self::OfficialRefreshRecoveryNeeded,
            Some(Roster::Failed) => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParallelMergeItem {
    pub task_title: String,
    pub state: ParallelMergeState,
    pub branch: String,
    pub commit: String,
}

/// 병합 큐 항목의 상태이다 (plan 18 K4-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParallelMergeState {
    Idle,
    Queued,
    Pushing,
    PrPending,
    MergePending,
    Integrating,
    Cleaning,
    Done,
    Blocked,
    Failed,
}

impl ParallelMergeState {
    fn from_core(state: ParallelModeQueueItemState) -> Self {
        match state {
            ParallelModeQueueItemState::Idle => Self::Idle,
            ParallelModeQueueItemState::Queued => Self::Queued,
            ParallelModeQueueItemState::Pushing => Self::Pushing,
            ParallelModeQueueItemState::PrPending => Self::PrPending,
            ParallelModeQueueItemState::MergePending => Self::MergePending,
            ParallelModeQueueItemState::Integrating => Self::Integrating,
            ParallelModeQueueItemState::Cleaning => Self::Cleaning,
            ParallelModeQueueItemState::Done => Self::Done,
            ParallelModeQueueItemState::Blocked => Self::Blocked,
            ParallelModeQueueItemState::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParallelPrValidation {
    pub pull_request_number: u64,
    pub url: String,
    pub state: ParallelPrValidationState,
    pub phase: ParallelPrValidationPhase,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<String>,
}

/// PR 검증이 사람에게 요구하는 것으로 본 상태이다 (plan 18 K4-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParallelPrValidationState {
    Pending,
    Blocking,
    Remediation,
    Terminal,
    Blocked,
    Failed,
}

impl ParallelPrValidationState {
    fn from_core(state: PrValidationOperatorState) -> Self {
        match state {
            PrValidationOperatorState::Pending => Self::Pending,
            PrValidationOperatorState::Blocking => Self::Blocking,
            PrValidationOperatorState::Remediation => Self::Remediation,
            PrValidationOperatorState::Terminal => Self::Terminal,
            PrValidationOperatorState::Blocked => Self::Blocked,
            PrValidationOperatorState::Failed => Self::Failed,
        }
    }
}

/// PR 검증의 단계이다 (plan 18 K4-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParallelPrValidationPhase {
    Registered,
    PreMergeObservation,
    RemediationQueued,
    RemediationRunning,
    PostMergeObservation,
    Settled,
    Blocked,
    Failed,
}

impl ParallelPrValidationPhase {
    fn from_core(phase: PrValidationPhase) -> Self {
        match phase {
            PrValidationPhase::Registered => Self::Registered,
            PrValidationPhase::PreMergeObservation => Self::PreMergeObservation,
            PrValidationPhase::RemediationQueued => Self::RemediationQueued,
            PrValidationPhase::RemediationRunning => Self::RemediationRunning,
            PrValidationPhase::PostMergeObservation => Self::PostMergeObservation,
            PrValidationPhase::Settled => Self::Settled,
            PrValidationPhase::Blocked => Self::Blocked,
            PrValidationPhase::Failed => Self::Failed,
        }
    }
}

impl ParallelState {
    pub fn from_core(source: ParallelSource<'_>) -> Self {
        Self {
            enabled: source.enabled,
            status: source.status.map(str::to_string),
            supervisor: source.supervisor.map(ParallelSupervisor::from_core),
        }
    }
}

impl ParallelSupervisor {
    fn from_core(snapshot: &ParallelModeSupervisorSnapshot) -> Self {
        let pool = &snapshot.pool;
        Self {
            state: match snapshot.state {
                ParallelModeSupervisorState::Prepare => ParallelSupervisorState::Prepare,
                ParallelModeSupervisorState::Supervise => ParallelSupervisorState::Supervise,
                ParallelModeSupervisorState::Recover => ParallelSupervisorState::Recover,
            },
            pool: ParallelPool {
                configured: pool.configured_size,
                idle: pool.idle_slots,
                leased: pool.leased_slots,
                running: pool.running_slots,
                awaiting_cleanup: pool.awaiting_cleanup_slots,
                blocked: pool.blocked_slots,
                missing: pool.missing_slots,
                unavailable: pool.unavailable_slots,
                exhausted: pool.exhausted,
            },
            agents: snapshot
                .roster
                .entries
                .iter()
                .map(|entry| ParallelAgent {
                    agent_id: entry.agent_id.clone(),
                    thread_id: entry.thread_id.clone(),
                    task_id: entry
                        .lease_identity
                        .as_ref()
                        .map(|identity| identity.task_id.clone()),
                    task_title: entry.task_title.clone(),
                    slot_id: entry.slot_id.clone(),
                    branch: entry.branch_name.clone(),
                    state: ParallelAgentState::from_core(entry.state()),
                    duration: entry.duration_label.clone(),
                    summary: entry.latest_summary.clone(),
                })
                .collect(),
            merge_head: snapshot.distributor.head_summary.clone(),
            merge_queue: snapshot
                .distributor
                .queue_items
                .iter()
                .map(|item| ParallelMergeItem {
                    task_title: item.task_title.clone(),
                    state: ParallelMergeState::from_core(item.queue_state),
                    branch: item.branch_name.clone(),
                    commit: item.commit_short_sha.clone(),
                })
                .collect(),
            pr_validation: snapshot
                .pr_validation
                .as_ref()
                .map(|summary| ParallelPrValidation {
                    pull_request_number: summary.pull_request_number,
                    url: summary.canonical_pr_url.clone(),
                    state: ParallelPrValidationState::from_core(summary.state),
                    phase: ParallelPrValidationPhase::from_core(summary.phase),
                    reason: summary.reason.clone(),
                    blocker: summary.blocker.clone(),
                }),
            notice: snapshot.top_notice.clone(),
        }
    }
}
