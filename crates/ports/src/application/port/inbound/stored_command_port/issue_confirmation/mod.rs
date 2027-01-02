//! Desktop 확인을 검증한 뒤 커널에 넘기는 계약이다. raw proof/token은 이 타입에 없다.
use crate::domain::issue_automation::confirmation::IssueConfirmationText;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::issue_automation::autonomy::{IssueAutonomyLevel, validate_command_id};
use crate::domain::issue_automation::binding_pause::{
    IssueBindingResumeBasis, validate_binding_pause_id,
};
use crate::domain::issue_automation::collection::IssueCollectionMode;
use crate::domain::issue_automation::decision::{
    IssueDecisionBasis, IssueDecisionId, MAX_ISSUE_DECISION_OPTION_BYTES,
    validate_issue_decision_confirmation_reference,
};
use crate::domain::issue_automation::{
    IssueAutomationAutonomy, IssueAutomationBindingId, MAX_ISSUE_AUTOMATION_REVISION,
};
use crate::domain::planning::evidence::{validate_evidence_identifier, validate_evidence_token};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueConfirmationTarget {
    CommentRequest {
        workspace: String,
        command_id: String,
        basis: crate::domain::issue_automation::comment_command::IssueCommentRequestBasis,
    },
    BindingResume {
        workspace: String,
        command_id: String,
        binding_id: String,
        expected_revision: u64,
        resume_basis: IssueBindingResumeBasis,
    },
    /// 현재 완료 기준 판의 한 기준만 면제한다. 전달·명세·통합 승인은 포함하지 않는다.
    CriterionWaiver {
        workspace: String,
        task_id: String,
        criterion_id: String,
        scope_id: String,
        acceptance_revision: u64,
        reason_digest: String,
    },
    Decision {
        workspace: String,
        decision_id: IssueDecisionId,
        option: String,
        basis: IssueDecisionBasis,
        decision_revision: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        criteria_digest: Option<String>,
    },
    Autonomy {
        workspace: String,
        command_id: String,
        from: IssueAutomationAutonomy,
        revision: u64,
        policy_version: String,
        cap: IssueAutomationAutonomy,
        to: IssueAutonomyLevel,
    },
    Mode {
        workspace: String,
        from: Option<IssueCollectionMode>,
        epoch: Option<u64>,
        revision: Option<u64>,
        to: IssueCollectionMode,
    },
}

impl IssueConfirmationTarget {
    pub fn workspace(&self) -> &str {
        match self {
            Self::CommentRequest { workspace, .. }
            | Self::BindingResume { workspace, .. }
            | Self::CriterionWaiver { workspace, .. }
            | Self::Decision { workspace, .. }
            | Self::Mode { workspace, .. }
            | Self::Autonomy { workspace, .. } => workspace,
        }
    }

    pub fn validate(&self) -> Result<(), IssueConfirmationError> {
        let workspace = self.workspace();
        if workspace.is_empty()
            || workspace.len() > 4096
            || workspace.trim() != workspace
            || workspace.chars().any(char::is_control)
        {
            return Err(IssueConfirmationError::Invalid);
        }
        match self {
            Self::CommentRequest { command_id, .. } => {
                validate_command_id(command_id).map_err(|_| IssueConfirmationError::Invalid)?;
            }
            Self::BindingResume {
                command_id,
                binding_id,
                expected_revision,
                resume_basis,
                ..
            } => {
                let binding_id = IssueAutomationBindingId::new(binding_id.clone())
                    .map_err(|_| IssueConfirmationError::Invalid)?;
                if validate_command_id(command_id).is_err()
                    || validate_binding_pause_id(&binding_id).is_err()
                    || *expected_revision >= MAX_ISSUE_AUTOMATION_REVISION
                    || resume_basis.validate().is_err()
                {
                    return Err(IssueConfirmationError::Invalid);
                }
            }
            Self::CriterionWaiver {
                task_id,
                criterion_id,
                scope_id,
                acceptance_revision,
                reason_digest,
                ..
            } => {
                // E1의 기준 ID는 내부 공백을 허용한다. native 대상은 정규화된 원본 ID를 보존한다.
                if validate_evidence_identifier(task_id).is_err()
                    || validate_evidence_identifier(criterion_id).is_err()
                    || validate_evidence_token(scope_id).is_err()
                    || !valid_revision(*acceptance_revision)
                    || validate_evidence_token(reason_digest).is_err()
                {
                    return Err(IssueConfirmationError::Invalid);
                }
            }
            Self::Decision {
                option,
                basis,
                decision_revision,
                criteria_digest,
                ..
            } => {
                if !identifier(option, MAX_ISSUE_DECISION_OPTION_BYTES)
                    || !valid_revision(*decision_revision)
                    || basis.validate().is_err()
                    || criteria_digest.as_ref().is_some_and(|digest| {
                        digest.len() != 64
                            || !digest
                                .bytes()
                                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                    })
                {
                    return Err(IssueConfirmationError::Invalid);
                }
            }
            Self::Autonomy {
                command_id,
                revision,
                policy_version,
                ..
            } => {
                if validate_command_id(command_id).is_err()
                    || *revision >= MAX_ISSUE_AUTOMATION_REVISION
                    || policy_version.len() != 64
                    || !policy_version.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(IssueConfirmationError::Invalid);
                }
            }
            Self::Mode {
                from,
                epoch,
                revision,
                ..
            } => match (from, epoch, revision) {
                (Some(_), Some(epoch), Some(revision))
                    if valid_revision(*epoch) && valid_revision(*revision) && revision >= epoch => {
                }
                (None, None, None) => {}
                _ => return Err(IssueConfirmationError::Invalid),
            },
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueConfirmationBinding {
    pub registration_id: String,
    pub connection_id: String,
    pub attachment_id: String,
    pub client_id: String,
    pub workspace: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueConfirmationIntent {
    pub binding: IssueConfirmationBinding,
    pub target: IssueConfirmationTarget,
    pub key: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueConfirmationPreview {
    pub target: IssueConfirmationTarget,
    pub display: IssueConfirmationDisplay,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueConfirmationDisplay {
    pub message: String,
    pub detail: String,
    pub confirm_label: String,
    /// 위의 세 글을 만든 값이다. 옛 Gateway 는 보내지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<IssueConfirmationText>,
}

impl From<IssueConfirmationText> for IssueConfirmationDisplay {
    fn from(text: IssueConfirmationText) -> Self {
        let [message, detail, confirm_label] = text.english();
        Self {
            message,
            detail,
            confirm_label,
            text: Some(text),
        }
    }
}

/// Gateway가 main 전용 broker에서 검증한 행동이다.
/// 직렬화/역직렬화가 없고 필드가 비공개라 client payload로 만들 수 없다.
/// 같은 논리 명령의 내부 복제는 허용하며 CommandMemory와 저장 CAS가 중복 효과를 막는다.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedHumanConfirmation {
    target: IssueConfirmationTarget,
    confirmation_ref: String,
}

/// broker가 확인을 소비하고 성공으로 답했다는 증거이다. 그 응답을 읽는 Gateway의 비공개 타입 하나만 구현한다.
/// 다른 crate의 구현은 컴파일러가 막지 못하므로 경계 시험이 구현과 발급을 한 곳으로 고정한다.
pub trait BrokerVerifiedAction {
    fn into_verified_parts(self) -> (IssueConfirmationTarget, String);
}

impl VerifiedHumanConfirmation {
    /// broker 검증 증거를 한 번 쓰고 발급한다.
    pub fn from_verified(
        action: impl BrokerVerifiedAction,
    ) -> Result<Self, IssueConfirmationError> {
        let (target, confirmation_ref) = action.into_verified_parts();
        Self::checked(target, confirmation_ref)
    }

    /// 시험에서만 broker 없이 만든다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn verified_in_test(
        target: IssueConfirmationTarget,
        confirmation_ref: String,
    ) -> Result<Self, IssueConfirmationError> {
        Self::checked(target, confirmation_ref)
    }

    fn checked(
        target: IssueConfirmationTarget,
        confirmation_ref: String,
    ) -> Result<Self, IssueConfirmationError> {
        target.validate()?;
        validate_issue_decision_confirmation_reference(&confirmation_ref)
            .map_err(|_| IssueConfirmationError::Invalid)?;
        Ok(Self {
            target,
            confirmation_ref,
        })
    }

    pub fn target(&self) -> &IssueConfirmationTarget {
        &self.target
    }

    pub fn reference(&self) -> &str {
        &self.confirmation_ref
    }

    pub fn require_target(
        &self,
        expected: &IssueConfirmationTarget,
    ) -> Result<(), IssueConfirmationError> {
        if self.target != *expected {
            return Err(IssueConfirmationError::ScopeMismatch);
        }
        Ok(())
    }
}

impl std::fmt::Debug for VerifiedHumanConfirmation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("VerifiedHumanConfirmation(<verified metadata>)")
    }
}

/// 신규 명령이 아무것도 바꾸지 않고 거절되는 이유다. 원문이나 비밀을 넣지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueConfirmationError {
    Required,
    ScopeMismatch,
    Invalid,
}

impl std::fmt::Display for IssueConfirmationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Required => "this action requires a Desktop human confirmation",
            Self::ScopeMismatch => "the human confirmation no longer matches this action",
            Self::Invalid => "the human confirmation metadata is invalid",
        })
    }
}

impl std::error::Error for IssueConfirmationError {}

fn identifier(value: &str, maximum: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum
        && !value
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
}

fn valid_revision(revision: u64) -> bool {
    revision > 0 && revision <= MAX_ISSUE_AUTOMATION_REVISION
}

#[cfg(test)]
mod tests;
