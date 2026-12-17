//! 이유와 오류 뒤의 다음 행동이다 (plan 18 K4-3, 설계 `docs/plan/18-k4-command-spec.md` §3.2, §3.3).
//!
//! `next` 는 글이 아니라 데이터이다. 클라이언트가 차례대로 그대로 실행할 수 있는 단계만 둔다. 이유 코드는 domain 의
//! 표이고, 단계가 가리키는 조회와 이벤트의 이름은 이 adapter 의 표이므로 이 표는 adapter 에 둔다. 빠짐없는 `match`
//! 이므로 이유나 오류를 더하면 여기를 채울 때까지 컴파일되지 않는다.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{KernelErrorKind, KernelEventKind, KernelMethodKind, KernelQueryKind};
use crate::domain::kernel_spec::{KernelCommandKind, ReasonCode};

/// 이유가 `next` 로 기다리라고 할 때의 시간이다. 그 일의 끝을 알리는 이벤트가 없는 경우에만 쓴다.
const SHORT_WAIT_MILLISECONDS: u64 = 1_000;

/// 다음 행동의 한 단계이다. 목록의 차례대로 한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum NextStep {
    /// 그 이름의 이벤트가 다음에 올 때까지 기다린다. 조건은 없다. 온 뒤에 다음 단계를 한다.
    WaitFor { event: String },
    /// 그만큼 기다린다. 그 일의 끝을 알리는 이벤트가 없을 때 쓴다.
    Wait { milliseconds: u64 },
    /// 그 조회로 지금 값을 읽는다.
    Query { name: String },
    /// 그 명령을 보낸다.
    Command { name: String },
    /// 그 메서드를 보낸다 (예: `akra/kernel/attach`).
    Method { name: String },
    /// 같은 요청을 다시 보낸다. 명령이면 새 멱등 키로 보낸다.
    Resend,
    /// 사람이 정해야 한다.
    AskUser,
    /// 다시 하지 않는다.
    Stop,
}

impl NextStep {
    fn wait_for(event: KernelEventKind) -> Self {
        Self::WaitFor {
            event: event.name().to_string(),
        }
    }

    fn query(query: KernelQueryKind) -> Self {
        Self::Query {
            name: query.name().to_string(),
        }
    }

    fn command(command: KernelCommandKind) -> Self {
        Self::Command {
            name: command.name().to_string(),
        }
    }

    fn method(method: KernelMethodKind) -> Self {
        Self::Method {
            name: method.name().to_string(),
        }
    }

    fn short_wait() -> Self {
        Self::Wait {
            milliseconds: SHORT_WAIT_MILLISECONDS,
        }
    }
}

/// 그 이유 뒤의 다음 행동이다. 명령 답의 `rejection.next`, `prompt_submission` 의 `next`, 스펙의 `reasons[].next` 가
/// 모두 이 값이다.
pub fn reason_next(reason: ReasonCode) -> Vec<NextStep> {
    use NextStep as Step;
    match reason {
        // Gateway 를 시작하거나 커널을 쥔 쪽(TUI)을 닫는 일은 단계로 적을 수 없다. 사람이 정한다.
        ReasonCode::KernelUnreachable => vec![Step::AskUser],
        // 진행 중인 steer 의 끝을 알리는 이벤트는 없다.
        ReasonCode::SteerInFlight => vec![Step::short_wait(), Step::Resend],
        ReasonCode::NoMatchingTurn => vec![Step::query(KernelQueryKind::ThreadActivity)],
        // 다른 결정이 그 승인을 닫았을 수 있다. 같은 결정을 다시 보내지 않고 승인이 남았는지 본다.
        ReasonCode::DecisionInFlight => vec![
            Step::short_wait(),
            Step::query(KernelQueryKind::ThreadActivity),
        ],
        ReasonCode::NoMatchingApproval => vec![Step::query(KernelQueryKind::ThreadActivity)],
        ReasonCode::Busy => vec![
            Step::wait_for(KernelEventKind::ThreadActivity),
            Step::Resend,
        ],
        // 이 거절도 `prompt_submission` 이벤트를 낸다. 그 이벤트를 기다리면 자기 거절에서 바로 풀린다.
        ReasonCode::PreparationActive => vec![Step::short_wait(), Step::Resend],
        // 커널이 세션 목록을 읽은 뒤에 정했다. 같은 thread 를 다시 보내면 같은 결과이다 (#2804).
        ReasonCode::UnknownThread => vec![Step::AskUser],
        // app-server 의 목록 읽기가 실패했다. 곧 다시 보내면 다시 읽는다.
        ReasonCode::SessionListUnavailable => vec![Step::short_wait(), Step::Resend],
        // 다른 저장소의 커널로 보낼지는 사람이 정한다. 같은 커널에 다시 보내면 같은 거절이다.
        ReasonCode::ForeignWorkspace => vec![Step::AskUser],
        // 병렬 모드를 끄는 명령은 아직 프로토콜에 없다 (K4-9b). 끌지는 사람이 정한다.
        ReasonCode::ParallelMode => vec![Step::AskUser],
        ReasonCode::ParallelModeUnknown => vec![Step::short_wait(), Step::Resend],
        ReasonCode::ParallelModeStarted => vec![Step::Stop],
        // 커널이 쉴 때 한 번 다시 내고 그 결과를 `prompt_submission` 으로 알린다. 단계에는 조건이 없으므로 클라이언트가
        // 그 이벤트의 `task_id` 로 자기 프롬프트인지 가린다 (이유의 설명이 그것을 적는다).
        ReasonCode::TurnStartedDuringPreparation
        | ReasonCode::StopPending
        | ReasonCode::Unavailable => vec![Step::wait_for(KernelEventKind::PromptSubmission)],
        ReasonCode::Cancelled | ReasonCode::TextMismatch => vec![Step::Stop],
        ReasonCode::BootstrapReviewRequired | ReasonCode::PlanningRefused => vec![Step::AskUser],
        ReasonCode::TaskFinished | ReasonCode::RejectedAgain => vec![Step::Stop],
        // 바뀐 내용을 다시 읽는다. 같은 변경을 다시 보내도 되는지는 그 내용을 본 사람이 정한다.
        ReasonCode::PlanningRevisionStale => {
            vec![Step::query(KernelQueryKind::Planning), Step::AskUser]
        }
        // 다른 변경이나 병렬 작업이 끝나는 것을 알리는 이벤트는 없다.
        ReasonCode::PlanningLocked => vec![Step::short_wait(), Step::Resend],
        ReasonCode::NotYetObserved
        | ReasonCode::SourceUnavailable
        | ReasonCode::MetadataIncomplete
        | ReasonCode::BoardUnavailable
        | ReasonCode::DisclosurePolicyStale => {
            vec![Step::query(KernelQueryKind::Issues), Step::AskUser]
        }
        ReasonCode::SelectionNotMatched | ReasonCode::IssueClosed | ReasonCode::CloseDisabled => {
            vec![Step::Stop]
        }
        ReasonCode::ModeOff | ReasonCode::ObservationOnly => {
            vec![Step::query(KernelQueryKind::IssueAutomation), Step::AskUser]
        }
        ReasonCode::UntrustedActor
        | ReasonCode::HumanSelectionRequired
        | ReasonCode::AutoRepositoryRestricted
        | ReasonCode::JiraPullRequestLookupUnsupported
        | ReasonCode::LinearPullRequestLookupUnsupported
        | ReasonCode::AlreadyClaimed
        | ReasonCode::TitleMissing
        | ReasonCode::RequiredSectionMissing
        | ReasonCode::CriteriaMissing
        | ReasonCode::CriteriaNotList
        | ReasonCode::IssueTooLarge
        | ReasonCode::UnsupportedContent
        | ReasonCode::DisclosureConfirmationRequired
        | ReasonCode::MaskedContent
        | ReasonCode::HighRisk
        | ReasonCode::HeldOrManual
        | ReasonCode::ProtectedPath
        | ReasonCode::PolicyHumanRequired
        | ReasonCode::BudgetExhausted
        | ReasonCode::ExecutionGrantRequired => vec![Step::AskUser],
        // 수준을 올리는 선택은 사람이 한다. off에서 같은 동기화를 자동 재시도하지 않는다.
        ReasonCode::HumanConfirmationRequired => vec![Step::AskUser],
        ReasonCode::DecisionSuperseded => vec![Step::query(KernelQueryKind::Issue), Step::AskUser],
        // 같은 이슈의 열린 질문을 읽고 그 답을 기다린다. 다른 질문을 다시 보내지 않는다.
        ReasonCode::IssueQuestionLimit => vec![Step::query(KernelQueryKind::Issue), Step::Stop],
        ReasonCode::OwnIssueQuestion => vec![Step::AskUser],
        ReasonCode::IssueAutomationOff => {
            vec![Step::query(KernelQueryKind::IssueAutomation), Step::AskUser]
        }
    }
}

/// 그 주의 원인 뒤의 다음 행동이다. `attention` 조회의 `items[].next` 이다.
pub(super) fn attention_next(cause: super::attention::AttentionCause) -> Vec<NextStep> {
    use super::attention::AttentionCause;
    use NextStep as Step;
    match cause {
        AttentionCause::TurnFailed | AttentionCause::TurnInterrupted | AttentionCause::TurnLost => {
            vec![Step::query(KernelQueryKind::History), Step::AskUser]
        }
        AttentionCause::CriteriaNotMet | AttentionCause::EvidenceStale => {
            vec![Step::query(KernelQueryKind::TaskResult), Step::AskUser]
        }
        // 결정 명령에는 `server_request_id` 와 상세가 필요하다. 이 항목에는 없으므로 먼저 읽는다.
        AttentionCause::ApprovalPending => {
            vec![
                Step::query(KernelQueryKind::ThreadActivity),
                Step::AskUser,
                Step::command(KernelCommandKind::DecideApproval),
            ]
        }
        // 수락은 상태를 바꾸는 task 변경이다. 변경에는 사람이 읽은 planning 판이 필요하다.
        AttentionCause::TaskProposed => vec![
            Step::query(KernelQueryKind::Planning),
            Step::AskUser,
            Step::command(KernelCommandKind::UpdateTask),
        ],
        // PR 을 다시 열거나 바꾸는 명령은 프로토콜에 없다. 사람이 정한다.
        AttentionCause::PrValidationBlocked | AttentionCause::PrValidationFailed => {
            vec![Step::query(KernelQueryKind::Parallel), Step::AskUser]
        }
        AttentionCause::IssueDecisionPending => vec![
            Step::query(KernelQueryKind::Issues),
            Step::query(KernelQueryKind::Issue),
            Step::AskUser,
            Step::command(KernelCommandKind::AnswerIssueDecision),
        ],
        AttentionCause::PlanningInvalid
        | AttentionCause::AutoFollowPaused
        | AttentionCause::TaskAwaitingUser => {
            vec![Step::query(KernelQueryKind::Planning), Step::AskUser]
        }
        // 항목이 저장소, 번호, 판을 가진다. 사람이 고르면 바로 보낸다.
        AttentionCause::PrCreationOffered => vec![
            Step::AskUser,
            Step::command(KernelCommandKind::DecidePrCreationOffer),
        ],
        // 사람이 정책에서 dot_room 을 끄거나 회로가 끝나기를 기다린다.
        AttentionCause::DotUsageCeiling => {
            vec![Step::query(KernelQueryKind::Delegations), Step::AskUser]
        }
    }
}

/// 그 JSON-RPC 오류 뒤의 다음 행동이다. 스펙의 `errors[].next` 이다.
pub(crate) fn error_next(error: KernelErrorKind) -> Vec<NextStep> {
    use NextStep as Step;
    match error {
        // 입력이나 메서드를 고쳐야 한다. 같은 요청을 다시 보내도 같은 오류이다.
        KernelErrorKind::InvalidParams | KernelErrorKind::MethodNotFound => vec![Step::Stop],
        KernelErrorKind::NotAttached => {
            vec![Step::method(KernelMethodKind::Attach), Step::Resend]
        }
        KernelErrorKind::ConfirmationRequired => vec![Step::AskUser],
        KernelErrorKind::KernelUnavailable => vec![Step::AskUser],
        KernelErrorKind::KernelTimeout => vec![Step::query(KernelQueryKind::History)],
        KernelErrorKind::IdempotencyKeyReused => vec![Step::Resend],
        // 키 없이 보내면 실행되지만 재전송이 다시 실행된다. 그 위험을 받을지는 사람이 정한다.
        KernelErrorKind::IdempotencyUnavailable => vec![Step::AskUser],
    }
}
