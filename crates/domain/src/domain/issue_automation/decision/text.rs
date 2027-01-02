//! 커널이 만드는 결정의 질문과 선택지의 글이다 (plan 60 §4.3).
//! 결정은 글을 장부에 저장하고, 장부는 같은 요청의 글이 다르면 거절한다. 그래서 `stored` 의 한국어는 고치지 않는다.
//! 화면에는 저장한 글에서 찾은 code 와 영어를 보낸다. 옛 기록에도 code 가 붙는다.
use crate::domain::kernel_text::kernel_texts;

use super::{IssueDecisionDefinition, IssueDecisionError, IssueDecisionSharedText};
use crate::domain::issue_automation::agent_question::IssueAgentAsk;

kernel_texts! {
    pub enum IssueDecisionText {
        StartQuestion => "Start work on this issue?",
        StartQuestionLinear => "Akra cannot check in Linear if there is a linked PR. Check it yourself. Then start work on this issue?",
        StartQuestionJira => "Akra cannot check in Jira if there is a linked PR. Check it yourself. Then start work on this issue?",
        Start => "Start",
        StartEffect => "Puts the work in the queue and permits a run of the approved revision. The merge needs a review by a person.",
        StartEffectAfterCheck => "Approves the start after you check that there is no open PR and no duplicate work. This applies only to the start of work on the current issue revision. It does not permit an automatic start or an automatic merge.",
        DoNotStart => "Do not start",
        DoNotStartEffect => "Does not put this revision in the queue.",
        CloseQuestion => "The work is merged. Also close the external issue?",
        CloseIssue => "Close the issue",
        CloseIssueEffect => "Checks the current shared copy and the merge evidence again, then closes the external issue.",
        KeepOpen => "Keep it open",
        KeepOpenEffect => "Keeps the external issue open. The completed work does not run again.",
        DeliveryQuestion => "Deliver this change?",
        Deliver => "Approve delivery of this range",
        DeliverEffect => "Permits the push of the commit range that is shown, and a new PR for it. The merge needs a separate review by a person.",
        HoldDelivery => "Hold the delivery",
        HoldDeliveryEffect => "Does not permit the push of this change or a PR for it.",
        WorkerQuestion => "Read the question in the work conversation, then enter your answer.",
        Reply => "Send the answer",
        ReplyEffect => "Sends this answer one time to the same work conversation.",
        AgentOptionEffect => "Sends this choice one time to the same work conversation.",
        AttemptsQuestion => "The limit of implementation attempts is reached. What do you want to do with the work?",
        InspectAttempts => "Check the failure and the budget",
        InspectAttemptsEffect => "Records that you will check the current failure and the run policy. It does not start a new implementation automatically.",
        ClosedPullRequestQuestion => "The PR was closed without a merge. How do you want to recover it?",
        ReopenPullRequest => "Reopen the PR",
        ReopenPullRequestEffect => "Records that you will reopen the PR. When the PR is open again, the verification checks its state again.",
        NewPullRequest => "Link a new PR",
        NewPullRequestEffect => "Records that you will prepare a new PR for the verification. This choice alone does not make a PR or an implementation task.",
        IdentityQuestion => "The work is on hold, because it does not match what is verified. What do you want to do?",
        InspectIdentity => "Check the target and the owner",
        InspectIdentityEffect => "You check the identity of the PR and of the work. Automatic runs and deliveries stay blocked until you release the hold.",
        ContractQuestion => "The merge evidence or the required verification settings must be checked. What do you want to do?",
        InspectContract => "Check the verification settings and the evidence",
        InspectContractEffect => "You check the settings and the evidence with the recovery instructions of the verification. The merged implementation does not run again.",
        Wait => "Wait",
        WaitEffect => "Keeps the current result and waits until a person recovers it.",
        CancelWork => "Cancel work",
        CancelWorkEffect => "Cancels the automatic runs and deliveries of the first task and of all rework tasks of the same work order.",
    }
}

impl IssueDecisionText {
    /// 장부에 저장하는 글이다. 고치면 이미 열려 있는 결정이 새 요청과 달라진다.
    const fn stored(self) -> &'static str {
        match self {
            Self::StartQuestion => "이 이슈 작업을 시작할까요?",
            Self::StartQuestionLinear => {
                "Linear에서 연결된 PR 유무를 확인할 수 없습니다. 직접 확인한 뒤 이 이슈 작업을 시작할까요?"
            }
            Self::StartQuestionJira => {
                "Jira에서 연결된 PR 유무를 확인할 수 없습니다. 직접 확인한 뒤 이 이슈 작업을 시작할까요?"
            }
            Self::Start => "시작",
            Self::StartEffect => {
                "작업을 대기열에 등록하고 승인한 판의 실행 허가를 만듭니다. 통합에는 사람 리뷰가 필요합니다."
            }
            Self::StartEffectAfterCheck => {
                "진행 중인 PR이나 중복 작업이 없는지 직접 확인한 후 시작을 승인합니다. 이 확인은 현재 이슈 판의 작업 시작에만 적용되며 자동 시작이나 자동 통합을 허용하지 않습니다."
            }
            Self::DoNotStart => "시작하지 않음",
            Self::DoNotStartEffect => "이 판의 작업을 등록하지 않습니다.",
            Self::CloseQuestion => "작업의 통합이 확인됐습니다. 외부 이슈도 닫을까요?",
            Self::CloseIssue => "이슈 닫기",
            Self::CloseIssueEffect => {
                "현재 공유본과 통합 근거를 다시 확인한 뒤 외부 이슈를 닫습니다."
            }
            Self::KeepOpen => "열린 상태 유지",
            Self::KeepOpenEffect => {
                "외부 이슈를 열어 둡니다. 완료된 작업은 다시 실행하지 않습니다."
            }
            Self::DeliveryQuestion => "이 변경 결과를 제출할까요?",
            Self::Deliver => "이 범위 제출 승인",
            Self::DeliverEffect => {
                "표시된 고정 커밋 범위의 push와 PR 생성을 허용합니다. 통합에는 별도 사람 리뷰가 필요합니다."
            }
            Self::HoldDelivery => "제출 보류",
            Self::HoldDeliveryEffect => "이 변경 결과의 push와 PR 생성을 허용하지 않습니다.",
            Self::WorkerQuestion => "작업 대화에서 질문을 확인하고 답변을 입력해 주세요.",
            Self::Reply => "답변 전달",
            Self::ReplyEffect => "같은 작업 대화에 이 답변을 한 번 전달합니다.",
            Self::AgentOptionEffect => "같은 작업 대화에 이 선택을 한 번 전달합니다.",
            Self::AttemptsQuestion => "구현 시도 한도에 도달했습니다. 작업을 어떻게 정리할까요?",
            Self::InspectAttempts => "실패와 예산 확인",
            Self::InspectAttemptsEffect => {
                "현재 실패와 실행 정책을 확인할 방향을 기록합니다. 자동으로 새 구현을 시작하지 않습니다."
            }
            Self::ClosedPullRequestQuestion => "통합되지 않고 닫힌 PR을 어떻게 복구할까요?",
            Self::ReopenPullRequest => "기존 PR 다시 열기",
            Self::ReopenPullRequestEffect => {
                "기존 PR을 다시 열기로 결정한 방향을 기록합니다. 해당 PR을 복구하면 기존 검증이 상태를 다시 확인합니다."
            }
            Self::NewPullRequest => "새 PR 연결",
            Self::NewPullRequestEffect => {
                "검증 대상에 맞는 새 PR을 준비할 방향을 기록합니다. 이 선택만으로 PR이나 구현 작업을 만들지 않습니다."
            }
            Self::IdentityQuestion => {
                "작업과 검증 대상의 식별 정보가 달라 보류했습니다. 어떻게 처리할까요?"
            }
            Self::InspectIdentity => "대상과 소유권 확인",
            Self::InspectIdentityEffect => {
                "PR과 작업의 식별 정보를 확인합니다. 보류를 해제하기 전까지 자동 실행과 전달은 차단됩니다."
            }
            Self::ContractQuestion => {
                "통합 증거 또는 필수 검증 설정을 확인해야 합니다. 어떻게 처리할까요?"
            }
            Self::InspectContract => "검증 설정과 증거 확인",
            Self::InspectContractEffect => {
                "기존 검증의 복구 안내에 따라 설정과 증거를 확인합니다. 이미 통합한 구현은 다시 실행하지 않습니다."
            }
            Self::Wait => "대기",
            Self::WaitEffect => "현재 결과를 유지하며 사람이 복구할 때까지 기다립니다.",
            Self::CancelWork => "작업 취소",
            Self::CancelWorkEffect => {
                "같은 작업 지시의 최초 작업과 모든 보완 작업의 자동 실행 및 전달을 취소합니다."
            }
        }
    }

    pub fn shared(self) -> Result<IssueDecisionSharedText, IssueDecisionError> {
        IssueDecisionSharedText::new_shared(self.stored())
    }

    /// 커널이 만든 글은 code 와 영어이고, 다른 글은 그대로이다.
    /// 에이전트가 쓸 수 있는 칸에는 `IssueDecisionDefinition::sent_authored` 를 쓴다.
    pub fn sent(text: &IssueDecisionSharedText) -> (String, Option<Self>) {
        let code = Self::of(text);
        let sent = code.map_or(text.as_str(), |code| code.english());
        (sent.to_owned(), code)
    }

    fn of(text: &IssueDecisionSharedText) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|each| each.stored() == text.as_str())
    }
}

impl IssueDecisionDefinition {
    /// 질문과 선택지 이름이다. 에이전트가 연 질문이면 커널의 글과 똑같아도 에이전트의 글이므로 그대로 보낸다.
    pub fn sent_authored(
        &self,
        text: &IssueDecisionSharedText,
    ) -> (String, Option<IssueDecisionText>) {
        if IssueAgentAsk::from_definition(self).is_some() {
            return (text.as_str().to_owned(), None);
        }
        IssueDecisionText::sent(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// 이 값이 바뀌면 업데이트 전에 열려 있던 결정을 장부가 거절한다. 글을 더할 때만 고친다.
    #[test]
    fn the_stored_texts_do_not_change() {
        let stored = IssueDecisionText::ALL
            .iter()
            .map(|text| text.stored())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            format!("{:x}", Sha256::digest(stored)),
            "87f0e0d0b4134619e77827e402d23eb8b443b85716fca57cca0db37e99cb0852"
        );
    }

    #[test]
    fn a_stored_text_gives_back_its_own_code() {
        for text in IssueDecisionText::ALL {
            assert_eq!(IssueDecisionText::of(&text.shared().unwrap()), Some(*text));
        }
        let written = IssueDecisionSharedText::new_shared("어느 저장소에 넣을까요?").unwrap();
        assert_eq!(IssueDecisionText::of(&written), None);
    }
}
