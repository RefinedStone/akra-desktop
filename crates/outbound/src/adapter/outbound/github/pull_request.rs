//! 밖에서 열린 PR 을 GitHub REST 로 찾고, 읽고, 합친다 (#4437). 전송, 인증, 응답 크기 상한은 `review_poller` 의
//! 것을, 검사 결과의 읽기와 판정은 `pr_validation` 의 것을 쓴다.
//!
//! 관리자가 부르면 GitHub 의 merge API 는 브랜치 보호를 말없이 지나갈 수 있다. 그래서 `gh pr merge` 처럼 보내기 전에
//! `mergeable_state` 를 읽고, 규칙이 막은 PR 은 보내지 않는다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use chrono::{DateTime, SubsecRound, Utc};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;

use super::pr_validation::{
    GithubPrValidationAdapter, MAX_PAGINATED_PAGES, PER_PAGE, PullRequestHead, PullRequestResponse,
    ensure_commit_sha, normalize_merge_state, paged_path, sanitized_provider_text,
};
use super::review_poller::{
    GithubReviewPollerAdapter, ValidationHttpExchange, is_repository_full_name,
    review_pull_endpoint,
};
use crate::application::port::outbound::github_pr_validation_port::{
    GithubExpectedCheckStatus, GithubPrMergeState, GithubPrValidationError,
    GithubPrValidationObservationRequest, GithubPrValidationPort, GithubPrValidationSnapshot,
    GithubValidationCheckRun, GithubValidationProviderMetadata, GithubValidationRunStatus,
};
use crate::application::port::outbound::github_pull_request_port::{
    GithubChangedFile, GithubListedPullRequest, GithubMergeMethod, GithubPullRequest,
    GithubPullRequestListing, GithubPullRequestMergeOutcome, GithubPullRequestMergeRequest,
    GithubPullRequestObservation, GithubPullRequestPort, GithubRepairFileAttestation,
    GithubRepairFileRequest, GithubRequiredCheck, GithubRequiredCheckStatus, GithubRequiredChecks,
    GithubTestMerge,
};
use crate::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};
use crate::domain::parallel_mode::{
    PostMergeValidationContract, PrValidationCheckContext, PrValidationCompletionSource,
};

type Reading<T> = std::result::Result<T, GithubPrValidationError>;

pub struct GithubPullRequestAdapter {
    reads: GithubPrValidationAdapter,
    writer: Arc<dyn GithubMergeApi>,
}

impl GithubPullRequestAdapter {
    pub fn from_local_github_credentials(repo_root: &Path) -> Result<Self> {
        let client = Arc::new(GithubReviewPollerAdapter::for_akra_work(repo_root)?);
        Ok(Self {
            reads: GithubPrValidationAdapter {
                api: client.clone(),
            },
            writer: client,
        })
    }
}

trait GithubMergeApi: Send + Sync {
    fn ensure_write_identity(&self) -> Result<()>;
    fn send_merge(&self, endpoint: &str, body: &str) -> Reading<ValidationHttpExchange>;
}

impl GithubMergeApi for GithubReviewPollerAdapter {
    fn ensure_write_identity(&self) -> Result<()> {
        GithubReviewPollerAdapter::ensure_write_identity(self)
    }

    fn send_merge(&self, endpoint: &str, body: &str) -> Reading<ValidationHttpExchange> {
        self.send_pull_request_merge(endpoint, body)
    }
}

impl GithubPullRequestPort for GithubPullRequestAdapter {
    fn find_opened_since(
        &self,
        repository: &str,
        since: DateTime<Utc>,
    ) -> Reading<GithubPullRequestListing> {
        if !is_repository_full_name(repository) {
            return Err(GithubPrValidationError::identity_failed(
                "the GitHub repository name is not valid",
            ));
        }
        let since = since.trunc_subsecs(0);
        let mut found = BTreeMap::new();
        for page in 1..=MAX_PAGINATED_PAGES {
            let rows: Vec<ListRow> = self.get(&format!(
                "/repos/{repository}/pulls?state=all&sort=created&direction=desc&per_page={PER_PAGE}&page={page}"
            ))?;
            // 짧은 쪽을 끝으로 보지 않는다. 빈 쪽이나 더 오래된 PR 이 끝이다.
            let mut reached_end = rows.is_empty();
            for row in rows {
                if row.row.created_at < since {
                    reached_end = true;
                    break;
                }
                // 읽는 동안 새 PR 이 열리면 같은 PR 이 다음 쪽에 다시 나온다.
                found.insert(row.row.number, row.into_listed(repository)?);
            }
            if reached_end {
                return Ok(GithubPullRequestListing::Complete(newest_first(found)));
            }
        }
        Ok(GithubPullRequestListing::Incomplete(newest_first(found)))
    }

    fn read(&self, target: &GithubPullRequestTarget) -> Reading<GithubPullRequestObservation> {
        let before = self.pull(target)?;
        let base_before = self.base_tip(target, &before);
        let changed_files = self.changed_files(target, before.changed_files);
        let mut required_checks = self.required_checks(target, &before);
        let can_push = self.can_push(target, &before);
        let test_merge = self.test_merge(target, &before);
        // 읽는 사이에 PR 이 바뀌었으면 파일과 검사가 서로 다른 head 의 것일 수 있다.
        let after = self.pull(target)?;
        if (&after.pull_request, &after.state, &after.merge_sha)
            != (&before.pull_request, &before.state, &before.merge_sha)
            || after.changed_files != before.changed_files
            || after.body != before.body
            || after.draft != before.draft
        {
            return Err(GithubPrValidationError::identity_failed(
                "the GitHub pull request changed while it was read",
            ));
        }
        if let Ok(required) = &required_checks
            && !required.checks.is_empty()
            && self.evidence_sha(&target.repository, &after).as_ref() != Ok(&required.sha)
        {
            required_checks = Err(GithubPrValidationError::retryable(
                "the GitHub test merge commit changed while it was read",
            ));
        }
        let base_sha =
            base_before.filter(|base| self.base_tip(target, &after).as_ref() == Some(base));
        Ok(GithubPullRequestObservation {
            pull_request: before.pull_request,
            state: before.state,
            merge_sha: before.merge_sha,
            body: after.body,
            draft: after.draft,
            mergeable_state: after.mergeable_state,
            base_sha,
            can_push,
            test_merge: test_merge.filter(|t| Some(&t.sha) == after.test_merge_sha.as_ref()),
            changed_files,
            required_checks,
        })
    }

    fn attest_repair_files(
        &self,
        request: &GithubRepairFileRequest,
    ) -> Reading<GithubRepairFileAttestation> {
        repair_files::attest(self, request)
    }

    fn merge(
        &self,
        request: &GithubPullRequestMergeRequest,
    ) -> Reading<GithubPullRequestMergeOutcome> {
        self.merge_if(request, &|| true)
    }

    fn merge_if(
        &self,
        request: &GithubPullRequestMergeRequest,
        allowed: &dyn Fn() -> bool,
    ) -> Reading<GithubPullRequestMergeOutcome> {
        ensure_commit_sha(request.expected_head_sha.as_str(), "expected head")?;
        let current = self.pull(&request.target)?;
        if let Some((repo, sha)) = &request.expected_base
            && (current.pull_request.repository_id != *repo
                || current.pull_request.head_repository_id.as_ref() != Some(repo)
                || current.draft != Some(false)
                || self.base_tip(&request.target, &current).as_ref() != Some(sha)
                || self.can_push(&request.target, &current) != Some(true))
        {
            return Ok(GithubPullRequestMergeOutcome::BlockedByRules);
        }
        if let Some(outcome) = current.merge_refusal(request)? {
            return Ok(outcome);
        }
        self.writer
            .ensure_write_identity()
            .map_err(|error| GithubPrValidationError::authentication_blocked(error.to_string()))?;
        let endpoint = format!("{}/merge", review_pull_endpoint(&request.target)?);
        let body = serde_json::json!({
            "sha": request.expected_head_sha.as_str(),
            "merge_method": merge_method(request.method),
        });
        let body = body.to_string();
        if !allowed() {
            return Ok(GithubPullRequestMergeOutcome::BlockedByRules);
        }
        match self.writer.send_merge(&endpoint, &body) {
            Ok((200, Ok(response))) => match confirmed_merge_sha(&response.body) {
                Some(merge_sha) => Ok(GithubPullRequestMergeOutcome::Merged { merge_sha }),
                None => Ok(self.outcome_of_lost_response(request)),
            },
            // 405 는 합칠 수 없음, 409 는 head 가 다름이다. 까닭은 PR 을 다시 읽어 정한다.
            Ok((status @ (405 | 409), Err(refusal))) => {
                match self.pull(&request.target)?.merge_refusal(request)? {
                    Some(outcome) => Ok(outcome),
                    None if status == 405 => Ok(GithubPullRequestMergeOutcome::BlockedByRules),
                    None => Err(refusal),
                }
            }
            // 408 은 서버가 요청을 어디까지 받았는지 말하지 않는다.
            Ok((status, Err(refusal))) if (400..500).contains(&status) && status != 408 => {
                Err(refusal)
            }
            _ => Ok(self.outcome_of_lost_response(request)),
        }
    }
}

impl GithubPullRequestAdapter {
    fn get<T: for<'de> Deserialize<'de>>(&self, endpoint: &str) -> Reading<T> {
        self.reads
            .get_json(endpoint, &mut GithubValidationProviderMetadata::default())
    }

    fn base_tip(&self, target: &GithubPullRequestTarget, pull: &Pull) -> Option<GithubCommitSha> {
        let branch = utf8_percent_encode(&pull.pull_request.base_branch, NON_ALPHANUMERIC);
        let tip: BranchTip = self
            .get(&format!("/repos/{}/branches/{branch}", target.repository))
            .ok()?;
        ensure_commit_sha(&tip.commit.sha, "base").ok()?;
        (tip.name == pull.pull_request.base_branch).then(|| GithubCommitSha::new(tip.commit.sha))
    }

    fn can_push(&self, target: &GithubPullRequestTarget, pull: &Pull) -> Option<bool> {
        let repo: ViewerRepo = self.get(&format!("/repos/{}", target.repository)).ok()?;
        (repo.node_id == pull.pull_request.repository_id).then_some(repo.permissions.push)
    }

    fn test_merge(&self, target: &GithubPullRequestTarget, pull: &Pull) -> Option<GithubTestMerge> {
        let sha = pull.test_merge_sha.as_ref()?;
        ensure_commit_sha(sha.as_str(), "test merge").ok()?;
        let commit: TestCommit = self
            .get(&format!(
                "/repos/{}/git/commits/{}",
                target.repository,
                sha.as_str()
            ))
            .ok()?;
        if commit.sha != sha.as_str() {
            return None;
        }
        for parent in &commit.parents {
            ensure_commit_sha(&parent.sha, "parent").ok()?;
        }
        Some(GithubTestMerge {
            sha: sha.clone(),
            parents: commit.parents.map(|p| GithubCommitSha::new(p.sha)),
        })
    }

    fn pull(&self, target: &GithubPullRequestTarget) -> Reading<Pull> {
        let detail: PullDetail = self.get(&review_pull_endpoint(target)?)?;
        if detail.row.number != target.number {
            return Err(GithubPrValidationError::identity_failed(
                "GitHub returned a different pull request",
            ));
        }
        let test_merge_sha = detail
            .merge_commit_sha
            .clone()
            .filter(|_| detail.state == "open")
            .map(GithubCommitSha::new);
        let (state, merge_sha) = normalize_merge_state(&PullRequestResponse {
            state: detail.state,
            merged: detail.merged,
            merge_commit_sha: detail.merge_commit_sha,
            head: PullRequestHead {
                sha: detail.row.head.sha.clone(),
            },
        })?;
        Ok(Pull {
            draft: detail.draft,
            body: detail.body,
            pull_request: detail.row.into_pull_request(&target.repository)?,
            state,
            merge_sha,
            test_merge_sha,
            mergeable_state: detail.mergeable_state,
            changed_files: detail.changed_files,
        })
    }

    /// 답을 받지 못했으면 다시 보내지 않고 PR 을 읽는다. 아직 열려 있어도 요청이 처리되는 중일 수 있다.
    fn outcome_of_lost_response(
        &self,
        request: &GithubPullRequestMergeRequest,
    ) -> GithubPullRequestMergeOutcome {
        let Ok(Pull {
            pull_request,
            merge_sha: Some(merge_sha),
            ..
        }) = self.pull(&request.target)
        else {
            return GithubPullRequestMergeOutcome::Unknown;
        };
        if pull_request.head_sha == request.expected_head_sha {
            GithubPullRequestMergeOutcome::Merged { merge_sha }
        } else {
            GithubPullRequestMergeOutcome::AlreadyMerged {
                head_sha: pull_request.head_sha,
                merge_sha,
            }
        }
    }

    fn changed_files(
        &self,
        target: &GithubPullRequestTarget,
        expected: usize,
    ) -> Reading<Vec<GithubChangedFile>> {
        let base = format!("{}/files", review_pull_endpoint(target)?);
        let mut files = Vec::new();
        for page in 1..=MAX_PAGINATED_PAGES {
            if files.len() >= expected {
                break;
            }
            let rows: Vec<FileRow> = self.get(&paged_path(&base, page))?;
            if rows.is_empty() {
                break;
            }
            files.extend(rows.into_iter().map(|row| GithubChangedFile {
                patch: row.complete_patch(),
                path: row.filename,
                previous_path: row.previous_filename,
            }));
        }
        // GitHub 은 파일을 3000개까지만 준다. 모자란 목록을 전부로 보이지 않는다.
        if files.len() != expected
            || files.iter().map(|f| &f.path).collect::<BTreeSet<_>>().len() != expected
            || files.iter().any(|f| f.path.trim().is_empty())
        {
            return Err(GithubPrValidationError::integrity_failed(
                "GitHub did not return every changed file",
            ));
        }
        Ok(files)
    }

    fn required_checks(
        &self,
        target: &GithubPullRequestTarget,
        pull: &Pull,
    ) -> Reading<GithubRequiredChecks> {
        let required =
            self.required_contexts(&target.repository, &pull.pull_request.base_branch)?;
        if required.is_empty() {
            let sha = pull.merge_sha.as_ref();
            return Ok(GithubRequiredChecks {
                sha: sha.unwrap_or(&pull.pull_request.head_sha).clone(),
                checks: Vec::new(),
            });
        }
        let sha = self.evidence_sha(&target.repository, pull)?;
        let mut snapshot = self.validation_snapshot(
            GithubPrValidationObservationRequest::new(
                target.clone(),
                pull.pull_request.head_sha.clone(),
                None,
            )
            .with_evidence_sha(Some(sha.clone())),
        )?;
        // 다듬은 이름은 다른 검사의 이름과 같아질 수 있다. 원래 이름이 그대로인 검사만 견준다.
        let mut runs = std::mem::take(&mut snapshot.check_runs);
        runs.retain(|run| {
            run.name_is_exact && counts_for_pull_request(&snapshot, run) != Some(false)
        });
        snapshot.check_runs = runs;
        let statuses = self.commit_statuses(&target.repository, &sha)?;
        let checks = required
            .iter()
            .map(|context| GithubRequiredCheck {
                name: context.context.clone(),
                status: required_check_status(
                    context,
                    &snapshot,
                    statuses.get(&context.context.to_lowercase()).copied(),
                ),
            })
            .collect();
        Ok(GithubRequiredChecks { sha, checks })
    }

    /// 필수 검사를 볼 커밋이다. 시험 merge commit 에 결과가 있으면 GitHub 은 head 가 아니라 그것을 본다.
    fn evidence_sha(&self, repository: &str, pull: &Pull) -> Reading<GithubCommitSha> {
        if let Some(merge_sha) = &pull.merge_sha {
            return Ok(merge_sha.clone());
        }
        let head_sha = pull.pull_request.head_sha.clone();
        let Some(test_merge_sha) = &pull.test_merge_sha else {
            return Ok(head_sha);
        };
        ensure_commit_sha(test_merge_sha.as_str(), "test merge")?;
        let base = format!(
            "/repos/{repository}/commits/{}/check-runs",
            test_merge_sha.as_str()
        );
        let runs: CheckRunCount = self.get(&paged_path(&base, 1))?;
        if runs.total_count == 0 && self.commit_statuses(repository, test_merge_sha)?.is_empty() {
            return Ok(head_sha);
        }
        // GitHub 이 다시 합쳐 보는 중이면 이 커밋은 예전 것일 수 있다.
        if pull.mergeable_state == "unknown" {
            return Err(GithubPrValidationError::retryable(
                "GitHub has not decided if the pull request can merge",
            ));
        }
        Ok(test_merge_sha.clone())
    }

    /// 필수 검사는 ruleset 과 예전 브랜치 보호의 두 곳에 있다. 둘 다 읽는다.
    fn required_contexts(
        &self,
        repository: &str,
        base_branch: &str,
    ) -> Reading<BTreeSet<RequiredContext>> {
        let branch = utf8_percent_encode(base_branch, NON_ALPHANUMERIC);
        let protection: BranchRow = self.get(&format!("/repos/{repository}/branches/{branch}"))?;
        let mut required = protection
            .protection
            .required_status_checks
            .checks
            .into_iter()
            .collect::<BTreeSet<_>>();
        let base = format!("/repos/{repository}/rules/branches/{branch}");
        for page in 1..=MAX_PAGINATED_PAGES {
            let rules: Vec<RuleRow> = self.get(&paged_path(&base, page))?;
            if rules.is_empty() {
                return Ok(required
                    .into_iter()
                    .map(RequiredContext::normalized)
                    .collect());
            }
            for rule in rules {
                match rule.kind.as_str() {
                    "required_status_checks" => {
                        let parameters: StatusCheckParameters =
                            serde_json::from_value(rule.parameters).map_err(|_| {
                                GithubPrValidationError::integrity_failed(
                                    "GitHub returned an invalid required check rule",
                                )
                            })?;
                        required.extend(parameters.required_status_checks);
                    }
                    // 어느 검사가 이 workflow 의 것인지 규칙이 말하지 않는다. 필수 CI 를 모르는 것이다.
                    "workflows" => {
                        return Err(GithubPrValidationError::integrity_failed(
                            "the required workflow result cannot be read",
                        ));
                    }
                    _ => {}
                }
            }
        }
        Err(GithubPrValidationError::integrity_failed(
            "GitHub did not return every branch rule",
        ))
    }

    fn validation_snapshot(
        &self,
        mut request: GithubPrValidationObservationRequest,
    ) -> Reading<GithubPrValidationSnapshot> {
        // 한 번에 한 쪽씩 나아간다. 쪽 수의 상한은 `pr_validation` 이 오류로 끝낸다.
        loop {
            let snapshot = self.reads.load_validation_snapshot(&request)?;
            if snapshot.next_cursor.is_none() {
                return Ok(snapshot);
            }
            request.cursor = snapshot.next_cursor;
        }
    }

    /// 이름마다 마지막 commit status 이다. check run 과 다른 API 이고, 필수 검사는 둘 중 어느 것이어도 된다.
    fn commit_statuses(
        &self,
        repository: &str,
        sha: &GithubCommitSha,
    ) -> Reading<BTreeMap<String, GithubRequiredCheckStatus>> {
        let base = format!("/repos/{repository}/commits/{}/status", sha.as_str());
        let mut statuses = BTreeMap::new();
        for page in 1..=MAX_PAGINATED_PAGES {
            let response: CombinedStatus = self.get(&paged_path(&base, page))?;
            if response.statuses.is_empty() {
                return Ok(statuses);
            }
            for row in response.statuses {
                let status = match row.state.as_str() {
                    "success" => GithubRequiredCheckStatus::Passed,
                    "pending" => GithubRequiredCheckStatus::Pending,
                    "failure" | "error" => GithubRequiredCheckStatus::Failed,
                    _ => GithubRequiredCheckStatus::Unknown,
                };
                // commit status 의 이름은 대소문자를 구분하지 않는다.
                statuses.insert(row.context.to_lowercase(), status);
            }
        }
        Err(GithubPrValidationError::integrity_failed(
            "GitHub did not return every commit status",
        ))
    }
}

struct Pull {
    draft: Option<bool>,
    body: Option<String>,
    pull_request: GithubPullRequest,
    state: GithubPrMergeState,
    merge_sha: Option<GithubCommitSha>,
    /// 열린 PR 을 대상 브랜치에 합쳐 본 커밋이다. GitHub 이 만든다.
    test_merge_sha: Option<GithubCommitSha>,
    mergeable_state: String,
    changed_files: usize,
}

impl Pull {
    /// 보내지 않을 까닭이다. `None` 이면 GitHub 이 규칙을 모두 지켰다고 답한 것이다.
    fn merge_refusal(
        self,
        request: &GithubPullRequestMergeRequest,
    ) -> Reading<Option<GithubPullRequestMergeOutcome>> {
        let GithubPullRequest {
            head_sha,
            base_branch,
            ..
        } = self.pull_request;
        if let Some(merge_sha) = self.merge_sha {
            return Ok(Some(GithubPullRequestMergeOutcome::AlreadyMerged {
                head_sha,
                merge_sha,
            }));
        }
        if self.state != GithubPrMergeState::Open {
            return Ok(Some(GithubPullRequestMergeOutcome::Closed));
        }
        if head_sha != request.expected_head_sha {
            return Ok(Some(GithubPullRequestMergeOutcome::HeadChanged {
                head_sha,
            }));
        }
        if base_branch != request.expected_base_branch {
            return Ok(Some(GithubPullRequestMergeOutcome::BaseChanged {
                base_branch,
            }));
        }
        match self.mergeable_state.as_str() {
            "clean" | "unstable" | "has_hooks" => Ok(None),
            "blocked" | "behind" => Ok(Some(GithubPullRequestMergeOutcome::BlockedByRules)),
            "dirty" => Ok(Some(GithubPullRequestMergeOutcome::Conflict)),
            "draft" => Ok(Some(GithubPullRequestMergeOutcome::Draft)),
            "unknown" => Err(GithubPrValidationError::retryable(
                "GitHub has not decided if the pull request can merge",
            )),
            _ => Err(GithubPrValidationError::integrity_failed(
                "GitHub returned an unknown merge state",
            )),
        }
    }
}

fn newest_first(found: BTreeMap<u64, GithubListedPullRequest>) -> Vec<GithubListedPullRequest> {
    found.into_values().rev().collect()
}

fn merge_method(method: GithubMergeMethod) -> &'static str {
    match method {
        GithubMergeMethod::Merge => "merge",
        GithubMergeMethod::Squash => "squash",
        GithubMergeMethod::Rebase => "rebase",
    }
}

fn confirmed_merge_sha(body: &str) -> Option<GithubCommitSha> {
    let response: MergeRow = serde_json::from_str(body).ok()?;
    (response.merged && ensure_commit_sha(&response.sha, "merge").is_ok())
        .then(|| GithubCommitSha::new(response.sha))
}

/// GitHub Actions 의 job 은 이 사건으로 시작한 workflow 의 것만 필수 검사로 센다. 손으로 돌린
/// `workflow_dispatch` 의 성공은 세지 않는다. 어느 앱이나 사건인지 모르면 `None` 이다.
fn counts_for_pull_request(
    snapshot: &GithubPrValidationSnapshot,
    run: &GithubValidationCheckRun,
) -> Option<bool> {
    if run.app_slug.as_deref()? != "github-actions" {
        return Some(true);
    }
    let workflow = snapshot.diagnostic_workflow_for_check(run)?;
    Some(matches!(
        workflow.event.as_deref()?,
        "push"
            | "pull_request"
            | "pull_request_review"
            | "pull_request_target"
            | "deployment"
            | "deployment_status"
            | "merge_group"
    ))
}

/// check run 과 commit status 의 이름이 같으면 GitHub 은 둘 다 통과해야 받는다.
fn required_check_status(
    required: &RequiredContext,
    snapshot: &GithubPrValidationSnapshot,
    commit_status: Option<GithubRequiredCheckStatus>,
) -> GithubRequiredCheckStatus {
    // `pr_validation` 은 긴 이름을 줄인다. 줄인 이름과는 견줄 수 없다.
    if sanitized_provider_text(&required.context, 160) != required.context {
        return GithubRequiredCheckStatus::Unknown;
    }
    let mut app_slugs = BTreeSet::new();
    for run in snapshot.check_runs.iter().filter(|run| {
        run.name == required.context
            && required
                .app_id
                .is_none_or(|id| run.app_id == Some(id as u64))
    }) {
        if counts_for_pull_request(snapshot, run).is_none() {
            return GithubRequiredCheckStatus::Unknown;
        }
        app_slugs.insert(run.app_slug.clone());
    }
    let mut results = Vec::new();
    if !app_slugs.is_empty() {
        let contexts = app_slugs
            .into_iter()
            .map(|slug| PrValidationCheckContext::new(slug, required.context.as_str()))
            .collect::<std::result::Result<Vec<_>, _>>();
        let contract = contexts.and_then(|contexts| {
            PostMergeValidationContract::new(
                1,
                contexts,
                Vec::new(),
                PrValidationCompletionSource::CheckRuns,
                true,
            )
        });
        let Ok(contract) = contract else {
            return GithubRequiredCheckStatus::Unknown;
        };
        results.extend(
            snapshot
                .evaluate_post_merge_contract(&contract)
                .required
                .into_iter()
                .map(|check| match check.status {
                    GithubExpectedCheckStatus::Succeeded => GithubRequiredCheckStatus::Passed,
                    GithubExpectedCheckStatus::Pending => GithubRequiredCheckStatus::Pending,
                    GithubExpectedCheckStatus::Missing => GithubRequiredCheckStatus::NotReported,
                    GithubExpectedCheckStatus::ActionableFailure => {
                        GithubRequiredCheckStatus::Failed
                    }
                    GithubExpectedCheckStatus::PolicyBlocked => match check.selected_run {
                        Some(run) if run.status == GithubValidationRunStatus::Skipped => {
                            GithubRequiredCheckStatus::Skipped
                        }
                        _ => GithubRequiredCheckStatus::Unknown,
                    },
                }),
        );
    }
    match commit_status {
        // commit status 는 어느 앱이 적었는지 말하지 않는다. 앱을 정한 검사의 통과로 세지 않는다.
        Some(GithubRequiredCheckStatus::Passed)
            if required.app_id.is_some() && results.is_empty() =>
        {
            GithubRequiredCheckStatus::Unknown
        }
        status => results
            .into_iter()
            .chain(status)
            .max()
            .unwrap_or(GithubRequiredCheckStatus::NotReported),
    }
}

#[derive(Deserialize)]
struct PullRow {
    number: u64,
    html_url: String,
    created_at: DateTime<Utc>,
    head: HeadRow,
    base: BaseRow,
}

impl PullRow {
    fn into_pull_request(self, repository: &str) -> Reading<GithubPullRequest> {
        ensure_commit_sha(&self.head.sha, "PR head")?;
        if !self.base.repo.full_name.eq_ignore_ascii_case(repository) {
            return Err(GithubPrValidationError::identity_failed(
                "GitHub returned a pull request of another repository",
            ));
        }
        Ok(GithubPullRequest {
            repository_id: self.base.repo.node_id,
            number: self.number,
            url: self.html_url,
            base_branch: self.base.name,
            head_repository_id: self.head.repo.map(|repo| repo.node_id),
            head_branch: self.head.name,
            head_sha: GithubCommitSha::new(self.head.sha),
            opened_at: self.created_at,
        })
    }
}

/// 목록에는 `merged` 가 없다. 합친 때가 있으면 합친 것이다.
#[derive(Deserialize)]
struct ListRow {
    #[serde(flatten)]
    row: PullRow,
    state: String,
    merged_at: Option<DateTime<Utc>>,
}

impl ListRow {
    fn into_listed(self, repository: &str) -> Reading<GithubListedPullRequest> {
        let state = match self.state.as_str() {
            _ if self.merged_at.is_some() => GithubPrMergeState::Merged,
            "open" => GithubPrMergeState::Open,
            "closed" => GithubPrMergeState::Closed,
            _ => GithubPrMergeState::Unknown(self.state),
        };
        Ok(GithubListedPullRequest {
            pull_request: self.row.into_pull_request(repository)?,
            state,
        })
    }
}

#[derive(Deserialize)]
struct HeadRow {
    #[serde(rename = "ref")]
    name: String,
    sha: String,
    repo: Option<RepositoryRow>,
}

#[derive(Deserialize)]
struct BaseRow {
    #[serde(rename = "ref")]
    name: String,
    repo: RepositoryRow,
}

#[derive(Deserialize)]
struct RepositoryRow {
    node_id: String,
    full_name: String,
}

#[derive(Deserialize)]
struct PullDetail {
    draft: Option<bool>,
    body: Option<String>,
    #[serde(flatten)]
    row: PullRow,
    state: String,
    merged: bool,
    merge_commit_sha: Option<String>,
    mergeable_state: String,
    changed_files: usize,
}

#[derive(Deserialize)]
struct FileRow {
    filename: String,
    previous_filename: Option<String>,
    status: Option<String>,
    patch: Option<String>,
    additions: Option<usize>,
    deletions: Option<usize>,
}

impl FileRow {
    fn complete_patch(&self) -> Option<String> {
        match (self.status.as_deref()?, &self.previous_filename) {
            ("renamed", Some(path)) if !path.trim().is_empty() => (),
            ("added" | "removed" | "modified", None) => (),
            _ => return None,
        }
        let patch = self.patch.as_ref()?;
        let (added, removed) = patch_line_counts(patch)?;
        (added + removed > 0 && added == self.additions? && removed == self.deletions?)
            .then(|| patch.clone())
    }
}

/// Match every hunk's old/new line counts as well as GitHub's changed-line
/// totals. A patch truncated in unchanged context is incomplete too.
fn patch_line_counts(patch: &str) -> Option<(usize, usize)> {
    let mut remaining = None;
    let (mut added, mut removed) = (0usize, 0usize);
    for line in patch.lines() {
        if line.starts_with("@@ ") {
            if remaining.is_some_and(|counts| counts != (0, 0)) {
                return None;
            }
            let ranges = line.strip_prefix("@@ -")?.split_once(" @@")?.0;
            let (old, new) = ranges.split_once(" +")?;
            remaining = Some((hunk_range_count(old)?, hunk_range_count(new)?));
            continue;
        }
        let (old, new) = remaining.as_mut()?;
        match line.as_bytes().first()? {
            b'+' => {
                *new = new.checked_sub(1)?;
                added = added.checked_add(1)?;
            }
            b'-' => {
                *old = old.checked_sub(1)?;
                removed = removed.checked_add(1)?;
            }
            b' ' => {
                *old = old.checked_sub(1)?;
                *new = new.checked_sub(1)?;
            }
            b'\\' if line == "\\ No newline at end of file" => (),
            _ => return None,
        }
    }
    (remaining == Some((0, 0))).then_some((added, removed))
}

fn hunk_range_count(range: &str) -> Option<usize> {
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    start.parse::<usize>().ok()?;
    count.parse().ok()
}

#[derive(Deserialize)]
struct BranchTip {
    name: String,
    commit: ShaRow,
}
#[derive(Deserialize)]
struct ViewerRepo {
    node_id: String,
    permissions: ViewerPermissions,
}
#[derive(Deserialize)]
struct ViewerPermissions {
    push: bool,
}
#[derive(Deserialize)]
struct ShaRow {
    sha: String,
}
#[derive(Deserialize)]
struct TestCommit {
    sha: String,
    parents: [ShaRow; 2],
}

#[derive(Deserialize)]
struct MergeRow {
    sha: String,
    merged: bool,
}

#[derive(Deserialize)]
struct BranchRow {
    protection: ProtectionRow,
}

#[derive(Deserialize)]
struct ProtectionRow {
    required_status_checks: ProtectedChecks,
}

#[derive(Deserialize)]
struct ProtectedChecks {
    checks: Vec<RequiredContext>,
}

#[derive(Deserialize)]
struct RuleRow {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    parameters: serde_json::Value,
}

#[derive(Deserialize)]
struct StatusCheckParameters {
    required_status_checks: Vec<RequiredContext>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct RequiredContext {
    context: String,
    /// 브랜치 보호는 `app_id`, ruleset 은 `integration_id` 라고 부른다. 없거나 -1 이면 아무 앱이나 된다.
    #[serde(alias = "integration_id")]
    app_id: Option<i64>,
}

impl RequiredContext {
    fn normalized(self) -> Self {
        Self {
            app_id: self.app_id.filter(|id| *id > 0),
            ..self
        }
    }
}

#[derive(Deserialize)]
struct CheckRunCount {
    total_count: usize,
}

#[derive(Deserialize)]
struct CombinedStatus {
    statuses: Vec<StatusRow>,
}

#[derive(Deserialize)]
struct StatusRow {
    context: String,
    state: String,
}

mod repair_files;

#[cfg(test)]
mod tests;
