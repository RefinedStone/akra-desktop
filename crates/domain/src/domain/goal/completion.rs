//! Only the current approved step can consume verification. A person may supply
//! qualitative judgment, but cannot waive an independent check.
use super::{
    CriterionSource, CriterionStatus, ExecutionIntent, Goal, GoalVerificationRecord, Task,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StepCompletion {
    Verified,
    UserConfirmed,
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
        let manual = completion == StepCompletion::UserConfirmed;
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
            (None, StepCompletion::Verified | StepCompletion::UserConfirmed)
                if !task.requires_pull() =>
            {
                None
            }
            _ => return false,
        };
        let Some(record) = &self.verification else {
            return manual && task.only_user_review();
        };
        let awaiting_user = manual
            && record.status == CriterionStatus::Unavailable
            && record.criteria.iter().any(|row| {
                row.source == CriterionSource::UserReview
                    && row.status == CriterionStatus::Unavailable
            });
        if !record.matches_step(self)
            || (record.status != CriterionStatus::Passed && !awaiting_user)
            || record.criteria.len() != task.acceptance_criteria.len()
        {
            return false;
        }
        task.acceptance_criteria
            .iter()
            .enumerate()
            .all(|(index, text)| {
                let source = if link.is_some_and(|link| {
                    index == link.merge_index || Some(index) == link.review_index
                }) {
                    CriterionSource::GithubCheck
                } else {
                    CriterionSource::for_criterion(text)
                };
                record.criteria.iter().any(|row| {
                    row.index == index
                        && row.source == source
                        && (row.status == CriterionStatus::Passed
                            || (manual
                                && source == CriterionSource::UserReview
                                && row.status == CriterionStatus::Unavailable))
                })
            })
    }
}

impl Task {
    pub fn only_user_review(&self) -> bool {
        self.acceptance_criteria
            .iter()
            .all(|text| CriterionSource::for_criterion(text) == CriterionSource::UserReview)
    }
}
