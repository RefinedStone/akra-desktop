use serde::{Deserialize, Serialize};

// 병렬 모드 도메인의 공개 관문이다. 세부 투영은 하위 모듈에 두고, 이 파일은
// 서비스와 TUI가 공유하는 supervisor/slot/lease/pool board 어휘를 한곳에 모은다.
mod agent_session;
mod control_plane;
mod distributor;
mod orchestrator;
mod pool_reset;
#[cfg_attr(not(test), allow(dead_code))]
mod pr_validation;
#[cfg_attr(not(test), allow(dead_code))]
mod pr_validation_scheduler;
mod readiness;
mod runtime_events;

// 호출자는 `domain::parallel_mode::*`만 알면 된다. 하위 모듈 경로는 이 퍼사드가
// 흡수해 병렬 모드 화면과 서비스가 같은 도메인 언어를 쓰게 둔다.
pub use self::agent_session::{
    ParallelModeAgentLeaseIdentity, ParallelModeAgentRosterEntry, ParallelModeAgentRosterSnapshot,
    ParallelModeAgentRosterState, ParallelModeAgentSessionDetailSnapshot,
    ParallelModeAgentSessionHistoryEntry, ParallelModeLiveSessionDetailDefaults,
    ParallelModeSupervisorDetailSnapshot,
};
use self::agent_session::{roster_recency_key, roster_state_priority};
#[allow(unused_imports)]
pub use self::control_plane::{
    ParallelModeControlPlaneAggregate, ParallelModeControlPlaneEffectCompletionFollowUp,
    ParallelModeControlPlaneWorkerEvent, ParallelModeControlPlaneWorkerEventDecision,
    ParallelModeControlPlaneWorkerEventKind, ParallelModeDispatchReadinessDecision,
    ParallelModeEffectStartDecision, ParallelModeEnableEntryDecision,
    ParallelModeEntryCompletionDecision, ParallelModeModeCompletionDecision,
    ParallelModeOrchestratorTickDecision, ParallelModePendingDispatchPollDecision,
    ParallelModePendingDispatchWakeDecision, ParallelModeProjectionReadyContinuation,
    ParallelModeSupervisorInspectionDecision, ParallelModeTickCompletionDecision,
};
pub use self::distributor::{
    ParallelModeCompletionFeedEntry, ParallelModeDistributorQueueItem,
    ParallelModeDistributorSnapshot, ParallelModeOrchestratorStatus, ParallelModeQueueItemState,
    ParallelModeRuntimeEventFeedEntry, ParallelModeSupervisorSnapshot,
};
#[allow(unused_imports)]
pub use self::orchestrator::ParallelModeControlPlaneEntryDecision;
pub use self::orchestrator::ParallelModeDispatchTaskCandidate;
#[allow(unused_imports)]
pub use self::orchestrator::{
    PARALLEL_DISPATCH_COMMAND_STALE_AFTER_SECS, ParallelModeAutomationTrigger,
    ParallelModeDispatchBlockReason, ParallelModeDispatchCommandSnapshot,
    ParallelModeDispatchCommandState, ParallelModeDispatchOutcome, ParallelModeOrchestratorState,
    ParallelModeOrchestratorStateMachine, ParallelModePoolResetScope,
    ParallelModePostTurnQueueDecision, ParallelModePostTurnQueueSignal, ParallelModeRuntimeEvent,
    ParallelModeTaskDispatchBlockSnapshot,
};
pub use self::pool_reset::{
    ParallelModePoolResetPolicy, ParallelModePoolResetReport, ParallelModePoolResetRunId,
    ParallelModePoolResetSlotAction, ParallelModePoolResetSlotOutcome,
    ParallelModePoolResetSlotReport,
};
#[allow(unused_imports)]
pub use self::pr_validation::{
    IntegrationAttestation, IntegrationMethod, POST_MERGE_VALIDATION_CONTRACT_VERSION,
    PostMergeValidationContract, PrValidationCatchUpState, PrValidationCheckContext,
    PrValidationCheckKind, PrValidationCommitSha, PrValidationCompletion,
    PrValidationCompletionBlocker, PrValidationCompletionSource, PrValidationEvent,
    PrValidationFinding, PrValidationFindingKey, PrValidationFindingSource,
    PrValidationObservationProjection, PrValidationObservedCheck, PrValidationObservedCheckStatus,
    PrValidationObservedProvider, PrValidationObservedProviderLifecycle,
    PrValidationObservedProviderStatus, PrValidationObservedRunStatus,
    PrValidationObservedWorkflow, PrValidationOperatorCorrelation, PrValidationOperatorState,
    PrValidationOperatorSummary, PrValidationPhase, PrValidationProviderCompletion,
    PrValidationProviderKey, PrValidationRecord, PrValidationRecordKey, PrValidationRecoveryAction,
    PrValidationRemediationCorrelation, PrValidationRequiredCheck, PrValidationRequiredCheckKey,
    PrValidationTarget, PrValidationTargetShaSnapshot, PrValidationTerminalReason,
    PrValidationTransitionRejection, PrValidationWorkflowSelectionBasis,
};
#[allow(unused_imports)]
pub use self::pr_validation_scheduler::{PrValidationPollErrorClass, PrValidationSchedulerMode};
pub use self::readiness::{
    ParallelModeCapabilityKey, ParallelModeCapabilitySnapshot, ParallelModeCapabilityState,
    ParallelModeReadinessSnapshot, ParallelModeReadinessState,
};
pub use self::runtime_events::{
    ParallelModeRuntimeEventEntry, ParallelModeRuntimeEventSeverity,
    ParallelModeRuntimeEventsSnapshot,
};

// supervisor 상태는 병렬 모드 전체 제어면의 큰 흐름이다. 준비, 정상 감독,
// 복구를 readiness gate와 사용자의 mode toggle 조합으로만 판정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelModeSupervisorState {
    Prepare,
    Supervise,
    Recover,
}

impl ParallelModeSupervisorState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Prepare => "prepare",
            Self::Supervise => "supervise",
            Self::Recover => "recover",
        }
    }

    // readiness가 병렬 실행을 막는 동안에는 toggle이 켜져도 Recover가 우선이다.
    // 이 규칙 덕분에 TUI와 서비스가 서로 다른 fallback 상태를 만들지 않는다.
    pub fn derive(
        mode_enabled: bool,
        readiness_snapshot: Option<&ParallelModeReadinessSnapshot>,
    ) -> Self {
        if mode_enabled
            && readiness_snapshot.is_some_and(|snapshot| !snapshot.allows_parallel_mode())
        {
            return Self::Recover;
        }

        if mode_enabled {
            return Self::Supervise;
        }

        Self::Prepare
    }
}

// pool slot 상태는 실제 lease 상태보다 넓다. 구성된 슬롯, 작업 lease, worktree
// 존재 여부, 차단 사유를 합쳐 TUI board가 바로 렌더링할 수 있는 행 상태로 만든다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelModePoolSlotState {
    Idle,
    Leased,
    Running,
    AwaitingCleanup,
    Blocked,
    Missing,
    Unavailable,
}

impl ParallelModePoolSlotState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Leased => "leased",
            Self::Running => "running",
            Self::AwaitingCleanup => "awaiting_cleanup",
            Self::Blocked => "blocked",
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
        }
    }
}

// lease 상태는 저장 가능한 작업 점유 생명주기다. pool slot state로 변환될 수 있지만
// Missing/Blocked 같은 파일 시스템 관찰 상태는 lease 자체에 섞지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParallelModeSlotLeaseState {
    Leased,
    Running,
    CleanupPending,
}

impl ParallelModeSlotLeaseState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Leased => "leased",
            Self::Running => "running",
            Self::CleanupPending => "cleanup_pending",
        }
    }

    pub fn pool_slot_state(self) -> ParallelModePoolSlotState {
        match self {
            Self::Leased => ParallelModePoolSlotState::Leased,
            Self::Running => ParallelModePoolSlotState::Running,
            Self::CleanupPending => ParallelModePoolSlotState::AwaitingCleanup,
        }
    }
}

// slot을 잡기 전 dispatcher가 넘기는 최소 요청이다. branch/worktree는 할당 과정의
// 산물이므로 요청에는 task, agent, slug만 담아 lease 생성 책임을 분리한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParallelModeSlotLeaseRequest {
    pub task_id: String,
    pub task_title: String,
    pub agent_id: String,
    pub task_slug: String,
    /// An immutable commit to continue on a new owned branch; never a source branch name.
    pub start_commit_sha: Option<String>,
}

impl ParallelModeSlotLeaseRequest {
    pub fn new(
        task_id: impl Into<String>,
        task_title: impl Into<String>,
        agent_id: impl Into<String>,
        task_slug: impl Into<String>,
    ) -> Self {
        Self {
            task_id: task_id.into(),
            task_title: task_title.into(),
            agent_id: agent_id.into(),
            task_slug: task_slug.into(),
            start_commit_sha: None,
        }
    }

    pub fn with_start_commit_sha(mut self, commit_sha: impl Into<String>) -> Self {
        self.start_commit_sha = Some(commit_sha.into());
        self
    }

    pub fn from_task_identity(task_id: impl AsRef<str>, task_title: impl AsRef<str>) -> Self {
        let task_id = task_id.as_ref().trim();
        let task_title = task_title.as_ref().trim();
        let common_slug = sanitize_parallel_mode_identifier(task_id)
            .or_else(|| sanitize_parallel_mode_identifier(task_title));
        let task_slug = common_slug.clone().unwrap_or_else(|| "task".to_string());
        let agent_slug = common_slug.unwrap_or_else(|| "agent".to_string());

        Self::new(
            task_id,
            task_title,
            format!("agent-{agent_slug}"),
            task_slug,
        )
    }

    pub fn from_task_identity_with_agent_id(
        task_id: impl AsRef<str>,
        task_title: impl AsRef<str>,
        agent_id: impl Into<String>,
    ) -> Self {
        let mut request = Self::from_task_identity(task_id, task_title);
        request.agent_id = agent_id.into();
        request
    }
}

fn sanitize_parallel_mode_identifier(input: &str) -> Option<String> {
    let mut slug = String::new();
    let mut previous_was_dash = false;
    for character in input.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            previous_was_dash = false;
            continue;
        }
        if !previous_was_dash && !slug.is_empty() {
            slug.push('-');
            previous_was_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }

    (!slug.is_empty()).then_some(slug)
}

// lease snapshot은 slot 소유권의 기준 데이터다. branch, worktree, agent, task,
// 시간 정보를 함께 보존해 재시작 뒤에도 같은 병렬 작업을 다시 식별할 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParallelModeRepositoryVisibility {
    Private,
    Internal,
    Public,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParallelModeDeliveryTargetSnapshot {
    pub push_remote: String,
    #[serde(default)]
    pub credential_redacted_push_url: Option<String>,
    pub github_repository: String,
    pub repository_visibility: ParallelModeRepositoryVisibility,
    pub integration_branch: String,
    pub integration_base_commit_sha: String,
}

impl ParallelModeDeliveryTargetSnapshot {
    pub fn new(
        push_remote: impl Into<String>,
        github_repository: impl Into<String>,
        repository_visibility: ParallelModeRepositoryVisibility,
        integration_branch: impl Into<String>,
        integration_base_commit_sha: impl Into<String>,
    ) -> Self {
        Self {
            push_remote: push_remote.into(),
            credential_redacted_push_url: None,
            github_repository: github_repository.into(),
            repository_visibility,
            integration_branch: integration_branch.into(),
            integration_base_commit_sha: integration_base_commit_sha.into(),
        }
    }

    pub fn with_credential_redacted_push_url(
        mut self,
        credential_redacted_push_url: impl Into<String>,
    ) -> Self {
        self.credential_redacted_push_url = Some(credential_redacted_push_url.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParallelModeSlotLeaseSnapshot {
    pub slot_id: String,
    pub task_id: String,
    pub task_title: String,
    pub agent_id: String,
    pub branch_name: String,
    pub worktree_path: String,
    pub state: ParallelModeSlotLeaseState,
    pub leased_at: String,
    pub running_started_at: Option<String>,
    #[serde(default)]
    pub delivery_target: Option<ParallelModeDeliveryTargetSnapshot>,
    /// Separate from the integration PR base. Preserved with the lease across restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_commit_sha: Option<String>,
    /// Merge-base of the explicit start and the frozen integration target.
    /// The entire delivery range includes inherited changes from before the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_range_base_commit_sha: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lease_generation"
    )]
    pub lease_generation: Option<String>,
    // The process that runs this lease. Recovery releases the slot only after this owner exits.
    // Legacy Leased slots without an owner keep the age rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_process: Option<ParallelModeSlotLeaseOwnerProcess>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParallelModeSlotLeaseOwnerProcess {
    pub process_id: u32,
    pub start_identity: String,
}

impl ParallelModeSlotLeaseSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        slot_id: impl Into<String>,
        task_id: impl Into<String>,
        task_title: impl Into<String>,
        agent_id: impl Into<String>,
        branch_name: impl Into<String>,
        worktree_path: impl Into<String>,
        state: ParallelModeSlotLeaseState,
        leased_at: impl Into<String>,
        running_started_at: Option<String>,
    ) -> Self {
        Self {
            slot_id: slot_id.into(),
            task_id: task_id.into(),
            task_title: task_title.into(),
            agent_id: agent_id.into(),
            branch_name: branch_name.into(),
            worktree_path: worktree_path.into(),
            state,
            leased_at: leased_at.into(),
            running_started_at,
            delivery_target: None,
            start_commit_sha: None,
            source_range_base_commit_sha: None,
            lease_generation: None,
            owner_process: None,
        }
    }

    pub fn with_start_commit_sha(mut self, commit_sha: Option<String>) -> Self {
        self.start_commit_sha = commit_sha;
        self
    }

    pub fn with_source_range_base_commit_sha(mut self, commit_sha: Option<String>) -> Self {
        self.source_range_base_commit_sha = commit_sha;
        self
    }

    /// An explicit execution must stay descended from the exact inherited commit.
    pub fn execution_base_commit_sha(&self) -> Option<&str> {
        self.delivery_target.as_ref().map(|target| {
            self.start_commit_sha
                .as_deref()
                .unwrap_or(&target.integration_base_commit_sha)
        })
    }

    /// The frozen merge-base of the full source range, not the PR target tip.
    /// Legacy leases have no explicit start or range base and keep their original base.
    pub fn frozen_source_base_commit_sha(&self) -> Option<&str> {
        let target = self.delivery_target.as_ref()?;
        match (&self.start_commit_sha, &self.source_range_base_commit_sha) {
            (Some(_), Some(base)) => Some(base),
            (None, None) => Some(&target.integration_base_commit_sha),
            _ => None,
        }
    }

    pub fn with_owner_process(mut self, owner: Option<ParallelModeSlotLeaseOwnerProcess>) -> Self {
        self.owner_process = owner;
        self
    }

    pub fn with_delivery_target(mut self, target: ParallelModeDeliveryTargetSnapshot) -> Self {
        self.delivery_target = Some(target);
        self
    }

    pub fn with_lease_generation(mut self, lease_generation: impl Into<String>) -> Self {
        self.lease_generation = Some(lease_generation.into());
        self
    }

    pub fn has_valid_lease_generation(&self) -> bool {
        self.lease_generation
            .as_deref()
            .is_none_or(valid_lease_generation)
    }

    pub fn owner_label(&self) -> String {
        format!("{} / {}", self.agent_id, self.task_id)
    }

    pub fn session_key(&self) -> String {
        self.lease_generation.as_ref().map_or_else(
            || format!("{}@{}", self.slot_id, self.leased_at),
            |generation| format!("{}@{}", self.slot_id, generation),
        )
    }

    pub fn same_generation_as(&self, other: &Self) -> bool {
        self.slot_id == other.slot_id
            && self.task_id == other.task_id
            && self.task_title == other.task_title
            && self.agent_id == other.agent_id
            && self.branch_name == other.branch_name
            && self.worktree_path == other.worktree_path
            && self.leased_at == other.leased_at
            && self.delivery_target == other.delivery_target
            && self.start_commit_sha == other.start_commit_sha
            && self.source_range_base_commit_sha == other.source_range_base_commit_sha
            && self.lease_generation == other.lease_generation
    }

    // lease가 Running 이후라면 agent session의 더 세밀한 후속 파이프라인 상태를
    // 화면에 올릴 수 있다. Leased 단계는 아직 런타임 세션이 주인이 아니므로 덮지 않는다.
    pub fn runtime_state_override(
        &self,
        detail: &ParallelModeAgentSessionDetailSnapshot,
    ) -> Option<ParallelModeAgentRosterState> {
        // detail 의 이름이 roster 의 상태가 아니면 덮지 않는다. 이름은 `ParallelModeAgentRosterState` 한 곳에 있다.
        let state = ParallelModeAgentRosterState::from_label(&detail.state_label)?;
        let shown = match self.state {
            ParallelModeSlotLeaseState::Running => state.is_delivery_stage(),
            ParallelModeSlotLeaseState::CleanupPending => matches!(
                state,
                ParallelModeAgentRosterState::OfficialRefreshRecoveryNeeded
                    | ParallelModeAgentRosterState::Failed
            ),
            ParallelModeSlotLeaseState::Leased => false,
        };
        shown.then_some(state)
    }

    // roster 정렬과 slot 선택은 같은 우선순위 함수를 공유한다. 새 상태가 추가될 때
    // agent_session 쪽 정렬 규칙과 이 core snapshot의 선택 규칙이 함께 움직여야 한다.
    pub fn selection_priority(&self) -> (u8, &str) {
        (roster_state_priority(self.state), roster_recency_key(self))
    }
}

fn valid_lease_generation(generation: &str) -> bool {
    generation.len() == 64
        && generation
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn deserialize_lease_generation<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let generation = Option::<String>::deserialize(deserializer)?;
    if generation.as_deref().is_none_or(valid_lease_generation) {
        Ok(generation)
    } else {
        Err(serde::de::Error::custom(
            "lease_generation must be 64 lowercase hexadecimal characters",
        ))
    }
}

// pool board 한 행에 필요한 표시 모델이다. adapter가 경로와 branch를 사람이 읽는
// label로 정리한 뒤 이 타입으로 넘기면 TUI는 추가 매핑 없이 그릴 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParallelModePoolSlotSnapshot {
    pub slot_id: String,
    pub state: ParallelModePoolSlotState,
    pub branch_name: String,
    pub worktree_label: String,
    pub owner_label: String,
    // Machine-readable lease ownership must survive the pool projection. The
    // display label remains for compact TUI copy, but inbound adapters must not
    // parse it to recover authority identity.
    pub owner_identity: Option<ParallelModePoolSlotOwnerIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParallelModePoolSlotOwnerIdentity {
    pub agent_id: String,
    pub task_id: String,
    pub session_key: String,
    pub lease_generation: Option<String>,
}

impl ParallelModePoolSlotSnapshot {
    pub fn new(
        slot_id: impl Into<String>,
        state: ParallelModePoolSlotState,
        branch_name: impl Into<String>,
        worktree_label: impl Into<String>,
        owner_label: impl Into<String>,
    ) -> Self {
        Self {
            slot_id: slot_id.into(),
            state,
            branch_name: branch_name.into(),
            worktree_label: worktree_label.into(),
            owner_label: owner_label.into(),
            owner_identity: None,
        }
    }

    pub fn with_owner_identity(
        mut self,
        agent_id: impl Into<String>,
        task_id: impl Into<String>,
        session_key: impl Into<String>,
        lease_generation: Option<String>,
    ) -> Self {
        self.owner_identity = Some(ParallelModePoolSlotOwnerIdentity {
            agent_id: agent_id.into(),
            task_id: task_id.into(),
            session_key: session_key.into(),
            lease_generation,
        });
        self
    }

    pub fn with_owner_identity_from_lease(self, lease: &ParallelModeSlotLeaseSnapshot) -> Self {
        self.with_owner_identity(
            lease.agent_id.clone(),
            lease.task_id.clone(),
            lease.session_key(),
            lease.lease_generation.clone(),
        )
    }

    // lease snapshot에서 온 행은 lease 생명주기를 board 상태로 변환한다. 이 변환은
    // TUI가 cleanup pending을 별도 열로 세기 위한 단일 기준이다.
    pub fn from_lease(
        slot_id: impl Into<String>,
        branch_name: impl Into<String>,
        worktree_label: impl Into<String>,
        lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Self {
        Self::new(
            slot_id,
            lease.state.pool_slot_state(),
            branch_name,
            worktree_label,
            lease.owner_label(),
        )
        .with_owner_identity_from_lease(lease)
    }
}

// cleanup 판단은 lease 상태와 git/worktree 관찰값의 교차 규칙이다. 활성 lease는
// 절대 청소 대상이 아니며, lease가 사라진 잔여 worktree는 clean+integrated일 때만 허용한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParallelModePoolSlotCleanupDecision {
    pub lease_state: Option<ParallelModeSlotLeaseState>,
    pub worktree_clean: bool,
    pub branch_integrated: bool,
}

impl ParallelModePoolSlotCleanupDecision {
    pub fn new(
        lease_state: Option<ParallelModeSlotLeaseState>,
        worktree_clean: bool,
        branch_integrated: bool,
    ) -> Self {
        Self {
            lease_state,
            worktree_clean,
            branch_integrated,
        }
    }

    pub fn is_cleanup_ready(self) -> bool {
        match self.lease_state {
            Some(ParallelModeSlotLeaseState::CleanupPending) => self.branch_integrated,
            Some(ParallelModeSlotLeaseState::Leased | ParallelModeSlotLeaseState::Running) => false,
            None => self.worktree_clean && self.branch_integrated,
        }
    }
}

// pool board snapshot은 slot 행과 집계 카운트를 함께 가진다. 서비스가 한 번만 집계해
// TUI와 CLI report가 동일한 exhausted/reconcile 상태를 보게 만드는 읽기 모델이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParallelModePoolBoardSnapshot {
    pub configured_size: usize,
    pub pool_root_label: String,
    pub idle_slots: usize,
    pub leased_slots: usize,
    pub running_slots: usize,
    pub awaiting_cleanup_slots: usize,
    pub blocked_slots: usize,
    pub missing_slots: usize,
    pub unavailable_slots: usize,
    pub exhausted: bool,
    pub reconcile_status: String,
    pub slots: Vec<ParallelModePoolSlotSnapshot>,
}

impl ParallelModePoolBoardSnapshot {
    pub fn new(
        configured_size: usize,
        pool_root_label: impl Into<String>,
        reconcile_status: impl Into<String>,
        slots: Vec<ParallelModePoolSlotSnapshot>,
    ) -> Self {
        let idle_slots = slots
            .iter()
            .filter(|slot| slot.state == ParallelModePoolSlotState::Idle)
            .count();
        let leased_slots = slots
            .iter()
            .filter(|slot| slot.state == ParallelModePoolSlotState::Leased)
            .count();
        let running_slots = slots
            .iter()
            .filter(|slot| slot.state == ParallelModePoolSlotState::Running)
            .count();
        let awaiting_cleanup_slots = slots
            .iter()
            .filter(|slot| slot.state == ParallelModePoolSlotState::AwaitingCleanup)
            .count();
        let blocked_slots = slots
            .iter()
            .filter(|slot| slot.state == ParallelModePoolSlotState::Blocked)
            .count();
        let missing_slots = slots
            .iter()
            .filter(|slot| slot.state == ParallelModePoolSlotState::Missing)
            .count();
        let unavailable_slots = slots
            .iter()
            .filter(|slot| slot.state == ParallelModePoolSlotState::Unavailable)
            .count();
        // exhausted는 단순히 idle이 없는 상태가 아니다. 구성된 pool에 실제 진행 또는
        // cleanup 대기 작업이 있어 새 lease를 줄 수 없을 때만 압박 신호로 올린다.
        let exhausted = configured_size > 0
            && idle_slots == 0
            && leased_slots + running_slots + awaiting_cleanup_slots > 0;

        Self {
            configured_size,
            pool_root_label: pool_root_label.into(),
            idle_slots,
            leased_slots,
            running_slots,
            awaiting_cleanup_slots,
            blocked_slots,
            missing_slots,
            unavailable_slots,
            exhausted,
            reconcile_status: reconcile_status.into(),
            slots,
        }
    }

    // 상단 status line에 쓰는 압축 문자열이다. 0인 보조 상태를 숨겨 폭이 좁은 TUI에서도
    // 핵심 병목만 남기고, idle은 항상 보여 pool 크기 기준을 잃지 않게 한다.
    pub fn compact_summary(&self) -> String {
        let mut parts = vec![format!("idle {}/{}", self.idle_slots, self.configured_size)];

        if self.leased_slots > 0 {
            parts.push(format!("leased {}", self.leased_slots));
        }
        if self.running_slots > 0 {
            parts.push(format!("running {}", self.running_slots));
        }
        if self.awaiting_cleanup_slots > 0 {
            parts.push(format!("cleanup {}", self.awaiting_cleanup_slots));
        }
        if self.blocked_slots > 0 {
            parts.push(format!("blocked {}", self.blocked_slots));
        }
        if self.missing_slots > 0 {
            parts.push(format!("missing {}", self.missing_slots));
        }
        if self.unavailable_slots > 0 {
            parts.push(format!("unavailable {}", self.unavailable_slots));
        }

        parts.join(" / ")
    }
}

/*
pool root는 저장소 내부가 아니라 저장소 옆 형제 디렉터리에 둔다. 병렬 slot
worktree들이 원본 repo 안에 생기면 git status, cargo scan, editor search가 slot 파일까지
뒤섞어 볼 수 있기 때문이다. repo 이름과 canonical path hash를 함께 쓰면 같은 이름의
repo가 다른 위치에 있어도 pool root가 충돌하지 않는다.
*/
pub fn default_parallel_pool_root(canonical_repo_root: &std::path::Path) -> std::path::PathBuf {
    // repository root가 filesystem root처럼 이름을 얻을 수 없는 경로여도 pool
    // 계산은 계속되어야 하므로 표시 이름만 안전한 fallback으로 바꾼다.
    let repo_name = canonical_repo_root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("workspace");
    // sibling directory를 기준으로 잡아 source checkout 내부에 slot worktree가
    // 생기지 않게 한다. parent가 없으면 root 자체를 기준으로 삼아 path 계산만 유지한다.
    let parent_dir = canonical_repo_root.parent().unwrap_or(canonical_repo_root);

    parent_dir
        .join(format!("{repo_name}-akra-worktrees"))
        .join(stable_short_hash(&canonical_repo_root.to_string_lossy()))
        .join("akra-pool")
}

/*
이 hash는 보안용이 아니라 경로 충돌 방지용 안정 식별자이다. 같은 canonical
repo path는 항상 같은 pool root를 얻어야 하고, 서로 다른 checkout은 같은 repo 이름이어도
다른 pool root를 얻어야 한다. 짧은 FNV-1a 값이면 디렉터리 이름을 과하게 길게 만들지
않으면서 이 목적을 달성할 수 있다.
*/
pub fn stable_short_hash(value: &str) -> String {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    // path key만 만들 목적이므로 별도 dependency 없이 고정된 byte 순회로
    // 플랫폼마다 같은 checkout 경로가 같은 짧은 suffix를 얻도록 한다.
    let mut hash = FNV_OFFSET;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }

    format!("{hash:016x}")[..12].to_string()
}

#[cfg(test)]
mod tests;
