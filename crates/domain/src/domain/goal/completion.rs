//! Only the current approved step can consume verification. A person may supply
//! qualitative judgment. Unreadable file checks require a separate, recorded manual attestation.
use super::{
    CriterionSource, CriterionStatus, ExecutionIntent, Goal, GoalCriterion, GoalVerificationRecord,
    ManualEvidence, VerificationFailures,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StepCompletion {
    Verified,
    UserConfirmed,
    UserConfirmedUnavailableFiles,
    MergedPull,
}

impl GoalVerificationRecord {
    pub fn matches_step(&self, goal: &Goal) -> bool {
        self.plan_version == goal.plan_version
            && self.attempt == goal.sequence
            && goal
                .tasks
                .get(goal.index)
                .is_some_and(|task| task.id == self.task_id)
    }
}

impl Goal {
    /// The last room request can also belong to planning or a preceding step.
    pub fn last_step_execution(&self) -> Option<&ExecutionIntent> {
        let task = self.tasks.get(self.index)?;
        self.execution.as_ref().filter(|intent| {
            intent.goal == self.id
                && intent.plan_version == self.plan_version
                && intent.task == task.id
                && intent.generation == self.sequence
                && intent.thread == self.thread_id
                && intent.scope == self.scope
                && intent.target == self.target
                && Some(&intent.request) == self.last.as_ref()
        })
    }

    /// Retain failures from legacy journals before a retry discards its attempt record.
    pub fn preserve_failed_verification(&mut self) {
        let Some(record) = self
            .verification
            .as_ref()
            .filter(|record| record.matches_step(self))
        else {
            return;
        };
        let mut criteria = std::collections::BTreeSet::new();
        if let Some(known) = self.verification_failures.as_ref().filter(|known| {
            known.plan_version == record.plan_version && known.task_id == record.task_id
        }) {
            criteria.extend(known.criteria.iter().copied());
        }
        criteria.extend(record.unresolved_failures.iter().copied());
        criteria.extend(
            record
                .criteria
                .iter()
                .filter(|row| row.status == CriterionStatus::Failed)
                .map(|row| row.index),
        );
        if !criteria.is_empty() {
            self.verification_failures = Some(VerificationFailures {
                plan_version: record.plan_version,
                task_id: record.task_id.clone(),
                criteria: criteria.into_iter().collect(),
            });
        }
    }

    pub fn can_finish_step(&self, completion: StepCompletion) -> bool {
        let Some(task) = self.tasks.get(self.index) else {
            return false;
        };
        if !self.approved
            || self.stop_requested
            || self.active.is_some()
            || self.pending_evidence
            || self.process_unconfirmed
            || self.human_boundary_pending()
            || task.acceptance_criteria.is_empty()
        {
            return false;
        }
        let unavailable_files = completion == StepCompletion::UserConfirmedUnavailableFiles;
        let manual = unavailable_files || completion == StepCompletion::UserConfirmed;
        let link = match (&self.pull, completion) {
            (Some(binding), StepCompletion::MergedPull)
                if binding.plan_version == self.plan_version
                    && binding.task_id == task.id
                    && binding.attempt == self.sequence
                    && binding.receipt.is_some()
                    && binding.link.valid_for(task) =>
            {
                Some(&binding.link)
            }
            (
                None,
                StepCompletion::Verified
                | StepCompletion::UserConfirmed
                | StepCompletion::UserConfirmedUnavailableFiles,
            ) if !task.requires_pull() => None,
            _ => return false,
        };
        let Some(record) = &self.verification else {
            return manual && !unavailable_files && task.only_user_review();
        };
        // A deliberate manual action may attest only unreadable file content, never
        // a failed check, a change boundary, a host receipt, or GitHub evidence.
        if unavailable_files
            && (self.auto
                || !record.unresolved_failures.is_empty()
                || self.verification_failures.as_ref().is_some_and(|known| {
                    known.plan_version == self.plan_version
                        && known.task_id == task.id
                        && !known.criteria.is_empty()
                })
                || record.status != CriterionStatus::Unavailable
                || !record.criteria.iter().any(|row| {
                    row.source == CriterionSource::WorkspaceFile
                        && row.status == CriterionStatus::Unavailable
                        && task.acceptance_criteria.get(row.index).is_some_and(|text| {
                            GoalCriterion::parse(text).policy().manual
                                == ManualEvidence::UnavailableFile
                        })
                }))
        {
            return false;
        }
        let awaiting_user = manual
            && record.status == CriterionStatus::Unavailable
            && record.criteria.iter().any(|row| {
                row.status == CriterionStatus::Unavailable
                    && (row.source == CriterionSource::UserReview || unavailable_files)
            });
        if !record.matches_step(self)
            || (record.status != CriterionStatus::Passed && !awaiting_user)
            || record.criteria.len() != task.acceptance_criteria.len()
        {
            return false;
        }
        task.criteria().enumerate().all(|(index, criterion)| {
            let policy = criterion.policy();
            if !policy.valid {
                return false;
            }
            let source = if link
                .is_some_and(|link| index == link.merge_index || Some(index) == link.review_index)
            {
                CriterionSource::GithubCheck
            } else {
                policy.source
            };
            record.criteria.iter().any(|row| {
                row.index == index
                    && row.source == source
                    && (row.status == CriterionStatus::Passed
                        || (manual
                            && row.status == CriterionStatus::Unavailable
                            && (policy.manual == ManualEvidence::Judgment
                                || unavailable_files
                                    && policy.manual == ManualEvidence::UnavailableFile)))
            })
        })
    }
}
