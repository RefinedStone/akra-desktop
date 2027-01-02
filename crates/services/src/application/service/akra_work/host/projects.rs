//! 저장소의 표지는 장부에 적은 뒤에도 바뀐다. 다음 단계의 시작과 실제 읽기·보내기 사이에
//! 사람의 선택이나 원격이 달라지면 먼저 멈춘다. GitHub 를 기다리는 동안 장부를 잠그지 않는다.
use anyhow::{Result, ensure};

use super::{AkraWorkHost, DotThrowService, Work, WorkStage};
use crate::application::port::inbound::project_context_port::ProjectContextError;
use crate::application::port::outbound::akra_work_project_port::RepositoryIssue;
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStoreError, WorkChange};
use crate::application::service::akra_work::cycle::{Step, put_question};
use crate::application::service::akra_work::listen::Guidance;
use crate::domain::akra_work::{
    attempt::{Attempt, AttemptState},
    engine::Engine,
};

impl AkraWorkHost {
    /// 맥락의 쓰기와 예약을 지우는 사이에 꺼져도 같은 조각 id 로 다시 넣는다.
    /// 잊었거나 세대가 바뀐 조각은 새 프로젝트에 되살리지 않는다.
    pub(super) fn replay_pieces(&self) -> Result<(), AkraWorkStoreError> {
        if self.many_projects().is_none() {
            return Ok(());
        }
        let (Some(context), Some(store)) = (self.project_context(), self.store.many()) else {
            return Ok(());
        };
        for pending in store.pending_pieces()? {
            match context.put_piece(pending.request) {
                Ok(_) | Err(ProjectContextError::Stale) => store.finish_piece(&pending.id)?,
                Err(ProjectContextError::Disabled) => break,
                Err(_) => tracing::warn!("a reserved project piece is still pending"),
            }
        }
        Ok(())
    }

    pub(super) fn check_project_before_step(&self, work: &Work) -> Result<Option<Step>> {
        if work.project_id.is_none() || matches!(work.stage, WorkStage::Done | WorkStage::Stopped) {
            return Ok(None);
        }
        let mut next = work.clone();
        let (warning, step) = match self.throws.checked_project(work) {
            Ok(name) => {
                next.project = name;
                (None, Step::Moved)
            }
            Err(issue) => (Some(issue.guidance().into()), Step::AskPerson),
        };
        let blocked = warning.is_some();
        let deferred = if blocked {
            self.throws.unsent(work)?
        } else {
            vec![]
        };
        if put_question(&mut next, "repository", warning)
            || next.project != work.project
            || !deferred.is_empty()
        {
            self.store.save(
                &mut next,
                WorkChange {
                    attempts: &deferred,
                    ..Default::default()
                },
            )?;
            self.changes.send_replace(());
            return Ok(Some(step));
        }
        Ok(blocked.then_some(Step::Idle))
    }

    /// 준비한 입력은 이 단계의 일과 잠금 상태가 같을 때만 내보낸다.
    pub(super) fn project_check<'a>(
        &'a self,
        before: &'a Work,
    ) -> impl Fn(&Work) -> Result<()> + 'a {
        let locks = self.throws.projects.get().map(|p| p.lock_changes());
        move |work| {
            ensure!(
                before.id == work.id
                    && before.revision == work.revision
                    && before.project_id == work.project_id
                    && before.repository == work.repository,
                AkraWorkStoreError::Stale
            );
            self.throws.verify_project(work)?;
            ensure!(
                locks == self.throws.projects.get().map(|p| p.lock_changes()),
                AkraWorkStoreError::Stale
            );
            Ok(())
        }
    }
}

impl DotThrowService {
    /// V3의 로컬 실행만 호출 전에 Sending에서 Thrown으로 바꾼다. dot의 Sending과
    /// 이미 나간 Thrown은 수신 여부를 모르므로 이 방법으로 자리를 놓지 않는다.
    fn unsent(&self, work: &Work) -> Result<Vec<Attempt>> {
        let attempts = self.store.attempts(Some(&work.id))?;
        Ok(attempts
            .into_iter()
            .filter(|a| a.engine == Engine::Codex && a.state == AttemptState::Sending)
            .map(|mut a| {
                a.state = AttemptState::Deferred;
                a
            })
            .collect())
    }

    fn checked_project(&self, work: &Work) -> Result<String, RepositoryIssue> {
        let key = work
            .project_id
            .as_ref()
            .ok_or(RepositoryIssue::ProjectUnavailable)?;
        let repo = work.repository.as_ref().ok_or(RepositoryIssue::NoFolder)?;
        let projects = self
            .projects
            .get()
            .ok_or(RepositoryIssue::ProjectUnavailable)?;
        let (name, found) = projects.resolve(key, Some(repo))?;
        if &found != repo {
            return Err(RepositoryIssue::Changed);
        }
        Ok(name)
    }

    pub(in crate::application::service::akra_work) fn verify_project(
        &self,
        work: &Work,
    ) -> Result<()> {
        if work.project_id.is_none() {
            return Ok(());
        }
        let checked = self.checked_project(work);
        let mut latest = self
            .store
            .work(&work.id)?
            .ok_or(AkraWorkStoreError::Stale)?;
        ensure!(
            !matches!(latest.stage, WorkStage::Stopped | WorkStage::Done)
                && latest.project_id == work.project_id
                && latest.repository == work.repository
                && latest.revision == work.revision
                && latest.project == work.project,
            AkraWorkStoreError::Stale
        );
        let issue = match checked {
            Ok(name) if name == work.project => return Ok(()),
            Ok(_) => RepositoryIssue::Changed,
            Err(issue) => issue,
        };
        let deferred = self.unsent(&latest)?;
        if put_question(&mut latest, "repository", Some(issue.guidance().into()))
            || !deferred.is_empty()
        {
            self.store.save(
                &mut latest,
                WorkChange {
                    attempts: &deferred,
                    ..Default::default()
                },
            )?;
        }
        Err(issue.into())
    }
}
