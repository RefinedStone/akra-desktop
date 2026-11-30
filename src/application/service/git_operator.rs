use std::sync::Arc;

use anyhow::{Result, bail, ensure};

use crate::application::port::inbound::git_operator_port::{GitOperatorPort, GitProtectionChange};
use crate::application::port::outbound::git_operation_journal_port::GitOperationJournalPort;
use crate::application::port::outbound::git_operator_repository_port::GitOperatorRepositoryPort;
use crate::domain::git_operation::{GitOperation, GitOperationStatus, same_git_worktree_path};
use crate::domain::git_protection::{GitLeasePreview, GitProtectedDestination, validate_rule};

/// 보호 규칙의 변경, 검토한 lease push, 완료한 로컬 그룹의 게시 자격을 판정한다.
pub struct GitOperatorService {
    repository: Arc<dyn GitOperatorRepositoryPort>,
    journal: Arc<dyn GitOperationJournalPort>,
}

impl GitOperatorService {
    pub fn new(
        repository: Arc<dyn GitOperatorRepositoryPort>,
        journal: Arc<dyn GitOperationJournalPort>,
    ) -> Self {
        Self {
            repository,
            journal,
        }
    }
}

impl GitOperatorPort for GitOperatorService {
    fn destination(&self, cwd: &str, remote: &str) -> Result<GitProtectedDestination> {
        self.repository.read_destination(cwd, remote)
    }

    fn edit(
        &self,
        cwd: &str,
        seen: &GitProtectedDestination,
        change: GitProtectionChange,
    ) -> Result<()> {
        let mut next = seen.policy.clone();
        match change {
            GitProtectionChange::Review => next.reviewed = true,
            GitProtectionChange::Add(rule) => {
                validate_rule(&rule)?;
                if !next.rules.contains(&rule) {
                    next.rules.push(rule.clone());
                }
                next.disabled_automatic.retain(|name| name != &rule);
            }
            GitProtectionChange::Remove(rule) => {
                validate_rule(&rule)?;
                ensure!(
                    next.rules.contains(&rule) || seen.automatic.contains(&rule),
                    "rule does not exist"
                );
                next.rules.retain(|name| name != &rule);
                if seen.automatic.contains(&rule) && !next.disabled_automatic.contains(&rule) {
                    next.disabled_automatic.push(rule);
                }
            }
        }
        self.repository.save_policy(cwd, seen, &next)
    }

    fn plan(&self, cwd: &str, remote: &str, branch: &str) -> Result<GitLeasePreview> {
        let destination = self.repository.read_destination(cwd, remote)?;
        destination.policy.check(branch, &destination.automatic)?;
        self.repository.preview_push(cwd, destination, branch)
    }

    fn execute(&self, cwd: &str, preview: &GitLeasePreview) -> Result<()> {
        preview
            .destination
            .policy
            .check(&preview.branch, &preview.destination.automatic)?;
        self.repository.execute_push(cwd, preview)
    }

    fn group_publication(&self, cwd: &str, id: &str) -> Result<GitLeasePreview> {
        let record = self
            .journal
            .load(cwd)?
            .into_iter()
            .find(|record| record.op_id == id && same_git_worktree_path(&record.worktree, cwd))
            .ok_or_else(|| anyhow::anyhow!("no such group in this worktree"))?;
        ensure!(
            record.status == GitOperationStatus::Done && record.undone_by.is_none(),
            "group is unfinished or undone"
        );
        let GitOperation::Realign {
            publish: Some(destination),
            ..
        } = record.operation
        else {
            bail!("no publication step in this group");
        };
        let preview = self.plan(cwd, "origin", &destination.branch)?;
        ensure!(
            preview.local_branch == format!("refs/heads/{}", destination.branch)
                && record.after.branch.as_deref() == Some(destination.branch.as_str())
                && preview.local_sha == record.after.commit
                && preview.destination.url == destination.url,
            "local group result or remote changed"
        );
        ensure!(
            preview.remote_sha != preview.local_sha,
            "remote already has the local group result; nothing to retry"
        );
        ensure!(
            preview.remote_sha == destination.sha,
            "remote SHA no longer matches the group preview; did not publish"
        );
        Ok(preview)
    }
}

#[cfg(test)]
mod tests;
