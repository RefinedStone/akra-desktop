//! 구형 planning 저장 경로의 읽기 전용 메타데이터 조회 경계이다.

use std::path::Path;

use anyhow::Result;

pub use crate::application::port::planning_recovery_contract::{
    PlanningLegacyImportResponse, PlanningRecoveryResponse,
};

pub trait PlanningLegacyNamespacePort: Send + Sync {
    /// Git과 경로 메타데이터만 읽는다. DB 열기, 표식 생성, 파일 변경은 허용하지 않는다.
    fn inspect(&self, workspace: &Path) -> Result<PlanningRecoveryResponse>;

    /// 사용자가 확인한 구형 저장 경로(`source`)의 DB를 현재 저장 경로로 복사한다. 원본은 바꾸지 않는다.
    /// 호출자는 저장소 커널 잠금을 쥐고 있어야 한다.
    fn import(&self, workspace: &Path, source: &Path) -> Result<PlanningLegacyImportResponse>;
}
