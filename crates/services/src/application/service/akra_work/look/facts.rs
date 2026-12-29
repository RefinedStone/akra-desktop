pub(super) use super::super::review::facts::{listed_facts as listed, pull_facts as pull};
use crate::application::port::outbound::github_pull_request_port::{
    GithubPullRequestObservation, GithubRequiredCheckStatus,
};
use crate::domain::akra_work::attempt::ReceiptResult;

pub(super) fn result(observed: &GithubPullRequestObservation) -> (ReceiptResult, String) {
    use GithubRequiredCheckStatus as Check;
    use ReceiptResult as Result;
    let number = observed.pull_request.number;
    let Ok(checks) = &observed.required_checks else {
        return (
            Result::Uncertain,
            format!("PR #{number}, CI 를 읽지 못했습니다."),
        );
    };
    let artifact = observed.base_sha.as_ref().and_then(|base| {
        if checks.sha == observed.pull_request.head_sha {
            Some(&observed.pull_request.head_sha)
        } else {
            observed
                .test_merge
                .as_ref()
                .filter(|merge| {
                    merge.parents[0] == *base && merge.parents[1] == observed.pull_request.head_sha
                })
                .map(|merge| &merge.sha)
        }
    });
    if artifact != Some(&checks.sha)
        || observed.changed_files.is_err()
        || checks
            .checks
            .iter()
            .any(|check| check.name.trim().is_empty())
    {
        return (
            Result::Uncertain,
            format!("PR #{number}, 검사 대상이나 바뀐 파일의 근거가 불완전합니다."),
        );
    }
    if checks
        .checks
        .iter()
        .any(|check| check.status == Check::Failed)
    {
        return (Result::Fix, format!("PR #{number}, CI 실패"));
    }
    if checks
        .checks
        .iter()
        .any(|check| check.status == Check::Unknown)
    {
        return (
            Result::Uncertain,
            format!("PR #{number}, CI 상태를 모릅니다."),
        );
    }
    if checks
        .checks
        .iter()
        .any(|check| matches!(check.status, Check::Pending | Check::NotReported))
    {
        return (Result::Pending, format!("PR #{number}, CI 대기 중"));
    }
    (Result::Done, format!("PR #{number}, CI 통과"))
}
