//! 맡긴 일을 배정할 때, 받은 조건을 slot 요청에 싣는다 (plan 65 C5, #4450). 다른 작업의 요청은 그대로이다.
use super::ParallelModeService;
use crate::domain::handed_work::{HandedWorkFailure, HandedWorkTerms};
use crate::domain::parallel_mode::ParallelModeSlotLeaseRequest;
use crate::domain::project_context::rules::may_send;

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
        self.refuse_locked_work(workspace, &request.task_id, &work.terms)?;
        Ok(match work.terms.start_commit_sha {
            Some(start) => request.with_start_commit_sha(start),
            None => request,
        })
    }

    /// slot 을 만들고 봇을 띄우는 사이에도 잠글 수 있다. 할 일을 보내기 바로 앞에서 다시 본다.
    pub(super) fn validate_handed_work_start(
        &self,
        workspace: &str,
        task_id: &str,
    ) -> anyhow::Result<()> {
        let work = self
            .planning_authority
            .handed_work_for_task(workspace, task_id)?;
        let refused = work.map(|work| self.refuse_locked_work(workspace, task_id, &work.terms));
        refused.unwrap_or(Ok(())).map_err(anyhow::Error::msg)
    }

    /// 할 일의 글이 나온 프로젝트가 잠겼으면 그 시도를 끝낸다. 맡긴 쪽이 새 시도로 다시 준비한다. 잠금을 읽지 못한 때도 같다:
    /// 막힌 배정은 스스로 다시 깨지 않으므로, 기다리게 두면 까닭도 없이 멈춘다. 본 프로젝트가 없으면 읽지 않는다 (#4704).
    fn refuse_locked_work(
        &self,
        workspace: &str,
        task_id: &str,
        terms: &HandedWorkTerms,
    ) -> Result<(), String> {
        let (seen, granted) = (&terms.seen_projects, &terms.granted_projects);
        if seen.is_empty() && granted.is_empty() {
            return Ok(());
        }
        let known = self.project_context.as_ref().map(|store| store.projects());
        let reason = match known {
            Some(Ok(known)) if may_send(&known, seen, granted) => return Ok(()),
            Some(Ok(_)) => "a project that its text came from is locked".to_owned(),
            Some(Err(error)) => format!("the project locks are unavailable: {error}"),
            None => "the project locks are unavailable".to_owned(),
        };
        self.fail_handed_work(workspace, task_id, HandedWorkFailure::ProjectLocked)?;
        Err(format!("handed work was refused: {reason}"))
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

    /// 끝난 시도는 배정할 후보에서 빠진다.
    pub(super) fn handed_work_ended(&self, workspace: &str, task_id: &str) -> bool {
        let work = self
            .planning_authority
            .handed_work_for_task(workspace, task_id);
        work.is_ok_and(|work| work.is_some_and(|work| work.outcome.is_some()))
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
