//! 프로젝트의 맥락을 조립한다 (plan 65-D1, #4590): 장부, 색인, Codex 와 Claude 의 말, 찾기, 모으기. Gateway 마다 하나이다.
//! 새 홈은 Codex 만 켜고 기존 홈은 설정을 그대로 따른다 (#4788). Claude Code 의 기록은 사람이 동의한
//! 동안에만 연다 (#4585).
//!
//! 잠금은 찾기 (M7) 의 상태, 모으기 (M16) 의 상태, 색인, 장부의 순서로만 잡는다. 모으기, 원본의 확인, 사건은 찾기를
//! 부르지 않는다. 끝난 일을 돌려받는 것 (M19) 은 모으는 스레드에서 하지만 모으기의 잠금 밖이다.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use anyhow::Result;
use futures_util::stream::{self, BoxStream};
use tokio::sync::watch;

use crate::adapter::outbound::app_server::thread_transcript::AppServerThreadTranscript;
use crate::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::adapter::outbound::db::sqlite_talk_index::SqliteTalkIndex;
use crate::adapter::outbound::git::akra_work_code::GitAkraWorkCodeAdapter;
use crate::adapter::outbound::git::history::GitHistoryAdapter;
use crate::adapter::outbound::github::review_poller::GithubReviewPollerAdapter;
use crate::adapter::outbound::project_places::ProjectPlacesAdapter;
use crate::adapter::outbound::text_embedder::LocalTextEmbedder;
use crate::application::port::inbound::project_context_port::*;
use crate::application::port::inbound::turn_activity_port::{
    TurnActivityObserverPort, TurnActivityPort,
};
use crate::application::port::inbound::work_context_port::{
    ContextResource, ContextScope, ContextScopeRequest, WorkContextPort,
};
use crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort;
use crate::application::port::outbound::akra_work_store_port::AkraWorkStorePort;
use crate::application::port::outbound::external_resource_version_port::ExternalResourceVersionPort;
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamPort, GatewayUpstreamReadiness,
};
use crate::application::port::outbound::git_history_port::GitHistoryPort;
use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError, ProjectContextStorePort, StoreResult,
};
use crate::application::port::outbound::talk_index_port::{
    TalkIndexPort, TalkMatch, TalkSearch, TalkTerm, TalkText, TalkVectorPort, TalkVectors,
};
use crate::application::port::outbound::text_embedder_port::TextEmbedderPort;
use crate::application::port::outbound::thread_transcript_port::TalkSourcePort;
use crate::application::service::akra_work::give_back::GiveBackService;
use crate::application::service::project_context::collect::{
    CollectionInputs, CollectionSource, CollectionStep, ProjectContextCollectService,
};
use crate::application::service::project_context::meaning::TalkMeaningService;
use crate::application::service::project_context::pieces::{
    ContextInputs, ProjectContextService, Source,
};
use crate::application::service::turn_activity::TurnActivityRegistry;
use crate::domain::akra_work::Speaker;
use crate::domain::git_graph::is_git_commit_id;
use crate::domain::kernel_event::TurnEndOutcome;
use crate::domain::pr_creation_offer::ObservedCommand;
use crate::domain::project_context::{locked_names::LockedNames, *};
use crate::domain::work_context::ExternalResourceRef;

type Idle = Arc<dyn Fn() -> bool + Send + Sync>;

/// 새 홈임을 확인하고 실행 잠금을 쥔 Gateway 가 서비스를 만들기 전에 한 번만 부른다.
pub(crate) fn enable_initial_context(home: &Path) {
    if SqliteProjectContextStore::new(home)
        .enable_on_first_use()
        .is_err()
    {
        tracing::warn!("akra_project_context_initialization_failed");
    }
}

/// 장부를 열지 않으므로 장부가 손상되어도 Gateway 는 시작한다.
pub(crate) fn build(
    upstream: Arc<dyn GatewayUpstreamPort>,
    claude: Option<Arc<dyn TalkSourcePort>>,
    turns: Arc<TurnActivityRegistry>,
    work_context: Arc<dyn WorkContextPort>,
    versions: Vec<Arc<dyn ExternalResourceVersionPort>>,
) -> Result<Arc<ProjectContext>> {
    let mut readiness = upstream.readiness();
    let ready = readiness.clone();
    let home = crate::configuration::akra_home_dir()?;
    let context = ProjectContext::new(
        &home,
        Arc::new(LocalTextEmbedder::new(&home)),
        Arc::new(AppServerThreadTranscript::new(upstream)),
        claude,
        readiness.clone(),
        // app-server 가 다시 켜지는 동안 읽으면 남은 대화가 모두 "읽지 못한 대화" 가 된다.
        Arc::new(move || {
            *ready.borrow() == GatewayUpstreamReadiness::Ready && turns.running_folders().is_empty()
        }),
    );
    let _ = context.sources.outside.set(Outside {
        versions,
        documents: Box::new(move |cwd| {
            let scope = ContextScope::Repository;
            work_context.scope_resources(&ContextScopeRequest { cwd, scope })
        }),
    });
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

/// Codex 가 뜨는 동안 목록과 켜기가 기다리는 시간이다.
const CODEX_START_WAIT: Duration = Duration::from_secs(5);

/// 턴이 끝났을 때 남은 일을 다시 돌려받는 간격이다. 남은 일이 있으면 목록을 읽고, 출처가 PR 이면 GitHub 에 묻는다.
const GIVE_BACK_GAP: Duration = Duration::from_secs(60 * 60);

/// 모으기를 깨우는 일이다. 주기적으로 묻지 않는다.
enum Event {
    /// 켜짐, 읽기 상태, 한가함이 바뀌었을 수 있다.
    Changed,
    /// 목록에 새 대화가 있을 수 있다. 화면은 조각이 늘 때마다 목록을 읽으므로 돌려받기는 깨우지 않는다.
    Listed,
    /// 사람이 물었고, 답은 장부에 적힌 프로젝트만 보았다. Gateway 밖에서 생긴 대화는 여기서 찾는다.
    Asked,
    /// 검색 모델을 쓰거나 놓기로 했다.
    Model,
    TurnFinished(String),
    /// 사람이 이 프로젝트들을 잠갔다.
    Locked(Vec<String>),
}

pub(crate) struct ProjectContext {
    home: PathBuf,
    /// 장부의 상태를 읽은 뒤에 만든다. 읽지 못했으면 없다: 꺼짐으로 답하지 않고 오류로 답한다.
    service: OnceLock<ProjectContextService>,
    collect: Arc<ProjectContextCollectService>,
    sources: Arc<Sources>,
    /// 검색 모델이다. 사람이 받지 않았으면 벡터를 내지 않는다.
    meaning: Arc<TalkMeaningService>,
    /// Codex 의 상태이다. 대화의 목록은 Codex 가 준다.
    readiness: watch::Receiver<GatewayUpstreamReadiness>,
    /// 끄기를 받은 수이다. 켜기는 기다리는 동안 이것이 늘었으면 켜지 않는다.
    turned_off: AtomicU64,
    events: Sender<Event>,
    /// 값은 잠금, 잊기, 켜고 끄기가 바뀐 수이다. 다른 것이 바뀌면 값을 그대로 두고 알린다.
    changes: watch::Sender<u64>,
}

impl ProjectContext {
    fn new(
        home: &Path,
        embedder: Arc<dyn TextEmbedderPort>,
        codex: Arc<dyn TalkSourcePort>,
        claude: Option<Arc<dyn TalkSourcePort>>,
        readiness: watch::Receiver<GatewayUpstreamReadiness>,
        idle: Idle,
    ) -> Arc<Self> {
        let store = Arc::new(SqliteProjectContextStore::new(home));
        // Also replay when the work host is disabled or was not constructed.
        // An error leaves the durable tombstones intact; a subsequent forget
        // or work-store open retries, and watches cannot use forgotten rows.
        if let Err(error) = SqliteAkraWorkStore::reconcile_existing(
            &super::akra_work::work_directory(home),
            store.clone(),
        ) {
            tracing::warn!(%error, "could not reconcile forgotten work watches");
        }
        let index = Arc::new(TalkIndex {
            home: home.to_owned(),
            store: store.clone(),
            opened: Mutex::new(None),
        });
        let mut readers = vec![CollectionSource {
            provider: TalkProvider::Codex,
            reader: codex.clone(),
        }];
        readers.extend(claude.clone().map(|reader| CollectionSource {
            provider: TalkProvider::Claude,
            reader,
        }));
        let (quiet, ledger) = (idle.clone(), store.clone());
        let meaning = Arc::new(TalkMeaningService::new(
            index.clone(),
            embedder,
            Box::new(move || quiet()),
            Box::new(move || {
                let status = ledger.status()?;
                Ok(status.enabled && status.progress.state != ReadState::Stopped)
            }),
        ));
        let changes = watch::Sender::default();
        let locks = changes.clone();
        let collect = Arc::new(ProjectContextCollectService::new(
            store.clone(),
            index.clone(),
            Arc::new(ProjectPlacesAdapter),
            readers,
            CollectionInputs {
                idle: Box::new(move || idle()),
                now_ms: Box::new(now_ms),
                locked: Box::new(move || locks.send_modify(|count| *count += 1)),
            },
        ));
        let (events, received) = channel();
        // 켜 둔 채로 끝난 Gateway 는 여기서 이어 읽는다.
        let _ = events.send(Event::Changed);
        let (collecting, progress, announced) = (collect.clone(), store.clone(), changes.clone());
        let making = meaning.clone();
        Arc::new_cyclic(|context: &Weak<Self>| {
            let context = context.clone();
            start_worker(move || {
                // 모델은 상태만 본다. 만든 수가 늘 때마다 알리면 모든 화면이 대화의 목록을 되풀이해서 읽는다.
                let progress = || {
                    let read = progress.status().ok().map(|status| status.progress);
                    (read, making.status().ok().map(|status| status.state))
                };
                let give_back = || {
                    if let Some(context) = context.upgrade() {
                        context.give_back();
                    }
                };
                collect_talks(
                    &collecting,
                    &making,
                    &received,
                    progress,
                    &announced,
                    give_back,
                );
            });
            Self {
                home: home.to_owned(),
                service: OnceLock::new(),
                collect: collect.clone(),
                sources: Arc::new(Sources {
                    store,
                    index,
                    collect,
                    codex,
                    claude,
                    said: OnceLock::new(),
                    outside: OnceLock::new(),
                }),
                meaning,
                readiness,
                turned_off: AtomicU64::new(0),
                events,
                changes,
            }
        })
    }

    /// 사람의 말을 출처로 확인하고, 끝난 일을 돌려받을 장부이다. 던지기가 꺼져 있으면 없다.
    pub(crate) fn connect_said(&self, ledger: Arc<dyn AkraWorkStorePort>) {
        let _ = self.sources.said.set(ledger);
        let _ = self.events.send(Event::Changed);
    }

    /// 켜기 전에 끝난 일과, 적다가 멈춘 일을 채운다. 다 채운 일은 다시 보지 않는다.
    fn give_back(&self) {
        let Some(ledger) = self.sources.said.get() else {
            return;
        };
        let service = GiveBackService {
            ledger: ledger.as_ref(),
            context: self,
            now: now_ms(),
        };
        let give = || {
            if !self.status()?.enabled {
                return Ok(());
            }
            service.give(&service.waiting()?)
        };
        if let Err(error) = give() {
            tracing::warn!(%error, "finished works are given back after the next event");
        }
    }

    /// 목록을 만든 뒤에 부른다: 목록이 처음 본 프로젝트를 장부에 적는다. 확인하지 못하면 비우고, 화면은 그 이름을 가린다.
    fn new_folders(&self, service: &ProjectContextService) -> Vec<String> {
        let Some(ledger) = self.sources.said.get() else {
            return Vec::new();
        };
        let look = || {
            if !service.status()?.enabled {
                return Ok(Vec::new());
            }
            let works = ledger.works()?;
            let repositories = works.iter().filter_map(|work| work.repository.as_ref());
            let folders = repositories.map(|it| it.workspace.0.as_str()).collect();
            anyhow::Ok(self.collect.new_folders(&folders)?)
        };
        look().unwrap_or_else(|error| {
            tracing::warn!(%error, "the folders of new repositories are not known");
            Vec::new()
        })
    }

    /// 목록을 만든 뒤에 부른다. 지운 폴더에는 까닭을 보일 것이 없다.
    fn forgotten_folders(&self) -> Vec<String> {
        let mut folders = self.collect.forgotten_folders().unwrap_or_default();
        folders.retain(|folder| std::path::Path::new(folder).is_dir());
        folders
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
        self.meaning.shutdown();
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
            let asking = self.meaning.clone();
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
                    meaning: Box::new(move |text| asking.question(text)),
                    list_projects: Box::new(move |asked| listed.list_projects(asked)),
                },
            )
        }))
    }

    /// 다시 켜진 Gateway 는 Codex 가 뜨기 전에 요청을 받고, 대화의 목록은 Codex 가 준다. 맥락의 상태를 잡기 전에
    /// 부른다: 잡고 기다리면 잠그거나 잊는 요청이 멈춘다.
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
    fn then_collect<T>(&self, event: Event, answer: ContextResult<T>) -> ContextResult<T> {
        let _ = self.events.send(event);
        answer
    }

    /// 사람이 잠근 것만 넘긴다: 저절로 잠긴 저장소의 `.git` 에는 쓰지 않는다. 저장소마다 git 을 여러 번 부르므로 뒤에서 한다.
    fn then_identify<T>(&self, ids: Vec<String>, answer: ContextResult<T>) -> ContextResult<T> {
        if answer.is_ok() && !ids.is_empty() {
            let _ = self.events.send(Event::Locked(ids));
        }
        answer
    }

    /// 거절된 요청은 알리지 않는다. 저장하다가 실패한 요청은 일부를 이미 바꿨을 수 있으므로 알린다. 목록은 바꾸지 않으므로
    /// 알리지 않는다: 화면이 알림을 받고 목록을 읽는다.
    fn then_announce<T>(&self, answer: ContextResult<T>) -> ContextResult<T> {
        self.announce(0, answer)
    }

    /// 보이던 프로젝트가 잠기거나 사라졌을 수 있다. 화면은 다시 읽을 때까지 앞의 목록을 믿지 않는다.
    fn then_announce_locks<T>(&self, answer: ContextResult<T>) -> ContextResult<T> {
        self.announce(1, answer)
    }

    pub(super) fn lock_changes(&self) -> u64 {
        *self.changes.borrow()
    }

    fn announce<T>(&self, locks: u64, answer: ContextResult<T>) -> ContextResult<T> {
        if matches!(answer, Ok(_) | Err(ProjectContextError::Storage(_))) {
            self.changes.send_modify(|changed| *changed += locks);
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
        let turns_on = request.enabled;
        let locked = request.locked_projects.clone();
        // 끄기는 목록을 읽지 않으므로 Codex 가 없어도 곧바로 된다.
        let before = if turns_on {
            let before = self.turned_off.load(Ordering::SeqCst);
            self.wait_for_codex();
            before
        } else {
            self.turned_off.fetch_add(1, Ordering::SeqCst)
        };
        // 바꾸는 동안에는 새 쪽을 읽거나 찾은 프로젝트를 적지 않는다.
        let change = || {
            // 기다리는 동안 다른 창에서 껐다. 마지막에 한 것이 이긴다.
            if turns_on && self.turned_off.load(Ordering::SeqCst) != before {
                return Err(ProjectContextError::Stale);
            }
            service.configure(request)
        };
        let answer = self.collect.with_configuration_change(change);
        let answer = self.then_identify(locked, self.then_announce_locks(answer));
        self.then_collect(Event::Changed, answer)
    }

    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus> {
        let answer = self.service()?.set_reading(reading);
        self.then_announce(self.then_collect(Event::Changed, answer))
    }

    fn set_claude(&self, read: bool) -> ContextResult<ContextStatus> {
        let service = self.service()?;
        // 켠 뒤의 동의는 목록을 읽지만 Codex 를 기다리지 않는다. 기다리는 동안에는 장부에 답이 없으므로, 그 사이에
        // 그만두는 사람의 화면이 거둘 것을 보지 못한다. 그만 읽을 때 읽던 쪽은 버린다.
        let change = || service.set_claude(read);
        let answer = self.collect.with_configuration_change(change);
        self.then_collect(Event::Changed, self.then_announce_locks(answer))
    }

    /// 목록을 만들다가 찾은 새 대화도 읽는다.
    fn list(&self) -> ContextResult<ListResponse> {
        let service = self.service()?;
        self.wait_for_codex();
        let answer = service.list().map(|listed| ListResponse {
            new_folders: self.new_folders(service),
            forgotten_folders: self.forgotten_folders(),
            ..listed
        });
        self.then_collect(Event::Listed, answer)
    }

    /// 장부만 읽으므로 Codex 를 기다리지 않는다.
    fn known(&self) -> ContextResult<Vec<Project>> {
        self.then_collect(Event::Asked, self.service()?.known())
    }

    fn known_for_display(&self) -> ContextResult<Vec<Project>> {
        self.service()?.known()
    }

    fn locked_names(&self) -> ContextResult<LockedNames> {
        self.service()?.locked_names()
    }

    fn find(&self, request: FindRequest) -> ContextResult<FindResponse> {
        self.service()?.find(request)
    }

    fn find_more(&self, request: FindRequest) -> ContextResult<FindResponse> {
        self.service()?.find_more(request)
    }

    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
        self.service()?.lend(request)
    }

    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse> {
        self.service()?.lends(attempt_ids)
    }

    fn put_piece(&self, mut request: PutPieceRequest) -> ContextResult<Piece> {
        let service = self.service()?;
        if service.status()?.enabled && self.sources.settle(&mut request.piece).is_none() {
            return Err(ProjectContextError::Refused("source_missing".into()));
        }
        self.then_announce(service.put_piece(request))
    }

    fn put_statement(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        self.then_announce(self.service()?.put_statement(request))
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
        let locked = request.locked.then(|| request.project_id.clone());
        let answer = self.then_announce_locks(self.service()?.lock(request));
        self.then_identify(locked.into_iter().collect(), answer)
    }

    fn forget(&self, request: ForgetRequest) -> ContextResult<ForgottenProject> {
        let answer = self.then_announce_locks(self.service()?.forget(request));
        // Even a failed index erase can follow a committed context tombstone.
        // Purge after that commit, independent of all V4 switches and polling.
        if matches!(&answer, Ok(_) | Err(ProjectContextError::Storage(_))) {
            SqliteAkraWorkStore::reconcile_existing(
                &super::akra_work::work_directory(&self.home),
                self.sources.store.clone(),
            )
            .map_err(|error| ProjectContextError::Storage(format!("{error:#}")))?;
        }
        answer
    }

    fn clear_index(&self, request: ClearIndexRequest) -> ContextResult<ContextStatus> {
        self.then_announce(self.service()?.clear_index(request))
    }

    fn model(&self, request: ModelRequest) -> ContextResult<ModelStatus> {
        if let Some(used) = request.used {
            // 상태가 바뀌었으면 모으는 스레드가 알린다.
            self.then_collect(Event::Model, self.meaning.use_model(used))?;
        }
        self.meaning.status()
    }

    fn changes(&self) -> BoxStream<'static, ProjectChanged> {
        let changes = self.changes.subscribe();
        let before = *changes.borrow();
        Box::pin(stream::unfold(changes, move |mut changes| async move {
            changes.changed().await.ok()?;
            let lock_changes = *changes.borrow_and_update() - before;
            Some((ProjectChanged { lock_changes }, changes))
        }))
    }
}

/// 바뀌면 알리는 것이다.
type Progress = (Option<ReadProgress>, Option<ModelState>);

/// 바로 이을 것이 없으면 다음 일을 기다린다. 보내는 쪽이 모두 사라지면 끝난다. 읽은 만큼이 바뀌었으면 알린다.
fn collect_talks(
    collect: &ProjectContextCollectService,
    meaning: &TalkMeaningService,
    events: &Receiver<Event>,
    progress: impl Fn() -> Progress,
    changes: &watch::Sender<u64>,
    give_back: impl Fn(),
) {
    let mut more = false;
    let (mut announced, mut announced_at) = (progress(), Instant::now());
    let mut gave_at = None::<Instant>;
    loop {
        let first = if more { None } else { events.recv().ok() };
        if !more && first.is_none() {
            return;
        }
        let (mut gives, mut asked) = (false, false);
        for event in first.into_iter().chain(events.try_iter()) {
            gives |= match &event {
                Event::Changed => true,
                Event::Listed | Event::Model | Event::Locked(_) => false,
                Event::Asked => {
                    asked = true;
                    false
                }
                Event::TurnFinished(_) => gave_at.is_none_or(|at| at.elapsed() >= GIVE_BACK_GAP),
            };
            match event {
                Event::TurnFinished(id) => {
                    if let Err(error) = collect.turn_finished(TalkProvider::Codex, &id) {
                        tracing::warn!(%error, "a finished turn is not collected");
                    }
                }
                Event::Locked(ids) => {
                    if let Err(error) = collect.identify(&ids) {
                        tracing::warn!(%error, "a locked repository is known by its path only");
                    }
                }
                _ => {}
            }
        }
        if asked && let Err(error) = collect.look_again() {
            tracing::warn!(%error, "talks from outside are looked for after the next event");
        }
        if gives {
            give_back();
            gave_at = Some(Instant::now());
        }
        let step = collect.step().and_then(|step| match step {
            CollectionStep::Read | CollectionStep::Failed | CollectionStep::Continue => Ok(true),
            // 읽을 것이 없는 동안에만 벡터를 만든다. 한 묶음마다 새 일을 먼저 본다.
            CollectionStep::Waiting | CollectionStep::Done => meaning.step(),
        });
        more = step.unwrap_or_else(|error| {
            // 곧바로 다시 하면 같은 오류로 돈다. 다음 일이 왔을 때 한 번 더 해 본다.
            tracing::warn!(%error, "project context collection waits for the next event");
            false
        });
        if more && announced_at.elapsed() < READING_NOTICE_GAP {
            continue;
        }
        let now = progress();
        if now != announced {
            (announced, announced_at) = (now, Instant::now());
            changes.send_modify(|_| {});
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

    fn checkpoints(&self) -> StoreResult<Vec<TalkCheckpoint>> {
        self.if_exists(SqliteTalkIndex::checkpoints)
    }

    fn find(&self, request: &TalkSearch) -> StoreResult<Vec<TalkMatch>> {
        self.if_exists(|index| index.find(request))
    }

    fn weigh(
        &self,
        allowed_projects: &[String],
        terms: &[String],
    ) -> StoreResult<Vec<Vec<TalkTerm>>> {
        self.if_exists(|index| index.weigh(allowed_projects, terms))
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

impl TalkVectorPort for TalkIndex {
    fn without_vectors(&self, limit: usize) -> StoreResult<Vec<TalkText>> {
        self.if_exists(|index| index.without_vectors(limit))
    }

    fn put_vectors(&self, talks: &[TalkVectors]) -> StoreResult<()> {
        self.if_exists(|index| index.put_vectors(talks))
    }

    fn keep_vectors_of(&self, mark: &str) -> StoreResult<()> {
        self.if_exists(|index| index.keep_vectors_of(mark))
    }

    fn count_vectors(&self) -> StoreResult<(u64, u64)> {
        self.if_exists(SqliteTalkIndex::count_vectors)
    }

    fn clear_vectors(&self) -> StoreResult<()> {
        self.if_exists(SqliteTalkIndex::clear_vectors)
    }
}

/// 이 컴퓨터의 git 과 대화 밖에 있는 출처이다. 꽂지 않으면 PR 과 문서는 확인하지 못한다.
struct Outside {
    /// 문서의 장부가 쓰는 것과 같다. 서비스마다 하나이고, 새 조각을 넣을 때만 묻는다.
    versions: Vec<Arc<dyn ExternalResourceVersionPort>>,
    /// 그 폴더의 저장소에 이은 문서이다. 문서의 장부 (plan 22) 만 읽는다.
    documents: Box<LinkedDocuments>,
}

type LinkedDocuments = dyn Fn(String) -> Result<Vec<ContextResource>> + Send + Sync;

/// 조각의 출처 하나를 원본에서 확인한다. 확인하지 못한 것은 없는 것이다. 주소의 모양은 D1 의 "출처의 주소" 에 있다.
struct Sources {
    store: Arc<dyn ProjectContextStorePort>,
    index: Arc<dyn TalkIndexPort>,
    collect: Arc<ProjectContextCollectService>,
    codex: Arc<dyn TalkSourcePort>,
    claude: Option<Arc<dyn TalkSourcePort>>,
    said: OnceLock<Arc<dyn AkraWorkStorePort>>,
    outside: OnceLock<Outside>,
}

impl Sources {
    /// 목록과 찾기도 부르므로 네트워크를 쓰지 않는다. 버전이 없으면 이레 뒤에 다시 볼 것이 된다.
    fn read(&self, project_id: &str, kind: SourceKind, source_ref: &str) -> Option<Source> {
        let mut version = None;
        let text = match kind {
            SourceKind::Talk => Some(self.talk(project_id, source_ref)?),
            SourceKind::Said => Some(self.said(source_ref)?),
            SourceKind::File => Some(self.file(project_id, source_ref)?.1),
            SourceKind::Commit => {
                self.commit(project_id, source_ref)?;
                None
            }
            SourceKind::PullRequest => {
                self.pull(project_id, source_ref)?;
                None
            }
            SourceKind::Document => {
                version = self.document(project_id, source_ref)?.current_version;
                None
            }
            SourceKind::Web => return None,
        };
        Some(Source { text, version })
    }

    /// 새 조각을 넣기 전에 한 번 한다: 파일은 그때의 커밋으로 고정하고, PR 과 문서는 지금 읽을 수 있는지 그 서비스에 묻는다.
    /// 찾기의 상태를 잡기 전이므로 서비스가 늦어도 목록과 찾기는 답한다.
    fn settle(&self, piece: &mut Piece) -> Option<()> {
        match piece.source_kind {
            SourceKind::File => {
                piece.source_ref = self.file(&piece.project_id, &piece.source_ref)?.0;
            }
            SourceKind::PullRequest => {
                let pull = self.pull(&piece.project_id, &piece.source_ref)?;
                piece.source_version = Some(self.version(&pull)?);
            }
            SourceKind::Document => {
                let document = self.document(&piece.project_id, &piece.source_ref)?;
                let document = ExternalResourceRef {
                    kind: document.kind,
                    key: document.key,
                    url: document.url,
                    title_hint: None,
                };
                piece.source_version = Some(self.version(&document)?);
            }
            _ => {}
        }
        Some(())
    }

    /// 그 서비스에 물을 수 없거나 읽지 못하면 없다. 이은 뒤에 지워졌거나 접근을 잃은 문서도 그렇다.
    fn version(&self, resource: &ExternalResourceRef) -> Option<String> {
        let mut versions = self.outside.get()?.versions.iter();
        let port = versions.find(|it| it.kind() == resource.kind)?;
        port.current_version(resource).ok()
    }

    fn folders(&self, project_id: &str) -> Option<Vec<String>> {
        let places = self.store.project(project_id).ok()??.places.into_iter();
        let folders = places.map(|place| match place {
            ProjectPlace::Repository { workspace, .. } => workspace,
            ProjectPlace::Folder { path } => path,
        });
        Some(folders.collect())
    }

    /// 커밋을 고정한 주소와, 그 줄의 글이다. 커밋의 자리에는 `origin/<브랜치>` 도 온다.
    fn file(&self, project_id: &str, source_ref: &str) -> Option<(String, String)> {
        let (revision, place) = source_ref.split_once(':')?;
        let lined = place.rsplit_once(':');
        let lined = lined.and_then(|(path, lines)| Some((path, line_range(lines)?)));
        let path = lined.as_ref().map_or(place, |(path, _)| path);
        let read = |folder: String| {
            let read = GitAkraWorkCodeAdapter.read_at(&folder, revision, path);
            read.ok().flatten()
        };
        let mut files = self.folders(project_id)?.into_iter().filter_map(read);
        let file = files.next()?;
        // 저장소가 둘이고 둘 다에 있으면 어느 쪽인지 모른다.
        if files.any(|other| other.commit != file.commit) {
            return None;
        }
        let text = match lined {
            Some((_, range)) => file.text.lines().collect::<Vec<_>>().get(range)?.join("\n"),
            None => file.text,
        };
        Some((format!("{}:{place}", file.commit), text))
    }

    /// 온전한 커밋 id 이다. 이 컴퓨터에 받아 둔 것만 안다.
    fn commit(&self, project_id: &str, sha: &str) -> Option<()> {
        let known = |folder: &String| {
            let read = GitHistoryAdapter.read_commit_detail(folder, sha);
            read.is_ok_and(|commit| commit.is_some())
        };
        let found = is_git_commit_id(sha) && self.folders(project_id)?.iter().any(known);
        found.then_some(())
    }

    /// `<소유자>/<저장소>#<번호>` 이다. 이 프로젝트의 GitHub 저장소인지만 본다.
    fn pull(&self, project_id: &str, key: &str) -> Option<ExternalResourceRef> {
        let (repository, number) = key.split_once('#')?;
        number.parse::<u64>().ok().filter(|number| *number > 0)?;
        let ours = |folder: &String| {
            GithubReviewPollerAdapter::review_repository(Path::new(folder))
                .is_ok_and(|name| name.eq_ignore_ascii_case(repository))
        };
        let ours = self.folders(project_id)?.iter().any(ours);
        ours.then(|| ExternalResourceRef {
            kind: "github".into(),
            key: key.into(),
            url: format!("https://github.com/{repository}/pull/{number}"),
            title_hint: None,
        })
    }

    /// `<서비스>:<문서>` 이다. 사람이나 봇이 그 저장소에 이은 문서만 안다. 원본은 넣을 때 본다 (`settle`).
    fn document(&self, project_id: &str, address: &str) -> Option<ContextResource> {
        let (kind, key) = address.split_once(':')?;
        let documents = &self.outside.get()?.documents;
        let places = self.store.project(project_id).ok()??.places;
        places.into_iter().find_map(|place| {
            // 저장소 식별자가 없는 폴더는 이은 문서도 없다. 물으면 식별자가 새로 생긴다.
            let ProjectPlace::Repository { workspace, .. } = place else {
                return None;
            };
            let mut linked = documents(workspace).ok()?.into_iter();
            linked.find(|it| it.kind == kind && it.key == key)
        })
    }

    /// `<codex 나 claude>:<대화>:<아이템>` 이다. 색인의 사본이 아니라 원본의 글을 준다.
    fn talk(&self, project_id: &str, source_ref: &str) -> Option<String> {
        let (name, item) = source_ref.split_once(':')?;
        let (provider, reader) = match name {
            "codex" => (TalkProvider::Codex, &self.codex),
            // 동의하지 않은 동안에는 원본을 확인하지도 않는다.
            "claude" if self.store.status().ok()?.claude_talks => {
                (TalkProvider::Claude, self.claude.as_ref()?)
            }
            _ => return None,
        };
        let (talk_id, item_id) = item.split_once(':')?;
        let read = self.index.checkpoint(provider, talk_id).ok()?;
        let belongs = match read {
            Some(checkpoint) => checkpoint.project_id == project_id,
            // 색인을 지운 뒤에는 대화의 목록으로 확인한다.
            None => {
                let project = self.store.project(project_id).ok()??;
                let sources = self.collect.source_ids(&project).ok()?;
                sources.contains(&format!("{name}:{talk_id}"))
            }
        };
        if !belongs {
            return None;
        }
        // 새 조각의 출처는 상태를 놓고 읽는다. 그 사이에 끄거나 동의를 거두면 다음 쪽을 열지 않는다.
        let go_on = || {
            let allowed = |it: ContextStatus| {
                it.enabled && (provider == TalkProvider::Codex || it.claude_talks)
            };
            self.store.status().is_ok_and(allowed)
        };
        reader.item_text(talk_id, item_id, &go_on).ok()?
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

/// `12` 나 `12-15` 이다. 줄은 1 부터 센다.
fn line_range(lines: &str) -> Option<std::ops::Range<usize>> {
    let (first, last) = lines.split_once('-').unwrap_or((lines, lines));
    let (first, last): (usize, usize) = (first.parse().ok()?, last.parse().ok()?);
    (first > 0 && first <= last).then(|| first - 1..last)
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
