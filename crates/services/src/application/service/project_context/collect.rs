//! M16. Event-driven, bounded collection; M18 owns wakeups, idleness and shutdown.
use super::pieces::{ReadingChange, storage};
use crate::application::port::inbound::project_context_port::{ContextResult, ProjectContextError};
use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError, ProjectContextStorePort,
};
use crate::application::port::outbound::project_places_port::ProjectPlacesPort;
use crate::application::port::outbound::talk_index_port::TalkIndexPort;
use crate::application::port::outbound::thread_transcript_port::{Talk, TalkPage, TalkSourcePort};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;
use crate::domain::project_context::{
    ForgottenProject, IndexedTalk, ListedProject, Project, ProjectPlace, ReadProgress, ReadState,
    TalkCheckpoint, TalkProvider, TalkSpeaker,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

/// Only explicitly configured providers are read. No provider is enabled implicitly.
pub struct CollectionSource {
    pub provider: TalkProvider,
    pub reader: Arc<dyn TalkSourcePort>,
}

pub struct CollectionInputs {
    pub idle: Box<dyn Fn() -> bool + Send + Sync>,
    pub now_ms: Box<dyn Fn() -> i64 + Send + Sync>,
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
    checkpoint: Option<TalkCheckpoint>,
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
    pub fn list_projects(&self, enabled: bool) -> ContextResult<Vec<ListedProject>> {
        let epoch = self.state()?.epoch;
        let mut entries = self.inventory()?;
        {
            let mut state = self.state()?;
            if state.epoch != epoch {
                return Err(ProjectContextError::Stale);
            }
            let status = self.store.status().map_err(storage)?;
            self.hydrate(&mut state, &entries, status.progress);
            if enabled && status.enabled && !state.shutdown && !state.configuring {
                entries = self.publish(entries)?;
                let mut progress = status.progress;
                progress.total_talks = entries.len() as u64;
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
            } else {
                listed.push(ListedProject {
                    project: entry.project,
                    talks: 1,
                });
            }
        }
        Ok(listed)
    }

    /// Includes not-yet-indexed originals, using the same opaque provider-qualified keys as M3.
    pub fn source_ids(&self, project: &Project) -> ContextResult<Vec<String>> {
        let entries = self.inventory()?;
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
            Some(self.inventory()?)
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
            let entries = self.inventory()?;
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
                    if entry.checkpoint.as_ref().is_some_and(|c| c.complete)
                        && !state.failed.contains(&key)
                    {
                        let revision = state.revision;
                        state.pending.entry(key).or_insert(revision);
                    }
                }
                state.catch_up = false;
            }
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
            for entry in entries {
                if entry.checkpoint.as_ref().is_some_and(|c| !c.complete) {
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

    fn inventory(&self) -> ContextResult<Vec<Entry>> {
        let mut talks = Vec::new();
        let mut seen = BTreeSet::new();
        for (source, reader) in self.sources.iter().enumerate() {
            let listed = reader
                .reader
                .talks()
                .map_err(|_| ProjectContextError::Storage("collection_sources".into()))?;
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
        let mut entries = Vec::new();
        for (source, talk) in talks {
            let provider = self.sources[source].provider;
            let key = source_key(provider, &talk.id);
            let checkpoint = self.index.checkpoint(provider, &talk.id).map_err(storage)?;
            let project = if let Some(checkpoint) = &checkpoint {
                // Never reassign, including when the assigned project is now missing or forgotten.
                saved
                    .iter()
                    .find(|p| {
                        p.id == checkpoint.project_id && p.generation == checkpoint.generation
                    })
                    .cloned()
            } else {
                found
                    .iter()
                    .find(|p| p.folders.contains(&talk.cwd))
                    .map(|p| {
                        saved
                            .iter()
                            .find(|old| old.id == p.project.id)
                            .or_else(|| saved.iter().find(|old| same_place(old, &p.project)))
                            .cloned()
                            .unwrap_or_else(|| p.project.clone())
                    })
            };
            let Some(project) = project else { continue };
            if forgotten(&markers, &project.id, &key) || has_secret(&project) {
                continue;
            }
            entries.push(Entry {
                source,
                talk,
                project,
                checkpoint,
            });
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
                Ok(()) => {}
                Err(ProjectContextStoreError::SecretInText | ProjectContextStoreError::Stale) => {
                    rejected.insert(entry.project.id.clone());
                }
                Err(error) => return Err(storage(error)),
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

fn same_place(a: &Project, b: &Project) -> bool {
    a.places
        .iter()
        .any(|a| b.places.iter().any(|b| place_path(a) == place_path(b)))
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
