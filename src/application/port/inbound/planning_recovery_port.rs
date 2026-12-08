//! 구형 planning 저장 경로의 복구 진단과 명시적 가져오기의 입구 계약이다.

use std::path::Path;

use anyhow::Result;

pub use crate::application::port::planning_recovery_contract::{
    PlanningLegacyImportResponse, PlanningRecoveryResponse,
};

pub trait PlanningRecoveryPort: Send + Sync {
    /// 구형 경로의 메타데이터만 검사한다. DB를 열거나 저장소를 초기화하지 않는다.
    fn diagnose(&self, workspace: &Path) -> Result<PlanningRecoveryResponse>;

    /// 사용자가 확인한 구형 경로의 DB를 현재 경로로 복사한다. 호출자는 저장소 커널 잠금을 쥐고 있어야 한다.
    fn import_legacy(
        &self,
        workspace: &Path,
        source: &Path,
    ) -> Result<PlanningLegacyImportResponse>;
}
