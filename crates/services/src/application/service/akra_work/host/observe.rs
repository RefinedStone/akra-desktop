//! The resident host waits on room events or the next persisted deadline, never a read timer loop.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use tokio::sync::{mpsc, watch};

use super::AkraWorkHost;
use crate::application::port::outbound::dots_port::DotLiveState;
use crate::application::service::akra_work::look::{LookWake, current, deadlines};
use crate::domain::akra_work::attempt::AttemptState;

#[derive(Clone)]
struct Job {
    work: String,
    attempt: String,
    repository: String,
    room: String,
    account: String,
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
impl Job {
    fn at(&self, kind: TimerKind) -> Option<i64> {
        match kind {
            TimerKind::Deadline => self.deadlines.first().copied(),
            TimerKind::Nudge => self.nudge_at,
        }
    }
    fn key(&self, kind: TimerKind) -> (String, TimerKind) {
        (self.attempt.clone(), kind)
    }
}

impl AkraWorkHost {
    pub(super) fn observe(&self, id: &str, wake: LookWake) -> anyhow::Result<()> {
        let Some(work) = self.store.work(id)? else {
            return Ok(());
        };
        let Some(attempt) = self
            .store
            .attempts(Some(id))?
            .into_iter()
            .find(|a| a.throw.is_some() && current(&work, a))
        else {
            return Ok(());
        };
        self.look.look(id, &attempt.id, &work.project, wake)?;
        self.changes.send_replace(());
        Ok(())
    }

    fn jobs(&self) -> anyhow::Result<Vec<Job>> {
        let works = self.store.works()?;
        Ok(self
            .store
            .attempts(None)?
            .into_iter()
            .filter_map(|attempt| {
                let work = works.iter().find(|work| work.id == attempt.work_id)?;
                let thrown = attempt.throw.as_ref()?;
                if !current(work, &attempt) || attempt.state == AttemptState::Passed {
                    return None;
                }
                Some(Job {
                    work: work.id.clone(),
                    attempt: attempt.id.clone(),
                    repository: work.project.clone(),
                    room: thrown.room_id.clone(),
                    account: thrown.account.clone(),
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
                [TimerKind::Deadline, TimerKind::Nudge]
                    .into_iter()
                    .any(|kind| {
                        job.at(kind)
                            .is_some_and(|at| !paused.contains(&(job.attempt.clone(), kind, at)))
                    })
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
        tokio::spawn(run(Arc::downgrade(self), self.changes.subscribe()));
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
    let mut retries: BTreeMap<(String, TimerKind), LocalRetry> = BTreeMap::new();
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
        retries.retain(|(id, kind), retry| {
            jobs.iter()
                .any(|job| job.attempt == *id && job.at(*kind) == Some(retry.for_at))
        });
        *owner
            .paused_wakes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = retries
            .iter()
            .filter(|(_, retry)| retry.ready_at.is_none())
            .map(|((id, kind), retry)| (id.clone(), *kind, retry.for_at))
            .collect();
        let events_to_handle = std::mem::take(&mut deferred);
        let handled_event = !events_to_handle.is_empty();
        for (room, wake) in events_to_handle {
            if account.as_deref() != Some(&room.0) {
                continue;
            }
            for job in jobs
                .iter()
                .filter(|job| job.account == room.0 && job.room == room.1)
            {
                for kind in [TimerKind::Deadline, TimerKind::Nudge] {
                    retries.remove(&job.key(kind));
                }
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
            .filter(|job| account.as_deref() == Some(&job.account))
            .map(|job| (job.account.clone(), job.room.clone()))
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
        let eligible = |job: &Job| {
            scheduled(
                job,
                retries.get(&job.key(TimerKind::Deadline)),
                retries.get(&job.key(TimerKind::Nudge)),
                now,
            )
        };
        let due: Vec<_> = jobs
            .iter()
            .filter_map(|job| {
                eligible(job)
                    .filter(|(at, _)| *at <= now)
                    .map(|(_, kind)| (job.clone(), kind))
            })
            .collect();
        if !due.is_empty() {
            for (job, kind) in due {
                let ok = look(&owner, &job, kind.wake()).await;
                let key = job.key(kind);
                let mut paused = owner
                    .paused_wakes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if ok {
                    retries.remove(&key);
                    paused.retain(|(id, timer, _)| id != &job.attempt || *timer != kind);
                } else if let Some(for_at) = job.at(kind) {
                    let retry = retries
                        .entry(key.clone())
                        .or_insert_with(|| LocalRetry::new(for_at));
                    retry.failed(now);
                    if retry.ready_at.is_none() {
                        paused.insert((job.attempt, kind, for_at));
                    }
                }
            }
            continue;
        }
        let wait = jobs
            .iter()
            .filter_map(eligible)
            .map(|(at, _)| at)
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
    for_at: i64,
    failures: usize,
    ready_at: Option<i64>,
}
impl LocalRetry {
    fn new(for_at: i64) -> Self {
        Self {
            for_at,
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
fn scheduled(
    job: &Job,
    deadline_retry: Option<&LocalRetry>,
    nudge_retry: Option<&LocalRetry>,
    now: i64,
) -> Option<(i64, TimerKind)> {
    let effective = |kind, retry: Option<&LocalRetry>| {
        job.at(kind).and_then(|at| match retry {
            Some(retry) => retry.effective(at),
            None => Some(at),
        })
    };
    let deadline = effective(TimerKind::Deadline, deadline_retry);
    if deadline.is_some_and(|at| at <= now) {
        return deadline.map(|at| (at, TimerKind::Deadline));
    }
    let nudge = effective(TimerKind::Nudge, nudge_retry);
    match (deadline, nudge) {
        (_, Some(at)) if deadline.is_none_or(|deadline| at < deadline) => {
            Some((at, TimerKind::Nudge))
        }
        (Some(at), _) => Some((at, TimerKind::Deadline)),
        _ => None,
    }
}

async fn wait_for(wait: Option<Duration>) {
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
            Ok(true) => {
                worker.changes.send_replace(());
                true
            }
            Ok(false) => true,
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
            room: "room".into(),
            account: "account".into(),
            deadlines: vec![],
            nudge_at: Some(42),
        };
        assert_eq!(scheduled(&job, None, None, 1), Some((42, TimerKind::Nudge)));
        let mut paused = LocalRetry::new(42);
        for now in [42, 1042, 3042, 7042] {
            paused.failed(now);
        }
        assert_eq!(scheduled(&job, None, Some(&paused), 8000), None);
        job.deadlines = vec![40, 80];
        assert_eq!(
            scheduled(&job, None, None, 50),
            Some((40, TimerKind::Deadline))
        );
        let mut deadline = LocalRetry::new(40);
        deadline.failed(50);
        assert_eq!(
            scheduled(&job, Some(&deadline), None, 50),
            Some((42, TimerKind::Nudge))
        );
        assert_eq!(
            scheduled(&job, Some(&deadline), Some(&paused), 50),
            Some((1050, TimerKind::Deadline))
        );
    }
}
