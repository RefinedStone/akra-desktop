use serde::{Deserialize, Serialize};

use crate::domain::issue_review::IssueReviewSuggestion;
use crate::domain::issue_validation::IssueValidationPassed;

/*
 * 검증된 공유 초안의 품질 검토에 쓰는 모델의 입력과 답이다 (#2430). 모델은 부르는 쪽이 부른다.
 *
 * 입력은 `IssueValidationPassed` 뿐이다: 가리고 필수 검증을 통과한 글만 모델에 간다. 출력은 권고뿐이다.
 * 이 서비스는 게시, 복원, 검증 규칙 변경을 하지 않고 `IssueValidationPassed` 를 만들지 않는다.
 * 사용자가 권고를 적용한 결과는 로컬 초안이고, 마스킹과 정책 검증을 다시 지난다.
 */

/// 검토 스킬의 지시문이다.
pub const ISSUE_DRAFT_REVIEW_SKILL_TEXT: &str =
    include_str!("../../../../../assets/app-server/skills/akra-issue-draft-review/SKILL.md");

#[derive(Serialize)]
struct IssueReviewDraftInput<'a> {
    title: &'a str,
    body: &'a str,
}

/// 모델의 답이다. `refusal` 이 있으면 거부이다.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IssueReviewModelReply {
    refusal: Option<String>,
    suggestions: Option<Vec<IssueReviewSuggestion>>,
}

/// 검토 한 번의 결과이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IssueReviewOutcome {
    /// 구조화된 권고이다. 빈 목록은 "문제 없음"이다.
    Suggestions(Vec<IssueReviewSuggestion>),
    /// 모델이 검토를 거부했다.
    Refused { reason: String },
    /// 모델을 부르지 못했거나 답을 해석하지 못했다.
    Failed { reason: String },
}

/// 검토할 초안의 JSON 이다 (`title`, `body`).
pub(crate) fn draft_json(passed: &IssueValidationPassed) -> String {
    let shared_copy = passed.shared_copy();
    serde_json::to_string(&IssueReviewDraftInput {
        title: &shared_copy.title,
        body: &shared_copy.body,
    })
    .expect("issue review input is plain text fields")
}

pub fn parse_model_reply(reply: &str) -> IssueReviewOutcome {
    // 모델은 JSON 을 코드 울타리로 감싸기도 한다.
    let json = reply
        .trim()
        .trim_start_matches("```json")
        .trim_matches('`')
        .trim();
    match serde_json::from_str::<IssueReviewModelReply>(json) {
        Ok(IssueReviewModelReply {
            refusal: Some(reason),
            ..
        }) => IssueReviewOutcome::Refused { reason },
        Ok(IssueReviewModelReply {
            suggestions: Some(suggestions),
            ..
        }) => IssueReviewOutcome::Suggestions(suggestions),
        Ok(_) => IssueReviewOutcome::Failed {
            reason: "the review reply has no suggestions and no refusal".to_string(),
        },
        Err(error) => IssueReviewOutcome::Failed {
            reason: format!("the review reply is not valid: {error}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::issue_review::IssueReviewField;
    use crate::domain::issue_validation::{IssueRequirements, validate_issue};
    use crate::domain::issue_work::IssueSharedCopy;

    #[test]
    fn the_model_input_is_only_the_validated_shared_draft() {
        let shared_copy = IssueSharedCopy {
            title: "Crash".to_string(),
            body: "## Steps\n\n1. Run it with [masked-1]\n".to_string(),
        };
        let requirements = IssueRequirements {
            template_fields: Vec::new(),
            required_sections: vec!["Steps".to_string()],
        };
        let passed = validate_issue(&shared_copy, &requirements).expect("valid draft");

        assert_eq!(
            draft_json(&passed),
            r###"{"title":"Crash","body":"## Steps\n\n1. Run it with [masked-1]\n"}"###
        );
    }

    #[test]
    fn a_reply_gives_structured_suggestions_or_the_refusal() {
        let suggestion = r#"{"suggestions": [{"field": "body", "problem": "p", "originalText": "1. Run it", "suggestedText": "1. Run `akra`"}]}"#;
        assert_eq!(
            parse_model_reply(suggestion),
            IssueReviewOutcome::Suggestions(vec![IssueReviewSuggestion {
                field: IssueReviewField::Body,
                problem: "p".to_string(),
                original_text: "1. Run it".to_string(),
                suggested_text: "1. Run `akra`".to_string(),
            }])
        );
        assert_eq!(
            parse_model_reply("```json\n{\"refusal\": \"The draft is not an issue report.\"}\n```"),
            IssueReviewOutcome::Refused {
                reason: "The draft is not an issue report.".to_string()
            }
        );
    }

    #[test]
    fn an_invalid_reply_fails() {
        for reply in [
            "I think the draft is fine.",
            "{}",
            // 권고는 글만 바꾼다. 게시나 검증 변경 같은 다른 칸이 있는 답은 받지 않는다.
            r#"{"suggestions": [], "publish": true}"#,
            r#"{"suggestions": [{"field": "labels", "problem": "p", "originalText": "a", "suggestedText": "b"}]}"#,
            r#"{"suggestions": [{"field": "body", "problem": "p", "originalText": "a", "suggestedText": "b", "requiredValidation": false}]}"#,
        ] {
            assert!(
                matches!(parse_model_reply(reply), IssueReviewOutcome::Failed { .. }),
                "{reply}"
            );
        }
    }
}
