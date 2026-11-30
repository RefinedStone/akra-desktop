//! 복구 진단의 입구와 메타데이터 조회 경계가 공유하는 application 응답이다.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanningRecoveryResponse {
    Absent,
    Occupied(PathBuf),
    SameAsCurrentNamespace(PathBuf),
}
