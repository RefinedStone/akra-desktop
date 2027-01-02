//! Akra 에게 맡긴 일의 호스트이다 (plan 65): 대화 장부, dot 던지기와 결과 관찰.
//! 기획과 쪼개기는 Codex 가 켜져 있으면 돈다. 조각을 만들고 검토하고 합치는 순환은 따로 켰을 때만 돈다.
//! Gateway 마다 하나이다: 한 번에 하나만 보내기와 1분 간격을 `throws` 하나가 지킨다.
mod conversation;
mod cycle;
pub(super) mod guard;
mod listen;
mod observe;
mod plan;
mod progress;
mod projects;
pub use cycle::CycleConnection;

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::watch;

use super::dot_throw::DotThrowService;
use super::look::LookService;
use super::unclean::{Origins, may_show};
use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkHostPort, AkraWorkRequestError, AnswerRequest, DOTS_LOOK_METHOD, DOTS_THROW_METHOD,
    DOTS_THROWS_METHOD, Listening, LookRequest, ThrowRecord, ThrowRequest, ThrowsResponse,
    WORK_ANSWER_METHOD, WORK_LISTEN_METHOD, WORK_PREPARE_METHOD, WORK_READ_METHOD, WORK_SAY_METHOD,
    WORK_STOP_METHOD, WORK_WATCH_METHOD,
};
use crate::application::port::inbound::project_context_port::ProjectContextPort;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort;
use crate::application::port::outbound::akra_work_project_port::AkraWorkProjectPort;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, EngineSettingsPort,
};
use crate::domain::akra_work::attempt::{Attempt, Receipt};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::{Budget, Chunk, ChunkState, Work, WorkRepository, WorkStage};

/// 첫 말 하나, 묻기 둘 (답이 없을 때, 찾은 PR 이 이 일의 것인지), 고칠 것 둘이다 (plan 65 D2 §6).
const THROW_SENDS: u32 = 5;
const THROW_LIFETIME_MS: i64 = 24 * 60 * 60 * 1000;
/// 기획하는 일이다: 기획과 쪼개기에 열 번쯤, 조각마다 만들기, 묻기, 고치기, 검토에 여덟 번쯤 부른다.
const WORK_SENDS: u32 = 60;
const WORK_LIFETIME_MS: i64 = 7 * THROW_LIFETIME_MS;
const TITLE_MAX_CHARS: usize = 80;
const ID_MAX_BYTES: usize = 128;

type Clock = Box<dyn Fn() -> i64 + Send + Sync>;
/// 폴더가 속한 저장소의 이름 (`owner/name`) 과 저장소이다.
type RepositoryReader = Box<dyn Fn(&str) -> anyhow::Result<(String, WorkRepository)> + Send + Sync>;

pub struct AkraWorkHost {
    project_context: OnceLock<Arc<dyn ProjectContextPort>>,
    store: Arc<dyn AkraWorkStorePort>,
    throws: Arc<DotThrowService>,
    look: LookService,
    cycle: Option<CycleConnection>,
    cycles: cycle::Cycles,
    listener: OnceLock<listen::Listener>,
    planner: OnceLock<plan::Planner>,
    prepared: Mutex<progress::Prepared>,
    checking_watches: Mutex<()>,
    ci_workers: Arc<guard::CiWorkers>,
    /// 마지막으로 봇을 부르려 할 때 본 옛 Codex 의 판이다.
    old_codex: Mutex<Option<String>>,
    observing: AtomicBool,
    reading: AtomicBool,
    paused_wakes: Mutex<BTreeSet<(String, observe::TimerKind, i64)>>,
    repository: RepositoryReader,
    now: Clock,
    /// 같은 id 의 두 요청이 함께 오면 뒤의 것은 앞의 것이 남긴 기록을 받는다.
    throwing: Mutex<()>,
    changes: watch::Sender<()>,
}

impl AkraWorkHost {
    /// Gateway 가 시작할 때만 연결한다. 저장소 검증이나 원자적 쓰기 없이 일부만 켜지 않는다.
    pub fn connect_many_projects(
        &self,
        enabled: bool,
        projects: Option<Arc<dyn AkraWorkProjectPort>>,
    ) -> anyhow::Result<()> {
        if !enabled {
            return Ok(());
        }
        anyhow::ensure!(
            self.project_context().is_some() && self.store.many().is_some(),
            "akra_many_projects_not_connected"
        );
        let projects = projects.ok_or_else(|| anyhow::anyhow!("akra_project_resolver_missing"))?;
        self.throws
            .projects
            .set(projects)
            .map_err(|_| anyhow::anyhow!("akra_many_projects_already_connected"))?;
        Ok(self.replay_pieces()?)
    }

    /// 스위치는 고정이지만 맥락 동의는 실행 중에도 바뀐다.
    pub fn many_projects(&self) -> Option<&Arc<dyn AkraWorkProjectPort>> {
        let projects = self.throws.projects.get()?;
        self.project_context()?
            .status()
            .ok()?
            .enabled
            .then_some(projects)
    }

    /// M18 이 시작 전에 한 번 꽂는다. M1 은 port 를 부르거나 동작을 켜지 않는다.
    pub fn connect_project_context(
        &self,
        context: Arc<dyn ProjectContextPort>,
    ) -> Result<(), Arc<dyn ProjectContextPort>> {
        self.project_context.set(context)
    }

    /// 비어 있으면 기존 입력과 보내는 글을 그대로 쓴다.
    pub fn project_context(&self) -> Option<&Arc<dyn ProjectContextPort>> {
        self.project_context.get()
    }

    /// `throws` 는 같은 `store` 로 만든 것이다.
    pub fn new(
        store: Arc<dyn AkraWorkStorePort>,
        throws: Arc<DotThrowService>,
        look: LookService,
        repository: RepositoryReader,
        now: Clock,
        cycle: Option<CycleConnection>,
    ) -> Arc<Self> {
        Arc::new(Self {
            project_context: OnceLock::new(),
            store,
            throws,
            look,
            cycle,
            cycles: cycle::Cycles::default(),
            listener: OnceLock::new(),
            planner: OnceLock::new(),
            prepared: Mutex::default(),
            checking_watches: Mutex::default(),
            ci_workers: Arc::default(),
            old_codex: Mutex::default(),
            observing: AtomicBool::new(false),
            reading: AtomicBool::new(false),
            paused_wakes: Mutex::new(BTreeSet::new()),
            repository,
            now,
            throwing: Mutex::new(()),
            changes: watch::Sender::default(),
        })
    }

    /// 봇을 부르기 전에 본다. 옛 Codex 이면 부르지 않고 그 판을 화면에 알린다. 실패가 아니므로 예산과 시도를 쓰지 않고, 올린 뒤에
    /// 사람의 말, 다시 시도, 새 시작에서 이어 한다.
    fn waits_for_codex(
        &self,
        bot: &dyn AkraWorkBotPort,
        settings: &dyn EngineSettingsPort,
    ) -> bool {
        let on = settings
            .try_load()
            .is_ok_and(|settings| settings.allows(Engine::Codex, None));
        let found = on.then(|| bot.old_codex()).flatten();
        let waits = found.is_some();
        let mut known = self
            .old_codex
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let changed = *known != found;
        *known = found;
        drop(known);
        if changed {
            self.changes.send_replace(());
        }
        waits
    }

    /// Codex 를 끄면 옛 판도 알리지 않는다: 부르지 않는다.
    fn known_old_codex(&self) -> Option<String> {
        let known = self
            .old_codex
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        known.clone().filter(|_| self.answering())
    }

    /// 앞의 실행이 보냈는지 모르는 말을 방에서 찾아 적는다. 다시 보내지 않는다. 네트워크를 기다린다.
    pub fn settle_unknown(&self) -> Result<(), AkraWorkStoreError> {
        for attempt in self.store.attempts(None)? {
            if attempt.state.is_closed() || !has_unknown_message(&attempt) {
                continue;
            }
            match self.throws.settle(&attempt.work_id, &attempt.id) {
                Ok(_) => self.changes.send_replace(()),
                Err(error) => {
                    tracing::warn!(%error, attempt = %attempt.id, "the dot message is not confirmed");
                }
            }
        }
        Ok(())
    }

    fn throw(&self, request: &ThrowRequest) -> Result<ThrowRecord, AkraWorkRequestError> {
        let _one = self.throwing.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = self.direct_record(&request.id).map_err(refused)? {
            // 방을 읽지 못해도 있는 기록은 돌려준다: 앞의 요청이 보냈을 수 있으므로 거절이 아니다.
            let settled = self
                .throws
                .settle(&known.attempt.work_id, &known.attempt.id);
            self.changes.send_replace(());
            return Ok(ThrowRecord {
                attempt: settled.unwrap_or(known.attempt),
                ..known
            });
        }
        let work = self.new_work(request)?;
        let attempt = self
            .throws
            .throw_new(work, &chunk_id(&request.id), &attempt_id(&request.id));
        self.changes.send_replace(());
        Ok(ThrowRecord {
            attempt: attempt.map_err(refused)?,
            receipts: Vec::new(),
        })
    }

    /// 직접 던지기의 중복 확인에는 순환이 만든 시도를 쓰지 않는다.
    fn direct_record(&self, id: &str) -> Result<Option<ThrowRecord>, AkraWorkStoreError> {
        self.throw_record(id, &attempt_id(id))
    }

    /// 영수증을 먼저 읽는다. 시도는 읽은 영수증보다 오래된 것이 아니다.
    fn throw_record(
        &self,
        work_id: &str,
        attempt_id: &str,
    ) -> Result<Option<ThrowRecord>, AkraWorkStoreError> {
        let receipts = self.store.receipts(work_id)?;
        let attempts = self.store.attempts(Some(work_id))?;
        let attempt = attempts
            .into_iter()
            .find(|attempt| attempt.id == attempt_id);
        Ok(attempt.map(|attempt| with_receipts(attempt, &receipts)))
    }

    fn throw_lock_changes(&self) -> Option<u64> {
        self.throws.projects.get().map(|p| p.lock_changes())
    }

    /// 전송 기록에는 보낸 원문도 있다. 한 일의 기획과 결정을 쓴 시도까지 함께 읽되 장부 순서를 지킨다.
    fn visible_throws(&self, works: &[Work], attempts: Vec<Attempt>) -> Vec<Attempt> {
        let changes = self.throw_lock_changes();
        let mut grouped = BTreeMap::<_, Vec<_>>::new();
        for (index, attempt) in attempts.iter().enumerate() {
            grouped
                .entry(&attempt.work_id)
                .or_default()
                .push((index, attempt));
        }
        let catalog = OnceCell::new();
        let mut visible = vec![false; attempts.len()];
        let mut protected = Vec::new();
        for work in works {
            let Some(rows) = grouped.get(&work.id) else {
                continue;
            };
            let Some(key) = &work.project_id else {
                for &(index, attempt) in rows {
                    visible[index] = attempt.throw.is_some();
                }
                continue;
            };
            let Some(known) = catalog.get_or_init(|| {
                self.many_projects()?;
                self.project_context()?.known_for_display().ok()
            }) else {
                continue;
            };
            if !known
                .iter()
                .any(|p| p.id == key.id && p.generation == key.generation && !p.locked)
            {
                continue;
            }
            let history = || rows.iter().map(|&(_, a)| a);
            let origins = Origins::of(work, history());
            for &(index, attempt) in rows {
                let Some(seen) = origins.of_throw(work, attempt, history()) else {
                    continue;
                };
                if may_show(known, seen, None) {
                    protected.push(index);
                }
            }
        }
        // 뒤의 기록을 읽을 때 잠금이 바뀌면 앞에서 고른 여러 프로젝트의 기록도 내보내지 않는다.
        if changes == self.throw_lock_changes() {
            for index in protected {
                visible[index] = true;
            }
        }
        attempts
            .into_iter()
            .zip(visible)
            .filter_map(|(a, show)| show.then_some(a))
            .collect()
    }

    fn all_throws(&self) -> Result<ThrowsResponse, AkraWorkStoreError> {
        let mut receipts = Vec::new();
        let works = self.store.works()?;
        for work in &works {
            receipts.extend(self.store.receipts(&work.id)?);
        }
        let attempts = self.visible_throws(&works, self.store.attempts(None)?);
        let throws = attempts
            .into_iter()
            .map(|attempt| with_receipts(attempt, &receipts))
            .collect();
        Ok(ThrowsResponse { throws })
    }

    /// 조각 하나인 일이다. 기획을 거치지 않으므로 정한 것과 한 장이 없다.
    fn new_work(&self, request: &ThrowRequest) -> Result<Work, AkraWorkRequestError> {
        let id = &request.id;
        if id.is_empty() || id.len() > ID_MAX_BYTES || id.chars().any(char::is_control) {
            return Err(refused("akra_work_id_invalid"));
        }
        let task = request.task.trim();
        let title: String = task
            .lines()
            .next()
            .ok_or_else(|| refused("akra_task_missing"))?
            .chars()
            .take(TITLE_MAX_CHARS)
            .collect();
        let (project, repository) =
            (self.repository)(&request.workspace).map_err(|error| refused(format!("{error:#}")))?;
        Ok(Work {
            id: id.clone(),
            version: 0,
            project_id: None,
            project,
            repository: Some(repository),
            goal: title.clone(),
            check: None,
            revision: 1,
            stage: WorkStage::Doing,
            decisions: Vec::new(),
            chunks: vec![Chunk {
                id: chunk_id(id),
                title,
                task: task.to_owned(),
                needs: Vec::new(),
                keeps: Vec::new(),
                // 나누지 않은 일이므로 모른다.
                expected_lines: 0,
                model: None,
                revision: 1,
                state: ChunkState::Waiting,
                note: None,
                attempt_id: None,
                pull: None,
            }],
            questions: Vec::new(),
            sheet: Vec::new(),
            budget: self.new_budget(),
        })
    }

    fn new_budget(&self) -> Budget {
        Budget {
            sends_left: THROW_SENDS,
            until: (self.now)() + THROW_LIFETIME_MS,
        }
    }

    fn work_budget(&self) -> Budget {
        Budget {
            sends_left: WORK_SENDS,
            until: (self.now)() + WORK_LIFETIME_MS,
        }
    }

    fn answer_throw(&self, params: Value) -> Result<Value, AkraWorkRequestError> {
        let request: ThrowRequest = parse(params)?;
        // 도중에 멈춰도 적은 시도가 있으면 갔을 수 있다. 거절이 아니라 그 기록으로 답한다.
        let thrown = catch_unwind(AssertUnwindSafe(|| self.throw(&request))).unwrap_or_else(|_| {
            self.direct_record(&request.id)
                .map_err(refused)?
                .ok_or_else(|| refused("akra_request_stopped"))
        });
        value(thrown?)
    }
}

impl AkraWorkHostPort for AkraWorkHost {
    fn request(
        self: Arc<Self>,
        method: String,
        params: Value,
    ) -> BoxFuture<'static, Result<Value, AkraWorkRequestError>> {
        Box::pin(async move {
            // 던지기는 네트워크를, 읽기는 파일을 기다린다.
            tokio::task::spawn_blocking(move || match method.as_str() {
                WORK_PREPARE_METHOD => self.prepare_progress(parse(params)?).map_err(refused),
                WORK_WATCH_METHOD => self.watch_request(parse(params)?).map_err(refused),
                WORK_SAY_METHOD => {
                    let said = self.say(conversation::parse(params)?)?;
                    // 말에는 일의 id 가 없다. 사람이 PR 을 합쳤거나 설정을 고쳤을 수 있다.
                    self.start_cycles();
                    value(said)
                }
                WORK_ANSWER_METHOD => {
                    let request: AnswerRequest = conversation::parse(params)?;
                    let work_id = request.work_id.clone();
                    let said = self.answer(request)?;
                    self.start_cycle(&work_id);
                    value(said)
                }
                WORK_STOP_METHOD => value(self.stop_work(conversation::parse(params)?)?),
                WORK_READ_METHOD => value(self.read(conversation::parse(params)?)?),
                WORK_LISTEN_METHOD => {
                    self.look_at_codex();
                    self.listen();
                    // 옛 Codex 때문에 쉬던 기획과 검토도 이어 한다.
                    self.start_cycles();
                    Ok(Value::Object(Default::default()))
                }
                DOTS_THROW_METHOD => self.answer_throw(params),
                DOTS_THROWS_METHOD => value(self.all_throws().map_err(refused)?),
                DOTS_LOOK_METHOD => {
                    let request: LookRequest = parse(params)?;
                    value(
                        self.observe_throw(&request.id)
                            .map_err(refused)?
                            .ok_or_else(|| refused("akra_attempt_missing"))?,
                    )
                }
                _ => Err(AkraWorkRequestError::Unsupported),
            })
            .await
            .unwrap_or_else(|_| Err(refused("akra_request_stopped")))
        })
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        Box::pin(stream::unfold(
            self.changes.subscribe(),
            |mut changes| async move { Some((changes.changed().await.ok()?, changes)) },
        ))
    }

    fn engines_changed(self: Arc<Self>) {
        self.stop_listening();
        self.cycles.stop_planning();
        self.changes.send_replace(());
        self.listen();
        self.start_cycles();
    }

    /// 듣고 있거나, 마감이나 순환이 다시 볼 시각이 남아 있으면 Gateway 의 유휴 종료를 막는다. 그 뒤에는 사람이 다시 볼 수 있다.
    fn has_pending_work(&self) -> bool {
        self.reading.load(std::sync::atomic::Ordering::Acquire)
            || self.listening() == Some(Listening::Now)
            || self.cycles.busy()
            || self.ci_workers.busy()
            || self.has_observation_deadline()
    }
}

fn chunk_id(work_id: &str) -> String {
    format!("{work_id}/chunk")
}

fn attempt_id(work_id: &str) -> String {
    format!("{work_id}/dot")
}

fn has_unknown_message(attempt: &Attempt) -> bool {
    let throw = attempt.throw.as_ref();
    throw.is_some_and(|throw| {
        throw.messages.iter().any(|message| {
            !message.not_sent && message.sent.as_ref().is_none_or(|sent| !sent.service_time)
        })
    })
}

fn with_receipts(attempt: Attempt, receipts: &[Receipt]) -> ThrowRecord {
    let receipts = receipts
        .iter()
        .filter(|receipt| receipt.attempt_id == attempt.id)
        .cloned()
        .collect();
    ThrowRecord { attempt, receipts }
}

fn parse<T: DeserializeOwned>(params: Value) -> Result<T, AkraWorkRequestError> {
    serde_json::from_value(params).map_err(refused)
}

fn value(answer: impl Serialize) -> Result<Value, AkraWorkRequestError> {
    serde_json::to_value(answer).map_err(refused)
}

fn refused(reason: impl std::fmt::Display) -> AkraWorkRequestError {
    AkraWorkRequestError::Refused(reason.to_string())
}
