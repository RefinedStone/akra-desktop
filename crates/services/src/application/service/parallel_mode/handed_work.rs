//! 맡긴 일을 배정할 때, 받은 조건을 slot 요청에 싣는다 (plan 65 C5, #4450). 다른 작업의 요청은 그대로이다.
use super::ParallelModeService;
use crate::domain::handed_work::HandedWorkFailure;
use crate::domain::parallel_mode::ParallelModeSlotLeaseRequest;

/// `pool::start_commit` 의 거절은 모두 이 말로 시작한다. slot 을 잡기 전이라 다른 것은 바뀌지 않았다.
const START_COMMIT_REFUSED: &str = "start commit ";

impl ParallelModeService {
    pub(super) fn with_handed_work_terms(
        &self,
        workspace: &str,
        request: ParallelModeSlotLeaseRequest,
    ) -> Result<ParallelModeSlotLeaseRequest, String> {
        let Some(work) = self
            .planning_authority
            .handed_work_for_task(workspace, &request.task_id)
            .map_err(|error| format!("handed work terms are unavailable: {error}"))?
        else {
            return Ok(request);
        };
        let branch = self
            .parallel_runtime
            .integration_branch_for_workspace(workspace)?;
        if branch != work.terms.base_branch {
            self.fail_handed_work(
                workspace,
                &request.task_id,
                HandedWorkFailure::BaseBranchChanged,
            )?;
            return Err(format!(
                "handed work was refused: the integration branch is now `{branch}`, not `{}`",
                work.terms.base_branch
            ));
        }
        Ok(match work.terms.start_commit_sha {
            Some(start) => request.with_start_commit_sha(start),
            None => request,
        })
    }

    /// 시작 커밋을 쓰지 못한 배정은 같은 까닭으로 늘 실패한다. 그 시도를 끝내고 다시 배정하지 않는다. slot 이
    /// 없거나 원격을 읽지 못한 것처럼 지나가는 까닭이면 그대로 기다린다.
    pub(super) fn settle_refused_start_commit(
        &self,
        workspace: &str,
        task_id: &str,
        error: String,
    ) -> String {
        if !error.starts_with(START_COMMIT_REFUSED) {
            return error;
        }
        match self.fail_handed_work(
            workspace,
            task_id,
            HandedWorkFailure::StartCommitUnavailable,
        ) {
            Ok(()) => error,
            Err(store) => format!("{error} / {store}"),
        }
    }

    fn fail_handed_work(
        &self,
        workspace: &str,
        task_id: &str,
        reason: HandedWorkFailure,
    ) -> Result<(), String> {
        self.planning_authority
            .fail_handed_work(workspace, task_id, reason)
            .map_err(|error| format!("the handed work failure could not be stored: {error}"))
    }
}
