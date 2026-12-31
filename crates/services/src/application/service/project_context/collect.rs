//! M16. Event-driven, bounded collection; M18 owns wakeups, idleness and shutdown.
use super::pieces::{ReadingChange, storage};
use crate::application::port::inbound::project_context_port::{
    ContextResult, PROJECT_LIST_UNAVAILABLE_CODE, ProjectContextError,
};
use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError, ProjectContextStorePort,
};
use crate::application::port::outbound::project_places_port::{
    FoundProject, IdentityDoubt, ProjectPlacesPort,
};
use crate::application::port::outbound::talk_index_port::TalkIndexPort;
use crate::application::port::outbound::thread_transcript_port::{Talk, TalkPage, TalkSourcePort};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;
use crate::domain::project_context::{
    ContextStatus, ForgottenProject, IndexedTalk, ListedProject, Project, ProjectPlace,
    ReadProgress, ReadState, TalkCheckpoint, TalkProvider, TalkSpeaker,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

/// Only explicitly configured providers are read. No provider is enabled implicitly.
pub struct CollectionSource {
    pub provider: TalkProvider,
    pub reader: Arc<dyn TalkSourcePort>,
}

pub struct CollectionInputs {
    pub idle: Box<dyn Fn() -> bool + Send + Sync>,
    pub now_ms: Box<dyn Fn() -> i64 + Send + Sync>,
    /// Called after a project was added that nobody saw before and that is locked from the start. It must not wait.
    pub locked: Box<dyn Fn() + Send + Sync>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CollectionStep {
    Waiting,
    Read,
    Failed,
    /// Metadata changed during the step; schedule another step without waiting for an event.
    Continue,
    Done,
}

#[derive(Clone)]
struct Entry {
    source: usize,
    talk: Talk,
    project: Project,
    /// What the ledger does not know yet of the repository of `project`.
    places: Vec<ProjectPlace>,
    /// A removed worktree of one of two or more repositories, or a repository with an identity that is not valid.
    unclear: bool,
    checkpoint: Option<TalkCheckpoint>,
}

impl Entry {
    fn complete(&self) -> bool {
        self.checkpoint.as_ref().is_some_and(|c| c.complete)
    }
}

#[derive(Default)]
struct State {
    epoch: u64,
    shutdown: bool,
    configuring: bool,
    entries: Option<Vec<Entry>>,
    failed: BTreeSet<String>,
    attempted: BTreeSet<String>,
    pending: BTreeMap<String, u64>,
    revision: u64,
    refresh: bool,
    loaded: bool,
    catch_up: bool,
    baseline: Option<ReadProgress>,
    /// Claude 의 대화마다 앞에서 본 `updated_at` 과 그것을 본 때이다. 둘 다 초이다. 목록이 실패해도 남는다.
    claude_seen: BTreeMap<String, (i64, i64)>,
}

/// One step reads at most one bounded page. Control calls never wait for a source read.
/// The index commits text and its opaque cursor together. No timer, model or IO adapter lives here.
/// M18 schedules another step after Read/Failed/Continue, and waits for a control/idle event after Waiting.
pub struct ProjectContextCollectService {
    store: Arc<dyn ProjectContextStorePort>,
    index: Arc<dyn TalkIndexPort>,
    places: Arc<dyn ProjectPlacesPort>,
    sources: Vec<CollectionSource>,
    inputs: CollectionInputs,
    state: Mutex<State>,
    worker: Mutex<()>,
}

impl ProjectContextCollectService {
    pub fn new(
        store: Arc<dyn ProjectContextStorePort>,
        index: Arc<dyn TalkIndexPort>,
        places: Arc<dyn ProjectPlacesPort>,
        sources: Vec<CollectionSource>,
        inputs: CollectionInputs,
    ) -> Self {
        Self {
            store,
            index,
            places,
            sources,
            inputs,
            state: Mutex::new(State {
                catch_up: true,
                ..State::default()
            }),
            worker: Mutex::new(()),
        }
    }

    fn state(&self) -> ContextResult<MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| ProjectContextError::Storage("collection_state".into()))
    }

    /// M7 calls this under its own lock. Only metadata is read, never talk_after.
    /// Existing ledger rows are never saved or overwritten by collection.
    pub fn list_projects(&self, asked: ContextStatus) -> ContextResult<Vec<ListedProject>> {
        let epoch = self.state()?.epoch;
        let mut entries = self.inventory(Some(asked))?;
        {
            let mut state = self.state()?;
            if state.epoch != epoch {
                return Err(ProjectContextError::Stale);
            }
            let status = self.store.status().map_err(storage)?;
            self.hydrate(&mut state, &entries, status.progress);
            if asked.enabled && status.enabled && !state.shutdown && !state.configuring {
                entries = self.publish(entries)?;
                let mut progress = status.progress;
                progress.total_talks = entries.len() as u64;
                // Claude Code 를 그만 읽으면 목록이 줄어든다. 전체보다 많이 읽었다고 하지 않는다.
                let complete = entries.iter().filter(|e| e.complete()).count() as u64;
                progress.read_talks = progress.read_talks.min(complete);
                let left = progress.total_talks - progress.read_talks;
                progress.failed_talks = progress.failed_talks.min(left);
                if progress.state == ReadState::Done
                    && entries.iter().any(|e| e.checkpoint.is_none())
                {
                    progress.state = ReadState::Reading;
                }
                self.store.save_progress(&progress).map_err(storage)?;
                state.refresh = true;
                state.revision += 1;
            }
        }
        let mut listed: Vec<ListedProject> = Vec::new();
        for entry in entries {
            if let Some(row) = listed
                .iter_mut()
                .find(|row| row.project.id == entry.project.id)
            {
                row.talks += 1;
                row.repository_unclear |= entry.unclear;
            } else {
                listed.push(ListedProject {
                    project: entry.project,
                    talks: 1,
                    repository_unclear: entry.unclear,
                });
            }
        }
        if asked.enabled {
            // 원본이 지금 없는 프로젝트이다: Claude Code 를 그만 읽거나, Claude Code 가 오래된 기록을 지웠다.
            // 이미 읽은 것을 잊을 수 있어야 한다.
            for project in self.store.projects().map_err(storage)? {
                if !listed.iter().any(|row| row.project.id == project.id) {
                    let read = self.index.source_ids(&project.id).map_err(storage)?;
                    let talks = read.len() as u64;
                    listed.push(ListedProject {
                        project,
                        talks,
                        repository_unclear: false,
                    });
                }
            }
        }
        Ok(listed)
    }

    /// Those of `folders` that surely start a repository which is neither known nor forgotten. A linked worktree counts as
    /// its main repository, which can be locked.
    pub fn new_folders(&self, folders: &BTreeSet<&str>) -> ContextResult<Vec<String>> {
        let known = self.store.projects().map_err(storage)?;
        let markers = self.store.forgotten().map_err(storage)?;
        let is_place = |path: &str| {
            let mut places = known.iter().flat_map(|project| &project.places);
            places.any(|place| Path::new(place_path(place)) == Path::new(path))
        };
        let is_new = |folder: &str| {
            // The disk is read only for a folder that is not the place of a project.
            !is_place(folder)
                && self.places.repository(folder).is_some_and(|found| {
                    let mut places = known.iter().flat_map(|project| &project.places);
                    let moved = places.any(|place| same_repository(place, &found.place));
                    let known = known.iter().map(|project| &project.id);
                    let mut taken = known.chain(markers.iter().map(|it| &it.project_id));
                    let is_known = moved || is_place(place_path(&found.place));
                    !is_known && !taken.any(|id| found.ids.contains(id))
                })
        };
        let folders = folders.iter().filter(|folder| is_new(folder));
        Ok(folders.map(|folder| folder.to_string()).collect())
    }

    /// A person locked these projects. Each repository gets an identity, so that it stays locked when its folder is moved.
    /// The lock itself is already saved: without an identity it holds for the path.
    pub fn identify(&self, project_ids: &[String]) -> ContextResult<()> {
        let mut projects = self.store.projects().map_err(storage)?;
        projects.retain(|project| project.locked && project_ids.contains(&project.id));
        for project in projects {
            for place in &project.places {
                if let ProjectPlace::Folder { path } = place
                    && let Some(place) = self.places.identify(path)
                {
                    let added = self.store.add_place(&project.id, &place);
                    added.map_err(storage)?;
                }
            }
        }
        Ok(())
    }

    /// Called after a person asked something, never while the answer waits. It finds talks from outside this Gateway,
    /// also while a turn runs. If the sources do not answer now, the next active step looks again.
    pub fn look_again(&self) -> ContextResult<()> {
        {
            let mut state = self.state()?;
            state.revision += 1;
            state.refresh = true;
        }
        // Nobody consents here: this runs outside the lock of M7, so only the ledger tells if Claude may be listed.
        let status = ContextStatus {
            claude_talks: false,
            ..self.store.status().map_err(storage)?
        };
        if status.enabled {
            self.list_projects(status)?;
        }
        Ok(())
    }

    /// Includes not-yet-indexed originals, using the same opaque provider-qualified keys as M3.
    pub fn source_ids(&self, project: &Project) -> ContextResult<Vec<String>> {
        let entries = self.inventory(None)?;
        Ok(entries
            .iter()
            .filter(|entry| entry.project.id == project.id)
            .map(|entry| self.key(entry))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }

    /// Called on turn completion, not periodically. A repeated event is coalesced.
    pub fn turn_finished(&self, provider: TalkProvider, source_id: &str) -> ContextResult<()> {
        let mut state = self.state()?;
        state.revision += 1;
        let revision = state.revision;
        let key = source_key(provider, source_id);
        state.attempted.remove(&key);
        state.pending.insert(key, revision);
        state.refresh = true;
        Ok(())
    }

    /// Cancel a page and arrange one suffix catch-up on the next active step.
    pub fn interrupt(&self) -> ContextResult<()> {
        let mut state = self.state()?;
        state.epoch += 1;
        state.catch_up = true;
        state.refresh = true;
        Ok(())
    }

    /// M18 wraps the whole M7 configure call, not only a notification before it.
    /// While the callback runs, no collection page or discovered-project commit can start.
    /// The lock is released so M7 may reenter list_projects; M7 itself commits its preview
    /// before enabling. Both success and refusal reopen scheduling with a fresh epoch.
    pub fn with_configuration_change<T>(
        &self,
        change: impl FnOnce() -> ContextResult<T>,
    ) -> ContextResult<T> {
        {
            let mut state = self.state()?;
            if state.configuring {
                return Err(ProjectContextError::Stale);
            }
            state.configuring = true;
            state.epoch += 1;
        }
        let result = change();
        let mut state = self.state()?;
        state.configuring = false;
        state.epoch += 1;
        state.catch_up = true;
        state.refresh = true;
        result
    }

    /// Cancels an in-flight page without changing persisted reading/stopped/done intent.
    pub fn shutdown(&self) -> ContextResult<()> {
        let mut state = self.state()?;
        state.shutdown = true;
        state.epoch += 1;
        Ok(())
    }

    /// Wire to M7's ContextInputs.reading. A stopped collector does not restart on a new event.
    pub fn reading(&self, change: ReadingChange) -> ContextResult<ReadProgress> {
        let (epoch, needs_snapshot) = {
            let mut state = self.state()?;
            state
                .baseline
                .get_or_insert(self.store.status().map_err(storage)?.progress);
            let needed = match &change {
                ReadingChange::Set(true) => !state.loaded,
                ReadingChange::IndexCleared(_) => state.entries.is_none(),
                ReadingChange::Set(false) => false,
            };
            (state.epoch, needed)
        };
        let snapshot = if needs_snapshot {
            Some(self.inventory(None)?)
        } else {
            None
        };
        let mut state = self.state()?;
        if state.epoch != epoch || state.shutdown || state.configuring {
            return Err(ProjectContextError::Stale);
        }
        let status = self.store.status().map_err(storage)?;
        if !status.enabled {
            return Err(ProjectContextError::Disabled);
        }
        state.baseline.get_or_insert(status.progress);
        let mut progress = status.progress;
        match change {
            ReadingChange::Set(reading) => {
                progress.state = if reading {
                    ReadState::Reading
                } else {
                    ReadState::Stopped
                };
                if reading {
                    if !state.loaded {
                        self.hydrate(
                            &mut state,
                            snapshot.as_deref().unwrap_or_default(),
                            status.progress,
                        );
                    }
                    state.attempted.clear();
                    state.refresh = true;
                }
            }
            ReadingChange::IndexCleared(project) => {
                progress.state = ReadState::Stopped;
                if state.entries.is_none() {
                    let entries = snapshot.unwrap_or_default();
                    self.hydrate(&mut state, &entries, status.progress);
                    state.entries = Some(entries);
                }
                let entries = state.entries.as_mut().unwrap();
                let mut cleared = BTreeSet::new();
                for entry in entries
                    .iter_mut()
                    .filter(|e| project.as_ref().is_none_or(|id| *id == e.project.id))
                {
                    entry.checkpoint = None;
                    cleared.insert(self.key(entry));
                }
                progress.read_talks = entries
                    .iter()
                    .filter(|e| e.checkpoint.as_ref().is_some_and(|c| c.complete))
                    .count() as u64;
                state
                    .failed
                    .retain(|key| project.is_some() && !cleared.contains(key));
                state
                    .attempted
                    .retain(|key| project.is_some() && !cleared.contains(key));
                progress.failed_talks = state.failed.len() as u64;
                state.refresh = true;
            }
        }
        // The state lock serializes this write with a page commit, not with its slow read.
        self.store.save_progress(&progress).map_err(storage)?;
        state.epoch += 1;
        Ok(progress)
    }

    pub fn step(&self) -> ContextResult<CollectionStep> {
        let _worker = match self.worker.try_lock() {
            Ok(lock) => lock,
            Err(TryLockError::WouldBlock) => return Ok(CollectionStep::Waiting),
            Err(TryLockError::Poisoned(_)) => {
                return Err(ProjectContextError::Storage("collection_worker".into()));
            }
        };
        let epoch = {
            let state = self.state()?;
            if !self.may_read(&state)? {
                return Ok(CollectionStep::Waiting);
            }
            state.epoch
        };
        let (refresh, revision) = {
            let state = self.state()?;
            (state.entries.is_none() || state.refresh, state.revision)
        };
        if refresh {
            let looked_at = (self.inputs.now_ms)() / 1000;
            let entries = self.inventory(None)?;
            let mut state = self.state()?;
            if state.epoch != epoch || !self.may_read(&state)? {
                return Ok(CollectionStep::Waiting);
            }
            let entries = self.publish(entries)?;
            let progress = self.store.status().map_err(storage)?.progress;
            self.hydrate(&mut state, &entries, progress);
            if state.catch_up {
                // Events while OFF or before a process restart are not durable. Probe only
                // the suffix of completed talks once, never their already-read text.
                for entry in &entries {
                    let key = self.key(entry);
                    if entry.complete() && !state.failed.contains(&key) {
                        let revision = state.revision;
                        state.pending.entry(key).or_insert(revision);
                    }
                }
                state.catch_up = false;
            }
            self.grown_claude_talks(&mut state, &entries, looked_at);
            state.entries = Some(entries);
            state.refresh = state.revision != revision;
        }
        let (entry, pending) = {
            let mut state = self.state()?;
            if state.epoch != epoch || !self.may_read(&state)? {
                return Ok(CollectionStep::Waiting);
            }
            let entry = state
                .entries
                .as_ref()
                .and_then(|entries| {
                    entries.iter().find(|entry| {
                        let key = self.key(entry);
                        !state.attempted.contains(&key)
                            && (state.pending.contains_key(&key)
                                || entry.checkpoint.as_ref().is_none_or(|c| !c.complete))
                    })
                })
                .cloned();
            let Some(entry) = entry else {
                if state.refresh {
                    return Ok(CollectionStep::Continue);
                }
                self.save_progress(&state, ReadState::Done)?;
                return Ok(CollectionStep::Done);
            };
            let key = self.key(&entry);
            let pending = state.pending.get(&key).copied();
            if !self.current(&entry)? {
                state
                    .entries
                    .as_mut()
                    .unwrap()
                    .retain(|e| self.key(e) != key);
                return Ok(CollectionStep::Continue);
            }
            // Persist an assignment before the read, even when it fails or the process exits.
            let checkpoint = self.checkpoint(&entry, false);
            if let Err(error) = self.index.put(&[], &checkpoint) {
                return self.failed(&mut state, &entry, pending, error);
            }
            self.save_progress(&state, ReadState::Reading)?;
            (entry, pending)
        };
        {
            let state = self.state()?;
            if state.epoch != epoch || !self.may_read(&state)? {
                return Ok(CollectionStep::Waiting);
            }
        }
        let checkpoint = self.checkpoint(&entry, false);
        let page = self.sources[entry.source]
            .reader
            .talk_after(&entry.talk.id, checkpoint.cursor.as_deref());
        let mut state = self.state()?;
        if state.epoch != epoch || !self.may_read(&state)? {
            return Ok(CollectionStep::Waiting);
        }
        if !self.current(&entry)? {
            let key = self.key(&entry);
            state
                .entries
                .as_mut()
                .unwrap()
                .retain(|e| self.key(e) != key);
            return Ok(CollectionStep::Continue);
        }
        let page = match page {
            Ok(page) if !page.more || page.position != checkpoint.cursor => page,
            Ok(_) | Err(_) => {
                // Do not keep raw errors, which can contain source text or private paths.
                let key = self.key(&entry);
                state.failed.insert(key.clone());
                if state.pending.get(&key).copied() == pending {
                    state.attempted.insert(key);
                }
                self.save_progress(&state, ReadState::Reading)?;
                return Ok(CollectionStep::Failed);
            }
        };
        let talks = self.indexed(&entry, &page);
        let next = TalkCheckpoint {
            cursor: page.position,
            complete: !page.more,
            ..checkpoint
        };
        if let Err(error) = self.index.put(&talks, &next) {
            return self.failed(&mut state, &entry, pending, error);
        }
        let key = self.key(&entry);
        if let Some(saved) = state
            .entries
            .as_mut()
            .and_then(|entries| entries.iter_mut().find(|e| self.key(e) == key))
        {
            saved.checkpoint = Some(next);
        }
        state.failed.remove(&key);
        state.attempted.remove(&key);
        if !page.more && state.pending.get(&key).copied() == pending {
            state.pending.remove(&key);
        }
        self.save_progress(&state, ReadState::Reading)?;
        Ok(CollectionStep::Read)
    }

    fn hydrate(&self, state: &mut State, entries: &[Entry], progress: ReadProgress) {
        let baseline = *state.baseline.get_or_insert(progress);
        if state.loaded {
            return;
        }
        // The port stores cursors, not per-source failures. After an interrupted run
        // with known failures, an incomplete cursor might be failed or still in progress.
        // Keep both for explicit retry instead of automatically rereading a failed source.
        if baseline.failed_talks > 0 {
            let open = |e: &&Entry| e.checkpoint.as_ref().is_some_and(|c| !c.complete);
            let claude = entries.iter().filter(open).filter(|e| self.is_claude(e));
            // Claude 의 실패로 볼 수 있으면, 읽다 만 Codex 의 대화는 이어서 읽는다.
            let only_claude = claude.count() as u64 >= baseline.failed_talks;
            for entry in entries.iter().filter(open) {
                if !only_claude || self.is_claude(entry) {
                    let key = self.key(entry);
                    state.failed.insert(key.clone());
                    if !state.pending.contains_key(&key) {
                        state.attempted.insert(key);
                    }
                }
            }
        }
        state.loaded = true;
    }

    /// Claude Code 는 턴의 끝을 알리지 않는다. 앞의 목록 뒤에 바뀐 대화는 다음 목록에서 뒤를 읽는다.
    fn grown_claude_talks(&self, state: &mut State, entries: &[Entry], looked_at: i64) {
        for entry in entries.iter().filter(|entry| self.is_claude(entry)) {
            let key = self.key(entry);
            let updated_at = entry.talk.updated_at;
            let seen = state
                .claude_seen
                .insert(key.clone(), (updated_at, looked_at));
            let grown = match seen {
                // 본 그 초에 바뀐 파일은 같은 초에 또 바뀌었을 수 있다.
                Some((before, at)) => before != updated_at || before >= at,
                // 시작한 뒤의 목록이 실패했다가 돌아왔다.
                None => entry.complete() && !state.failed.contains(&key),
            };
            if grown {
                state.attempted.remove(&key);
                let revision = state.revision;
                state.pending.entry(key).or_insert(revision);
            }
        }
    }

    fn is_claude(&self, entry: &Entry) -> bool {
        self.sources[entry.source].provider == TalkProvider::Claude
    }

    fn may_read(&self, state: &State) -> ContextResult<bool> {
        if state.shutdown || state.configuring || !(self.inputs.idle)() {
            return Ok(false);
        }
        let status = self.store.status().map_err(storage)?;
        Ok(status.enabled && status.progress.state != ReadState::Stopped)
    }

    fn key(&self, entry: &Entry) -> String {
        source_key(self.sources[entry.source].provider, &entry.talk.id)
    }

    fn checkpoint(&self, entry: &Entry, complete: bool) -> TalkCheckpoint {
        TalkCheckpoint {
            project_id: entry.project.id.clone(),
            generation: entry.project.generation,
            provider: self.sources[entry.source].provider,
            source_id: entry.talk.id.clone(),
            cursor: entry.checkpoint.as_ref().and_then(|c| c.cursor.clone()),
            complete,
        }
    }

    fn current(&self, entry: &Entry) -> ContextResult<bool> {
        let markers = self.store.forgotten().map_err(storage)?;
        if forgotten(&markers, &entry.project.id, &self.key(entry)) {
            return Ok(false);
        }
        Ok(self
            .store
            .project(&entry.project.id)
            .map_err(storage)?
            .is_some_and(|p| p.generation == entry.project.generation))
    }

    fn failed(
        &self,
        state: &mut State,
        entry: &Entry,
        pending: Option<u64>,
        error: ProjectContextStoreError,
    ) -> ContextResult<CollectionStep> {
        if matches!(error, ProjectContextStoreError::Storage(_)) {
            return Err(storage(error));
        }
        let key = self.key(entry);
        state.failed.insert(key.clone());
        if state.pending.get(&key).copied() == pending {
            state.attempted.insert(key);
        }
        self.save_progress(state, ReadState::Reading)?;
        Ok(CollectionStep::Failed)
    }

    fn save_progress(&self, state: &State, read_state: ReadState) -> ContextResult<()> {
        let status = self.store.status().map_err(storage)?;
        if !status.enabled || status.progress.state == ReadState::Stopped {
            return Ok(());
        }
        let entries = state.entries.as_deref().unwrap_or_default();
        let progress = ReadProgress {
            state: read_state,
            total_talks: entries.len() as u64,
            read_talks: entries
                .iter()
                .filter(|e| {
                    e.checkpoint.as_ref().is_some_and(|c| c.complete)
                        && !state.pending.contains_key(&self.key(e))
                        && !state.failed.contains(&self.key(e))
                })
                .count() as u64,
            failed_talks: entries
                .iter()
                .filter(|e| state.failed.contains(&self.key(e)))
                .count() as u64,
        };
        if progress == status.progress {
            return Ok(());
        }
        self.store.save_progress(&progress).map_err(storage)
    }

    fn indexed(&self, entry: &Entry, page: &TalkPage) -> Vec<IndexedTalk> {
        let now = (self.inputs.now_ms)();
        page.fragments
            .iter()
            .filter_map(|fragment| {
                let speaker = match fragment.source.as_str() {
                    "user" => TalkSpeaker::User,
                    "agent" => TalkSpeaker::Agent,
                    _ => return None,
                };
                Some(IndexedTalk {
                    project_id: entry.project.id.clone(),
                    generation: entry.project.generation,
                    provider: self.sources[entry.source].provider,
                    source_id: entry.talk.id.clone(),
                    item_id: fragment.item_id.clone(),
                    speaker,
                    text: fragment.text.clone(),
                    source_version: None,
                    seen_at: now,
                    said_at: fragment.said_at,
                })
            })
            .collect()
    }

    /// 동의가 없으면 Claude 의 기록을 열지 않는다. `asked` 는 아직 장부에 적지 않은 사람의 답이고, 없으면 장부를 따른다.
    fn inventory(&self, asked: Option<ContextStatus>) -> ContextResult<Vec<Entry>> {
        let epoch = self.state()?.epoch;
        let ledger = self.store.status().map_err(storage)?;
        // 동의가 아직 장부에 없다: 켜기 전이거나, 이미 켠 사람이 지금 동의한다.
        let consenting = asked.is_some_and(|it| it.claude_talks) && !ledger.claude_talks;
        let mut talks = Vec::new();
        let mut seen = BTreeSet::new();
        for (source, reader) in self.sources.iter().enumerate() {
            let claude = reader.provider == TalkProvider::Claude;
            // Codex 의 목록을 기다리는 동안 사람이 동의를 거두었을 수 있으므로 열기 바로 전에 본다.
            if claude && !consenting && !self.store.status().map_err(storage)?.claude_talks {
                continue;
            }
            // 파일을 하나 열기 전마다 본다. 거두기는 답하기 전에 `epoch` 를 바꾸므로, 그대로이면 장부를 다시 읽지 않는다.
            let go_on = || {
                !claude
                    || consenting
                    || self.state().is_ok_and(|state| state.epoch == epoch)
                    || self.store.status().is_ok_and(|now| now.claude_talks)
            };
            let listed = match reader.reader.talks(&go_on) {
                Ok(listed) => listed,
                // Codex 의 대화는 그대로 읽는다. 동의할 때는 보일 목록이 없으므로 거절한다.
                Err(_) if claude && !consenting => continue,
                Err(_) => {
                    let reason = PROJECT_LIST_UNAVAILABLE_CODE.into();
                    return Err(ProjectContextError::Refused(reason));
                }
            };
            for talk in listed {
                if seen.insert(source_key(reader.provider, &talk.id)) {
                    talks.push((source, talk));
                }
            }
        }
        talks.sort_by_key(|item| std::cmp::Reverse(item.1.updated_at));
        // Assigned talks still carry repository hints for other, previously unassigned talks.
        let all: Vec<_> = talks.iter().map(|(_, talk)| talk.clone()).collect();
        let found = self.places.projects(&all);
        let saved = self.store.projects().map_err(storage)?;
        let markers = self.store.forgotten().map_err(storage)?;
        let is_marked = |id: &String| markers.iter().any(|marker| marker.project_id == *id);
        // A folder or an identity that was forgotten wins over every project that has it.
        let itself = |it: &FoundProject| {
            let gone = it.old_ids.iter().chain([&it.project.id]).any(is_marked);
            // The marker has no path. When the repository or its identity is gone, its forgotten talks still tell the folder.
            let by_talks = it.candidates.is_some() || it.doubt.is_some();
            let mut here = talks
                .iter()
                .filter(|(_, talk)| by_talks && it.folders.contains(&talk.cwd));
            let gone = gone
                || here.any(|(source, talk)| {
                    let key = source_key(self.sources[*source].provider, &talk.id);
                    markers
                        .iter()
                        .any(|marker| marker.source_ids.contains(&key))
                });
            let project = known(&saved, &it.project).unwrap_or(&it.project);
            (!gone).then(|| project.clone())
        };
        // Other people can change a shared identity. So it can lock or forget a folder, but it never frees one. From the path or
        // from the identity: a forgotten project comes first, then a locked one.
        let trusted = |it: &FoundProject| {
            let project = itself(it)?;
            let is_saved = saved.iter().any(|old| old.id == project.id);
            let claim = match &it.doubt {
                Some(IdentityDoubt::Shared(claim)) => claim,
                Some(IdentityDoubt::Invalid) => {
                    let locked = project.locked || !is_saved;
                    return Some(Project { locked, ..project });
                }
                None => return Some(project),
            };
            if is_marked(&claim.id) {
                return None;
            }
            let mut claimed = known(&saved, claim).unwrap_or(claim).clone();
            for other in &found {
                // Another copy may be known by its path only. It decides for a folder that nobody knows yet.
                let is_same = match &other.doubt {
                    None => other.project.id == claim.id,
                    Some(IdentityDoubt::Shared(same)) => !is_saved && same.id == claim.id,
                    Some(IdentityDoubt::Invalid) => false,
                };
                if is_same {
                    let project = itself(other)?;
                    if !claimed.locked && (project.locked || other.doubt.is_none()) {
                        claimed = project;
                    }
                }
            }
            let stays = project.locked || is_saved && !claimed.locked;
            Some(if stays { project } else { claimed })
        };
        let own: Vec<_> = found.iter().map(|it| (it, trusted(it))).collect();
        let found = own.iter().map(|it| (it.0, owner(&saved, &own, it)));
        let found: Vec<_> = found.collect();
        let checkpoints = self.index.checkpoints().map_err(storage)?;
        let mut checkpoints: BTreeMap<_, _> = checkpoints
            .into_iter()
            .map(|it| (source_key(it.provider, &it.source_id), it))
            .collect();
        let mut entries = Vec::new();
        for (source, talk) in talks {
            let provider = self.sources[source].provider;
            let key = source_key(provider, &talk.id);
            let checkpoint = checkpoints.remove(&key);
            let here = found.iter().find(|it| it.0.folders.contains(&talk.cwd));
            let owner = here.and_then(|(_, project)| project.as_ref());
            let project = if let Some(checkpoint) = &checkpoint {
                // Never reassign, including when the assigned project is now missing or forgotten.
                saved
                    .iter()
                    .find(|p| {
                        p.id == checkpoint.project_id && p.generation == checkpoint.generation
                    })
                    .cloned()
            } else {
                owner.cloned()
            };
            let Some(project) = project else { continue };
            if forgotten(&markers, &project.id, &key) || has_secret(&project) {
                continue;
            }
            let here = here.filter(|_| owner.is_some_and(|owner| owner.id == project.id));
            let places =
                here.map_or_else(Vec::new, |(it, _)| learned(&saved, &found, &project, it));
            let here = here.filter(|(it, _)| it.project.id == project.id);
            let unclear = here.is_some_and(|(it, _)| {
                let candidates = it.candidates.as_ref();
                let is_invalid = matches!(it.doubt, Some(IdentityDoubt::Invalid));
                is_invalid || candidates.is_some_and(|same| same.len() > 1)
            });
            entries.push(Entry {
                source,
                talk,
                project,
                places,
                unclear,
                checkpoint,
            });
        }
        // 켠 뒤에 처음 보는 Claude Code 만의 프로젝트는 언제나 잠근 채로 더한다. 켜기 전에는 사람이 고른다.
        if asked.unwrap_or(ledger).enabled {
            let codex = entries.iter().filter(|entry| !self.is_claude(entry));
            let mut known: BTreeSet<_> = codex.map(|entry| entry.project.id.clone()).collect();
            known.extend(saved.into_iter().map(|project| project.id));
            for entry in &mut entries {
                entry.project.locked |= !known.contains(&entry.project.id);
            }
        }
        Ok(entries)
    }

    /// Caller holds the control gate after checking its snapshot epoch and enabled state.
    fn publish(&self, mut entries: Vec<Entry>) -> ContextResult<Vec<Entry>> {
        let saved = self.store.projects().map_err(storage)?;
        // One invalid project must not roll back unrelated insertions.
        let mut rejected = BTreeSet::new();
        let mut added = BTreeSet::new();
        for entry in &entries {
            if saved.iter().any(|p| p.id == entry.project.id)
                || !added.insert(entry.project.id.clone())
            {
                continue;
            }
            match self
                .store
                .add_projects(std::slice::from_ref(&entry.project))
            {
                Ok(()) => {
                    // A project that was forgotten after `entries` was made is not added.
                    let gone = || matches!(self.store.project(&entry.project.id), Ok(None));
                    if entry.project.locked && !gone() {
                        (self.inputs.locked)();
                    }
                }
                Err(ProjectContextStoreError::SecretInText | ProjectContextStoreError::Stale) => {
                    rejected.insert(entry.project.id.clone());
                }
                Err(error) => return Err(storage(error)),
            }
        }
        let mut added = Vec::new();
        for entry in &entries {
            for place in &entry.places {
                if added.contains(&(&entry.project.id, place)) {
                    continue;
                }
                added.push((&entry.project.id, place));
                match self.store.add_place(&entry.project.id, place) {
                    Ok(()) | Err(ProjectContextStoreError::SecretInText) => {}
                    Err(error) => return Err(storage(error)),
                }
            }
        }
        // Reread the authoritative lock, name and generation after insertion/races.
        let current = self.store.projects().map_err(storage)?;
        let markers = self.store.forgotten().map_err(storage)?;
        entries.retain_mut(|entry| {
            if rejected.contains(&entry.project.id)
                || forgotten(&markers, &entry.project.id, &self.key(entry))
            {
                return false;
            }
            let Some(project) = current.iter().find(|p| p.id == entry.project.id) else {
                return false;
            };
            entry.project = project.clone();
            true
        });
        Ok(entries)
    }
}

fn source_key(provider: TalkProvider, source: &str) -> String {
    let provider = match provider {
        TalkProvider::Codex => "codex",
        TalkProvider::Claude => "claude",
    };
    format!("{provider}:{source}")
}

fn forgotten(markers: &[ForgottenProject], project: &str, source: &str) -> bool {
    markers
        .iter()
        .any(|m| m.project_id == project || m.source_ids.iter().any(|id| id == source))
}

fn place_path(place: &ProjectPlace) -> &str {
    match place {
        ProjectPlace::Repository { workspace, .. } => workspace,
        ProjectPlace::Folder { path } => path,
    }
}

fn same_repository(a: &ProjectPlace, b: &ProjectPlace) -> bool {
    use ProjectPlace::Repository;
    matches!((a, b), (Repository { repository_id: a, .. }, Repository { repository_id: b, .. }) if a == b)
}

/// The project of the ledger that is this repository. A moved one has another path, and one that was saved before it had an
/// identity has another id. So a folder or an identity can fit two projects: then the locked one wins.
fn known<'a>(saved: &'a [Project], found: &Project) -> Option<&'a Project> {
    let same_id = |old: &&Project| old.id == found.id;
    let has = |old: &Project, same: fn(&ProjectPlace, &ProjectPlace) -> bool| {
        let mut places = old.places.iter();
        places.any(|own| found.places.iter().any(|place| same(own, place)))
    };
    let moved = |old: &&Project| has(old, same_repository);
    let same_path = |old: &&Project| has(old, |own, place| place_path(own) == place_path(place));
    let locked = |old: &&Project| old.locked && (same_id(old) || moved(old) || same_path(old));
    let first = saved.iter().find(locked);
    let first = first.or_else(|| saved.iter().find(same_id));
    let first = first.or_else(|| saved.iter().find(moved));
    first.or_else(|| saved.iter().find(same_path))
}

/// Who has the talks of a folder. `own` pairs each found project with the project of its folder itself, or with nothing when a
/// person forgot that folder. A folder that is no longer a repository may be the rest of a removed worktree. The lock of the
/// folder itself comes first. Then it follows the repositories with its address: a forgotten one, then a locked one. With two
/// or more nobody knows which one it was, so it is locked from the start.
fn owner(
    saved: &[Project],
    own: &[(&FoundProject, Option<Project>)],
    (it, project): &(&FoundProject, Option<Project>),
) -> Option<Project> {
    let mut project = project.as_ref()?;
    let candidates = it.candidates.as_ref().filter(|_| !project.locked);
    let Some(candidates) = candidates else {
        return Some(project.clone());
    };
    // What the person already sees in the list keeps its talks, but not when the other one is locked.
    let is_saved = |project: &Project| saved.iter().any(|old| old.id == project.id);
    let wins = |other: &Project, project: &Project| other.locked || !is_saved(project);
    // A folder inside a repository that the ledger knows and that is gone too.
    let inside = |place: &ProjectPlace| match place {
        ProjectPlace::Repository { workspace, .. } => {
            let mut places = it.project.places.iter();
            places.any(|own| Path::new(place_path(own)).starts_with(workspace))
        }
        ProjectPlace::Folder { .. } => false,
    };
    let around = saved.iter().filter(|old| old.places.iter().any(inside));
    if let Some(around) = around.max_by_key(|old| old.locked)
        && wins(around, project)
    {
        project = around;
    }
    if project.locked || candidates.is_empty() {
        return Some(project.clone());
    }
    let is_same = |other: &Project| candidates.contains(&other.id);
    let same = own.iter().filter(|(other, _)| is_same(&other.project));
    let same: Option<Vec<_>> = same.map(|(_, project)| project.as_ref()).collect();
    match &*same? {
        [only] if wins(only, project) => Some((*only).clone()),
        [_] => Some(project.clone()),
        _ => Some(Project {
            locked: !is_saved(project),
            ..project.clone()
        }),
    }
}

/// The identity of a repository that was known by its path only, or another path of a known identity. Another repository at a
/// known path is not learned. A shared identity that belongs to somebody else is not learned either: the talks of the original
/// repository would follow the lock of its copy, and leave with it.
fn learned(
    saved: &[Project],
    all: &[(&FoundProject, Option<Project>)],
    project: &Project,
    it: &FoundProject,
) -> Vec<ProjectPlace> {
    let mut found = &it.project;
    if let Some(IdentityDoubt::Shared(claim)) = &it.doubt {
        let is_it = |own: &ProjectPlace| claim.places.iter().any(|it| same_repository(own, it));
        let has_it = |project: &Project| project.places.iter().any(is_it);
        let is_taken = saved.iter().any(has_it) || all.iter().any(|it| it.0.project.id == claim.id);
        if is_taken && !has_it(project) {
            return Vec::new();
        }
        found = claim;
    }
    let tells_more = |place: &&ProjectPlace| {
        !project.places.contains(place)
            && project.places.iter().any(|own| match own {
                ProjectPlace::Folder { path } => path == place_path(place),
                ProjectPlace::Repository { .. } => same_repository(own, place),
            })
    };
    found.places.iter().filter(tells_more).cloned().collect()
}

fn has_secret(project: &Project) -> bool {
    let mut fields: Vec<&str> = vec![&project.id, &project.name];
    fields.extend(project.aliases.iter().map(String::as_str));
    for place in &project.places {
        fields.push(place_path(place));
        if let ProjectPlace::Repository { repository_id, .. } = place {
            fields.push(repository_id);
        }
    }
    fields
        .iter()
        .any(|text| !secret_spans(IssueTextField::Body, text).is_empty())
}

#[cfg(test)]
mod tests;
