//! 복구 진단의 입구와 메타데이터 조회 경계가 공유하는 application 응답이다.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanningRecoveryResponse {
    Absent,
    Occupied(PathBuf),
    SameAsCurrentNamespace(PathBuf),
}

/// 구형 저장 경로의 DB를 현재 저장 경로로 복사한 결과이다. 원본은 어느 경우에도 바뀌지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanningLegacyImportResponse {
    Imported {
        destination: PathBuf,
        task_count: usize,
        /// 작업이 없던 기존 새 DB를 지우지 않고 옮겨 둔 경로이다.
        set_aside: Option<PathBuf>,
    },
    /// 같은 원본을 이미 가져왔다. 아무것도 바꾸지 않았다.
    AlreadyImported { destination: PathBuf },
}
