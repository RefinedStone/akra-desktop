use anyhow::Result;

use crate::domain::git_protection::{
    GitLeasePreview, GitProtectedDestination, ProtectedBranchPolicy,
};

/// Git 원격 조회/쓰기와 사용자 전용 보호 설정의 I/O 경계이다.
pub trait GitOperatorRepositoryPort: Send + Sync {
    fn read_destination(&self, cwd: &str, remote: &str) -> Result<GitProtectedDestination>;
    /// 원격과 자동 보호 목록, 기존 policy 가 모두 seen 과 같을 때만 저장한다.
    fn save_policy(
        &self,
        cwd: &str,
        seen: &GitProtectedDestination,
        next: &ProtectedBranchPolicy,
    ) -> Result<()>;
    fn preview_push(
        &self,
        cwd: &str,
        destination: GitProtectedDestination,
        branch: &str,
    ) -> Result<GitLeasePreview>;
    /// 로컬/원격 관측을 다시 확인하고 정책 잠금 안에서 검토한 policy 와 exact lease 를 적용한다.
    fn execute_push(&self, cwd: &str, preview: &GitLeasePreview) -> Result<()>;
}
