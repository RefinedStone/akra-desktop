//! 맡긴 일의 kernel 쪽 조립이다 (plan 65 C5). 명령은 저장 명령 서비스가, 조회는 Gateway 와 명령 전용 kernel 이 쓴다.
use std::sync::Arc;

use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::git::parallel_mode_runtime::GitParallelModeRuntimeAdapter;
use crate::application::service::handed_work::HandedWorkService;
use crate::kernel_protocol::KernelQueryAnswer;

pub(crate) fn build() -> HandedWorkService {
    let store = Arc::new(SqlitePlanningAuthorityAdapter::new());
    HandedWorkService::new(
        store.clone(),
        store,
        Arc::new(GitParallelModeRuntimeAdapter::new()),
    )
}

/// 읽지 못하면 `work` 를 비운다. 부르는 쪽은 그것을 시작하지 않은 것으로 읽지 않는다.
pub(crate) fn query(workspace: &str, attempt_id: &str) -> KernelQueryAnswer {
    KernelQueryAnswer::HandedWork {
        attempt_id: attempt_id.to_owned(),
        work: build().look(workspace, attempt_id).ok(),
    }
}
