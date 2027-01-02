//! The resident host waits on room events or the next persisted deadline, never a read timer loop.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::sync::{mpsc, watch};

use super::AkraWorkHost;
use crate::application::port::inbound::akra_work_host_port::ThrowRecord;
use crate::application::port::outbound::dots_port::DotLiveState;
use crate::application::service::akra_work::dot_throw::takes_place;
use crate::application::service::akra_work::look::{LookWake, deadlines};
use crate::domain::akra_work::attempt::AttemptState;
use crate::domain::akra_work::engine::Engine;

#[derive(Clone)]
struct Job {
    work: String,
    attempt: String,
    repository: String,
    /// Only a dot has a room. The kernel has no event for the end of a handed attempt. A throw that used every
    /// deadline without a link has none either: the room is shared, so each later turn of the dot would read GitHub
    /// for it. A question that still waits keeps its timer.
    room: Option<Room>,
    deadlines: Vec<i64>,
    nudge_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TimerKind {
    Deadline,
    Nudge,
}
impl TimerKind {
    fn wake(self) -> LookWake {
        match self {
            Self::Deadline => LookWake::Deadline,
            Self::Nudge => LookWake::Nudge,
        }
    }
}
type TimerKey = (String, TimerKind, i64);
impl Job {
    fn timers(&self) -> impl Iterator<Item = (TimerKind, i64)> + '_ {
        self.deadlines
            .iter()
            .copied()
            .map(|at| (TimerKind::Deadline, at))
            .chain(self.nudge_at.map(|at| (TimerKind::Nudge, at)))
    }
    fn key(&self, kind: TimerKind, at: i64) -> TimerKey {
        (self.attempt.clone(), kind, at)
    }
}

impl AkraWorkHost {
    pub(super) fn observe_throw(self: &Arc<Self>, id: &str) -> anyhow::Result<Option<ThrowRecord>> {
        let Some(work) = self.store.work(id)? else {
            return Ok(None);
        };
        let attempts = self.store.attempts(Some(id))?;
        let Some(attempt_id) = attempts
            .iter()
            .find(|a| a.engine == Engine::Dot && self.look.watches(&work, a))
            .map(|a| a.id.clone())
        else {
            // 직접 던진 일은 관측이 끝난 뒤에도 조회할 수 있다.
            return match work.project_id {
                None => Ok(self.direct_record(id)?),
                Some(_) => Ok(None),
            };
        };
        let changes = self.throw_lock_changes();
        let readable = |work, attempts| {
            self.visible_throws(std::slice::from_ref(work), attempts)
                .into_iter()
                .find(|a| a.id == attempt_id)
        };
        if readable(&work, attempts).is_none() || changes != self.throw_lock_changes() {
            return Ok(None);
        }
        let Some(observed) = self
            .look
            .look(id, &attempt_id, &work.project, LookWake::Person)?
        else {
            return Ok(None);
        };
        self.start_cycle(id);
        self.changes.send_replace(());
        // 순환이 벌써 다음 조각으로 옮겨 갔더라도 방금 본 시도로 답한다.
        let receipts = self.store.receipts(id)?;
        let Some(current) = self.store.work(id)? else {
            return Ok(None);
        };
        let record = readable(&current, self.store.attempts(Some(id))?)
            .map(|a| super::with_receipts(a, &receipts));
        Ok(record.filter(|r| {
            r.receipts.last() == Some(&observed) && changes == self.throw_lock_changes()
        }))
    }

    fn jobs(&self) -> anyhow::Result<Vec<Job>> {
        let works = self.store.works()?;
        Ok(self
            .store
            .attempts(None)?
            .into_iter()
            .filter_map(|attempt| {
                let work = works.iter().find(|work| work.id == attempt.work_id)?;
                if !self.look.watches(work, &attempt) || attempt.state == AttemptState::Passed {
                    return None;
                }
                Some(Job {
                    work: work.id.clone(),
                    attempt: attempt.id.clone(),
                    repository: work.project.clone(),
                    room: attempt
                        .throw
                        .as_ref()
                        .filter(|_| takes_place(&attempt))
                        .map(|thrown| (thrown.account.clone(), thrown.room_id.clone())),
                    deadlines: deadlines(&attempt).collect(),
                    nudge_at: attempt
                        .observation
                        .as_ref()
                        .and_then(|state| state.pending_nudge.as_ref())
                        .map(|pending| pending.ready_at),
                })
            })
            .collect())
    }

    pub(super) fn has_observation_deadline(&self) -> bool {
        let paused = self
            .paused_wakes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.jobs().map_or(true, |jobs| {
            jobs.iter().any(|job| {
                job.timers()
                    .any(|(kind, at)| !paused.contains(&job.key(kind, at)))
            })
        })
    }

    pub fn start_observing(self: &Arc<Self>) {
        if self
            .observing
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        let host = Arc::downgrade(self);
        let changes = self.changes.subscribe();
        tokio::spawn(run(host, changes));
        self.find_cycles();
    }
}

/// Reconnect starts with an unknown state, not a fake idle transition. A newly completed turn
/// (the provider's live reply signal) also wakes even if a working frame was missed.
#[derive(Default)]
struct LiveWake {
    working: Option<bool>,
    completed: Option<i64>,
}

impl LiveWake {
    fn update(&mut self, state: &DotLiveState) -> Option<LookWake> {
        if !state.connected {
            self.working = None;
            return None;
        }
        let idle = self.working == Some(true) && !state.working;
        let reply = state
            .finished_turn_started_at
            .filter(|at| self.completed.is_none_or(|old| *at > old));
        self.working = Some(state.working);
        self.completed = self.completed.max(state.finished_turn_started_at);
        if let Some(at) = reply {
            Some(LookWake::Completed(at))
        } else if idle {
            Some(LookWake::Idle)
        } else {
            None
        }
    }
}

type Room = (String, String);

async fn run(host: Weak<AkraWorkHost>, mut changed: watch::Receiver<()>) {
    let (events, mut incoming) = mpsc::channel::<(Room, LookWake)>(32);
    let mut watches: BTreeMap<Room, Box<dyn Send>> = BTreeMap::new();
    // A local read/CAS failure is neither completion nor absence. Bound one-shot recovery
    // of each durable timer independently; pause after exhaustion until a real event/restart.
    let mut retries: BTreeMap<TimerKey, LocalRetry> = BTreeMap::new();
    let mut jobs: Vec<Job> = Vec::new();
    let mut deferred: BTreeMap<Room, LookWake> = BTreeMap::new();
    let mut read_failures = 0usize;
    loop {
        let Some(owner) = host.upgrade() else { return };
        let account = owner.look.account();
        let snapshot = {
            let owner = owner.clone();
            tokio::task::spawn_blocking(move || owner.jobs()).await
        };
        match snapshot {
            Ok(Ok(current)) => {
                jobs = current;
                read_failures = 0;
            }
            _ => {
                tracing::warn!("dot observation ledger snapshot failed");
                // A failure is not an empty ledger. Retain the preceding room handles and any
                // live signal. Three one-shot backoff attempts recover transient storage failures;
                // thereafter a real event/change or the next known deadline wakes us again.
                read_failures = read_failures.saturating_add(1);
                let now = (owner.now)();
                let future_deadline = jobs
                    .iter()
                    .flat_map(|job| job.deadlines.iter().copied().chain(job.nudge_at))
                    .filter(|at| *at > now)
                    .min()
                    .map(|at| Duration::from_millis((at - now) as u64));
                let retry = [1, 2, 4]
                    .get(read_failures - 1)
                    .map(|seconds| Duration::from_secs(*seconds));
                let wait = [retry, future_deadline].into_iter().flatten().min();
                drop(owner);
                tokio::select! {
                    result = changed.changed() => { if result.is_err() { return; } read_failures = 0; retries.retain(|_, retry| retry.ready_at.is_some()); }
                    event = incoming.recv() => { let Some((room, wake)) = event else { return }; defer(&mut deferred, room, wake); read_failures = 0; }
                    _ = wait_for(wait) => {}
                }
                continue;
            }
        }
        retries.retain(|(id, kind, at), _| {
            jobs.iter()
                .any(|job| job.attempt == *id && job.timers().any(|timer| timer == (*kind, *at)))
        });
        *owner
            .paused_wakes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = retries
            .iter()
            .filter(|(_, retry)| retry.ready_at.is_none())
            .map(|(key, _)| key.clone())
            .collect();
        let events_to_handle = std::mem::take(&mut deferred);
        let handled_event = !events_to_handle.is_empty();
        for (room, wake) in events_to_handle {
            if account.as_deref() != Some(&room.0) {
                continue;
            }
            for job in jobs.iter().filter(|job| job.room.as_ref() == Some(&room)) {
                retries.retain(|(id, _, _), _| id != &job.attempt);
                owner
                    .paused_wakes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .retain(|(id, _, _)| id != &job.attempt);
                look(&owner, job, wake).await;
            }
        }
        if handled_event {
            continue;
        }
        let wanted: BTreeSet<_> = jobs
            .iter()
            .filter_map(|job| job.room.clone())
            .filter(|room| account.as_deref() == Some(&room.0))
            .collect();
        watches.retain(|room, _| wanted.contains(room));
        for room in wanted {
            if watches.contains_key(&room) {
                continue;
            }
            let signals = events.clone();
            let key = room.clone();
            let state = Mutex::new(LiveWake::default());
            let listener = Box::new(move |live: DotLiveState| {
                if live.room_id != key.1 {
                    return;
                }
                if let Some(wake) = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .update(&live)
                {
                    let _ = signals.try_send((key.clone(), wake));
                }
            });
            if let Ok(watch) = owner.look.watch_room(&room.1, listener) {
                watches.insert(room, watch);
            }
        }
        let now = (owner.now)();
        let eligible = |job: &Job| scheduled(job, &retries, now);
        let due: Vec<_> = jobs
            .iter()
            .filter_map(|job| {
                eligible(job)
                    .filter(|timer| timer.ready_at <= now)
                    .map(|timer| (job.clone(), timer))
            })
            .collect();
        if !due.is_empty() {
            for (job, timer) in due {
                let ok = look(&owner, &job, timer.kind.wake()).await;
                let key = job.key(timer.kind, timer.at);
                let mut paused = owner
                    .paused_wakes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if ok {
                    retries.remove(&key);
                    paused.remove(&key);
                } else {
                    let retry = retries
                        .entry(key.clone())
                        .or_insert_with(|| LocalRetry::new(timer.at));
                    retry.failed(now);
                    if retry.ready_at.is_none() {
                        paused.insert(key);
                    }
                }
            }
            continue;
        }
        let wait = jobs
            .iter()
            .filter_map(eligible)
            .map(|timer| timer.ready_at)
            .min()
            .map(|at| Duration::from_millis(at.saturating_sub(now).max(0) as u64));
        drop(owner);
        tokio::select! {
            result = changed.changed() => {
                if result.is_err() { return; }
                if let Some(owner) = host.upgrade() {
                    owner.paused_wakes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
                }
                retries.retain(|_, retry| retry.ready_at.is_some());
            }
            event = incoming.recv() => { let Some((room, wake)) = event else { return }; defer(&mut deferred, room, wake); }
            _ = wait_for(wait) => {}

        }
    }
}

fn defer(events: &mut BTreeMap<Room, LookWake>, room: Room, wake: LookWake) {
    events
        .entry(room)
        .and_modify(|existing| match (*existing, wake) {
            (LookWake::Completed(old), LookWake::Completed(new)) => {
                *existing = LookWake::Completed(old.max(new))
            }
            (LookWake::Completed(_), _) => {}
            _ => *existing = wake,
        })
        .or_insert(wake);
}

/// Bounded in-process recovery when the durable state could not be advanced. A later timer
/// has its own retry budget; an exhausted timer remains on disk for restart/person wake.
struct LocalRetry {
    failures: usize,
    ready_at: Option<i64>,
}
impl LocalRetry {
    fn new(for_at: i64) -> Self {
        Self {
            failures: 0,
            ready_at: Some(for_at),
        }
    }
    fn failed(&mut self, now: i64) {
        self.ready_at = [1_000, 2_000, 4_000]
            .get(self.failures)
            .map(|delay| now.saturating_add(*delay));
        self.failures = self.failures.saturating_add(1);
    }
    fn effective(&self, at: i64) -> Option<i64> {
        self.ready_at.map(|ready| at.max(ready))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scheduled {
    kind: TimerKind,
    at: i64,
    ready_at: i64,
}
fn scheduled(job: &Job, retries: &BTreeMap<TimerKey, LocalRetry>, now: i64) -> Option<Scheduled> {
    let timers = job.timers().filter_map(|(kind, at)| {
        let ready_at = match retries.get(&job.key(kind, at)) {
            Some(retry) => retry.effective(at)?,
            None => at,
        };
        Some(Scheduled { kind, at, ready_at })
    });
    let mut deadline = None;
    let mut nudge = None;
    for timer in timers {
        match timer.kind {
            TimerKind::Deadline => {
                // Keep the earliest unpaused look deadline while its bounded recovery is
                // still active. This also coalesces several elapsed deadlines on restart.
                if deadline.is_none() {
                    deadline = Some(timer);
                }
            }
            TimerKind::Nudge => nudge = Some(timer),
        }
    }
    // Re-observe at an already-due look deadline before dispatching an old question.
    if deadline.is_some_and(|timer| timer.ready_at <= now) {
        return deadline;
    }
    match (deadline, nudge) {
        (Some(deadline), Some(nudge)) => Some(if deadline.ready_at <= nudge.ready_at {
            deadline
        } else {
            nudge
        }),
        (Some(timer), None) | (None, Some(timer)) => Some(timer),
        _ => None,
    }
}

pub(super) async fn wait_for(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

async fn look(host: &Arc<AkraWorkHost>, job: &Job, wake: LookWake) -> bool {
    host.reading
        .store(true, std::sync::atomic::Ordering::Release);
    let worker = host.clone();
    let job = job.clone();
    let completed = tokio::task::spawn_blocking(move || {
        let observed = match wake {
            LookWake::Nudge => worker.look.nudge(&job.work, &job.attempt),
            _ => worker
                .look
                .look(&job.work, &job.attempt, &job.repository, wake)
                .map(|receipt| receipt.is_some()),
        };
        match observed {
            Ok(changed) => {
                // Without a new receipt too: this may have been the last deadline.
                worker.start_cycle(&job.work);
                if changed {
                    worker.changes.send_replace(());
                }
                true
            }
            Err(error) => {
                tracing::warn!(%error, attempt = %job.attempt, "dot observation did not finish");
                false
            }
        }
    })
    .await
    .unwrap_or(false);
    host.reading
        .store(false, std::sync::atomic::Ordering::Release);
    completed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_edges_and_new_completed_turns_wake_once() {
        let mut wake = LiveWake::default();
        let mut state = DotLiveState::connected("room");
        assert_eq!(wake.update(&state), None);
        state.working = true;
        assert_eq!(wake.update(&state), None);
        state.working = false;
        assert_eq!(wake.update(&state), Some(LookWake::Idle));
        state.finished_turn_started_at = Some(42);
        assert_eq!(wake.update(&state), Some(LookWake::Completed(42)));
        assert_eq!(wake.update(&state), None);
        assert_eq!(wake.update(&DotLiveState::disconnected("room")), None);
        assert_eq!(wake.update(&state), None);
        state.finished_turn_started_at = Some(43);
        assert_eq!(wake.update(&state), Some(LookWake::Completed(43)));
    }
    #[test]
    fn each_timer_has_its_own_bounded_retry_even_after_the_last_deadline() {
        let mut job = Job {
            work: "work".into(),
            attempt: "a".into(),
            repository: "o/r".into(),
            room: None,
            deadlines: vec![],
            nudge_at: Some(42),
        };
        let mut retries = BTreeMap::new();
        assert_eq!(
            scheduled(&job, &retries, 1),
            Some(Scheduled {
                kind: TimerKind::Nudge,
                at: 42,
                ready_at: 42
            })
        );
        let mut paused = LocalRetry::new(42);
        for now in [42, 1042, 3042, 7042] {
            paused.failed(now);
        }
        retries.insert(job.key(TimerKind::Nudge, 42), paused);
        assert_eq!(scheduled(&job, &retries, 8000), None);
        job.deadlines = vec![40, 80, 100];
        assert_eq!(
            scheduled(&job, &retries, 50),
            Some(Scheduled {
                kind: TimerKind::Deadline,
                at: 40,
                ready_at: 40
            })
        );
        let mut first = LocalRetry::new(40);
        first.failed(50);
        retries.insert(job.key(TimerKind::Deadline, 40), first);
        assert_eq!(
            scheduled(&job, &retries, 50),
            Some(Scheduled {
                kind: TimerKind::Deadline,
                at: 40,
                ready_at: 1050
            })
        );
        let first = retries.get_mut(&job.key(TimerKind::Deadline, 40)).unwrap();
        for now in [1050, 3050, 7050] {
            first.failed(now);
        }
        assert_eq!(
            scheduled(&job, &retries, 80),
            Some(Scheduled {
                kind: TimerKind::Deadline,
                at: 80,
                ready_at: 80
            })
        );
        let mut second = LocalRetry::new(80);
        for now in [80, 1080, 3080, 7080] {
            second.failed(now);
        }
        retries.insert(job.key(TimerKind::Deadline, 80), second);
        assert_eq!(
            scheduled(&job, &retries, 100),
            Some(Scheduled {
                kind: TimerKind::Deadline,
                at: 100,
                ready_at: 100
            })
        );
    }
}
