//! 한 Gateway의 모든 순환이 공유한다. 누구를 깨울지만 기억하고, 차지한 자리는 매번 장부에서 다시 센다.
//! 잠금 안에는 자리를 정하는 읽기와 예약 거래만 있다. 자료를 만들거나 밖을 부를 때는 쥐지 않는다.
use super::*;
use crate::application::port::outbound::akra_work_store_port::{
    StoreResult, WorkBatch, WorkSnapshot,
};
use crate::domain::akra_work::share::{Limits, Occupied, Owner, Place, Waiting, choose};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// 한 조각이 자리를 기다려도 이미 나간 조각의 확인 시각은 남긴다.
#[derive(Debug)]
pub(crate) struct RetryAt(pub(crate) i64);

impl std::fmt::Display for RetryAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "check running chunk at {}", self.0)
    }
}

pub(crate) fn full(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<AkraWorkStoreError>(),
        Some(AkraWorkStoreError::Full(_))
    )
}

#[derive(Default)]
pub(crate) struct Admission(Mutex<Line>);

#[derive(Default)]
struct Line {
    limits: Limits,
    waiting: BTreeMap<String, Waiting>,
}

struct Dispatch {
    admission: Arc<Admission>,
    wake: Box<dyn Fn(Vec<String>)>,
}

tokio::task_local! {
    // step은 한 blocking 작업에서 끝난다. 바깥에서 직접 호출하는 이전 서비스에는 이 문맥이 없다.
    static CURRENT: Dispatch;
}

pub(crate) fn active() -> bool {
    CURRENT.try_with(|_| ()).is_ok()
}

/// 같은 step에서 다음 원격 호출을 기다리기 전에, 방금 장부에 반영한 빈자리를 알린다.
pub(crate) fn released(ledger: &dyn AkraWorkStorePort) -> StoreResult<()> {
    CURRENT
        .try_with(|dispatch| {
            let ready = dispatch.admission.line().available(ledger)?;
            (dispatch.wake)(ready);
            Ok(())
        })
        .unwrap_or(Ok(()))
}

impl Admission {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn run<T>(
        self: &Arc<Self>,
        f: impl FnOnce() -> T,
        wake: impl Fn(Vec<String>) + 'static,
    ) -> T {
        CURRENT.sync_scope(
            Dispatch {
                admission: self.clone(),
                wake: Box::new(wake),
            },
            f,
        )
    }

    pub(crate) fn set_limits(&self, mut limits: Limits) -> Vec<String> {
        limits.dot = limits.dot.min(super::super::dot_throw::MAX_OPEN_THROWS);
        let mut line = self.line();
        line.limits = limits;
        line.waiting.keys().cloned().collect()
    }

    pub(crate) fn waiting(&self, id: &str) -> bool {
        self.line().waiting.contains_key(id)
    }

    /// 첫 기획은 같은 묶음을 한꺼번에 줄에 놓는다. 먼저 깨어난 프로젝트가
    /// 스레드 실행 순서만으로 첫 자리들을 모두 가져가지 않게 한다.
    pub(crate) fn first_plans(&self, view: &WorkSnapshot, now: i64) -> bool {
        let mut line = self.line();
        let before = line.waiting.len();
        for (position, w) in view.works.iter().enumerate() {
            if w.project_id.is_none()
                || w.stage != WorkStage::Deciding
                || !w.budget.can_send(now)
                || !w.questions.is_empty()
                || view.attempts.iter().any(|a| a.work_id == w.id)
            {
                continue;
            }
            let Some(part) = view
                .parts
                .iter()
                .find(|p| p.work_id.as_ref() == Some(&w.id) && p.id.work_id(p.version) == w.id)
            else {
                continue;
            };
            let Some(said) = view.said.iter().find(|s| s.number == part.id.number) else {
                continue;
            };
            line.waiting.entry(w.id.clone()).or_insert_with(|| Waiting {
                owner: Owner::from(w),
                place: Place::Codex,
                work_id: w.id.clone(),
                chunk_id: None,
                role: Role::Plan,
                since: said.at,
                position,
            });
        }
        line.waiting.len() != before
    }

    /// 시도가 닫혔거나 대기하던 일이 물음·중단으로 빠졌다. 일찍 온 깨움도 watch가 기억한다.
    pub(crate) fn finish(
        &self,
        ledger: &dyn AkraWorkStorePort,
        id: &str,
        blocked: bool,
    ) -> StoreResult<Vec<String>> {
        let mut line = self.line();
        if !blocked {
            line.waiting.remove(id);
        }
        line.available(ledger)
    }

    fn reserve(
        &self,
        ledger: &dyn AkraWorkStorePort,
        work: &mut Work,
        change: WorkChange<'_>,
    ) -> StoreResult<()> {
        let Some(store) = ledger.many() else {
            return ledger.save(work, change);
        };
        let mut line = self.line();
        let view = store.snapshot(0)?;
        let held = |id: &str| {
            view.attempts
                .iter()
                .find(|a| a.id == id)
                .and_then(Place::held_by)
        };
        let Some((attempt, place)) = change.attempts.iter().find_map(|a| {
            let place = Place::held_by(a)?;
            (held(&a.id) != Some(place)).then_some((a, place))
        }) else {
            drop(line);
            return ledger.save(work, change);
        };
        let position = view
            .works
            .iter()
            .position(|w| w.id == work.id && w.version == work.version)
            .ok_or(AkraWorkStoreError::Stale)?;
        // 같은 거래에서 앞 시도를 닫고 바꿔 쓰면 그 자리를 따로 기다리지 않는다.
        let replaces = change
            .attempts
            .iter()
            .any(|a| held(&a.id) == Some(place) && Place::held_by(a) != Some(place));
        let since = view
            .attempts
            .iter()
            .rev()
            .find(|a| a.work_id == work.id)
            .map_or_else(
                || {
                    view.parts
                        .iter()
                        .find(|p| p.work_id.as_ref() == Some(&work.id))
                        .and_then(|p| view.said.iter().find(|s| s.number == p.id.number))
                        .map(|s| s.at)
                        .unwrap_or(attempt.started_at)
                },
                |a| a.started_at,
            );
        let waiting = Waiting {
            owner: Owner::from(&*work),
            place,
            work_id: work.id.clone(),
            chunk_id: attempt.chunk_id.clone(),
            role: attempt.role,
            since,
            position,
        };
        line.waiting.insert(work.id.clone(), waiting);
        if !replaces && !line.ready(&view).contains(&work.id) {
            return Err(AkraWorkStoreError::Full(place));
        }
        // 다른 Gateway가 먼저 썼을 수도 있다. 판과 예산, 실제 열린 시도 수는 같은 거래에서 확정한다.
        let batch = WorkBatch {
            works: vec![work.clone()],
            attempts: change.attempts.to_vec(),
            receipts: change.receipt.cloned().into_iter().collect(),
            said: change.said.cloned().into_iter().collect(),
            ..Default::default()
        };
        let saved = store.commit(&batch, line.limits)?;
        work.version = saved.versions[0];
        line.waiting.remove(&work.id);
        Ok(())
    }
}

impl Line {
    fn available(&self, ledger: &dyn AkraWorkStorePort) -> StoreResult<Vec<String>> {
        if self.waiting.is_empty() {
            return Ok(Vec::new());
        }
        let Some(store) = ledger.many() else {
            return Ok(Vec::new());
        };
        let view = store.snapshot(u64::MAX)?;
        Ok(self.ready(&view))
    }

    fn ready(&self, view: &WorkSnapshot) -> Vec<String> {
        let owners: BTreeMap<_, _> = view.works.iter().map(|w| (&w.id, Owner::from(w))).collect();
        let occupied: Vec<_> = view
            .attempts
            .iter()
            .filter_map(|a| {
                Some(Occupied {
                    owner: owners.get(&a.work_id)?.clone(),
                    place: Place::held_by(a)?,
                })
            })
            .collect();
        let queued: Vec<_> = self.waiting.values().cloned().collect();
        choose(&queued, &occupied, self.limits)
            .into_iter()
            .map(|w| w.work_id.clone())
            .collect()
    }
}

pub(crate) fn save(
    ledger: &dyn AkraWorkStorePort,
    work: &mut Work,
    change: WorkChange<'_>,
) -> StoreResult<()> {
    if change.attempts.iter().any(|a| Place::held_by(a).is_some())
        && let Ok(result) = CURRENT.try_with(|d| d.admission.reserve(ledger, work, change))
    {
        return result;
    }
    ledger.save(work, change)
}
