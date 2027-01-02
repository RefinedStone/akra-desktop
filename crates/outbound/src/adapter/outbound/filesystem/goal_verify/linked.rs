//! Read-only verification links. Neither a model report nor a worker's receipt authorizes a pass.
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::adapter::outbound::git::context_path_evidence::github_origin;
use crate::adapter::outbound::git::parallel_worker_commit::{
    WorktreeError, snapshot_parallel_worker_tree,
};
use crate::adapter::outbound::git::repository_state::GitRepositoryStateAdapter;
use crate::application::port::outbound::github_pr_validation_port::{
    GithubExpectedCheckStatus, GithubPrValidationError, GithubPrValidationErrorClass,
    GithubPrValidationObservationRequest, GithubPrValidationSnapshot, GithubValidationRunStatus,
};
use crate::application::port::outbound::goal_port::VerifyGoalAttempt;
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelWorkerTreeRequest;
use crate::application::port::outbound::repository_state_port::RepositoryStatePort;
use crate::application::port::task_evidence_projection::TaskEvidencePlanningSnapshot;
use crate::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};
use crate::domain::goal::{Evidence, GoalVerificationSource, Room};
use crate::domain::parallel_mode::{
    POST_MERGE_VALIDATION_CONTRACT_VERSION, PostMergeValidationContract, PrValidationCheckContext,
    PrValidationCompletionSource,
};
use crate::domain::planning::evidence::TaskEvidenceTree;
use crate::domain::planning::verification::TaskVerificationCurrentState;

pub(super) type HostReader =
    dyn Fn(&str, &str) -> anyhow::Result<TaskEvidencePlanningSnapshot> + Send + Sync;
type CiReader = dyn Fn(
        &Path,
        &GithubPrValidationObservationRequest,
    ) -> Result<GithubPrValidationSnapshot, GithubPrValidationError>
    + Send
    + Sync;

pub(super) const RECHECK_MS: i64 = 10_000;
const CI_CACHE_TIME: Duration = Duration::from_secs(20);
const MAX_CACHED_REQUESTS: usize = 16;

/// 브랜치가 없거나 Git 상태 때문에 거절된 작업 폴더는 다시 읽어도 같다.
/// 끝없이 다시 확인하지 않고 사용자에게 넘긴다.
pub(super) fn workspace_source(workspace: &str) -> Result<TaskEvidenceTree, Evidence> {
    let Ok(Some(current)) = GitRepositoryStateAdapter.repository_state(workspace) else {
        return Err(Evidence::Pending);
    };
    let Some(branch) = current.branch.as_deref() else {
        return Err(Evidence::NeedsReview);
    };
    let snapshot = evidence(snapshot_parallel_worker_tree(ParallelWorkerTreeRequest {
        workspace_directory: workspace,
        expected_branch_name: branch,
        expected_base_commit_sha: &current.head,
        expected_head_commit_sha: &current.head,
    }))?;
    Ok(TaskEvidenceTree {
        head_commit_sha: snapshot.head_commit_sha,
        tree_sha: snapshot.tree_sha,
        worktree_clean: snapshot.worktree_clean,
    })
}

pub(super) fn evidence<T>(result: Result<T, WorktreeError>) -> Result<T, Evidence> {
    result.map_err(|error| match error {
        WorktreeError::Refused(_) => Evidence::NeedsReview,
        WorktreeError::Failed(_) => Evidence::Pending,
    })
}

pub(super) fn matches_source(expected: &TaskEvidenceTree, current: &TaskEvidenceTree) -> bool {
    expected.tree_sha == current.tree_sha
        && (!expected.worktree_clean || expected.head_commit_sha == current.head_commit_sha)
}

pub(super) fn current_source(
    workspace: &str,
    with_github: bool,
) -> Result<GoalVerificationSource, Evidence> {
    let tree = workspace_source(workspace)?;
    let github_repository = if with_github {
        github_origin(Path::new(workspace)).ok().flatten()
    } else {
        None
    };
    Ok(GoalVerificationSource {
        tree,
        github_repository,
    })
}

pub(super) fn host_check(
    snapshot: &TaskEvidencePlanningSnapshot,
    source: &TaskEvidenceTree,
    task_id: &str,
    criterion_id: &str,
    started_at: i64,
    criterion: &str,
) -> Evidence {
    if snapshot.truncated {
        return Evidence::NeedsReview;
    }
    if let Some(error) = snapshot.unavailable {
        use crate::domain::planning::evidence::TaskEvidenceError::{Stale, Unavailable};
        return match error {
            Stale | Unavailable => Evidence::Pending,
            _ => Evidence::NeedsReview,
        };
    }
    let Some(task) = snapshot
        .tasks
        .iter()
        .find(|task| task.scope.task_id == task_id)
    else {
        return Evidence::NeedsReview;
    };
    if task.unavailable.is_some() {
        return Evidence::Pending;
    }
    let Some(host) = task
        .criteria
        .iter()
        .find(|row| row.criterion.id == criterion_id)
        .and_then(|row| row.host_verification.as_ref())
    else {
        return Evidence::NeedsReview;
    };
    match host.state {
        TaskVerificationCurrentState::Pending | TaskVerificationCurrentState::Running => {
            Evidence::Pending
        }
        TaskVerificationCurrentState::Passed | TaskVerificationCurrentState::Failed => {
            let Some(receipt) = &host.receipt else {
                return Evidence::NeedsReview;
            };
            if receipt.attempt.scope != task.scope
                || receipt.attempt.criterion_id != criterion_id
                || !at_or_after(Some(&receipt.attempt.requested_at), started_at)
                || !receipt.manifest.as_ref().is_some_and(|manifest| {
                    manifest.source.head_commit_sha == source.head_commit_sha
                        && manifest.source.tree_sha == source.tree_sha
                })
            {
                return Evidence::Pending;
            }
            match host.state {
                TaskVerificationCurrentState::Passed => Evidence::Pass,
                _ => Evidence::Fail(criterion.to_owned()),
            }
        }
        TaskVerificationCurrentState::Stale | TaskVerificationCurrentState::Unavailable => {
            Evidence::Pending
        }
        TaskVerificationCurrentState::NotRun => Evidence::NeedsReview,
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Query {
    workspace: String,
    request_id: String,
    plan_version: u64,
    request: GithubPrValidationObservationRequest,
}

#[derive(Clone)]
enum Observation {
    Pending,
    Unavailable,
    Snapshot(Arc<GithubPrValidationSnapshot>),
}

#[derive(Default)]
struct Cache {
    active: bool,
    entries: Vec<(Query, Observation, Instant)>,
}

pub(super) struct GithubChecks {
    read: Arc<CiReader>,
    cache: Arc<Mutex<Cache>>,
}

impl GithubChecks {
    pub(super) fn new(read: Arc<CiReader>) -> Self {
        Self {
            read,
            cache: Arc::default(),
        }
    }

    pub(super) fn check(
        &self,
        room: &Room,
        source: &GoalVerificationSource,
        attempt: &VerifyGoalAttempt<'_>,
        number: u64,
        name: &str,
        criterion: &str,
    ) -> Evidence {
        let Some(started_at) = attempt.send_started_at else {
            return Evidence::NeedsReview;
        };
        // An unchanged HEAD alone cannot prove CI checked the current worktree.
        if !source.tree.worktree_clean {
            return Evidence::Pending;
        }
        let Some(repository) = &source.github_repository else {
            return Evidence::NeedsReview;
        };
        let request = GithubPrValidationObservationRequest::new(
            GithubPullRequestTarget::new(repository.as_str(), number),
            GithubCommitSha::new(&source.tree.head_commit_sha),
            None,
        )
        .with_evidence_sha(Some(GithubCommitSha::new(&source.tree.head_commit_sha)));
        let observation = self.observe(Query {
            workspace: room.cwd.clone(),
            request_id: attempt.request_id.to_owned(),
            plan_version: attempt.plan_version,
            request: request.clone(),
        });
        match observation {
            Observation::Snapshot(snapshot) => {
                ci_evidence(&request, &snapshot, name, started_at, criterion)
            }
            Observation::Pending => Evidence::Pending,
            Observation::Unavailable => Evidence::NeedsReview,
        }
    }

    fn observe(&self, query: Query) -> Observation {
        let Ok(mut cache) = self.cache.lock() else {
            return Observation::Unavailable;
        };
        let now = Instant::now();
        cache.entries.retain(|(_, _, until)| *until > now);
        if let Some((_, outcome, _)) = cache.entries.iter().find(|(key, _, _)| *key == query) {
            return outcome.clone();
        }
        if cache.active {
            return Observation::Pending;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return Observation::Unavailable;
        };
        cache.active = true;
        drop(cache);
        let read = self.read.clone();
        let request = query.clone();
        let worker = runtime.spawn_blocking(move || lookup(read.as_ref(), &request));
        let cache = self.cache.clone();
        runtime.spawn(async move {
            let (result, lifetime) = worker
                .await
                .unwrap_or((Observation::Unavailable, CI_CACHE_TIME));
            if let Ok(mut cache) = cache.lock() {
                cache.active = false;
                if cache.entries.len() >= MAX_CACHED_REQUESTS {
                    cache.entries.remove(0);
                }
                let until = Instant::now()
                    .checked_add(lifetime)
                    .unwrap_or_else(Instant::now);
                cache.entries.push((query, result, until));
            }
        });
        Observation::Pending
    }
}

fn lookup(read: &CiReader, query: &Query) -> (Observation, Duration) {
    let mut request = query.request.clone();
    loop {
        match read(Path::new(&query.workspace), &request) {
            Ok(snapshot) => {
                if let Some(cursor) = snapshot.next_cursor.clone() {
                    if request.cursor.as_ref() == Some(&cursor) {
                        return (Observation::Unavailable, CI_CACHE_TIME);
                    }
                    request.cursor = Some(cursor);
                } else {
                    return (Observation::Snapshot(Arc::new(snapshot)), CI_CACHE_TIME);
                }
            }
            Err(error) => {
                let wait = error
                    .retry_after_at
                    .and_then(|at| (at - Utc::now()).to_std().ok())
                    .unwrap_or_default()
                    .max(CI_CACHE_TIME);
                let result = match error.class {
                    GithubPrValidationErrorClass::RetryableProvider
                    | GithubPrValidationErrorClass::IdentityFailed => Observation::Pending,
                    _ => Observation::Unavailable,
                };
                return (result, wait);
            }
        }
    }
}

fn ci_evidence(
    request: &GithubPrValidationObservationRequest,
    snapshot: &GithubPrValidationSnapshot,
    name: &str,
    started_at: i64,
    criterion: &str,
) -> Evidence {
    if snapshot.target != request.target
        || snapshot.target_sha != request.target_sha
        || snapshot.evidence_sha != request.target_sha
        || snapshot
            .check_runs
            .iter()
            .any(|run| run.target_sha != request.target_sha)
        || snapshot
            .workflow_runs
            .iter()
            .any(|run| run.target_sha != request.target_sha)
    {
        return Evidence::NeedsReview;
    }
    if !snapshot.observations_complete() {
        return Evidence::Pending;
    }
    let Ok(context) = PrValidationCheckContext::new(Some("github-actions".to_owned()), name) else {
        return Evidence::NeedsReview;
    };
    let contract = PostMergeValidationContract::new(
        POST_MERGE_VALIDATION_CONTRACT_VERSION,
        vec![context],
        vec![],
        PrValidationCompletionSource::CheckRuns,
        true,
    );
    let Ok(contract) = contract else {
        return Evidence::NeedsReview;
    };
    let decision = snapshot.evaluate_post_merge_contract(&contract);
    let check = &decision.required[0];
    match check.status {
        GithubExpectedCheckStatus::Pending | GithubExpectedCheckStatus::Missing => {
            Evidence::Pending
        }
        GithubExpectedCheckStatus::PolicyBlocked => Evidence::NeedsReview,
        GithubExpectedCheckStatus::Succeeded | GithubExpectedCheckStatus::ActionableFailure => {
            let Some(run) = &check.selected_run else {
                return Evidence::NeedsReview;
            };
            if !at_or_after(run.started_at.as_deref(), started_at) {
                return Evidence::Pending;
            }
            match run.status {
                GithubValidationRunStatus::Succeeded => Evidence::Pass,
                GithubValidationRunStatus::Failed => Evidence::Fail(criterion.to_owned()),
                _ => Evidence::NeedsReview,
            }
        }
    }
}

fn at_or_after(time: Option<&str>, started_at: i64) -> bool {
    time.and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .is_some_and(|time| time.timestamp_millis() >= started_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::github_pr_validation_port::{
        GithubPrMergeState, GithubValidationCheckRun, GithubValidationSource,
        GithubValidationSourceObservation, GithubValidationSourceStatus,
    };
    use crate::application::port::task_evidence_projection::{
        TaskCriterionEvidenceProjection, TaskEvidenceTaskProjection,
        TaskVerificationAttemptProjection, TaskVerificationProjection,
        TaskVerificationReceiptProjection,
    };
    use crate::domain::github_review::GithubOpaqueId;
    use crate::domain::planning::evidence::TaskEvidenceScope;
    use crate::domain::planning::verification::{
        TaskVerificationExecutionManifest, TaskVerificationExecutionOutcome,
        TaskVerificationObservation, TaskVerificationPhase, TaskVerificationRecipe,
        TaskVerificationResult, TaskVerificationStream,
    };
    use crate::domain::planning::{TaskAcceptanceChannel, TaskAcceptanceCriterion};

    #[test]
    fn plan40_ci_only_uses_the_latest_check_for_the_current_attempt_and_commit() {
        let target = GithubPullRequestTarget::new("owner/repo", 42);
        let sha = GithubCommitSha::new("current");
        let request = GithubPrValidationObservationRequest::new(target.clone(), sha.clone(), None);
        let mut snapshot = GithubPrValidationSnapshot {
            target,
            target_sha: sha.clone(),
            evidence_sha: sha.clone(),
            merge_state: GithubPrMergeState::Open,
            merge_sha: None,
            activities: vec![],
            check_runs: vec![],
            workflow_runs: vec![],
            sources: GithubValidationSource::ALL
                .into_iter()
                .map(|source| {
                    GithubValidationSourceObservation::new(
                        source,
                        "fixture",
                        GithubValidationSourceStatus::Complete,
                        None,
                    )
                })
                .collect(),
            next_cursor: None,
            provider_metadata: Default::default(),
        };
        let check = |status, sha: GithubCommitSha, at: &str| {
            GithubValidationCheckRun::new(GithubOpaqueId::new("9"), "Tests", sha, status)
                .with_attempt_metadata(Some("github-actions".into()), None, Some(at.into()), None)
        };
        let criterion = "ci-check:42:Tests";
        let evaluate = |snapshot: &GithubPrValidationSnapshot| {
            ci_evidence(&request, snapshot, "Tests", 2000, criterion)
        };
        snapshot.check_runs = vec![check(
            GithubValidationRunStatus::Succeeded,
            GithubCommitSha::new("old"),
            "1970-01-01T00:00:03Z",
        )];
        assert_eq!(evaluate(&snapshot), Evidence::NeedsReview);
        snapshot.check_runs = vec![check(
            GithubValidationRunStatus::Succeeded,
            sha.clone(),
            "1970-01-01T00:00:01Z",
        )];
        assert_eq!(evaluate(&snapshot), Evidence::Pending);
        snapshot.check_runs = vec![check(
            GithubValidationRunStatus::InProgress,
            sha.clone(),
            "1970-01-01T00:00:03Z",
        )];
        assert_eq!(evaluate(&snapshot), Evidence::Pending);
        snapshot.check_runs = vec![check(
            GithubValidationRunStatus::Failed,
            sha.clone(),
            "1970-01-01T00:00:03Z",
        )];
        assert_eq!(evaluate(&snapshot), Evidence::Fail(criterion.into()));
        snapshot.check_runs = vec![check(
            GithubValidationRunStatus::Succeeded,
            sha,
            "1970-01-01T00:00:03Z",
        )];
        assert_eq!(evaluate(&snapshot), Evidence::Pass);
    }

    #[test]
    fn plan40_ci_lookup_holds_during_a_retryable_provider_failure() {
        let query = Query {
            workspace: "fixture".into(),
            request_id: "goal-1".into(),
            plan_version: 2,
            request: GithubPrValidationObservationRequest::new(
                GithubPullRequestTarget::new("owner/repo", 42),
                GithubCommitSha::new("current"),
                None,
            ),
        };
        let (observation, delay) = lookup(
            &|_, _| Err(GithubPrValidationError::retryable("fixture")),
            &query,
        );
        assert!(matches!(observation, Observation::Pending));
        assert_eq!(delay, CI_CACHE_TIME);
    }

    #[test]
    fn plan40_pending_verification_allows_committing_the_same_tree_once() {
        let worktree = TaskEvidenceTree {
            head_commit_sha: "a".repeat(40),
            tree_sha: "b".repeat(40),
            worktree_clean: false,
        };
        let commit = TaskEvidenceTree {
            head_commit_sha: "c".repeat(40),
            worktree_clean: true,
            ..worktree.clone()
        };
        assert!(matches_source(&worktree, &commit));
        assert!(!matches_source(&commit, &worktree));
        let changed = TaskEvidenceTree {
            tree_sha: "0".repeat(40),
            ..commit
        };
        assert!(!matches_source(&worktree, &changed));
    }

    #[test]
    fn plan40_host_receipt_is_bound_to_the_current_attempt_tree_and_criterion() {
        let source = TaskEvidenceTree {
            head_commit_sha: "a".repeat(40),
            tree_sha: "b".repeat(40),
            worktree_clean: false,
        };
        let scope = TaskEvidenceScope {
            task_id: "test-task".into(),
            scope_id: "test-scope".into(),
            acceptance_revision: 1,
            criteria_sha256: "c".repeat(64),
        };
        let recipe = TaskVerificationRecipe::RepoDeclaredCommandV1;
        let attempt = TaskVerificationAttemptProjection {
            attempt_id: "attempt-1".into(),
            scope: scope.clone(),
            criterion_id: "functional".into(),
            recipe,
            attempt: 1,
            requested_at: "1970-01-01T00:00:02Z".into(),
        };
        let stream = TaskVerificationStream {
            sha256: "d".repeat(64),
            size_bytes: 0,
            complete: true,
        };
        let receipt = TaskVerificationReceiptProjection {
            event_id: "receipt-1".into(),
            evidence_revision: 1,
            attempt: attempt.clone(),
            manifest: Some(TaskVerificationExecutionManifest {
                recipe,
                base_commit_sha: "e".repeat(40),
                base_tree_sha: "f".repeat(40),
                source: source.clone(),
                git_binary_sha256: "a".repeat(64),
                command_sha256: "b".repeat(64),
                environment_sha256: "c".repeat(64),
                configuration_sha256: "d".repeat(64),
                program_sha256: Some("e".repeat(64)),
                program_name: Some("cargo".into()),
            }),
            result: TaskVerificationResult::Executed {
                observation: Box::new(TaskVerificationObservation {
                    outcome: TaskVerificationExecutionOutcome::Exited { exit_code: 1 },
                    started_at: "1970-01-01T00:00:02Z".into(),
                    finished_at: "1970-01-01T00:00:03Z".into(),
                    duration_ms: 1000,
                    stdout: stream.clone(),
                    stderr: stream,
                }),
            },
            artifact: None,
            finished_at: "1970-01-01T00:00:03Z".into(),
        };
        let snapshot = TaskEvidencePlanningSnapshot {
            planning_revision: Some(1),
            evidence_revision: Some(1),
            unavailable: None,
            tasks: vec![TaskEvidenceTaskProjection {
                scope,
                source: None,
                unavailable: None,
                criteria: vec![TaskCriterionEvidenceProjection {
                    criterion: TaskAcceptanceCriterion {
                        id: "functional".into(),
                        scenario: "test".into(),
                        channel: TaskAcceptanceChannel::Command,
                        essential: true,
                        verification_recipe: Some(recipe),
                    },
                    state: None,
                    evidence: None,
                    waiver: None,
                    host_verification: Some(TaskVerificationProjection {
                        attempt: Some(attempt),
                        phase: TaskVerificationPhase::Finished,
                        receipt: Some(receipt),
                        state: TaskVerificationCurrentState::Failed,
                        unavailable: None,
                    }),
                }],
            }],
            truncated: false,
            next_task_id: None,
        };
        let criterion = "host-check:test-task:functional";
        let evaluate = |source: &TaskEvidenceTree, started_at| {
            host_check(
                &snapshot,
                source,
                "test-task",
                "functional",
                started_at,
                criterion,
            )
        };
        assert_eq!(evaluate(&source, 1000), Evidence::Fail(criterion.into()));
        assert_eq!(evaluate(&source, 3000), Evidence::Pending);
        let changed = TaskEvidenceTree {
            tree_sha: "0".repeat(40),
            ..source
        };
        assert_eq!(evaluate(&changed, 1000), Evidence::Pending);
    }
}
