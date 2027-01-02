//! 밖에서 열린 PR 을 찾고, 읽고, 합치는 경계이다 (#4437). 이어도 되는지와 합쳐도 되는지는 부르는 쪽이 정한다.

use chrono::{DateTime, Utc};

use crate::application::port::outbound::github_pr_validation_port::{
    GithubPrMergeState, GithubPrValidationError,
};
use crate::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};

pub trait GithubPullRequestPort: Send + Sync {
    /// `repository` (`owner/name`) 에서 `since` 부터 열린 PR 을 새것부터 준다. 닫힌 PR 과 합친 PR 도 준다.
    /// GitHub 의 시각은 초 단위이므로 `since` 와 같은 초에 열린 PR 도 들어간다.
    fn find_opened_since(
        &self,
        repository: &str,
        since: DateTime<Utc>,
    ) -> Result<GithubPullRequestListing, GithubPrValidationError>;

    fn read(
        &self,
        target: &GithubPullRequestTarget,
    ) -> Result<GithubPullRequestObservation, GithubPrValidationError>;

    /// `Err` 이면 이 호출은 PR 을 합치지 않았다. 보낸 뒤에 결과를 모르면 `Ok(Unknown)` 이다.
    /// 보내기 전에 늘 PR 을 읽으므로, `Unknown` 뒤에 다시 불러도 이미 합친 PR 에는 보내지 않는다.
    fn merge(
        &self,
        request: &GithubPullRequestMergeRequest,
    ) -> Result<GithubPullRequestMergeOutcome, GithubPrValidationError>;

    /// 사전 조회가 있는 어댑터는 조회와 계정 확인 뒤 쓰기 직전에 다시 확인한다.
    fn merge_if(
        &self,
        request: &GithubPullRequestMergeRequest,
        allowed: &dyn Fn() -> bool,
    ) -> Result<GithubPullRequestMergeOutcome, GithubPrValidationError> {
        if allowed() {
            self.merge(request)
        } else {
            Ok(GithubPullRequestMergeOutcome::BlockedByRules)
        }
    }

    /// A JSON watch repair may be sent only if the provider atomically compares
    /// the verified repository, PR, head, target branch and exact base tip as
    /// part of the merge itself, after the final local authority check.
    ///
    /// A preflight GET followed by a head-only merge is NOT this operation.
    /// Err or AtomicBaseUnsupported means definitely no merge was sent.
    /// A lost reply after dispatch must remain Unknown (or be reconciled by
    /// read-only evidence); it must never be retried as an ordinary merge.
    fn merge_exact_repair_if(
        &self,
        _request: &GithubExactRepairMergeRequest,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<GithubPullRequestMergeOutcome, GithubPrValidationError> {
        Ok(GithubPullRequestMergeOutcome::AtomicBaseUnsupported)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequest {
    /// GitHub 의 node ID 이다. 저장소의 이름을 바꾸어도 같다.
    pub repository_id: String,
    pub number: u64,
    pub url: String,
    pub base_branch: String,
    /// `repository_id` 와 다르면 포크이다. head 저장소가 지워졌으면 `None` 이다.
    pub head_repository_id: Option<String>,
    /// head 브랜치의 이름이다. 포크도 같은 이름을 쓸 수 있다.
    pub head_branch: String,
    pub head_sha: GithubCommitSha,
    pub opened_at: DateTime<Utc>,
}

/// 목록의 한 줄이다. 후보인지는 이것만으로 안다. 파일과 검사는 `read` 로 읽는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubListedPullRequest {
    pub pull_request: GithubPullRequest,
    pub state: GithubPrMergeState,
}

/// 끝까지 읽지 못한 목록을 "없음" 으로 읽지 않게 둘을 나눈다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GithubPullRequestListing {
    Complete(Vec<GithubListedPullRequest>),
    /// 쪽 수의 상한에서 멈췄다. 더 오래된 PR 이 남아 있을 수 있다.
    Incomplete(Vec<GithubListedPullRequest>),
}

/// 모두 같은 head SHA 에서 읽었다. `Err` 인 항목은 "없음" 이나 "통과" 가 아니라 "모름" 이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequestObservation {
    pub pull_request: GithubPullRequest,
    pub state: GithubPrMergeState,
    /// 합친 PR 에만 있다.
    pub merge_sha: Option<GithubCommitSha>,
    pub body: Option<String>,
    pub draft: Option<bool>,
    pub mergeable_state: String,
    /// Current branch endpoint tip, verified against the PR base branch name (not PR base.sha).
    pub base_sha: Option<GithubCommitSha>,
    pub can_push: Option<bool>,
    /// Exact commit read from GitHub, in first and second parent order.
    pub test_merge: Option<GithubTestMerge>,
    pub changed_files: Result<Vec<GithubChangedFile>, GithubPrValidationError>,
    pub required_checks: Result<GithubRequiredChecks, GithubPrValidationError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubTestMerge {
    pub sha: GithubCommitSha,
    pub parents: [GithubCommitSha; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubChangedFile {
    pub path: String,
    /// 이름을 바꾼 파일의 전 경로이다.
    pub previous_path: Option<String>,
    /// None for binary, truncated, unrecognized or incomplete changes.
    pub patch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubRequiredChecks {
    /// 검사 결과가 붙은 커밋이다. 합친 뒤에는 merge commit 이다. 합치기 전에는 head 이고, GitHub 의 시험 merge
    /// commit 에 결과가 있으면 그 커밋이다. PR 의 head 는 `GithubPullRequest::head_sha` 이다.
    pub sha: GithubCommitSha,
    /// 비어 있으면 저장소가 대상 브랜치에 필수 검사를 두지 않았다.
    pub checks: Vec<GithubRequiredCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubRequiredCheck {
    pub name: String,
    pub status: GithubRequiredCheckStatus,
}

/// 뒤의 값이 더 나쁘다. 같은 이름의 결과가 여럿이면 가장 나쁜 것을 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GithubRequiredCheckStatus {
    Passed,
    /// 검사가 돌지 않고 끝났다 (skipped, neutral). GitHub 은 통과로 센다.
    Skipped,
    /// 필수 검사인데 이 커밋에 아직 결과가 없다.
    NotReported,
    Pending,
    Unknown,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequestMergeRequest {
    pub target: GithubPullRequestTarget,
    /// PR 의 대상 브랜치가 그 사이에 바뀌었으면 보내지 않는다.
    pub expected_base_branch: String,
    /// For an automated merge, bind the verified repository and branch tip too.
    pub expected_base: Option<(String, GithubCommitSha)>,
    pub expected_head_sha: GithubCommitSha,
    pub method: GithubMergeMethod,
}

/// A repair-specific atomic merge request: no optional base or identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubExactRepairMergeRequest {
    pub target: GithubPullRequestTarget,
    pub repository_id: String,
    pub base_branch: String,
    pub base_sha: GithubCommitSha,
    pub head_sha: GithubCommitSha,
    pub method: GithubMergeMethod,
}

/// 저장소마다 허용하는 방법이 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GithubMergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GithubPullRequestMergeOutcome {
    /// The merge endpoint directly acknowledged the expected head as merged.
    Merged {
        merge_sha: GithubCommitSha,
    },
    /// Lost or malformed response followed by a read of a merged identical
    /// head. The integration is settled, but not attributed to this request.
    Reconciled {
        merge_sha: GithubCommitSha,
    },
    /// 이 호출이 보내기 전에, 또는 이 호출을 거절한 사이에 다른 쪽이 합쳤다. 합친 head 는 예상과 다를 수 있다.
    AlreadyMerged {
        head_sha: GithubCommitSha,
        merge_sha: GithubCommitSha,
    },
    HeadChanged {
        head_sha: GithubCommitSha,
    },
    BaseChanged {
        base_branch: String,
    },
    /// 브랜치 보호, 필수 검사, 허용하지 않는 합치기 방법처럼 저장소의 규칙이 막았다.
    BlockedByRules,
    /// The provider cannot perform the exact compare-and-merge operation.
    /// Definitely unsent; requires a person, not a generic merge fallback.
    AtomicBaseUnsupported,
    Conflict,
    Draft,
    Closed,
    /// 보냈지만 결과를 모른다. PR 은 합쳐졌을 수도 있다.
    Unknown,
}
