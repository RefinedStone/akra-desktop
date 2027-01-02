use super::*;
use crate::application::port::outbound::project_context_store_port::{
    ProjectGeneration, StoreResult,
};
use crate::application::port::outbound::project_places_port::{FoundProject, FoundRepository};
use crate::application::port::outbound::talk_index_port::{TalkMatch, TalkSearch, TalkTerm};
use crate::application::port::outbound::thread_transcript_port::ThreadTextFragment;
use crate::domain::project_context::{ContextStatus, Lend, Piece, PieceRef};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

pub(super) type Hook = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub(super) struct Data {
    pub status: ContextStatus,
    pub projects: Vec<Project>,
    pub found: Vec<FoundProject>,
    pub talks: Vec<(TalkProvider, Talk)>,
    pub pages: BTreeMap<String, Vec<TalkPage>>,
    pub errors: BTreeSet<String>,
    pub checkpoints: BTreeMap<String, TalkCheckpoint>,
    pub indexed: BTreeMap<(String, String), IndexedTalk>,
    pub forgotten: Vec<ForgottenProject>,
    pub reads: Vec<(String, Option<String>)>,
    pub places_input: Vec<Talk>,
    pub lists: usize,
    pub listed: Vec<TalkProvider>,
    pub writes: usize,
    /// 다음에 상태를 읽은 바로 뒤에 동의를 거둔다.
    pub taken_back: bool,
    pub adds: Vec<String>,
    pub reject: BTreeSet<String>,
    pub index_reads: usize,
    /// 스스로 잠겼다고 들은 수이다.
    pub locks: usize,
}

#[derive(Default)]
pub(super) struct Fake {
    pub data: Mutex<Data>,
    pub idle: AtomicBool,
    /// 지난 시간의 초이다.
    pub passed: AtomicI64,
    pub on_read: Mutex<Option<Hook>>,
    pub on_list: Mutex<Option<Hook>>,
    pub on_add: Mutex<Option<Hook>>,
}

pub(super) struct Reader {
    provider: TalkProvider,
    fake: Arc<Fake>,
}

impl TalkSourcePort for Reader {
    fn talks(&self, go_on: &dyn Fn() -> bool) -> anyhow::Result<Vec<Talk>> {
        let listed = {
            let mut d = self.fake.data.lock().unwrap();
            d.lists += 1;
            d.listed.push(self.provider);
            d.talks
                .iter()
                .filter(|(p, _)| *p == self.provider)
                .map(|(_, t)| t.clone())
                .collect()
        };
        let hook = self.fake.on_list.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        anyhow::ensure!(go_on(), "the list was stopped");
        let failed = &self.fake.data.lock().unwrap().errors;
        anyhow::ensure!(!failed.contains(&source_key(self.provider, "")), "no list");
        Ok(listed)
    }

    fn talk_after(&self, id: &str, position: Option<&str>) -> anyhow::Result<TalkPage> {
        let key = source_key(self.provider, id);
        let hook = self.fake.on_read.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        let mut d = self.fake.data.lock().unwrap();
        d.reads.push((key.clone(), position.map(str::to_owned)));
        if d.errors.contains(&key) {
            anyhow::bail!("fixture read failed");
        }
        let pages = d.pages.get(&key).cloned().unwrap_or_default();
        let next = position
            .and_then(|position| {
                pages
                    .iter()
                    .position(|p| p.position.as_deref() == Some(position))
            })
            .map_or(0, |i| i + 1);
        Ok(pages.get(next).cloned().unwrap_or_else(|| TalkPage {
            position: position.map(str::to_owned),
            ..Default::default()
        }))
    }
}

impl ProjectPlacesPort for Fake {
    fn projects(&self, talks: &[Talk]) -> Vec<FoundProject> {
        let mut d = self.data.lock().unwrap();
        d.places_input = talks.to_vec();
        d.found.clone()
    }

    fn repository(&self, _: &str) -> Option<FoundRepository> {
        None
    }

    fn identify(&self, _: &str) -> Option<ProjectPlace> {
        panic!("collection must never write to a repository");
    }
}

impl ProjectContextStorePort for Fake {
    fn status(&self) -> StoreResult<ContextStatus> {
        let mut d = self.data.lock().unwrap();
        let status = d.status;
        d.status.claude_talks &= !std::mem::take(&mut d.taken_back);
        Ok(status)
    }
    fn configure(
        &self,
        enabled: bool,
        locked: &[String],
        claude: bool,
    ) -> StoreResult<ContextStatus> {
        let mut d = self.data.lock().unwrap();
        if locked
            .iter()
            .any(|id| !d.projects.iter().any(|p| &p.id == id))
        {
            return Err(ProjectContextStoreError::Stale);
        }
        for p in &mut d.projects {
            p.locked |= locked.contains(&p.id);
        }
        d.status.enabled = enabled;
        d.status.claude_talks = enabled && claude;
        d.writes += 1;
        Ok(d.status)
    }
    fn projects(&self) -> StoreResult<Vec<Project>> {
        Ok(self.data.lock().unwrap().projects.clone())
    }
    fn project(&self, id: &str) -> StoreResult<Option<Project>> {
        Ok(self
            .data
            .lock()
            .unwrap()
            .projects
            .iter()
            .find(|p| p.id == id)
            .cloned())
    }
    fn add_projects(&self, projects: &[Project]) -> StoreResult<()> {
        let hook = self.on_add.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook();
        }
        let mut d = self.data.lock().unwrap();
        d.writes += 1;
        for p in projects {
            d.adds.push(p.id.clone());
            if d.reject.contains(&p.id) {
                return Err(ProjectContextStoreError::SecretInText);
            }
            if !d.projects.iter().any(|old| old.id == p.id)
                && !d.forgotten.iter().any(|m| m.project_id == p.id)
            {
                d.projects.push(p.clone());
            }
        }
        Ok(())
    }
    fn add_place(&self, id: &str, place: &ProjectPlace) -> StoreResult<()> {
        let mut d = self.data.lock().unwrap();
        d.writes += 1;
        let project = d.projects.iter_mut().find(|p| p.id == id).unwrap();
        project.places.push(place.clone());
        Ok(())
    }
    fn save_project(&self, _: &Project, _: u64) -> StoreResult<()> {
        panic!("collection must never overwrite a project");
    }
    fn pieces(&self, _: &[String]) -> StoreResult<Vec<Piece>> {
        Ok(vec![])
    }
    fn piece(&self, _: &PieceRef) -> StoreResult<Option<Piece>> {
        panic!("unused");
    }
    fn save_piece(&self, _: &Piece, _: Option<&PieceRef>, _: u64) -> StoreResult<()> {
        panic!("unused");
    }
    fn delete_piece(&self, _: &PieceRef, _: u64) -> StoreResult<()> {
        panic!("unused");
    }
    fn save_lends(&self, _: &[Lend], _: &[ProjectGeneration]) -> StoreResult<()> {
        panic!("unused");
    }
    fn lends(&self, _: &PieceRef) -> StoreResult<Vec<Lend>> {
        panic!("unused");
    }
    fn attempt_lends(&self, _: &[String]) -> StoreResult<Vec<Lend>> {
        panic!("unused");
    }
    fn forget(
        &self,
        id: &str,
        generation: u64,
        sources: &[String],
    ) -> StoreResult<ForgottenProject> {
        let mut d = self.data.lock().unwrap();
        d.projects.retain(|p| p.id != id);
        let marker = ForgottenProject {
            project_id: id.into(),
            generation: generation + 1,
            source_ids: sources.to_vec(),
        };
        d.forgotten.push(marker.clone());
        Ok(marker)
    }
    fn forgotten(&self) -> StoreResult<Vec<ForgottenProject>> {
        Ok(self.data.lock().unwrap().forgotten.clone())
    }
    fn forget_talks(&self, id: &str, sources: &[String]) -> StoreResult<()> {
        let mut d = self.data.lock().unwrap();
        d.writes += 1;
        let marker = d.forgotten.iter_mut().find(|it| it.project_id == id);
        marker.unwrap().source_ids.extend_from_slice(sources);
        Ok(())
    }
    fn save_progress(&self, progress: &ReadProgress) -> StoreResult<()> {
        let mut d = self.data.lock().unwrap();
        d.writes += 1;
        d.status.progress = *progress;
        Ok(())
    }
}

impl TalkIndexPort for Fake {
    fn put(&self, talks: &[IndexedTalk], checkpoint: &TalkCheckpoint) -> StoreResult<()> {
        let mut d = self.data.lock().unwrap();
        let key = source_key(checkpoint.provider, &checkpoint.source_id);
        if forgotten(&d.forgotten, &checkpoint.project_id, &key)
            || d.checkpoints.get(&key).is_some_and(|old| {
                old.project_id != checkpoint.project_id || old.generation != checkpoint.generation
            })
        {
            return Err(ProjectContextStoreError::Stale);
        }
        for t in talks {
            assert_eq!(t.project_id, checkpoint.project_id);
            assert_eq!(t.provider, checkpoint.provider);
            assert_eq!(t.generation, checkpoint.generation);
            d.indexed
                .insert((key.clone(), t.item_id.clone()), t.clone());
        }
        d.checkpoints.insert(key, checkpoint.clone());
        d.writes += 1;
        Ok(())
    }
    fn checkpoint(&self, _: TalkProvider, _: &str) -> StoreResult<Option<TalkCheckpoint>> {
        unreachable!("M16 reads all checkpoints at once, not one for each talk")
    }
    fn checkpoints(&self) -> StoreResult<Vec<TalkCheckpoint>> {
        let mut d = self.data.lock().unwrap();
        d.index_reads += 1;
        Ok(d.checkpoints.values().cloned().collect())
    }
    fn find(&self, _: &TalkSearch) -> StoreResult<Vec<TalkMatch>> {
        Ok(vec![])
    }
    fn weigh(&self, _: &[String], _: &[String]) -> StoreResult<Vec<Vec<TalkTerm>>> {
        unreachable!("M16 does not weigh terms")
    }
    fn source_ids(&self, id: &str) -> StoreResult<Vec<String>> {
        Ok(self
            .data
            .lock()
            .unwrap()
            .checkpoints
            .iter()
            .filter(|(_, c)| c.project_id == id)
            .map(|(key, _)| key.clone())
            .collect())
    }
    fn forget(&self, marker: &ForgottenProject) -> StoreResult<()> {
        let mut d = self.data.lock().unwrap();
        d.checkpoints
            .retain(|key, c| c.project_id != marker.project_id && !marker.source_ids.contains(key));
        d.indexed.retain(|(key, _), t| {
            t.project_id != marker.project_id && !marker.source_ids.contains(key)
        });
        Ok(())
    }
    fn clear(&self, id: Option<&str>) -> StoreResult<()> {
        let mut d = self.data.lock().unwrap();
        d.checkpoints
            .retain(|_, c| id.is_some_and(|id| c.project_id != id));
        d.indexed
            .retain(|_, t| id.is_some_and(|id| t.project_id != id));
        Ok(())
    }
}

pub(super) fn project(id: &str, path: &str) -> Project {
    Project {
        id: id.into(),
        name: format!("별밭-{id}"),
        aliases: vec![],
        places: vec![ProjectPlace::Folder { path: path.into() }],
        locked: false,
        generation: 0,
    }
}

/// 지어낸 말을 한 때이다.
pub(super) const SAID: i64 = 86_400_000;

pub(super) fn page(item: &str, cursor: &str, more: bool) -> TalkPage {
    TalkPage {
        fragments: vec![ThreadTextFragment {
            item_id: item.into(),
            source: "user".into(),
            text: "지어낸 꽃밭 기록".into(),
            said_at: Some(SAID),
        }],
        position: Some(cursor.into()),
        more,
    }
}

pub(super) fn add_talk(
    fake: &Arc<Fake>,
    provider: TalkProvider,
    id: &str,
    path: &str,
    updated: i64,
) {
    let mut d = fake.data.lock().unwrap();
    d.talks.push((
        provider,
        Talk {
            id: id.into(),
            cwd: path.into(),
            updated_at: updated,
            repository: None,
        },
    ));
    d.pages.insert(
        source_key(provider, id),
        vec![page("one", "opaque:cursor/1", false)],
    );
}

pub(super) fn collector(fake: &Arc<Fake>) -> Arc<ProjectContextCollectService> {
    let idle = fake.clone();
    let clock = fake.clone();
    let told = fake.clone();
    Arc::new(ProjectContextCollectService::new(
        fake.clone(),
        fake.clone(),
        fake.clone(),
        vec![
            CollectionSource {
                provider: TalkProvider::Codex,
                reader: Arc::new(Reader {
                    provider: TalkProvider::Codex,
                    fake: fake.clone(),
                }),
            },
            CollectionSource {
                provider: TalkProvider::Claude,
                reader: Arc::new(Reader {
                    provider: TalkProvider::Claude,
                    fake: fake.clone(),
                }),
            },
        ],
        CollectionInputs {
            idle: Box::new(move || idle.idle.load(Ordering::SeqCst)),
            now_ms: Box::new(move || {
                1_800_000_000_000 + clock.passed.load(Ordering::SeqCst) * 1000
            }),
            locked: Box::new(move || told.data.lock().unwrap().locks += 1),
        },
    ))
}

pub(super) fn fixture(enabled: bool) -> (Arc<ProjectContextCollectService>, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    fake.idle.store(true, Ordering::SeqCst);
    {
        let mut d = fake.data.lock().unwrap();
        d.status.enabled = enabled;
        d.found.push(FoundProject {
            project: project("garden", "/fixture/garden"),
            folders: vec!["/fixture/garden".into()],
            old_ids: Vec::new(),
            candidates: None,
            is_doubtful: false,
        });
    }
    (collector(&fake), fake)
}

/// 켰는지만 정한 물음이다. Claude 의 대화는 읽지 않는다.
pub(super) fn asked(enabled: bool) -> ContextStatus {
    ContextStatus {
        enabled,
        ..ContextStatus::default()
    }
}

pub(super) fn finish(service: &ProjectContextCollectService) {
    for _ in 0..1000 {
        if service.step().unwrap() == CollectionStep::Done {
            return;
        }
    }
    panic!("collection did not finish");
}
