//! 판정의 안전한 조회 DTO다. 기준 문장·원문·과거 공유본은 포함하지 않는다.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::super::{NextStep, reason_next};
use super::IssueHashState;
use crate::domain::issue_automation::IssueAutomationAutonomy;
use crate::domain::issue_automation::collection::{
    IssueCollectionItem, IssueTriageObserveReport, IssueTriageProjection,
};
use crate::domain::issue_automation::coordinator::IssueStartBudgetLimit;
use crate::domain::issue_automation::policy::{
    IssueAutomationGate, IssueAutomationGateAction, IssueAutomationRiskClass,
};
use crate::domain::issue_automation::triage::{
    IssueObservationDisposition, IssueTriageEligibility, IssueTriageReadiness,
    IssueTriageReasonCode, IssueTriageSourceState,
};
use crate::domain::kernel_event::IssueEventReference;
use crate::domain::kernel_spec::ReasonCode;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTriageState {
    pub revision: u64,
    pub observation_revision: Option<u64>,
    pub tracked_revision: Option<u64>,
    pub stale: bool,
    pub eligibility: IssueTriageEligibilityState,
    pub readiness: IssueTriageReadinessState,
    pub risk_class: IssueTriageRiskState,
    pub effective_mode: IssueTriageModeState,
    /// 자동화 정책의 판이다. 공개 정책 판과 구별한다.
    pub policy_version: String,
    /// provider 원본의 제목/본문 지문이며 공유본 해시가 아니다.
    pub field_hash: Option<IssueHashState>,
    pub basis: IssueTriageBasisState,
    pub gates: Vec<IssueTriageGateState>,
    pub reasons: Vec<IssueTriageReasonState>,
    pub observation: IssueTriageObservationState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTriageBasisState {
    pub version: u32,
    pub issue: IssueEventReference,
    pub source: IssueTriageSourceStateValue,
    pub disclosure_policy_version: Option<String>,
    pub validation_policy_version: String,
    pub evidence_sha256: String,
    pub requirements_sha256: String,
    pub pinned_source_commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTriageGateState {
    pub gate: IssueTriageGateKind,
    pub action: IssueTriageGateActionState,
    /// 판정의 처리 방식이며 실행 허가가 아니다. Off/Observe와 미연결 close는 false다.
    pub enabled: bool,
    pub gate_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTriageObservationState {
    pub observation_only: bool,
    pub assumed_mode: IssueTriageModeState,
    pub disposition: IssueObservationDispositionState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTriageReasonState {
    /// 화면은 이 code 로 자기 말의 글을 고른다. 아래의 글은 code 를 모르는 화면을 위한 영어이다 (plan 60).
    #[schemars(with = "IssueTriageReasonCode")]
    pub code: ReasonCode,
    pub summary: String,
    /// 서버가 정한 다음 행동 설명이다. renderer가 reason code에서 추론하지 않는다.
    pub next_summary: String,
    pub next: Vec<NextStep>,
    /// `budget_exhausted` 에만 있다. 비어 있으면 정책의 상한이 0 이고, 아니면 다 쓴 한도이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exhausted_limits: Option<Vec<IssueStartBudgetLimit>>,
}

impl IssueTriageState {
    /// Budget usage is a separate projection, never part of an approval fingerprint.
    pub(super) fn from_item(item: &IssueCollectionItem) -> Option<Self> {
        let projection = item.triage.as_ref()?;
        let mut state = Self::from(projection);
        if !projection.stale
            && let Some(wait) = &item.start_budget_wait
        {
            let limits = wait
                .exhausted
                .iter()
                .map(|limit| match limit {
                    IssueStartBudgetLimit::Running => "concurrent work",
                    IssueStartBudgetLimit::StartedPerDay => "starts per UTC day",
                    IssueStartBudgetLimit::Attempts => "attempts per issue",
                })
                .collect::<Vec<_>>()
                .join(", ");
            state
                .reasons
                .retain(|reason| reason.code != ReasonCode::BudgetExhausted);
            state.reasons.insert(0, IssueTriageReasonState {
                code: ReasonCode::BudgetExhausted,
                summary: format!("The work waits to start, because a limit is reached: {limits}."),
                next_summary: "When work in progress ends or the UTC date changes, the current policy and limits are checked again.".into(),
                next: reason_next(ReasonCode::BudgetExhausted),
                exhausted_limits: Some(wait.exhausted.clone()),
            });
            state.observation.disposition = IssueObservationDispositionState::Deferred;
        }
        Some(state)
    }
}

impl From<&IssueTriageProjection> for IssueTriageState {
    fn from(projection: &IssueTriageProjection) -> Self {
        let assessment = &projection.assessment;
        let basis = assessment.basis();
        let observation = assessment.observation();
        Self {
            revision: projection.revision,
            observation_revision: projection.observation_revision,
            tracked_revision: projection.tracked_revision,
            stale: projection.stale,
            eligibility: assessment.eligibility().into(),
            readiness: assessment.readiness().into(),
            risk_class: assessment.risk_class().into(),
            effective_mode: assessment.effective_mode().into(),
            policy_version: basis.automation_policy_version.clone(),
            field_hash: basis.field_hash.as_ref().map(|hash| IssueHashState {
                version: hash.version,
                sha256: hash.sha256.clone(),
            }),
            basis: IssueTriageBasisState {
                version: basis.version,
                issue: (&basis.issue).into(),
                source: basis.source.into(),
                disclosure_policy_version: basis.disclosure_policy_version.clone(),
                validation_policy_version: basis.validation_policy_version.clone(),
                evidence_sha256: basis.evidence_sha256.clone(),
                requirements_sha256: basis.requirements_sha256.clone(),
                pinned_source_commit: basis.pinned_source_commit.clone(),
            },
            gates: assessment
                .gates()
                .iter()
                .map(|gate| IssueTriageGateState {
                    gate: gate.gate.into(),
                    action: gate.action.into(),
                    enabled: !projection.stale && gate.enabled,
                    gate_revision: gate.gate_revision,
                })
                .collect(),
            reasons: assessment
                .reasons()
                .iter()
                .copied()
                .map(Into::into)
                .collect(),
            observation: IssueTriageObservationState {
                observation_only: observation.observation_only,
                assumed_mode: observation.assumed_mode.into(),
                disposition: observation.disposition.into(),
            },
        }
    }
}

pub(super) fn reason_summary(reason: IssueTriageReasonCode) -> &'static str {
    reason_parts(reason).1
}

fn reason_parts(reason: IssueTriageReasonCode) -> (ReasonCode, &'static str) {
    match reason {
        IssueTriageReasonCode::NotYetObserved => (
            ReasonCode::NotYetObserved,
            "The current issue information is not read yet.",
        ),
        IssueTriageReasonCode::SourceUnavailable => (
            ReasonCode::SourceUnavailable,
            "The current issue information could not be read.",
        ),
        IssueTriageReasonCode::MetadataIncomplete => (
            ReasonCode::MetadataIncomplete,
            "Not all of the metadata that is necessary for the assessment could be checked.",
        ),
        IssueTriageReasonCode::DisclosurePolicyStale => (
            ReasonCode::DisclosurePolicyStale,
            "The sharing policy changed. The shared copy must be checked again.",
        ),
        IssueTriageReasonCode::SelectionNotMatched => (
            ReasonCode::SelectionNotMatched,
            "The issue does not match the selection conditions that are set.",
        ),
        IssueTriageReasonCode::IssueClosed => {
            (ReasonCode::IssueClosed, "The remote issue is closed.")
        }
        IssueTriageReasonCode::UntrustedActor => (
            ReasonCode::UntrustedActor,
            "A trusted author, or a trusted person who set the current label, could not be confirmed.",
        ),
        IssueTriageReasonCode::AlreadyClaimed => (
            ReasonCode::AlreadyClaimed,
            "The issue already has an assignee or a linked PR.",
        ),
        IssueTriageReasonCode::TitleMissing => (
            ReasonCode::TitleMissing,
            "The title of the shared copy is empty.",
        ),
        IssueTriageReasonCode::RequiredSectionMissing => (
            ReasonCode::RequiredSectionMissing,
            "A required section of the shared copy is missing or empty.",
        ),
        IssueTriageReasonCode::CriteriaMissing => {
            (ReasonCode::CriteriaMissing, "There are no done criteria.")
        }
        IssueTriageReasonCode::CriteriaNotList => (
            ReasonCode::CriteriaNotList,
            "The done criteria cannot be read as a supported Markdown list.",
        ),
        IssueTriageReasonCode::IssueTooLarge => (
            ReasonCode::IssueTooLarge,
            "The issue is larger than the limit for an assessment.",
        ),
        IssueTriageReasonCode::UnsupportedContent => (
            ReasonCode::UnsupportedContent,
            "The issue has content that is not supported, so it cannot be assessed automatically.",
        ),
        IssueTriageReasonCode::DisclosureConfirmationRequired => (
            ReasonCode::DisclosureConfirmationRequired,
            "The user must confirm that the contents can be shared.",
        ),
        IssueTriageReasonCode::MaskedContent => (
            ReasonCode::MaskedContent,
            "The contents cannot be fully assessed, because some parts are masked.",
        ),
        IssueTriageReasonCode::HighRisk => (
            ReasonCode::HighRisk,
            "The risk is high, so a person must confirm each gate.",
        ),
        IssueTriageReasonCode::HeldOrManual => (
            ReasonCode::HeldOrManual,
            "The issue is set to hold or to manual processing.",
        ),
        IssueTriageReasonCode::ProtectedPath => (
            ReasonCode::ProtectedPath,
            "The scope that the issue mentions includes a protected path.",
        ),
        IssueTriageReasonCode::PolicyHumanRequired => (
            ReasonCode::PolicyHumanRequired,
            "An additional rule of the policy requires that a person confirms this gate.",
        ),
        IssueTriageReasonCode::HumanSelectionRequired => (
            ReasonCode::HumanSelectionRequired,
            "Evidence that a person set the selection label is necessary.",
        ),
        IssueTriageReasonCode::AutoRepositoryRestricted => (
            ReasonCode::AutoRepositoryRestricted,
            "The issue is limited to proposals, because the repository is public, or its visibility and source cannot be confirmed.",
        ),
        IssueTriageReasonCode::LinearPullRequestLookupUnsupported => (
            ReasonCode::LinearPullRequestLookupUnsupported,
            "The issue does not start automatically, because the Linear connection cannot tell whether there are related PRs.",
        ),
        IssueTriageReasonCode::JiraPullRequestLookupUnsupported => (
            ReasonCode::JiraPullRequestLookupUnsupported,
            "The issue does not start automatically, because the Jira connection cannot tell whether there are related PRs.",
        ),
        IssueTriageReasonCode::BoardUnavailable => (
            ReasonCode::BoardUnavailable,
            "The board column condition of the policy could not be checked.",
        ),
        IssueTriageReasonCode::BudgetExhausted => (
            ReasonCode::BudgetExhausted,
            "The issue cannot start automatically, because the budget limit is 0.",
        ),
        IssueTriageReasonCode::ModeOff => (
            ReasonCode::ModeOff,
            "The effective automation level is off.",
        ),
        IssueTriageReasonCode::ObservationOnly => (
            ReasonCode::ObservationOnly,
            "This is an observation. It does not create work or give permission to run.",
        ),
        IssueTriageReasonCode::ExecutionGrantRequired => (
            ReasonCode::ExecutionGrantRequired,
            "The assessment alone cannot start the work, because no permission to run is connected yet.",
        ),
        IssueTriageReasonCode::CloseDisabled => (
            ReasonCode::CloseDisabled,
            "This assessment does not close the issue.",
        ),
    }
}

fn reason_next_summary(reason: IssueTriageReasonCode) -> &'static str {
    match reason {
        IssueTriageReasonCode::NotYetObserved => {
            "Synchronize the current issue information, then check again."
        }
        IssueTriageReasonCode::SourceUnavailable => {
            "Check the provider connection and the access permission, then synchronize again."
        }
        IssueTriageReasonCode::MetadataIncomplete => {
            "Check that the labels, the assignees, and the linked PRs can all be read, then synchronize again."
        }
        IssueTriageReasonCode::DisclosurePolicyStale => {
            "Synchronize the issue again with the current sharing policy, then check the assessment."
        }
        IssueTriageReasonCode::SelectionNotMatched => {
            "Check the labels of the issue and the selection conditions of the policy."
        }
        IssueTriageReasonCode::IssueClosed => {
            "Check the current state of the remote issue and whether follow-up work is necessary."
        }
        IssueTriageReasonCode::UntrustedActor => {
            "Check the evidence for the trusted author or for the person who set the selection label."
        }
        IssueTriageReasonCode::AlreadyClaimed => {
            "First check the progress of the assignee or of the linked PR."
        }
        IssueTriageReasonCode::TitleMissing => "Add a title that identifies the work.",
        IssueTriageReasonCode::RequiredSectionMissing => {
            "Add the sections that the policy requires to the issue."
        }
        IssueTriageReasonCode::CriteriaMissing => {
            "Write criteria that show when the work is done, as a list that is not empty."
        }
        IssueTriageReasonCode::CriteriaNotList => {
            "Write the done criteria as a bulleted, numbered, or check list."
        }
        IssueTriageReasonCode::IssueTooLarge => {
            "Divide the issue into tasks that are small enough to review."
        }
        IssueTriageReasonCode::UnsupportedContent => {
            "Write the contents of the work as supported text and Markdown."
        }
        IssueTriageReasonCode::DisclosureConfirmationRequired => {
            "A person must confirm the sharing scope. Then synchronize again."
        }
        IssueTriageReasonCode::MaskedContent => {
            "A person must check that the masked shared copy is sufficient to understand the scope of the work."
        }
        IssueTriageReasonCode::HighRisk => {
            "A person must review the risk and the scope of the changes."
        }
        IssueTriageReasonCode::HeldOrManual => {
            "Check the condition for the hold or for manual processing, and wait for the decision of a person."
        }
        IssueTriageReasonCode::ProtectedPath => {
            "A person must check the changes to the protected path and the necessary permission."
        }
        IssueTriageReasonCode::PolicyHumanRequired => {
            "Wait for the confirmation that the policy requires."
        }
        IssueTriageReasonCode::HumanSelectionRequired => {
            "A trusted person must set the selection label on the current issue. Then synchronize again."
        }
        IssueTriageReasonCode::AutoRepositoryRestricted => {
            "Check the current visibility and the connection of the source repository. A person must review the proposed work."
        }
        IssueTriageReasonCode::JiraPullRequestLookupUnsupported
        | IssueTriageReasonCode::LinearPullRequestLookupUnsupported => {
            "Check yourself that there is no PR in progress and no duplicate work. If all other conditions are satisfied, you can approve the start decision of the current issue in the native confirmation."
        }
        IssueTriageReasonCode::BoardUnavailable => {
            "Check that the gh login has the read:project permission, and check the board settings. Then synchronize again."
        }
        IssueTriageReasonCode::BudgetExhausted => {
            "Check the budget and the attempt limit, and wait for the review of a person."
        }
        IssueTriageReasonCode::ModeOff => "If you want observations, check the mode of the policy.",
        IssueTriageReasonCode::ObservationOnly => {
            "Check the observation report. Review the level and the conditions for confirmation by a person."
        }
        IssueTriageReasonCode::ExecutionGrantRequired => {
            "Before you run the work, check the approval and the permission to run."
        }
        IssueTriageReasonCode::CloseDisabled => {
            "If the issue must be closed, check the remote state yourself."
        }
    }
}

impl From<IssueTriageReasonCode> for IssueTriageReasonState {
    fn from(reason: IssueTriageReasonCode) -> Self {
        let (code, summary) = reason_parts(reason);
        Self {
            code,
            summary: summary.to_owned(),
            next_summary: reason_next_summary(reason).to_owned(),
            next: reason_next(code),
            exhausted_limits: (reason == IssueTriageReasonCode::BudgetExhausted).then(Vec::new),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueTriageObserveReportState {
    /// 현재 페이지뿐 아니라 전체 조회 범위의 같은 장부 snapshot에서 계산한 수다.
    pub revision: u64,
    pub binding_id: Option<String>,
    pub policy_version: Option<String>,
    /// 전체 보고의 가정 상한이다. 각 행의 라벨이 더 낮출 수 있으며 실행 허가가 아니다.
    pub assumed_mode: Option<IssueTriageModeState>,
    pub policy_blocked: bool,
    pub total: u64,
    pub automatic_start: u64,
    pub human_approval: u64,
    pub deferred: u64,
    pub excluded: u64,
    pub needs_info: u64,
    pub unknown: u64,
    pub observation_only: u64,
    pub stale: u64,
    pub untriaged: u64,
    pub blocked: u64,
}

impl From<&IssueTriageObserveReport> for IssueTriageObserveReportState {
    fn from(report: &IssueTriageObserveReport) -> Self {
        Self {
            revision: report.revision,
            binding_id: report.binding_id.as_ref().map(ToString::to_string),
            policy_version: report.policy_version.clone(),
            assumed_mode: report.assumed_mode.map(Into::into),
            policy_blocked: report.policy_blocked,
            total: report.total,
            automatic_start: report.automatic_start,
            human_approval: report.human_approval,
            deferred: report.deferred,
            excluded: report.excluded,
            needs_info: report.needs_info,
            unknown: report.unknown,
            observation_only: report.observation_only,
            stale: report.stale,
            untriaged: report.untriaged,
            blocked: report.blocked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueTriageEligibilityState {
    Eligible,
    Ineligible,
    Unknown,
}

impl From<IssueTriageEligibility> for IssueTriageEligibilityState {
    fn from(value: IssueTriageEligibility) -> Self {
        match value {
            IssueTriageEligibility::Eligible => Self::Eligible,
            IssueTriageEligibility::Ineligible => Self::Ineligible,
            IssueTriageEligibility::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueTriageReadinessState {
    Ready,
    NeedsInfo,
    Unknown,
}

impl From<IssueTriageReadiness> for IssueTriageReadinessState {
    fn from(value: IssueTriageReadiness) -> Self {
        match value {
            IssueTriageReadiness::Ready => Self::Ready,
            IssueTriageReadiness::NeedsInfo => Self::NeedsInfo,
            IssueTriageReadiness::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueTriageRiskState {
    Low,
    Normal,
    High,
}

impl From<IssueAutomationRiskClass> for IssueTriageRiskState {
    fn from(value: IssueAutomationRiskClass) -> Self {
        match value {
            IssueAutomationRiskClass::Low => Self::Low,
            IssueAutomationRiskClass::Normal => Self::Normal,
            IssueAutomationRiskClass::High => Self::High,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueTriageModeState {
    Off,
    Observe,
    Propose,
    Gated,
    Auto,
}

impl From<IssueAutomationAutonomy> for IssueTriageModeState {
    fn from(value: IssueAutomationAutonomy) -> Self {
        match value {
            IssueAutomationAutonomy::Off => Self::Off,
            IssueAutomationAutonomy::Observe => Self::Observe,
            IssueAutomationAutonomy::Propose => Self::Propose,
            IssueAutomationAutonomy::Gated => Self::Gated,
            IssueAutomationAutonomy::Auto => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueTriageSourceStateValue {
    NotYetObserved,
    Unknown,
    Shared,
    Withheld,
}

impl From<IssueTriageSourceState> for IssueTriageSourceStateValue {
    fn from(value: IssueTriageSourceState) -> Self {
        match value {
            IssueTriageSourceState::NotYetObserved => Self::NotYetObserved,
            IssueTriageSourceState::Unknown => Self::Unknown,
            IssueTriageSourceState::Shared => Self::Shared,
            IssueTriageSourceState::Withheld => Self::Withheld,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueTriageGateKind {
    Start,
    Spec,
    Plan,
    Delivery,
    Merge,
    Close,
}

impl From<IssueAutomationGate> for IssueTriageGateKind {
    fn from(value: IssueAutomationGate) -> Self {
        match value {
            IssueAutomationGate::Start => Self::Start,
            IssueAutomationGate::Spec => Self::Spec,
            IssueAutomationGate::Plan => Self::Plan,
            IssueAutomationGate::Delivery => Self::Delivery,
            IssueAutomationGate::Merge => Self::Merge,
            IssueAutomationGate::Close => Self::Close,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueTriageGateActionState {
    Human,
    TimeoutDefault,
    TimeoutArbiter,
    Auto,
}

impl From<IssueAutomationGateAction> for IssueTriageGateActionState {
    fn from(value: IssueAutomationGateAction) -> Self {
        match value {
            IssueAutomationGateAction::Human => Self::Human,
            IssueAutomationGateAction::TimeoutDefault => Self::TimeoutDefault,
            IssueAutomationGateAction::TimeoutArbiter => Self::TimeoutArbiter,
            IssueAutomationGateAction::Auto => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueObservationDispositionState {
    AutomaticStart,
    HumanApproval,
    Deferred,
    Excluded,
    NeedsInfo,
    Unknown,
    ObservationOnly,
}

impl From<IssueObservationDisposition> for IssueObservationDispositionState {
    fn from(value: IssueObservationDisposition) -> Self {
        match value {
            IssueObservationDisposition::AutomaticStart => Self::AutomaticStart,
            IssueObservationDisposition::HumanApproval => Self::HumanApproval,
            IssueObservationDisposition::Deferred => Self::Deferred,
            IssueObservationDisposition::Excluded => Self::Excluded,
            IssueObservationDisposition::NeedsInfo => Self::NeedsInfo,
            IssueObservationDisposition::Unknown => Self::Unknown,
            IssueObservationDisposition::ObservationOnly => Self::ObservationOnly,
        }
    }
}

#[cfg(test)]
mod tests;
