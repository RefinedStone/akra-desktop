//! 게시용 미리보기와 별도로 현재 초안의 AI 전달 공유본만 검사한다.
//! 원문, 복원 평문, 안정 이슈 ID, 장부 또는 실행 승인을 만들지 않는다.
use super::*;
use crate::application::service::issue_automation_policy::IssueAutomationPolicyService;
use crate::domain::issue_automation::IssueAutomationAutonomy;
use crate::domain::issue_automation::policy::{
    IssueAutomationCloseWhen, IssueAutomationGate, IssueAutomationGateAction,
    IssueAutomationRiskClass, validate_text_value,
};
use crate::domain::issue_automation::triage::{
    IssueReadinessInput, IssueTriageReadiness, IssueTriageReasonCode, inspect_issue_readiness,
};

pub(super) fn inspect(
    policy_service: Option<&IssueAutomationPolicyService>,
    (workspace, provider): (&str, crate::domain::issue_work::IssueProvider),
    conventions: &Conventions,
    text: &IssueDraftText,
    expected_labels: &[String],
) -> IssueDraftReadiness {
    let Some(policy_service) = policy_service else {
        return blocked(IssueDraftReadinessBlocker::AutomationPolicyUnavailable);
    };
    let resolved = match policy_service.resolve(workspace) {
        Ok(policy) => policy,
        Err(error) => {
            let mut result = blocked(IssueDraftReadinessBlocker::PolicyBlocked);
            if let IssueDraftReadiness::CannotAssess { policy_error, .. } = &mut result {
                *policy_error = Some(IssueDraftReadinessPolicyError {
                    scope: error.scope.label(),
                    field: error.field,
                    reason: error.reason,
                });
            }
            return result;
        }
    };
    let Some(requirements) = requirements(conventions) else {
        return blocked(IssueDraftReadinessBlocker::RequirementsUnavailable);
    };
    if expected_labels.len() > 100
        || expected_labels
            .iter()
            .any(|label| validate_text_value(label, "expected_labels").is_err())
    {
        return blocked(IssueDraftReadinessBlocker::InvalidLabels);
    }
    let mut labels = expected_labels.to_vec();
    labels.sort();
    labels.dedup();

    let shared_copy = match super::ai_copy::masked(
        conventions,
        text,
        super::ai_copy::AiCopyPurpose::ReadinessPreview,
    ) {
        Ok(shared_copy) => shared_copy,
        Err(reason) => return blocked(reason),
    };
    let result = match inspect_issue_readiness(IssueReadinessInput {
        provider,
        shared_copy: &shared_copy,
        requirements: &requirements,
        policy: &resolved.policy,
        labels: &labels,
        labels_complete: true,
        held: false,
    }) {
        Ok(result) => result,
        Err(_) => return blocked(IssueDraftReadinessBlocker::InvalidInput),
    };
    IssueDraftReadiness::Assessed {
        assessment: Box::new(IssueDraftReadinessAssessment {
            preview_only: true,
            readiness: result.readiness,
            summary: match result.readiness {
                IssueTriageReadiness::Ready => "The conditions are satisfied.",
                IssueTriageReadiness::NeedsInfo => "The execution contract is not complete.",
                IssueTriageReadiness::Unknown => {
                    "The current contents are not sufficient to check whether it is ready."
                }
            },
            missing_sections: result.missing_sections,
            errors: result
                .validation_errors
                .iter()
                .map(validation_error)
                .collect(),
            risk_class: result.risk_class,
            risk_summary: match result.risk_class {
                IssueAutomationRiskClass::Low => "Low",
                IssueAutomationRiskClass::Normal => "Normal",
                IssueAutomationRiskClass::High => "High",
            },
            effective_mode: result.effective_mode,
            assumed_mode: result.assumed_mode,
            mode_summary: format!(
                "Gates use: {} · The observation report assumes: {}",
                mode_summary(result.effective_mode),
                mode_summary(result.assumed_mode),
            ),
            expected_gates: result
                .expected_gates
                .into_iter()
                .map(|gate| {
                    let off = gate.gate == IssueAutomationGate::Close
                        && resolved.policy.close.when == IssueAutomationCloseWhen::Never;
                    IssueDraftExpectedGate {
                        gate: gate.gate,
                        action: gate.action,
                        off,
                        summary: gate_summary(gate.gate),
                        action_summary: if off {
                            "Close is off"
                        } else {
                            action_summary(gate.action)
                        },
                    }
                })
                .collect(),
            reasons: result
                .reasons
                .into_iter()
                .map(|code| IssueDraftReadinessReason {
                    code,
                    summary: reason_summary(code),
                })
                .collect(),
            policy_version: resolved.version,
            disclosure_policy_version: conventions.policy_version.clone(),
            shared_copy_hash: IssueFieldHash::of_fields(&shared_copy.title, &shared_copy.body),
        }),
    }
}

pub(super) fn attach(preview: &mut IssueDraftPreview, value: IssueDraftReadiness) {
    let target = match preview {
        IssueDraftPreview::Ready { readiness, .. }
        | IssueDraftPreview::NeedsConfirmation { readiness, .. }
        | IssueDraftPreview::InvalidSpan { readiness, .. } => readiness,
    };
    *target = Some(Box::new(value));
}

pub(super) fn blocked(reason: IssueDraftReadinessBlocker) -> IssueDraftReadiness {
    use IssueDraftReadinessBlocker::*;
    let (summary, next_summary) = match reason {
        AutomationPolicyUnavailable => (
            "The readiness check is not available.",
            "Check the Gateway connection, then make the preview again.",
        ),
        PolicyBlocked => (
            "Readiness cannot be checked, because the automation policy could not be read or understood.",
            "Find the cause in the policy view of the Issues tab. The approval to publish is separate and stays.",
        ),
        RequirementsUnavailable => (
            "The required sections or the template requirements could not be checked.",
            "Check the issue policy and the templates of the project.",
        ),
        DisclosureConfirmationRequired => (
            "The policy for sharing with AI requires that the user confirms some parts.",
            "Remove those parts, or check the policy for sharing with AI. Then check again.",
        ),
        InvalidSpan => (
            "The sensitive parts do not match the current draft.",
            "Mark the sensitive parts again.",
        ),
        InvalidLabels => (
            "The format or the number of the expected labels is not supported.",
            "Enter 100 label names or fewer. Names must not be empty.",
        ),
        FrozenDraft => (
            "The readiness check of the current draft does not apply to a recorded publication.",
            "Check the conditions in a new draft. You can still see the recorded result.",
        ),
        InvalidInput => (
            "Readiness cannot be checked with the current input.",
            "Check the values of the draft and of the policy, then check again.",
        ),
    };
    IssueDraftReadiness::CannotAssess {
        reason,
        summary,
        next_summary,
        policy_error: None,
    }
}

fn mode_summary(mode: IssueAutomationAutonomy) -> &'static str {
    match mode {
        IssueAutomationAutonomy::Off => "Off",
        IssueAutomationAutonomy::Observe => "Observe",
        IssueAutomationAutonomy::Propose => "Propose",
        IssueAutomationAutonomy::Gated => "Gated",
        IssueAutomationAutonomy::Auto => "Auto",
    }
}

fn gate_summary(gate: IssueAutomationGate) -> &'static str {
    match gate {
        IssueAutomationGate::Start => "Start",
        IssueAutomationGate::Spec => "Done criteria",
        IssueAutomationGate::Plan => "Plan",
        IssueAutomationGate::Delivery => "Delivery",
        IssueAutomationGate::Merge => "Merge",
        IssueAutomationGate::Close => "Close issue",
    }
}

fn action_summary(action: IssueAutomationGateAction) -> &'static str {
    match action {
        IssueAutomationGateAction::Human => "Confirmation by a person",
        IssueAutomationGateAction::TimeoutDefault => "Recommended choice after the deadline",
        IssueAutomationGateAction::TimeoutArbiter => "Arbiter after the deadline",
        IssueAutomationGateAction::Auto => "Automatic by policy",
    }
}

fn reason_summary(reason: IssueTriageReasonCode) -> &'static str {
    // Presentation only: the shared evaluator owns every decision and gate.
    match reason.as_str() {
        "title_missing" => "The title of the shared copy is empty.",
        "required_section_missing" => "A required section is missing or empty.",
        "criteria_missing" => "There are no done criteria.",
        "criteria_not_list" => "Write the done criteria as a bulleted, numbered, or check list.",
        "issue_too_large" => "The draft is larger than the limit of the readiness check.",
        "unsupported_content" => "There is content that is not supported.",
        "masked_content" => "Readiness cannot be fully checked, because some parts are masked.",
        "metadata_incomplete" => {
            "Not all conditions that are necessary for the assessment could be checked."
        }
        "high_risk" => "The risk is high, so a person must confirm.",
        "held_or_manual" => "The expected labels set a hold or manual processing.",
        "protected_path" => "The scope that the draft mentions includes a protected path.",
        "policy_human_required" => {
            "An additional rule of the policy requires that a person confirms."
        }
        "budget_exhausted" => "It cannot start automatically, because the budget limit is 0.",
        "mode_off" => "The effective automation level is off.",
        "observation_only" => "The current policy only observes.",
        "execution_grant_required" => "The readiness check does not approve a run.",
        "close_disabled" => "This check does not close the issue.",
        _ => "The conditions of the issue must be checked again after it is published.",
    }
}
