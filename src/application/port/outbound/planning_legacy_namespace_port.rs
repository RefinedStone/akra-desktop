//! 구형 planning 저장 경로의 읽기 전용 메타데이터 조회 경계이다.

use std::path::Path;

use anyhow::Result;

pub use crate::application::port::planning_recovery_contract::PlanningRecoveryResponse;

pub trait PlanningLegacyNamespacePort: Send + Sync {
    /// Git과 경로 메타데이터만 읽는다. DB 열기, 표식 생성, 파일 변경은 허용하지 않는다.
    fn inspect(&self, workspace: &Path) -> Result<PlanningRecoveryResponse>;
}
