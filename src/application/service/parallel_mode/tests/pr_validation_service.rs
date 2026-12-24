use super::{TempGitRepo, run_git, test_parallel_mode_service};
use crate::application::port::outbound::github_pr_validation_port::{
    GithubPrMergeState, GithubPrValidationObservationRequest, GithubPrValidationPort,
    GithubPrValidationSnapshot, GithubValidationActivity, GithubValidationActivityKind,
    GithubValidationActor, GithubValidationActorKind, GithubValidationBodyMarker,
    GithubValidationCheckRun, GithubValidationCursor, GithubValidationReviewState,
    GithubValidationRunStatus, GithubValidationSource, GithubValidationSourceObservation,
    GithubValidationSourceStatus, GithubValidationWorkflowRun,
};
use crate::application::port::outbound::pr_validation_remediation_port::{
    PrValidationRemediationPort, PrValidationRemediationRequest,
};
use crate::application::service::parallel_mode::{PrValidationPollRequest, PrValidationPollResult};
use crate::domain::github_review::{GithubCommitSha, GithubOpaqueId, GithubPullRequestTarget};
use crate::domain::parallel_mode::{
    IntegrationAttestation, IntegrationMethod, PrValidationCommitSha, PrValidationEvent,
    PrValidationObservedRunStatus, PrValidationPhase, PrValidationRecord, PrValidationRecordKey,
    PrValidationTarget, PrValidationTargetShaSnapshot, PrValidationWorkflowSelectionBasis,
};
use anyhow::Result;
use chrono::{DateTime, Utc};
use std::collections::{BTreeSet, VecDeque};
use std::sync::Mutex;

const HEAD_A: &str = "1111111111111111111111111111111111111111";
const HEAD_B: &str = "2222222222222222222222222222222222222222";
const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const MERGE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct SnapshotPort {
    snapshots: Mutex<VecDeque<GithubPrValidationSnapshot>>,
    requests: Mutex<Vec<GithubPrValidationObservationRequest>>,
    pool_root: std::path::PathBuf,
}

impl GithubPrValidationPort for SnapshotPort {
    fn load_validation_snapshot(
        &self,
        request: &GithubPrValidationObservationRequest,
    ) -> std::result::Result<
        GithubPrValidationSnapshot,
        crate::application::port::outbound::github_pr_validation_port::GithubPrValidationError,
    > {
        assert!(
            !self.pool_root.join(".leases").exists(),
            "validation polling must not hold a worktree/slot lease while waiting"
        );
        self.requests.lock().unwrap().push(request.clone());
        Ok(self.snapshots.lock().unwrap().pop_front().unwrap())
    }
}

struct FailingSnapshotPort;

impl GithubPrValidationPort for FailingSnapshotPort {
    fn load_validation_snapshot(
        &self,
        _request: &GithubPrValidationObservationRequest,
    ) -> std::result::Result<
        GithubPrValidationSnapshot,
        crate::application::port::outbound::github_pr_validation_port::GithubPrValidationError,
    > {
        Err(
            crate::application::port::outbound::github_pr_validation_port::GithubPrValidationError::retryable(
                "provider unavailable",
            ),
        )
    }
}

#[derive(Default)]
struct RemediationPort {
    unique: Mutex<BTreeSet<String>>,
    deliveries: Mutex<Vec<PrValidationRemediationRequest>>,
    after_delivery: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl PrValidationRemediationPort for RemediationPort {
    fn request_remediation(
        &self,
        request: &PrValidationRemediationRequest,
    ) -> Result<PrValidationRecordKey> {
        let mut unique = self.unique.lock().unwrap();
        if unique.insert(request.idempotency_key.as_str().to_string()) {
            self.deliveries.lock().unwrap().push(request.clone());
        }
        drop(unique);
        if let Some(after_delivery) = self.after_delivery.lock().unwrap().take() {
            after_delivery();
        }
        Ok(
            PrValidationRecordKey::new(format!("task-{}", request.idempotency_key.as_str()))
                .unwrap(),
        )
    }
}

fn sources() -> Vec<GithubValidationSourceObservation> {
    GithubValidationSource::ALL
        .into_iter()
        .map(|source| {
            GithubValidationSourceObservation::new(
                source,
                format!("rest:{source:?}"),
                GithubValidationSourceStatus::Complete,
                None,
            )
        })
        .collect()
}

fn snapshot(sha: &str, status: GithubValidationRunStatus) -> GithubPrValidationSnapshot {
    GithubPrValidationSnapshot {
        target: GithubPullRequestTarget::new("acme/widgets", 42),
        target_sha: GithubCommitSha::new(sha),
        evidence_sha: GithubCommitSha::new(sha),
        merge_state: GithubPrMergeState::Open,
        merge_sha: None,
        activities: Vec::new(),
        check_runs: vec![
            GithubValidationCheckRun::new(
                GithubOpaqueId::new("check:ci"),
                "Post-Merge Gate",
                GithubCommitSha::new(sha),
                status,
            )
            .with_attempt_metadata(
                Some("github-actions".to_string()),
                Some(GithubOpaqueId::new("check-suite:ci")),
                Some("2026-08-08T00:00:00Z".to_string()),
                Some("2026-08-08T00:01:00Z".to_string()),
            ),
        ],
        workflow_runs: Vec::new(),
        sources: sources(),
        next_cursor: None,
        provider_metadata: Default::default(),
    }
}

fn merged_snapshot() -> GithubPrValidationSnapshot {
    let mut snapshot = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
    snapshot.evidence_sha = GithubCommitSha::new(MERGE);
    snapshot.check_runs[0].target_sha = GithubCommitSha::new(MERGE);
    snapshot.merge_state = GithubPrMergeState::Merged;
    snapshot.merge_sha = Some(GithubCommitSha::new(MERGE));
    snapshot
}

fn target_shas(sha: &str) -> PrValidationTargetShaSnapshot {
    PrValidationTargetShaSnapshot::new(
        PrValidationCommitSha::new(sha).unwrap(),
        PrValidationCommitSha::new(BASE).unwrap(),
    )
}

fn registered_record() -> PrValidationRecord {
    PrValidationRecord::register(
        PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        PrValidationTarget::new("acme/widgets", 42).unwrap(),
        target_shas(HEAD_A),
    )
}

fn distributor_attested_record() -> PrValidationRecord {
    let observed_at = DateTime::parse_from_rfc3339("2026-08-10T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    registered_record()
        .transition(PrValidationEvent::IntegrationAttested(
            IntegrationAttestation::new(
                IntegrationMethod::DistributorCherryPick,
                PrValidationCommitSha::new(HEAD_A).unwrap(),
                Some(PrValidationCommitSha::new(BASE).unwrap()),
                PrValidationCommitSha::new(MERGE).unwrap(),
                Some(42),
                None,
                observed_at,
                observed_at,
            )
            .unwrap(),
        ))
        .unwrap()
}

fn request(repo: &TempGitRepo, revision: u64, sha: &str) -> PrValidationPollRequest {
    PrValidationPollRequest {
        workspace_dir: repo.workspace_dir(),
        pool_root: repo.pool_root(),
        record_key: PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        target_shas: target_shas(sha),
        delivery_revision: revision,
    }
}

fn setup(
    name: &str,
    snapshots: Vec<GithubPrValidationSnapshot>,
) -> (TempGitRepo, SnapshotPort, RemediationPort) {
    let repo = TempGitRepo::new(name);
    let observation = SnapshotPort {
        snapshots: Mutex::new(snapshots.into()),
        requests: Mutex::new(Vec::new()),
        pool_root: repo.pool_root(),
    };
    (repo, observation, RemediationPort::default())
}

#[test]
fn semantic_activity_policy_admits_only_actionable_human_events_idempotently() {
    for (index, kind, expected_source) in [
        (0, GithubValidationActivityKind::Review, "review"),
        (
            1,
            GithubValidationActivityKind::IssueComment,
            "issue_comment_command",
        ),
        (
            2,
            GithubValidationActivityKind::ReviewThread,
            "review_thread",
        ),
        (
            3,
            GithubValidationActivityKind::ReviewComment,
            "review_comment_command",
        ),
    ] {
        let mut observed = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
        let mut activity = GithubValidationActivity::new(
            GithubOpaqueId::new(format!("activity:{index}")),
            kind,
            "2026-08-08T00:00:00Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_A))
        .with_actor(Some(GithubValidationActor::new(
            "reviewer",
            GithubValidationActorKind::User,
        )));
        activity = match kind {
            GithubValidationActivityKind::Review => {
                activity.with_review_state(GithubValidationReviewState::ChangesRequested)
            }
            GithubValidationActivityKind::ReviewThread => activity.with_thread_resolved(false),
            GithubValidationActivityKind::IssueComment
            | GithubValidationActivityKind::ReviewComment => {
                activity.with_body_marker(GithubValidationBodyMarker::AkraRemediate)
            }
        };
        observed.activities.push(activity);
        let (repo, observation, remediation) = setup(
            &format!("validation-actionable-{index}"),
            vec![observed.clone(), observed],
        );
        let service = test_parallel_mode_service();
        service
            .persist_pr_validation_record(
                &repo.workspace_dir(),
                &repo.pool_root(),
                None,
                &registered_record(),
            )
            .unwrap();

        assert!(matches!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
                .unwrap(),
            PrValidationPollResult::RemediationRequested { .. }
        ));
        assert_eq!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
                .unwrap(),
            PrValidationPollResult::Waiting
        );
        let deliveries = remediation.deliveries.lock().unwrap();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].finding_key.source().as_str(), expected_source);
    }
}

#[test]
fn approved_lgtm_bot_self_resolved_and_past_revision_activity_admit_nothing() {
    let human = || {
        Some(GithubValidationActor::new(
            "reviewer",
            GithubValidationActorKind::User,
        ))
    };
    let mut observed = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
    observed.activities = vec![
        GithubValidationActivity::new(
            GithubOpaqueId::new("review:superseded-changes"),
            GithubValidationActivityKind::Review,
            "2026-08-07T23:59:59Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_A))
        .with_actor(human())
        .with_review_state(GithubValidationReviewState::ChangesRequested),
        GithubValidationActivity::new(
            GithubOpaqueId::new("review:approved"),
            GithubValidationActivityKind::Review,
            "2026-08-08T00:00:00Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_A))
        .with_actor(human())
        .with_review_state(GithubValidationReviewState::Approved),
        GithubValidationActivity::new(
            GithubOpaqueId::new("issue:lgtm"),
            GithubValidationActivityKind::IssueComment,
            "2026-08-08T00:00:01Z",
        )
        .with_actor(human()),
        GithubValidationActivity::new(
            GithubOpaqueId::new("review:bot"),
            GithubValidationActivityKind::Review,
            "2026-08-08T00:00:02Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_A))
        .with_actor(Some(GithubValidationActor::new(
            "dependabot[bot]",
            GithubValidationActorKind::Bot,
        )))
        .with_review_state(GithubValidationReviewState::ChangesRequested),
        GithubValidationActivity::new(
            GithubOpaqueId::new("review:self"),
            GithubValidationActivityKind::Review,
            "2026-08-08T00:00:03Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_A))
        .with_actor(Some(GithubValidationActor::new(
            "RefinedStone",
            GithubValidationActorKind::User,
        )))
        .with_review_state(GithubValidationReviewState::ChangesRequested),
        GithubValidationActivity::new(
            GithubOpaqueId::new("thread:resolved"),
            GithubValidationActivityKind::ReviewThread,
            "2026-08-08T00:00:04Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_A))
        .with_actor(human())
        .with_thread_resolved(true),
        GithubValidationActivity::new(
            GithubOpaqueId::new("review:past"),
            GithubValidationActivityKind::Review,
            "2026-08-08T00:00:05Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_B))
        .with_actor(human())
        .with_review_state(GithubValidationReviewState::ChangesRequested),
    ];
    let (repo, observation, remediation) =
        setup("validation-semantic-false-positive", vec![observed]);
    run_git(
        &repo.repo_root,
        &["config", "akra.githubLogin", "RefinedStone"],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert!(remediation.deliveries.lock().unwrap().is_empty());
    let record = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert!(record.finding_keys().is_empty());
}

#[test]
fn paginated_review_history_does_not_admit_before_the_latest_state_is_observed() {
    let mut observed = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
    let review_source = observed
        .sources
        .iter_mut()
        .find(|source| source.source == GithubValidationSource::Reviews)
        .expect("review source should exist");
    review_source.status = GithubValidationSourceStatus::Paginated;
    review_source.next_cursor = Some(GithubValidationCursor::new("reviews:2"));
    observed.next_cursor = Some(GithubValidationCursor::new("snapshot:reviews:2"));
    observed.activities.push(
        GithubValidationActivity::new(
            GithubOpaqueId::new("review:changes-page-1"),
            GithubValidationActivityKind::Review,
            "2026-08-08T00:00:00Z",
        )
        .with_commit_sha(GithubCommitSha::new(HEAD_A))
        .with_actor(Some(GithubValidationActor::new(
            "reviewer",
            GithubValidationActorKind::User,
        )))
        .with_review_state(GithubValidationReviewState::ChangesRequested),
    );
    let (repo, observation, remediation) =
        setup("validation-paginated-review-history", vec![observed]);
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn closed_pr_blocks_but_retryable_provider_error_does_not_persist_terminal_failure() {
    let mut closed = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
    closed.merge_state = GithubPrMergeState::Closed;
    let (blocked_repo, observation, remediation) =
        setup("validation-blocked-terminal", vec![closed]);
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &blocked_repo.workspace_dir(),
            &blocked_repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();
    assert_eq!(
        service
            .poll_pr_validation(
                &observation,
                &remediation,
                request(&blocked_repo, 1, HEAD_A),
            )
            .unwrap(),
        PrValidationPollResult::Blocked
    );
    let blocked = service
        .recover_pr_validation_record(
            &blocked_repo.workspace_dir(),
            &blocked_repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap()
        .operator_summary();
    assert_eq!(blocked.phase, PrValidationPhase::Blocked);
    assert_eq!(blocked.reason, "integration evidence is missing");

    let failed_repo = TempGitRepo::new("validation-failed-terminal");
    service
        .persist_pr_validation_record(
            &failed_repo.workspace_dir(),
            &failed_repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();
    let error = service
        .poll_pr_validation(
            &FailingSnapshotPort,
            &remediation,
            request(&failed_repo, 1, HEAD_A),
        )
        .expect_err(
            "retryable provider failure must be scheduled outside the record state machine",
        );
    assert_eq!(error, "provider unavailable");
    let failed = service
        .recover_pr_validation_record(
            &failed_repo.workspace_dir(),
            &failed_repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap()
        .operator_summary();
    assert_eq!(failed.phase, PrValidationPhase::Registered);
    assert_eq!(
        failed.reason,
        "validation sources or final catch-up are not complete"
    );
    assert!(!format!("{failed:?}").contains("ghp_provider_secret_canary"));
}

#[test]
fn validation_waits_for_ci_without_holding_a_worktree_or_slot_lease() {
    let (repo, observation, remediation) = setup(
        "validation-lease-free",
        vec![snapshot(HEAD_A, GithubValidationRunStatus::InProgress)],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    let result = service
        .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
        .unwrap();

    assert_eq!(result, PrValidationPollResult::Waiting);
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn replayed_event_and_stale_update_admit_no_duplicate() {
    let failed = snapshot(HEAD_A, GithubValidationRunStatus::Failed);
    let (repo, observation, remediation) =
        setup("validation-idempotency", vec![failed.clone(), failed]);
    let service = test_parallel_mode_service();
    let registered = registered_record();
    service
        .persist_pr_validation_record(&repo.workspace_dir(), &repo.pool_root(), None, &registered)
        .unwrap();

    let competing_service = service.clone();
    let workspace_dir = repo.workspace_dir();
    let pool_root = repo.pool_root();
    let expected = registered.clone();
    *remediation.after_delivery.lock().unwrap() = Some(Box::new(move || {
        let competing = expected
            .transition(PrValidationEvent::BeginPreMergeObservation)
            .unwrap()
            .transition(PrValidationEvent::ObservationCheckpointed {
                delivery_revision: 6,
                cursor: None,
                evidence_fingerprint: "competing-observation".to_string(),
            })
            .unwrap();
        competing_service
            .persist_pr_validation_record(&workspace_dir, &pool_root, Some(&expected), &competing)
            .unwrap();
    }));

    let lost_cas =
        service.poll_pr_validation(&observation, &remediation, request(&repo, 7, HEAD_A));
    assert!(
        lost_cas
            .unwrap_err()
            .contains("changed before validation transition")
    );

    let replay = service
        .poll_pr_validation(&observation, &remediation, request(&repo, 8, HEAD_A))
        .unwrap();
    let stale = service
        .poll_pr_validation(&observation, &remediation, request(&repo, 7, HEAD_A))
        .unwrap();

    assert!(matches!(
        replay,
        PrValidationPollResult::RemediationRequested { .. }
    ));
    assert_eq!(stale, PrValidationPollResult::StaleDeliveryIgnored);
    assert_eq!(remediation.deliveries.lock().unwrap().len(), 1);
    assert_eq!(observation.requests.lock().unwrap().len(), 2);
}

#[test]
fn remediation_uses_the_ordinary_task_identity_and_lifecycle_transitions_are_replay_safe() {
    let (repo, observation, remediation) = setup(
        "validation-remediation-lifecycle",
        vec![snapshot(HEAD_A, GithubValidationRunStatus::Failed)],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    service
        .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
        .unwrap();
    let delivery = remediation.deliveries.lock().unwrap()[0].clone();
    let task_id = format!("task-{}", delivery.idempotency_key.as_str());
    let queued = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    let finding_key = queued.finding_keys().into_iter().next().unwrap();
    assert_eq!(
        queued
            .remediation_for(&finding_key)
            .unwrap()
            .remediation_key()
            .as_str(),
        task_id
    );

    assert!(
        service
            .transition_pr_validation_remediation_started(
                &repo.workspace_dir(),
                &repo.pool_root(),
                &task_id,
            )
            .unwrap()
    );
    assert!(
        !service
            .transition_pr_validation_remediation_started(
                &repo.workspace_dir(),
                &repo.pool_root(),
                &task_id,
            )
            .unwrap()
    );
    assert!(
        service
            .transition_pr_validation_remediation_completed(
                &repo.workspace_dir(),
                &repo.pool_root(),
                &task_id,
            )
            .unwrap()
    );
    assert!(
        !service
            .transition_pr_validation_remediation_completed(
                &repo.workspace_dir(),
                &repo.pool_root(),
                &task_id,
            )
            .unwrap()
    );
    let completed = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(completed.phase(), PrValidationPhase::PreMergeObservation);
}

#[test]
fn target_sha_change_resets_cursor_and_revision_evidence_before_polling() {
    let (repo, observation, remediation) = setup(
        "validation-sha-reset",
        vec![
            snapshot(HEAD_A, GithubValidationRunStatus::Succeeded),
            snapshot(HEAD_B, GithubValidationRunStatus::InProgress),
        ],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();
    service
        .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
        .unwrap();

    service
        .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_B))
        .unwrap();

    let requests = observation.requests.lock().unwrap();
    assert_eq!(requests[1].target_sha.as_str(), HEAD_B);
    assert!(requests[1].cursor.is_none());
    let record = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(record.target_shas().source_sha().as_str(), HEAD_B);
    assert!(record.finding_keys().is_empty());
}

#[test]
fn stale_delivery_order_is_ignored_before_observation_or_persistence() {
    let (repo, observation, remediation) = setup(
        "validation-stale-order",
        vec![snapshot(HEAD_A, GithubValidationRunStatus::InProgress)],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();
    service
        .poll_pr_validation(&observation, &remediation, request(&repo, 9, HEAD_A))
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 8, HEAD_A))
            .unwrap(),
        PrValidationPollResult::StaleDeliveryIgnored
    );
    assert_eq!(observation.requests.lock().unwrap().len(), 1);
}

#[test]
fn cancelled_evidence_waits_without_a_remediation_task() {
    let mut cancelled = merged_snapshot();
    cancelled.check_runs[0].status = GithubValidationRunStatus::Cancelled;
    let (repo, observation, remediation) = setup(
        "cancelled-check",
        vec![cancelled.clone(), cancelled.clone(), cancelled],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    for revision in 1..=3 {
        assert_eq!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, revision, HEAD_A))
                .unwrap(),
            PrValidationPollResult::Waiting
        );
    }
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn failed_evidence_cannot_settle_after_remediation_completion() {
    let mut failed = merged_snapshot();
    failed.check_runs[0].status = GithubValidationRunStatus::Failed;
    let (repo, observation, remediation) = setup("failed-check", vec![failed.clone(), failed]);
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    let first = service
        .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
        .unwrap();
    assert!(matches!(
        first,
        PrValidationPollResult::RemediationRequested { .. }
    ));
    let delivery = remediation.deliveries.lock().unwrap()[0].clone();
    let task_id = format!("task-{}", delivery.idempotency_key.as_str());
    assert!(
        service
            .transition_pr_validation_remediation_completed(
                &repo.workspace_dir(),
                &repo.pool_root(),
                &task_id,
            )
            .unwrap()
    );

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting,
        "unsuccessful evidence must not settle"
    );
}

#[test]
fn required_missing_or_skipped_check_becomes_a_stable_policy_blocker() {
    for (name, status) in [
        ("missing", None),
        ("skipped", Some(GithubValidationRunStatus::Skipped)),
    ] {
        let mut observed = merged_snapshot();
        if let Some(status) = status {
            observed.check_runs[0].status = status;
        } else {
            observed.check_runs.clear();
            observed.workflow_runs = vec![
                GithubValidationWorkflowRun::new(
                    GithubOpaqueId::new("workflow:terminal-without-required-context"),
                    "Native PR Checks",
                    GithubCommitSha::new(MERGE),
                    GithubValidationRunStatus::Succeeded,
                )
                .with_attempt_metadata(
                    1,
                    Some("2026-08-08T00:00:00Z".to_string()),
                    Some("2026-08-08T00:10:00Z".to_string()),
                ),
            ];
        }
        let (repo, observation, remediation) = setup(
            &format!("validation-required-{name}"),
            vec![observed.clone(), observed],
        );
        let service = test_parallel_mode_service();
        service
            .persist_pr_validation_record(
                &repo.workspace_dir(),
                &repo.pool_root(),
                None,
                &registered_record(),
            )
            .unwrap();

        assert_eq!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
                .unwrap(),
            PrValidationPollResult::Waiting
        );
        assert_eq!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
                .unwrap(),
            PrValidationPollResult::Blocked
        );
        assert!(remediation.deliveries.lock().unwrap().is_empty());
    }
}

#[test]
fn the_integrated_commit_decides_whether_the_gate_is_required() {
    const CI: &str = "name: CI";
    const GATE: &str = "name: Post-Merge Gate";
    use GithubValidationRunStatus::{Failed, InProgress, Skipped, Succeeded};
    use PrValidationPhase::{Blocked, PostMergeObservation, RemediationQueued, Settled};
    // name, workflow in the PR head, workflow in the integrated commit, check, workflow run, phase
    for (name, head_workflow, integrated_workflow, check, run, expected) in [
        ("no-gate", CI, CI, Succeeded, Succeeded, Settled),
        ("gate-added", CI, GATE, Succeeded, Succeeded, Blocked),
        ("gate-removed", GATE, CI, Succeeded, Succeeded, Settled),
        ("skipped", CI, CI, Skipped, Succeeded, Settled),
        ("failed", CI, CI, Failed, Failed, RemediationQueued),
        (
            "running",
            CI,
            CI,
            InProgress,
            InProgress,
            PostMergeObservation,
        ),
        (
            "failed-run",
            CI,
            CI,
            Succeeded,
            Failed,
            PostMergeObservation,
        ),
    ] {
        let (repo, mut observation, remediation) = setup(name, Vec::new());
        let commit = |workflow: &str| {
            let workflows = repo.repo_root.join(".github").join("workflows");
            std::fs::create_dir_all(&workflows).unwrap();
            std::fs::write(workflows.join("ci.yml"), workflow).unwrap();
            run_git(&repo.repo_root, &["add", ".github"]);
            run_git(
                &repo.repo_root,
                &["commit", "--allow-empty", "-m", "set workflow"],
            );
            repo.head_sha()
        };
        let head = commit(head_workflow);
        let integrated = GithubCommitSha::new(commit(integrated_workflow));
        let mut observed = merged_snapshot();
        observed.target_sha = GithubCommitSha::new(&head);
        observed.evidence_sha = integrated.clone();
        observed.merge_sha = Some(integrated.clone());
        observed.check_runs[0].name = "CI".to_string();
        observed.check_runs[0].target_sha = integrated.clone();
        observed.check_runs[0].status = check;
        observed.workflow_runs = vec![GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:ci"),
            "CI",
            integrated,
            run,
        )];
        observation.snapshots = Mutex::new(vec![observed.clone(), observed].into());
        let service = test_parallel_mode_service();
        let record = PrValidationRecord::register(
            PrValidationRecordKey::new("acme/widgets#42").unwrap(),
            PrValidationTarget::new("acme/widgets", 42).unwrap(),
            target_shas(&head),
        );
        service
            .persist_pr_validation_record(&repo.workspace_dir(), &repo.pool_root(), None, &record)
            .unwrap();

        for delivery_revision in 1..=2 {
            service
                .poll_pr_validation(
                    &observation,
                    &remediation,
                    request(&repo, delivery_revision, &head),
                )
                .unwrap();
        }

        let phase = service
            .recover_pr_validation_record(&repo.workspace_dir(), &repo.pool_root(), record.key())
            .unwrap()
            .unwrap()
            .phase();
        assert_eq!(phase, expected, "{name}");
    }
}

#[test]
fn missing_required_check_waits_while_the_workflow_container_is_active() {
    let mut observed = merged_snapshot();
    observed.check_runs.clear();
    observed.workflow_runs = vec![
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:active-before-gate"),
            "Native PR Checks",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::InProgress,
        )
        .with_attempt_metadata(
            1,
            Some("2026-08-08T00:00:00Z".to_string()),
            Some("2026-08-08T00:01:00Z".to_string()),
        ),
    ];
    let (repo, observation, remediation) = setup(
        "validation-required-missing-active-workflow",
        vec![observed.clone(), observed.clone(), observed],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    for revision in 1..=3 {
        assert_eq!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, revision, HEAD_A),)
                .unwrap(),
            PrValidationPollResult::Waiting
        );
    }
    assert_eq!(
        service
            .recover_pr_validation_record(
                &repo.workspace_dir(),
                &repo.pool_root(),
                &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
            )
            .unwrap()
            .unwrap()
            .phase(),
        PrValidationPhase::PostMergeObservation
    );
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn optional_skip_and_workflow_failure_are_diagnostic_when_the_required_check_succeeds() {
    let mut observed = merged_snapshot();
    observed.check_runs.push(
        GithubValidationCheckRun::new(
            GithubOpaqueId::new("check:optional-rust"),
            "Rust Tests",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::Skipped,
        )
        .with_attempt_metadata(
            Some("github-actions".to_string()),
            Some(GithubOpaqueId::new("check-suite:optional-rust")),
            Some("2026-08-08T00:00:00Z".to_string()),
            Some("2026-08-08T00:00:00Z".to_string()),
        ),
    );
    observed.workflow_runs = vec![
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:provider-failure"),
            "Native PR Checks",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::Cancelled,
        )
        .with_attempt_metadata(
            2,
            Some("2026-08-08T00:00:00Z".to_string()),
            Some("2026-08-08T00:02:00Z".to_string()),
        ),
    ];
    let (repo, observation, remediation) = setup(
        "validation-workflow-diagnostic",
        vec![observed.clone(), observed],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn successful_latest_attempt_suppresses_an_older_failed_attempt() {
    let mut observed = merged_snapshot();
    observed.workflow_runs = vec![
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:attempt-2-secret"),
            "Post-Merge Validation",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::Succeeded,
        )
        .with_attempt_metadata(
            2,
            Some("2026-08-08T00:00:00Z".to_string()),
            Some("2026-08-08T00:02:00Z".to_string()),
        )
        .with_attempt_correlation(
            Some(GithubOpaqueId::new("check-suite:ci")),
            Some("2026-08-08T00:00:00Z".to_string()),
        ),
    ];
    observed.check_runs.insert(
        0,
        GithubValidationCheckRun::new(
            GithubOpaqueId::new("check:attempt-1"),
            "Post-Merge Gate",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::Failed,
        )
        .with_attempt_metadata(
            Some("github-actions".to_string()),
            Some(GithubOpaqueId::new("check-suite:attempt-1")),
            Some("2026-08-07T23:00:00Z".to_string()),
            Some("2026-08-07T23:01:00Z".to_string()),
        ),
    );
    let (repo, observation, remediation) = setup(
        "validation-latest-attempt-success",
        vec![observed.clone(), observed],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    let projected = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        projected.observation_projection().required_checks()[0].latest_attempt(),
        Some(2)
    );
    assert_eq!(
        projected.observation_projection().workflows()[0].run_attempt(),
        2
    );
    let visible_projection = serde_json::to_string(projected.observation_projection()).unwrap();
    for provider_secret in [
        "check:attempt-1",
        "check-suite:ci",
        "workflow:attempt-2-secret",
    ] {
        assert!(!visible_projection.contains(provider_secret));
    }
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn newer_workflow_run_replaces_an_older_high_attempt_and_prevents_stale_settlement() {
    let mut observed = merged_snapshot();
    observed.workflow_runs = vec![
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:older-run"),
            "Native PR Checks",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::Succeeded,
        )
        .with_attempt_metadata(
            3,
            Some("2026-08-08T00:00:00Z".to_string()),
            Some("2026-08-08T04:00:00Z".to_string()),
        )
        .with_attempt_correlation(
            Some(GithubOpaqueId::new("check-suite:ci")),
            Some("2026-08-08T00:00:00Z".to_string()),
        ),
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:newer-run"),
            "Native PR Checks",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::InProgress,
        )
        .with_attempt_metadata(
            1,
            Some("2026-08-08T05:00:00Z".to_string()),
            Some("2026-08-08T05:01:00Z".to_string()),
        )
        .with_attempt_correlation(
            Some(GithubOpaqueId::new("check-suite:newer")),
            Some("2026-08-08T05:00:00Z".to_string()),
        ),
    ];
    let (repo, observation, remediation) = setup(
        "validation-newer-run-selection",
        vec![observed.clone(), observed],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    let projected = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    let workflow = &projected.observation_projection().workflows()[0];
    assert_eq!(workflow.run_attempt(), 1);
    assert_eq!(workflow.status(), PrValidationObservedRunStatus::InProgress);
    assert_eq!(workflow.created_at(), Some("2026-08-08T05:00:00Z"));
    assert_eq!(
        workflow.selection_basis(),
        PrValidationWorkflowSelectionBasis::NewestRun
    );
    let history = projected.observation_projection().workflow_history();
    assert_eq!(history.len(), 2);
    assert!(history[0].is_selected());
    assert_eq!(history[0].run_attempt(), 1);
    assert!(!history[1].is_selected());
    assert_eq!(history[1].run_attempt(), 3);

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting,
        "the older successful check must not settle while the newer run is active"
    );
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn unrelated_active_workflow_does_not_block_a_complete_required_check_container() {
    let mut observed = merged_snapshot();
    observed.workflow_runs = vec![
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:required"),
            "Native PR Checks",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::Succeeded,
        )
        .with_attempt_metadata(
            1,
            Some("2026-08-08T00:00:00Z".to_string()),
            Some("2026-08-08T00:02:00Z".to_string()),
        )
        .with_attempt_correlation(
            Some(GithubOpaqueId::new("check-suite:ci")),
            Some("2026-08-08T00:00:00Z".to_string()),
        ),
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:unrelated"),
            "Long Diagnostics",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::InProgress,
        )
        .with_attempt_metadata(
            1,
            Some("2026-08-08T00:03:00Z".to_string()),
            Some("2026-08-08T00:04:00Z".to_string()),
        )
        .with_attempt_correlation(
            Some(GithubOpaqueId::new("check-suite:unrelated")),
            Some("2026-08-08T00:03:00Z".to_string()),
        ),
    ];
    let (repo, observation, remediation) = setup(
        "validation-unrelated-active-workflow",
        vec![observed.clone(), observed],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
}

#[test]
fn active_rerun_cannot_settle_from_the_previous_attempts_successful_gate() {
    let suite_id = GithubOpaqueId::new("check-suite:ci");
    let mut active = merged_snapshot();
    active.workflow_runs = vec![
        GithubValidationWorkflowRun::new(
            GithubOpaqueId::new("workflow:rerun"),
            "Native PR Checks",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::InProgress,
        )
        .with_attempt_metadata(
            2,
            Some("2026-08-08T00:00:00Z".to_string()),
            Some("2026-08-08T01:01:00Z".to_string()),
        )
        .with_attempt_correlation(
            Some(suite_id.clone()),
            Some("2026-08-08T01:00:00Z".to_string()),
        ),
    ];
    let mut completed = active.clone();
    completed.check_runs.push(
        GithubValidationCheckRun::new(
            GithubOpaqueId::new("check:ci-attempt-2"),
            "Post-Merge Gate",
            GithubCommitSha::new(MERGE),
            GithubValidationRunStatus::Succeeded,
        )
        .with_attempt_metadata(
            Some("github-actions".to_string()),
            Some(suite_id),
            Some("2026-08-08T01:10:00Z".to_string()),
            Some("2026-08-08T01:11:00Z".to_string()),
        ),
    );
    completed.workflow_runs[0].status = GithubValidationRunStatus::Succeeded;
    let (repo, observation, remediation) = setup(
        "validation-active-rerun",
        vec![active.clone(), active, completed.clone(), completed],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    for revision in 1..=3 {
        assert_eq!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, revision, HEAD_A))
                .unwrap(),
            PrValidationPollResult::Waiting
        );
    }
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 4, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    assert!(remediation.deliveries.lock().unwrap().is_empty());
}

#[test]
fn malicious_provider_identity_is_bounded_before_remediation() {
    let mut failed = snapshot(HEAD_A, GithubValidationRunStatus::Failed);
    failed.check_runs[0].id = GithubOpaqueId::new(format!("evil\n{}", "x".repeat(2_000)));
    let (repo, observation, remediation) = setup("validation-provider-bounds", vec![failed]);
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert!(matches!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::RemediationRequested { .. }
    ));
    let delivery = remediation.deliveries.lock().unwrap()[0].clone();
    assert!(delivery.finding_key.provider_event_id().len() <= 96);
    assert!(
        !delivery
            .finding_key
            .provider_event_id()
            .contains(['\r', '\n'])
    );
    assert!(delivery.summary.chars().count() < 256);
    assert!(!delivery.summary.contains(['\r', '\n']));
}

#[test]
fn merge_sha_evidence_mismatch_persists_failure_before_checkpointing() {
    let mut merged = merged_snapshot();
    merged.evidence_sha = GithubCommitSha::new(HEAD_A);
    merged.check_runs[0].target_sha = GithubCommitSha::new(HEAD_A);
    let (repo, observation, remediation) = setup("validation-merge-evidence", vec![merged]);
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Failed
    );
    let record = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(record.phase(), PrValidationPhase::Failed);
    assert_eq!(
        record.operator_summary().reason,
        "trusted validation identity did not match the record"
    );
    assert_eq!(record.observation_revision(), 0);
}

#[test]
fn closed_pr_with_distributor_attestation_continues_post_merge_validation() {
    let mut closed = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
    closed.merge_state = GithubPrMergeState::Closed;
    closed.evidence_sha = GithubCommitSha::new(MERGE);
    closed.check_runs[0].target_sha = GithubCommitSha::new(MERGE);
    let (repo, observation, remediation) = setup(
        "validation-distributor-attested-closed",
        vec![closed.clone(), closed],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &distributor_attested_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        observation.requests.lock().unwrap()[0]
            .evidence_sha
            .as_ref()
            .map(GithubCommitSha::as_str),
        Some(MERGE)
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    let record = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(record.phase(), PrValidationPhase::Settled);
    assert_eq!(
        record.evidence_sha().map(PrValidationCommitSha::as_str),
        Some(MERGE)
    );
}

#[test]
fn github_merge_cannot_replace_distributor_integration_authority() {
    let (repo, observation, remediation) = setup(
        "validation-integration-authority-conflict",
        vec![merged_snapshot()],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &distributor_attested_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Failed
    );
    let record = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(record.phase(), PrValidationPhase::Failed);
    assert_eq!(
        record.operator_summary().reason,
        "integration authority conflicts with trusted evidence"
    );
}

#[test]
fn terminal_provider_check_and_catch_up_settle_once() {
    let merged = merged_snapshot();
    let mut late_event = merged.clone();
    late_event.check_runs.push(GithubValidationCheckRun::new(
        GithubOpaqueId::new("check:late-success"),
        "late successful check",
        GithubCommitSha::new(MERGE),
        GithubValidationRunStatus::Succeeded,
    ));
    let (repo, observation, remediation) = setup(
        "validation-post-merge",
        vec![merged, late_event.clone(), late_event],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 3, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 3, HEAD_A))
            .unwrap(),
        PrValidationPollResult::StaleDeliveryIgnored
    );
    let record = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(record.phase(), PrValidationPhase::Settled);
}

#[test]
fn verified_record_reopens_once_for_a_late_actionable_event_after_restart() {
    let merged = merged_snapshot();
    let mut late = merged.clone();
    late.activities.push(
        GithubValidationActivity::new(
            GithubOpaqueId::new("issue-command:late"),
            GithubValidationActivityKind::IssueComment,
            "2026-08-10T00:10:00Z",
        )
        .with_actor(Some(GithubValidationActor::new(
            "operator",
            GithubValidationActorKind::User,
        )))
        .with_body_marker(GithubValidationBodyMarker::AkraFix),
    );
    let (repo, observation, remediation) = setup(
        "validation-late-event-reopen",
        vec![merged.clone(), merged, late.clone(), late],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    let verified = service
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert!(verified.review_watch_active());

    let restarted = test_parallel_mode_service();
    assert!(matches!(
        restarted
            .poll_pr_validation(&observation, &remediation, request(&repo, 3, HEAD_A))
            .unwrap(),
        PrValidationPollResult::RemediationRequested { .. }
    ));
    let queued = restarted
        .recover_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            &PrValidationRecordKey::new("acme/widgets#42").unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(queued.phase(), PrValidationPhase::RemediationQueued);
    let task_id = remediation.deliveries.lock().unwrap()[0]
        .idempotency_key
        .as_str()
        .to_string();
    let task_id = format!("task-{task_id}");
    assert!(
        restarted
            .transition_pr_validation_remediation_completed(
                &repo.workspace_dir(),
                &repo.pool_root(),
                &task_id,
            )
            .unwrap()
    );

    assert_eq!(
        restarted
            .poll_pr_validation(&observation, &remediation, request(&repo, 4, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    assert_eq!(remediation.deliveries.lock().unwrap().len(), 1);
}

#[test]
fn terminal_pagination_cursor_is_reused_for_stable_catch_up() {
    let merged = merged_snapshot();
    let mut partial = merged.clone();
    partial.sources[0].status = GithubValidationSourceStatus::Paginated;
    partial.sources[0].next_cursor = Some(GithubValidationCursor::new("source:page-2"));
    partial.next_cursor = Some(GithubValidationCursor::new("page-2"));

    let (repo, observation, remediation) = setup(
        "validation-terminal-pagination-cursor",
        vec![partial, merged.clone(), merged],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 1, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 2, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Waiting
    );
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 3, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    assert_eq!(
        observation
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|request| {
                request
                    .cursor
                    .as_ref()
                    .map(|cursor| cursor.as_str().to_string())
            })
            .collect::<Vec<_>>(),
        vec![None, Some("page-2".to_string()), Some("page-2".to_string()),]
    );
}

#[test]
fn merge_observation_clears_pre_merge_terminal_cursor() {
    let mut pre_merge_partial = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
    pre_merge_partial.sources[0].status = GithubValidationSourceStatus::Paginated;
    pre_merge_partial.sources[0].next_cursor = Some(GithubValidationCursor::new("source:page-2"));
    pre_merge_partial.next_cursor = Some(GithubValidationCursor::new("page-2"));
    let pre_merge_complete = snapshot(HEAD_A, GithubValidationRunStatus::Succeeded);
    let merged = merged_snapshot();
    let (repo, observation, remediation) = setup(
        "validation-merge-clears-terminal-cursor",
        vec![
            pre_merge_partial,
            pre_merge_complete,
            merged.clone(),
            merged,
        ],
    );
    let service = test_parallel_mode_service();
    service
        .persist_pr_validation_record(
            &repo.workspace_dir(),
            &repo.pool_root(),
            None,
            &registered_record(),
        )
        .unwrap();

    for revision in 1..=3 {
        assert_eq!(
            service
                .poll_pr_validation(&observation, &remediation, request(&repo, revision, HEAD_A),)
                .unwrap(),
            PrValidationPollResult::Waiting
        );
    }
    assert_eq!(
        service
            .poll_pr_validation(&observation, &remediation, request(&repo, 4, HEAD_A))
            .unwrap(),
        PrValidationPollResult::Settled
    );
    assert_eq!(
        observation
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|request| {
                request
                    .cursor
                    .as_ref()
                    .map(|cursor| cursor.as_str().to_string())
            })
            .collect::<Vec<_>>(),
        vec![
            None,
            Some("page-2".to_string()),
            Some("page-2".to_string()),
            None,
        ]
    );
}
