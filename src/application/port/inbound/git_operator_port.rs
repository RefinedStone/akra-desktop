use anyhow::Result;

use crate::domain::git_protection::{GitLeasePreview, GitProtectedDestination};

/// 명시적으로 검토한 보호 목록의 변경이다. CLI 와 Desktop 은 같은 서비스에 요청한다.
pub enum GitProtectionChange {
    Review,
    Add(String),
    Remove(String),
}

pub trait GitOperatorPort: Send + Sync {
    fn destination(&self, cwd: &str, remote: &str) -> Result<GitProtectedDestination>;
    fn edit(
        &self,
        cwd: &str,
        seen: &GitProtectedDestination,
        change: GitProtectionChange,
    ) -> Result<()>;
    fn plan(&self, cwd: &str, remote: &str, branch: &str) -> Result<GitLeasePreview>;
    fn execute(&self, cwd: &str, preview: &GitLeasePreview) -> Result<()>;
    fn group_publication(&self, cwd: &str, id: &str) -> Result<GitLeasePreview>;
}
