//! 읽기 전용 목록의 문구와 묶음을 서버에서 정한다 (#2539).
//! 판단·수명 전이는 수행하지 않으며 기존 안정 ID 순서를 바꾸지 않는다.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::issue_automation::collection::IssueCollectionItem;
use crate::domain::issue_automation::decision::{IssueDecisionKind, IssueDecisionState};
use crate::domain::issue_automation::delivery::{
    IssueDeliveryDiffVerdict, IssueDeliveryRiskReason,
};
use crate::domain::issue_automation::policy::{IssueAutomationGate, IssueAutomationGateAction};
use crate::domain::issue_automation::source::{
    IssueRemoteState, IssueSourceContent, IssueSourceRead,
};
use crate::domain::issue_automation::triage::{
    IssueTriageEligibility, IssueTriageReadiness, IssueTriageReasonCode,
};
use crate::domain::issue_automation::{IssueAutomationAutonomy, IssueAutomationState};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueListPresentation {
    pub number: Option<u64>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub status: IssueListStatus,
    pub reason: IssueListReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueListStatus {
    pub code: IssueListStatusCode,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueListStatusCode {
    Discovered,
    Ineligible,
    NeedsInfo,
    AwaitingDecision,
    Ready,
    Queued,
    Running,
    InReview,
    Done,
    Failed,
    Cancelled,
    Observed,
    Withheld,
    Unknown,
    NotYetObserved,
}

impl IssueListStatusCode {
    fn label(self) -> &'static str {
        match self {
            Self::Discovered => "Found",
            Self::Ineligible => "Not eligible",
            Self::NeedsInfo => "Needs information",
            Self::AwaitingDecision => "Waiting for a decision",
            Self::Ready => "Ready",
            Self::Queued => "Queued",
            Self::Running => "In progress",
            Self::InReview => "In review",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Observed => "Observed",
            Self::Withheld => "Not shared",
            Self::Unknown => "Not known",
            Self::NotYetObserved => "Not observed yet",
        }
    }
}

impl From<IssueAutomationState> for IssueListStatusCode {
    fn from(value: IssueAutomationState) -> Self {
        match value {
            IssueAutomationState::Discovered => Self::Discovered,
            IssueAutomationState::Ineligible => Self::Ineligible,
            IssueAutomationState::NeedsInfo => Self::NeedsInfo,
            IssueAutomationState::AwaitingDecision => Self::AwaitingDecision,
            IssueAutomationState::Ready => Self::Ready,
            IssueAutomationState::Queued => Self::Queued,
            IssueAutomationState::Running => Self::Running,
            IssueAutomationState::InReview => Self::InReview,
            IssueAutomationState::Done => Self::Done,
            IssueAutomationState::Failed => Self::Failed,
            IssueAutomationState::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueListReason {
    /// 화면은 이 code 로 자기 말의 글을 고른다. `summary` 는 code 를 모르는 화면을 위한 영어이다 (plan 60).
    pub code: IssueListReasonCode,
    pub summary: String,
    /// `workflow` 일 때의 작업 상태이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_state: Option<IssueAutomationState>,
    /// `triage` 일 때의 첫 판정 이유이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triage_code: Option<IssueTriageReasonCode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueListReasonCode {
    Observed,
    SourceReadFailed,
    DisclosureConfirmationRequired,
    NotYetObserved,
    Held,
    IssueChanged,
    TriageChanged,
    StartBudgetWait,
    RemoteClosed,
    Workflow,
    Triage,
    ProtectedPath,
    DiffTooLarge,
    BinaryDiff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueListGroup {
    pub id: IssueListGroupId,
    pub label: String,
    /// 이 페이지 items의 인덱스다. 클라이언트는 이 순서와 묶음을 그대로 표시한다.
    pub item_indices: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueListGroupId {
    Collection,
    MyTurn,
    Upcoming,
    Running,
    InReview,
    Done,
    Excluded,
}

impl IssueListGroup {
    pub(super) fn from_items(items: &[IssueCollectionItem]) -> Vec<Self> {
        if items.is_empty() {
            return vec![Self::collection(0)];
        }
        [
            (IssueListGroupId::MyTurn, "Your turn"),
            (IssueListGroupId::Upcoming, "Starts soon"),
            (IssueListGroupId::Running, "Running"),
            (IssueListGroupId::InReview, "In review"),
            (IssueListGroupId::Done, "Done"),
            (IssueListGroupId::Excluded, "Excluded"),
            (IssueListGroupId::Collection, "Collected issues"),
        ]
        .into_iter()
        .filter_map(|(id, label)| {
            let item_indices: Vec<_> = items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| (group_id(item) == id).then_some(index))
                .collect();
            (!item_indices.is_empty()).then(|| Self {
                id,
                label: label.to_owned(),
                item_indices,
            })
        })
        .collect()
    }

    pub(super) fn collection(item_count: usize) -> Self {
        Self {
            id: IssueListGroupId::Collection,
            label: "Collected issues".to_owned(),
            item_indices: (0..item_count).collect(),
        }
    }
}

/// 실제 실행 상태는 보존하고, 현재 전달 결정을 기다릴 때만 사람의 차례로 표시한다.
fn group_id(item: &IssueCollectionItem) -> IssueListGroupId {
    if pending_delivery_review(item).is_some() {
        return IssueListGroupId::MyTurn;
    }
    if let Some(tracked) = &item.tracked {
        match tracked.state {
            IssueAutomationState::Running => return IssueListGroupId::Running,
            IssueAutomationState::InReview => return IssueListGroupId::InReview,
            IssueAutomationState::Done | IssueAutomationState::Cancelled => {
                return IssueListGroupId::Done;
            }
            _ => {}
        }
        if tracked.flags.held || tracked.flags.stale || tracked.flags.unknown {
            return IssueListGroupId::MyTurn;
        }
        match tracked.state {
            IssueAutomationState::Queued => return IssueListGroupId::Upcoming,
            IssueAutomationState::AwaitingDecision | IssueAutomationState::Failed => {
                return IssueListGroupId::MyTurn;
            }
            _ => {}
        }
    }
    let Some(triage) = &item.triage else {
        return IssueListGroupId::Collection;
    };
    if triage.stale {
        return IssueListGroupId::MyTurn;
    }
    let assessment = &triage.assessment;
    match assessment.eligibility() {
        IssueTriageEligibility::Ineligible => return IssueListGroupId::Excluded,
        IssueTriageEligibility::Unknown => return IssueListGroupId::MyTurn,
        IssueTriageEligibility::Eligible => {}
    }
    if assessment.readiness() != IssueTriageReadiness::Ready {
        return IssueListGroupId::MyTurn;
    }
    if assessment.effective_mode() <= IssueAutomationAutonomy::Observe {
        return IssueListGroupId::Collection;
    }
    if item.start_budget_wait.is_some() {
        return IssueListGroupId::Upcoming;
    }
    // 관찰 보고의 가정 수준은 실제 시작 관문이나 목록의 진행 약속이 아니다.
    match assessment
        .gates()
        .iter()
        .find(|gate| gate.gate == IssueAutomationGate::Start)
    {
        Some(gate)
            if gate.enabled
                && matches!(
                    gate.action,
                    IssueAutomationGateAction::Auto
                        | IssueAutomationGateAction::TimeoutDefault
                        | IssueAutomationGateAction::TimeoutArbiter
                ) =>
        {
            IssueListGroupId::Upcoming
        }
        _ => IssueListGroupId::MyTurn,
    }
}

impl IssueListPresentation {
    pub(super) fn from_domain(item: &IssueCollectionItem) -> Self {
        let (number, url, title) = current_fields(item);
        let status = status_code(item);
        let (code, summary) = reason(item);
        let work_state = item
            .tracked
            .as_ref()
            .filter(|_| code == IssueListReasonCode::Workflow)
            .map(|tracked| tracked.state);
        let triage_code = item
            .triage
            .as_ref()
            .filter(|_| code == IssueListReasonCode::Triage)
            .and_then(|triage| triage.assessment.reasons().first().copied());
        Self {
            number,
            url,
            title,
            status: IssueListStatus {
                code: status,
                label: status.label().to_owned(),
            },
            reason: IssueListReason {
                code,
                summary: summary.to_owned(),
                work_state,
                triage_code,
            },
        }
    }
}

fn current_fields(item: &IssueCollectionItem) -> (Option<u64>, Option<String>, Option<String>) {
    let Some(IssueSourceRead::Observed(observation)) = &item.current else {
        return (None, None, None);
    };
    let web = observation
        .web
        .as_ref()
        .filter(|web| web.validate_for(&item.issue).is_ok());
    let title = match &observation.content {
        IssueSourceContent::Shared(snapshot) => Some(snapshot.shared_copy.title.clone()),
        IssueSourceContent::Withheld { .. } => None,
    };
    (
        web.map(|web| web.number),
        web.map(|web| web.url.clone()).or_else(|| {
            observation
                .jira
                .as_ref()
                .filter(|jira| jira.validate_for(&item.issue).is_ok())
                .map(|jira| jira.url.clone())
                .or_else(|| {
                    observation
                        .linear
                        .as_ref()
                        .filter(|linear| linear.validate_for(&item.issue).is_ok())
                        .map(|linear| linear.url.clone())
                })
        }),
        title,
    )
}

fn status_code(item: &IssueCollectionItem) -> IssueListStatusCode {
    if pending_delivery_review(item).is_some() {
        return IssueListStatusCode::AwaitingDecision;
    }
    if let Some(tracked) = &item.tracked
        && !matches!(
            tracked.state,
            IssueAutomationState::Discovered
                | IssueAutomationState::Ineligible
                | IssueAutomationState::NeedsInfo
                | IssueAutomationState::Ready
        )
    {
        return tracked.state.into();
    }
    if let Some(triage) = &item.triage
        && !triage.stale
    {
        if triage.assessment.eligibility() == IssueTriageEligibility::Unknown
            && triage.assessment.readiness() == IssueTriageReadiness::NeedsInfo
            && triage
                .assessment
                .reasons()
                .iter()
                .any(|reason| reason.is_pull_request_lookup_unsupported())
        {
            return IssueListStatusCode::NeedsInfo;
        }
        return match triage.assessment.eligibility() {
            IssueTriageEligibility::Ineligible => IssueListStatusCode::Ineligible,
            IssueTriageEligibility::Unknown => IssueListStatusCode::Unknown,
            IssueTriageEligibility::Eligible => match triage.assessment.readiness() {
                IssueTriageReadiness::Ready => IssueListStatusCode::Ready,
                IssueTriageReadiness::NeedsInfo => IssueListStatusCode::NeedsInfo,
                IssueTriageReadiness::Unknown => IssueListStatusCode::Unknown,
            },
        };
    }
    if let Some(tracked) = &item.tracked {
        return tracked.state.into();
    }
    match &item.current {
        None => IssueListStatusCode::NotYetObserved,
        Some(IssueSourceRead::Unknown { .. }) => IssueListStatusCode::Unknown,
        Some(IssueSourceRead::Observed(observation)) => match &observation.content {
            IssueSourceContent::Shared(_) => IssueListStatusCode::Observed,
            IssueSourceContent::Withheld { .. } => IssueListStatusCode::Withheld,
        },
    }
}

fn reason(item: &IssueCollectionItem) -> (IssueListReasonCode, &'static str) {
    let observation = match &item.current {
        None => {
            return (
                IssueListReasonCode::NotYetObserved,
                "The current issue information is not read yet.",
            );
        }
        Some(IssueSourceRead::Unknown { .. }) => {
            return (
                IssueListReasonCode::SourceReadFailed,
                "The current issue information could not be read.",
            );
        }
        Some(IssueSourceRead::Observed(observation)) => observation,
    };
    if matches!(&observation.content, IssueSourceContent::Withheld { .. }) {
        return (
            IssueListReasonCode::DisclosureConfirmationRequired,
            "The user must confirm that the contents can be shared.",
        );
    }
    if let Some(tracked) = &item.tracked {
        if tracked.flags.held {
            return (IssueListReasonCode::Held, "The work is on hold.");
        }
        if tracked.flags.stale {
            return (
                IssueListReasonCode::IssueChanged,
                "The issue changed. Check it again.",
            );
        }
    }
    if item.triage.as_ref().is_some_and(|triage| triage.stale) {
        return (
            IssueListReasonCode::TriageChanged,
            "The basis of the assessment changed. Check it again.",
        );
    }
    if observation.remote_state == IssueRemoteState::Closed {
        return (
            IssueListReasonCode::RemoteClosed,
            "The remote issue is closed.",
        );
    }
    if let Some(review) = pending_delivery_review(item) {
        return match review.reasons[0] {
            IssueDeliveryRiskReason::ProtectedPath => (
                IssueListReasonCode::ProtectedPath,
                "The result waits for approval, because it changes a protected path.",
            ),
            IssueDeliveryRiskReason::DiffTooLarge => (
                IssueListReasonCode::DiffTooLarge,
                "The result waits for approval, because the changes are larger than the limit.",
            ),
            IssueDeliveryRiskReason::BinaryDiff => (
                IssueListReasonCode::BinaryDiff,
                "The result waits for approval, because it has binary changes.",
            ),
        };
    }
    if item.start_budget_wait.is_some() {
        return (
            IssueListReasonCode::StartBudgetWait,
            "The work waits to start, because a budget limit of the user is reached.",
        );
    }
    if let Some(triage) = &item.triage
        && let Some(reason) = triage.assessment.reasons().first()
    {
        return (
            IssueListReasonCode::Triage,
            super::triage::reason_summary(*reason),
        );
    }
    match &item.tracked {
        Some(tracked) => (
            IssueListReasonCode::Workflow,
            workflow_summary(tracked.state),
        ),
        None => (
            IssueListReasonCode::Observed,
            "The current issue information was checked.",
        ),
    }
}

fn pending_delivery_review(item: &IssueCollectionItem) -> Option<&IssueDeliveryDiffVerdict> {
    if item.tracked.as_ref().is_some_and(|tracked| {
        matches!(
            tracked.state,
            IssueAutomationState::Done | IssueAutomationState::Cancelled
        ) || tracked.flags.held
            || tracked.flags.stale
            || tracked.flags.unknown
    }) || item.triage.as_ref().is_some_and(|triage| triage.stale)
    {
        return None;
    }
    let Some(IssueSourceRead::Observed(observation)) = &item.current else {
        return None;
    };
    if observation.remote_state != IssueRemoteState::Open
        || !matches!(&observation.content, IssueSourceContent::Shared(_))
    {
        return None;
    }
    let work = item.work.as_ref().filter(|work| !work.delivery_granted)?;
    item.open_decisions.iter().find_map(|stored| {
        let request = &stored.request;
        let definition = request.definition();
        (request.state() == IssueDecisionState::Open
            && request.issue() == &item.issue
            && definition.kind == IssueDecisionKind::RiskException
            && definition.gate == IssueAutomationGate::Delivery
            && definition.basis.work_order_id.as_deref() == Some(work.work_order_id.as_str())
            && definition.basis.delivery.is_some())
        .then_some(definition.delivery_review.as_ref())
        .flatten()
        .filter(|review| review.requires_human())
    })
}

fn workflow_summary(state: IssueAutomationState) -> &'static str {
    match state {
        IssueAutomationState::Discovered => "The issue was collected.",
        IssueAutomationState::Ineligible => "The issue is excluded from automatic processing.",
        IssueAutomationState::NeedsInfo => "Information that is necessary to continue is missing.",
        IssueAutomationState::AwaitingDecision => "The issue waits for a decision of the user.",
        IssueAutomationState::Ready => "The work is ready to start.",
        IssueAutomationState::Queued => "The work waits to start.",
        IssueAutomationState::Running => "The work is in progress.",
        IssueAutomationState::InReview => "The result of the work is in review.",
        IssueAutomationState::Done => "The work is done.",
        IssueAutomationState::Failed => "The work failed.",
        IssueAutomationState::Cancelled => "The work was cancelled.",
    }
}

#[cfg(test)]
mod tests;
