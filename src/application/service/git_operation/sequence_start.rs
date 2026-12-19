use anyhow::Context;

use super::*;

impl GitOperationService {
    pub(super) fn start_sequence(
        &self,
        cwd: &str,
        plan: GitOperationPlan,
    ) -> Result<GitOperationOutcome> {
        let before = plan.before.context("cherry-pick needs HEAD")?;
        let branch = before
            .branch
            .as_deref()
            .context("cherry-pick needs a branch")?;
        let commits = plan
            .picks
            .into_iter()
            .filter(|p| p.prediction != PickPrediction::AlreadyApplied)
            .map(|p| p.commit)
            .collect();
        let (started_at, nonce) = (self.stamp)();
        let op_id = git_operation_id(started_at, nonce);
        let backup_ref = git_backup_ref_name(branch, &op_id);
        let record = GitOperationRecord {
            pick_index: Some(0),
            op_id,
            operation: match plan.operation {
                GitOperation::Realign { base, publish, .. } => GitOperation::Realign {
                    base,
                    commits,
                    publish,
                },
                GitOperation::Rebase { base, .. } => GitOperation::Rebase { base, commits },
                _ => GitOperation::CherryPick { commits },
            },
            worktree: cwd.to_owned(),
            before: before.clone(),
            after: before,
            backup_ref: Some(backup_ref.clone()),
            status: GitOperationStatus::Started,
            started_at,
            finished_at: None,
            error: None,
            undo_of: None,
            undone_by: None,
        };
        self.journal.append(cwd, &record)?;
        self.workspace
            .create_ref(cwd, &backup_ref, &record.before.commit)?;
        self.advance(cwd, record)
    }

    pub(super) fn advance(
        &self,
        cwd: &str,
        mut r: GitOperationRecord,
    ) -> Result<GitOperationOutcome> {
        if let Some(base) = r.operation.sequence_base()
            && r.pick_index == Some(0)
            && r.after == r.before
        {
            let head = self.position(cwd)?;
            let receipt = format!("akra-realign-{}", r.op_id);
            if head == r.before {
                let condition = self.workspace.read_condition(cwd)?;
                if condition.refusal.is_some()
                    || condition.tracked_changes
                    || condition.operation_in_progress.is_some()
                {
                    return Ok(refused("worktree changed before base reset"));
                }
                self.workspace.reset_for_group(cwd, base, &receipt)?;
            }
            let head = self.position(cwd)?;
            if head.branch != r.before.branch
                || head.commit != base
                || !self
                    .workspace
                    .reset_completed(cwd, &r.before.commit, &receipt)?
            {
                return Ok(refused("cannot verify the base-reset checkpoint"));
            }
            r.after = head;
            self.journal.append(cwd, &r)?;
        }
        loop {
            let index = r.pick_index.context("missing pick checkpoint")?;
            let (GitOperation::CherryPick { commits }
            | GitOperation::Realign { commits, .. }
            | GitOperation::Rebase { commits, .. }) = &r.operation
            else {
                bail!("not a pick record");
            };
            let Some(commit) = commits.get(index) else {
                r.status = GitOperationStatus::Done;
                r.finished_at = Some((self.stamp)().0);
                r.error = None;
                self.journal.append(cwd, &r)?;
                return Ok(GitOperationOutcome::Done { record: r });
            };
            let observed = self.position(cwd)?;
            if observed != r.after {
                return Ok(refused(
                    "HEAD differs from the last verified cherry-pick checkpoint",
                ));
            }
            let condition = self.workspace.read_condition(cwd)?;
            if condition.refusal.is_some()
                || condition.tracked_changes
                || condition.operation_in_progress.is_some()
            {
                return Ok(refused("worktree changed since the last checkpoint"));
            }
            let receipt = format!("akra-pick-{}-{index}", r.op_id);
            match self.workspace.pick_one(cwd, commit, &receipt) {
                Ok(()) => {
                    let next = self.position(cwd)?;
                    if next.branch != r.before.branch
                        || !self
                            .workspace
                            .pick_completed(cwd, &r.after.commit, &receipt)?
                    {
                        return Ok(refused("cannot verify the new cherry-pick tip"));
                    }
                    r.after = next;
                    r.pick_index = Some(index + 1);
                    self.journal.append(cwd, &r)?;
                }
                Err(e) => {
                    r.status = GitOperationStatus::Paused;
                    r.error = Some(format!("{e:#}"));
                    self.journal.append(cwd, &r)?;
                    return Ok(GitOperationOutcome::Paused { record: r });
                }
            }
        }
    }
}
