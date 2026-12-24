/*
 * LLM 품질 검토의 권고이다 (#2414, #2430). 권고는 글의 제안일 뿐이다. 이 모듈에는 게시, 복원, 검증 통과를
 * 만드는 값이 없다: `IssueValidationPassed` 와 `IssueSharedCopy` 를 만들지 않는다.
 *
 * 적용한 결과는 로컬 초안이다. 공유본이 되려면 `mask_issue_text` 와
 * `validate_issue` 를 다시 지나야 한다.
 */
use serde::{Deserialize, Serialize};

/// 권고가 가리키는 칸이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueReviewField {
    Title,
    Body,
}

/// 권고 하나이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IssueReviewSuggestion {
    pub field: IssueReviewField,
    /// 품질 문제의 설명이다.
    pub problem: String,
    /// 칸에서 바꿀 글이다. 칸에 한 번만 있어야 한다.
    pub original_text: String,
    /// `original_text` 를 대신할 글이다.
    pub suggested_text: String,
}
