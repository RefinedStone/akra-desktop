mod background;
use super::*;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, CommitResult, PendingPiece, StoreResult, WorkBatch, WorkChange,
    WorkSnapshot,
};
use crate::domain::akra_work::{
    Said,
    attempt::{Attempt, Receipt},
    share::Limits,
};
use std::sync::{
    Mutex,
    atomic::{AtomicI64, AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Race {
    RejectReserve,
    Revoke,
    Work,
    Watch,
    Lock,
    Expire,
}

struct State {
    work: Work,
    row: Option<Row>,
    writes: u32,
    before_provider: Option<Race>,
    before_publish: Option<Race>,
}

struct Ledger {
    state: Mutex<State>,
    epoch: AtomicU64,
    clock: AtomicI64,
}

impl Ledger {
    fn new(w: &Work, row: &Row, before_provider: Option<Race>) -> Self {
        Self {
            state: Mutex::new(State {
                work: w.clone(),
                row: Some(row.clone()),
                writes: 0,
                before_provider,
                before_publish: None,
            }),
            epoch: AtomicU64::new(1),
            clock: AtomicI64::new(NOW),
        }
    }

    fn alter(&self, state: &mut State, race: Race) {
        match race {
            Race::RejectReserve => unreachable!("reservation rejection is a CAS result"),
            Race::Revoke => state.row = None,
            Race::Work => {
                state.work.version += 1;
                state.work.goal = "new decision".into();
            }
            Race::Watch => state.row.as_mut().unwrap().version += 1,
            Race::Lock => {
                self.epoch.fetch_add(1, Ordering::SeqCst);
            }
            Race::Expire => self.clock.store(NOW + WEEK, Ordering::SeqCst),
        }
    }

    fn now(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }

    fn fresh(&self) -> Result<()> {
        ensure!(
            self.epoch.load(Ordering::SeqCst) == 1,
            "project permissions changed"
        );
        Ok(())
    }
}

impl AkraWorkStorePort for Ledger {
    fn many(&self) -> Option<&dyn ManyProjectStore> {
        Some(self)
    }
    fn work(&self, id: &str) -> StoreResult<Option<Work>> {
        let state = self.state.lock().unwrap();
        Ok((state.work.id == id).then(|| state.work.clone()))
    }
    fn say(&self, _: &Said) -> StoreResult<u64> {
        unreachable!()
    }
    fn said(&self, _: u64) -> StoreResult<Vec<Said>> {
        unreachable!()
    }
    fn works(&self) -> StoreResult<Vec<Work>> {
        unreachable!()
    }
    fn attempts(&self, _: Option<&str>) -> StoreResult<Vec<Attempt>> {
        unreachable!()
    }
    fn receipts(&self, _: &str) -> StoreResult<Vec<Receipt>> {
        unreachable!()
    }
    fn save(&self, _: &mut Work, _: WorkChange<'_>) -> StoreResult<()> {
        unreachable!()
    }
    fn save_and_say(&self, _: &mut Work, _: &[Attempt], _: &Said) -> StoreResult<u64> {
        unreachable!()
    }
}

impl ManyProjectStore for Ledger {
    fn watches(&self) -> StoreResult<Vec<Row>> {
        Ok(self.state.lock().unwrap().row.clone().into_iter().collect())
    }
    fn set_watch(
        &self,
        work: &Work,
        expected: u64,
        next: Option<&Row>,
        update_work: bool,
    ) -> StoreResult<()> {
        assert!(!update_work, "CI may never change work");
        let mut state = self.state.lock().unwrap();
        state.writes += 1;
        if state.writes == 2
            && let Some(race) = state.before_publish.take()
        {
            self.alter(&mut state, race);
        }
        if state.before_provider == Some(Race::RejectReserve)
            || state.work != *work
            || !state
                .row
                .as_ref()
                .is_some_and(|r| r.version == expected && r.work_id == work.id)
        {
            return Err(AkraWorkStoreError::Stale);
        }
        state.row = next.cloned();
        if let Some(race) = state.before_provider.take() {
            self.alter(&mut state, race);
        }
        Ok(())
    }
    fn snapshot(&self, _: u64) -> StoreResult<WorkSnapshot> {
        unreachable!()
    }
    fn commit(&self, _: &WorkBatch, _: Limits) -> StoreResult<CommitResult> {
        unreachable!()
    }
    fn reserve_listen(&self, _: &[u64]) -> StoreResult<bool> {
        unreachable!()
    }
    fn pending_pieces(&self) -> StoreResult<Vec<PendingPiece>> {
        unreachable!()
    }
    fn finish_piece(&self, _: &str) -> StoreResult<()> {
        unreachable!()
    }
}

#[test]
fn reservation_cas_and_authority_reread_prevent_any_provider_call() {
    let w = work();
    let original = adopted(&w);
    for race in [
        Race::RejectReserve,
        Race::Revoke,
        Race::Work,
        Race::Watch,
        Race::Lock,
        Race::Expire,
    ] {
        let mut row = original.clone();
        let ledger = Ledger::new(&w, &row, Some(race));
        let read = CiRead {
            ledger: &ledger,
            store: &ledger,
            fresh: &|| ledger.fresh(),
            now: &|| ledger.now(),
            gate: &Mutex::new(()),
        };
        assert!(
            read.poll(
                &w,
                &mut row,
                || {},
                |_, _| panic!("provider called after {race:?}")
            )
            .is_err(),
            "{race:?}"
        );
        let state = ledger.state.lock().unwrap();
        assert_eq!(state.writes, 1);
        if race == Race::Revoke {
            assert!(state.row.is_none());
        } else {
            let stored = state.row.as_ref().unwrap();
            let ci = stored.ci.as_ref().unwrap();
            let charge = u32::from(race != Race::RejectReserve);
            assert_eq!(
                ci.reads_left + charge,
                original.ci.as_ref().unwrap().reads_left
            );
            assert!(ci.current.is_none());
        }
    }
}

#[test]
fn in_flight_completed_or_pending_attempt_cannot_overwrite_revocation_replacement_or_lock_change() {
    let w = work();
    let original = adopted(&w);
    for response in [snapshot('b', 2, false), pending('b', 2, 3)] {
        for race in [Race::Revoke, Race::Work, Race::Watch, Race::Lock] {
            let mut row = original.clone();
            let ledger = Ledger::new(&w, &row, None);
            let read = CiRead {
                ledger: &ledger,
                store: &ledger,
                fresh: &|| ledger.fresh(),
                now: &|| ledger.now(),
                gate: &Mutex::new(()),
            };
            let mut calls = 0;
            let result = read.poll(
                &w,
                &mut row,
                || {},
                |repository, workflow| {
                    calls += 1;
                    assert_eq!(workflow, 42);
                    assert_eq!(repository.id.0, "R_1");
                    let mut state = ledger.state.lock().unwrap();
                    assert_eq!(state.writes, 1);
                    let reserved = state.row.as_ref().unwrap();
                    assert_eq!(reserved.version, original.version + 1);
                    assert_eq!(reserved.checked_at, NOW);
                    assert_eq!(
                        reserved.ci.as_ref().unwrap().reads_left + 1,
                        original.ci.as_ref().unwrap().reads_left
                    );
                    assert!(reserved.ci.as_ref().unwrap().current.is_none());
                    ledger.alter(&mut state, race);
                    Ok(Some(response.clone()))
                },
            );
            assert_eq!(calls, 1);
            assert!(result.is_err(), "{race:?}");
            let state = ledger.state.lock().unwrap();
            assert_eq!(state.writes, 1); // exact reservation reread refuses before result CAS
            if race == Race::Revoke {
                assert!(state.row.is_none());
            } else {
                let stored = state.row.as_ref().unwrap();
                assert!(stored.ci.as_ref().unwrap().current.is_none());
                assert!(stored.watch.results().is_empty());
                assert!(stored.ci.as_ref().unwrap().attempts.is_empty());
                assert!(stored.watch.problem().is_none());
            }
        }
    }
}

#[test]
fn same_phase_publishes_exactly_one_result_or_unknown_after_expiry() {
    let w = work();
    let original = adopted(&w);
    for response in [snapshot('b', 2, false), pending('b', 2, 3)] {
        for expired in [false, true] {
            let mut row = original.clone();
            let ledger = Ledger::new(&w, &row, None);
            let read = CiRead {
                ledger: &ledger,
                store: &ledger,
                fresh: &|| ledger.fresh(),
                now: &|| ledger.now(),
                gate: &Mutex::new(()),
            };
            let mut calls = 0;
            read.poll(
                &w,
                &mut row,
                || {},
                |_, _| {
                    calls += 1;
                    if expired {
                        ledger.clock.store(NOW + WEEK, Ordering::SeqCst);
                    }
                    Ok(Some(response.clone()))
                },
            )
            .unwrap();
            read.ensure_current(&w, &row).unwrap();
            let state = ledger.state.lock().unwrap();
            assert_eq!(state.writes, 2);
            assert_eq!(calls, 1);
            let stored = state.row.as_ref().unwrap();
            assert_eq!(stored, &row);
            assert_eq!(stored.ci.as_ref().unwrap().current.is_none(), expired);
            assert_eq!(
                card(&w, stored, ledger.now()).unwrap()["status"],
                if expired {
                    "stopped"
                } else if response.pending.is_some() {
                    "unknown"
                } else {
                    "changed"
                }
            );
            assert_eq!(
                stored.watch.results().len(),
                usize::from(!expired && response.run.is_some())
            );
            assert_eq!(
                stored.ci.as_ref().unwrap().attempts.len(),
                usize::from(!expired)
            );
        }
    }
}
