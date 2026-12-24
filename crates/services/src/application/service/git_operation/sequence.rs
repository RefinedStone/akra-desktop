use super::*;
use crate::application::port::outbound::git_workspace_port::GitResetReceipt;
use anyhow::Context;

impl GitOperationService {
    pub(super) fn position(&self, cwd: &str) -> Result<GitHeadPosition> {
        self.history
            .read_refs(cwd)?
            .as_ref()
            .and_then(head_position)
            .context("worktree HEAD is missing")
    }

    pub(super) fn resume_sequence(
        &self,
        cwd: &str,
        id: &str,
        action: PickAction,
    ) -> Result<GitOperationOutcome> {
        let Some(mut r) = self
            .journal
            .load(cwd)?
            .into_iter()
            .find(|r| r.op_id == id && same_git_worktree_path(&r.worktree, cwd))
        else {
            return Ok(refused("no sequence in this worktree"));
        };
        if !matches!(
            r.status,
            GitOperationStatus::Started | GitOperationStatus::Paused
        ) {
            return Ok(refused("sequence has finished"));
        }
        if matches!(r.operation, GitOperation::Merge { .. }) {
            return self.resume_merge(cwd, r, action);
        }
        let (GitOperation::CherryPick { commits }
        | GitOperation::Realign { commits, .. }
        | GitOperation::Rebase { commits, .. }) = &r.operation
        else {
            return Ok(refused("not a cherry-pick sequence"));
        };
        let index = r.pick_index.context("missing pick checkpoint")?;
        let refs = self.history.read_refs(cwd)?.context("not a repository")?;
        let head = head_position(&refs).context("missing HEAD")?;
        if head.branch != r.before.branch {
            return Ok(refused("the checked-out branch changed"));
        }
        let condition = self.workspace.read_condition(cwd)?;
        if condition.refusal.is_some() {
            return Ok(refused("repository configuration prevents recovery"));
        }
        let Some(target) = git_worktree_containing(&refs.worktrees, cwd) else {
            return Ok(refused("cannot identify the worktree"));
        };
        if self.turns.running_folders().iter().any(|dir| {
            git_worktree_containing(&refs.worktrees, dir)
                .is_some_and(|w| same_git_worktree_path(&w.path, &target.path))
        }) {
            return Ok(refused("a turn is running in this worktree"));
        }
        let backup_name = r
            .backup_ref
            .as_deref()
            .context("missing backup ref in the sequence journal")?;
        let backup = backup_name
            .strip_prefix(GIT_BACKUP_REF_PREFIX)
            .context("invalid backup ref in the sequence journal")?;
        let observed_backup = refs
            .refs
            .iter()
            .find(|b| b.kind == GitGraphRefKind::Backup && b.name == backup);
        match observed_backup {
            Some(entry) if entry.target == r.before.commit => (),
            None if index == 0
                && r.status == GitOperationStatus::Started
                && head == r.before
                && condition.operation_in_progress.is_none()
                && !condition.tracked_changes =>
            {
                // Process died after recording intent but before creating its backup; no Git step could have run.
                if matches!(action, PickAction::Abort) {
                    r.status = GitOperationStatus::Aborted;
                    r.finished_at = Some((self.stamp)().0);
                    self.journal.append(cwd, &r)?;
                    return Ok(GitOperationOutcome::Done { record: r });
                }
                self.workspace
                    .create_ref(cwd, backup_name, &r.before.commit)?;
            }
            _ => return Ok(refused("the journal backup is missing or changed")),
        }
        let receipt = format!("akra-pick-{}-{index}", r.op_id);
        let marker = self.workspace.pick_marker(cwd)?;
        let abort_receipt = format!("akra-abort-{}", r.op_id);
        match self.workspace.reset_receipt(cwd, &abort_receipt)? {
            GitResetReceipt::Latest
                if matches!(action, PickAction::Abort)
                    && head == r.before
                    && marker.is_none()
                    && condition.operation_in_progress.is_none()
                    && !condition.tracked_changes =>
            {
                return self.complete_abort(cwd, r);
            }
            GitResetReceipt::Latest | GitResetReceipt::Stale => {
                return Ok(refused(
                    "cannot recover the recorded abort in this worktree",
                ));
            }
            GitResetReceipt::Absent => {}
        }
        if r.operation.sequence_base().is_some()
            && index == 0
            && head == r.before
            && r.after == r.before
            && matches!(action, PickAction::Skip)
        {
            return Ok(refused("cannot skip the base-reset checkpoint"));
        }
        if let Some(mark) = marker {
            if commits.get(index) != Some(&mark)
                || head != r.after
                || condition.operation_in_progress.as_deref() != Some("cherry-pick")
            {
                return Ok(refused("another operation owns the worktree"));
            }
            self.workspace.finish_pick(cwd, action, &receipt)?;
            if matches!(action, PickAction::Continue)
                && !self
                    .workspace
                    .pick_completed(cwd, &r.after.commit, &receipt)?
            {
                return Ok(refused("cannot verify the resolved commit"));
            }
            r.after = self.position(cwd)?;
            r.pick_index = Some(index + 1);
        } else {
            if condition.operation_in_progress.is_some() || condition.tracked_changes {
                return Ok(refused("unrelated changes or operation in progress"));
            }
            if let Some(base) = r.operation.sequence_base()
                && index == 0
                && r.after == r.before
                && head.branch == r.before.branch
                && head.commit == base
                && self.workspace.reset_completed(
                    cwd,
                    &r.before.commit,
                    &format!("akra-realign-{}", r.op_id),
                )?
            {
                r.after = head;
            } else if head != r.after {
                if !self
                    .workspace
                    .pick_completed(cwd, &r.after.commit, &receipt)?
                {
                    return Ok(refused("unrelated commit appeared after the checkpoint"));
                }
                r.after = head;
                r.pick_index = Some(index + 1);
            } else if matches!(action, PickAction::Skip) {
                r.pick_index = Some(index + 1);
            }
        }
        r.error = None;
        if matches!(action, PickAction::Abort) {
            if self.position(cwd)? != r.after {
                return Ok(refused("HEAD changed during abort"));
            }
            self.workspace
                .reset_for_group(cwd, &r.before.commit, &abort_receipt)?;
            return self.complete_abort(cwd, r);
        }
        r.status = GitOperationStatus::Started;
        self.journal.append(cwd, &r)?;
        self.advance(cwd, r)
    }

    pub(super) fn complete_abort(
        &self,
        cwd: &str,
        mut record: GitOperationRecord,
    ) -> Result<GitOperationOutcome> {
        record.after = record.before.clone();
        record.status = GitOperationStatus::Aborted;
        record.finished_at = Some((self.stamp)().0);
        record.error = None;
        self.journal.append(cwd, &record)?;
        if let Some(backup) = &record.backup_ref {
            self.workspace
                .release_backup(cwd, backup, &record.before.commit)?;
        }
        Ok(GitOperationOutcome::Done { record })
    }
}
