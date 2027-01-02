//! 저장된 실행 사실의 표시용 projection이다. 실행 권한이나 재시도 결정을 만들지 않는다.
use super::{
    IssueExecutionProgress, IssueExecutionRecord, IssueExecutionState, IssueExecutionTerminalClass,
};
use crate::domain::issue_automation::coordinator::{IssueWorkSummary, issue_work_order_id};
use crate::domain::issue_work::IssueReference;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueExecutionDetail {
    Ready(Box<IssueExecutionReadyDetail>),
    Unavailable {
        reason: IssueExecutionUnavailableReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueExecutionUnavailableReason {
    ReadFailed,
    WorkIdMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueExecutionReadyDetail {
    pub work_order_id: String,
    pub revision: u64,
    pub state: IssueExecutionState,
    pub state_label: String,
    pub execution_attempts: u32,
    /// 현재 정책을 읽지 못하면 None이다. 실행 차단용 제한값이나 기본값으로 대체하지 않는다.
    pub execution_attempt_limit: Option<u32>,
    pub verification_attempts: u32,
    pub review_pull_request_url: Option<String>,
    pub terminal_class: Option<IssueExecutionTerminalClass>,
    pub recovery: Option<IssueExecutionRecovery>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueExecutionRecovery {
    pub reason: IssueExecutionRecoveryReason,
    pub summary: String,
    pub next_summary: String,
    pub requires_human: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueExecutionRecoveryReason {
    AttemptsExhausted,
    ReworkNeeded,
    ObserveAgain,
    ContractRecovery,
    IdentityConflict,
    PullRequestClosed,
    QueueRecovery,
}

impl IssueExecutionDetail {
    pub fn from_record(
        issue: &IssueReference,
        work: Option<&IssueWorkSummary>,
        record: &IssueExecutionRecord,
        execution_attempt_limit: Option<u32>,
    ) -> Self {
        if record.work_order_id != issue_work_order_id(issue)
            || work.is_none_or(|work| work.work_order_id != record.work_order_id)
        {
            return Self::Unavailable {
                reason: IssueExecutionUnavailableReason::WorkIdMismatch,
            };
        }
        if record.validate().is_err() {
            return Self::Unavailable {
                reason: IssueExecutionUnavailableReason::ReadFailed,
            };
        }
        let progress = &record.progress;
        Self::Ready(Box::new(IssueExecutionReadyDetail {
            work_order_id: record.work_order_id.clone(),
            revision: progress.revision,
            state: progress.state,
            state_label: state_label(progress.state).into(),
            execution_attempts: progress.attempts.execution,
            execution_attempt_limit,
            verification_attempts: progress.attempts.verification,
            review_pull_request_url: progress.review_pull_request_url.clone(),
            terminal_class: progress
                .terminal
                .as_ref()
                .map(|terminal| terminal.classification),
            recovery: recovery(progress),
        }))
    }
}

fn state_label(state: IssueExecutionState) -> &'static str {
    match state {
        IssueExecutionState::Queued => "Waiting to run",
        IssueExecutionState::Running => "Running",
        IssueExecutionState::InReview => "In review",
        IssueExecutionState::Done => "Merged",
        IssueExecutionState::Failed => "Run failed",
    }
}

fn recovery(progress: &IssueExecutionProgress) -> Option<IssueExecutionRecovery> {
    let terminal = progress
        .terminal
        .as_ref()
        .map(|terminal| terminal_recovery(terminal.classification));
    if progress.attempts_exhausted {
        let exhausted = "All permitted run attempts are used.";
        let handoff = "Check the result of the work, then select Take it over or Cancel work.";
        return Some(IssueExecutionRecovery {
            reason: IssueExecutionRecoveryReason::AttemptsExhausted,
            summary: terminal
                .as_ref()
                .map(|terminal| format!("{} {exhausted}", terminal.summary))
                .unwrap_or_else(|| exhausted.into()),
            next_summary: terminal
                .as_ref()
                .map(|terminal| format!("{} {handoff}", terminal.next_summary))
                .unwrap_or_else(|| handoff.into()),
            requires_human: true,
        });
    }
    terminal
}

fn terminal_recovery(terminal: IssueExecutionTerminalClass) -> IssueExecutionRecovery {
    let (reason, summary) = match terminal {
        IssueExecutionTerminalClass::ReworkNeeded => (
            IssueExecutionRecoveryReason::ReworkNeeded,
            "The PR verification found that more work is necessary.",
        ),
        IssueExecutionTerminalClass::ObserveAgain => (
            IssueExecutionRecoveryReason::ObserveAgain,
            "The verification result must be checked again.",
        ),
        IssueExecutionTerminalClass::ContractRecovery => (
            IssueExecutionRecoveryReason::ContractRecovery,
            "The merge evidence or the required verification settings must be repaired.",
        ),
        IssueExecutionTerminalClass::IdentityConflict => (
            IssueExecutionRecoveryReason::IdentityConflict,
            "The identity of the verification target does not match.",
        ),
        IssueExecutionTerminalClass::PullRequestClosed => (
            IssueExecutionRecoveryReason::PullRequestClosed,
            "The PR was closed without a merge.",
        ),
        IssueExecutionTerminalClass::QueueRecovery => (
            IssueExecutionRecoveryReason::QueueRecovery,
            "The run queue of the follow-up work must be repaired.",
        ),
    };
    IssueExecutionRecovery {
        reason,
        summary: summary.into(),
        next_summary: recovery_next(terminal).into(),
        requires_human: terminal.requires_human_recovery(),
    }
}

/// 화면에 보내는 글이다. GitHub 댓글은 `recovery_summary` 의 한국어를 쓴다.
fn recovery_next(terminal: IssueExecutionTerminalClass) -> &'static str {
    match terminal {
        IssueExecutionTerminalClass::ReworkNeeded => {
            "Check the follow-up work that the PR verification linked."
        }
        IssueExecutionTerminalClass::ObserveAgain => {
            "The verification result is read again. No new implementation task is created."
        }
        IssueExecutionTerminalClass::ContractRecovery => {
            "Repair the merge evidence or the required verification settings."
        }
        IssueExecutionTerminalClass::IdentityConflict => {
            "The work is on hold until the identity of the verification target is confirmed."
        }
        IssueExecutionTerminalClass::PullRequestClosed => {
            "Decide whether to open the PR again or to link a new PR."
        }
        IssueExecutionTerminalClass::QueueRecovery => {
            "The queue of the earlier follow-up work is repaired. Then the verification is checked again."
        }
    }
}

#[cfg(test)]
mod tests;
