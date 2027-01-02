//! Explicit operator cleanup. Read-only planning precedes confirmation; the pool permit
//! then spans DB-owned intent, native removal and refund. No model or scheduler is started.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};

use crate::application::port::inbound::task_evidence_maintenance_port::TaskEvidenceMaintenancePort;
use crate::application::port::outbound::parallel_mode_runtime_port::{
    ParallelModeRuntimePort, ParallelPoolMutationPermit,
};
use crate::application::port::outbound::task_evidence_artifact_availability_port::TaskEvidenceArtifactAvailabilityPort;
use crate::application::port::outbound::task_evidence_artifact_removal_port::TaskEvidenceArtifactRemovalPort;
use crate::application::port::outbound::task_evidence_maintenance_repository_port::TaskEvidenceMaintenanceRepositoryPort;
use crate::application::port::task_evidence_maintenance_contract::{
    ApprovedTaskEvidenceMaintenancePlan, TASK_EVIDENCE_MAINTENANCE_SCHEMA,
    TaskEvidenceMaintenanceBatchReport, TaskEvidenceMaintenanceBinding,
    TaskEvidenceMaintenancePlan, TaskEvidenceMaintenanceQuery, TaskEvidenceProtectionCount,
    TaskEvidenceProtectionReason, TaskEvidenceRetirementAction, TaskEvidenceRetirementCandidate,
    TaskEvidenceRetirementHistoryPage, TaskEvidenceRetirementHistoryQuery,
    TaskEvidenceRetirementIntent, TaskEvidenceRetirementPreviewCandidate,
    TaskEvidenceRetirementReason, TaskEvidenceRetirementResult,
};
use crate::application::service::parallel_mode::parallel_pool_root;

pub struct TaskEvidenceMaintenanceService {
    workspace: String,
    repository: Arc<dyn TaskEvidenceMaintenanceRepositoryPort>,
    availability: Arc<dyn TaskEvidenceArtifactAvailabilityPort>,
    removal: Arc<dyn TaskEvidenceArtifactRemovalPort>,
    runtime: Arc<dyn ParallelModeRuntimePort>,
}

impl TaskEvidenceMaintenanceService {
    pub fn new(
        workspace: String,
        repository: Arc<dyn TaskEvidenceMaintenanceRepositoryPort>,
        availability: Arc<dyn TaskEvidenceArtifactAvailabilityPort>,
        removal: Arc<dyn TaskEvidenceArtifactRemovalPort>,
        runtime: Arc<dyn ParallelModeRuntimePort>,
    ) -> Self {
        Self {
            workspace,
            repository,
            availability,
            removal,
            runtime,
        }
    }

    fn require_binding(&self, expected: &TaskEvidenceMaintenanceBinding) -> Result<()> {
        expected.validate()?;
        let current = self.repository.binding(&self.workspace)?;
        current.validate()?;
        if current != *expected
            || !self.runtime.paths_match_securely(
                Path::new(&self.workspace),
                Path::new(&current.canonical_workspace),
            )
        {
            bail!("task evidence maintenance workspace binding changed");
        }
        Ok(())
    }

    fn require_mutation_guard(
        &self,
        binding: &TaskEvidenceMaintenanceBinding,
        permit: &dyn ParallelPoolMutationPermit,
        pool_root: &Path,
    ) -> Result<()> {
        permit
            .verify_pool_root(pool_root)
            .map_err(|_| anyhow::anyhow!("task evidence maintenance pool changed"))?;
        self.require_binding(binding)
    }

    fn observe_candidate(
        &self,
        binding: &TaskEvidenceMaintenanceBinding,
        facts: crate::application::port::task_evidence_maintenance_contract::TaskEvidenceRetirementFacts,
    ) -> Result<TaskEvidenceRetirementCandidate> {
        let mut observation = None;
        let mut calls = 0_u8;
        self.availability.with_available_artifact(
            &binding.canonical_workspace,
            &facts.key,
            &mut || {
                calls = calls.saturating_add(1);
                if calls != 1 {
                    bail!("task evidence availability callback repeated");
                }
                let value = self.removal.observe(binding, &facts.key)?;
                value.validate()?;
                if value.key != facts.key {
                    bail!("task evidence observation does not match its receipt");
                }
                observation = Some(value);
                Ok(())
            },
        )?;
        if calls != 1 {
            bail!("task evidence availability did not finish its read");
        }
        let candidate = TaskEvidenceRetirementCandidate {
            facts,
            observation: observation
                .ok_or_else(|| anyhow::anyhow!("task evidence observation is unavailable"))?,
            action: TaskEvidenceRetirementAction::NewIntent,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    fn resume_intent(
        &self,
        binding: &TaskEvidenceMaintenanceBinding,
        candidate: &TaskEvidenceRetirementCandidate,
    ) -> Result<Option<TaskEvidenceRetirementIntent>> {
        let TaskEvidenceRetirementAction::ResumeIntent { retirement_id, .. } = &candidate.action
        else {
            return Ok(None);
        };
        let intent = self
            .repository
            .load_intent(&self.workspace, retirement_id)?
            .ok_or_else(|| anyhow::anyhow!("task evidence retirement intent is unavailable"))?;
        intent.validate()?;
        if intent.binding != *binding || !intent.matches_candidate(candidate) {
            bail!("task evidence retirement intent changed");
        }
        Ok(Some(intent))
    }

    fn apply_candidate(
        &self,
        approved: &ApprovedTaskEvidenceMaintenancePlan,
        index: usize,
        permit: &dyn ParallelPoolMutationPermit,
        pool_root: &Path,
    ) -> TaskEvidenceRetirementResult {
        // The index comes only from enumerating this immutable approved plan.
        let candidate = &approved.plan().candidates[index];
        let binding = &approved.plan().binding;
        match self.repository.replay_result(approved, index) {
            Ok(Some(result)) => return result,
            Ok(None) => {}
            Err(_) => {
                return TaskEvidenceRetirementResult::unavailable_before_native(
                    candidate,
                    TaskEvidenceRetirementReason::StoreUnavailable,
                );
            }
        }
        let intent = match self.resume_intent(binding, candidate) {
            Ok(value) => value,
            Err(_) => {
                return TaskEvidenceRetirementResult::unavailable_before_native(
                    candidate,
                    TaskEvidenceRetirementReason::IntentMismatch,
                );
            }
        };
        match self.removal.prepare(binding, &candidate.observation) {
            Ok(prepared) => {
                if self
                    .require_mutation_guard(binding, permit, pool_root)
                    .is_err()
                {
                    return TaskEvidenceRetirementResult::unavailable_before_native(
                        candidate,
                        TaskEvidenceRetirementReason::BindingChanged,
                    );
                }
                self.repository
                    .retire_prepared(
                        approved,
                        index,
                        intent.as_ref(),
                        prepared,
                        &self.runtime.current_timestamp(),
                    )
                    .unwrap_or_else(|_| {
                        TaskEvidenceRetirementResult::pending_unknown(
                            candidate,
                            intent.as_ref().map(|value| value.retirement_id.clone()),
                            TaskEvidenceRetirementReason::CommitUnknown,
                        )
                    })
            }
            Err(_) => {
                let Some(intent) = intent else {
                    return TaskEvidenceRetirementResult::unavailable_before_native(
                        candidate,
                        TaskEvidenceRetirementReason::PreparationUnavailable,
                    );
                };
                let recovery = match self.removal.prepare_recovery(binding, &intent.observation) {
                    Ok(value) => value,
                    Err(_) => {
                        return TaskEvidenceRetirementResult::unavailable_before_native(
                            candidate,
                            TaskEvidenceRetirementReason::RecoveryUnavailable,
                        );
                    }
                };
                if self
                    .require_mutation_guard(binding, permit, pool_root)
                    .is_err()
                {
                    return TaskEvidenceRetirementResult::unavailable_before_native(
                        candidate,
                        TaskEvidenceRetirementReason::BindingChanged,
                    );
                }
                self.repository
                    .recover_prepared(
                        approved,
                        index,
                        &intent,
                        recovery,
                        &self.runtime.current_timestamp(),
                    )
                    .unwrap_or_else(|_| {
                        TaskEvidenceRetirementResult::pending_unknown(
                            candidate,
                            Some(intent.retirement_id.clone()),
                            TaskEvidenceRetirementReason::CommitUnknown,
                        )
                    })
            }
        }
    }
}

impl TaskEvidenceMaintenancePort for TaskEvidenceMaintenanceService {
    fn preview(&self, query: &TaskEvidenceMaintenanceQuery) -> Result<TaskEvidenceMaintenancePlan> {
        query.validate()?;
        let planned_at = query.cursor.as_ref().map_or_else(
            || self.runtime.current_timestamp(),
            |cursor| cursor.planned_at.clone(),
        );
        let preview = self
            .repository
            .preview_candidates(&self.workspace, query, &planned_at)?;
        self.require_binding(&preview.binding)?;
        let mut candidates = Vec::with_capacity(preview.candidates.len());
        let mut protected_counts = preview.protected_counts;
        for proposed in preview.candidates {
            match proposed {
                TaskEvidenceRetirementPreviewCandidate::NewIntent { facts } => {
                    match self.observe_candidate(&preview.binding, *facts) {
                        Ok(candidate) => candidates.push(candidate),
                        Err(_) => add_protection(
                            &mut protected_counts,
                            TaskEvidenceProtectionReason::ObservationUnavailable,
                        )?,
                    }
                }
                TaskEvidenceRetirementPreviewCandidate::ResumeIntent { intent } => {
                    intent.validate()?;
                    if intent.binding != preview.binding
                        || intent.policy_sha256 != preview.policy.policy_sha256
                    {
                        bail!("task evidence retirement preview binding changed");
                    }
                    candidates.push(intent.resume_candidate()?);
                }
            }
        }
        let candidate_bytes = candidates.iter().try_fold(0_u64, |sum, candidate| {
            sum.checked_add(candidate.facts.key.artifact.size_bytes)
                .ok_or_else(|| anyhow::anyhow!("task evidence maintenance byte count overflow"))
        })?;
        let plan = TaskEvidenceMaintenancePlan {
            schema: TASK_EVIDENCE_MAINTENANCE_SCHEMA,
            binding: preview.binding,
            policy: preview.policy,
            planned_at: preview.planned_at,
            cutoff_at: preview.cutoff_at,
            planning_revision: preview.planning_revision,
            evidence_revision: preview.evidence_revision,
            candidates,
            candidate_bytes,
            scanned_events: preview.scanned_events,
            protected_counts,
            truncated: preview.truncated,
            next_cursor: preview.next_cursor,
            plan_sha256: String::new(),
        }
        .seal()?;
        self.require_binding(&plan.binding)?;
        Ok(plan)
    }

    fn apply(
        &self,
        plan: TaskEvidenceMaintenancePlan,
        confirm: &mut dyn FnMut(&TaskEvidenceMaintenancePlan) -> Result<bool>,
    ) -> Result<Option<TaskEvidenceMaintenanceBatchReport>> {
        plan.validate()?;
        self.require_binding(&plan.binding)?;
        let Some(approved) = ApprovedTaskEvidenceMaintenancePlan::confirm(plan, confirm)? else {
            return Ok(None);
        };
        if approved.plan().candidates.is_empty() {
            return TaskEvidenceMaintenanceBatchReport::new(approved.plan(), Vec::new(), None)
                .map(Some);
        }
        let pool_root = parallel_pool_root(Path::new(&approved.plan().binding.canonical_repo_root));
        let permit = match self.runtime.acquire_pool_mutation_permit(
            Path::new(&approved.plan().binding.canonical_repo_root),
            &pool_root,
            Duration::from_secs(120),
            Duration::from_millis(25),
        ) {
            Ok(value) => value,
            Err(_) => {
                return TaskEvidenceMaintenanceBatchReport::new(
                    approved.plan(),
                    Vec::new(),
                    Some(TaskEvidenceRetirementReason::Interrupted),
                )
                .map(Some);
            }
        };
        let mut results = Vec::with_capacity(approved.plan().candidates.len());
        let mut interrupted = None;
        for index in 0..approved.plan().candidates.len() {
            if self
                .require_mutation_guard(&approved.plan().binding, permit.as_ref(), &pool_root)
                .is_err()
            {
                interrupted = Some(TaskEvidenceRetirementReason::BindingChanged);
                break;
            }
            results.push(self.apply_candidate(&approved, index, permit.as_ref(), &pool_root));
            if self
                .require_mutation_guard(&approved.plan().binding, permit.as_ref(), &pool_root)
                .is_err()
            {
                interrupted = Some(TaskEvidenceRetirementReason::BindingChanged);
                break;
            }
        }
        TaskEvidenceMaintenanceBatchReport::new(approved.plan(), results, interrupted).map(Some)
    }

    fn history(
        &self,
        query: &TaskEvidenceRetirementHistoryQuery,
    ) -> Result<TaskEvidenceRetirementHistoryPage> {
        query.validate()?;
        self.repository.history(&self.workspace, query)
    }
}

fn add_protection(
    counts: &mut Vec<TaskEvidenceProtectionCount>,
    reason: TaskEvidenceProtectionReason,
) -> Result<()> {
    if let Some(count) = counts.iter_mut().find(|count| count.reason == reason) {
        count.records = count
            .records
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("task evidence protection count overflow"))?;
    } else {
        counts.push(TaskEvidenceProtectionCount { reason, records: 1 });
    }
    counts.sort_by_key(|count| count.reason);
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;
