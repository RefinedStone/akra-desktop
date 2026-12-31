use super::*;
use crate::application::port::outbound::project_context_store_port::{
    ProjectGeneration, StoreResult,
};
use crate::application::port::outbound::talk_index_port::{TalkSearch, TalkTerm};
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
pub(super) struct Data {
    pub calls: Vec<&'static str>,
    pub status: ContextStatus,
    pub projects: Vec<Project>,
    pub pieces: Vec<Piece>,
    pub reads: Vec<Vec<String>>,
    pub searches: Vec<TalkSearch>,
    pub hits: Vec<TalkMatch>,
    pub lends: Vec<Lend>,
    pub generations: Vec<ProjectGeneration>,
    pub fail_save: bool,
    pub fail_add: bool,
    pub discovered: Vec<Project>,
    pub forgotten: Vec<ForgottenProject>,
    pub fail_forget: bool,
    pub fail_clear_at: Option<&'static str>,
    pub version: Option<String>,
    pub source_ids: Vec<String>,
    pub originals: Vec<String>,
    /// 목록을 물을 때마다 Claude 의 대화도 물었는지이다.
    pub asked_claude: Vec<bool>,
    /// 모델이 낼 벡터와, 모델이 받은 글이다. 벡터가 비어 있으면 모델이 오류를 낸다.
    pub vector: Option<Vec<f32>>,
    pub embedded: Vec<String>,
}

#[derive(Default)]
pub(super) struct Fake(pub Mutex<Data>);

impl Fake {
    fn call(&self, name: &'static str) -> MutexGuard<'_, Data> {
        let mut data = self.0.lock().unwrap();
        data.calls.push(name);
        data
    }
}

pub(super) fn service(data: Data) -> (ProjectContextService, Arc<Fake>) {
    let initial = data.status;
    let fake = Arc::new(Fake(Mutex::new(data)));
    let sources = fake.clone();
    let originals = fake.clone();
    let collection = fake.clone();
    let listing = fake.clone();
    let model = fake.clone();
    let inputs = ContextInputs {
        now_ms: Box::new(|| NOW),
        meaning: Box::new(move |text| {
            let mut data = model.0.lock().unwrap();
            data.embedded.push(text.to_owned());
            let vector = data.vector.clone();
            anyhow::ensure!(vector.as_ref().is_none_or(|it| !it.is_empty()), "broken");
            Ok(vector)
        }),
        source_ids: Box::new(move |_| Ok(originals.call("originals").originals.clone())),
        list_projects: Box::new(move |asked| {
            let mut data = listing.0.lock().unwrap();
            assert_eq!(asked.enabled, data.status.enabled);
            data.asked_claude.push(asked.claude_talks);
            let mut listed = data.projects.clone();
            listed.extend(
                data.discovered
                    .iter()
                    .filter(|p| !data.projects.iter().any(|existing| existing.id == p.id))
                    .cloned(),
            );
            Ok(listed
                .into_iter()
                .enumerate()
                .map(|(i, project)| ListedProject {
                    project,
                    talks: i as u64 + 7,
                    repository_unclear: false,
                })
                .collect())
        }),
        source: Box::new(move |project, _, address| {
            let data = sources.call("source");
            if address != format!("{project}/대화/한마디") {
                return Ok(None);
            }
            Ok(Some(Source {
                text: Some("처음 기록은 파란 꽃이다. 두 번째 기록은 노란 꽃이다.".into()),
                version: data.version.clone(),
            }))
        }),
        reading: Box::new(move |change| {
            let mut data = collection.call("reading");
            if matches!(
                (&change, data.fail_clear_at),
                (ReadingChange::Set(false), Some("stop"))
                    | (ReadingChange::IndexCleared(_), Some("count"))
            ) {
                return Err(ProjectContextError::Stale);
            }
            let progress = &mut data.status.progress;
            match change {
                ReadingChange::Set(true) => progress.state = ReadState::Reading,
                ReadingChange::Set(false) => progress.state = ReadState::Stopped,
                ReadingChange::IndexCleared(_) => {
                    assert_eq!(progress.state, ReadState::Stopped);
                    progress.read_talks = 0;
                    progress.failed_talks = 0;
                }
            }
            Ok(*progress)
        }),
    };
    (
        ProjectContextService::new(fake.clone(), fake.clone(), initial, inputs),
        fake,
    )
}

fn same(piece: &Piece, reference: &PieceRef) -> bool {
    piece.id == reference.piece_id && piece.project_id == reference.project_id
}

fn check(data: &Data, id: &str, generation: u64) -> StoreResult<()> {
    if !data
        .projects
        .iter()
        .any(|p| p.id == id && p.generation == generation)
    {
        return Err(ProjectContextStoreError::Stale);
    }
    Ok(())
}

impl ProjectContextStorePort for Fake {
    fn status(&self) -> StoreResult<ContextStatus> {
        Ok(self.call("status").status)
    }
    fn configure(
        &self,
        enabled: bool,
        locked: &[String],
        claude: bool,
    ) -> StoreResult<ContextStatus> {
        let mut data = self.call("configure");
        if data.fail_save {
            return Err(ProjectContextStoreError::Stale);
        }
        if locked
            .iter()
            .any(|id| !data.projects.iter().any(|p| &p.id == id))
        {
            return Err(ProjectContextStoreError::Stale);
        }
        data.status.enabled = enabled;
        data.status.claude_talks = enabled && claude;
        for p in &mut data.projects {
            p.locked |= locked.contains(&p.id);
        }
        Ok(data.status)
    }
    fn projects(&self) -> StoreResult<Vec<Project>> {
        Ok(self.call("projects").projects.clone())
    }
    fn project(&self, id: &str) -> StoreResult<Option<Project>> {
        Ok(self
            .call("project")
            .projects
            .iter()
            .find(|p| p.id == id)
            .cloned())
    }
    fn add_projects(&self, projects: &[Project]) -> StoreResult<()> {
        let mut data = self.call("add_projects");
        if data.fail_add {
            return Err(ProjectContextStoreError::Stale);
        }
        for project in projects {
            if !data.projects.iter().any(|p| p.id == project.id)
                && !data.forgotten.iter().any(|p| p.project_id == project.id)
            {
                data.projects.push(project.clone());
            }
        }
        Ok(())
    }
    fn add_place(&self, _: &str, _: &ProjectPlace) -> StoreResult<()> {
        panic!("unused");
    }
    fn save_project(&self, project: &Project, expected: u64) -> StoreResult<()> {
        let mut data = self.call("save_project");
        check(&data, &project.id, expected)?;
        *data
            .projects
            .iter_mut()
            .find(|p| p.id == project.id)
            .unwrap() = project.clone();
        Ok(())
    }
    fn pieces(&self, ids: &[String]) -> StoreResult<Vec<Piece>> {
        let mut data = self.call("pieces");
        data.reads.push(ids.to_vec());
        Ok(data
            .pieces
            .iter()
            .filter(|p| ids.contains(&p.project_id))
            .cloned()
            .collect())
    }
    fn piece(&self, reference: &PieceRef) -> StoreResult<Option<Piece>> {
        Ok(self
            .call("piece")
            .pieces
            .iter()
            .find(|p| same(p, reference))
            .cloned())
    }
    fn save_piece(
        &self,
        piece: &Piece,
        covers: Option<&PieceRef>,
        expected: u64,
    ) -> StoreResult<()> {
        let mut data = self.call("save_piece");
        check(&data, &piece.project_id, expected)?;
        if data.fail_save {
            return Err(ProjectContextStoreError::SecretInText);
        }
        if let Some(old) = covers {
            let previous = data.pieces.iter_mut().find(|p| same(p, old)).unwrap();
            previous.covered_by = Some(piece.id.clone());
        }
        data.pieces
            .retain(|p| p.project_id != piece.project_id || p.id != piece.id);
        data.pieces.push(piece.clone());
        Ok(())
    }
    fn delete_piece(&self, reference: &PieceRef, expected: u64) -> StoreResult<()> {
        let mut data = self.call("delete_piece");
        check(&data, &reference.project_id, expected)?;
        data.pieces.retain(|p| !same(p, reference));
        Ok(())
    }
    fn save_lends(&self, lends: &[Lend], generations: &[ProjectGeneration]) -> StoreResult<()> {
        let mut data = self.call("save_lends");
        if data.fail_save {
            return Err(ProjectContextStoreError::Stale);
        }
        for g in generations {
            check(&data, &g.project_id, g.generation)?;
        }
        data.generations = generations.to_vec();
        data.lends.extend_from_slice(lends);
        Ok(())
    }
    fn lends(&self, _: &PieceRef) -> StoreResult<Vec<Lend>> {
        panic!("use attempt_lends")
    }
    fn attempt_lends(&self, attempts: &[String]) -> StoreResult<Vec<Lend>> {
        Ok(self
            .call("attempt_lends")
            .lends
            .iter()
            .filter(|l| attempts.contains(&l.attempt_id))
            .cloned()
            .collect())
    }
    fn forget(&self, id: &str, expected: u64, sources: &[String]) -> StoreResult<ForgottenProject> {
        let mut data = self.call("forget");
        check(&data, id, expected)?;
        data.projects.retain(|p| p.id != id);
        data.pieces.retain(|p| p.project_id != id);
        data.lends.retain(|l| l.piece.project_id != id);
        let marker = ForgottenProject {
            project_id: id.into(),
            generation: expected + 1,
            source_ids: sources.to_vec(),
        };
        data.forgotten.push(marker.clone());
        Ok(marker)
    }
    fn forgotten(&self) -> StoreResult<Vec<ForgottenProject>> {
        Ok(self.call("forgotten").forgotten.clone())
    }
    fn forget_talks(&self, _: &str, _: &[String]) -> StoreResult<()> {
        panic!("only M16 forgets later talks")
    }
    fn save_progress(&self, _: &ReadProgress) -> StoreResult<()> {
        panic!("only M16 writes progress")
    }
}

impl TalkIndexPort for Fake {
    fn put(&self, _: &[IndexedTalk], _: &TalkCheckpoint) -> StoreResult<()> {
        panic!("only M16 collects")
    }
    fn checkpoint(&self, _: TalkProvider, _: &str) -> StoreResult<Option<TalkCheckpoint>> {
        panic!("only M16 collects")
    }
    fn checkpoints(&self) -> StoreResult<Vec<TalkCheckpoint>> {
        panic!("only M16 collects")
    }
    fn find(&self, request: &TalkSearch) -> StoreResult<Vec<TalkMatch>> {
        let mut data = self.call("index");
        data.searches.push(request.clone());
        Ok(data
            .hits
            .iter()
            .filter(|h| request.allowed_projects.contains(&h.excerpt.project_id))
            .filter(|h| {
                let talks = request.talks.as_ref();
                talks.is_none_or(|it| it.iter().any(|it| it.source_id == h.excerpt.source_id))
            })
            .take(request.limit)
            .cloned()
            .collect())
    }
    fn weigh(&self, _: &[String], _: &[String]) -> StoreResult<Vec<Vec<TalkTerm>>> {
        // 색인을 읽지 못해도 조각은 답이 된다. 낱말을 그대로 같은 무게로 본다.
        Err(ProjectContextStoreError::Stale)
    }
    fn source_ids(&self, _: &str) -> StoreResult<Vec<String>> {
        Ok(self.call("source_ids").source_ids.clone())
    }
    fn forget(&self, forgotten: &ForgottenProject) -> StoreResult<()> {
        let mut data = self.call("forget_index");
        assert!(data.forgotten.contains(forgotten));
        if data.fail_forget {
            return Err(ProjectContextStoreError::Stale);
        }
        data.hits
            .retain(|h| h.excerpt.project_id != forgotten.project_id);
        Ok(())
    }
    fn clear(&self, id: Option<&str>) -> StoreResult<()> {
        let mut data = self.call("clear");
        assert_eq!(data.status.progress.state, ReadState::Stopped);
        if data.fail_clear_at == Some("clear") {
            return Err(ProjectContextStoreError::Stale);
        }
        data.hits
            .retain(|h| id.is_some_and(|id| id != h.excerpt.project_id));
        data.source_ids.clear();
        Ok(())
    }
}
