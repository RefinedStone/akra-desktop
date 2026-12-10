use super::*;
use anyhow::Context;

impl GitOperationService {
    pub(super) fn plan_merge(
        &self,
        cwd: &str,
        head: &GitHeadPosition,
        condition: &GitWorkspaceCondition,
        source: &str,
        plan: &mut GitOperationPlan,
    ) -> Result<()> {
        plan.before = Some(head.clone());
        let Some(branch) = &head.branch else {
            block(
                plan,
                GitOperationBlockerCode::DetachedHead,
                "select a local branch before merging",
            );
            return Ok(());
        };
        plan.branch = Some(branch.clone());
        block_agent_branch(plan, branch);
        if condition.busy_branches.contains(branch) {
            block(
                plan,
                GitOperationBlockerCode::BranchCheckedOut,
                "another worktree has an unfinished operation on this branch",
            );
        }
        if condition.tracked_changes {
            block(
                plan,
                GitOperationBlockerCode::UncommittedChanges,
                "commit or stash tracked changes first",
            );
        }
        if plan.blockers.is_empty()
            && let Some(resolved) = self.resolve_target(cwd, source, plan)?
        {
            anyhow::ensure!(resolved == source, "merge source must be a full commit id");
            let preview = self.workspace.preview_merge(cwd, &head.commit, source)?;
            if preview.prediction == PickPrediction::AlreadyApplied {
                block(
                    plan,
                    GitOperationBlockerCode::NothingToDo,
                    "the branch already includes this commit",
                );
            }
            plan.picks.push(preview);
        }
        Ok(())
    }

    pub(super) fn start_merge(
        &self,
        cwd: &str,
        plan: GitOperationPlan,
    ) -> Result<GitOperationOutcome> {
        let before = plan.before.context("merge needs HEAD")?;
        let branch = before.branch.as_deref().context("merge needs a branch")?;
        let (started_at, nonce) = (self.stamp)();
        let op_id = git_operation_id(started_at, nonce);
        let backup = git_backup_ref_name(branch, &op_id);
        let record = GitOperationRecord {
            pick_index: None,
            op_id,
            operation: plan.operation,
            worktree: cwd.to_owned(),
            after: before.clone(),
            before,
            backup_ref: Some(backup.clone()),
            status: GitOperationStatus::Started,
            started_at,
            finished_at: None,
            error: None,
            undo_of: None,
            undone_by: None,
        };
        self.journal.append(cwd, &record)?;
        self.workspace
            .create_ref(cwd, &backup, &record.before.commit)?;
        self.run_merge(cwd, record, None)
    }

    pub(super) fn resume_merge(
        &self,
        cwd: &str,
        record: GitOperationRecord,
        action: PickAction,
    ) -> Result<GitOperationOutcome> {
        if action == PickAction::Skip {
            return Ok(refused("a merge cannot skip a parent"));
        }
        let GitOperation::Merge { source } = &record.operation else {
            bail!("not a merge record");
        };
        let refs = self.history.read_refs(cwd)?.context("not a repository")?;
        let head = head_position(&refs).context("missing HEAD")?;
        let condition = self.workspace.read_condition(cwd)?;
        let worktree = git_worktree_containing(&refs.worktrees, cwd)
            .context("cannot identify the worktree")?;
        if condition.refusal.is_some()
            || self.worktree_turn_is_running(&refs, worktree)
            || head.branch != record.before.branch
        {
            return Ok(refused(
                "merge recovery requires the original worktree and an idle branch",
            ));
        }
        let backup = record
            .backup_ref
            .as_deref()
            .context("missing merge backup")?;
        let name = backup
            .strip_prefix(GIT_BACKUP_REF_PREFIX)
            .context("invalid merge backup")?;
        let marker = self.workspace.merge_marker(cwd)?;
        let clean_original = head == record.before
            && marker.is_none()
            && condition.operation_in_progress.is_none()
            && !condition.tracked_changes;
        let existing_backup = refs
            .refs
            .iter()
            .find(|entry| entry.kind == GitGraphRefKind::Backup && entry.name == name);
        match existing_backup {
            Some(entry) if entry.target == record.before.commit => (),
            None if clean_original && record.status == GitOperationStatus::Started => {
                if action == PickAction::Abort {
                    let mut unstarted = record;
                    unstarted.backup_ref = None;
                    return self.complete_abort(cwd, unstarted);
                }
                self.workspace
                    .create_ref(cwd, backup, &record.before.commit)?;
            }
            _ => return Ok(refused("the journal backup is missing or changed")),
        }
        if let Some(marker) = marker {
            if marker != *source
                || head != record.before
                || condition.operation_in_progress.as_deref() != Some("merge")
            {
                return Ok(refused("another operation owns the worktree"));
            }
            return self.run_merge(cwd, record, Some(action));
        }
        if clean_original {
            return match action {
                PickAction::Abort => self.complete_abort(cwd, record),
                PickAction::Continue if record.status == GitOperationStatus::Started => {
                    self.run_merge(cwd, record, None)
                }
                _ => Ok(refused("the recorded merge is no longer active")),
            };
        }
        if action == PickAction::Continue
            && condition.operation_in_progress.is_none()
            && !condition.tracked_changes
            && self.workspace.merge_completed(
                cwd,
                &record.before.commit,
                source,
                &merge_receipt(&record),
            )?
        {
            return self.finish_merge_record(cwd, record, head);
        }
        Ok(refused("the worktree changed after the merge started"))
    }

    fn run_merge(
        &self,
        cwd: &str,
        mut record: GitOperationRecord,
        recovery: Option<PickAction>,
    ) -> Result<GitOperationOutcome> {
        let GitOperation::Merge { source } = &record.operation else {
            bail!("not a merge record");
        };
        if recovery.is_none() {
            let condition = self.workspace.read_condition(cwd)?;
            if self.position(cwd)? != record.before
                || condition.refusal.is_some()
                || condition.tracked_changes
                || condition.operation_in_progress.is_some()
            {
                return Ok(refused("the worktree changed before merging"));
            }
        }
        let receipt = merge_receipt(&record);
        let result = match recovery {
            Some(action) => self.workspace.finish_merge(cwd, action, &receipt),
            None => self.workspace.merge(cwd, source, &receipt),
        };
        let head = self.position(cwd)?;
        let marker = self.workspace.merge_marker(cwd)?;
        match result {
            Ok(())
                if recovery == Some(PickAction::Abort)
                    && head == record.before
                    && marker.is_none() =>
            {
                self.complete_abort(cwd, record)
            }
            Ok(())
                if head.branch == record.before.branch
                    && marker.is_none()
                    && self.workspace.merge_completed(
                        cwd,
                        &record.before.commit,
                        source,
                        &receipt,
                    )? =>
            {
                self.finish_merge_record(cwd, record, head)
            }
            Err(error) if head == record.before && marker.as_ref() == Some(source) => {
                record.status = GitOperationStatus::Paused;
                record.error = Some(format!("{error:#}"));
                self.journal.append(cwd, &record)?;
                Ok(GitOperationOutcome::Paused { record })
            }
            Err(error) if recovery.is_none() && head == record.before && marker.is_none() => {
                record.status = GitOperationStatus::Failed;
                record.finished_at = Some((self.stamp)().0);
                record.error = Some(format!("{error:#}"));
                self.journal.append(cwd, &record)?;
                Ok(GitOperationOutcome::Failed { record })
            }
            _ => Ok(refused("cannot verify the recorded merge result")),
        }
    }

    fn finish_merge_record(
        &self,
        cwd: &str,
        mut record: GitOperationRecord,
        head: GitHeadPosition,
    ) -> Result<GitOperationOutcome> {
        record.after = head;
        record.status = GitOperationStatus::Done;
        record.finished_at = Some((self.stamp)().0);
        record.error = None;
        self.journal.append(cwd, &record)?;
        self.prune_backups(cwd, record.started_at);
        Ok(GitOperationOutcome::Done { record })
    }
}

fn merge_receipt(record: &GitOperationRecord) -> String {
    format!("akra-merge-{}", record.op_id)
}
