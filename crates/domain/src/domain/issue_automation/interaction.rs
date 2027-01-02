//! 상세 화면에 필요한 읽기 전용 개입/결정/대화 투영이다.
use super::decision::{IssueDecisionFact, StoredIssueDecision};
use crate::domain::issue_work::IssueSharedCopy;
use crate::domain::kernel_text::kernel_texts;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueActionCommand {
    HoldIssue,
    ReleaseIssue,
    SteerIssue,
    TakeOverIssue,
    RetriageIssue,
    CancelIssueWork,
    TrackIssue,
    UntrackIssue,
}
impl IssueActionCommand {
    pub const ALL: [Self; 8] = [
        Self::HoldIssue,
        Self::ReleaseIssue,
        Self::SteerIssue,
        Self::TakeOverIssue,
        Self::RetriageIssue,
        Self::CancelIssueWork,
        Self::TrackIssue,
        Self::UntrackIssue,
    ];
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueControlProjection {
    pub tracked: bool,
    pub held: bool,
    pub taken_over: bool,
    pub cancelled: bool,
    pub authorization_epoch: u64,
}
kernel_texts! {
    /// 이슈 작업의 동작을 지금 쓸 수 없는 이유이다.
    pub enum IssueActionReason {
        ControlUnknown => "The control state of the work cannot be checked.",
        Recovering => "An earlier intervention command is being recovered.",
        AlreadyHeld => "The work is already on hold.",
        NotHeld => "The work is not on hold.",
        NoWork => "There is no registered work yet.",
        NotAutomatic => "The automatic run does not own this work.",
        AlreadyTakenOver => "You already took over this work.",
        AlreadyCancelled => "The work is already cancelled.",
        AlreadyTracked => "The issue is already tracked.",
        AlreadyUntracked => "The issue is already not tracked.",
        CancelledOrUntracked => "The work is cancelled, or the issue is not tracked.",
        Cancelled => "The work is cancelled.",
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueActionProjection {
    pub command: IssueActionCommand,
    pub enabled: bool,
    pub reason: Option<IssueActionReason>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueDecisionResolutionCode {
    Answered,
    Expired,
    Withdrawn,
    BasisChanged,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueDecisionHistory {
    pub decision: IssueDecisionFact,
    /// Historical text is absent unless today's disclosure and basis still permit it.
    pub request: Option<StoredIssueDecision>,
    pub resolution: IssueDecisionResolutionCode,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueConversationTarget {
    Thread { thread_id: String },
    Draft { shared_copy: IssueSharedCopy },
    Unavailable,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueInteractionProjection {
    pub control: Option<IssueControlProjection>,
    pub actions: Vec<IssueActionProjection>,
    pub decision_history: Vec<IssueDecisionHistory>,
    pub conversation: IssueConversationTarget,
}
