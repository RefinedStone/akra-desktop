//! Persist the pre-strict v1 shape, close and reopen the fixture DB, then exercise
//! the current host decisions. This fixture is not the production store adapter.
use super::super::*;
use crate::application::port::outbound::akra_work_code_port::{CodeFile, LocatedFile, PinnedFile};
use crate::application::port::outbound::akra_work_store_port::{
    CommitResult, PendingPiece, StoreResult, WorkBatch, WorkChange, WorkSnapshot,
};
use crate::domain::akra_work::{
    Budget, Said, WorkRepository,
    attempt::{Attempt, Receipt},
    share::Limits,
    speech::ProjectKey,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const NOW: i64 = 1_000_000;

fn work() -> Work {
    Work {
        id: "legacy-work".into(),
        version: 4,
        project: "alpha".into(),
        project_id: Some(ProjectKey {
            id: "project".into(),
            generation: 1,
        }),
        repository: Some(WorkRepository {
            id: "R_1".into(),
            workspace: "fixture".into(),
            base_branch: "dev".into(),
        }),
        goal: "feature".into(),
        check: None,
        revision: 3,
        stage: WorkStage::Done,
        decisions: vec![],
        questions: vec![],
        sheet: vec![],
        chunks: vec![],
        budget: Budget {
            sends_left: 9,
            until: NOW + WEEK,
        },
    }
}

struct Code {
    baseline: Option<PinnedFile>,
    current_reads: AtomicUsize,
    baseline_reads: AtomicUsize,
}

impl Code {
    fn new(text: Option<&str>) -> Self {
        Self {
            baseline: text.map(|text| PinnedFile {
                commit: "a".repeat(40),
                text: text.into(),
            }),
            current_reads: AtomicUsize::new(0),
            baseline_reads: AtomicUsize::new(0),
        }
    }

    fn current(&self) -> PinnedFile {
        self.current_reads.fetch_add(1, Ordering::SeqCst);
        PinnedFile {
            commit: "b".repeat(40),
            text: r#"{"flag":false}"#.into(),
        }
    }
}

impl AkraWorkCodePort for Code {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        unreachable!()
    }
    fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
        unreachable!()
    }
    fn read_at(&self, root: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        assert_eq!(root, "fixture");
        assert_eq!(
            path, "prefs.json",
            "never reinterpret the adopted source path"
        );
        if revision == "origin/dev" {
            return Ok(Some(self.current()));
        }
        assert_eq!(
            revision,
            "a".repeat(40),
            "read only the immutable adopted commit"
        );
        self.baseline_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.baseline.as_ref().map(|f| PinnedFile {
            commit: f.commit.clone(),
            text: f.text.clone(),
        }))
    }
    fn watch_file(&self, root: &str, previous: &str, path: &str) -> Result<Option<LocatedFile>> {
        assert_eq!(root, "fixture");
        assert_eq!(path, "prefs.json");
        assert!(previous == "a".repeat(40) || previous == "b".repeat(40));
        Ok(Some(LocatedFile {
            path: path.into(),
            file: self.current(),
        }))
    }
}

fn legitimate_row(w: &Work) -> Row {
    let mut r = track(
        w,
        "prefs.json".into(),
        "/flag".into(),
        &"a".repeat(40),
        "old-pass",
        NOW,
        &Code::new(Some(r#"{"flag":true}"#)),
    )
    .unwrap();
    r.dot = Some("dot".into());
    r.repairs_left = 2;
    r.deadline = NOW + WEEK;
    r
}

/// Model the old ledger's serialized v1 expected value (including last-wins
/// decimals/duplicates), not a fresh adoption under the new parser.
fn reopen(w: &Work, r: &Row, expected_v1: Value) -> (Work, Row) {
    let mut old = serde_json::to_value(r).unwrap();
    old["expected"] = expected_v1;
    old.as_object_mut().unwrap().remove("ci");
    let path = crate::test_utils::platform_safe_temp_dir()
        .join(format!("akra-v4-legacy-{:016x}.db", rand::random::<u64>()));
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE legacy (work TEXT, watch TEXT)")
            .unwrap();
        db.execute(
            "INSERT INTO legacy VALUES (?1, ?2)",
            [serde_json::to_string(w).unwrap(), old.to_string()],
        )
        .unwrap();
    }
    let (work, watch): (String, String) = {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.query_row("SELECT work, watch FROM legacy", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
    };
    std::fs::remove_file(path).unwrap();
    (
        serde_json::from_str(&work).unwrap(),
        serde_json::from_str(&watch).unwrap(),
    )
}

// No mutable storage or sender: authorization must be refused even before any
// newly persisted observation has retired the legacy reservation.
struct Ledger(Row);
impl AkraWorkStorePort for Ledger {
    fn many(&self) -> Option<&dyn ManyProjectStore> {
        Some(self)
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
    fn work(&self, _: &str) -> StoreResult<Option<Work>> {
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
        Ok(vec![self.0.clone()])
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

fn invalid_cases() -> Vec<(Code, Value)> {
    let mut wrong_commit = Code::new(Some(r#"{"flag":true}"#));
    wrong_commit.baseline.as_mut().unwrap().commit = "f".repeat(40);
    vec![
        (
            Code::new(Some(r#"{"flag":false,"flag":true}"#)),
            json!(true),
        ),
        (Code::new(Some(r#"{"flag":1.5}"#)), json!(1.5)),
        (Code::new(None), json!(true)),
        (wrong_commit, json!(true)),
        (Code::new(Some(r#"{"flag":false}"#)), json!(true)),
    ]
}

#[test]
fn legacy_invalid_baseline_becomes_unknown_without_recheck_or_repair_reservation() {
    let w = work();
    let r = legitimate_row(&w);
    for (code, expected) in invalid_cases() {
        let (mut w, mut r) = reopen(&w, &r, expected);
        let access = observe(&w, &mut r, &code, NOW + 1, Some("dot".into())).unwrap();
        assert_eq!(r.watch.current_state(&access), Some(WatchState::Unknown));
        assert_eq!(r.watch.state(), WatchState::Unknown);
        assert_eq!(r.last_commit, "a".repeat(40));
        assert!(access.current_head.is_none());
        assert!(access.allowed_dots.is_empty());
        assert!(!access.cycle_enabled);
        assert!(r.watch.problem().is_none());
        assert!(r.watch.results().is_empty());
        assert!(r.watch.pending().is_none());
        assert!(r.follow_up.is_none());
        assert!(r.dot.is_none());
        assert_eq!(r.repairs_left, 0);
        assert_eq!(code.current_reads.load(Ordering::SeqCst), 0);
        assert!(reserve(&mut w, &mut r, &access, true).is_err());
        assert!(reserve(&mut w, &mut r, &access, false).is_err());
        assert!(w.chunks.is_empty());
        assert_eq!(w.stage, WorkStage::Done);
        assert_eq!(w.budget.sends_left, 9);
    }
}

#[test]
fn preexisting_legacy_reservation_must_reprove_baseline_before_dispatch_or_merge() {
    let mut w = work();
    let mut r = legitimate_row(&w);
    let valid = Code::new(Some(r#"{"flag":true}"#));
    let access = observe(&w, &mut r, &valid, NOW + 1, Some("dot".into())).unwrap();
    reserve(&mut w, &mut r, &access, false).unwrap();
    assert!(authorized(
        &Ledger(r.clone()),
        &w,
        NOW + 1,
        Some("dot"),
        Some(&valid)
    ));
    for (code, expected) in invalid_cases() {
        let (mut w, r) = reopen(&w, &r, expected);
        let ledger = Ledger(r);
        assert!(!authorized(&ledger, &w, NOW + 1, Some("dot"), Some(&code)));
        w.chunks[0].state = ChunkState::Merged;
        assert!(!authorized(&ledger, &w, NOW + 1, Some("dot"), Some(&code)));
        assert_eq!(code.current_reads.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn supported_v1_adoption_survives_restart_with_its_original_scope() {
    let w = work();
    let r = legitimate_row(&w);
    let (mut w, mut r) = reopen(&w, &r, json!(true));
    let code = Code::new(Some(r#"{"flag":true,"ratio":1.25}"#));
    let access = observe(&w, &mut r, &code, NOW + 1, Some("dot".into())).unwrap();
    assert_eq!(
        r.watch.current_state(&access),
        Some(WatchState::ReproducedFailure)
    );
    assert_eq!(r.repairs_left, 2);
    reserve(&mut w, &mut r, &access, false).unwrap();
    assert!(authorized(
        &Ledger(r),
        &w,
        NOW + 1,
        Some("dot"),
        Some(&code)
    ));
    assert!(code.baseline_reads.load(Ordering::SeqCst) >= 2);
}

#[test]
fn a_mismatched_source_address_cannot_read_a_different_baseline() {
    let w = work();
    let mut r = legitimate_row(&w);
    r.path = "different.json".into();
    let (mut w, mut r) = reopen(&w, &r, json!(true));
    let code = Code::new(Some(r#"{"flag":true}"#));
    let access = observe(&w, &mut r, &code, NOW + 1, Some("dot".into())).unwrap();
    assert_eq!(r.watch.current_state(&access), Some(WatchState::Unknown));
    assert!(reserve(&mut w, &mut r, &access, true).is_err());
    assert!(r.dot.is_none());
    assert_eq!(r.repairs_left, 0);
    assert_eq!(code.baseline_reads.load(Ordering::SeqCst), 0);
    assert_eq!(code.current_reads.load(Ordering::SeqCst), 0);
}

#[test]
fn cached_failure_is_not_authority_and_recovered_evidence_never_restores_old_grant() {
    let w = work();
    let mut r = legitimate_row(&w);
    let valid = Code::new(Some(r#"{"flag":true}"#));
    let access = observe(&w, &mut r, &valid, NOW + 1, Some("dot".into())).unwrap();
    assert_eq!(
        r.watch.current_state(&access),
        Some(WatchState::ReproducedFailure)
    );
    let (mut w, mut r) = reopen(&w, &r, json!(true));
    let lost = Code::new(None);
    let access = observe(&w, &mut r, &lost, NOW + 2, Some("dot".into())).unwrap();
    assert_eq!(r.watch.current_state(&access), Some(WatchState::Unknown));
    assert!(reserve(&mut w, &mut r, &access, false).is_err());
    assert_eq!(lost.current_reads.load(Ordering::SeqCst), 0);
    let (mut w, mut r) = reopen(&w, &r, json!(true));
    // The exact baseline later becomes readable, but the old automatic grant
    // remains withdrawn. A person may authorize a new explicit one-time repair.
    let access = observe(&w, &mut r, &valid, NOW + 3, Some("dot".into())).unwrap();
    assert_eq!(
        r.watch.current_state(&access),
        Some(WatchState::ReproducedFailure)
    );
    assert!(r.dot.is_none());
    assert_eq!(r.repairs_left, 0);
    assert!(reserve(&mut w, &mut r, &access, false).is_err());
    assert!(w.chunks.is_empty());
    assert_eq!(w.budget.sends_left, 9);
}
