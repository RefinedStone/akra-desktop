//! 순환 (`PlanService`, `CycleService`) 을 부르는 곳이다 (plan 65 C4, #4449). 부르는 때는 본 것을 적은 뒤, 사람이 말한 뒤, 켜졌을 때, 순환이
//! 정한 시각, 예산이 끝나는 시각뿐이다: 장부를 돌아가며 읽지 않는다. 일마다 하나씩 돌므로 오래 걸리는 검토가 다른 일과 보기를
//! 막지 않는다.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::sync::watch;

use super::AkraWorkHost;
use super::observe::wait_for;
use super::plan::StopOnDrop;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort;
use crate::application::port::outbound::akra_work_kernel_port::AkraWorkKernelPort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::service::akra_work::SpecialistService;
use crate::application::service::akra_work::cycle::{
    CycleService, Step,
    admission::{self, Admission},
    close_rest, needs_step, tell_failure,
};
use crate::application::service::akra_work::hand_over::HandOverService;
use crate::application::service::akra_work::look::{LookWake, next_deadline};
use crate::application::service::akra_work::review::{ReviewPolicy, ReviewService};
use crate::domain::akra_work::attempt::{Attempt, AttemptState};
use crate::domain::akra_work::share::Limits;
use crate::domain::akra_work::{Work, WorkStage};

/// 이만큼 쉬지 않고 이어지면 잘못된 되풀이로 본다. 한 번에 이어지는 일은 조각 하나에 열 번이 안 된다.
const MAX_MOVES: usize = 50;
const MIN_WAIT_MS: i64 = 1_000;
const MINUTE_MS: i64 = 60_000;
/// 이만큼 거듭 읽지 못하면 사람에게 알린다.
const TOLD_FAILURES: usize = 3;

/// 순환을 켰을 때만 있다. 장부, dot, GitHub 은 호스트의 것을 쓴다.
pub struct CycleConnection {
    pub bot: Arc<dyn AkraWorkBotPort>,
    /// 던지기와 같은 것이다.
    pub settings: Arc<dyn EngineSettingsPort>,
    pub kernel: Arc<dyn AkraWorkKernelPort>,
}

/// 일의 id 마다 도는 것 하나이다.
#[derive(Default)]
pub(super) struct Cycles {
    admission: Arc<Admission>,
    running: Mutex<BTreeMap<String, Cycle>>,
    /// 켜진 뒤에 아직 장부에서 일을 찾지 못했다.
    finding: AtomicBool,
}

struct Cycle {
    /// 호스트가 없어지면 이것도 없어지고, 도는 것이 끝난다.
    wake: watch::Sender<()>,
    /// 돌고 있거나 다시 부를 시각이 있다. 예산이 끝나는 시각은 아니다: 그때 하는 것은 장부에 적는 것뿐이고, 꺼져 있었으면 켜질
    /// 때 적는다. 하루까지 Gateway 의 유휴 종료와 교체를 막지 않는다.
    busy: bool,
    /// 지금 부르는 기획을 멈추는 표시이다. 부를 때마다 새것이다: 껐다가 바로 켜도 앞의 것은 멈춘 채이다.
    cancel: Arc<AtomicBool>,
    /// 설정 변경은 기획만, 한 일을 그만둘 때에는 그 일의 검토까지 멈춘다.
    execution: Arc<AtomicBool>,
}

impl Cycles {
    pub(super) fn busy(&self) -> bool {
        let cycles = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        self.finding.load(Ordering::Acquire) || cycles.values().any(|cycle| cycle.busy)
    }

    /// 처음이면 부르는 신호를 받을 쪽을 준다. 도는 중이면 끝난 뒤에 한 번 더 본다.
    fn wake(&self, work_id: &str) -> Option<watch::Receiver<()>> {
        let mut cycles = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cycle) = cycles.get_mut(work_id) {
            cycle.busy = true;
            cycle.wake.send_replace(());
            return None;
        }
        let (wake, woken) = watch::channel(());
        let cycle = Cycle {
            wake,
            busy: true,
            cancel: Arc::default(),
            execution: Arc::default(),
        };
        cycles.insert(work_id.into(), cycle);
        Some(woken)
    }

    fn wake_waiters(&self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let mut cycles = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        for id in ids {
            if let Some(cycle) = cycles.get_mut(&id) {
                cycle.busy = true;
                cycle.wake.send_replace(());
            }
        }
    }

    /// 설정을 읽기 전에 부른다. 그 뒤에 바뀐 설정은 이 표시로 온다.
    fn begin(&self, work_id: &str) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
        let execution = Arc::<AtomicBool>::default();
        let cancel = Arc::<AtomicBool>::default();
        let mut cycles = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cycle) = cycles.get_mut(work_id) {
            cycle.cancel = cancel.clone();
            cycle.execution = execution.clone();
        }
        (cancel, execution)
    }

    pub(super) fn stop_work(&self, work_id: &str) {
        let cycles = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cycle) = cycles.get(work_id) {
            cycle.cancel.store(true, Ordering::Release);
            cycle.execution.store(true, Ordering::Release);
            cycle.wake.send_replace(());
        }
    }

    /// 앞의 설정으로 부르던 기획을 멈춘다. 만들기와 검토는 멈추지 않는다: 다음 호출이 설정을 다시 읽는다.
    pub(super) fn stop_planning(&self) {
        let cycles = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        for cycle in cycles.values() {
            cycle.cancel.store(true, Ordering::Release);
        }
    }

    /// 그 사이에 부른 것이 있으면 아직 쉬는 것이 아니다.
    fn rest(&self, work_id: &str, woken: &watch::Receiver<()>, again: bool) {
        let mut cycles = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cycle) = cycles.get_mut(work_id) {
            cycle.busy = again || woken.has_changed().unwrap_or(false);
        }
    }
}

impl AkraWorkHost {
    /// 이미 나간 것은 상한을 낮춰도 중단하지 않는다. 다음 배정부터 새 값을 쓴다.
    pub fn set_work_limits(&self, limits: Limits) {
        let waiting = self.cycles.admission.set_limits(limits);
        self.cycles.wake_waiters(waiting);
    }

    pub fn waiting_for_place(&self, id: &str) -> bool {
        self.cycles.admission.waiting(id)
    }

    /// 켜졌을 때 한 번 모든 일을 찾는다. 장부를 읽지 못하면 다시 읽는다: 아직 시도가 없는 일은 보는 쪽도 깨우지 않는다.
    pub(super) fn find_cycles(self: &Arc<Self>) {
        if !self.has_steps() {
            return;
        }
        self.cycles.finding.store(true, Ordering::Release);
        tokio::spawn(find(Arc::downgrade(self)));
    }

    /// 끝나지 않은 모든 일의 다음을 보게 한다. 장부를 읽었는지 답한다.
    pub(super) fn start_cycles(self: &Arc<Self>) -> bool {
        if !self.has_steps() {
            return true;
        }
        let read = || -> Result<_> {
            if self.many_projects().is_some()
                && let Some(store) = self.store.many()
            {
                let view = store.snapshot(0)?;
                if self.planner.get().is_some()
                    && self.cycles.admission.first_plans(&view, (self.now)())
                {
                    self.changes.send_replace(());
                }
                return Ok((view.works, view.attempts));
            }
            Ok((self.store.works()?, self.store.attempts(None)?))
        };
        match read() {
            Ok((works, attempts)) => {
                for work in works.iter().filter(|work| self.has_step(work, &attempts)) {
                    self.start_cycle(&work.id);
                }
                true
            }
            Err(error) => {
                tracing::warn!(%error, "the akra works are not read");
                false
            }
        }
    }

    /// 이 일의 다음을 보게 한다. 기다리지 않는다.
    pub(super) fn start_cycle(self: &Arc<Self>, work_id: &str) {
        if !self.has_steps() {
            return;
        }
        if let Some(woken) = self.cycles.wake(work_id) {
            tokio::spawn(run(Arc::downgrade(self), work_id.to_owned(), woken));
        }
    }

    fn has_steps(&self) -> bool {
        self.cycle.is_some() || self.planner.get().is_some()
    }

    fn has_step(&self, work: &Work, attempts: &[Attempt]) -> bool {
        match work.stage {
            WorkStage::Deciding => self.planner.get().is_some(),
            WorkStage::Done | WorkStage::Stopped if work.project_id.is_some() => {
                needs_step(work, attempts)
            }
            _ => self.cycle.is_some() && needs_step(work, attempts),
        }
    }

    /// 자리가 없으면 오류나 실패가 아니다. 장부에 적지 않고 마감과 자리 반환을 기다린다.
    fn scheduled(
        self: &Arc<Self>,
        id: &str,
        cancel: &AtomicBool,
        execution: &AtomicBool,
    ) -> Result<(Step, Option<i64>)> {
        let queue = &self.cycles.admission;
        if self.throws.projects.get().is_none() {
            return self.step(id, cancel, execution);
        }
        let waited = queue.waiting(id);
        let run = || self.step(id, cancel, execution);
        let result = if self.many_projects().is_some() {
            let owner = self.clone();
            queue.run(run, move |ids| owner.cycles.wake_waiters(ids))
        } else {
            run()
        };
        let blocked = result.as_ref().is_err_and(admission::full);
        let ready = queue.finish(self.store.as_ref(), id, blocked)?;
        self.cycles.wake_waiters(ready);
        if waited != blocked {
            self.changes.send_replace(());
        }
        if blocked {
            let step = result
                .as_ref()
                .err()
                .and_then(|error| error.downcast_ref::<admission::RetryAt>())
                .map_or(Step::Idle, |retry| Step::Again { at: retry.0 });
            let work = self.store.work(id)?.context("akra_work_missing")?;
            let now = (self.now)();
            let warning = work.budget.until.saturating_sub(5 * MINUTE_MS);
            if now < warning {
                return Ok((step, Some(warning)));
            }
            if work.budget.can_send(now)
                && !matches!(work.stage, WorkStage::Done | WorkStage::Stopped)
            {
                self.tell_wait(&work, warning, now)?;
            }
            return Ok((step, Some(work.budget.until)));
        }
        result
    }

    /// 기다리는 동안 마감이 가까워졌다. 재시작해도 같은 마감의 알림을 거듭 적지 않는다.
    fn tell_wait(&self, work: &Work, warning: i64, now: i64) -> Result<()> {
        use crate::application::port::outbound::akra_work_store_port::WorkChange;
        use crate::domain::akra_work::{Said, Speaker};
        let text = "다른 프로젝트의 일이 끝나기를 기다리고 있습니다. 남은 시간이 5분 이내입니다.";
        if self.store.said(0)?.iter().any(|s| {
            s.who == Speaker::Akra
                && s.text == text
                && s.at >= warning
                && s.work_id.as_ref() == Some(&work.id)
        }) {
            return Ok(());
        }
        let said = Said {
            who: Speaker::Akra,
            number: 0,
            text: text.into(),
            at: now,
            work_id: Some(work.id.clone()),
            answers: vec![],
            read_pieces: vec![],
            project_candidates: vec![],
            project_id: None,
            question_number: None,
            workspace: None,
        };
        let change = WorkChange {
            said: Some(&said),
            ..Default::default()
        };
        self.store.save(&mut work.clone(), change)?;
        self.changes.send_replace(());
        Ok(())
    }

    /// 다음 하나를 하고, 예산이 끝나는 시각도 준다. 네트워크와 모델을 기다린다.
    fn step(
        &self,
        work_id: &str,
        cancel: &AtomicBool,
        execution: &AtomicBool,
    ) -> Result<(Step, Option<i64>)> {
        let read = || self.store.work(work_id)?.context("akra_work_missing");
        let before = read()?;
        let attempts = self.store.attempts(Some(work_id))?;
        if !self.has_step(&before, &attempts) {
            return Ok((Step::Idle, None));
        }
        if matches!(before.stage, WorkStage::Done | WorkStage::Stopped) {
            // 한 일은 호출이 돌아온 뒤에야 이 길에 들어온다. kernel은 같은 id로 끝을 따로 확인한다.
            let kernel = self.cycle.as_ref().map(|c| c.kernel.as_ref());
            let closed = close_rest(
                self.store.as_ref(),
                &before,
                &attempts,
                kernel,
                (self.now)(),
            )?;
            if closed == Step::Moved {
                self.changes.send_replace(());
            }
            return Ok((closed, None));
        }
        if let Some(step) = self.check_project_before_step(&before)? {
            return Ok((step, None));
        }
        if before.stage == WorkStage::Deciding {
            return Ok((self.plan(&before, cancel)?, None));
        }
        let connection = self.cycle.as_ref().context("akra_cycle_off")?;
        if self.waits_for_codex(connection.bot.as_ref(), connection.settings.as_ref()) {
            return Ok((Step::Idle, None));
        }
        self.look_late(&before, &attempts);
        let work = read()?;
        let github = self.look.pull_port(&work)?;
        // 합칠 브랜치는 일을 시작할 때 사람의 설정에서 정한 것이다. PR 이나 봇의 말에서 읽지 않는다.
        let policy = ReviewPolicy {
            enabled: true,
            development_branch: work.repository.as_ref().map(|it| it.base_branch.0.clone()),
            integration_branch: None,
        };
        let service = CycleService {
            review: ReviewService {
                specialist: SpecialistService {
                    dots: Some(self.throws.as_ref()),
                    ledger: self.store.as_ref(),
                    bot: connection.bot.as_ref(),
                    check_project: Some(&self.project_check(&work)),
                },
                github: github.as_ref(),
                settings: connection.settings.as_ref(),
                policy: &policy,
            },
            codex: HandOverService {
                cancel: execution,
                ledger: self.store.as_ref(),
                settings: connection.settings.as_ref(),
                kernel: connection.kernel.as_ref(),
                dots: &self.throws,
            },
            now: self.now.as_ref(),
            unchanged: &|builder| self.unchanged(&work, builder),
        };
        let step = service.step(work_id, execution);
        // 오류 앞에 적은 것도 있을 수 있다.
        let latest = read()?;
        if latest.version != before.version {
            self.changes.send_replace(());
        }
        let ended = matches!(latest.stage, WorkStage::Done | WorkStage::Stopped);
        Ok((step?, (!ended).then_some(latest.budget.until)))
    }

    /// 마지막 마감이 지난 시도는 보는 쪽이 스스로 보지 않는다. 그 뒤에 온 새 커밋을 여기서 안다. 읽지 못하면 앞에서 본 것으로
    /// 정한다.
    fn look_late(&self, work: &Work, attempts: &[Attempt]) {
        for attempt in attempts {
            if !self.look.watches(work, attempt)
                || attempt.state == AttemptState::Passed
                || next_deadline(attempt, (self.now)()).is_some()
            {
                continue;
            }
            let looked = self
                .look
                .look(&work.id, &attempt.id, &work.project, LookWake::Person);
            if let Err(error) = looked {
                tracing::warn!(%error, attempt = %attempt.id, "the attempt is not observed");
            }
        }
    }

    /// `cycle::Unchanged` 의 답이다. 글이나 저장한 경로를 믿지 않고 폴더에서 저장소를 다시 읽는다.
    fn unchanged(&self, work: &Work, builder: Option<&Attempt>) -> Result<bool> {
        let Some(repository) = &work.repository else {
            return Ok(false);
        };
        let (project, found) = if work.project_id.is_some() {
            self.throws.verify_project(work)?;
            (work.project.clone(), repository.clone())
        } else {
            (self.repository)(&repository.workspace.0)?
        };
        // GitHub 을 읽는 동안 사람이 그만두거나 계정을 바꿀 수 있다.
        let latest = self.store.work(&work.id)?.context("akra_work_missing")?;
        let account = self.look.account();
        Ok(super::guard::authorized(
            self.store.as_ref(),
            &latest,
            (self.now)(),
            self.throws.chosen_dot().ok().as_deref(),
            self.throws.watch_code.get().map(|c| c.as_ref()),
        ) && project == work.project
            && found == *repository
            && latest.repository == work.repository
            && !matches!(latest.stage, WorkStage::Done | WorkStage::Stopped)
            && builder.is_none_or(|builder| {
                let thrown_by = builder.throw.as_ref().map(|throw| &throw.account);
                thrown_by.is_none_or(|thrown_by| account.as_ref() == Some(thrown_by))
                    && latest.chunks.iter().any(|chunk| {
                        chunk.attempt_id.as_ref() == Some(&builder.id)
                            && chunk.revision == builder.revision
                    })
            }))
    }
}

/// 거듭 실패할 때 다시 부르는 간격이다. 다 쓰면 다음 사건이나 사람의 말을 기다린다.
fn retry_after(failures: usize) -> Option<i64> {
    match failures {
        0..=3 => Some(MINUTE_MS),
        4..=12 => Some(5 * MINUTE_MS),
        _ => None,
    }
}

async fn find(host: Weak<AkraWorkHost>) {
    let mut failures = 0;
    loop {
        let Some(owner) = host.upgrade() else { return };
        let found = tokio::task::spawn_blocking(move || owner.start_cycles()).await;
        failures += 1;
        match retry_after(failures) {
            Some(after) if !found.unwrap_or(false) => {
                tokio::time::sleep(Duration::from_millis(after as u64)).await;
            }
            _ => break,
        }
    }
    if let Some(owner) = host.upgrade() {
        owner.cycles.finding.store(false, Ordering::Release);
    }
}

async fn run(host: Weak<AkraWorkHost>, work_id: String, mut woken: watch::Receiver<()>) {
    let (mut moves, mut failures) = (0, 0);
    loop {
        let Some(owner) = host.upgrade() else { return };
        woken.mark_unchanged();
        let (worker, id) = (owner.clone(), work_id.clone());
        let (cancel, execution) = owner.cycles.begin(&work_id);
        let stop = (StopOnDrop(cancel.clone()), StopOnDrop(execution.clone()));
        let began = (owner.now)();
        let stepped = tokio::task::spawn_blocking(move || {
            let stepped = worker.scheduled(&id, &cancel, &execution);
            match &stepped {
                Ok(_) => failures = 0,
                Err(error) => {
                    failures += 1;
                    tracing::warn!(error = %format!("{error:#}"), work = %id, failures, "the akra cycle did not go on");
                    if failures == TOLD_FAILURES && tell_failure(worker.store.as_ref(), &id).is_ok()
                    {
                        worker.changes.send_replace(());
                    }
                }
            }
            (stepped.ok(), failures)
        })
        .await;
        drop(stop);
        let now = (owner.now)();
        // 도중에 멈춘 것 (panic) 도 실패이다.
        let (stepped, failed) = stepped.unwrap_or((None, failures + 1));
        failures = failed;
        let (again, ends) = match stepped {
            // 물음을 적었으면 다시 부른다. 같은 물음은 다시 적지 않으므로 기다리지 않는 다른 조각으로 간다.
            Some((Step::Moved | Step::AskPerson, _)) if moves < MAX_MOVES => {
                moves += 1;
                continue;
            }
            Some((Step::Moved | Step::AskPerson, ends)) => {
                tracing::warn!(work = %work_id, "the akra cycle does not settle");
                (Some(now + MINUTE_MS), ends)
            }
            Some((Step::Again { at }, ends)) => (Some(at), ends),
            Some((Step::Idle, ends)) => (None, ends),
            None => (retry_after(failures).map(|after| now + after), None),
        };
        moves = 0;
        owner.cycles.rest(&work_id, &woken, again.is_some());
        drop(owner);
        let wait = wake_after(began, now, again, ends);
        tokio::select! {
            changed = woken.changed() => {
                if changed.is_err() { return; }
            }
            () = wait_for(wait.map(|left| Duration::from_millis(left as u64))) => {}
        }
    }
}

fn wake_after(began: i64, now: i64, again: Option<i64>, ends: Option<i64>) -> Option<i64> {
    [
        again.map(|at| at.saturating_sub(now).max(MIN_WAIT_MS)),
        // step 안에서 마감을 넘겼으면 한 번 더 읽는다. 이미 지난 마감으로 다시 깨우지는 않는다.
        ends.filter(|at| *at > began)
            .map(|at| at.saturating_sub(now).max(0)),
    ]
    .into_iter()
    .flatten()
    .min()
}

#[test]
fn a_deadline_crossed_inside_a_step_is_seen_once_before_the_next_observation() {
    let end = 30 * MINUTE_MS;
    let check = Some(45 * MINUTE_MS);
    assert_eq!(wake_after(end - 1, end, check, Some(end)), Some(0));
    assert_eq!(wake_after(end - 1, end + 1, None, Some(end)), Some(0));
    assert_eq!(wake_after(end, end + 1, None, Some(end)), None);
    assert_eq!(wake_after(end, end, check, Some(end)), Some(15 * MINUTE_MS));
    assert_eq!(wake_after(0, 1, check, Some(end)), Some(end - 1));
}
