//! N1 계약의 예이다. 실제 파일을 중간에 닫는 시험은 SQLite 구현에서 한다.
use super::*;
use crate::application::port::inbound::akra_work_host_port::ReadResponse;
use crate::domain::akra_work::speech::{PartState, finished, legacy_part};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Ledger {
    snapshot: WorkSnapshot,
    last: Option<(WorkBatch, CommitResult)>,
}

struct Fake(Arc<Mutex<Ledger>>);

impl ManyProjectStore for Fake {
    fn snapshot(&self, after: u64) -> StoreResult<WorkSnapshot> {
        let mut snapshot = self.0.lock().unwrap().snapshot.clone();
        snapshot.said.retain(|s| s.number > after);
        snapshot.source_projects.retain(|number, _| *number > after);
        Ok(snapshot)
    }

    fn commit(&self, batch: &WorkBatch, _: Limits) -> StoreResult<CommitResult> {
        let mut ledger = self.0.lock().unwrap();
        if let Some((known, result)) = &ledger.last
            && known == batch
        {
            return Ok(result.clone());
        }
        let mut next = ledger.snapshot.clone();
        let mut result = CommitResult::default();
        for work in &batch.works {
            if work.version != 0 || next.works.iter().any(|w| w.id == work.id) {
                return Err(AkraWorkStoreError::Stale);
            }
            next.works.push(Work {
                version: 1,
                ..work.clone()
            });
            result.versions.push(1);
        }
        for reply in &batch.said {
            let number = next.said.len() as u64 + 1;
            next.said.push(Said {
                number,
                ..reply.clone()
            });
            if !reply.read_pieces.is_empty() && !batch.source_projects.is_empty() {
                next.source_projects
                    .insert(number, batch.source_projects.clone());
            }
            result.numbers.push(number);
        }
        next.parts.extend(batch.parts.clone());
        ledger.snapshot = next;
        ledger.last = Some((batch.clone(), result.clone()));
        Ok(result)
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

fn example() -> (Arc<Mutex<Ledger>>, WorkBatch) {
    let json: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let mut read: ReadResponse =
        serde_json::from_value(json["manyProjects"]["read"].clone()).unwrap();
    let ledger = Arc::new(Mutex::new(Ledger::default()));
    ledger
        .lock()
        .unwrap()
        .snapshot
        .said
        .push(read.said.remove(0));
    let mut work = read.works.remove(0).work;
    work.version = 0;
    let batch = WorkBatch {
        works: vec![work],
        parts: read.parts.unwrap(),
        said: read.said,
        ..WorkBatch::default()
    };
    (ledger, batch)
}

#[test]
fn a_reply_to_one_part_does_not_lose_the_other_on_restart() {
    let (ledger, batch) = example();
    let result = Fake(ledger.clone())
        .commit(&batch, Limits::default())
        .unwrap();
    let restarted = Fake(ledger);
    assert_eq!(restarted.commit(&batch, Limits::default()).unwrap(), result);
    let mut now = restarted.snapshot(0).unwrap();
    assert_eq!(now.works.len(), 1);
    assert_eq!(now.said.len(), 2);
    assert_eq!(now.parts[0].id.work_id(1), now.works[0].id);
    assert_ne!(now.parts[0].id.plan_id(1), now.parts[1].id.plan_id(1));
    assert_ne!(now.parts[0].id.work_id(1), now.parts[0].id.work_id(2));
    assert_eq!(now.parts[1].state, PartState::Asking);
    assert!(!finished(1, &now.parts));
    now.parts[1].state = PartState::Answered;
    assert!(finished(1, &now.parts));
    assert!(!finished(2, &now.parts));
    assert_eq!(legacy_part(&now.said[0], None).state, PartState::Unheard);
    assert_eq!(
        legacy_part(&now.said[0], Some(&now.said[1])).state,
        PartState::Answered
    );
}

#[test]
fn stale_second_work_changes_neither_the_first_version_nor_the_ledger() {
    let (ledger, mut batch) = example();
    let store = Fake(ledger);
    let before = store.snapshot(0).unwrap();
    batch.works.push(Work {
        id: "second".into(),
        version: 2,
        ..batch.works[0].clone()
    });
    assert!(matches!(
        store.commit(&batch, Limits::default()),
        Err(AkraWorkStoreError::Stale)
    ));
    assert_eq!(batch.works[0].version, 0);
    assert_eq!(store.snapshot(0).unwrap(), before);
}
