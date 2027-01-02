use super::super::super::host::guard::dispatch::{basis, fixture_reserved_repair};
use super::*;
use crate::application::port::outbound::akra_work_code_port::{
    AkraWorkCodePort, CodeFile, PinnedFile,
};
use crate::application::port::outbound::akra_work_project_port::{
    AkraWorkProjectPort, RepositoryIssue,
};
use crate::application::port::outbound::akra_work_store_port::{
    CommitResult, ManyProjectStore, PendingPiece, StoreResult, WatchRecord, WorkBatch, WorkSnapshot,
};
use crate::domain::akra_work::share::Limits;
use crate::domain::akra_work::speech::ProjectKey;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

impl ManyProjectStore for FakeStore {
    fn watches(&self) -> StoreResult<Vec<WatchRecord>> {
        Ok(self.watch_rows.lock().unwrap().clone())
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

struct ProjectsPort {
    locks: Arc<AtomicUsize>,
    unavailable: Arc<AtomicBool>,
}
impl AkraWorkProjectPort for ProjectsPort {
    fn lock_changes(&self) -> u64 {
        self.locks.load(Ordering::SeqCst) as u64
    }
    fn resolve(
        &self,
        _: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> std::result::Result<(String, WorkRepository), RepositoryIssue> {
        if self.unavailable.load(Ordering::SeqCst) {
            return Err(RepositoryIssue::ProjectUnavailable);
        }
        Ok(("sample-booking".into(), expected.unwrap().clone()))
    }
}

const BASELINE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BROKEN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const NEW_HEAD: &str = "cccccccccccccccccccccccccccccccccccccccc";

#[derive(Clone, Copy, Debug)]
enum DuringLookup {
    Current,
    Advanced,
    Unavailable,
    Revoke,
    DotOff,
    ReviewerOff,
    ChangeAccount,
    Stop,
    LockChanged,
    Deadline,
    ReplaceAttempt,
    Generation,
    Repository,
    Branch,
    Decision,
}

struct WatchCode {
    remote: DuringLookup,
    calls: AtomicUsize,
    store: Arc<FakeStore>,
    settings: Arc<FakeSettings>,
    account: Arc<Mutex<String>>,
    clock: Arc<AtomicI64>,
    locks: Arc<AtomicUsize>,
    project_unavailable: Arc<AtomicBool>,
    gate: Mutex<Option<(Sender<()>, Receiver<()>)>>,
}

impl AkraWorkCodePort for WatchCode {
    fn paths(&self, _: &WorkRepository) -> Result<Vec<String>> {
        unreachable!()
    }
    fn read(&self, _: &WorkRepository, _: &[String]) -> Result<Vec<CodeFile>> {
        unreachable!()
    }
    fn read_at(&self, _: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        assert_eq!(path, "prefs.json");
        let (commit, text) = match revision {
            BASELINE => (BASELINE, r#"{"flag":true}"#),
            "origin/dev" | BROKEN => (BROKEN, r#"{"flag":false}"#),
            other => panic!("unexpected local revision {other}"),
        };
        Ok(Some(PinnedFile {
            commit: commit.into(),
            text: text.into(),
        }))
    }
    fn remote_dev_head(&self, repository: &WorkRepository) -> Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(repository.id.0, "repo-sample-1");
        assert_eq!(repository.base_branch.0, "dev");
        if let Some((started, release)) = self.gate.lock().unwrap().take() {
            started.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        match self.remote {
            DuringLookup::Current => {}
            DuringLookup::Advanced => return Ok(NEW_HEAD.into()),
            DuringLookup::Unavailable => bail!("remote unavailable"),
            DuringLookup::Revoke => {
                let mut rows = self.store.watch_rows.lock().unwrap();
                rows[0].dot = None;
                rows[0].version += 1;
            }
            DuringLookup::DotOff => self
                .settings
                .now
                .lock()
                .unwrap()
                .on
                .retain(|e| *e != Engine::Dot),
            DuringLookup::ReviewerOff => self
                .settings
                .now
                .lock()
                .unwrap()
                .on
                .retain(|e| *e != Engine::Codex),
            DuringLookup::ChangeAccount => *self.account.lock().unwrap() = "other".into(),
            DuringLookup::Stop => self.store.edit_work(|w| w.stage = WorkStage::Stopped),
            DuringLookup::LockChanged => {
                self.locks.fetch_add(1, Ordering::SeqCst);
            }
            DuringLookup::Deadline => {
                self.clock.fetch_add(86_400_001, Ordering::SeqCst);
            }
            DuringLookup::ReplaceAttempt => self
                .store
                .edit_work(|w| w.chunks[0].attempt_id = Some("replacement".into())),
            DuringLookup::Generation => self
                .store
                .edit_work(|w| w.project_id.as_mut().unwrap().generation += 1),
            DuringLookup::Repository => self
                .store
                .edit_work(|w| w.repository.as_mut().unwrap().id = "replacement".into()),
            DuringLookup::Branch => self
                .store
                .edit_work(|w| w.repository.as_mut().unwrap().base_branch = "main".into()),
            DuringLookup::Decision => self.store.edit_work(|w| {
                w.decisions
                    .push(decision("changed", "ask", Some("different")))
            }),
        }
        Ok(BROKEN.into())
    }
}

fn fixture(lookup: DuringLookup) -> (World, Arc<WatchCode>, Attempt) {
    let world = World::new();
    let locks = Arc::new(AtomicUsize::new(0));
    let project_unavailable = Arc::new(AtomicBool::new(false));
    world
        .service
        .projects
        .set(Arc::new(ProjectsPort {
            locks: locks.clone(),
            unavailable: project_unavailable.clone(),
        }))
        .ok()
        .unwrap();
    let code = Arc::new(WatchCode {
        remote: lookup,
        calls: AtomicUsize::new(0),
        store: world.store.clone(),
        settings: world.settings.clone(),
        account: world.account.clone(),
        clock: world.clock.clone(),
        locks,
        project_unavailable,
        gate: Mutex::default(),
    });
    world.service.watch_code.set(code.clone()).ok().unwrap();
    let mut work = work();
    // The fixture bypasses SqliteAkraWorkStore::save: a persisted work
    // has already advanced from its initial version zero.
    work.version = 1;
    work.project_id = Some(ProjectKey {
        id: "p1".into(),
        generation: 1,
    });
    work.repository.as_mut().unwrap().base_branch = "dev".into();
    work.stage = WorkStage::Done;
    work.chunks.clear();
    work.decisions.clear();
    let row = fixture_reserved_repair(&mut work, code.as_ref(), BASELINE, START, DOT);
    assert_eq!(row.last_commit, BROKEN);
    let chunk = &mut work.chunks[0];
    chunk.state = ChunkState::Building;
    chunk.attempt_id = Some("a-1".into());
    work.budget.sends_left -= 1; // first send reservation already charged
    let attempt = Attempt {
        id: "a-1".into(),
        work_id: work.id.clone(),
        chunk_id: Some(chunk.id.clone()),
        role: Role::Build,
        engine: Engine::Dot,
        model: None,
        revision: chunk.revision,
        started_at: START,
        state: AttemptState::Sending,
        throw: Some(Throw {
            dot_id: DOT.into(),
            room_id: ROOM.into(),
            account: ACCOUNT.into(),
            messages: vec![ThrowMessage {
                request_id: "request-1".into(),
                kind: MessageKind::First,
                text: "restore flag".into(),
                sent: None,
                not_sent: false,
            }],
        }),
        candidates: vec![],
        linked: None,
        findings: vec![],
        observation: None,
        granted_projects: None,
    };
    *world.store.works.lock().unwrap() = vec![work];
    world.store.watch_rows.lock().unwrap().push(row);
    world.store.attempts.lock().unwrap().push(attempt.clone());
    assert!(basis(world.store.as_ref(), &world.store.works().unwrap()[0]).is_ok());
    (world, code, attempt)
}

fn send(world: &World, attempt: Attempt) -> Result<Attempt, DotThrowError> {
    let last_try = world.service.turn();
    world
        .service
        .send_newest(&[], attempt, last_try, &Materials::default())
}

fn dispatch(lookup: DuringLookup) -> (World, Arc<WatchCode>, Result<Attempt, DotThrowError>) {
    let (world, code, attempt) = fixture(lookup);
    let result = send(&world, attempt);
    (world, code, result)
}

#[test]
fn stale_local_ref_or_revoked_remote_lookup_cannot_dispatch_a_reserved_repair() {
    for lookup in [
        DuringLookup::Advanced,
        DuringLookup::Unavailable,
        DuringLookup::Revoke,
        DuringLookup::DotOff,
        DuringLookup::ReviewerOff,
        DuringLookup::ChangeAccount,
        DuringLookup::Stop,
        DuringLookup::LockChanged,
        DuringLookup::Deadline,
        DuringLookup::ReplaceAttempt,
        DuringLookup::Generation,
        DuringLookup::Repository,
        DuringLookup::Branch,
        DuringLookup::Decision,
    ] {
        let (world, code, result) = dispatch(lookup);
        assert!(result.is_err(), "{lookup:?}");
        assert_eq!(code.calls.load(Ordering::SeqCst), 1, "{lookup:?}");
        assert_eq!(world.dots.calls.load(Ordering::SeqCst), 0, "{lookup:?}");
        let stored = world.store.attempt("a-1");
        assert!(messages(&stored)[0].not_sent, "{lookup:?}");
        assert!(messages(&stored)[0].sent.is_none());
        assert_eq!(world.store.works().unwrap()[0].budget.sends_left, 4);
    }
}

#[test]
fn exact_remote_head_allows_only_the_prepaid_repair() {
    let (world, code, result) = dispatch(DuringLookup::Current);
    assert!(result.is_ok());
    assert_eq!(code.calls.load(Ordering::SeqCst), 1);
    assert_eq!(world.dots.calls.load(Ordering::SeqCst), 1);
    assert_eq!(world.store.works().unwrap()[0].budget.sends_left, 4);
    assert!(messages(&world.store.attempt("a-1"))[0].sent.is_some());
}

#[test]
fn initially_revoked_locked_expired_or_unavailable_repairs_never_query_remote() {
    for reason in [
        "revoked",
        "locked",
        "expired",
        "project lost",
        "review engine off",
    ] {
        let (world, code, attempt) = fixture(DuringLookup::Current);
        match reason {
            "revoked" => code.store.watch_rows.lock().unwrap()[0].dot = None,
            "locked" => code.project_unavailable.store(true, Ordering::SeqCst),
            "expired" => world.wait(86_400_001),
            "project lost" => code.store.edit_work(|w| w.project_id = None),
            "review engine off" => world
                .settings
                .now
                .lock()
                .unwrap()
                .on
                .retain(|e| *e != Engine::Codex),
            _ => unreachable!(),
        }
        assert!(send(&world, attempt).is_err(), "{reason}");
        assert_eq!(code.calls.load(Ordering::SeqCst), 0, "{reason}");
        assert_eq!(world.dots.calls(), 0, "{reason}");
        assert!(
            messages(&world.store.attempt("a-1"))[0].not_sent,
            "{reason}"
        );
    }
}

#[test]
fn blocked_remote_lookup_does_not_hold_the_unrelated_stop_send_lock() {
    let (world, code, attempt) = fixture(DuringLookup::Current);
    let mut other = work();
    other.id = "w-2".into();
    other.stage = WorkStage::Stopped;
    other.chunks[0].attempt_id = Some("b-1".into());
    let mut stopped_attempt = attempt.clone();
    stopped_attempt.id = "b-1".into();
    stopped_attempt.work_id = other.id.clone();
    stopped_attempt.chunk_id = Some(other.chunks[0].id.clone());
    stopped_attempt.revision = other.chunks[0].revision;
    stopped_attempt.started_at = START - MIN_GAP_MS;
    stopped_attempt.state = AttemptState::Moved;
    let first = stopped_attempt
        .throw
        .as_mut()
        .unwrap()
        .messages
        .first_mut()
        .unwrap();
    first.request_id = "b-first".into();
    first.sent = Some(SentMessage {
        message_id: world.dots.put(Some("b-first"), "prior", false),
        at: START - MIN_GAP_MS,
        service_time: true,
    });
    world.store.works.lock().unwrap().push(other);
    world.store.attempts.lock().unwrap().push(stopped_attempt);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    *code.gate.lock().unwrap() = Some((started_tx, release_rx));
    std::thread::scope(|scope| {
        let repair = scope.spawn(|| send(&world, attempt));
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        world.wait(MIN_GAP_MS); // retain the existing send spacing policy
        let (stopped_tx, stopped_rx) = mpsc::channel();
        let world_ref = &world;
        scope.spawn(move || {
            stopped_tx
                .send(world_ref.service.follow_up("w-2", "b-1", FollowUp::Stop))
                .unwrap()
        });
        let stopped = stopped_rx.recv_timeout(Duration::from_secs(2));
        release_tx.send(()).unwrap(); // release even if the old implementation blocks
        assert!(
            stopped.is_ok_and(|r| r.is_ok()),
            "Stop must finish while the remote read is blocked"
        );
        assert!(
            repair.join().unwrap().is_err(),
            "an intervening send invalidates the repair reservation"
        );
    });
    assert_eq!(world.dots.calls(), 1);
    assert!(messages(&world.store.attempt("a-1"))[0].not_sent);
    assert_eq!(
        messages(&world.store.attempt("b-1")).last().unwrap().kind,
        MessageKind::Stop
    );
}
