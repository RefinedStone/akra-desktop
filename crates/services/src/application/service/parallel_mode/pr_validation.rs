use std::ffi::OsString;
use std::path::PathBuf;

#[cfg(any(test, feature = "test-support"))]
use std::cell::RefCell;

use chrono::Utc;
use sha2::{Digest, Sha256};

use super::ParallelModeService;
use super::pr_validation_finding_policy::{ActionableFindingDecision, ActionableFindingPolicy};
use super::pr_validation_workflow_selection::{
    select_bounded_workflow_history, select_latest_workflows_by_name,
};
use crate::application::port::outbound::github_pr_validation_port::{
    GithubExpectedCheckStatus, GithubPostMergeValidationDecision, GithubPrMergeState,
    GithubPrValidationError, GithubPrValidationErrorClass, GithubPrValidationObservationRequest,
    GithubPrValidationPort, GithubPrValidationSnapshot, GithubValidationProviderMetadata,
    GithubValidationRunStatus, GithubValidationSource, GithubValidationSourceLifecycle,
    GithubValidationSourceStatus,
};
use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityDistributorQueueRecord, PlanningAuthorityPort,
};
use crate::application::port::outbound::pr_validation_remediation_port::{
    PrValidationRemediationKey, PrValidationRemediationPort, PrValidationRemediationRequest,
};
use crate::application::service::planning::{PlanningQueueUseCases, PlanningTaskCreateInput};
use crate::domain::github_review::{GithubCommitSha, GithubPullRequestTarget};
use crate::domain::parallel_mode::{
    IntegrationAttestation, IntegrationMethod, PostMergeValidationContract,
    PrValidationCatchUpState, PrValidationCheckKind, PrValidationCommitSha, PrValidationCompletion,
    PrValidationEvent, PrValidationFinding, PrValidationFindingKey, PrValidationFindingSource,
    PrValidationObservationProjection, PrValidationObservedCheck, PrValidationObservedCheckStatus,
    PrValidationObservedProvider, PrValidationObservedProviderLifecycle,
    PrValidationObservedProviderStatus, PrValidationObservedRunStatus,
    PrValidationObservedWorkflow, PrValidationPhase, PrValidationPollErrorClass,
    PrValidationProviderCompletion, PrValidationProviderKey, PrValidationRecord,
    PrValidationRecordKey, PrValidationRemediationCorrelation, PrValidationRequiredCheck,
    PrValidationSchedulerMode, PrValidationTarget, PrValidationTargetShaSnapshot,
    PrValidationTerminalReason, PrValidationTransitionRejection,
};
use crate::domain::planning::TaskStatus;

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static BEFORE_DISTRIBUTOR_ATTESTATION_PERSIST_HOOK: RefCell<Option<Box<dyn FnOnce()>>> =
        RefCell::new(None);
}

#[cfg(any(test, feature = "test-support"))]
pub fn install_before_distributor_attestation_persist_hook(hook: impl FnOnce() + 'static) {
    BEFORE_DISTRIBUTOR_ATTESTATION_PERSIST_HOOK.with(|slot| {
        let previous = slot.borrow_mut().replace(Box::new(hook));
        assert!(
            previous.is_none(),
            "distributor attestation test hook already installed"
        );
    });
}

#[cfg(any(test, feature = "test-support"))]
fn run_before_distributor_attestation_persist_hook() {
    BEFORE_DISTRIBUTOR_ATTESTATION_PERSIST_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().take() {
            hook();
        }
    });
}

#[cfg(not(any(test, feature = "test-support")))]
fn run_before_distributor_attestation_persist_hook() {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrValidationPollRequest {
    pub workspace_dir: String,
    pub pool_root: PathBuf,
    pub record_key: PrValidationRecordKey,
    pub target_shas: PrValidationTargetShaSnapshot,
    pub delivery_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrValidationPollResult {
    Waiting,
    RemediationRequested {
        idempotency_key: PrValidationRemediationKey,
    },
    Settled,
    Blocked,
    Failed,
    StaleDeliveryIgnored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrValidationPollExecution {
    pub result: PrValidationPollResult,
    /// Two polls saw the same finished runs, or the pull request is closed without a merge.
    /// Only a rerun, a new review or a reopen can change the result.
    pub evidence_is_final: bool,
    pub provider_metadata: GithubValidationProviderMetadata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrValidationPollFailure {
    pub class: PrValidationPollErrorClass,
    pub message: String,
    pub retry_after_at: Option<chrono::DateTime<Utc>>,
    pub provider_metadata: GithubValidationProviderMetadata,
}

impl PrValidationPollFailure {
    fn from_provider(error: GithubPrValidationError) -> Self {
        let class = match error.class {
            GithubPrValidationErrorClass::RetryableProvider => {
                PrValidationPollErrorClass::RetryableProvider
            }
            GithubPrValidationErrorClass::AuthenticationBlocked => {
                PrValidationPollErrorClass::AuthenticationBlocked
            }
            GithubPrValidationErrorClass::IdentityFailed => {
                PrValidationPollErrorClass::IdentityFailed
            }
            GithubPrValidationErrorClass::IntegrityFailed => {
                PrValidationPollErrorClass::IntegrityFailed
            }
        };
        Self {
            class,
            message: bounded_poll_error(error.message),
            retry_after_at: error.retry_after_at,
            provider_metadata: error.provider_metadata,
        }
    }

    fn admission(message: impl Into<String>) -> Self {
        Self {
            class: PrValidationPollErrorClass::AdmissionRetryable,
            message: bounded_poll_error(message.into()),
            retry_after_at: None,
            provider_metadata: GithubValidationProviderMetadata::default(),
        }
    }
}

impl From<String> for PrValidationPollFailure {
    fn from(message: String) -> Self {
        Self {
            class: PrValidationPollErrorClass::IntegrityFailed,
            message: bounded_poll_error(message),
            retry_after_at: None,
            provider_metadata: GithubValidationProviderMetadata::default(),
        }
    }
}

fn bounded_poll_error(value: String) -> String {
    let one_line = value.replace(['\r', '\n'], " ");
    let bounded = one_line.chars().take(320).collect::<String>();
    if bounded.trim().is_empty() {
        "PR validation poll failed".to_string()
    } else {
        bounded
    }
}

fn poll_execution(
    result: PrValidationPollResult,
    provider_metadata: GithubValidationProviderMetadata,
) -> PrValidationPollExecution {
    PrValidationPollExecution {
        result,
        evidence_is_final: false,
        provider_metadata,
    }
}

pub struct PlanningQueuePrValidationRemediationPort<'a> {
    queue: &'a PlanningQueueUseCases,
    workspace_dir: &'a str,
}

impl<'a> PlanningQueuePrValidationRemediationPort<'a> {
    pub fn new(queue: &'a PlanningQueueUseCases, workspace_dir: &'a str) -> Self {
        Self {
            queue,
            workspace_dir,
        }
    }
}

impl PrValidationRemediationPort for PlanningQueuePrValidationRemediationPort<'_> {
    fn request_remediation(
        &self,
        request: &PrValidationRemediationRequest,
    ) -> anyhow::Result<PrValidationRecordKey> {
        let origin = self.queue.validation_remediation_origin(
            self.workspace_dir,
            request.validation_record_key.as_str(),
        )?;
        let idempotency_key = match origin {
            Some(origin) => remediation_key_for_identity(
                &PrValidationRecordKey::new(origin).map_err(anyhow::Error::msg)?,
                &request.target_sha,
                &request.finding_key,
            ),
            None => request.idempotency_key.clone(),
        };
        let admission = self.queue.admit_validation_remediation_once(
            self.workspace_dir,
            request.validation_record_key.as_str(),
            idempotency_key.as_str(),
            PlanningTaskCreateInput {
                acceptance: None,
                direction_id: None,
                direction_relation_note: Some(format!(
                    "Remediates validation record {} for {}#{}",
                    request.validation_record_key.as_str(),
                    request.target.repository(),
                    request.target.pull_request_number()
                )),
                title: format!(
                    "Remediate PR #{} validation finding",
                    request.target.pull_request_number()
                ),
                description: Some(format!(
                    "Validation record: {}\nTarget SHA: {}\nFinding: {}",
                    request.validation_record_key.as_str(),
                    request.target_sha.as_str(),
                    request.summary
                )),
                status: Some(TaskStatus::Ready),
                base_priority: None,
                dynamic_priority_delta: None,
                priority_reason: None,
                depends_on: Vec::new(),
                blocked_by: Vec::new(),
            },
        )?;
        PrValidationRecordKey::new(admission.task_id).map_err(anyhow::Error::msg)
    }
}

pub(super) fn register_distributor_pr_validation_with_ports(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    pool_root: &std::path::Path,
    record: &PlanningAuthorityDistributorQueueRecord,
) -> Result<PrValidationRecordKey, String> {
    let target = record.delivery_target.as_ref().ok_or_else(|| {
        "cannot register PR validation without an immutable delivery target".to_string()
    })?;
    let pull_request_number = record.pull_request_number.ok_or_else(|| {
        "cannot register PR validation before a pull request is ensured".to_string()
    })?;
    let original_key = PrValidationRecordKey::new(&record.queue_item_id)?;
    let key = planning_authority
        .resolve_runtime_pr_validation_successor_key(workspace_dir, &original_key)
        .map_err(|error| error.to_string())?;
    let registered = PrValidationRecord::register(
        key.clone(),
        PrValidationTarget::new(&target.github_repository, pull_request_number)?,
        PrValidationTargetShaSnapshot::new(
            PrValidationCommitSha::new(record.effective_source_commit_sha())?,
            PrValidationCommitSha::new(&record.source_base_commit_sha)?,
        ),
    );
    match super::pr_validation_store::recover_pr_validation_record_mirror(
        planning_authority,
        runtime,
        workspace_dir,
        pool_root,
        &key,
    )? {
        Some(existing) if existing == registered => Ok(key),
        Some(existing)
            if existing.target() == registered.target()
                && existing.target_shas() == registered.target_shas() =>
        {
            Ok(key)
        }
        Some(_) => Err(format!(
            "PR validation record `{}` is already registered with different immutable identity",
            key.as_str()
        )),
        None => {
            super::pr_validation_store::persist_pr_validation_record(
                planning_authority,
                runtime,
                workspace_dir,
                pool_root,
                None,
                &registered,
            )?;
            Ok(key)
        }
    }
}

/// The integrated commit decides once whether the built-in gate exists. A merge commit that GitHub
/// made may not be fetched yet; then the PR head decides. The gate stays required without proof.
fn settle_post_merge_gate(
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    current: &PrValidationRecord,
    next: PrValidationRecord,
) -> PrValidationRecord {
    let Some(evidence_sha) = next.evidence_sha() else {
        return next;
    };
    if current.evidence_sha().is_some() {
        return next;
    }
    let gate_is_defined = [evidence_sha, next.target_shas().source_sha()]
        .into_iter()
        .find_map(|sha| post_merge_gate_is_defined(runtime, workspace_dir, sha.as_str()));
    if gate_is_defined == Some(false) {
        next.without_post_merge_gate()
    } else {
        next
    }
}

/// `None` when Git cannot read the commit.
fn post_merge_gate_is_defined(
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    commit_sha: &str,
) -> Option<bool> {
    let args = [
        "-C",
        workspace_dir,
        "grep",
        "--quiet",
        "--fixed-strings",
        "-e",
        PostMergeValidationContract::POST_MERGE_GATE,
        commit_sha,
        "--",
        ":(top).github/workflows",
    ]
    .map(OsString::from);
    // `git grep` exits with 0 for a match, 1 for no match, and more for an error.
    match runtime.run_git_command(&args, None).ok()?.exit_code? {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

pub fn attest_distributor_pr_validation_with_ports(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    pool_root: &std::path::Path,
    record: &PlanningAuthorityDistributorQueueRecord,
) -> Result<(), String> {
    let original_key = PrValidationRecordKey::new(&record.queue_item_id)?;
    let mut key = planning_authority
        .resolve_runtime_pr_validation_successor_key(workspace_dir, &original_key)
        .map_err(|error| error.to_string())?;
    let mut current = super::pr_validation_store::recover_pr_validation_record_mirror(
        planning_authority,
        runtime,
        workspace_dir,
        pool_root,
        &key,
    )?;
    if current.is_none() {
        // Explicit direct-delivery compatibility has no PR identity to validate and must not
        // fabricate one. A preserved/ensured PR does have enough immutable identity, so recover
        // a missing registration before recording the verified distributor evidence.
        if record.pull_request_number.is_none() {
            return Ok(());
        }
        register_distributor_pr_validation_with_ports(
            planning_authority,
            runtime,
            workspace_dir,
            pool_root,
            record,
        )?;
        current = super::pr_validation_store::recover_pr_validation_record_mirror(
            planning_authority,
            runtime,
            workspace_dir,
            pool_root,
            &key,
        )?;
    }
    let mut current = current.ok_or_else(|| {
        format!(
            "PR validation record `{}` is missing after integration registration",
            key.as_str()
        )
    })?;
    let integration_base_sha = record
        .integration_base_commit_sha
        .as_deref()
        .ok_or_else(|| {
            "cannot attest distributor integration without its frozen base SHA".to_string()
        })?;
    let evidence_sha = record.integration_commit_sha.as_deref().ok_or_else(|| {
        "cannot attest distributor integration without its verified evidence SHA".to_string()
    })?;
    let observed_at = Utc::now();
    let attestation = IntegrationAttestation::new(
        IntegrationMethod::DistributorCherryPick,
        PrValidationCommitSha::new(record.effective_source_commit_sha())?,
        Some(PrValidationCommitSha::new(integration_base_sha)?),
        PrValidationCommitSha::new(evidence_sha)?,
        record.pull_request_number,
        None,
        observed_at,
        observed_at,
    )?;
    const MAX_ATTESTATION_CAS_ATTEMPTS: usize = 4;
    for attempt in 1..=MAX_ATTESTATION_CAS_ATTEMPTS {
        let next =
            match current.transition(PrValidationEvent::IntegrationAttested(attestation.clone())) {
                Ok(next) => next,
                Err(PrValidationTransitionRejection::IntegrationAuthorityConflict { .. }) => {
                    let failed = current
                        .transition(PrValidationEvent::Fail(
                            PrValidationTerminalReason::IntegrationAuthorityConflict,
                        ))
                        .map_err(transition_error)?;
                    super::pr_validation_store::persist_pr_validation_record(
                        planning_authority,
                        runtime,
                        workspace_dir,
                        pool_root,
                        Some(&current),
                        &failed,
                    )?;
                    return Err(
                        "distributor integration conflicts with persisted validation authority"
                            .to_string(),
                    );
                }
                Err(error) => {
                    let resolved = planning_authority
                        .resolve_runtime_pr_validation_successor_key(workspace_dir, &original_key)
                        .map_err(|error| error.to_string())?;
                    if resolved != key && attempt < MAX_ATTESTATION_CAS_ATTEMPTS {
                        key = resolved;
                        current = super::pr_validation_store::recover_pr_validation_record_mirror(
                            planning_authority,
                            runtime,
                            workspace_dir,
                            pool_root,
                            &key,
                        )?
                        .ok_or_else(|| "validation recovery successor disappeared".to_owned())?;
                        continue;
                    }
                    return Err(transition_error(error));
                }
            };
        let next = settle_post_merge_gate(runtime, workspace_dir, &current, next);
        if next == current {
            return Ok(());
        }
        run_before_distributor_attestation_persist_hook();
        let persistence_error = match super::pr_validation_store::persist_pr_validation_record(
            planning_authority,
            runtime,
            workspace_dir,
            pool_root,
            Some(&current),
            &next,
        ) {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        key = planning_authority
            .resolve_runtime_pr_validation_successor_key(workspace_dir, &original_key)
            .map_err(|error| error.to_string())?;
        let latest = super::pr_validation_store::recover_pr_validation_record_mirror(
            planning_authority,
            runtime,
            workspace_dir,
            pool_root,
            &key,
        )?
        .ok_or_else(|| {
            format!(
                "PR validation record `{}` disappeared during integration attestation",
                key.as_str()
            )
        })?;
        if latest == next {
            return Ok(());
        }
        if latest == current {
            return Err(persistence_error);
        }
        if attempt == MAX_ATTESTATION_CAS_ATTEMPTS {
            return Err(format!(
                "PR validation record `{}` kept changing during integration attestation after {MAX_ATTESTATION_CAS_ATTEMPTS} attempts: {persistence_error}",
                key.as_str()
            ));
        }
        current = latest;
    }
    unreachable!("bounded distributor attestation loop always returns")
}

pub(super) fn transition_pr_validation_remediation_with_ports(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    pool_root: &std::path::Path,
    task_id: &str,
    complete: bool,
) -> Result<bool, String> {
    let Some(current) = planning_authority
        .load_runtime_pr_validation_record_for_remediation(workspace_dir, task_id)
        .map_err(|error| error.to_string())?
    else {
        return Ok(false);
    };
    let correlation = current
        .remediation_for_task(task_id)
        .cloned()
        .expect("persistence lookup returned the matching remediation");
    let next = match (current.phase(), complete) {
        (PrValidationPhase::RemediationQueued, false) => current
            .transition(PrValidationEvent::RemediationStarted {
                finding_key: correlation.finding_key().clone(),
            })
            .map_err(transition_error)?,
        (PrValidationPhase::RemediationQueued, true) => current
            .transition(PrValidationEvent::RemediationStarted {
                finding_key: correlation.finding_key().clone(),
            })
            .and_then(|record| {
                record.transition(PrValidationEvent::RemediationCompleted {
                    finding_key: correlation.finding_key().clone(),
                })
            })
            .map_err(transition_error)?,
        (PrValidationPhase::RemediationRunning, true) => current
            .transition(PrValidationEvent::RemediationCompleted {
                finding_key: correlation.finding_key().clone(),
            })
            .map_err(transition_error)?,
        (PrValidationPhase::RemediationRunning, false) => return Ok(false),
        _ => return Ok(false),
    };
    super::pr_validation_store::persist_pr_validation_record(
        planning_authority,
        runtime,
        workspace_dir,
        pool_root,
        Some(&current),
        &next,
    )?;
    Ok(true)
}

impl ParallelModeService {
    /// Executes one poll/trigger delivery. Waiting is represented by returning `Waiting`; this
    /// service never acquires a pool mutation lock, worktree, or slot lease between deliveries.
    #[cfg(any(test, feature = "test-support"))]
    pub fn poll_pr_validation_into_normal_queue(
        &self,
        observation: &dyn GithubPrValidationPort,
        queue: &PlanningQueueUseCases,
        request: PrValidationPollRequest,
    ) -> Result<PrValidationPollResult, String> {
        let workspace_dir = request.workspace_dir.clone();
        let remediation = PlanningQueuePrValidationRemediationPort::new(queue, &workspace_dir);
        self.poll_pr_validation(observation, &remediation, request)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn transition_pr_validation_remediation_started(
        &self,
        workspace_dir: &str,
        pool_root: &std::path::Path,
        task_id: &str,
    ) -> Result<bool, String> {
        self.transition_pr_validation_remediation(workspace_dir, pool_root, task_id, false)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn transition_pr_validation_remediation_completed(
        &self,
        workspace_dir: &str,
        pool_root: &std::path::Path,
        task_id: &str,
    ) -> Result<bool, String> {
        self.transition_pr_validation_remediation(workspace_dir, pool_root, task_id, true)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn transition_pr_validation_remediation(
        &self,
        workspace_dir: &str,
        pool_root: &std::path::Path,
        task_id: &str,
        complete: bool,
    ) -> Result<bool, String> {
        transition_pr_validation_remediation_with_ports(
            self.planning_authority.as_ref(),
            self.parallel_runtime.as_ref(),
            workspace_dir,
            pool_root,
            task_id,
            complete,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn poll_pr_validation(
        &self,
        observation: &dyn GithubPrValidationPort,
        remediation: &dyn PrValidationRemediationPort,
        request: PrValidationPollRequest,
    ) -> Result<PrValidationPollResult, String> {
        self.poll_pr_validation_with_mode(
            observation,
            remediation,
            request,
            PrValidationSchedulerMode::Remediate,
            &|| Ok(()),
        )
        .map(|execution| execution.result)
        .map_err(|failure| failure.message)
    }

    /// `fence` must prove the caller still owns the poll lease. It runs before every
    /// remediation admission and record write, after the provider observation returned.
    pub(crate) fn poll_pr_validation_into_normal_queue_for_scheduler(
        &self,
        queue: &PlanningQueueUseCases,
        request: PrValidationPollRequest,
        mode: PrValidationSchedulerMode,
        fence: &dyn Fn() -> Result<(), PrValidationPollFailure>,
    ) -> Result<PrValidationPollExecution, PrValidationPollFailure> {
        let observation = self.pr_validation_observation.as_ref().ok_or_else(|| {
            PrValidationPollFailure::from("PR validation observation is unavailable".to_string())
        })?;
        let workspace_dir = request.workspace_dir.clone();
        let remediation = PlanningQueuePrValidationRemediationPort::new(queue, &workspace_dir);
        self.poll_pr_validation_with_mode(observation.as_ref(), &remediation, request, mode, fence)
    }

    fn poll_pr_validation_with_mode(
        &self,
        observation: &dyn GithubPrValidationPort,
        remediation: &dyn PrValidationRemediationPort,
        request: PrValidationPollRequest,
        mode: PrValidationSchedulerMode,
        fence: &dyn Fn() -> Result<(), PrValidationPollFailure>,
    ) -> Result<PrValidationPollExecution, PrValidationPollFailure> {
        let current = self
            .recover_pr_validation_record(
                &request.workspace_dir,
                &request.pool_root,
                &request.record_key,
            )?
            .ok_or_else(|| {
                format!(
                    "PR validation record `{}` is not registered",
                    request.record_key.as_str()
                )
            })?;
        if request.delivery_revision <= current.observation_revision() {
            return Ok(poll_execution(
                PrValidationPollResult::StaleDeliveryIgnored,
                GithubValidationProviderMetadata::default(),
            ));
        }
        let persist = |next: &PrValidationRecord| -> Result<(), PrValidationPollFailure> {
            fence()?;
            self.persist_pr_validation_record(
                &request.workspace_dir,
                &request.pool_root,
                Some(&current),
                next,
            )?;
            Ok(())
        };
        let was_settled = current.phase() == PrValidationPhase::Settled;
        match current.phase() {
            PrValidationPhase::Blocked => {
                return Ok(poll_execution(
                    PrValidationPollResult::Blocked,
                    GithubValidationProviderMetadata::default(),
                ));
            }
            PrValidationPhase::Failed => {
                return Ok(poll_execution(
                    PrValidationPollResult::Failed,
                    GithubValidationProviderMetadata::default(),
                ));
            }
            _ => {}
        }

        let mut next = current.clone();
        if next.target_shas() != &request.target_shas {
            next = next
                .transition(PrValidationEvent::TargetShaChanged(
                    request.target_shas.clone(),
                ))
                .map_err(transition_error)?;
        }
        if next.phase() == PrValidationPhase::Registered {
            next = next
                .transition(PrValidationEvent::BeginPreMergeObservation)
                .map_err(transition_error)?;
        }

        let target = GithubPullRequestTarget::new(
            next.target().repository(),
            next.target().pull_request_number(),
        );
        let target_sha = GithubCommitSha::new(next.target_shas().source_sha().as_str());
        let observation_request = GithubPrValidationObservationRequest::new(
            target.clone(),
            target_sha.clone(),
            next.observation_cursor().map(
                crate::application::port::outbound::github_pr_validation_port::GithubValidationCursor::new,
            ),
        )
        .with_evidence_sha(
            next.evidence_sha()
                .map(|sha| GithubCommitSha::new(sha.as_str())),
        );
        let snapshot = match observation.load_validation_snapshot(&observation_request) {
            Ok(snapshot) => snapshot,
            Err(error) if error.class == GithubPrValidationErrorClass::IdentityFailed => {
                let provider_metadata = error.provider_metadata.clone();
                next = next
                    .transition(PrValidationEvent::Fail(
                        PrValidationTerminalReason::IdentityViolation,
                    ))
                    .map_err(transition_error)?;
                persist(&next)?;
                return Ok(poll_execution(
                    PrValidationPollResult::Failed,
                    provider_metadata,
                ));
            }
            Err(error) => return Err(PrValidationPollFailure::from_provider(error)),
        };
        let provider_metadata = snapshot.provider_metadata.clone();
        if validate_snapshot_identity(&snapshot, &target, &target_sha, next.evidence_sha()).is_err()
        {
            next = next
                .transition(PrValidationEvent::Fail(
                    PrValidationTerminalReason::IdentityViolation,
                ))
                .map_err(transition_error)?;
            persist(&next)?;
            return Ok(poll_execution(
                PrValidationPollResult::Failed,
                provider_metadata,
            ));
        }
        // 닫힌 PR은 다시 열려 통합될 수 있다. 여기서 끝내면 나중의 통합 증거를 받을 수 없다.
        // 대신 느린 간격으로만 확인해서 다른 PR의 확인을 늦추지 않는다.
        if snapshot.merge_state == GithubPrMergeState::Closed && next.evidence_sha().is_none() {
            return Ok(PrValidationPollExecution {
                result: PrValidationPollResult::Waiting,
                evidence_is_final: true,
                provider_metadata,
            });
        }

        let was_post_merge = next.phase() == PrValidationPhase::PostMergeObservation;
        if snapshot.merge_state == GithubPrMergeState::Merged {
            let merge_sha = snapshot
                .merge_sha
                .as_ref()
                .ok_or_else(|| "merged PR snapshot omitted its merge SHA".to_string())?;
            let observed_at = Utc::now();
            let attestation = IntegrationAttestation::new(
                IntegrationMethod::GithubRebaseMerge,
                next.target_shas().source_sha().clone(),
                Some(next.target_shas().base_sha().clone()),
                commit_sha(merge_sha)?,
                Some(next.target().pull_request_number()),
                Some(commit_sha(merge_sha)?),
                observed_at,
                observed_at,
            )?;
            next = match next.transition(PrValidationEvent::IntegrationAttested(attestation)) {
                Ok(next) => next,
                Err(PrValidationTransitionRejection::IntegrationAuthorityConflict { .. }) => {
                    let failed = next
                        .transition(PrValidationEvent::Fail(
                            PrValidationTerminalReason::IntegrationAuthorityConflict,
                        ))
                        .map_err(transition_error)?;
                    persist(&failed)?;
                    return Ok(poll_execution(
                        PrValidationPollResult::Failed,
                        provider_metadata,
                    ));
                }
                Err(error) => return Err(transition_error(error).into()),
            };
            next = settle_post_merge_gate(
                self.parallel_runtime.as_ref(),
                &request.workspace_dir,
                &current,
                next,
            );
        }
        let starting_post_merge =
            !was_post_merge && next.phase() == PrValidationPhase::PostMergeObservation;

        let fingerprint = snapshot_fingerprint(&snapshot);
        let contract_decision =
            snapshot.evaluate_post_merge_contract(next.post_merge_validation_contract());
        let required_workflow_containers_caught_up = if next
            .post_merge_validation_contract()
            .required_check_contexts()
            .is_empty()
        {
            observed_workflows_succeeded(&snapshot)?
        } else {
            required_workflow_containers_caught_up(&snapshot, &contract_decision)?
        };
        let prior_fingerprint = next.evidence_fingerprint().map(str::to_string);
        let had_post_merge_checkpoint = next.has_post_merge_checkpoint();
        let mut requested_remediation = None;

        if matches!(
            next.phase(),
            PrValidationPhase::PreMergeObservation
                | PrValidationPhase::PostMergeObservation
                | PrValidationPhase::Settled
        ) {
            let self_login = self.configured_pr_validation_github_login(&request.workspace_dir);
            let finding_policy = ActionableFindingPolicy::new(self_login.as_deref());
            for finding in actionable_findings(&snapshot, &contract_decision, &finding_policy)? {
                if !next.finding_keys().contains(finding.key()) {
                    let finding_event = if next.phase() == PrValidationPhase::Settled {
                        PrValidationEvent::LateFindingObserved(finding.clone())
                    } else {
                        PrValidationEvent::FindingObserved(finding.clone())
                    };
                    next = next.transition(finding_event).map_err(transition_error)?;
                }
                if next.remediation_for(finding.key()).is_some() {
                    continue;
                }
                let idempotency_key = remediation_key(next.key(), &finding);
                if !mode.admits_remediation() {
                    continue;
                }
                fence()?;
                let remediation_task_key =
                    remediation.request_remediation(&PrValidationRemediationRequest {
                        idempotency_key: idempotency_key.clone(),
                        validation_record_key: next.key().clone(),
                        target: next.target().clone(),
                        target_sha: finding.target_sha().clone(),
                        finding_key: finding.key().clone(),
                        summary: finding.summary().to_string(),
                    });
                match remediation_task_key {
                    Ok(remediation_task_key) => {
                        next = next
                            .transition(PrValidationEvent::RemediationQueued(
                                PrValidationRemediationCorrelation::new(
                                    finding.key().clone(),
                                    remediation_task_key,
                                ),
                            ))
                            .map_err(transition_error)?;
                        requested_remediation = Some(idempotency_key);
                    }
                    Err(error) => {
                        return Err(PrValidationPollFailure::admission(format!(
                            "PR validation remediation admission will retry: {error}"
                        )));
                    }
                }
                break;
            }
        }

        let checkpoint_cursor = snapshot.next_cursor.as_ref().or_else(|| {
            (!starting_post_merge)
                .then_some(observation_request.cursor.as_ref())
                .flatten()
        });
        next = next
            .transition(PrValidationEvent::ObservationProjected(
                observation_projection(&snapshot, &contract_decision)?,
            ))
            .map_err(transition_error)?;
        next = next
            .transition(PrValidationEvent::ObservationCheckpointed {
                delivery_revision: request.delivery_revision,
                cursor: checkpoint_cursor.map(|cursor| cursor.as_str().to_string()),
                evidence_fingerprint: fingerprint.clone(),
            })
            .map_err(transition_error)?;

        let settlement_evidence_sha = next.evidence_sha().cloned();
        let successful_settlement_evidence = settlement_evidence_sha.as_ref().is_some_and(|sha| {
            snapshot.is_successfully_complete(
                next.post_merge_validation_contract(),
                &GithubCommitSha::new(sha.as_str()),
            ) && required_workflow_containers_caught_up
        });
        let can_finalize_contract = requested_remediation.is_none()
            && !starting_post_merge
            && had_post_merge_checkpoint
            && prior_fingerprint.as_deref() == Some(fingerprint.as_str())
            && next.phase() == PrValidationPhase::PostMergeObservation;
        let missing_context_is_final = !contract_decision.has_missing_required()
            || (!snapshot.workflow_runs.is_empty()
                && snapshot
                    .workflow_runs
                    .iter()
                    .all(|run| run.status.is_terminal()));
        let contract_blocked = can_finalize_contract
            && (contract_decision.has_explicit_policy_blocker()
                || (contract_decision.has_missing_required() && missing_context_is_final));
        if contract_blocked {
            next = next
                .transition(PrValidationEvent::Block(
                    PrValidationTerminalReason::PostMergeContractBlocked,
                ))
                .map_err(transition_error)?;
        }
        let can_settle =
            can_finalize_contract && !contract_blocked && successful_settlement_evidence;
        if can_settle {
            let evidence_sha = settlement_evidence_sha
                .as_ref()
                .expect("successful settlement evidence was checked above");
            next = next
                .transition(PrValidationEvent::Settle(completion(
                    &snapshot,
                    evidence_sha,
                    &contract_decision,
                )?))
                .map_err(transition_error)?;
        }

        if next != current {
            persist(&next)?;
        }

        if let Some(idempotency_key) = requested_remediation {
            Ok(poll_execution(
                PrValidationPollResult::RemediationRequested { idempotency_key },
                provider_metadata,
            ))
        } else if contract_blocked {
            Ok(poll_execution(
                PrValidationPollResult::Blocked,
                provider_metadata,
            ))
        } else if can_settle || (was_settled && next.phase() == PrValidationPhase::Settled) {
            Ok(poll_execution(
                PrValidationPollResult::Settled,
                provider_metadata,
            ))
        } else {
            Ok(PrValidationPollExecution {
                result: PrValidationPollResult::Waiting,
                evidence_is_final: can_finalize_contract
                    && snapshot
                        .check_runs
                        .iter()
                        .all(|run| run.status.is_terminal())
                    && snapshot
                        .workflow_runs
                        .iter()
                        .all(|run| run.status.is_terminal()),
                provider_metadata,
            })
        }
    }

    fn configured_pr_validation_github_login(&self, workspace_dir: &str) -> Option<String> {
        let repo_root = self.parallel_runtime.detect_git_repo_root(workspace_dir)?;
        self.parallel_runtime
            .run_command(
                "git",
                &[
                    "-C",
                    repo_root.as_str(),
                    "config",
                    "--local",
                    "--get",
                    "akra.githubLogin",
                ],
                None,
            )
            .map(|login| login.trim().to_string())
            .filter(|login| !login.is_empty())
    }
}

fn validate_snapshot_identity(
    snapshot: &GithubPrValidationSnapshot,
    target: &GithubPullRequestTarget,
    target_sha: &GithubCommitSha,
    attested_evidence_sha: Option<&PrValidationCommitSha>,
) -> Result<(), String> {
    if &snapshot.target != target || &snapshot.target_sha != target_sha {
        return Err(
            "trusted PR validation snapshot did not match the requested target revision"
                .to_string(),
        );
    }
    let attested_evidence_sha = attested_evidence_sha.map(|sha| GithubCommitSha::new(sha.as_str()));
    let expected_evidence_sha = match snapshot.merge_state {
        GithubPrMergeState::Merged => {
            let merge_sha = snapshot
                .merge_sha
                .as_ref()
                .ok_or_else(|| "merged PR snapshot omitted its merge SHA".to_string())?;
            if attested_evidence_sha
                .as_ref()
                .is_some_and(|attested| attested != merge_sha)
            {
                return Err(
                    "GitHub merge SHA conflicts with attested integration evidence".to_string(),
                );
            }
            merge_sha
        }
        GithubPrMergeState::Open | GithubPrMergeState::Closed => {
            attested_evidence_sha.as_ref().unwrap_or(target_sha)
        }
        GithubPrMergeState::Unknown(_) => {
            return Err("trusted PR validation snapshot had an unknown merge state".to_string());
        }
    };
    if &snapshot.evidence_sha != expected_evidence_sha
        || snapshot
            .check_runs
            .iter()
            .any(|run| &run.target_sha != expected_evidence_sha)
        || snapshot
            .workflow_runs
            .iter()
            .any(|run| &run.target_sha != expected_evidence_sha)
    {
        return Err(
            "trusted PR validation snapshot contained evidence for another revision".to_string(),
        );
    }
    Ok(())
}

fn actionable_findings(
    snapshot: &GithubPrValidationSnapshot,
    contract_decision: &GithubPostMergeValidationDecision,
    policy: &ActionableFindingPolicy,
) -> Result<Vec<PrValidationFinding>, String> {
    let target_sha = commit_sha(&snapshot.target_sha)?;
    let mut findings = Vec::new();
    let reviews_complete = snapshot
        .sources
        .iter()
        .any(|source| source.source == GithubValidationSource::Reviews && source.is_complete());
    for activity in policy.effective_activities(&snapshot.activities, reviews_complete) {
        let ActionableFindingDecision::Admit(admission) =
            policy.decide(activity, &snapshot.target_sha)
        else {
            continue;
        };
        findings.push(PrValidationFinding::new(
            PrValidationFindingKey::new(
                PrValidationFindingSource::new(admission.source)?,
                activity.id.as_str(),
            )?,
            target_sha.clone(),
            admission.summary,
        )?);
    }
    for evaluation in contract_decision.actionable_failures() {
        // A newer push to the integration branch cancels the older run. That is not a defect.
        let Some(run) = evaluation
            .selected_run
            .as_ref()
            .filter(|run| run.status != GithubValidationRunStatus::Cancelled)
        else {
            continue;
        };
        findings.push(PrValidationFinding::new(
            PrValidationFindingKey::new(
                PrValidationFindingSource::new("check_run")?,
                sanitized_provider_id(run.id.as_str()),
            )?,
            target_sha.clone(),
            format!(
                "required check `{}` ended with {:?}",
                check_context_label(&evaluation.context),
                run.status
            ),
        )?);
    }
    Ok(findings)
}

pub fn remediation_key(
    record_key: &PrValidationRecordKey,
    finding: &PrValidationFinding,
) -> PrValidationRemediationKey {
    remediation_key_for_identity(record_key, finding.target_sha(), finding.key())
}

fn remediation_key_for_identity(
    record_key: &PrValidationRecordKey,
    target_sha: &PrValidationCommitSha,
    finding_key: &PrValidationFindingKey,
) -> PrValidationRemediationKey {
    let mut digest = Sha256::new();
    digest.update(record_key.as_str());
    digest.update([0]);
    digest.update(target_sha.as_str());
    digest.update([0]);
    digest.update(finding_key.source().as_str());
    digest.update([0]);
    digest.update(finding_key.provider_event_id());
    PrValidationRemediationKey::new(format!("pr-remediation-{:x}", digest.finalize()))
        .expect("SHA-256 remediation identity is non-empty")
}

fn snapshot_fingerprint(snapshot: &GithubPrValidationSnapshot) -> String {
    let mut digest = Sha256::new();
    digest.update(snapshot.target_sha.as_str());
    digest.update(snapshot.evidence_sha.as_str());
    digest.update(format!("{:?}", snapshot.merge_state));
    digest.update(
        snapshot
            .merge_sha
            .as_ref()
            .map(GithubCommitSha::as_str)
            .unwrap_or_default(),
    );
    for activity in snapshot.activities.iter().filter(|activity| {
        activity
            .commit_sha
            .as_ref()
            .is_none_or(|sha| sha == &snapshot.target_sha)
    }) {
        digest.update(format!(
            "activity:{:?}:{}:{}:{:?}:{:?}:{:?}:{:?}:{:?}",
            activity.kind,
            activity.id.as_str(),
            activity.observed_at,
            activity.commit_sha.as_ref().map(GithubCommitSha::as_str),
            activity.review_state,
            activity
                .actor
                .as_ref()
                .map(|actor| (actor.login.as_str(), actor.kind)),
            activity.body_marker,
            activity.thread_resolved,
        ));
    }
    for run in &snapshot.check_runs {
        digest.update(format!(
            "check:{}:{}:{:?}:{:?}:{:?}:{:?}:{:?}",
            run.id.as_str(),
            run.name,
            run.app_slug,
            run.check_suite_id.as_ref().map(|id| id.as_str()),
            run.started_at,
            run.completed_at,
            run.status
        ));
    }
    for run in &snapshot.workflow_runs {
        digest.update(format!(
            "workflow:{}:{}:{}:{:?}:{:?}:{:?}:{:?}:{:?}",
            run.id.as_str(),
            run.name,
            run.run_attempt,
            run.check_suite_id.as_ref().map(|id| id.as_str()),
            run.run_started_at,
            run.created_at,
            run.updated_at,
            run.status
        ));
    }
    for source in &snapshot.sources {
        digest.update(format!(
            "source:{:?}:{:?}:{:?}",
            source.source,
            source.status,
            source.next_cursor.as_ref().map(|cursor| cursor.as_str())
        ));
    }
    digest.update(format!(
        "cursor:{:?}",
        snapshot.next_cursor.as_ref().map(|cursor| cursor.as_str())
    ));
    format!("{:x}", digest.finalize())
}

fn completion(
    snapshot: &GithubPrValidationSnapshot,
    evidence_sha: &PrValidationCommitSha,
    contract_decision: &GithubPostMergeValidationDecision,
) -> Result<PrValidationCompletion, String> {
    let providers = snapshot
        .sources
        .iter()
        .map(|source| {
            let provider = PrValidationProviderKey::new(format!("github:{:?}", source.source))?;
            Ok(
                match (
                    source.lifecycle,
                    source.status,
                    source.next_cursor.is_none(),
                ) {
                    (GithubValidationSourceLifecycle::Watchable, _, _) => {
                        PrValidationProviderCompletion::watchable(provider)
                    }
                    (
                        GithubValidationSourceLifecycle::Finite,
                        GithubValidationSourceStatus::Complete,
                        true,
                    ) => PrValidationProviderCompletion::terminal(provider),
                    _ => PrValidationProviderCompletion::pending(provider),
                },
            )
        })
        .collect::<Result<Vec<_>, String>>()?;
    let checks = contract_decision
        .required
        .iter()
        .map(|evaluation| {
            PrValidationRequiredCheck::new(
                PrValidationCheckKind::CheckRun,
                check_context_label(&evaluation.context),
                evaluation.status == GithubExpectedCheckStatus::Succeeded,
            )
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(PrValidationCompletion::new(
        evidence_sha.clone(),
        providers,
        checks,
        PrValidationCatchUpState::NoUnseenRelevantEvents,
    ))
}

fn observation_projection(
    snapshot: &GithubPrValidationSnapshot,
    contract_decision: &GithubPostMergeValidationDecision,
) -> Result<PrValidationObservationProjection, String> {
    let mut required_checks = contract_decision.required.iter().collect::<Vec<_>>();
    // A repository without the gate can report more checks than the projection holds. The checks
    // that did not succeed come first.
    required_checks.sort_by_key(|check| check.status == GithubExpectedCheckStatus::Succeeded);
    required_checks.truncate(PrValidationObservationProjection::MAX_CHECKS);
    let required_checks = required_checks
        .into_iter()
        .map(|evaluation| observed_check(snapshot, evaluation))
        .collect();
    let optional_checks = contract_decision
        .optional
        .iter()
        .map(|evaluation| observed_check(snapshot, evaluation))
        .collect();

    let workflows = select_latest_workflows_by_name(&snapshot.workflow_runs)?
        .into_iter()
        .map(|selection| {
            let workflow = selection.workflow;
            PrValidationObservedWorkflow::selected(
                workflow.name.clone(),
                observed_run_status(&workflow.status),
                workflow.run_attempt,
                workflow.created_at.clone(),
                workflow.run_started_at.clone(),
                workflow.updated_at.clone(),
                selection.basis,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let workflow_history = select_bounded_workflow_history(&snapshot.workflow_runs)?
        .into_iter()
        .map(|selection| {
            let workflow = selection.workflow;
            PrValidationObservedWorkflow::selected(
                workflow.name.clone(),
                observed_run_status(&workflow.status),
                workflow.run_attempt,
                workflow.created_at.clone(),
                workflow.run_started_at.clone(),
                workflow.updated_at.clone(),
                selection.basis,
            )
            .map(|workflow| workflow.with_selection_state(selection.selected))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let providers = snapshot
        .sources
        .iter()
        .map(|source| {
            PrValidationObservedProvider::new(
                format!("github:{}", github_source_label(source.source)),
                match source.lifecycle {
                    GithubValidationSourceLifecycle::Finite => {
                        PrValidationObservedProviderLifecycle::Finite
                    }
                    GithubValidationSourceLifecycle::Watchable => {
                        PrValidationObservedProviderLifecycle::Watchable
                    }
                },
                match source.status {
                    GithubValidationSourceStatus::Complete => {
                        PrValidationObservedProviderStatus::Complete
                    }
                    GithubValidationSourceStatus::Paginated => {
                        PrValidationObservedProviderStatus::Pending
                    }
                    GithubValidationSourceStatus::Unknown => {
                        PrValidationObservedProviderStatus::Failed
                    }
                },
                source.next_cursor.is_none(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    PrValidationObservationProjection::new(required_checks, optional_checks, workflows, providers)?
        .with_workflow_history(workflow_history)
}

/// Without a required gate, a run that has not made its checks yet or that failed before it made
/// one is not success.
fn observed_workflows_succeeded(snapshot: &GithubPrValidationSnapshot) -> Result<bool, String> {
    Ok(select_latest_workflows_by_name(&snapshot.workflow_runs)?
        .iter()
        .all(|selection| {
            matches!(
                selection.workflow.status,
                GithubValidationRunStatus::Succeeded | GithubValidationRunStatus::Skipped
            )
        }))
}

/// Active workflow containers delay provider catch-up only when they replace the container that
/// produced a selected required check. Unrelated workflows on the same SHA remain diagnostic and
/// cannot indefinitely block an otherwise complete validation contract.
fn required_workflow_containers_caught_up(
    snapshot: &GithubPrValidationSnapshot,
    contract_decision: &GithubPostMergeValidationDecision,
) -> Result<bool, String> {
    let selected_workflows = select_latest_workflows_by_name(&snapshot.workflow_runs)?;
    for evaluation in &contract_decision.required {
        let Some(check_run) = evaluation.selected_run.as_ref() else {
            continue;
        };
        let Some(observed_container) = snapshot.diagnostic_workflow_for_check(check_run) else {
            continue;
        };
        let Some(current_container) = selected_workflows
            .iter()
            .find(|selection| selection.workflow.name == observed_container.name)
        else {
            continue;
        };
        if !current_container.workflow.status.is_terminal() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn observed_check(
    snapshot: &GithubPrValidationSnapshot,
    evaluation: &crate::application::port::outbound::github_pr_validation_port::GithubExpectedCheckEvaluation,
) -> PrValidationObservedCheck {
    let workflow = evaluation
        .selected_run
        .as_ref()
        .and_then(|run| snapshot.diagnostic_workflow_for_check(run));
    PrValidationObservedCheck::new(
        evaluation.context.clone(),
        match evaluation.status {
            GithubExpectedCheckStatus::Missing => PrValidationObservedCheckStatus::Missing,
            GithubExpectedCheckStatus::Pending => PrValidationObservedCheckStatus::Pending,
            GithubExpectedCheckStatus::Succeeded => PrValidationObservedCheckStatus::Succeeded,
            GithubExpectedCheckStatus::ActionableFailure => {
                PrValidationObservedCheckStatus::ActionableFailure
            }
            GithubExpectedCheckStatus::PolicyBlocked => {
                PrValidationObservedCheckStatus::PolicyBlocked
            }
        },
        workflow.map(|workflow| workflow.run_attempt),
        evaluation
            .selected_run
            .as_ref()
            .and_then(|run| run.started_at.clone()),
        evaluation
            .selected_run
            .as_ref()
            .and_then(|run| run.completed_at.clone()),
    )
}

fn observed_run_status(status: &GithubValidationRunStatus) -> PrValidationObservedRunStatus {
    match status {
        GithubValidationRunStatus::Queued => PrValidationObservedRunStatus::Queued,
        GithubValidationRunStatus::InProgress => PrValidationObservedRunStatus::InProgress,
        GithubValidationRunStatus::Succeeded => PrValidationObservedRunStatus::Succeeded,
        GithubValidationRunStatus::Failed => PrValidationObservedRunStatus::Failed,
        GithubValidationRunStatus::Cancelled => PrValidationObservedRunStatus::Cancelled,
        GithubValidationRunStatus::Skipped => PrValidationObservedRunStatus::Skipped,
        GithubValidationRunStatus::Unknown(_) => PrValidationObservedRunStatus::Unknown,
    }
}

fn github_source_label(
    source: crate::application::port::outbound::github_pr_validation_port::GithubValidationSource,
) -> &'static str {
    use crate::application::port::outbound::github_pr_validation_port::GithubValidationSource;
    match source {
        GithubValidationSource::PullRequest => "pull_request",
        GithubValidationSource::Reviews => "reviews",
        GithubValidationSource::IssueComments => "issue_comments",
        GithubValidationSource::ReviewThreads => "review_threads",
        GithubValidationSource::CheckRuns => "check_runs",
        GithubValidationSource::WorkflowRuns => "workflow_runs",
    }
}

fn check_context_label(context: &crate::domain::parallel_mode::PrValidationCheckContext) -> String {
    context
        .app_slug()
        .map(|app| format!("{app}/{}", context.context()))
        .unwrap_or_else(|| context.context().to_string())
}

fn sanitized_provider_id(value: &str) -> String {
    const MAX_ID_LEN: usize = 96;
    const DIGEST_LEN: usize = 16;

    let sanitized = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | ':') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    if !sanitized.is_empty() && sanitized == value && sanitized.chars().count() <= MAX_ID_LEN {
        return sanitized;
    }

    let digest = format!("{:x}", Sha256::digest(value.as_bytes()));
    let prefix_len = MAX_ID_LEN - DIGEST_LEN - 1;
    let prefix = sanitized.chars().take(prefix_len).collect::<String>();
    format!("{prefix}-{}", &digest[..DIGEST_LEN])
}

fn commit_sha(sha: &GithubCommitSha) -> Result<PrValidationCommitSha, String> {
    PrValidationCommitSha::new(sha.as_str())
}

fn transition_error(error: impl std::fmt::Debug) -> String {
    format!("PR validation transition rejected: {error:?}")
}
