//! Actual progress handler, projection and committed reply, using only a
//! synthetic ledger/catalogue. Every model/provider boundary panics.
use super::*;
use crate::application::port::outbound::{
    akra_work_bot_port::{AkraWorkBotPort, AkraWorkBotRequest},
    akra_work_project_port::RepositoryIssue,
    akra_work_store_port::{
        AkraWorkStoreError, AkraWorkStorePort, CommitResult, EngineSettingsPort, ManyProjectStore,
        PendingPiece, StoreResult, WorkChange, WorkSnapshot,
    },
    dots_port::{
        DotActivityItem, DotActivityTopicPage, DotLiveListener, DotMessagePage, DotRoomMessages,
        DotSendReceipt, DotSummary, DotsPort,
    },
};
use crate::application::service::akra_work::{dot_throw::DotThrowService, look::LookService};
use crate::domain::{
    akra_work::{
        Budget, Chunk, ChunkState, Work, WorkRepository, WorkStage,
        attempt::{Attempt, AttemptState, LinkedBy, LinkedPull, PullRef, Receipt, Role},
        engine::{Engine, EngineSettings},
        share::Limits,
    },
    project_context::ListedProject,
};
use akra_ports::test_utils::project_context::FakeProjectContext;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

const AT: i64 = 1_000;
struct NoEffects;
impl DotsPort for NoEffects {
    fn list_dots(&self) -> Result<Vec<DotSummary>> {
        panic!("unexpected provider")
    }
    fn room_messages(&self, _: &str) -> Result<DotRoomMessages> {
        panic!("unexpected provider")
    }
    fn watch_room(&self, _: &str, _: DotLiveListener) -> Result<Box<dyn Send>> {
        panic!("unexpected provider")
    }
    fn send_room_message(&self, _: &str, _: &str) -> Result<()> {
        panic!("unexpected send")
    }
    fn send_room_request(&self, _: &str, _: &str, _: &str, _: &str) -> Result<DotSendReceipt> {
        panic!("unexpected send")
    }
    fn room_messages_after(&self, _: &str, _: &str) -> Result<DotMessagePage> {
        panic!("unexpected provider")
    }
    fn activity_topics(&self, _: &str, _: Option<&str>) -> Result<DotActivityTopicPage> {
        panic!("unexpected provider")
    }
    fn activity_items(&self, _: &str, _: &str) -> Result<Vec<DotActivityItem>> {
        panic!("unexpected provider")
    }
}
impl AkraWorkBotPort for NoEffects {
    fn read(&self, _: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        panic!("unexpected model call")
    }
}
impl EngineSettingsPort for NoEffects {
    fn load(&self) -> EngineSettings {
        EngineSettings::default()
    }
    fn save(&self, _: &EngineSettings) -> Result<()> {
        panic!("unexpected permission change")
    }
}

#[derive(Clone, Copy)]
enum SnapshotMode {
    Current,
    Changed,
    Unavailable,
}

struct Ledger {
    work: Work,
    attempt: Attempt,
    spoken: Mutex<Vec<Said>>,
    committed_sources: Mutex<std::collections::BTreeSet<ProjectKey>>,
    mode: SnapshotMode,
}
impl AkraWorkStorePort for Ledger {
    fn many(&self) -> Option<&dyn ManyProjectStore> {
        Some(self)
    }
    fn say(&self, _: &Said) -> StoreResult<u64> {
        panic!("fixture speech is seeded")
    }
    fn said(&self, after: u64) -> StoreResult<Vec<Said>> {
        Ok(self
            .spoken
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.number > after)
            .cloned()
            .collect())
    }
    fn works(&self) -> StoreResult<Vec<Work>> {
        Ok(vec![self.work.clone()])
    }
    fn work(&self, id: &str) -> StoreResult<Option<Work>> {
        assert_eq!(id, self.work.id);
        let mut work = self.work.clone();
        if matches!(self.mode, SnapshotMode::Changed) {
            work.version += 1;
        }
        Ok(Some(work))
    }
    fn attempts(&self, id: Option<&str>) -> StoreResult<Vec<Attempt>> {
        assert_eq!(id, Some(self.work.id.as_str()));
        if matches!(self.mode, SnapshotMode::Unavailable) {
            return Err(AkraWorkStoreError::Storage(anyhow::anyhow!(
                "fixture unavailable"
            )));
        }
        Ok(vec![self.attempt.clone()])
    }
    fn receipts(&self, _: &str) -> StoreResult<Vec<Receipt>> {
        panic!("unexpected receipt lookup")
    }
    fn save(&self, _: &mut Work, _: WorkChange<'_>) -> StoreResult<()> {
        panic!("answer must not change the Work")
    }
    fn save_and_say(&self, _: &mut Work, _: &[Attempt], _: &Said) -> StoreResult<u64> {
        panic!("answer must not change the Work")
    }
}
impl ManyProjectStore for Ledger {
    fn snapshot(&self, _: u64) -> StoreResult<WorkSnapshot> {
        panic!("unexpected full snapshot")
    }
    fn commit(&self, batch: &WorkBatch, _: Limits) -> StoreResult<CommitResult> {
        assert!(
            batch.works.is_empty()
                && batch.attempts.is_empty()
                && batch.receipts.is_empty()
                && batch.pieces.is_empty()
        );
        assert_eq!(batch.said.len(), 1);
        assert_eq!(batch.parts.len(), 1);
        let mut reply = batch.said[0].clone();
        reply.number = 2;
        self.spoken.lock().unwrap().push(reply);
        *self.committed_sources.lock().unwrap() = batch.source_projects.clone();
        Ok(CommitResult {
            numbers: vec![2],
            ..Default::default()
        })
    }
    fn reserve_listen(&self, _: &[u64]) -> StoreResult<bool> {
        panic!("unexpected model reservation")
    }
    fn pending_pieces(&self) -> StoreResult<Vec<PendingPiece>> {
        Ok(vec![])
    }
    fn finish_piece(&self, _: &str) -> StoreResult<()> {
        panic!("unexpected piece change")
    }
}

#[derive(Default)]
struct LocalOnly(AtomicUsize);
impl AkraWorkProjectPort for LocalOnly {
    fn lock_changes(&self) -> u64 {
        0
    }
    fn local(&self, key: &ProjectKey) -> Result<(String, String, String), RepositoryIssue> {
        assert_eq!(key.id, "p1");
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(("owner/sample".into(), "fixture".into(), "dev".into()))
    }
    fn resolve(
        &self,
        _: &ProjectKey,
        _: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        panic!("unexpected remote repository lookup")
    }
}

fn fixture(
    mode: SnapshotMode,
) -> (
    Arc<AkraWorkHost>,
    ListenService,
    Arc<Ledger>,
    Arc<LocalOnly>,
) {
    let project = Project {
        id: "p1".into(),
        name: "sample".into(),
        aliases: vec![],
        places: vec![ProjectPlace::Repository {
            repository_id: "local-repo".into(),
            workspace: "fixture".into(),
        }],
        locked: false,
        generation: 1,
    };
    let key = key(&project);
    let pull = PullRef {
        repository_id: "R_1".into(),
        number: 12,
        head_sha: "1".repeat(40),
    };
    let work = Work {
        id: "said-11".into(),
        version: 8,
        revision: 3,
        project: "owner/sample".into(),
        project_id: Some(key.clone()),
        repository: Some(WorkRepository {
            id: "R_1".into(),
            workspace: "fixture".into(),
            base_branch: "dev".into(),
        }),
        goal: "private goal".into(),
        check: None,
        stage: WorkStage::Doing,
        decisions: vec![],
        questions: vec![],
        sheet: vec![],
        chunks: vec![Chunk {
            id: "chunk".into(),
            title: "private title".into(),
            task: "private task".into(),
            needs: vec![],
            keeps: vec![],
            expected_lines: 1,
            model: None,
            revision: 3,
            state: ChunkState::Checking,
            note: None,
            attempt_id: Some("builder".into()),
            pull: Some(pull.clone()),
        }],
        budget: Budget {
            sends_left: 0,
            until: AT + 1,
        },
    };
    let attempt = Attempt {
        id: "builder".into(),
        work_id: work.id.clone(),
        chunk_id: Some("chunk".into()),
        role: Role::Build,
        engine: Engine::Dot,
        model: None,
        revision: 3,
        started_at: 1,
        state: AttemptState::Passed,
        throw: None,
        candidates: vec![],
        linked: Some(LinkedPull {
            pull,
            linked_by: LinkedBy::Reply,
        }),
        findings: vec![],
        observation: None,
        granted_projects: None,
    };
    let ask = Said {
        number: 1,
        who: Speaker::Me,
        text: "진행 상황 알려줘".into(),
        at: AT,
        work_id: None,
        answers: vec![],
        workspace: Some("fixture".into()),
        read_pieces: vec![],
        project_candidates: vec![],
        project_id: Some(key.id.clone()),
        question_number: None,
    };
    let store = Arc::new(Ledger {
        work,
        attempt,
        spoken: Mutex::new(vec![ask]),
        committed_sources: Mutex::default(),
        mode,
    });
    let effects = Arc::new(NoEffects);
    let throws = Arc::new(DotThrowService::new(
        store.clone(),
        effects.clone(),
        effects.clone(),
        Box::new(|| None),
        Box::new(|| AT),
    ));
    let look = LookService::new(
        store.clone(),
        effects.clone(),
        Box::new(|_| panic!("unexpected PR provider lookup")),
        throws.clone(),
        Box::new(|| None),
        Box::new(|| AT),
    );
    let host = AkraWorkHost::new(
        store.clone(),
        throws,
        look,
        Box::new(|_| panic!("unexpected repository resolver")),
        Box::new(|| AT),
        None,
    );
    let context = Arc::new(FakeProjectContext::default());
    {
        let mut state = context.state.lock().unwrap();
        state.status.enabled = true;
        state.listed.projects = vec![ListedProject {
            project: project.clone(),
            talks: 0,
            repository_unclear: false,
        }];
    }
    assert!(host.connect_project_context(context).is_ok());
    let local = Arc::new(LocalOnly::default());
    host.connect_many_projects(true, Some(local.clone()))
        .unwrap();
    // No planner or background model is needed: this is the cache the
    // already-tested preparation path publishes for this exact project.
    host.prepared.lock().unwrap().by_project.insert(
        key,
        Entry {
            repo: "owner/sample".into(),
            root: "fixture".into(),
            branch: "dev".into(),
            sha: "2".repeat(40),
            at: AT,
            places: project.places,
            complete_index: true,
            stages: vec![],
        },
    );
    let listener = ListenService::new(store.clone(), effects.clone(), effects);
    (host, listener, store, local)
}

#[test]
fn actual_progress_handler_uses_live_projection_and_refuses_mixed_ledger_versions() {
    for mode in [
        SnapshotMode::Current,
        SnapshotMode::Changed,
        SnapshotMode::Unavailable,
    ] {
        let (host, listener, store, local) = fixture(mode);
        assert!(host.answer_progress(&listener).unwrap());
        assert!(
            !host.answer_progress(&listener).unwrap(),
            "same speech already answered"
        );
        let spoken = store.spoken.lock().unwrap();
        assert_eq!(spoken.len(), 2);
        let reply = &spoken[1];
        assert_eq!(reply.answers, [1]);
        assert_eq!(reply.at, AT);
        assert_eq!(local.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            *store.committed_sources.lock().unwrap(),
            [store.work.project_id.clone().unwrap()]
                .into_iter()
                .collect()
        );
        assert!(!reply.text.contains("private"));
        if matches!(mode, SnapshotMode::Current) {
            // Real status_of detects budget 0 with no live bots. The caller
            // does not supply WaitReason or the linked PR text.
            assert!(reply.text.contains("예산 소진") && reply.text.contains("장부판 8"));
            assert!(reply.text.contains(&format!("PR #12 @ {}", "1".repeat(40))));
            assert!(reply.text.contains("원격 미확인"));
        } else {
            assert!(reply.text.contains("세부 상태 미확인"));
            assert!(
                !reply.text.contains("장부판")
                    && !reply.text.contains("PR #")
                    && !reply.text.contains("예산 소진")
            );
        }
    }
}
