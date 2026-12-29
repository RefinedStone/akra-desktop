//! 적힌 말을 듣는 곳이다. 부르는 곳은 말을 적은 요청, 다시 켜진 Gateway, 바뀐 설정, 사람의 다시 시도뿐이다. 폴링하지 않는다.
//! 한 번에 하나만 듣는다. 듣는 동안 적힌 말은 같은 고리가 장부에서 다시 읽는다.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow};

use super::AkraWorkHost;
use crate::application::port::inbound::akra_work_host_port::Listening;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::service::akra_work::listen::{ListenContext, ListenService};
use crate::domain::akra_work::engine::Engine;

/// 한 번 부르는 시간이다. 넘으면 답하지 못한 것이다.
const TIMEOUT: Duration = Duration::from_secs(90);

pub(super) struct Listener {
    service: ListenService,
    settings: Arc<dyn EngineSettingsPort>,
    state: Mutex<State>,
}

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Idle,
    /// `again` 이면 듣는 동안 또 불렀다.
    Now {
        again: bool,
    },
    Failed,
}

impl Listener {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn allowed(&self) -> bool {
        self.settings.load().allows(Engine::Codex, None)
    }
}

impl AkraWorkHost {
    /// 봇을 잇고, 앞의 실행이 답하지 못한 말부터 듣는다. 잇지 않은 호스트는 말을 적기만 한다.
    pub fn start_listening(
        self: &Arc<Self>,
        bot: Arc<dyn AkraWorkBotPort>,
        settings: Arc<dyn EngineSettingsPort>,
    ) {
        let _ = self.listener.set(Listener {
            service: ListenService::new(self.store.clone(), bot, settings.clone()),
            settings,
            state: Mutex::default(),
        });
        self.listen();
    }

    pub(super) fn answering(&self) -> bool {
        self.listener.get().is_some_and(Listener::allowed)
    }

    pub(super) fn listening(&self) -> Option<Listening> {
        match *self.listener.get()?.state() {
            State::Idle => None,
            State::Now { .. } => Some(Listening::Now),
            State::Failed => Some(Listening::Failed),
        }
    }

    /// 답하지 않은 말이 있으면 듣기 시작하고 바로 돌아온다.
    pub(super) fn listen(self: &Arc<Self>) {
        let Some(listener) = self.listener.get().filter(|listener| listener.allowed()) else {
            return;
        };
        {
            let mut state = listener.state();
            if let State::Now { again } = &mut *state {
                *again = true;
                return;
            }
            // 장부를 읽지 못하면 듣기가 실패로 알린다.
            if listener.service.owed().is_ok_and(|owed| owed.is_empty()) {
                *state = State::Idle;
                return;
            }
            *state = State::Now { again: false };
        }
        self.changes.send_replace(());
        let host = self.clone();
        // tokio 의 일로 두면 Gateway 가 멈출 때 모델의 답을 기다린다.
        std::thread::spawn(move || {
            if let Some(listener) = host.listener.get() {
                host.listen_until_quiet(listener);
            }
        });
    }

    fn listen_until_quiet(&self, listener: &Listener) {
        loop {
            let heard = catch_unwind(AssertUnwindSafe(|| self.hear(listener)))
                .unwrap_or_else(|_| Err(anyhow!("akra_listener_stopped")));
            if let Err(error) = &heard {
                tracing::warn!(error = %format!("{error:#}"), "akra did not answer");
            }
            let mut state = listener.state();
            if matches!(*state, State::Now { again: true }) {
                *state = State::Now { again: false };
                continue;
            }
            *state = if heard.is_ok() {
                State::Idle
            } else {
                State::Failed
            };
            break;
        }
        self.changes.send_replace(());
    }

    /// 먼저 한 말의 폴더부터, 폴더마다 듣는다.
    fn hear(&self, listener: &Listener) -> Result<()> {
        while listener.allowed() {
            let Some(first) = listener.service.owed()?.into_iter().next() else {
                break;
            };
            listener.service.drain(
                &self.listen_context(first.workspace),
                &AtomicBool::new(false),
                TIMEOUT,
                || (self.now)(),
                || {
                    self.changes.send_replace(());
                },
            )?;
        }
        Ok(())
    }

    fn listen_context(&self, workspace: Option<String>) -> ListenContext {
        let known = workspace
            .as_deref()
            .and_then(|folder| match (self.repository)(folder) {
                Ok(known) => Some(known),
                Err(error) => {
                    tracing::warn!(%error, "akra listens without a repository");
                    None
                }
            });
        let (project, repository) = match known {
            Some((project, repository)) => (project, Some(repository)),
            None => (folder_name(workspace.as_deref()), None),
        };
        ListenContext {
            project,
            workspace,
            repository,
            budget: self.new_budget(),
            // 기획과 쪼개기의 순환을 이을 때 함께 바꾼다 (#4451).
            planning: false,
        }
    }
}

fn folder_name(workspace: Option<&str>) -> String {
    workspace
        .and_then(|folder| Path::new(folder).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
