use super::*;
use crate::adapter::outbound::issue_review_model_fake::FakeIssueReviewModelAdapter;
use crate::application::service::issue_masking::mask_issue_text;
use crate::application::service::issue_validation::gate_issue_publish;
use crate::domain::issue_policy::IssueDisclosurePolicy;
use crate::domain::issue_review::IssueReviewField;
use crate::domain::issue_validation::{IssueRequirements, IssueValidationPassed, validate_issue};
use crate::domain::issue_work::IssueSharedCopy;

fn requirements() -> IssueRequirements {
    IssueRequirements {
        template_fields: Vec::new(),
        required_sections: vec!["Steps".to_string()],
    }
}

fn passed() -> IssueValidationPassed {
    let shared_copy = IssueSharedCopy {
        title: "Crash".to_string(),
        body: "## Steps\n\n1. Run it with [masked-1]\n".to_string(),
    };
    validate_issue(&shared_copy, &requirements()).expect("valid draft")
}

fn suggestions_reply(original: &str, suggested: &str) -> String {
    serde_json::json!({
        "suggestions": [{
            "field": "body",
            "problem": "The steps do not say which command fails.",
            "originalText": original,
            "suggestedText": suggested,
        }]
    })
    .to_string()
}

#[test]
fn model_gets_only_the_validated_shared_draft_and_returns_structured_suggestions() {
    let model =
        FakeIssueReviewModelAdapter::replying(&suggestions_reply("1. Run it", "1. Run `akra`"));

    let outcome = review_issue_draft(&passed(), &model);

    let IssueReviewOutcome::Suggestions(suggestions) = outcome else {
        panic!("expected suggestions: {outcome:?}");
    };
    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0].field, IssueReviewField::Body);
    assert_eq!(suggestions[0].original_text, "1. Run it");
    assert_eq!(suggestions[0].suggested_text, "1. Run `akra`");
    let requests = model.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].instructions, ISSUE_DRAFT_REVIEW_SKILL_TEXT);
    assert_eq!(
        requests[0].draft_json,
        r###"{"title":"Crash","body":"## Steps\n\n1. Run it with [masked-1]\n"}"###
    );
}

#[test]
fn refusal_returns_the_reason_and_no_suggestions() {
    let model = FakeIssueReviewModelAdapter::replying(
        "```json\n{\"refusal\": \"The draft is not an issue report.\"}\n```",
    );

    assert_eq!(
        review_issue_draft(&passed(), &model),
        IssueReviewOutcome::Refused {
            reason: "The draft is not an issue report.".to_string()
        }
    );
}

#[test]
fn model_failure_and_invalid_replies_fail_without_changing_the_draft() {
    let before = passed();
    let failing = FakeIssueReviewModelAdapter::failing("model is unavailable");
    let outcome = review_issue_draft(&before, &failing);
    assert!(
        matches!(&outcome, IssueReviewOutcome::Failed { reason } if reason.contains("model is unavailable")),
        "{outcome:?}"
    );

    for reply in [
        "I think the draft is fine.",
        "{}",
        // 권고는 글만 바꾼다. 게시나 검증 변경 같은 다른 칸이 있는 답은 받지 않는다.
        r#"{"suggestions": [], "publish": true}"#,
        r#"{"suggestions": [{"field": "labels", "problem": "p", "originalText": "a", "suggestedText": "b"}]}"#,
        r#"{"suggestions": [{"field": "body", "problem": "p", "originalText": "a", "suggestedText": "b", "requiredValidation": false}]}"#,
    ] {
        let model = FakeIssueReviewModelAdapter::replying(reply);
        assert!(
            matches!(
                review_issue_draft(&before, &model),
                IssueReviewOutcome::Failed { .. }
            ),
            "{reply}"
        );
    }
    assert_eq!(before, passed());
}

#[test]
fn applied_suggestion_is_a_new_draft_that_passes_masking_and_validation_again() {
    let passed = passed();
    let shared_copy = passed.shared_copy();
    let apply = |original: &str, suggested: &str| {
        let model = FakeIssueReviewModelAdapter::replying(&suggestions_reply(original, suggested));
        let IssueReviewOutcome::Suggestions(suggestions) = review_issue_draft(&passed, &model)
        else {
            panic!("expected suggestions");
        };
        let applied =
            apply_issue_review_suggestion(&shared_copy.title, &shared_copy.body, &suggestions[0])
                .expect("applied");
        // 적용한 결과는 로컬 초안이다: 마스킹과 게시 관문을 다시 지난다.
        let masked = mask_issue_text(
            &applied.title,
            &applied.body,
            &[],
            &IssueDisclosurePolicy::builtin(),
        )
        .expect("masked");
        gate_issue_publish(&masked.shared_copy, Some(&requirements()))
    };

    let allowed = apply("1. Run it", "1. Run `akra`").expect("valid after the edit");
    assert_eq!(
        allowed.shared_copy().body,
        "## Steps\n\n1. Run `akra` with [masked-1]\n"
    );
    // 필수 섹션을 없애는 권고는 적용해도 게시 관문을 지나지 못한다.
    assert!(apply("## Steps", "Steps").is_err());
    // 처음의 통과 결과는 그대로이다.
    assert_eq!(
        passed.shared_copy().body,
        "## Steps\n\n1. Run it with [masked-1]\n"
    );
}
