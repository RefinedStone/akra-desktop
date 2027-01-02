//! Local conversation entry points. Recording speech never waits for a model,
//! resolves a repository over the network, or grants an engine permission.
//! The listener reads the recorded speech on its own thread.
use crate::application::port::inbound::akra_work_host_port::{
    Listening, OtherProjects, ProjectState, ProjectView, WaitReason, delivery_proof,
};
use crate::application::port::outbound::akra_work_store_port::WorkSnapshot;
use crate::domain::akra_work::{
    Work,
    sheet::{FactRow, ListRow, SheetBody},
    speech::{PartState, ProjectKey, SpeechPart},
};
use crate::domain::project_context::{
    Project, ProjectPlace,
    locked_names::{LOCKED_NAME, LockedNames},
    rules::{is_project, seen_by_writer},
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use super::{AkraWorkHost, refused};
use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkRequestError, AnswerRequest, CalledBot, DotRoom, ReadRequest, ReadResponse, SayRequest,
    SayResponse, StopRequest, StopResponse, WorkView,
};
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStoreError, WorkChange};
use crate::application::service::akra_work::answer::plan::show_past;
use crate::application::service::akra_work::cycle::{MORE, dropped, thrown_by_person};
use crate::application::service::akra_work::dot_throw::FollowUp;
use crate::application::service::akra_work::listen::change_decision;
use crate::application::service::akra_work::unclean::Origins;
use crate::domain::akra_work::attempt::AttemptState;
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::{ChunkState, Said, Speaker, WorkStage};
use futures_util::{FutureExt, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// 무엇이 잠겼는지 모르면 지난 기록으로 한 답을 보이지 않는다. 장부에는 그대로 있다.
const UNCHECKED: &str =
    "잠긴 프로젝트를 확인하지 못해 이 답을 보이지 않습니다. Akra 를 다시 열면 다시 확인합니다.";
/// Desktop cursors and acknowledgements are JavaScript safe integers.
const MAX_CURSOR: u64 = 9_007_199_254_740_991;
const CATALOG_WAIT: Duration = Duration::from_millis(25);

impl AkraWorkHost {
    pub(super) fn say(
        self: &Arc<Self>,
        request: SayRequest,
    ) -> Result<SayResponse, AkraWorkRequestError> {
        if request.text.trim().is_empty() {
            return Err(invalid("akra_speech_missing"));
        }
        if request
            .workspace
            .as_ref()
            .is_some_and(|workspace| workspace.trim().is_empty())
        {
            return Err(invalid("akra_workspace_missing"));
        }
        if request
            .project_id
            .as_ref()
            .is_some_and(|project| project.trim().is_empty())
        {
            return Err(invalid("akra_project_missing"));
        }
        if let Some(pick) = &request.assignment {
            use crate::application::service::akra_work::listen::many::{ManyContext, assign};
            let env = ManyContext {
                projects: self
                    .many_projects()
                    .ok_or_else(|| invalid("akra_assignment_unavailable"))?
                    .as_ref(),
                context: self
                    .project_context()
                    .ok_or_else(|| invalid("akra_project_unavailable"))?
                    .as_ref(),
                budget: self.work_budget(),
                now: (self.now)(),
            };
            let (saved, closed) =
                assign(self.store.as_ref(), &env, &request).map_err(decision_error)?;
            if let Some(prior) = &pick.previous {
                self.after_stop(&prior.work_id, closed);
            }
            self.changes.send_replace(());
            return Ok(saved);
        }
        // Keep the exact text and scope. C7 uses both as durable evidence when
        // a committed request loses its response; normalization breaks that.
        let said = Said {
            read_pieces: Vec::new(),
            project_candidates: Vec::new(),
            project_id: request.project_id,
            question_number: request.question_number,
            number: 0,
            who: Speaker::Me,
            text: request.text,
            at: (self.now)(),
            work_id: None,
            workspace: request.workspace,
            answers: Vec::new(),
        };
        let number = self.store.say(&said).map_err(store_error)?;
        self.changes.send_replace(());
        self.listen();
        Ok(SayResponse { number })
    }

    pub(super) fn answer(
        &self,
        request: AnswerRequest,
    ) -> Result<SayResponse, AkraWorkRequestError> {
        let mut work = self
            .store
            .work(&request.work_id)
            .map_err(store_error)?
            .ok_or_else(|| invalid("akra_work_missing"))?;
        if matches!(work.stage, WorkStage::Done | WorkStage::Stopped) {
            return Err(invalid("akra_work_closed"));
        }
        let question = work
            .questions
            .iter()
            .find(|question| question.id == request.question_id)
            .cloned()
            .ok_or_else(|| invalid("akra_question_missing"))?;
        let option = question
            .options
            .iter()
            .find(|option| option.id == request.option_id)
            .ok_or_else(|| invalid("akra_option_missing"))?;
        if option.label.trim().is_empty() {
            return Err(invalid("akra_option_missing"));
        }
        let said = Said {
            read_pieces: Vec::new(),
            project_candidates: Vec::new(),
            project_id: None,
            question_number: None,
            number: 0,
            who: Speaker::Me,
            text: option.label.clone(),
            at: (self.now)(),
            work_id: Some(work.id.clone()),
            workspace: work
                .repository
                .as_ref()
                .map(|repository| repository.workspace.0.clone()),
            answers: Vec::new(),
        };
        let attempts = match question.decision_id.as_deref() {
            Some(id) => change_decision(&mut work, id, &option.label, self.store.as_ref())
                .map_err(decision_error)?,
            None => Vec::new(),
        };
        // Only the person may extend a spent budget.
        if question.decision_id.is_none() && option.id == MORE {
            work.budget = self.work_budget();
        }
        // A new question must have a new ID. Removing this exact question and
        // appending the selected label share the same version-checked commit.
        // A stale/duplicate selection cannot consume a later question.
        work.questions
            .retain(|question| question.id != request.question_id);
        let number = self
            .store
            .save_and_say(&mut work, &attempts, &said)
            .map_err(store_error)?;
        self.throws.remember_choice(&work, &question, &option.id);
        self.changes.send_replace(());
        Ok(SayResponse { number })
    }

    /// Stop the named revision and release its attempts in one versioned
    /// write. Retain merged chunks and PR links as history. A lost reply can
    /// be retried without notifying a remote builder twice.
    pub(super) fn stop_work(
        self: &Arc<Self>,
        request: StopRequest,
    ) -> Result<StopResponse, AkraWorkRequestError> {
        let mut work = self
            .store
            .work(&request.work_id)
            .map_err(store_error)?
            .ok_or_else(|| invalid("akra_work_missing"))?;
        if work.revision != request.revision || work.stage == WorkStage::Done {
            return Err(invalid("akra_work_changed"));
        }
        let response = StopResponse {
            work_id: work.id.clone(),
        };
        if work.stage == WorkStage::Stopped {
            return Ok(response);
        }
        let attempts = self.store.attempts(Some(&work.id)).map_err(store_error)?;
        let closed = if work.project_id.is_some() {
            use crate::domain::akra_work::share::{Execution, stop_change};
            attempts
                .iter()
                .filter(|a| a.state != AttemptState::Passed)
                .filter_map(|a| stop_change(a, Execution::Unknown))
                .collect()
        } else {
            dropped(&attempts)
        };
        work.stage = WorkStage::Stopped;
        work.questions.clear();
        for chunk in &mut work.chunks {
            if !matches!(chunk.state, ChunkState::Merged | ChunkState::Dropped) {
                chunk.state = ChunkState::Dropped;
                chunk.attempt_id = None;
                chunk.note = Some("이 일을 그만두었습니다.".into());
            }
        }
        self.store
            .save(
                &mut work,
                WorkChange {
                    attempts: &closed,
                    ..Default::default()
                },
            )
            .map_err(store_error)?;
        self.after_stop(&work.id, closed);
        self.changes.send_replace(());
        Ok(response)
    }

    fn after_stop(self: &Arc<Self>, id: &str, closed: Vec<super::Attempt>) {
        self.throws.clear_choices(id);
        self.cycles.stop_work(id);
        if self.throws.projects.get().is_some() {
            self.start_cycle(id);
        }
        // The ledger is final even when a remote stop cannot be delivered.
        // Never wait for a network round trip before acknowledging the stop.
        for attempt in closed
            .into_iter()
            .filter(|a| a.engine == Engine::Dot && a.throw.is_some())
        {
            let host = self.clone();
            tokio::task::spawn_blocking(move || {
                if let Err(error) =
                    host.throws
                        .follow_up(&attempt.work_id, &attempt.id, FollowUp::Stop)
                {
                    tracing::warn!(%error, "could not notify the dot of a stopped work");
                }
            });
        }
    }

    /// V2의 답변 본문에도 지난 대화 원문이 있다. 한 출처라도 가려지면 본문과 인용을 함께 가린다.
    /// 그때 읽은 글은 일 장부에 그대로 두고 사람의 말은 바꾸지 않는다.
    fn hide_locked_answers(&self, view: &mut WorkSnapshot) {
        if !view.said.iter().any(|s| s.who == Speaker::Akra) {
            return;
        }
        let port = self.project_context();
        let sourced = view
            .said
            .iter()
            .any(|s| s.who == Speaker::Akra && !s.read_pieces.is_empty());
        // 설정을 쓰는 동안 원본 조회가 멈출 수 있다. 인용의 검증 때문에 대화 전체가 기다리지는 않는다.
        let mut changes = port.filter(|_| sourced).map(|p| p.changes());
        let catalog = port.filter(|_| sourced).cloned().and_then(|p| {
            start_read(move || {
                if !p.status().is_ok_and(|s| s.enabled) {
                    return None;
                }
                p.known_for_display().ok().map(Catalog::Known)
            })
            .recv_timeout(CATALOG_WAIT)
            .ok()
            .flatten()
        });
        let known = catalog.as_ref().map(|c| Names::for_view(c, view));
        // 목록을 읽는 사이 다른 창에서 잠갔거나 잊었다. 가릴 이름도 그 목록으로 정하지 않는다.
        let changed = changes.as_mut().is_some_and(|stream| {
            matches!(stream.next().now_or_never(), Some(Some(change)) if change.lock_changes > 0)
        });
        let known = known.filter(|_| !changed);
        let fallback = port.filter(|_| known.is_none()).cloned().and_then(|p| {
            start_read(move || p.locked_names().ok())
                .recv_timeout(CATALOG_WAIT)
                .ok()
                .flatten()
        });
        let names = known.as_ref().map(|n| &n.hidden).or(fallback.as_ref());
        for said in view.said.iter_mut().filter(|s| s.who == Speaker::Akra) {
            if !said.read_pieces.is_empty()
                && !known.as_ref().is_some_and(|n| n.verified(said, None))
            {
                said.text = "프로젝트가 잠겼거나 출처를 확인할 수 없어 이 답을 가렸습니다.".into();
                said.read_pieces.clear();
                said.project_candidates.clear();
                continue;
            }
            let Some(names) = names else {
                if port.is_some() {
                    said.project_candidates.clear();
                }
                continue;
            };
            said.text = names.mask(&said.text);
            said.read_pieces.iter_mut().for_each(|it| names.hide(it));
            let candidates = said.project_candidates.iter_mut();
            candidates.for_each(|it| it.name = names.mask(&it.name));
        }
    }

    pub(super) fn read(&self, request: ReadRequest) -> Result<ReadResponse, AkraWorkRequestError> {
        if request.after > MAX_CURSOR {
            return Err(invalid("akra_cursor_invalid"));
        }
        let listening = self.listening();
        if let (Some(port), Some(context), Some(store)) = (
            self.throws.projects.get(),
            self.project_context(),
            self.store.many(),
        ) {
            let before = port.lock_changes();
            let context = context.clone();
            let names = start_read(move || match context.status() {
                Ok(s) if !s.enabled => Catalog::Off,
                Ok(_) => context.known().map_or(Catalog::Unavailable, Catalog::Known),
                Err(_) => Catalog::Unavailable,
            });
            // 최근에 말한 순서와 여러 일의 소속은 증분 커서와 무관하다.
            let mut view = store.snapshot(0).map_err(store_error)?;
            let catalog = names
                .recv_timeout(CATALOG_WAIT)
                .unwrap_or(Catalog::Unavailable);
            if matches!(catalog, Catalog::Off) && before == port.lock_changes() {
                view.said.retain(|s| s.number > request.after);
                return Ok(self.without_catalog(view, listening));
            }
            let mut response = self.tabs(view, listening, request.after, catalog, before);
            let after = port.lock_changes();
            if after != before {
                // 다른 창에서 잠그거나 잊었다. 앞의 이름을 새 번호로 보내지 않는다.
                let view = store.snapshot(0).map_err(store_error)?;
                response = self.tabs(view, listening, request.after, Catalog::Unavailable, after);
            }
            return Ok(response);
        }
        if let Some(store) = self.store.many() {
            let view = store.conversation(request.after).map_err(store_error)?;
            return Ok(self.without_catalog(view, listening));
        }
        // 옛 Gateway의 장부는 말부터 읽는다. 새 말에 앞선 물음이 붙지 않는다.
        let said = self.store.said(request.after).map_err(store_error)?;
        let view = WorkSnapshot {
            said,
            works: self.store.works().map_err(store_error)?,
            attempts: self.store.attempts(None).map_err(store_error)?,
            ..WorkSnapshot::default()
        };
        Ok(self.without_catalog(view, listening))
    }

    fn without_catalog(
        &self,
        mut view: WorkSnapshot,
        listening: Option<Listening>,
    ) -> ReadResponse {
        // 맥락을 껐거나 아직 연결하지 않았다. 이름만으로 새 답의 세대를 확인할 수 없다.
        for said in &mut view.said {
            if view.source_projects.contains_key(&said.number) && said.who == Speaker::Akra {
                said.text = UNCHECKED.into();
                said.read_pieces.clear();
                said.project_candidates.clear();
            }
        }
        self.hide_locked_answers(&mut view);
        self.response(view, listening)
    }

    fn response(&self, view: WorkSnapshot, listening: Option<Listening>) -> ReadResponse {
        let mut attempts: BTreeMap<&str, Vec<&super::Attempt>> = BTreeMap::new();
        for attempt in &view.attempts {
            attempts.entry(&attempt.work_id).or_default().push(attempt);
        }
        let works = view
            .works
            .into_iter()
            .map(|mut work| {
                show_past(&mut work);
                let own = attempts.remove(work.id.as_str()).unwrap_or_default();
                let dot_room = own
                    .iter()
                    .rev()
                    .filter(|a| a.engine == Engine::Dot)
                    .filter_map(|a| a.throw.as_ref())
                    .find(|t| !t.dot_id.is_empty() && !t.room_id.is_empty())
                    .map(|t| DotRoom {
                        dot_id: t.dot_id.clone(),
                        room_id: t.room_id.clone(),
                    });
                let not_started = match work.stage {
                    WorkStage::Deciding => own.is_empty(),
                    WorkStage::Doing => {
                        self.cycle.is_none()
                            && !thrown_by_person(&work)
                            && work.chunks.iter().all(|c| c.attempt_id.is_none())
                    }
                    _ => false,
                };
                let past_projects = Origins::of(&work, own.iter().copied()).of_texts(&work);
                let mut scopes = std::collections::BTreeSet::new();
                let model_failures = own
                    .iter()
                    .rev()
                    .filter(|a| scopes.insert((a.role, a.chunk_id.as_deref())))
                    .filter(|a| {
                        a.role == crate::domain::akra_work::attempt::Role::Build
                            || a.state.is_closed()
                    })
                    .filter_map(|a| a.model_failure)
                    .filter(|_| !matches!(work.stage, WorkStage::Done | WorkStage::Stopped))
                    .collect();
                let bots = own
                    .into_iter()
                    .filter(|a| {
                        !a.state.is_closed()
                            && !matches!(a.state, AttemptState::Passed | AttemptState::Deferred)
                    })
                    .map(|a| CalledBot {
                        attempt_id: a.id.clone(),
                        chunk_id: a.chunk_id.clone(),
                        role: a.role,
                        engine: a.engine,
                        state: a.state,
                    })
                    .collect();
                WorkView {
                    technical_question_ids: super::super::technical::pending(&work),
                    work,
                    dot_room,
                    not_started,
                    bots,
                    model_failures,
                    past_projects,
                }
            })
            .collect();
        let (listen_failure, listen_failure_version) = self.listener_failure();
        ReadResponse {
            delivery_proofs: Default::default(),
            projects: None,
            others: None,
            lock_changes: None,
            parts: None,
            answering: self.answering(),
            listening,
            listen_failure,
            listen_failure_version,
            old_codex: self.known_old_codex(),
            said: view.said,
            works,
        }
    }

    fn tabs(
        &self,
        mut view: WorkSnapshot,
        listening: Option<Listening>,
        after: u64,
        catalog: Catalog,
        changes: u64,
    ) -> ReadResponse {
        let names = Names::for_view(&catalog, &view);
        let mut parts = std::mem::take(&mut view.parts);
        let sources = std::mem::take(&mut view.source_projects);
        let mut tabs: BTreeMap<ProjectKey, Tab> = BTreeMap::new();
        let owners: BTreeMap<_, _> = view
            .works
            .iter()
            .filter_map(|w| Some((&w.id, w.project_id.as_ref()?)))
            .collect();
        for part in &parts {
            let project = part
                .project
                .as_ref()
                .or_else(|| owners.get(part.work_id.as_ref()?).copied());
            if let Some(key) = project {
                let tab = tabs.entry(key.clone()).or_default();
                tab.spoken = tab.spoken.max(part.id.number);
                if part.state == PartState::Asking {
                    tab.raise(ProjectState::Deciding, Some(WaitReason::Answer));
                }
            }
        }
        for s in view.said.iter().filter(|s| s.who == Speaker::Me) {
            if let Some(key) = s.work_id.as_ref().and_then(|id| owners.get(id)) {
                let tab = tabs.entry((*key).clone()).or_default();
                tab.spoken = tab.spoken.max(s.number);
            }
        }
        let mut response = self.response(view, listening);
        let now = (self.now)();
        let mut unverified = BTreeSet::new();
        for w in &mut response.works {
            if let Some(key) = &w.work.project_id {
                let tab = tabs.entry(key.clone()).or_default();
                tab.work_ids.push(w.work.id.clone());
                let (state, reason) = self.status_of(w, now);
                tab.raise(state, reason);
            }
            if !names.checked
                || w.past_projects
                    .values()
                    .flatten()
                    .any(|id| !names.source(id))
                || w.work
                    .project_id
                    .as_ref()
                    .is_some_and(|k| !names.present(k))
            {
                unverified.insert(w.work.id.clone());
                hide_derived(&mut w.work);
                w.model_failures.clear();
            }
            names.hide_work(&mut w.work);
        }
        // 커서 앞의 답도 봐야 같은 말에 뒤늦게 고른 기록 답과 첫 묶음 답을 구별한다.
        let hidden = stale_replies(&response.said, &parts, &names, &unverified);
        response.said.retain(|line| line.number > after);
        for s in &mut response.said {
            let stale = hidden.contains(&s.number)
                || s.work_id.as_ref().is_some_and(|id| unverified.contains(id));
            names.hide_said(
                s,
                stale,
                sources.get(&s.number),
                &mut response.delivery_proofs,
            );
        }
        for part in &mut parts {
            part.candidates.retain_mut(|candidate| {
                candidate.name = names.display(&candidate.project);
                names.present(&candidate.project)
            });
            if part.project.as_ref().is_some_and(|key| !names.present(key)) {
                part.project = None;
            }
        }
        let mut others = OtherProjects {
            count: names.projects.len(),
            working: 0,
        };
        let mut projects = Vec::new();
        for (key, tab) in tabs {
            if !names.present(&key) {
                continue;
            }
            let (state, reason) = tab.status.unwrap_or((ProjectState::Idle, None));
            if tab.spoken == 0 {
                // 다른 대화에서 시작한 일은 이 대화의 탭이 아니다.
                if state == ProjectState::Working && names.checked {
                    others.working += 1;
                }
                continue;
            }
            others.count = others.count.saturating_sub(1);
            let project = ProjectView {
                name: names.display(&key),
                id: key.id,
                generation: key.generation,
                state,
                reason: if names.checked {
                    reason
                } else {
                    Some(WaitReason::Unreadable)
                },
                work_ids: tab.work_ids,
            };
            projects.push((std::cmp::Reverse(tab.spoken), project));
        }
        // 동점의 id 순서는 BTreeMap이 정했다.
        projects.sort_by_key(|(number, _)| *number);
        response.projects = Some(projects.into_iter().map(|(_, p)| p).collect());
        response.others = Some(others);
        response.lock_changes = Some(changes);
        response.parts = Some(parts);
        response
    }

    fn status_of(&self, view: &WorkView, now: i64) -> (ProjectState, Option<WaitReason>) {
        use ProjectState::{Deciding, Idle, Working};
        use WaitReason::{Answer, Budget, CycleOff, NotStarted, Place, Repository};
        let work = &view.work;
        if matches!(work.stage, WorkStage::Done | WorkStage::Stopped) {
            return (Idle, None);
        }
        if !work.questions.is_empty() {
            let repository = format!("{}/cycle/repository/", work.id);
            let reason = if work.questions.iter().any(|q| q.id.starts_with(&repository)) {
                Repository
            } else if work.questions.iter().any(|q| {
                q.options
                    .iter()
                    .any(|o| o.id == MORE && q.decision_id.is_none())
            }) {
                Budget
            } else {
                Answer
            };
            return (Deciding, Some(reason));
        }
        if self.waiting_for_place(&work.id) {
            return (Working, Some(Place));
        }
        if !work.budget.can_send(now) && view.bots.is_empty() {
            return (Idle, Some(Budget));
        }
        if work.stage != WorkStage::Deciding && self.cycle.is_none() && !thrown_by_person(work) {
            return (Idle, Some(CycleOff));
        }
        if view.not_started {
            return (Idle, Some(NotStarted));
        }
        (Working, None)
    }
}

#[derive(Default)]
struct Tab {
    spoken: u64,
    status: Option<(ProjectState, Option<WaitReason>)>,
    work_ids: Vec<String>,
}

impl Tab {
    fn raise(&mut self, state: ProjectState, reason: Option<WaitReason>) {
        let rank = |s, why: Option<WaitReason>| {
            (
                match s {
                    ProjectState::Deciding => 3,
                    ProjectState::Working => 2,
                    ProjectState::Idle => 1,
                },
                why.is_some(),
            )
        };
        if self
            .status
            .is_none_or(|(s, why)| rank(state, reason) >= rank(s, why))
        {
            self.status = Some((state, reason));
        }
    }
}

enum Catalog {
    Off,
    Known(Vec<Project>),
    Unavailable,
}

/// 목록 읽기와 일 장부 읽기를 겹친다. 목록이 멈춰도 호출을 쌓지 않는다.
/// list는 대화를 수집하므로 화면의 읽기에서 부르지 않는다.
fn start_read<T: Send + 'static>(
    read: impl FnOnce() -> T + Send + 'static,
) -> std::sync::mpsc::Receiver<T> {
    static IN_FLIGHT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    if let Ok(permit) = IN_FLIGHT.try_acquire() {
        let _ = std::thread::Builder::new()
            .name("akra-known".into())
            .spawn(move || {
                let _permit = permit;
                let _ = send.send(read());
            });
    }
    receive
}

/// 여러 절을 함께 들은 첫 답과, 나중에 후보를 골라 받은 기록 답은 모두
/// 원래 발화 번호만 가리킨다. 일 id가 있는 개별 답은 따로 검사한다.
fn stale_replies(
    said: &[Said],
    parts: &[SpeechPart],
    names: &Names<'_>,
    unverified: &BTreeSet<String>,
) -> BTreeSet<u64> {
    let mut batch = BTreeSet::new();
    let mut picks = BTreeSet::new();
    let missing = |id: &String| unverified.contains(id);
    for part in parts {
        let gone = part.project.as_ref().is_some_and(|key| !names.present(key));
        if part.version > 1 && part.state == PartState::Answered && part.work_id.is_none() {
            if gone {
                picks.insert(part.id.number);
            }
        } else if gone
            || part.work_id.as_ref().is_some_and(missing)
            || (part.version > 1 && missing(&part.id.work_id(1)))
        {
            batch.insert(part.id.number);
        }
    }
    // 자동 배정에 실패한 뒤 단추로 맡기면 첫 일은 1판이 아니다. 조각의 현재
    // 소속을 덮어써도 그때 고른 말에는 원래 발화 번호와 당시의 일이 남는다.
    for line in said.iter().filter(|s| s.who == Speaker::Me) {
        if let Some(number) = line.question_number
            && line.work_id.as_ref().is_some_and(missing)
        {
            batch.insert(number);
        }
    }
    if batch.is_empty() && picks.is_empty() {
        return BTreeSet::new();
    }
    matching_replies(said, &batch, &picks)
}

fn matching_replies(said: &[Said], batch: &BTreeSet<u64>, picks: &BTreeSet<u64>) -> BTreeSet<u64> {
    let mut seen = BTreeSet::new();
    let mut hidden = BTreeSet::new();
    for line in said
        .iter()
        .filter(|s| s.who == Speaker::Akra && s.work_id.is_none())
    {
        for number in &line.answers {
            if seen.insert(*number) {
                if batch.contains(number) {
                    hidden.insert(line.number);
                }
            } else if picks.contains(number) && line.read_pieces.is_empty() {
                // 출처가 있는 기록 답은 그 출처로 검사한다. 출처가 없으면
                // 사라진 후보의 기록인지 구별할 수 없다.
                hidden.insert(line.number);
            }
        }
    }
    hidden
}

/// 소속을 찾는 표와 보이지 않을 이름은 별개다. 옛 이름으로 소속을 추측하지 않는다.
struct Names<'a> {
    checked: bool,
    projects: BTreeMap<&'a str, &'a Project>,
    hidden: LockedNames,
}

impl<'a> Names<'a> {
    fn for_view(catalog: &'a Catalog, view: &WorkSnapshot) -> Self {
        let checked = matches!(catalog, Catalog::Known(_));
        let listed: &[Project] = match catalog {
            Catalog::Known(list) => list,
            _ => &[],
        };
        let projects: BTreeMap<_, _> = listed.iter().map(|p| (p.id.as_str(), p)).collect();
        let denied = |key: &ProjectKey| {
            projects
                .get(key.id.as_str())
                .is_none_or(|p| p.generation != key.generation || p.locked)
        };
        // 잊으면 맥락의 이름과 폴더도 사라진다. 일 장부와 지난 후보에 남은 표시만 가린다.
        let mut old = Project {
            id: String::new(),
            generation: 0,
            locked: true,
            name: String::new(),
            aliases: vec![],
            places: vec![],
        };
        for work in &view.works {
            if !checked || work.project_id.as_ref().is_some_and(denied) {
                old.aliases.push(work.project.clone());
                if let Some((_, repo)) = work.project.rsplit_once('/') {
                    old.aliases.push(repo.to_owned());
                }
                if let Some(repo) = &work.repository {
                    old.places.push(ProjectPlace::Folder {
                        path: repo.workspace.0.clone(),
                    });
                }
            }
        }
        for c in view.parts.iter().flat_map(|p| &p.candidates) {
            if denied(&c.project) {
                old.aliases.extend(c.name.clone());
            }
        }
        for c in view.said.iter().flat_map(|s| &s.project_candidates) {
            if projects.get(c.project_id.as_str()).is_none_or(|p| p.locked) {
                old.aliases.push(c.name.clone());
            }
        }
        let hidden = LockedNames::new(listed.iter().chain([&old]), None, &[]);
        Self {
            checked,
            projects,
            hidden,
        }
    }

    fn project(&self, key: &ProjectKey) -> Option<&Project> {
        self.projects
            .get(key.id.as_str())
            .copied()
            .filter(|p| p.generation == key.generation)
    }

    fn present(&self, key: &ProjectKey) -> bool {
        !self.checked || self.project(key).is_some()
    }

    fn display(&self, key: &ProjectKey) -> Option<String> {
        self.project(key)
            .filter(|p| !p.locked)
            .map(|p| self.hidden.mask(&p.name))
    }

    // 답을 쓸 때의 세대를 모르면 잊은 뒤 되살아난 같은 id를 믿지 않는다.
    fn source(&self, id: &str) -> bool {
        let mut matching = self
            .projects
            .values()
            .filter(|p| is_project(id, &p.id))
            .peekable();
        matching.peek().is_some() && matching.all(|p| p.generation == 0)
    }

    /// 새 답에 딸린 프로젝트는 모두 같은 세대로 열려 있어야 한다. 현재 목록으로 옛 답을 인증하지 않는다.
    fn verified(&self, s: &Said, sources: Option<&BTreeSet<ProjectKey>>) -> bool {
        if let Some(keys) = sources
            && keys
                .iter()
                .any(|k| self.project(k).is_none_or(|p| p.locked))
        {
            return false;
        }
        let covered = |p: &Project| {
            !p.locked
                && match sources {
                    Some(keys) => keys.iter().any(|k| k.id == p.id),
                    None => p.generation == 0,
                }
        };
        s.read_pieces.iter().all(|piece| {
            self.projects
                .get(piece.project_id.as_str())
                .is_some_and(|p| covered(p))
                && seen_by_writer(&piece.piece_id).all(|id| {
                    self.source(id)
                        && self
                            .projects
                            .values()
                            .all(|p| !is_project(id, &p.id) || covered(p))
                })
        })
    }

    fn hide_said(
        &self,
        s: &mut Said,
        stale: bool,
        sources: Option<&BTreeSet<ProjectKey>>,
        proofs: &mut BTreeMap<u64, String>,
    ) {
        if let Some(path) = &s.workspace
            && (!self.checked || self.hidden.mask(path) != *path)
        {
            if s.who == Speaker::Me {
                proofs.insert(s.number, delivery_proof(&s.text, path));
            }
            s.workspace = None;
        }
        let unknown = !self.checked
            || stale
            || !self.verified(s, sources)
            || s.project_candidates
                .iter()
                .any(|c| !self.source(&c.project_id));
        if unknown {
            if s.who != Speaker::Me {
                s.text = UNCHECKED.into();
            }
            s.read_pieces.clear();
        } else {
            if s.who != Speaker::Me {
                self.mask(&mut s.text);
            }
            for piece in &mut s.read_pieces {
                self.hidden.hide(piece);
                self.optional(&mut piece.source_version);
            }
        }
        s.project_candidates.retain_mut(|c| {
            let Some(p) = self.projects.get(c.project_id.as_str()) else {
                return false;
            };
            if p.generation != 0 {
                return false;
            }
            c.name = if p.locked {
                LOCKED_NAME.into()
            } else {
                self.hidden.mask(&p.name)
            };
            true
        });
    }

    fn mask(&self, text: &mut String) {
        *text = self.hidden.mask(text);
    }

    fn optional(&self, text: &mut Option<String>) {
        if let Some(value) = text {
            self.mask(value);
        }
    }

    fn hide_work(&self, work: &mut Work) {
        let key = work.project_id.as_ref();
        if !self.checked || key.is_some_and(|k| self.display(k).is_none()) {
            work.project = LOCKED_NAME.into();
            work.repository = None;
        } else {
            self.mask(&mut work.project);
            if let Some(repo) = &mut work.repository {
                self.mask(&mut repo.workspace.0);
                self.mask(&mut repo.base_branch.0);
            }
        }
        if key.is_some_and(|k| !self.present(k)) {
            work.project_id = None;
        }
        // 말과 조각의 원문은 그대로 둔다. 한 장과 물음의 표제에 쓰일 때만 이름을 가린다.
        self.mask(&mut work.goal);
        self.optional(&mut work.check);
        for question in &mut work.questions {
            self.mask(&mut question.text);
            for option in &mut question.options {
                self.mask(&mut option.label);
            }
        }
        for decision in &mut work.decisions {
            self.mask(&mut decision.ask);
            self.optional(&mut decision.research_ask);
            self.optional(&mut decision.answer);
            self.optional(&mut decision.source);
            self.optional(&mut decision.check);
        }
        for chunk in &mut work.chunks {
            self.mask(&mut chunk.title);
            self.mask(&mut chunk.task);
            self.optional(&mut chunk.note);
        }
        for part in &mut work.sheet {
            self.optional(&mut part.title);
            match &mut part.body {
                SheetBody::Text { text } => self.mask(text),
                SheetBody::List { rows } => {
                    for row in rows {
                        if let ListRow::Text { text, note, .. } = row {
                            self.mask(text);
                            self.optional(note);
                        }
                    }
                }
                SheetBody::Facts { rows } => {
                    for row in rows {
                        if let FactRow::Value {
                            name,
                            value,
                            source,
                            ..
                        } = row
                        {
                            self.mask(name);
                            self.mask(value);
                            self.mask(source);
                        }
                    }
                }
                SheetBody::Table { columns, rows } => {
                    for cell in columns.iter_mut().chain(rows.iter_mut().flatten()) {
                        self.mask(cell);
                    }
                }
            }
        }
    }
}

// 다른 프로젝트의 이름은 그 프로젝트의 일이나 후보 없이도 질문과 한 장에만 있을 수 있다.
// 원본 장부는 건드리지 않고 읽기 결과에서 상태와 물음의 id를 남긴다.
fn hide_derived(work: &mut Work) {
    work.goal = UNCHECKED.into();
    work.check = None;
    for q in &mut work.questions {
        q.text = UNCHECKED.into();
        q.options.clear();
    }
    work.decisions.clear();
    work.chunks.clear();
    work.sheet.clear();
}

pub(super) fn parse<T: DeserializeOwned>(params: Value) -> Result<T, AkraWorkRequestError> {
    serde_json::from_value(params).map_err(invalid)
}

fn invalid(reason: impl std::fmt::Display) -> AkraWorkRequestError {
    AkraWorkRequestError::InvalidParams(reason.to_string())
}

fn store_error(error: AkraWorkStoreError) -> AkraWorkRequestError {
    match error {
        AkraWorkStoreError::Storage(_) => refused(error),
        _ => invalid(error),
    }
}

fn decision_error(error: anyhow::Error) -> AkraWorkRequestError {
    match error.downcast::<AkraWorkStoreError>() {
        Ok(error) => store_error(error),
        Err(error) => invalid(error),
    }
}
