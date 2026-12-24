use crate::domain::issue_validation::IssueValidationPassed;
use crate::domain::issue_work::{
    IssueFieldHash, IssuePublishApproval, IssueReference, IssueWriteOperation,
};

/*
 * 승인한 공유본으로 기존 이슈의 제목과 본문을 고치는 요청과 그 승인 검사이다 (#2423). 쓰기는 게시 의도를 기록하는
 * `issue_publish_journal` (#2424)만 한다.
 */

/// 승인한 공유본으로 이슈를 고치는 요청이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueApprovedPublishRequest {
    pub issue: IssueReference,
    /// 게시 관문(`gate_issue_publish`)을 지난 글이다. 이 글만 보낸다.
    pub validated: IssueValidationPassed,
    pub approval: IssuePublishApproval,
    /// 사용자가 편집을 시작한 원격 글의 필드 해시이다.
    pub edit_basis: IssueFieldHash,
    /// 지금의 이슈 정책 판이다.
    pub policy_version: String,
    /// 지금의 템플릿 판이다. 템플릿이 없으면 `None` 이다.
    pub template_version: Option<String>,
}

/// 승인이 보낼 값과 다른 부분이다. 사용자가 다시 승인해야 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuePublishRefusal {
    /// 승인이 다른 이슈의 것이거나 본문 쓰기 승인이 아니다.
    Target,
    /// 보낼 제목이나 본문이 승인한 글과 다르다.
    SharedCopy,
    /// 승인한 뒤에 정책 판이 바뀌었다.
    PolicyVersion,
    /// 승인한 뒤에 템플릿 판이 바뀌었다.
    TemplateVersion,
}

/// 승인의 대상, 글의 해시, 정책 판, 템플릿 판이 지금 보낼 값과 같은지 본다. 다르면 원격을 부르지 않는다.
pub(crate) fn approval_refusal(
    request: &IssueApprovedPublishRequest,
) -> Option<IssuePublishRefusal> {
    let approval = &request.approval;
    let shared_copy = request.validated.shared_copy();
    if !approval
        .write
        .authorizes(&request.issue, IssueWriteOperation::Body)
    {
        Some(IssuePublishRefusal::Target)
    } else if approval.shared_copy_hash
        != IssueFieldHash::of_fields(&shared_copy.title, &shared_copy.body)
    {
        Some(IssuePublishRefusal::SharedCopy)
    } else if approval.policy_version != request.policy_version {
        Some(IssuePublishRefusal::PolicyVersion)
    } else if approval.template_version != request.template_version {
        Some(IssuePublishRefusal::TemplateVersion)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::issue_validation::{IssueRequirements, validate_issue};
    use crate::domain::issue_work::{
        IssueProjectScope, IssueProvider, IssueSharedCopy, IssueWriteApproval,
    };

    fn issue() -> IssueReference {
        IssueReference {
            provider: IssueProvider::GitHub,
            server_id: "github.com".to_string(),
            repository_id: "R_1".to_string(),
            issue_id: "I_1".to_string(),
            project_scope: IssueProjectScope {
                workspace_dir: "/work/project".to_string(),
            },
        }
    }

    fn copy(title: &str, body: &str) -> IssueSharedCopy {
        IssueSharedCopy {
            title: title.to_string(),
            body: body.to_string(),
        }
    }

    fn validated(shared_copy: &IssueSharedCopy) -> IssueValidationPassed {
        let requirements = IssueRequirements {
            template_fields: Vec::new(),
            required_sections: Vec::new(),
        };
        validate_issue(shared_copy, &requirements).expect("valid")
    }

    fn request() -> IssueApprovedPublishRequest {
        IssueApprovedPublishRequest {
            issue: issue(),
            validated: validated(&copy("New title", "new body")),
            approval: IssuePublishApproval {
                write: IssueWriteApproval {
                    issue: issue(),
                    operation: IssueWriteOperation::Body,
                },
                shared_copy_hash: IssueFieldHash::of_fields("New title", "new body"),
                policy_version: "policy-1".to_string(),
                template_version: Some("template-1".to_string()),
            },
            edit_basis: IssueFieldHash::of_fields("Old title", "old body"),
            policy_version: "policy-1".to_string(),
            template_version: Some("template-1".to_string()),
        }
    }

    #[test]
    fn only_the_approved_values_pass() {
        let other_issue = IssueReference {
            issue_id: "I_2".to_string(),
            ..issue()
        };
        let mut board_approval = request();
        board_approval.approval.write.operation = IssueWriteOperation::BoardField;
        let cases = [
            (
                IssueApprovedPublishRequest {
                    issue: other_issue,
                    ..request()
                },
                IssuePublishRefusal::Target,
            ),
            (board_approval, IssuePublishRefusal::Target),
            // 제목만, 본문만 다른 글.
            (
                IssueApprovedPublishRequest {
                    validated: validated(&copy("New title!", "new body")),
                    ..request()
                },
                IssuePublishRefusal::SharedCopy,
            ),
            (
                IssueApprovedPublishRequest {
                    validated: validated(&copy("New title", "new body\n")),
                    ..request()
                },
                IssuePublishRefusal::SharedCopy,
            ),
            (
                IssueApprovedPublishRequest {
                    policy_version: "policy-2".to_string(),
                    ..request()
                },
                IssuePublishRefusal::PolicyVersion,
            ),
            (
                IssueApprovedPublishRequest {
                    template_version: None,
                    ..request()
                },
                IssuePublishRefusal::TemplateVersion,
            ),
        ];
        assert_eq!(approval_refusal(&request()), None);
        for (request, refusal) in cases {
            assert_eq!(approval_refusal(&request), Some(refusal));
        }
    }
}
