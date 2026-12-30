//! 프로젝트의 맥락을 조립한다 (plan 65-D1, #4590): 장부, 색인, Codex 의 말, 찾기, 모으기. Gateway 마다 하나이다.
//! 켜기 전에는 `$AKRA_HOME/context/` 를 만들지 않고 대화의 본문을 읽지 않는다. Claude 의 말은 아직 없다 (#4585).
//!
//! 잠금은 찾기 (M7) 의 상태, 모으기 (M16) 의 상태, 색인, 장부의 순서로만 잡는다. 모으기, 원본의 확인, 사건은 찾기를
//! 부르지 않는다.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use futures_util::stream::{self, BoxStream};
use tokio::sync::watch;

use crate::adapter::outbound::app_server::thread_transcript::AppServerThreadTranscript;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::adapter::outbound::db::sqlite_talk_index::SqliteTalkIndex;
use crate::adapter::outbound::project_places::ProjectPlacesAdapter;
use crate::application::port::inbound::project_context_port::*;
use crate::application::port::inbound::turn_activity_port::{
    TurnActivityObserverPort, TurnActivityPort,
};
use crate::application::port::outbound::akra_work_store_port::AkraWorkStorePort;
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamReadiness,
};
use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError, ProjectContextStorePort, StoreResult,
};
use crate::application::port::outbound::talk_index_port::{TalkIndexPort, TalkMatch, TalkSearch};
use crate::application::port::outbound::thread_transcript_port::TalkSourcePort;
use crate::application::service::project_context::collect::{
    CollectionInputs, CollectionSource, CollectionStep, ProjectContextCollectService,
};
use crate::application::service::project_context::pieces::{
    ContextInputs, ProjectContextService, Source,
};
use crate::application::service::turn_activity::TurnActivityRegistry;
use crate::domain::akra_work::Speaker;
use crate::domain::kernel_event::TurnEndOutcome;
use crate::domain::pr_creation_offer::ObservedCommand;
use crate::domain::project_context::*;

type Idle = Box<dyn Fn() -> bool + Send + Sync>;

/// 장부를 열지 않으므로 장부가 손상되어도 Gateway 는 시작한다.
pub(crate) fn build(
    upstream: Arc<dyn GatewayUpstreamPort>,
    turns: Arc<TurnActivityRegistry>,
) -> Result<Arc<ProjectContext>> {
    let mut readiness = upstream.readiness();
    let ready = readiness.clone();
    let context = ProjectContext::new(
        &crate::configuration::akra_home_dir()?,
        Arc::new(AppServerThreadTranscript::new(upstream)),
        readiness.clone(),
        // app-server 가 다시 켜지는 동안 읽으면 남은 대화가 모두 "읽지 못한 대화" 가 된다.
        Box::new(move || {
            *ready.borrow() == GatewayUpstreamReadiness::Ready && turns.running_folders().is_empty()
        }),
    );
    let events = context.events.clone();
    let runtime = tokio::runtime::Handle::current();
    start_worker(move || {
        runtime.block_on(async {
            while readiness.changed().await.is_ok() && events.send(Event::Changed).is_ok() {}
        });
    });
    Ok(context)
}

/// Tokio 의 블로킹 작업이 아니다: 그러면 Gateway 의 끝이 느린 읽기를 기다린다. 핸들은 버린다.
fn start_worker(work: impl FnOnce() + Send + 'static) {
    drop(
        crate::kernel::core_effect_worker::spawn_worker_with_panic_fallback(work, || {
            tracing::warn!("project context collection stopped after a panic")
        }),
    );
}

/// 읽는 동안 알리는 간격이다. 화면은 알림마다 목록을 다시 읽고, 목록은 대화를 모두 훑는다.
const READING_NOTICE_GAP: Duration = Duration::from_secs(5);

/// Codex 가 뜨는 동안 목록이 기다리는 시간이다. 듣기도 기록을 이만큼만 기다린다.
const CODEX_START_WAIT: Duration = Duration::from_secs(5);

/// 모으기를 깨우는 일이다. 주기적으로 묻지 않는다.
enum Event {
    /// 켜짐, 읽기 상태, 한가함이 바뀌었을 수 있다.
    Changed,
    TurnFinished(String),
}

pub(crate) struct ProjectContext {
    /// 장부의 상태를 읽은 뒤에 만든다. 읽지 못했으면 없다: 꺼짐으로 답하지 않고 오류로 답한다.
    service: OnceLock<ProjectContextService>,
    collect: Arc<ProjectContextCollectService>,
    sources: Arc<Sources>,
    /// Codex 의 상태이다. 대화의 목록은 Codex 가 준다.
    readiness: watch::Receiver<GatewayUpstreamReadiness>,
    events: Sender<Event>,
    changes: watch::Sender<()>,
}

impl ProjectContext {
    fn new(
        home: &Path,
        codex: Arc<dyn TalkSourcePort>,
        readiness: watch::Receiver<GatewayUpstreamReadiness>,
        idle: Idle,
    ) -> Arc<Self> {
        let store = Arc::new(SqliteProjectContextStore::new(home));
        let index = Arc::new(TalkIndex {
            home: home.to_owned(),
            store: store.clone(),
            opened: Mutex::new(None),
        });
        let collect = Arc::new(ProjectContextCollectService::new(
            store.clone(),
            index.clone(),
            Arc::new(ProjectPlacesAdapter),
            vec![CollectionSource {
                provider: TalkProvider::Codex,
                reader: codex.clone(),
            }],
            CollectionInputs {
                idle,
                now_ms: Box::new(now_ms),
            },
        ));
        let (events, received) = channel();
        // 켜 둔 채로 끝난 Gateway 는 여기서 이어 읽는다.
        let _ = events.send(Event::Changed);
        let changes = watch::Sender::default();
        let (collecting, progress, announced) = (collect.clone(), store.clone(), changes.clone());
        start_worker(move || {
            let progress = || progress.status().ok().map(|status| status.progress);
            collect_talks(&collecting, &received, progress, &announced);
        });
        Arc::new(Self {
            service: OnceLock::new(),
            collect: collect.clone(),
            sources: Arc::new(Sources {
                store,
                index,
                collect,
                codex,
                said: OnceLock::new(),
            }),
            readiness,
            events,
            changes,
        })
    }

    /// 사람의 말을 출처로 확인할 장부이다. 던지기가 꺼져 있으면 없다.
    pub(crate) fn connect_said(&self, ledger: Arc<dyn AkraWorkStorePort>) {
        let _ = self.sources.said.set(ledger);
    }

    /// Gateway 가 이미 보는 턴의 기록을 그대로 넘기고, 그 끝으로 모으기를 깨운다.
    pub(crate) fn observe_turns(
        &self,
        turns: Arc<dyn TurnActivityPort>,
    ) -> Arc<dyn TurnActivityPort> {
        Arc::new(ObservedTurns {
            turns,
            events: self.events.clone(),
        })
    }

    /// 읽던 쪽은 버린다. 느린 읽기를 기다리지 않는다.
    pub(crate) fn shutdown(&self) {
        if let Err(error) = self.collect.shutdown() {
            tracing::warn!(%error, "project context collection did not stop");
        }
    }

    fn service(&self) -> ContextResult<&ProjectContextService> {
        if let Some(service) = self.service.get() {
            return Ok(service);
        }
        let status = self.sources.store.status();
        let initial = status.map_err(|error| ProjectContextError::Storage(format!("{error:#}")))?;
        Ok(self.service.get_or_init(|| {
            let sources = self.sources.clone();
            let owned = self.collect.clone();
            let reading = self.collect.clone();
            let listed = self.collect.clone();
            ProjectContextService::new(
                sources.store.clone(),
                sources.index.clone(),
                initial,
                ContextInputs {
                    now_ms: Box::new(now_ms),
                    source: Box::new(move |project_id, kind, source_ref| {
                        Ok(sources.read(project_id, kind, source_ref))
                    }),
                    source_ids: Box::new(move |project| owned.source_ids(project)),
                    reading: Box::new(move |change| reading.reading(change)),
                    list_projects: Box::new(move |enabled| listed.list_projects(enabled)),
                },
            )
        }))
    }

    /// 다시 켜진 Gateway 는 Codex 가 뜨기 전에 듣기 시작하고, 대화의 목록은 Codex 가 준다. 찾기의 상태를 잡기 전에
    /// 부른다: 잡고 기다리면 다른 요청이 모두 멈춘다.
    fn wait_for_codex(&self) {
        let starting = GatewayUpstreamReadiness::Starting;
        let mut readiness = self.readiness.clone();
        if *readiness.borrow() != starting {
            return;
        }
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        if let Ok(runtime) = runtime.enable_time().build() {
            // 뜨지 못했거나 늦으면 목록이 오류로 답한다.
            let _ = runtime.block_on(async {
                let started = readiness.wait_for(|it| *it != starting);
                let started = tokio::time::timeout(CODEX_START_WAIT, started).await;
                started.map(drop)
            });
        }
    }

    /// 요청이 끝난 뒤에 부른다. 거절된 요청도 읽던 쪽을 멈췄을 수 있다.
    fn then_collect<T>(&self, answer: ContextResult<T>) -> ContextResult<T> {
        let _ = self.events.send(Event::Changed);
        answer
    }

    /// 거절된 요청은 알리지 않는다. 저장하다가 실패한 요청은 일부를 이미 바꿨을 수 있으므로 알린다. 목록은 바꾸지 않으므로
    /// 알리지 않는다: 화면이 알림을 받고 목록을 읽는다.
    fn then_announce<T>(&self, answer: ContextResult<T>) -> ContextResult<T> {
        if matches!(answer, Ok(_) | Err(ProjectContextError::Storage(_))) {
            self.changes.send_replace(());
        }
        answer
    }
}

impl ProjectContextPort for ProjectContext {
    fn status(&self) -> ContextResult<ContextStatus> {
        self.service()?.status()
    }

    fn configure(&self, request: ConfigureRequest) -> ContextResult<ContextStatus> {
        let service = self.service()?;
        // 바꾸는 동안에는 새 쪽을 읽거나 찾은 프로젝트를 적지 않는다.
        let change = || service.configure(request);
        self.then_announce(self.then_collect(self.collect.with_configuration_change(change)))
    }

    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus> {
        self.then_announce(self.then_collect(self.service()?.set_reading(reading)))
    }

    /// 목록을 만들다가 찾은 새 대화도 읽는다.
    fn list(&self) -> ContextResult<ListResponse> {
        let service = self.service()?;
        self.wait_for_codex();
        self.then_collect(service.list())
    }

    fn find(&self, request: FindRequest) -> ContextResult<FindResponse> {
        self.service()?.find(request)
    }

    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
        self.service()?.lend(request)
    }

    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse> {
        self.service()?.lends(attempt_ids)
    }

    fn put_piece(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        self.then_announce(self.service()?.put_piece(request))
    }

    fn edit_piece(&self, request: EditPieceRequest) -> ContextResult<Piece> {
        self.then_announce(self.service()?.edit_piece(request))
    }

    fn pin_piece(&self, request: PinPieceRequest) -> ContextResult<Piece> {
        self.then_announce(self.service()?.pin_piece(request))
    }

    fn delete_piece(&self, request: DeletePieceRequest) -> ContextResult<Empty> {
        self.then_announce(self.service()?.delete_piece(request))
    }

    fn lock(&self, request: LockRequest) -> ContextResult<Project> {
        self.then_announce(self.service()?.lock(request))
    }

    fn forget(&self, request: ForgetRequest) -> ContextResult<ForgottenProject> {
        self.then_announce(self.service()?.forget(request))
    }

    fn clear_index(&self, request: ClearIndexRequest) -> ContextResult<ContextStatus> {
        self.then_announce(self.service()?.clear_index(request))
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        Box::pin(stream::unfold(
            self.changes.subscribe(),
            |mut changes| async move { Some((changes.changed().await.ok()?, changes)) },
        ))
    }
}

/// 바로 이을 것이 없으면 다음 일을 기다린다. 보내는 쪽이 모두 사라지면 끝난다. 읽은 만큼이 바뀌었으면 알린다.
fn collect_talks(
    collect: &ProjectContextCollectService,
    events: &Receiver<Event>,
    progress: impl Fn() -> Option<ReadProgress>,
    changes: &watch::Sender<()>,
) {
    let mut more = false;
    let (mut announced, mut announced_at) = (progress(), Instant::now());
    loop {
        let first = if more { None } else { events.recv().ok() };
        if !more && first.is_none() {
            return;
        }
        for event in first.into_iter().chain(events.try_iter()) {
            if let Event::TurnFinished(id) = event
                && let Err(error) = collect.turn_finished(TalkProvider::Codex, &id)
            {
                tracing::warn!(%error, "a finished turn is not collected");
            }
        }
        more = match collect.step() {
            Ok(CollectionStep::Read | CollectionStep::Failed | CollectionStep::Continue) => true,
            Ok(CollectionStep::Waiting | CollectionStep::Done) => false,
            // 곧바로 다시 하면 같은 오류로 돈다. 다음 일이 왔을 때 한 번 더 해 본다.
            Err(error) => {
                tracing::warn!(%error, "project context collection waits for the next event");
                false
            }
        };
        if more && announced_at.elapsed() < READING_NOTICE_GAP {
            continue;
        }
        let now = progress();
        if now != announced {
            (announced, announced_at) = (now, Instant::now());
            changes.send_replace(());
        }
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 파일을 처음 넣을 때 만드는 색인이다. 파일이 없으면 비어 있다. 열지 못한 것은 오류이다.
struct TalkIndex {
    home: PathBuf,
    store: Arc<dyn ProjectContextStorePort>,
    opened: Mutex<Option<Arc<SqliteTalkIndex>>>,
}

impl TalkIndex {
    fn opened(&self) -> MutexGuard<'_, Option<Arc<SqliteTalkIndex>>> {
        self.opened.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self) -> StoreResult<Arc<SqliteTalkIndex>> {
        let mut opened = self.opened();
        if let Some(index) = &*opened {
            return Ok(index.clone());
        }
        let index = SqliteTalkIndex::open(&self.home).map_err(ProjectContextStoreError::Storage)?;
        // 잊은 표식의 정본은 장부이다. 새로 만든 색인과, 장부만 잊고 멈춘 앞의 실행에 다시 넣는다.
        for forgotten in self.store.forgotten()? {
            index.forget(&forgotten)?;
        }
        Ok(opened.insert(Arc::new(index)).clone())
    }

    fn if_exists<T: Default>(
        &self,
        operation: impl FnOnce(&SqliteTalkIndex) -> StoreResult<T>,
    ) -> StoreResult<T> {
        // 연 뒤에 파일이 사라졌으면 빈 색인이 아니라 색인의 오류이다.
        if self.opened().is_none() {
            let file = self.home.join("context").join("talk-index.sqlite");
            let exists = file.try_exists();
            if !exists.map_err(|error| ProjectContextStoreError::Storage(error.into()))? {
                return Ok(T::default());
            }
        }
        operation(self.open()?.as_ref())
    }
}

impl TalkIndexPort for TalkIndex {
    fn put(&self, talks: &[IndexedTalk], checkpoint: &TalkCheckpoint) -> StoreResult<()> {
        self.open()?.put(talks, checkpoint)
    }

    fn checkpoint(
        &self,
        provider: TalkProvider,
        source_id: &str,
    ) -> StoreResult<Option<TalkCheckpoint>> {
        self.if_exists(|index| index.checkpoint(provider, source_id))
    }

    fn find(&self, request: &TalkSearch) -> StoreResult<Vec<TalkMatch>> {
        self.if_exists(|index| index.find(request))
    }

    fn source_ids(&self, project_id: &str) -> StoreResult<Vec<String>> {
        self.if_exists(|index| index.source_ids(project_id))
    }

    fn forget(&self, forgotten: &ForgottenProject) -> StoreResult<()> {
        self.if_exists(|index| index.forget(forgotten))
    }

    fn clear(&self, project_id: Option<&str>) -> StoreResult<()> {
        self.if_exists(|index| index.clear(project_id))
    }
}

/// 조각의 출처 하나를 원본에서 확인한다. 확인하지 못한 것은 없는 것이다.
struct Sources {
    store: Arc<dyn ProjectContextStorePort>,
    index: Arc<dyn TalkIndexPort>,
    collect: Arc<ProjectContextCollectService>,
    codex: Arc<dyn TalkSourcePort>,
    said: OnceLock<Arc<dyn AkraWorkStorePort>>,
}

impl Sources {
    fn read(&self, project_id: &str, kind: SourceKind, source_ref: &str) -> Option<Source> {
        let text = match kind {
            SourceKind::Talk => self.talk(project_id, source_ref)?,
            SourceKind::Said => self.said(source_ref)?,
            // 조각을 돌려받는 일 (#4588) 이 이것들을 처음 쓴다.
            SourceKind::Commit
            | SourceKind::PullRequest
            | SourceKind::File
            | SourceKind::Document
            | SourceKind::Web => return None,
        };
        // 끝난 말은 바뀌지 않으므로 버전이 없다.
        Some(Source {
            text: Some(text),
            version: None,
        })
    }

    /// `codex:<대화>:<아이템>` 이다. 색인의 사본이 아니라 원본의 글을 준다.
    fn talk(&self, project_id: &str, source_ref: &str) -> Option<String> {
        let (talk_id, item_id) = source_ref.strip_prefix("codex:")?.split_once(':')?;
        let read = self.index.checkpoint(TalkProvider::Codex, talk_id).ok()?;
        let belongs = match read {
            Some(checkpoint) => checkpoint.project_id == project_id,
            // 색인을 지운 뒤에는 대화의 목록으로 확인한다.
            None => {
                let project = self.store.project(project_id).ok()??;
                let sources = self.collect.source_ids(&project).ok()?;
                sources.contains(&format!("codex:{talk_id}"))
            }
        };
        if !belongs {
            return None;
        }
        let mut position = None;
        loop {
            let page = self.codex.talk_after(talk_id, position.as_deref()).ok()?;
            let item = page.fragments.into_iter().find(|it| it.item_id == item_id);
            if let Some(item) = item {
                return Some(item.text);
            }
            if !page.more || page.position == position {
                return None;
            }
            position = page.position;
        }
    }

    /// 사람의 말의 번호이다.
    fn said(&self, source_ref: &str) -> Option<String> {
        let number: u64 = source_ref.parse().ok()?;
        let said = self.said.get()?.said(number.checked_sub(1)?).ok()?;
        said.into_iter()
            .find(|said| said.number == number && said.who == Speaker::Me)
            .map(|said| said.text)
    }
}

struct ObservedTurns {
    turns: Arc<dyn TurnActivityPort>,
    events: Sender<Event>,
}

impl TurnActivityPort for ObservedTurns {
    fn observe_connection(self: Arc<Self>) -> Box<dyn TurnActivityObserverPort> {
        Box::new(ObservedConnection {
            turns: self.turns.clone().observe_connection(),
            running: Running {
                threads: Mutex::default(),
                events: self.events.clone(),
            },
        })
    }
}

/// 중계 고리에서 부르므로 모으기의 잠금을 기다리지 않는다. 기록을 먼저 바꾸고 깨운다.
struct ObservedConnection {
    /// 먼저 사라져야 한다: 접속이 끝나면 그 접속의 턴이 읽기를 막지 않는다.
    turns: Box<dyn TurnActivityObserverPort>,
    running: Running,
}

/// 이 접속이 도는 것을 본 대화이다. 끝을 보지 못하고 놓친 것도 그때까지의 말을 읽게 한다.
struct Running {
    threads: Mutex<BTreeSet<String>>,
    events: Sender<Event>,
}

impl Running {
    fn threads(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.threads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, thread_id: &str, running: bool) {
        if running {
            self.threads().insert(thread_id.to_owned());
        } else {
            self.threads().remove(thread_id);
            self.finished(thread_id.to_owned());
        }
    }

    fn finished(&self, thread_id: String) {
        let _ = self.events.send(Event::TurnFinished(thread_id));
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let left = std::mem::take(&mut *self.threads());
        left.into_iter().for_each(|thread| self.finished(thread));
    }
}

impl TurnActivityObserverPort for ObservedConnection {
    /// 쉬는 대화를 다시 열면, 접속이 끊긴 사이에 끝난 턴의 말이 있을 수 있다.
    fn thread_snapshot(&self, thread_id: &str, folder: &str, running: Option<bool>) {
        self.turns.thread_snapshot(thread_id, folder, running);
        if let Some(running) = running {
            self.running.set(thread_id, running);
        }
    }

    fn turn_running(&self, thread_id: &str, running: bool) {
        self.turns.turn_running(thread_id, running);
        self.running.set(thread_id, running);
    }

    fn forget_thread(&self, thread_id: &str) {
        self.turns.forget_thread(thread_id);
        if self.running.threads().remove(thread_id) {
            self.running.finished(thread_id.to_owned());
        }
    }

    fn turn_ended(&self, thread_id: &str, turn_id: &str, outcome: TurnEndOutcome) {
        self.turns.turn_ended(thread_id, turn_id, outcome);
    }

    fn context_turn_completed(&self, thread_id: &str, turn_id: &str, cwd: Option<&str>) {
        self.turns.context_turn_completed(thread_id, turn_id, cwd);
    }

    fn command_completed(&self, thread_id: &str, command: ObservedCommand) {
        self.turns.command_completed(thread_id, command);
    }
}

#[cfg(test)]
pub(crate) mod tests;
