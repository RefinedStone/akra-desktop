//! 저장소 상태를 바꾸지 않는 planning 복구 진단의 입구 계약이다.

use std::path::Path;

use anyhow::Result;

pub use crate::application::port::planning_recovery_contract::PlanningRecoveryResponse;

pub trait PlanningRecoveryPort: Send + Sync {
    /// 구형 경로의 메타데이터만 검사한다. DB를 열거나 저장소를 초기화하지 않는다.
    fn diagnose(&self, workspace: &Path) -> Result<PlanningRecoveryResponse>;
}
