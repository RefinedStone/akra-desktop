//! 적힌 말을 듣는 곳이다. 부르는 곳은 말을 적은 요청, 다시 켜진 Gateway, 바뀐 설정, 사람의 다시 시도뿐이다. 폴링하지 않는다.
//! 한 번에 하나만 듣는다. 듣는 동안 적힌 말은 같은 고리가 장부에서 다시 읽는다.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow, ensure};

use super::AkraWorkHost;
use crate::application::port::inbound::akra_work_host_port::Listening;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::service::akra_work::listen::{
    ListenContext, ListenService, RepositoryIssue,
};
use crate::domain::akra_work::engine::Engine;

/// 한 번 부르는 시간이다. 넘으면 답하지 못한 것이다.
const TIMEOUT: Duration = Duration::from_secs(90);

pub(super) struct Listener {
    service: ListenService,
    bot: Arc<dyn AkraWorkBotPort>,
    settings: Arc<dyn EngineSettingsPort>,
    state: Mutex<State>,
    generation: AtomicU64,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// `again` 이면 듣는 동안 또 불렀다. `cancel` 은 이번 듣기만의 것이고 다시 쓰지 않는다: 껐다가 바로 켜도 앞의
    /// 듣기는 멈춘 채이다.
    Now {
        again: bool,
        cancel: Arc<AtomicBool>,
    },
    Failed(Option<crate::domain::akra_work::attempt::ModelFailure>, u64),
}

impl State {
    fn now() -> Self {
        Self::Now {
            again: false,
            cancel: Arc::default(),
        }
    }
}

impl Listener {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 지금 듣는 것을 멈추는 표시이다.
    fn cancel(&self) -> Option<Arc<AtomicBool>> {
        match &*self.state() {
            State::Now { cancel, .. } => Some(cancel.clone()),
            State::Idle | State::Failed(..) => None,
        }
    }

    fn allowed(&self) -> Result<bool> {
        Ok(self.settings.try_load()?.allows(Engine::Codex, None))
    }

    /// 설정을 읽지 못한 것은 꺼진 것이 아니다. 부르지 않고 답하지 못했다고 알린다.
    fn off(&self) -> bool {
        matches!(self.allowed(), Ok(false))
    }
}

impl AkraWorkHost {
    /// 봇을 잇고, 앞의 실행이 답하지 못한 말부터 듣는다. 잇지 않은 호스트는 말을 적기만 한다.
    pub fn start_listening(
        self: &Arc<Self>,
        bot: Arc<dyn AkraWorkBotPort>,
        settings: Arc<dyn EngineSettingsPort>,
    ) {
        let service = ListenService::new(self.store.clone(), bot.clone(), settings.clone());
        let initial = if bot.tracks_dispatch() {
            match self.read_reader_application(&service, true) {
                Ok(saved) => saved.failure.map_or(State::Idle, |failure| {
                    State::Failed(Some(failure), saved.generation)
                }),
                Err(_) => State::Failed(
                    Some(crate::domain::akra_work::attempt::ModelFailure {
                        stage: crate::domain::akra_work::attempt::Role::Read,
                        kind: crate::domain::akra_work::attempt::ModelFailureKind::Unknown,
                        reason: crate::domain::delegation::EndReason::Unknown,
                    }),
                    0,
                ),
            }
        } else {
            State::Idle
        };
        let _ = self.listener.set(Listener {
            service,
            bot,
            settings,
            state: Mutex::new(initial),
            generation: AtomicU64::default(),
        });
        self.listen();
    }

    /// Clear the known reply fence only after the durable speech ledger has
    /// acknowledged every outstanding input. A lost process leaves a visible
    /// retryable failure rather than silently issuing another model call.
    fn read_reader_application(
        &self,
        service: &ListenService,
        reconcile: bool,
    ) -> Result<crate::application::port::outbound::akra_work_store_port::ReaderState> {
        let saved = self.store.reader_state()?;
        if reconcile
            && saved.pending_application
            && !service
                .owed()?
                .iter()
                .any(|said| saved.through == 0 || said.number <= saved.through)
        {
            self.store.finish_reader(saved, None)?;
            Ok(
                crate::application::port::outbound::akra_work_store_port::ReaderState {
                    pending_application: false,
                    failure: None,
                    ..saved
                },
            )
        } else {
            Ok(saved)
        }
    }

    pub(super) fn answering(&self) -> bool {
        self.listener.get().is_some_and(|listener| !listener.off())
    }

    pub(super) fn listening(&self) -> Option<Listening> {
        match *self.listener.get()?.state() {
            State::Idle => None,
            State::Now { .. } => Some(Listening::Now),
            State::Failed(..) => Some(Listening::Failed),
        }
    }

    pub(super) fn listener_failure(
        &self,
    ) -> (
        Option<crate::domain::akra_work::attempt::ModelFailure>,
        Option<u64>,
    ) {
        let Some(listener) = self.listener.get() else {
            return (None, None);
        };
        match *listener.state() {
            State::Failed(Some(failure), generation) => (Some(failure), Some(generation)),
            _ => (None, None),
        }
    }

    pub(super) fn look_at_codex(&self) -> bool {
        self.listener.get().is_some_and(|listener| {
            self.waits_for_codex(listener.bot.as_ref(), listener.settings.as_ref())
        })
    }

    /// 앞의 설정으로 준비하던 듣기를 멈춘다. 설정을 저장한 요청이 돌아오기 전이므로, 끈 뒤에는 턴이 나가지 않는다.
    pub(super) fn stop_listening(&self) {
        if let Some(cancel) = self.listener.get().and_then(Listener::cancel) {
            cancel.store(true, Ordering::Release);
        }
    }

    /// 답하지 않은 말이 있으면 듣기 시작하고 바로 돌아온다.
    pub(super) fn listen(self: &Arc<Self>) {
        self.listen_inner(false, None);
    }
    pub(super) fn retry_listen(self: &Arc<Self>, version: Option<u64>) -> bool {
        self.listen_inner(true, version)
    }
    fn listen_inner(self: &Arc<Self>, explicit: bool, version: Option<u64>) -> bool {
        let Some(listener) = self.listener.get().filter(|listener| !listener.off()) else {
            return false;
        };
        {
            let mut state = listener.state();
            if matches!(*state, State::Failed(Some(failure), generation) if !explicit || version != Some(generation) || failure.kind == crate::domain::akra_work::attempt::ModelFailureKind::Unknown)
            {
                return false;
            }
            if version.is_some()
                && !matches!(*state, State::Failed(Some(_), generation) if version == Some(generation))
            {
                return false; // a retry token is consumed by its first admission
            }
            if let State::Now { again, .. } = &mut *state {
                *again = true;
                return true;
            }
            // 장부를 읽지 못하면 듣기가 실패로 알린다.
            if listener.service.owed().is_ok_and(|owed| owed.is_empty()) {
                if listener.bot.tracks_dispatch() {
                    let Ok(saved) = self.store.reader_state() else {
                        return false;
                    };
                    if let Some(failure) = saved.failure {
                        if failure.kind
                            == crate::domain::akra_work::attempt::ModelFailureKind::Unknown
                        {
                            *state = State::Failed(Some(failure), saved.generation);
                            return false;
                        }
                        if self.store.finish_reader(saved, None).is_err() {
                            return false;
                        }
                    }
                }
                *state = State::Idle;
                return false;
            }
            *state = State::now();
        }
        self.changes.send_replace(());
        let host = self.clone();
        let runtime = tokio::runtime::Handle::current();
        // tokio 의 일로 두면 Gateway 가 멈출 때 모델의 답을 기다린다.
        std::thread::spawn(move || {
            // 들은 뒤에 순환을 깨운다. 그것은 tokio 의 일이다.
            let _runtime = runtime.enter();
            if let Some(listener) = host.listener.get() {
                host.listen_until_quiet(listener);
            }
        });
        true
    }

    fn listen_until_quiet(self: &Arc<Self>, listener: &Listener) {
        while let Some(cancel) = listener.cancel() {
            let heard = catch_unwind(AssertUnwindSafe(|| self.hear(listener, &cancel)))
                .unwrap_or_else(|_| Err(anyhow!("akra_listener_stopped")));
            if let Err(error) = &heard {
                tracing::warn!(error = %format!("{error:#}"), "akra did not answer");
            }
            let mut state = listener.state();
            // 실패하면 듣는 동안 온 부름으로 다시 부르지 않는다: 그 말을 이미 듣고 실패했을 수 있다.
            let again = heard.is_ok() && matches!(*state, State::Now { again: true, .. });
            let durable = if listener.bot.tracks_dispatch() {
                use crate::domain::akra_work::attempt::{ModelFailure, ModelFailureKind, Role};
                use crate::domain::delegation::EndReason;
                let failed_state =
                    || crate::application::port::outbound::akra_work_store_port::ReaderState {
                        generation: 0,
                        pending_application: false,
                        through: 0,
                        failure: Some(ModelFailure {
                            stage: Role::Read,
                            kind: ModelFailureKind::Unknown,
                            reason: EndReason::Unknown,
                        }),
                    };
                let reconciled = self.read_reader_application(&listener.service, heard.is_ok());
                Some(match reconciled {
                    Ok(saved)
                        if saved.pending_application
                            && heard
                                .as_ref()
                                .err()
                                .is_some_and(|error| error.is::<serde_json::Error>()) =>
                    {
                        let failure = ModelFailure {
                            stage: Role::Read,
                            kind: ModelFailureKind::Failed,
                            reason: EndReason::ResultInvalid,
                        };
                        match self.store.finish_reader(saved, Some(failure)) {
                            Ok(()) => crate::application::port::outbound::akra_work_store_port::ReaderState { pending_application: false, failure: Some(failure), ..saved },
                            Err(_) => failed_state(),
                        }
                    }
                    Ok(saved) => saved,
                    Err(_) => failed_state(),
                })
            } else {
                None
            };
            let generation = durable.map_or_else(
                || listener.generation.fetch_add(1, Ordering::AcqRel) + 1,
                |saved| saved.generation,
            );
            let failure = durable.and_then(|saved| saved.failure).or_else(|| {
                heard
                    .as_ref()
                    .err()
                    .and_then(|error| {
                        error.downcast_ref::<crate::domain::akra_work::attempt::ModelFailure>()
                    })
                    .copied()
            });
            if failure.is_none() && (again || cancel.load(Ordering::Acquire)) {
                *state = State::now();
                continue;
            }
            *state = if heard.is_ok() && failure.is_none() {
                State::Idle
            } else {
                State::Failed(failure, generation)
            };
            break;
        }
        self.changes.send_replace(());
    }

    /// 여러 프로젝트에서는 말 순서대로, 한 폴더 모드에서는 먼저 한 말의 폴더부터 듣는다.
    fn hear(self: &Arc<Self>, listener: &Listener, cancel: &AtomicBool) -> Result<()> {
        ensure!(!self.look_at_codex(), "akra_codex_too_old");
        if let Some(projects) = self.many_projects() {
            while !cancel.load(Ordering::Acquire) && listener.allowed()? {
                let env = crate::application::service::akra_work::listen::many::ManyContext {
                    projects: projects.as_ref(),
                    context: self
                        .project_context()
                        .ok_or_else(|| anyhow!("akra_project_unavailable"))?
                        .as_ref(),
                    budget: self.work_budget(),
                    now: (self.now)(),
                };
                if !listener.service.hear_many(&env, cancel, TIMEOUT)? {
                    break;
                }
                self.changes.send_replace(());
                if self.replay_pieces().is_err() {
                    tracing::warn!("reserved project pieces still pending");
                }
                self.start_cycles();
            }
            return Ok(());
        }
        while !cancel.load(Ordering::Acquire) && listener.allowed()? {
            let Some(first) = listener.service.owed()?.into_iter().next() else {
                break;
            };
            listener.service.drain(
                &self.listen_context(first.workspace),
                cancel,
                TIMEOUT,
                || (self.now)(),
                || {
                    self.changes.send_replace(());
                    // 새 기획이나 바뀐 결정을 바로 잇는다.
                    self.start_cycles();
                },
            )?;
        }
        Ok(())
    }

    fn listen_context(&self, workspace: Option<String>) -> ListenContext {
        let known = workspace
            .as_deref()
            .ok_or(RepositoryIssue::NoFolder)
            .and_then(|folder| {
                (self.repository)(folder).map_err(|error| {
                    let issue = error
                        .downcast_ref::<RepositoryIssue>()
                        .copied()
                        .unwrap_or(RepositoryIssue::ReadFailed);
                    tracing::warn!(%issue, "akra listens without a repository");
                    issue
                })
            });
        let (project, repository) = match known {
            Ok((project, repository)) => (project, Ok(repository)),
            Err(issue) => (folder_name(workspace.as_deref()), Err(issue)),
        };
        ListenContext {
            project,
            workspace,
            repository,
            budget: self.work_budget(),
            past: self.project_context().cloned(),
            later: {
                let changes = self.changes.clone();
                Arc::new(move || changes.send_replace(()))
            },
        }
    }
}

fn folder_name(workspace: Option<&str>) -> String {
    workspace
        .and_then(|folder| Path::new(folder).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
