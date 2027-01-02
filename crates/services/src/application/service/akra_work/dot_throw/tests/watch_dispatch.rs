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

struct ProjectsPort(Arc<AtomicUsize>);
impl AkraWorkProjectPort for ProjectsPort {
    fn lock_changes(&self) -> u64 {
        self.0.load(Ordering::SeqCst) as u64
    }
    fn resolve(
        &self,
        _: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> std::result::Result<(String, WorkRepository), RepositoryIssue> {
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
}

struct WatchCode {
    remote: DuringLookup,
    calls: AtomicUsize,
    store: Arc<FakeStore>,
    settings: Arc<FakeSettings>,
    account: Arc<Mutex<String>>,
    clock: Arc<AtomicI64>,
    locks: Arc<AtomicUsize>,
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
        }
        Ok(BROKEN.into())
    }
}

fn dispatch(lookup: DuringLookup) -> (World, Arc<WatchCode>, Result<Attempt, DotThrowError>) {
    let world = World::new();
    let locks = Arc::new(AtomicUsize::new(0));
    world
        .service
        .projects
        .set(Arc::new(ProjectsPort(locks.clone())))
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
    });
    world.service.watch_code.set(code.clone()).ok().unwrap();
    let mut work = work();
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
    let mut last_try = i64::MIN;
    let result = world
        .service
        .send_newest(&[], attempt, &mut last_try, &Materials::default());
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
