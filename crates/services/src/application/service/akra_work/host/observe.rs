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
            .paused_nudges
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.jobs().map_or(true, |jobs| {
            jobs.iter().any(|job| {
                !job.deadlines.is_empty()
                    || (job.nudge_at.is_some() && !paused.contains(&job.attempt))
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
    // A refused/stale write must not spin on an already-due deadline. Another event/person or a
    // restart can try it again; keep other throws and future deadlines independent.
    let mut failed: BTreeMap<String, i64> = BTreeMap::new();
    let mut nudge_retries: BTreeMap<String, LocalRetry> = BTreeMap::new();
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
                    result = changed.changed() => { if result.is_err() { return; } read_failures = 0; }
                    event = incoming.recv() => { let Some((room, wake)) = event else { return }; defer(&mut deferred, room, wake); read_failures = 0; }
                    _ = wait_for(wait) => {}
                }
                continue;
            }
        }
        let active: BTreeSet<_> = jobs.iter().map(|job| job.attempt.as_str()).collect();
        failed.retain(|id, _| active.contains(id.as_str()));
        nudge_retries.retain(|id, _| active.contains(id.as_str()));
        owner
            .paused_nudges
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|id| active.contains(id.as_str()));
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
                nudge_retries.remove(&job.attempt);
                owner
                    .paused_nudges
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&job.attempt);
                if look(&owner, job, wake).await {
                    failed.remove(&job.attempt);
                }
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
                failed.get(&job.attempt).copied(),
                nudge_retries.get(&job.attempt),
                now,
            )
        };
        let due: Vec<_> = jobs
            .iter()
            .filter_map(|job| {
                eligible(job)
                    .filter(|(at, _)| *at <= now)
                    .map(|(_, wake)| (job.clone(), wake))
            })
            .collect();
        if !due.is_empty() {
            for (job, wake) in due {
                let ok = look(&owner, &job, wake).await;
                if wake == LookWake::Nudge {
                    let mut paused = owner
                        .paused_nudges
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if ok {
                        nudge_retries.remove(&job.attempt);
                        paused.remove(&job.attempt);
                    } else {
                        let retry = nudge_retries.entry(job.attempt.clone()).or_default();
                        retry.failed(now);
                        if retry.ready_at.is_none() {
                            paused.insert(job.attempt);
                        }
                    }
                } else if !ok {
                    failed.insert(job.attempt, now);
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
            result = changed.changed() => { if result.is_err() { return; } if let Some(owner) = host.upgrade() { owner.paused_nudges.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear(); } nudge_retries.retain(|_, retry| retry.ready_at.is_some()); }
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

/// A bounded in-process recovery wake when the observer could not advance the durable
/// intent itself (e.g. snapshot/CAS unavailable). The intent remains on disk for restart.
#[derive(Default)]
struct LocalRetry {
    failures: usize,
    ready_at: Option<i64>,
}
impl LocalRetry {
    fn failed(&mut self, now: i64) {
        self.ready_at = [1_000, 2_000, 4_000]
            .get(self.failures)
            .map(|delay| now.saturating_add(*delay));
        self.failures = self.failures.saturating_add(1);
    }
}
fn scheduled(
    job: &Job,
    ignored: Option<i64>,
    retry: Option<&LocalRetry>,
    now: i64,
) -> Option<(i64, LookWake)> {
    let valid = |at: &i64| ignored.is_none_or(|ignored| *at > ignored);
    let deadline = job.deadlines.iter().copied().find(valid);
    if deadline.is_some_and(|at| at <= now) {
        return deadline.map(|at| (at, LookWake::Deadline));
    }
    let nudge = job.nudge_at.and_then(|at| match retry {
        Some(retry) => retry.ready_at.map(|ready| at.max(ready)),
        None => Some(at),
    });
    match (deadline, nudge) {
        (_, Some(at)) if deadline.is_none_or(|deadline| at < deadline) => {
            Some((at, LookWake::Nudge))
        }
        (Some(at), _) => Some((at, LookWake::Deadline)),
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
    fn pending_intent_remains_a_one_shot_wake_even_after_all_look_deadlines() {
        let job = Job {
            work: "work".into(),
            attempt: "a".into(),
            repository: "o/r".into(),
            room: "room".into(),
            account: "account".into(),
            deadlines: vec![],
            nudge_at: Some(42),
        };
        assert_eq!(scheduled(&job, None, None, 1), Some((42, LookWake::Nudge)));
        assert_eq!(
            scheduled(
                &job,
                Some(42),
                Some(&LocalRetry {
                    failures: 4,
                    ready_at: None
                }),
                42
            ),
            None
        );
        assert_eq!(
            scheduled(&job, Some(42), None, 42),
            Some((42, LookWake::Nudge))
        );
        let mut retry = LocalRetry::default();
        retry.failed(42);
        assert_eq!(
            scheduled(&job, Some(42), Some(&retry), 42),
            Some((1042, LookWake::Nudge))
        );
        let mut job = job;
        job.deadlines = vec![40, 80];
        assert_eq!(
            scheduled(&job, None, None, 50),
            Some((40, LookWake::Deadline))
        );
        assert_eq!(
            scheduled(&job, Some(40), None, 50),
            Some((42, LookWake::Nudge))
        );
    }
}
