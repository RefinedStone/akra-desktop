use serde::{Deserialize, Serialize};

use crate::application::port::outbound::issue_review_model_port::{
    IssueReviewModelPort, IssueReviewModelRequest,
};
use crate::domain::issue_review::IssueReviewSuggestion;
// 사용자가 고른 권고의 적용이다. 클라이언트는 이 서비스로 검토와 적용을 함께 쓴다.
pub use crate::domain::issue_review::{
    IssueReviewAppliedDraft, IssueReviewApplyError, apply_issue_review_suggestion,
};
use crate::domain::issue_validation::IssueValidationPassed;

/*
 * 검증된 공유 초안의 품질을 모델로 검토한다 (#2430).
 *
 * 입력은 `IssueValidationPassed` 뿐이다: 가리고 필수 검증을 통과한 글만 모델에 간다. 출력은 권고뿐이다.
 * 이 서비스는 게시, 복원, 검증 규칙 변경을 하지 않고 `IssueValidationPassed` 를 만들지 않는다.
 * 사용자가 권고를 적용하면 (`apply_issue_review_suggestion`) 그 결과는 로컬 초안이고, 마스킹과
 * 정책 검증을 다시 지난다.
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

/// 검증을 통과한 공유 초안을 검토한다. 실패와 거부는 초안, 검증 결과, 게시 상태를 바꾸지 않는다.
pub fn review_issue_draft(
    passed: &IssueValidationPassed,
    model: &dyn IssueReviewModelPort,
) -> IssueReviewOutcome {
    match model.review(model_request(passed)) {
        Ok(reply) => parse_model_reply(&reply),
        Err(error) => IssueReviewOutcome::Failed {
            reason: format!("the review model failed: {error:#}"),
        },
    }
}

pub(crate) fn model_request(passed: &IssueValidationPassed) -> IssueReviewModelRequest {
    let shared_copy = passed.shared_copy();
    IssueReviewModelRequest {
        instructions: ISSUE_DRAFT_REVIEW_SKILL_TEXT.to_owned(),
        draft_json: serde_json::to_string(&IssueReviewDraftInput {
            title: &shared_copy.title,
            body: &shared_copy.body,
        })
        .expect("issue review input is plain text fields"),
    }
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
