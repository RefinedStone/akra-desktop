use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

#[cfg(test)]
#[path = "pr_validation_projection_tests.rs"]
mod projection_tests;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrValidationRecordKey(String);

impl PrValidationRecordKey {
    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        non_empty(value, "PR validation record key").map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationTarget {
    repository: String,
    pull_request_number: u64,
}

impl PrValidationTarget {
    pub fn new(repository: impl Into<String>, pull_request_number: u64) -> Result<Self, String> {
        let repository = non_empty(repository, "PR validation repository")?;
        let mut segments = repository.split('/');
        if repository.len() > 200
            || segments.clone().count() != 2
            || segments.any(|segment| {
                segment.is_empty()
                    || !segment.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                    })
            })
        {
            return Err(
                "PR validation repository must be a canonical GitHub owner/name".to_string(),
            );
        }
        if pull_request_number == 0 {
            return Err("PR validation pull request number must be positive".to_string());
        }
        Ok(Self {
            repository,
            pull_request_number,
        })
    }

    pub fn canonical_url(&self) -> String {
        format!(
            "https://github.com/{}/pull/{}",
            self.repository, self.pull_request_number
        )
    }

    pub fn repository(&self) -> &str {
        &self.repository
    }

    pub fn pull_request_number(&self) -> u64 {
        self.pull_request_number
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrValidationCommitSha(String);

impl PrValidationCommitSha {
    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        if value.len() != 40 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(
                "PR validation commit SHA must contain exactly 40 hexadecimal characters"
                    .to_string(),
            );
        }
        Ok(Self(value.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationTargetShaSnapshot {
    source_sha: PrValidationCommitSha,
    base_sha: PrValidationCommitSha,
}

impl PrValidationTargetShaSnapshot {
    pub fn new(source_sha: PrValidationCommitSha, base_sha: PrValidationCommitSha) -> Self {
        Self {
            source_sha,
            base_sha,
        }
    }

    pub fn source_sha(&self) -> &PrValidationCommitSha {
        &self.source_sha
    }

    pub fn base_sha(&self) -> &PrValidationCommitSha {
        &self.base_sha
    }
}

pub const POST_MERGE_VALIDATION_CONTRACT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrValidationCheckContext {
    app_slug: Option<String>,
    context: String,
}

impl PrValidationCheckContext {
    pub fn new(app_slug: Option<String>, context: impl Into<String>) -> Result<Self, String> {
        let app_slug = app_slug
            .map(|value| non_empty(value, "PR validation check app slug"))
            .transpose()?;
        let context = non_empty(context, "PR validation check context")?;
        if app_slug.as_ref().is_some_and(|value| value.len() > 160) || context.len() > 160 {
            return Err(
                "PR validation check context metadata must be at most 160 bytes".to_string(),
            );
        }
        Ok(Self { app_slug, context })
    }

    pub fn app_slug(&self) -> Option<&str> {
        self.app_slug.as_deref()
    }

    pub fn context(&self) -> &str {
        &self.context
    }

    pub fn matches(&self, app_slug: Option<&str>, context: &str) -> bool {
        self.context == context
            && self
                .app_slug
                .as_deref()
                .is_none_or(|expected| Some(expected) == app_slug)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrValidationObservedCheckStatus {
    Missing,
    Pending,
    Succeeded,
    ActionableFailure,
    PolicyBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationObservedCheck {
    context: PrValidationCheckContext,
    status: PrValidationObservedCheckStatus,
    latest_attempt: Option<u64>,
    started_at: Option<String>,
    completed_at: Option<String>,
}

impl PrValidationObservedCheck {
    pub fn new(
        context: PrValidationCheckContext,
        status: PrValidationObservedCheckStatus,
        latest_attempt: Option<u64>,
        started_at: Option<String>,
        completed_at: Option<String>,
    ) -> Self {
        Self {
            context,
            status,
            latest_attempt,
            started_at,
            completed_at,
        }
    }

    pub fn context(&self) -> &PrValidationCheckContext {
        &self.context
    }

    pub fn status(&self) -> PrValidationObservedCheckStatus {
        self.status
    }

    pub fn latest_attempt(&self) -> Option<u64> {
        self.latest_attempt
    }

    pub fn started_at(&self) -> Option<&str> {
        self.started_at.as_deref()
    }

    pub fn completed_at(&self) -> Option<&str> {
        self.completed_at.as_deref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrValidationObservedRunStatus {
    Queued,
    InProgress,
    Succeeded,
    Failed,
    Cancelled,
    Skipped,
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrValidationWorkflowSelectionBasis {
    #[default]
    LegacyUnknown,
    NewestRun,
    LatestAttempt,
    DeterministicTieBreak,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationObservedWorkflow {
    name: String,
    status: PrValidationObservedRunStatus,
    run_attempt: u64,
    #[serde(default)]
    created_at: Option<String>,
    started_at: Option<String>,
    updated_at: Option<String>,
    #[serde(default)]
    selection_basis: PrValidationWorkflowSelectionBasis,
    #[serde(default = "default_selected_workflow")]
    selected: bool,
}

fn default_selected_workflow() -> bool {
    true
}

impl PrValidationObservedWorkflow {
    pub fn new(
        name: impl Into<String>,
        status: PrValidationObservedRunStatus,
        run_attempt: u64,
        started_at: Option<String>,
        updated_at: Option<String>,
    ) -> Result<Self, String> {
        let name = non_empty(name, "PR validation workflow name")?;
        if name.len() > 200 {
            return Err("PR validation workflow name must be at most 200 bytes".to_string());
        }
        if run_attempt == 0 {
            return Err("PR validation workflow attempt must be positive".to_string());
        }
        Ok(Self {
            name,
            status,
            run_attempt,
            created_at: None,
            started_at,
            updated_at,
            selection_basis: PrValidationWorkflowSelectionBasis::LegacyUnknown,
            selected: true,
        })
    }

    pub fn selected(
        name: impl Into<String>,
        status: PrValidationObservedRunStatus,
        run_attempt: u64,
        created_at: Option<String>,
        started_at: Option<String>,
        updated_at: Option<String>,
        selection_basis: PrValidationWorkflowSelectionBasis,
    ) -> Result<Self, String> {
        let mut workflow = Self::new(name, status, run_attempt, started_at, updated_at)?;
        workflow.created_at = created_at;
        workflow.selection_basis = selection_basis;
        Ok(workflow)
    }

    pub fn with_selection_state(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn status(&self) -> PrValidationObservedRunStatus {
        self.status
    }

    pub fn run_attempt(&self) -> u64 {
        self.run_attempt
    }

    pub fn created_at(&self) -> Option<&str> {
        self.created_at.as_deref()
    }

    pub fn started_at(&self) -> Option<&str> {
        self.started_at.as_deref()
    }

    pub fn updated_at(&self) -> Option<&str> {
        self.updated_at.as_deref()
    }

    pub fn selection_basis(&self) -> PrValidationWorkflowSelectionBasis {
        self.selection_basis
    }

    pub fn is_selected(&self) -> bool {
        self.selected
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrValidationObservedProviderLifecycle {
    Finite,
    Watchable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrValidationObservedProviderStatus {
    Pending,
    Complete,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationObservedProvider {
    key: String,
    lifecycle: PrValidationObservedProviderLifecycle,
    status: PrValidationObservedProviderStatus,
    page_complete: bool,
}

impl PrValidationObservedProvider {
    pub fn new(
        key: impl Into<String>,
        lifecycle: PrValidationObservedProviderLifecycle,
        status: PrValidationObservedProviderStatus,
        page_complete: bool,
    ) -> Result<Self, String> {
        let key = non_empty(key, "PR validation provider projection key")?;
        if key.len() > 160 {
            return Err(
                "PR validation provider projection key must be at most 160 bytes".to_string(),
            );
        }
        Ok(Self {
            key,
            lifecycle,
            status,
            page_complete,
        })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn lifecycle(&self) -> PrValidationObservedProviderLifecycle {
        self.lifecycle
    }

    pub fn status(&self) -> PrValidationObservedProviderStatus {
        self.status
    }

    pub fn page_complete(&self) -> bool {
        self.page_complete
    }
}

/// Bounded, provider-neutral evidence retained for operator read models. It intentionally omits
/// raw review/comment bodies, opaque provider IDs, cursors, credentials, and response payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PrValidationObservationProjection {
    required_checks: Vec<PrValidationObservedCheck>,
    optional_checks: Vec<PrValidationObservedCheck>,
    workflows: Vec<PrValidationObservedWorkflow>,
    #[serde(default)]
    workflow_history: Vec<PrValidationObservedWorkflow>,
    providers: Vec<PrValidationObservedProvider>,
}

impl PrValidationObservationProjection {
    pub const MAX_CHECKS: usize = 64;

    pub fn new(
        required_checks: Vec<PrValidationObservedCheck>,
        optional_checks: Vec<PrValidationObservedCheck>,
        workflows: Vec<PrValidationObservedWorkflow>,
        providers: Vec<PrValidationObservedProvider>,
    ) -> Result<Self, String> {
        if required_checks.len() + optional_checks.len() > Self::MAX_CHECKS
            || workflows.len() > 32
            || providers.len() > 16
        {
            return Err(
                "PR validation observation projection exceeded its bounded limits".to_string(),
            );
        }
        for timestamp in required_checks
            .iter()
            .chain(&optional_checks)
            .flat_map(|check| [check.started_at(), check.completed_at()])
            .chain(workflows.iter().flat_map(|workflow| {
                [
                    workflow.created_at(),
                    workflow.started_at(),
                    workflow.updated_at(),
                ]
            }))
            .flatten()
        {
            validate_observation_timestamp(timestamp)?;
        }
        Ok(Self {
            required_checks,
            optional_checks,
            workflow_history: workflows.clone(),
            workflows,
            providers,
        })
    }

    pub fn with_workflow_history(
        mut self,
        workflow_history: Vec<PrValidationObservedWorkflow>,
    ) -> Result<Self, String> {
        if workflow_history.len() > 128 {
            return Err("PR validation workflow history exceeded its bounded limit".to_string());
        }
        for timestamp in workflow_history
            .iter()
            .flat_map(|workflow| {
                [
                    workflow.created_at(),
                    workflow.started_at(),
                    workflow.updated_at(),
                ]
            })
            .flatten()
        {
            validate_observation_timestamp(timestamp)?;
        }
        if self.workflows.iter().any(|selected| {
            !workflow_history.iter().any(|candidate| {
                candidate.is_selected()
                    && candidate.name() == selected.name()
                    && candidate.run_attempt() == selected.run_attempt()
                    && candidate.created_at() == selected.created_at()
                    && candidate.updated_at() == selected.updated_at()
            })
        }) {
            return Err("PR validation workflow history omitted a selected workflow".to_string());
        }
        if workflow_history
            .iter()
            .filter(|candidate| candidate.is_selected())
            .count()
            != self.workflows.len()
        {
            return Err(
                "PR validation workflow history contains an unexpected selected workflow"
                    .to_string(),
            );
        }
        self.workflow_history = workflow_history;
        Ok(self)
    }

    pub fn required_checks(&self) -> &[PrValidationObservedCheck] {
        &self.required_checks
    }

    pub fn optional_checks(&self) -> &[PrValidationObservedCheck] {
        &self.optional_checks
    }

    pub fn workflows(&self) -> &[PrValidationObservedWorkflow] {
        &self.workflows
    }

    pub fn workflow_history(&self) -> &[PrValidationObservedWorkflow] {
        if self.workflow_history.is_empty() {
            &self.workflows
        } else {
            &self.workflow_history
        }
    }

    pub fn providers(&self) -> &[PrValidationObservedProvider] {
        &self.providers
    }
}

fn validate_observation_timestamp(value: &str) -> Result<(), String> {
    if value.len() > 64 || DateTime::parse_from_rfc3339(value).is_err() {
        return Err(
            "PR validation observation timestamps must be bounded RFC3339 values".to_string(),
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationCompletionSource {
    CheckRuns,
}

/// Expected-check snapshot captured when a validation record is registered and settled when its
/// integrated SHA is known. Workflow configuration can evolve without changing the success contract
/// of an already integrated SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostMergeValidationContract {
    version: u32,
    required_check_contexts: Vec<PrValidationCheckContext>,
    optional_check_contexts: Vec<PrValidationCheckContext>,
    completion_source: PrValidationCompletionSource,
    latest_attempt_only: bool,
}

impl PostMergeValidationContract {
    pub fn new(
        version: u32,
        required_check_contexts: Vec<PrValidationCheckContext>,
        optional_check_contexts: Vec<PrValidationCheckContext>,
        completion_source: PrValidationCompletionSource,
        latest_attempt_only: bool,
    ) -> Result<Self, String> {
        if version == 0 {
            return Err("post-merge validation contract version must be positive".to_string());
        }
        if required_check_contexts.is_empty() {
            return Err(
                "post-merge validation contract must contain a required check context".to_string(),
            );
        }
        let required = required_check_contexts
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let optional = optional_check_contexts
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        if required.len() != required_check_contexts.len()
            || optional.len() != optional_check_contexts.len()
            || !required.is_disjoint(&optional)
        {
            return Err(
                "post-merge validation contract contexts must be unique and disjoint".to_string(),
            );
        }
        Ok(Self {
            version,
            required_check_contexts,
            optional_check_contexts,
            completion_source,
            latest_attempt_only,
        })
    }

    pub const POST_MERGE_GATE: &'static str = "Post-Merge Gate";

    pub fn production_v1() -> Self {
        let github_actions = |context: &str| {
            PrValidationCheckContext::new(Some("github-actions".to_string()), context)
                .expect("built-in GitHub Actions context is valid")
        };
        Self::new(
            POST_MERGE_VALIDATION_CONTRACT_VERSION,
            vec![github_actions(Self::POST_MERGE_GATE)],
            [
                "CI Scope",
                "Rust Tests",
                "Rust Lint and Architecture",
                "Node and Admin Surfaces",
                "Portable Rust Check (windows-x86_64)",
                "Portable Rust Check (macos-aarch64)",
                "Rust Smoke Check",
                "CI Gate",
            ]
            .into_iter()
            .map(github_actions)
            .collect(),
            PrValidationCompletionSource::CheckRuns,
            true,
        )
        .expect("built-in post-merge validation contract is valid")
    }

    /// Restores the check policy used by records written before the contract field existed. Those
    /// records predate the dedicated Post-Merge Gate, so applying `production_v1` retroactively
    /// would turn otherwise valid CI Gate evidence into a permanent policy blocker.
    pub fn legacy_ci_gate_v1() -> Self {
        let github_actions = |context: &str| {
            PrValidationCheckContext::new(Some("github-actions".to_string()), context)
                .expect("built-in GitHub Actions context is valid")
        };
        Self::new(
            POST_MERGE_VALIDATION_CONTRACT_VERSION,
            vec![github_actions("CI Gate")],
            [
                "Post-Merge Gate",
                "CI Scope",
                "Rust Tests",
                "Rust Lint and Architecture",
                "Node and Admin Surfaces",
                "Portable Rust Check (windows-x86_64)",
                "Portable Rust Check (macos-aarch64)",
                "Rust Smoke Check",
            ]
            .into_iter()
            .map(github_actions)
            .collect(),
            PrValidationCompletionSource::CheckRuns,
            true,
        )
        .expect("built-in legacy post-merge validation contract is valid")
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn required_check_contexts(&self) -> &[PrValidationCheckContext] {
        &self.required_check_contexts
    }

    pub fn optional_check_contexts(&self) -> &[PrValidationCheckContext] {
        &self.optional_check_contexts
    }

    pub fn completion_source(&self) -> PrValidationCompletionSource {
        self.completion_source
    }

    pub fn latest_attempt_only(&self) -> bool {
        self.latest_attempt_only
    }
}

impl Default for PostMergeValidationContract {
    fn default() -> Self {
        Self::production_v1()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntegrationMethod {
    GithubRebaseMerge,
    DistributorCherryPick,
}

impl IntegrationMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::GithubRebaseMerge => "github_rebase_merge",
            Self::DistributorCherryPick => "distributor_cherry_pick",
        }
    }
}

/// Durable proof that one reviewed source revision reached the integration branch.
/// Validation completion remains a separate lifecycle transition bound to `evidence_sha`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationAttestation {
    method: IntegrationMethod,
    source_sha: PrValidationCommitSha,
    base_before_sha: Option<PrValidationCommitSha>,
    evidence_sha: PrValidationCommitSha,
    pull_request_number: Option<u64>,
    github_merge_sha: Option<PrValidationCommitSha>,
    integrated_at: DateTime<Utc>,
    remote_verified_at: DateTime<Utc>,
}

impl IntegrationAttestation {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        method: IntegrationMethod,
        source_sha: PrValidationCommitSha,
        base_before_sha: Option<PrValidationCommitSha>,
        evidence_sha: PrValidationCommitSha,
        pull_request_number: Option<u64>,
        github_merge_sha: Option<PrValidationCommitSha>,
        integrated_at: DateTime<Utc>,
        remote_verified_at: DateTime<Utc>,
    ) -> Result<Self, String> {
        if pull_request_number == Some(0) {
            return Err("integration attestation pull request number must be positive".to_string());
        }
        if remote_verified_at < integrated_at {
            return Err(
                "integration attestation remote verification cannot predate integration"
                    .to_string(),
            );
        }
        match method {
            IntegrationMethod::GithubRebaseMerge
                if github_merge_sha.as_ref() != Some(&evidence_sha) =>
            {
                return Err(
                    "GitHub merge attestation must bind its merge SHA to the evidence SHA"
                        .to_string(),
                );
            }
            IntegrationMethod::DistributorCherryPick if github_merge_sha.is_some() => {
                return Err(
                    "distributor cherry-pick attestation cannot claim a GitHub merge SHA"
                        .to_string(),
                );
            }
            _ => {}
        }
        Ok(Self {
            method,
            source_sha,
            base_before_sha,
            evidence_sha,
            pull_request_number,
            github_merge_sha,
            integrated_at,
            remote_verified_at,
        })
    }

    pub fn method(&self) -> IntegrationMethod {
        self.method
    }

    pub fn source_sha(&self) -> &PrValidationCommitSha {
        &self.source_sha
    }

    pub fn base_before_sha(&self) -> Option<&PrValidationCommitSha> {
        self.base_before_sha.as_ref()
    }

    pub fn evidence_sha(&self) -> &PrValidationCommitSha {
        &self.evidence_sha
    }

    pub fn pull_request_number(&self) -> Option<u64> {
        self.pull_request_number
    }

    pub fn github_merge_sha(&self) -> Option<&PrValidationCommitSha> {
        self.github_merge_sha.as_ref()
    }

    pub fn integrated_at(&self) -> DateTime<Utc> {
        self.integrated_at
    }

    pub fn remote_verified_at(&self) -> DateTime<Utc> {
        self.remote_verified_at
    }

    fn has_same_authority_identity(&self, other: &Self) -> bool {
        self.method == other.method
            && self.source_sha == other.source_sha
            && self.base_before_sha == other.base_before_sha
            && self.evidence_sha == other.evidence_sha
            && self.pull_request_number == other.pull_request_number
            && self.github_merge_sha == other.github_merge_sha
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrValidationFindingSource(String);

impl PrValidationFindingSource {
    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        non_empty(value, "PR validation finding source").map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PrValidationFindingKey {
    source: PrValidationFindingSource,
    provider_event_id: String,
}

impl PrValidationFindingKey {
    pub fn new(
        source: PrValidationFindingSource,
        provider_event_id: impl Into<String>,
    ) -> Result<Self, String> {
        Ok(Self {
            source,
            provider_event_id: non_empty(provider_event_id, "PR validation provider event id")?,
        })
    }

    pub fn source(&self) -> &PrValidationFindingSource {
        &self.source
    }

    pub fn provider_event_id(&self) -> &str {
        &self.provider_event_id
    }
}

// JSON object keys must serialize as strings. Length-prefixing the source keeps the persisted
// identity reversible even when provider IDs contain punctuation.
impl Serialize for PrValidationFindingKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&format!(
            "{}:{}{}",
            self.source.as_str().len(),
            self.source.as_str(),
            self.provider_event_id
        ))
    }
}

impl<'de> Deserialize<'de> for PrValidationFindingKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let encoded = String::deserialize(deserializer)?;
        let (length, identity) = encoded
            .split_once(':')
            .ok_or_else(|| serde::de::Error::custom("invalid PR validation finding key"))?;
        let source_length = length
            .parse::<usize>()
            .map_err(|_| serde::de::Error::custom("invalid PR validation finding source length"))?;
        if source_length > identity.len() || !identity.is_char_boundary(source_length) {
            return Err(serde::de::Error::custom(
                "invalid PR validation finding source boundary",
            ));
        }
        let (source, provider_event_id) = identity.split_at(source_length);
        Self::new(
            PrValidationFindingSource::new(source).map_err(serde::de::Error::custom)?,
            provider_event_id,
        )
        .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationFinding {
    key: PrValidationFindingKey,
    target_sha: PrValidationCommitSha,
    summary: String,
}

impl PrValidationFinding {
    pub fn new(
        key: PrValidationFindingKey,
        target_sha: PrValidationCommitSha,
        summary: impl Into<String>,
    ) -> Result<Self, String> {
        Ok(Self {
            key,
            target_sha,
            summary: non_empty(summary, "PR validation finding summary")?,
        })
    }

    pub fn key(&self) -> &PrValidationFindingKey {
        &self.key
    }

    pub fn target_sha(&self) -> &PrValidationCommitSha {
        &self.target_sha
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationRemediationCorrelation {
    finding_key: PrValidationFindingKey,
    remediation_key: PrValidationRecordKey,
}

impl PrValidationRemediationCorrelation {
    pub fn new(
        finding_key: PrValidationFindingKey,
        remediation_key: PrValidationRecordKey,
    ) -> Self {
        Self {
            finding_key,
            remediation_key,
        }
    }

    pub fn finding_key(&self) -> &PrValidationFindingKey {
        &self.finding_key
    }

    pub fn remediation_key(&self) -> &PrValidationRecordKey {
        &self.remediation_key
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationPhase {
    Registered,
    PreMergeObservation,
    RemediationQueued,
    RemediationRunning,
    PostMergeObservation,
    Settled,
    Blocked,
    Failed,
}

impl PrValidationPhase {
    pub const fn storage_label(self) -> &'static str {
        match self {
            Self::Registered => "Registered",
            Self::PreMergeObservation => "PreMergeObservation",
            Self::RemediationQueued => "RemediationQueued",
            Self::RemediationRunning => "RemediationRunning",
            Self::PostMergeObservation => "PostMergeObservation",
            Self::Settled => "Settled",
            Self::Blocked => "Blocked",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PrValidationCheckKind {
    CheckRun,
    WorkflowRun,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrValidationRequiredCheckKey {
    kind: PrValidationCheckKind,
    name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationRequiredCheck {
    key: PrValidationRequiredCheckKey,
    successful: bool,
}

impl PrValidationRequiredCheck {
    pub fn new(
        kind: PrValidationCheckKind,
        name: impl Into<String>,
        successful: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            key: PrValidationRequiredCheckKey {
                kind,
                name: non_empty(name, "PR validation required check name")?,
            },
            successful,
        })
    }

    pub fn key(&self) -> &PrValidationRequiredCheckKey {
        &self.key
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrValidationProviderKey(String);

impl PrValidationProviderKey {
    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        non_empty(value, "PR validation provider key").map(Self)
    }

    fn is_review_watch_provider(&self) -> bool {
        matches!(
            self.0.as_str(),
            "github:Reviews" | "github:IssueComments" | "github:ReviewThreads"
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum PrValidationProviderCompletionState {
    Pending,
    Watchable,
    Terminal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationProviderCompletion {
    provider: PrValidationProviderKey,
    state: PrValidationProviderCompletionState,
}

impl PrValidationProviderCompletion {
    pub fn pending(provider: PrValidationProviderKey) -> Self {
        Self {
            provider,
            state: PrValidationProviderCompletionState::Pending,
        }
    }

    pub fn watchable(provider: PrValidationProviderKey) -> Self {
        Self {
            provider,
            state: PrValidationProviderCompletionState::Watchable,
        }
    }

    pub fn terminal(provider: PrValidationProviderKey) -> Self {
        Self {
            provider,
            state: PrValidationProviderCompletionState::Terminal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationCatchUpState {
    NotObserved,
    UnseenRelevantEvents,
    NoUnseenRelevantEvents,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationCompletionBlocker {
    ProviderNotTerminal(PrValidationProviderKey),
    RequiredCheckNotSuccessful(PrValidationRequiredCheckKey),
    FinalCatchUpNotObserved,
    FinalCatchUpHasUnseenRelevantEvents,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationCompletion {
    target_sha: PrValidationCommitSha,
    providers: Vec<PrValidationProviderCompletion>,
    required_checks: Vec<PrValidationRequiredCheck>,
    catch_up: PrValidationCatchUpState,
}

impl PrValidationCompletion {
    pub fn new(
        target_sha: PrValidationCommitSha,
        providers: Vec<PrValidationProviderCompletion>,
        required_checks: Vec<PrValidationRequiredCheck>,
        catch_up: PrValidationCatchUpState,
    ) -> Self {
        Self {
            target_sha,
            providers,
            required_checks,
            catch_up,
        }
    }

    pub fn blockers(&self) -> Vec<PrValidationCompletionBlocker> {
        let mut blockers = Vec::new();
        for provider in &self.providers {
            match provider.state {
                PrValidationProviderCompletionState::Pending => blockers.push(
                    PrValidationCompletionBlocker::ProviderNotTerminal(provider.provider.clone()),
                ),
                PrValidationProviderCompletionState::Watchable
                | PrValidationProviderCompletionState::Terminal => {}
            }
        }
        blockers.extend(
            self.required_checks
                .iter()
                .filter(|check| !check.successful)
                .map(|check| {
                    PrValidationCompletionBlocker::RequiredCheckNotSuccessful(check.key.clone())
                }),
        );
        match self.catch_up {
            PrValidationCatchUpState::NotObserved => {
                blockers.push(PrValidationCompletionBlocker::FinalCatchUpNotObserved)
            }
            PrValidationCatchUpState::UnseenRelevantEvents => {
                blockers.push(PrValidationCompletionBlocker::FinalCatchUpHasUnseenRelevantEvents)
            }
            PrValidationCatchUpState::NoUnseenRelevantEvents => {}
        }
        blockers
    }

    pub fn is_complete(&self) -> bool {
        self.blockers().is_empty()
    }

    pub fn has_watchable_providers(&self) -> bool {
        self.providers
            .iter()
            .any(|provider| provider.state == PrValidationProviderCompletionState::Watchable)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationTerminalReason {
    AllConfiguredSourcesComplete,
    PullRequestClosedWithoutMerge,
    IntegrationEvidenceMissing,
    IntegrationAuthorityConflict,
    PostMergeContractBlocked,
    IdentityViolation,
    ObservationFailed,
    RemediationAdmissionFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationRecoveryAction {
    None,
    PollAgain,
    RunCorrelatedRemediation,
    CompleteCorrelatedRemediation,
    ReopenOrReplacePullRequest,
    RestoreIntegrationEvidence,
    RestoreValidationContract,
    RerunWithFreshRecord,
    RestoreQueueAndRerun,
}

impl PrValidationRecoveryAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::PollAgain => "poll validation again after provider activity",
            Self::RunCorrelatedRemediation => "run the remediation correlated to the finding",
            Self::CompleteCorrelatedRemediation => "complete the correlated remediation task",
            Self::ReopenOrReplacePullRequest => {
                "reopen the pull request or register validation for its replacement"
            }
            Self::RestoreIntegrationEvidence => {
                "restore trusted integration evidence and rerun validation"
            }
            Self::RestoreValidationContract => {
                "restore the required post-merge check contract and rerun validation"
            }
            Self::RerunWithFreshRecord => {
                "rerun validation to create a fresh Akra validation record"
            }
            Self::RestoreQueueAndRerun => {
                "restore the planning queue and rerun validation with a fresh Akra record"
            }
        }
    }
}

impl PrValidationTerminalReason {
    pub fn label(&self) -> &'static str {
        match self {
            Self::AllConfiguredSourcesComplete => "all configured validation sources completed",
            Self::PullRequestClosedWithoutMerge => "pull request closed without merge",
            Self::IntegrationEvidenceMissing => "integration evidence is missing",
            Self::IntegrationAuthorityConflict => {
                "integration authority conflicts with trusted evidence"
            }
            Self::PostMergeContractBlocked => {
                "required post-merge check context is missing, skipped, or unknown"
            }
            Self::IdentityViolation => "trusted validation identity did not match the record",
            Self::ObservationFailed => "trusted validation observation failed",
            Self::RemediationAdmissionFailed => "validation remediation admission failed",
        }
    }

    pub fn recovery_action(&self) -> PrValidationRecoveryAction {
        match self {
            Self::AllConfiguredSourcesComplete => PrValidationRecoveryAction::None,
            Self::PullRequestClosedWithoutMerge => {
                PrValidationRecoveryAction::ReopenOrReplacePullRequest
            }
            Self::IntegrationEvidenceMissing => {
                PrValidationRecoveryAction::RestoreIntegrationEvidence
            }
            Self::IntegrationAuthorityConflict => PrValidationRecoveryAction::RerunWithFreshRecord,
            Self::PostMergeContractBlocked => PrValidationRecoveryAction::RestoreValidationContract,
            Self::IdentityViolation => PrValidationRecoveryAction::RerunWithFreshRecord,
            Self::ObservationFailed => PrValidationRecoveryAction::RerunWithFreshRecord,
            Self::RemediationAdmissionFailed => PrValidationRecoveryAction::RestoreQueueAndRerun,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationEvent {
    BeginPreMergeObservation,
    FindingObserved(PrValidationFinding),
    LateFindingObserved(PrValidationFinding),
    RemediationQueued(PrValidationRemediationCorrelation),
    RemediationStarted {
        finding_key: PrValidationFindingKey,
    },
    RemediationCompleted {
        finding_key: PrValidationFindingKey,
    },
    TargetShaChanged(PrValidationTargetShaSnapshot),
    IntegrationAttested(IntegrationAttestation),
    MergeObserved(PrValidationCommitSha),
    BeginPostMergeObservation,
    ObservationProjected(PrValidationObservationProjection),
    ObservationCheckpointed {
        delivery_revision: u64,
        cursor: Option<String>,
        evidence_fingerprint: String,
    },
    Settle(PrValidationCompletion),
    Block(PrValidationTerminalReason),
    Fail(PrValidationTerminalReason),
}

impl PrValidationEvent {
    fn label(&self) -> &'static str {
        match self {
            Self::BeginPreMergeObservation => "begin_pre_merge_observation",
            Self::FindingObserved(_) => "finding_observed",
            Self::LateFindingObserved(_) => "late_finding_observed",
            Self::RemediationQueued(_) => "remediation_queued",
            Self::RemediationStarted { .. } => "remediation_started",
            Self::RemediationCompleted { .. } => "remediation_completed",
            Self::TargetShaChanged(_) => "target_sha_changed",
            Self::IntegrationAttested(_) => "integration_attested",
            Self::MergeObserved(_) => "merge_observed",
            Self::BeginPostMergeObservation => "begin_post_merge_observation",
            Self::ObservationProjected(_) => "observation_projected",
            Self::ObservationCheckpointed { .. } => "observation_checkpointed",
            Self::Settle(_) => "settle",
            Self::Block(_) => "block",
            Self::Fail(_) => "fail",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrValidationTransitionRejection {
    InvalidTransition {
        phase: PrValidationPhase,
        event: &'static str,
    },
    TargetShaMismatch {
        expected: PrValidationCommitSha,
        observed: PrValidationCommitSha,
    },
    IntegrationSourceShaMismatch {
        expected: PrValidationCommitSha,
        observed: PrValidationCommitSha,
    },
    IntegrationPullRequestMismatch {
        expected: u64,
        observed: u64,
    },
    IntegrationAuthorityConflict {
        expected: Box<IntegrationAttestation>,
        observed: Box<IntegrationAttestation>,
    },
    FindingNotObserved(PrValidationFindingKey),
    RemediationNotQueued(PrValidationFindingKey),
    CompletionIncomplete(Vec<PrValidationCompletionBlocker>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrValidationRecord {
    key: PrValidationRecordKey,
    target: PrValidationTarget,
    target_shas: PrValidationTargetShaSnapshot,
    #[serde(default = "PostMergeValidationContract::legacy_ci_gate_v1")]
    post_merge_validation_contract: PostMergeValidationContract,
    phase: PrValidationPhase,
    findings: BTreeMap<PrValidationFindingKey, PrValidationFinding>,
    remediations: BTreeMap<PrValidationFindingKey, PrValidationRemediationCorrelation>,
    active_remediation: Option<PrValidationFindingKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    integration_attestation: Option<IntegrationAttestation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    merge_sha: Option<PrValidationCommitSha>,
    observation_revision: u64,
    #[serde(default)]
    observation_projection: PrValidationObservationProjection,
    observation_cursor: Option<String>,
    evidence_fingerprint: Option<String>,
    post_merge_checkpoint_revision: Option<u64>,
    completion: Option<PrValidationCompletion>,
    terminal_reason: Option<PrValidationTerminalReason>,
}

impl PrValidationRecord {
    pub fn register(
        key: PrValidationRecordKey,
        target: PrValidationTarget,
        target_shas: PrValidationTargetShaSnapshot,
    ) -> Self {
        Self {
            key,
            target,
            target_shas,
            post_merge_validation_contract: PostMergeValidationContract::production_v1(),
            phase: PrValidationPhase::Registered,
            findings: BTreeMap::new(),
            remediations: BTreeMap::new(),
            active_remediation: None,
            integration_attestation: None,
            merge_sha: None,
            observation_revision: 0,
            observation_projection: PrValidationObservationProjection::default(),
            observation_cursor: None,
            evidence_fingerprint: None,
            post_merge_checkpoint_revision: None,
            completion: None,
            terminal_reason: None,
        }
    }

    /// For an integrated commit whose workflows do not define the built-in gate. Such a check never
    /// arrives, so waiting for it would block or poll the record forever. The observed checks and
    /// workflow runs decide instead. A legacy record keeps its own required check.
    pub fn without_post_merge_gate(mut self) -> Self {
        self.post_merge_validation_contract
            .required_check_contexts
            .retain(|context| context.context() != PostMergeValidationContract::POST_MERGE_GATE);
        self
    }

    /// A new identity starts a fresh observation while retaining the original
    /// contract and already admitted remediation tasks. The terminal record remains immutable.
    /// Pending remediation state is restored from current task facts using the ordinary events.
    pub fn fresh_recovery_successor(
        &self,
        key: PrValidationRecordKey,
    ) -> Result<Self, PrValidationTransitionRejection> {
        if key == self.key
            || !matches!(
                self.phase,
                PrValidationPhase::Blocked | PrValidationPhase::Failed
            )
            || !matches!(
                self.terminal_reason,
                Some(
                    PrValidationTerminalReason::ObservationFailed
                        | PrValidationTerminalReason::RemediationAdmissionFailed
                )
            )
            || (self.evidence_sha().is_some()
                && self.terminal_reason != Some(PrValidationTerminalReason::ObservationFailed))
        {
            return Err(PrValidationTransitionRejection::InvalidTransition {
                phase: self.phase,
                event: "register_recovery_successor",
            });
        }
        let mut successor = Self::register(key, self.target.clone(), self.target_shas.clone());
        successor.post_merge_validation_contract = self.post_merge_validation_contract.clone();
        successor.findings = self.findings.clone();
        successor.remediations = self.remediations.clone();
        successor.integration_attestation = self.integration_attestation.clone();
        successor.merge_sha = self.merge_sha.clone();
        if successor.evidence_sha().is_some() {
            successor.phase = PrValidationPhase::PostMergeObservation;
        }
        Ok(successor)
    }

    pub fn key(&self) -> &PrValidationRecordKey {
        &self.key
    }

    pub fn target(&self) -> &PrValidationTarget {
        &self.target
    }

    pub fn target_shas(&self) -> &PrValidationTargetShaSnapshot {
        &self.target_shas
    }

    pub fn post_merge_validation_contract(&self) -> &PostMergeValidationContract {
        &self.post_merge_validation_contract
    }

    pub fn phase(&self) -> PrValidationPhase {
        self.phase
    }

    pub fn finding_keys(&self) -> Vec<PrValidationFindingKey> {
        self.findings.keys().cloned().collect()
    }

    pub fn finding(&self, finding_key: &PrValidationFindingKey) -> Option<&PrValidationFinding> {
        self.findings.get(finding_key)
    }

    pub fn first_unremediated_finding(&self) -> Option<&PrValidationFinding> {
        self.findings
            .iter()
            .find(|(finding_key, _)| !self.remediations.contains_key(*finding_key))
            .map(|(_, finding)| finding)
    }

    pub fn has_unremediated_findings(&self) -> bool {
        self.first_unremediated_finding().is_some()
    }

    pub fn remediation_for(
        &self,
        finding_key: &PrValidationFindingKey,
    ) -> Option<&PrValidationRemediationCorrelation> {
        self.remediations.get(finding_key)
    }

    pub fn remediation_for_task(
        &self,
        task_id: &str,
    ) -> Option<&PrValidationRemediationCorrelation> {
        self.remediations
            .values()
            .find(|correlation| correlation.remediation_key.as_str() == task_id)
    }

    pub fn merge_sha(&self) -> Option<&PrValidationCommitSha> {
        self.integration_attestation
            .as_ref()
            .and_then(IntegrationAttestation::github_merge_sha)
            .or(self.merge_sha.as_ref())
    }

    pub fn integration_attestation(&self) -> Option<&IntegrationAttestation> {
        self.integration_attestation.as_ref()
    }

    pub fn evidence_sha(&self) -> Option<&PrValidationCommitSha> {
        self.integration_attestation
            .as_ref()
            .map(IntegrationAttestation::evidence_sha)
            .or(self.merge_sha.as_ref())
    }

    pub fn with_migrated_legacy_attestation(
        &self,
        observed_at: DateTime<Utc>,
    ) -> Result<Self, String> {
        let Some(legacy_merge_sha) = self.merge_sha.as_ref() else {
            return Ok(self.clone());
        };
        if let Some(attestation) = self.integration_attestation.as_ref() {
            if attestation.method() != IntegrationMethod::GithubRebaseMerge
                || attestation.evidence_sha() != legacy_merge_sha
            {
                return Err(
                    "legacy merge SHA conflicts with the persisted integration attestation"
                        .to_string(),
                );
            }
            let mut migrated = self.clone();
            migrated.merge_sha = None;
            return Ok(migrated);
        }
        let attestation = IntegrationAttestation::new(
            IntegrationMethod::GithubRebaseMerge,
            self.target_shas.source_sha.clone(),
            Some(self.target_shas.base_sha.clone()),
            legacy_merge_sha.clone(),
            Some(self.target.pull_request_number),
            Some(legacy_merge_sha.clone()),
            observed_at,
            observed_at,
        )?;
        let mut migrated = self.clone();
        migrated.integration_attestation = Some(attestation);
        migrated.merge_sha = None;
        Ok(migrated)
    }

    pub fn observation_revision(&self) -> u64 {
        self.observation_revision
    }

    pub fn observation_projection(&self) -> &PrValidationObservationProjection {
        &self.observation_projection
    }

    /// Returns the durable completion result for a required check when an older settled record
    /// predates the observation projection. `None` means that no per-check evidence survived;
    /// callers must not reinterpret that absence as a failed or missing check.
    pub fn completion_required_check_succeeded(&self, name: &str) -> Option<bool> {
        self.completion.as_ref().and_then(|completion| {
            completion
                .required_checks
                .iter()
                .find(|check| check.key.name == name)
                .map(|check| check.successful)
        })
    }

    pub fn observation_cursor(&self) -> Option<&str> {
        self.observation_cursor.as_deref()
    }

    pub fn evidence_fingerprint(&self) -> Option<&str> {
        self.evidence_fingerprint.as_deref()
    }

    pub fn has_post_merge_checkpoint(&self) -> bool {
        self.post_merge_checkpoint_revision.is_some()
    }

    pub fn review_watch_active(&self) -> bool {
        self.phase == PrValidationPhase::Settled
            && self
                .completion
                .as_ref()
                .is_some_and(PrValidationCompletion::has_watchable_providers)
    }

    /// Additive schema migration for records settled before review provider lifecycle was
    /// represented independently from pagination completion. Only the three GitHub review
    /// families are upgraded; finite CI and pull-request evidence remains terminal.
    pub fn with_migrated_review_watch_completion(mut self) -> Self {
        if self.phase != PrValidationPhase::Settled {
            return self;
        }
        if let Some(completion) = self.completion.as_mut() {
            for provider in &mut completion.providers {
                if provider.provider.is_review_watch_provider()
                    && provider.state == PrValidationProviderCompletionState::Terminal
                {
                    provider.state = PrValidationProviderCompletionState::Watchable;
                }
            }
        }
        self
    }

    pub fn terminal_reason(&self) -> Option<&PrValidationTerminalReason> {
        self.terminal_reason.as_ref()
    }

    pub fn operator_summary(&self) -> PrValidationOperatorSummary {
        let state = match self.phase {
            PrValidationPhase::Settled => PrValidationOperatorState::Terminal,
            PrValidationPhase::Blocked => PrValidationOperatorState::Blocked,
            PrValidationPhase::Failed => PrValidationOperatorState::Failed,
            PrValidationPhase::RemediationQueued | PrValidationPhase::RemediationRunning => {
                PrValidationOperatorState::Remediation
            }
            PrValidationPhase::PreMergeObservation | PrValidationPhase::PostMergeObservation
                if !self.findings.is_empty() =>
            {
                PrValidationOperatorState::Blocking
            }
            PrValidationPhase::Registered
            | PrValidationPhase::PreMergeObservation
            | PrValidationPhase::PostMergeObservation => PrValidationOperatorState::Pending,
        };
        let reason = self.operator_reason(state);
        let recovery = self
            .terminal_reason
            .as_ref()
            .map(PrValidationTerminalReason::recovery_action)
            .unwrap_or_else(|| state.recovery_action());
        let blocker =
            (!matches!(state, PrValidationOperatorState::Terminal)).then(|| reason.clone());
        let correlations = self
            .remediations
            .values()
            .take(4)
            .map(|correlation| PrValidationOperatorCorrelation {
                finding: format!(
                    "{}:{}",
                    correlation.finding_key.source.as_str(),
                    opaque_reference(&correlation.finding_key.provider_event_id)
                ),
                remediation_akra_id: bounded_identifier(correlation.remediation_key.as_str()),
            })
            .collect();
        PrValidationOperatorSummary {
            akra_id: bounded_identifier(self.key.as_str()),
            canonical_pr_url: self.target.canonical_url(),
            pull_request_number: self.target.pull_request_number,
            state,
            phase: self.phase,
            target_short_sha: self.target_shas.source_sha.as_str()[..12].to_string(),
            integration_method: self
                .integration_attestation
                .as_ref()
                .map(IntegrationAttestation::method)
                .or_else(|| {
                    self.merge_sha
                        .as_ref()
                        .map(|_| IntegrationMethod::GithubRebaseMerge)
                }),
            evidence_short_sha: self
                .evidence_sha()
                .map(|evidence_sha| evidence_sha.as_str()[..12].to_string()),
            merge_short_sha: self
                .merge_sha()
                .map(|merge_sha| merge_sha.as_str()[..12].to_string()),
            finding_count: self.findings.len(),
            remediation_count: self.remediations.len(),
            reason,
            blocker,
            recovery,
            recovery_action: recovery.label().to_string(),
            correlations,
            observation_revision: self.observation_revision,
            post_merge_checkpoint_observed: self.post_merge_checkpoint_revision.is_some(),
        }
    }

    fn operator_reason(&self, state: PrValidationOperatorState) -> String {
        if let Some(reason) = self.terminal_reason.as_ref() {
            return reason.label().to_string();
        }
        match state {
            PrValidationOperatorState::Pending => {
                if self.evidence_sha().is_some() {
                    "integration is attested; validation sources are not complete".to_string()
                } else {
                    "validation sources or final catch-up are not complete".to_string()
                }
            }
            PrValidationOperatorState::Blocking => self
                .findings
                .keys()
                .next()
                .map(|key| format!("{} finding requires remediation", key.source.as_str()))
                .unwrap_or_else(|| "validation finding requires remediation".to_string()),
            PrValidationOperatorState::Remediation => self
                .active_remediation
                .as_ref()
                .or_else(|| self.remediations.keys().next())
                .map(|key| format!("{} finding has correlated remediation", key.source.as_str()))
                .unwrap_or_else(|| "correlated remediation is pending".to_string()),
            PrValidationOperatorState::Terminal => {
                "all configured validation sources completed".to_string()
            }
            PrValidationOperatorState::Blocked => "validation is blocked".to_string(),
            PrValidationOperatorState::Failed => "validation failed".to_string(),
        }
    }

    pub fn transition(
        &self,
        event: PrValidationEvent,
    ) -> Result<Self, PrValidationTransitionRejection> {
        let mut next = self.clone();
        if let PrValidationEvent::Settle(completion) = &event {
            let expected = next
                .evidence_sha()
                .unwrap_or_else(|| next.target_shas.source_sha());
            if &completion.target_sha != expected {
                return Err(PrValidationTransitionRejection::TargetShaMismatch {
                    expected: expected.clone(),
                    observed: completion.target_sha.clone(),
                });
            }
        }
        if let PrValidationEvent::FindingObserved(finding)
        | PrValidationEvent::LateFindingObserved(finding) = &event
            && finding.target_sha != *next.target_shas.source_sha()
        {
            return Err(PrValidationTransitionRejection::TargetShaMismatch {
                expected: next.target_shas.source_sha().clone(),
                observed: finding.target_sha.clone(),
            });
        }
        if let PrValidationEvent::IntegrationAttested(attestation) = &event {
            if attestation.source_sha() != next.target_shas.source_sha() {
                return Err(
                    PrValidationTransitionRejection::IntegrationSourceShaMismatch {
                        expected: next.target_shas.source_sha().clone(),
                        observed: attestation.source_sha().clone(),
                    },
                );
            }
            if let Some(observed) = attestation.pull_request_number()
                && observed != next.target.pull_request_number
            {
                return Err(
                    PrValidationTransitionRejection::IntegrationPullRequestMismatch {
                        expected: next.target.pull_request_number,
                        observed,
                    },
                );
            }
            if let Some(expected) = next.integration_attestation.as_ref() {
                if expected.has_same_authority_identity(attestation) {
                    return Ok(next);
                }
                return Err(
                    PrValidationTransitionRejection::IntegrationAuthorityConflict {
                        expected: Box::new(expected.clone()),
                        observed: Box::new(attestation.clone()),
                    },
                );
            }
            if let Some(legacy_merge_sha) = next.merge_sha.as_ref()
                && (attestation.method() != IntegrationMethod::GithubRebaseMerge
                    || attestation.evidence_sha() != legacy_merge_sha)
            {
                let legacy = IntegrationAttestation::new(
                    IntegrationMethod::GithubRebaseMerge,
                    next.target_shas.source_sha.clone(),
                    Some(next.target_shas.base_sha.clone()),
                    legacy_merge_sha.clone(),
                    Some(next.target.pull_request_number),
                    Some(legacy_merge_sha.clone()),
                    attestation.integrated_at(),
                    attestation.remote_verified_at(),
                )
                .expect("legacy GitHub merge identity is structurally valid");
                return Err(
                    PrValidationTransitionRejection::IntegrationAuthorityConflict {
                        expected: Box::new(legacy),
                        observed: Box::new(attestation.clone()),
                    },
                );
            }
        }

        match event {
            PrValidationEvent::BeginPreMergeObservation
                if next.phase == PrValidationPhase::Registered =>
            {
                next.phase = PrValidationPhase::PreMergeObservation;
            }
            PrValidationEvent::FindingObserved(finding)
                if matches!(
                    next.phase,
                    PrValidationPhase::PreMergeObservation
                        | PrValidationPhase::PostMergeObservation
                ) =>
            {
                next.findings.insert(finding.key.clone(), finding);
            }
            PrValidationEvent::LateFindingObserved(finding)
                if next.phase == PrValidationPhase::Settled && next.review_watch_active() =>
            {
                next.findings.insert(finding.key.clone(), finding);
                next.completion = None;
                next.terminal_reason = None;
                next.phase = PrValidationPhase::PostMergeObservation;
            }
            PrValidationEvent::RemediationQueued(correlation)
                if matches!(
                    next.phase,
                    PrValidationPhase::PreMergeObservation
                        | PrValidationPhase::PostMergeObservation
                ) =>
            {
                if !next.findings.contains_key(&correlation.finding_key) {
                    return Err(PrValidationTransitionRejection::FindingNotObserved(
                        correlation.finding_key,
                    ));
                }
                next.remediations
                    .insert(correlation.finding_key.clone(), correlation);
                next.phase = PrValidationPhase::RemediationQueued;
            }
            PrValidationEvent::RemediationStarted { finding_key }
                if next.phase == PrValidationPhase::RemediationQueued =>
            {
                if !next.remediations.contains_key(&finding_key) {
                    return Err(PrValidationTransitionRejection::RemediationNotQueued(
                        finding_key,
                    ));
                }
                next.active_remediation = Some(finding_key);
                next.phase = PrValidationPhase::RemediationRunning;
            }
            PrValidationEvent::RemediationCompleted { finding_key }
                if next.phase == PrValidationPhase::RemediationRunning
                    && next.active_remediation.as_ref() == Some(&finding_key) =>
            {
                next.active_remediation = None;
                next.phase = if next.evidence_sha().is_some() {
                    PrValidationPhase::PostMergeObservation
                } else {
                    PrValidationPhase::PreMergeObservation
                };
            }
            PrValidationEvent::TargetShaChanged(target_shas)
                if !matches!(
                    next.phase,
                    PrValidationPhase::Settled
                        | PrValidationPhase::Blocked
                        | PrValidationPhase::Failed
                ) =>
            {
                next.target_shas = target_shas;
                next.phase = PrValidationPhase::PreMergeObservation;
                next.findings.clear();
                next.remediations.clear();
                next.active_remediation = None;
                next.integration_attestation = None;
                next.merge_sha = None;
                next.observation_cursor = None;
                next.observation_projection = PrValidationObservationProjection::default();
                next.evidence_fingerprint = None;
                next.post_merge_checkpoint_revision = None;
                next.completion = None;
                next.terminal_reason = None;
            }
            PrValidationEvent::IntegrationAttested(attestation)
                if matches!(
                    next.phase,
                    PrValidationPhase::Registered
                        | PrValidationPhase::PreMergeObservation
                        | PrValidationPhase::RemediationQueued
                        | PrValidationPhase::RemediationRunning
                        | PrValidationPhase::PostMergeObservation
                ) =>
            {
                next.integration_attestation = Some(attestation);
                next.merge_sha = None;
                if matches!(
                    next.phase,
                    PrValidationPhase::Registered | PrValidationPhase::PreMergeObservation
                ) {
                    next.phase = PrValidationPhase::PostMergeObservation;
                }
            }
            PrValidationEvent::MergeObserved(merge_sha)
                if next.phase == PrValidationPhase::PreMergeObservation
                    && next.integration_attestation.is_none() =>
            {
                next.merge_sha = Some(merge_sha);
            }
            PrValidationEvent::BeginPostMergeObservation
                if next.phase == PrValidationPhase::PreMergeObservation
                    && next.evidence_sha().is_some() =>
            {
                next.phase = PrValidationPhase::PostMergeObservation;
            }
            PrValidationEvent::ObservationProjected(projection)
                if !matches!(
                    next.phase,
                    PrValidationPhase::Registered
                        | PrValidationPhase::Blocked
                        | PrValidationPhase::Failed
                ) =>
            {
                next.observation_projection = projection;
            }
            PrValidationEvent::ObservationCheckpointed {
                delivery_revision,
                cursor,
                evidence_fingerprint,
            } if !matches!(
                next.phase,
                PrValidationPhase::Blocked | PrValidationPhase::Failed
            ) && delivery_revision > next.observation_revision =>
            {
                next.observation_revision = delivery_revision;
                next.observation_cursor = cursor;
                next.evidence_fingerprint = Some(evidence_fingerprint);
                if next.phase == PrValidationPhase::PostMergeObservation {
                    next.post_merge_checkpoint_revision = Some(delivery_revision);
                }
            }
            PrValidationEvent::Settle(completion)
                if next.phase == PrValidationPhase::PostMergeObservation =>
            {
                let blockers = completion.blockers();
                if !blockers.is_empty() {
                    return Err(PrValidationTransitionRejection::CompletionIncomplete(
                        blockers,
                    ));
                }
                next.completion = Some(completion);
                next.terminal_reason =
                    Some(PrValidationTerminalReason::AllConfiguredSourcesComplete);
                next.phase = PrValidationPhase::Settled;
            }
            PrValidationEvent::Block(reason)
                if !matches!(
                    next.phase,
                    PrValidationPhase::Settled
                        | PrValidationPhase::Blocked
                        | PrValidationPhase::Failed
                ) =>
            {
                next.terminal_reason = Some(reason);
                next.phase = PrValidationPhase::Blocked;
            }
            PrValidationEvent::Fail(reason)
                if !matches!(
                    next.phase,
                    PrValidationPhase::Settled
                        | PrValidationPhase::Blocked
                        | PrValidationPhase::Failed
                ) =>
            {
                next.terminal_reason = Some(reason);
                next.phase = PrValidationPhase::Failed;
            }
            invalid => {
                return Err(PrValidationTransitionRejection::InvalidTransition {
                    phase: next.phase,
                    event: invalid.label(),
                });
            }
        }
        Ok(next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrValidationOperatorState {
    Pending,
    Blocking,
    Remediation,
    Terminal,
    Blocked,
    Failed,
}

impl PrValidationOperatorState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Blocking => "blocking",
            Self::Remediation => "remediation",
            Self::Terminal => "terminal",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
        }
    }

    fn recovery_action(self) -> PrValidationRecoveryAction {
        match self {
            Self::Pending => PrValidationRecoveryAction::PollAgain,
            Self::Blocking => PrValidationRecoveryAction::RunCorrelatedRemediation,
            Self::Remediation => PrValidationRecoveryAction::CompleteCorrelatedRemediation,
            Self::Terminal => PrValidationRecoveryAction::None,
            Self::Blocked => PrValidationRecoveryAction::ReopenOrReplacePullRequest,
            Self::Failed => PrValidationRecoveryAction::RerunWithFreshRecord,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrValidationOperatorCorrelation {
    pub finding: String,
    pub remediation_akra_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrValidationOperatorSummary {
    pub akra_id: String,
    pub canonical_pr_url: String,
    pub pull_request_number: u64,
    pub state: PrValidationOperatorState,
    pub phase: PrValidationPhase,
    pub target_short_sha: String,
    pub integration_method: Option<IntegrationMethod>,
    pub evidence_short_sha: Option<String>,
    pub merge_short_sha: Option<String>,
    pub finding_count: usize,
    pub remediation_count: usize,
    pub reason: String,
    pub blocker: Option<String>,
    pub recovery: PrValidationRecoveryAction,
    pub recovery_action: String,
    pub correlations: Vec<PrValidationOperatorCorrelation>,
    pub observation_revision: u64,
    pub post_merge_checkpoint_observed: bool,
}

impl PrValidationOperatorSummary {
    pub fn phase_label(&self) -> &'static str {
        match self.phase {
            PrValidationPhase::Registered => "registered",
            PrValidationPhase::PreMergeObservation => "pre_merge_observation",
            PrValidationPhase::RemediationQueued => "remediation_queued",
            PrValidationPhase::RemediationRunning => "remediation_running",
            PrValidationPhase::PostMergeObservation => "post_merge_observation",
            PrValidationPhase::Settled => "settled",
            PrValidationPhase::Blocked => "blocked",
            PrValidationPhase::Failed => "failed",
        }
    }

    pub fn next_action(&self) -> &str {
        &self.recovery_action
    }
}

fn opaque_reference(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    format!("{:x}", digest)[..12].to_string()
}

fn bounded_identifier(value: &str) -> String {
    if value.len() <= 80
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'/' | b'#')
        })
    {
        value.to_string()
    } else {
        format!("opaque:{}", opaque_reference(value))
    }
}

fn non_empty(value: impl Into<String>, label: &str) -> Result<String, String> {
    let value = value.into().trim().to_string();
    if value.is_empty() {
        Err(format!("{label} must not be empty"))
    } else {
        Ok(value)
    }
}

#[cfg(test)]
mod recovery_tests;
