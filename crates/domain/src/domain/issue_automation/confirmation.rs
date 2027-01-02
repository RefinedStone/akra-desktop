//! 사람의 확인 창에 보일 값이다. 같은 값에서 영어 글을 만든다. Desktop 은 이 값으로 자기 말의 글을 만든다
//! (plan 60 §4.3). 값을 더하면 옛 Desktop 은 영어 글을 보인다: 모르는 값을 빼고 묻지 않는다.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::issue_automation::IssueAutomationAutonomy;
use crate::domain::issue_automation::collection::IssueCollectionMode;
use crate::domain::issue_automation::comment_command::IssueCommentCommandKind;
use crate::domain::issue_automation::criteria::{
    IssueWorkCriterion, IssueWorkCriterionChannel, IssueWorkVerificationRecipe,
};
use crate::domain::issue_automation::decision::IssueDecisionText;
use crate::domain::issue_automation::delivery::IssueDeliveryRiskReason;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IssueConfirmationText {
    CommentRequest {
        issue_id: String,
        comment_id: String,
        author_id: String,
        request: IssueCommentCommandKind,
    },
    BindingResume {
        binding_id: String,
        level: IssueAutomationAutonomy,
    },
    Mode {
        from: Option<IssueCollectionMode>,
        to: IssueCollectionMode,
    },
    Autonomy {
        from: IssueAutomationAutonomy,
        to: IssueAutomationAutonomy,
        cap: IssueAutomationAutonomy,
    },
    CriterionWaiver {
        task_title: String,
        criterion_id: String,
        acceptance_revision: u64,
        reason: String,
    },
    Decision {
        question: IssueConfirmationPhrase,
        label: IssueConfirmationPhrase,
        effect: IssueConfirmationPhrase,
        delivery: Option<IssueConfirmationDelivery>,
        criteria: Vec<IssueWorkCriterion>,
    },
}

/// 결정의 글이다. 커널이 만든 글에만 code 가 있다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueConfirmationPhrase {
    pub text: String,
    pub code: Option<IssueDecisionText>,
}

impl From<(String, Option<IssueDecisionText>)> for IssueConfirmationPhrase {
    fn from((text, code): (String, Option<IssueDecisionText>)) -> Self {
        Self { text, code }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IssueConfirmationDelivery {
    pub base_commit_sha: String,
    pub source_commit_sha: String,
    pub changed_files: u64,
    /// 바이너리가 있으면 전체 줄 수를 모른다.
    pub changed_lines: Option<u64>,
    pub reasons: Vec<IssueDeliveryRiskReason>,
}

impl IssueConfirmationText {
    /// 확인 창의 질문, 설명, 승인 단추이다.
    pub fn english(&self) -> [String; 3] {
        let (message, detail, confirm_label) = match self {
            Self::CommentRequest {
                issue_id,
                comment_id,
                author_id,
                request,
            } => (
                "Apply the recorded issue comment request one time?".to_owned(),
                format!(
                    "Issue: {issue_id}\nComment: {comment_id}\nAuthor: {author_id}\nRequest: {request:?}"
                ),
                "Apply request".to_owned(),
            ),
            Self::BindingResume { binding_id, level } => (
                "Start the issue automation of this binding again?".to_owned(),
                format!(
                    "Binding: {binding_id}\nCurrent autonomy level: {level:?}\n{RESUME_EFFECT}"
                ),
                "Resume automation".to_owned(),
            ),
            Self::Mode { from, to } => {
                let (message, confirm_label) = match to {
                    IssueCollectionMode::Observe => {
                        ("Turn on issue observation?", "Turn on observation")
                    }
                    IssueCollectionMode::Off => {
                        ("Turn off issue observation?", "Turn off observation")
                    }
                };
                let detail = format!(
                    "Current: {}\nNew: {}",
                    mode_label(*from),
                    mode_label(Some(*to))
                );
                (message.to_owned(), detail, confirm_label.to_owned())
            }
            Self::Autonomy { from, to, cap } => (
                "Change the autonomy level of the issue automation?".to_owned(),
                autonomy_detail(*from, *to, *cap),
                "Change level".to_owned(),
            ),
            Self::CriterionWaiver {
                task_title,
                criterion_id,
                acceptance_revision,
                reason,
            } => (
                "Waive this done criterion?".to_owned(),
                format!(
                    "Task: {task_title}\nCriterion: {criterion_id}\nCriteria revision: {acceptance_revision}\nReason: {reason}\n\n{WAIVER_EFFECT}"
                ),
                "Waive this criterion".to_owned(),
            ),
            Self::Decision {
                question,
                label,
                effect,
                delivery,
                criteria,
            } => (
                question.text.clone(),
                decision_detail(label, effect, delivery.as_ref(), criteria),
                label.text.clone(),
            ),
        };
        [message, detail, confirm_label]
    }
}

const RESUME_EFFECT: &str = "Akra decides new permissions with the current policy. Permissions from before the pause and late requests are not used again. The hold, handover, and cancel states of each work stay.";
const WAIVER_EFFECT: &str = "This waiver applies to the current criteria revision. It stays when the source tree changes, and it ends when the criteria revision changes. The approvals of the specification, the delivery, and the merge are separate and still necessary.";

fn mode_label(mode: Option<IssueCollectionMode>) -> &'static str {
    match mode {
        Some(IssueCollectionMode::Off) => "Off",
        Some(IssueCollectionMode::Observe) => "Observe",
        None => "Observe (default)",
    }
}

fn autonomy_detail(
    from: IssueAutomationAutonomy,
    to: IssueAutomationAutonomy,
    cap: IssueAutomationAutonomy,
) -> String {
    let consent = match to {
        IssueAutomationAutonomy::Gated => {
            "\nGated puts the issues that the policy permits to start automatically in the queue, and does not ask each time. The limits of the user file for concurrent work, starts per day, and attempts per issue apply. The delivery and the merge need a review by a person. Runs follow the parallel run setting, which you turn on separately."
        }
        IssueAutomationAutonomy::Auto => {
            "\nAuto starts the issues that the policy permits, and delivers the changes that meet the conditions. If the repository is public, or if Akra cannot check who can see it, the level is limited to Propose. A delivery is possible only if the verification is enforced and the required criteria are met. The approvals by a person that the policy sets also stay. If you did not separately permit an automatic merge for this run, the PR needs approval by a person. The choice of Auto alone does not turn on the automatic merge. The limits for concurrent work, starts per day, and attempts per issue apply, and also the parallel run setting, which you turn on separately."
        }
        _ => "",
    };
    format!(
        "Current: {from:?}\nNew: {to:?}\nLimit of the user policy: {cap:?}\nAkra withdraws the permissions of the work in progress and decides again with the current policy.{consent}"
    )
}

fn decision_detail(
    label: &IssueConfirmationPhrase,
    effect: &IssueConfirmationPhrase,
    delivery: Option<&IssueConfirmationDelivery>,
    criteria: &[IssueWorkCriterion],
) -> String {
    let mut detail = format!("Choice: {}\nEffect: {}", label.text, effect.text);
    if let Some(delivery) = delivery {
        let lines = delivery.changed_lines.map_or_else(
            || "not known, because there is a binary change".to_owned(),
            |lines| lines.to_string(),
        );
        let reasons = delivery
            .reasons
            .iter()
            .map(|reason| match reason {
                IssueDeliveryRiskReason::ProtectedPath => "change of a protected path",
                IssueDeliveryRiskReason::DiffTooLarge => "larger than the automatic delivery limit",
                IssueDeliveryRiskReason::BinaryDiff => "binary change",
            })
            .collect::<Vec<_>>()
            .join(", ");
        detail.push_str(&format!(
            "\n\nBase commit: {}\nDelivery commit: {}\nChanged files: {}\nChanged lines: {lines}\nReview reasons: {reasons}",
            delivery.base_commit_sha, delivery.source_commit_sha, delivery.changed_files,
        ));
    }
    if criteria.is_empty() {
        return detail;
    }
    detail.push_str("\n\nDone criteria (fixed for the first task when the work starts):");
    for criterion in criteria {
        let channel = match criterion.channel {
            IssueWorkCriterionChannel::Command => "Command",
            IssueWorkCriterionChannel::Data => "Data",
            IssueWorkCriterionChannel::Http => "HTTP",
            IssueWorkCriterionChannel::Screen => "Screen",
        };
        let recipe = match criterion.verification_recipe {
            Some(IssueWorkVerificationRecipe::GitDiffCheckV1) => {
                "Git diff check for whitespace errors and conflict markers"
            }
            Some(IssueWorkVerificationRecipe::RepoGitGrepV1) => {
                "search for the text that the repository declares (confirmed for each run)"
            }
            Some(IssueWorkVerificationRecipe::RepoSnapshotTestV1) => {
                "comparison of the expected file and the result file (confirmed for each run)"
            }
            Some(IssueWorkVerificationRecipe::RepoDeclaredCommandV1) => {
                "run of the command that the repository declares (confirmed for each run)"
            }
            None => "none",
        };
        detail.push_str(&format!(
            "\n\n[{}] {}\nChannel: {channel} / Required: {} / Check by the host: {recipe}",
            criterion.id,
            criterion.scenario,
            if criterion.essential { "yes" } else { "no" },
        ));
    }
    detail
}
