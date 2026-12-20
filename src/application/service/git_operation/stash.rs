use super::*;

impl GitOperationService {
    pub(super) fn plan_stash(
        &self,
        cwd: &str,
        head: &GitHeadPosition,
        condition: &GitWorkspaceCondition,
        plan: &mut GitOperationPlan,
    ) -> Result<()> {
        plan.before = Some(head.clone());
        plan.after = Some(head.clone());
        plan.branch = head.branch.clone();
        if let Some(branch) = &head.branch {
            block_agent_branch(plan, branch);
        }
        match &plan.operation {
            GitOperation::StashSave if !condition.tracked_changes => {
                block(
                    plan,
                    GitOperationBlockerCode::NothingToDo,
                    "there are no tracked changes to stash",
                );
            }
            GitOperation::StashApply { .. } if condition.tracked_changes => {
                block(
                    plan,
                    GitOperationBlockerCode::UncommittedChanges,
                    "start with a clean tracked worktree before applying a stash",
                );
            }
            _ => {}
        }
        if !plan.blockers.is_empty() {
            return Ok(());
        }
        let snapshot = self.workspace.stash_snapshot(cwd)?;
        if let GitOperation::StashApply { source } = &plan.operation
            && snapshot.tip.as_deref() != Some(source)
        {
            block(
                plan,
                GitOperationBlockerCode::UnknownCommit,
                "the selected stash is no longer at the top of the stash list",
            );
        }
        plan.expectation.stash = Some(snapshot);
        Ok(())
    }
}
