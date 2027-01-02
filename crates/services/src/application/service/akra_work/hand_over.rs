//! 일 조각 하나를 dot 에서 Codex 로 넘기고 그 끝을 읽고, 걸린 것을 고치게 한다 (plan 65 D2 §6 "넘기기", C5, #4450).
//! 언제 넘기고 보고 고칠지는 부르는 쪽이 정한다. 같은 것을 여러 번 불러도 시도 하나, 예산 하나이다. dot 과 kernel 의
//! 답을 기다린다: async 안에서는 `spawn_blocking` 으로 부른다.
use super::dot_throw::{BorrowError, DotThrowService, FollowUp, Materials, protected_text};
use crate::application::port::outbound::akra_work_kernel_port::{
    AkraWorkHandOver, AkraWorkKernelPort, HandOverOutcome, KernelWork,
};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, EngineSettingsPort, WorkChange,
};
use crate::domain::akra_work::attempt::{
    Attempt, AttemptState, LinkedBy, LinkedPull, MessageKind, ModelFailure, ModelFailureKind,
    PullRef, Receipt, ReceiptResult, Role,
};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::{Chunk, ChunkState, Said, Speaker, Work, WorkRepository, WorkStage};
use crate::domain::delegation::EndReason;
use crate::domain::handed_work::HandedWorkFailure;

const SAVE_TRIES: usize = 8;
/// 넘긴 시도의 id 는 앞의 시도의 id (없으면 조각의 id 와 버전) 에 이것을 붙인 것이다. 다시 켜져도 같은 시도를 찾는다.
const CODEX: &str = "/codex";
/// 원문을 일 장부에 복제하지 않고도 재시작 후 빌림 기록이 필요한 시도를 알아본다.
pub(super) const CODEX_LENT: &str = "/codex-lent";

fn prior_id(id: &str) -> Option<&str> {
    id.strip_suffix(CODEX_LENT)
        .or_else(|| id.strip_suffix(CODEX))
}

pub struct HandOverService<'a> {
    pub ledger: &'a dyn AkraWorkStorePort,
    pub cancel: &'a std::sync::atomic::AtomicBool,
    pub settings: &'a dyn EngineSettingsPort,
    pub kernel: &'a dyn AkraWorkKernelPort,
    /// 같은 `ledger` 로 만든 것이다. 같은 맥락에서 빌리고 그만하라는 말을 보낸다.
    pub dots: &'a DotThrowService,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandOver {
    /// Codex 의 시도이다. PR 이 열렸으면 `linked` 가 있다. 그 뒤의 새 커밋은 부르는 쪽이 GitHub 에서 읽어 적는다.
    Going(Box<Attempt>),
    /// kernel 이 받았는지 모른다. `observe` 가 아닌 메서드를 다시 부르면 같은 id 로 이어 간다.
    Unknown { detail: String },
    /// Codex 의 시도가 실패로 닫혔다. 까닭은 영수증에 있다. 다시 부르면 같은 영수증이다.
    Failed(Receipt),
}

/// 넘기지 않은 까닭이다. 아직 넘기지 않은 조각을 거절하면 장부에 아무것도 적지 않는다. 적은 뒤에 Codex 가 꺼지거나, 일이
/// 끝나거나, 조각이 다른 시도로 가도 이 오류이다: 그때 적은 시도는 그대로 남고, 다시 부르면 이어 간다.
#[derive(Debug)]
pub enum HandOverError {
    CodexOff,
    /// dot 의 시도도 열린 채이다. 사람에게 묻는다.
    BudgetSpent,
    /// 일이 끝났거나 멈췄다. 또는 조각을 합쳤거나 뺐다.
    WorkEnded,
    /// 지킬 결정을 아직 정하지 않았다.
    Undecided,
    /// 제목에 잠긴 결정의 글이 있다. 제목은 PR 의 제목이 된다.
    LockedTitle,
    Context(BorrowError),
    /// 조각의 지금 시도가 넘길 수 있는 dot 의 시도도, 지금 버전의 할 일을 넘긴 Codex 의 시도도 아니다. 고치기이면 검토한
    /// 커밋의 PR 이 이어진 열린 Codex 의 시도가 아니다.
    OtherAttempt,
    Missing(&'static str),
    Store(AkraWorkStoreError),
    /// kernel 의 답을 읽지 못했다. 실패가 아니다.
    Kernel(anyhow::Error),
}

impl std::fmt::Display for HandOverError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::CodexOff => "akra_codex_off",
            Self::BudgetSpent => "akra_budget_spent",
            Self::WorkEnded => "akra_work_ended",
            Self::Undecided => "akra_decision_open",
            Self::Context(_) => "akra_context_not_lent",
            Self::LockedTitle => "akra_locked_text",
            Self::OtherAttempt => "akra_attempt_not_movable",
            Self::Missing(what) => return write!(formatter, "akra_{what}_missing"),
            Self::Store(error) => return error.fmt(formatter),
            Self::Kernel(error) => return write!(formatter, "{error:#}"),
        })
    }
}

impl std::error::Error for HandOverError {}

impl From<AkraWorkStoreError> for HandOverError {
    fn from(error: AkraWorkStoreError) -> Self {
        Self::Store(error)
    }
}

/// kernel 에서 본 것이다.
#[derive(Clone, Copy)]
enum Seen<'a> {
    Accepted,
    Pull(&'a PullRef),
    Failed(&'a str, ModelFailure),
    Unknown,
}

fn withdrawn(work_id: &str, at: i64) -> Said {
    Said {
        number: 0,
        who: Speaker::Akra,
        text: "맡긴 일이 차례를 기다리는 사이에, 그 글이 나온 프로젝트가 잠겼거나 잊혔거나 잠금을 확인하지 못했습니다. Codex 는 시작하지 않았습니다. 지금 보일 수 있는 글만으로 다시 맡깁니다.".into(),
        at,
        work_id: Some(work_id.into()),
        workspace: None,
        answers: Vec::new(),
        read_pieces: Vec::new(),
        project_candidates: Vec::new(),
        project_id: None,
        question_number: None,
    }
}

/// 새 Codex 시도를 만드는 까닭이다.
#[derive(Clone, Copy)]
enum Why<'a> {
    Move,
    Fix(Fix<'a>),
    /// 기다리는 사이에 잠겨 kernel 이 시작하지 않은 시도이다. 지금 보일 수 있는 것으로 다시 준비한다.
    Withdrawn(&'a str),
}

/// 고치게 할 것이다.
#[derive(Clone, Copy)]
struct Fix<'a> {
    attempt_id: &'a str,
    pull: &'a PullRef,
    seen: &'a str,
}

/// 진행 중인 일의 한 조각을 장부에서 한 번 읽은 것이다.
#[derive(Clone)]
struct Current {
    work: Work,
    chunk: usize,
    attempts: Vec<Attempt>,
}

impl HandOverService<'_> {
    /// 조각을 Codex 에게 넘긴다. 열린 dot 의 시도, 보내지 못해 닫힌 dot 의 시도, 시도가 없는 조각을 받는다. 이미 넘긴
    /// 조각이면 있는 시도를 돌려주고, 보냈는지 모르는 시도는 같은 id 로 다시 보낸다.
    pub fn start(
        &self,
        work_id: &str,
        chunk_id: &str,
        now: i64,
    ) -> Result<HandOver, HandOverError> {
        let started = self.start_codex(work_id, chunk_id, Why::Move, now);
        self.stop_dot(work_id, chunk_id);
        started
    }

    /// Codex 의 시도 `reviewed_attempt_id` 가 만든 PR 이 검토나 CI 에서 걸렸다. 그 PR 의 끝에서 새 Codex 시도가 새 PR 로
    /// 고친다. `reviewed` 는 걸린 그 커밋이다: 그 뒤에 새 커밋이 적혔으면 다시 봐야 하므로 `OtherAttempt` 이다. `seen` 은
    /// 걸린 까닭이고 조각의 `note` 가 된다. 앞의 PR 은 열린 채 둔다. 몇 번까지인지는 세지 않는다.
    pub fn fix(
        &self,
        work_id: &str,
        chunk_id: &str,
        reviewed_attempt_id: &str,
        reviewed: &PullRef,
        seen: &str,
        now: i64,
    ) -> Result<HandOver, HandOverError> {
        let fix = Fix {
            attempt_id: reviewed_attempt_id,
            pull: reviewed,
            seen,
        };
        let started = self.start_codex(work_id, chunk_id, Why::Fix(fix), now);
        self.stop_dot(work_id, chunk_id);
        started
    }

    /// 넘긴 조각의 끝을 kernel 에서 읽어 적는다. PR 을 잇기만 한다: CI 를 보지 않으므로 `Done` 영수증은 쓰지 않는다.
    /// kernel 이 모르는 시도는 장부를 다시 읽고 같은 id 로 다시 보낸다. 기다리는 사이에 잠겨 시작하지 않은 시도는 새 시도로
    /// 다시 준비한다.
    pub fn look(&self, work_id: &str, chunk_id: &str, now: i64) -> Result<HandOver, HandOverError> {
        let looked = self.look_at_kernel(work_id, chunk_id, Some(now));
        self.stop_dot(work_id, chunk_id);
        looked
    }

    /// `look` 과 같지만 밖으로 아무것도 보내지 않는다. kernel 이 모르는 시도는 `Unknown` 이다. 다시 준비할 시도는 아직 가는 것으로
    /// 답한다: 본 뒤에 순환이 `look` 을 부른다.
    pub(super) fn observe(&self, work_id: &str, chunk_id: &str) -> Result<HandOver, HandOverError> {
        self.look_at_kernel(work_id, chunk_id, None)
    }

    /// kernel 을 읽는 동안 사람이 일을 멈추거나 조각이 다른 시도로 갔을 수 있다. 그러면 보내지 않는다.
    fn send_again(
        &self,
        work_id: &str,
        chunk_id: &str,
        attempt_id: &str,
    ) -> Result<HandOver, HandOverError> {
        let current = self.current(work_id, chunk_id)?;
        let handed = current
            .handed()?
            .filter(|handed| handed.id == attempt_id)
            .ok_or(HandOverError::OtherAttempt)?;
        if handed.state == AttemptState::Failed {
            return self.failed(handed);
        }
        if handed.linked.is_some() {
            return Ok(HandOver::Going(Box::new(handed.clone())));
        }
        self.send(&current, handed)
    }

    fn start_codex(
        &self,
        work_id: &str,
        chunk_id: &str,
        why: Why<'_>,
        now: i64,
    ) -> Result<HandOver, HandOverError> {
        for _ in 0..SAVE_TRIES {
            let mut current = self.current(work_id, chunk_id)?;
            let started = match why {
                Why::Move => current.handed()?,
                Why::Fix(fix) => current.fixing(fix.attempt_id, fix.pull)?,
                Why::Withdrawn(id) => current.handed()?.filter(|it| it.id != id),
            };
            if let Some(handed) = started {
                return match handed.state {
                    AttemptState::Sending => self.look_at_kernel(work_id, chunk_id, Some(now)),
                    AttemptState::Thrown
                        if handed
                            .model_failure
                            .is_some_and(|failure| failure.kind == ModelFailureKind::Unknown) =>
                    {
                        self.look_at_kernel(work_id, chunk_id, Some(now))
                    }
                    AttemptState::Deferred => self.send(&current, handed),
                    AttemptState::Failed => self.failed(handed),
                    _ => Ok(HandOver::Going(Box::new(handed.clone()))),
                };
            }
            self.check_codex_on()?;
            let before = current.chunk().state;
            let (mut attempt, mut changed) = current.reserve(now)?;
            let chunk = current.chunk_mut();
            match why {
                Why::Move => {}
                Why::Fix(fix) => {
                    chunk.state = ChunkState::Fixing;
                    chunk.note = Some(fix.seen.to_owned());
                }
                Why::Withdrawn(_) => {
                    chunk.state = before;
                    // 시작하지 않은 봇이 만든 코드는 없다. 빌려준 글이 변경에 있는지 이 시도로는 묻지 않는다.
                    for withdrawn in &mut changed {
                        withdrawn.findings.clear();
                        withdrawn.granted_projects = Some(Vec::new());
                    }
                }
            }
            // 일을 맡긴 사람은 왜 다시 시작했는지 화면에서 본다.
            let said = matches!(why, Why::Withdrawn(_)).then(|| withdrawn(work_id, now));
            // 보낼 것을 만들 수 없으면 적지 않는다.
            current.repository()?;
            let with_lend = format!(
                "{}{CODEX_LENT}",
                prior_id(&attempt.id).ok_or(HandOverError::OtherAttempt)?
            );
            if current.find(&with_lend).is_some() {
                return Err(HandOverError::OtherAttempt);
            }
            let materials = self
                .dots
                .materials(&current.work, current.chunk(), &with_lend, None, false)
                .map_err(HandOverError::Context)?;
            attempt.granted_projects = materials.granted_projects();
            if !materials.is_empty() {
                attempt.findings = materials.given(&with_lend);
                attempt.id = with_lend;
                current.chunk_mut().attempt_id = Some(attempt.id.clone());
            }
            changed.push(attempt.clone());
            let task = current.task(&materials)?;
            let change = WorkChange {
                attempts: &changed,
                said: said.as_ref(),
                ..WorkChange::default()
            };
            match super::cycle::admission::save(self.ledger, &mut current.work, change) {
                Err(AkraWorkStoreError::Stale) => continue,
                saved => saved?,
            }
            return self.send_task(&current, &attempt, &task, &materials);
        }
        Err(AkraWorkStoreError::Stale.into())
    }

    fn look_at_kernel(
        &self,
        work_id: &str,
        chunk_id: &str,
        sends_at: Option<i64>,
    ) -> Result<HandOver, HandOverError> {
        let current = self.current(work_id, chunk_id)?;
        let handed = current.handed()?.ok_or(HandOverError::OtherAttempt)?;
        if handed.state == AttemptState::Failed {
            return self.failed(handed);
        }
        // kernel 은 PR 을 열 때의 커밋만 안다. 이은 뒤에는 물을 것이 없다.
        if handed.linked.is_some() {
            return Ok(HandOver::Going(Box::new(handed.clone())));
        }
        if handed.state == AttemptState::Deferred {
            return if sends_at.is_some() {
                self.send(&current, handed)
            } else {
                Ok(HandOver::Going(Box::new(handed.clone())))
            };
        }
        let seen = self
            .kernel
            .look(current.repository()?, &handed.id)
            .map_err(HandOverError::Kernel)?;
        match seen {
            // 앞의 요청이 아직 가는 중일 수 있다. 실패로 닫지 않는다.
            KernelWork::NotKnown if sends_at.is_some() => {
                self.send_again(work_id, chunk_id, &handed.id)
            }
            KernelWork::NotKnown => Ok(HandOver::Unknown {
                detail: "the kernel does not know the attempt".into(),
            }),
            KernelWork::Waiting | KernelWork::Running => {
                self.record(work_id, chunk_id, handed, Seen::Accepted)
            }
            KernelWork::Failed(HandedWorkFailure::ProjectLocked) => match sends_at {
                Some(now) => self.start_codex(work_id, chunk_id, Why::Withdrawn(&handed.id), now),
                None => Ok(HandOver::Going(Box::new(handed.clone()))),
            },
            KernelWork::Pull(pull)
                if current.attempts.iter().any(|prior| {
                    prior.id != handed.id
                        && prior.linked.as_ref().is_some_and(|known| {
                            known.pull.repository_id == pull.repository_id
                                && known.pull.number == pull.number
                        })
                }) =>
            {
                // The exact attempt is known to the kernel, but an older
                // attempt already owns this PR. Do not link it twice or resend.
                self.record(work_id, chunk_id, handed, Seen::Accepted)
            }
            KernelWork::Pull(pull) => self.record(work_id, chunk_id, handed, Seen::Pull(&pull)),
            KernelWork::Failed(failure) => {
                let kind = match failure {
                    HandedWorkFailure::StartupFailed => ModelFailureKind::NotSent,
                    HandedWorkFailure::RunInterrupted => ModelFailureKind::Unknown,
                    _ => ModelFailureKind::Failed,
                };
                let reason = match failure {
                    HandedWorkFailure::StartupFailed => EndReason::Unavailable,
                    HandedWorkFailure::RunInterrupted => EndReason::Interrupted,
                    HandedWorkFailure::NoPullRequest => EndReason::ResultInvalid,
                    HandedWorkFailure::StartCommitUnavailable
                    | HandedWorkFailure::BaseBranchChanged
                    | HandedWorkFailure::ProjectLocked
                    | HandedWorkFailure::DeliveryBlocked
                    | HandedWorkFailure::TaskClosed => EndReason::NeedsHuman,
                    _ => EndReason::Unknown,
                };
                let line = Seen::Failed(
                    failure_line(failure),
                    ModelFailure {
                        stage: Role::Build,
                        kind,
                        reason,
                    },
                );
                self.record(work_id, chunk_id, handed, line)
            }
        }
    }

    fn send(&self, current: &Current, attempt: &Attempt) -> Result<HandOver, HandOverError> {
        if !attempt.id.ends_with(CODEX_LENT) {
            // 맡긴 것을 모르는 사이에 잠갔을 수 있다. 보내기 앞의 `verify` 가 본다.
            let materials = self
                .dots
                .unlent(&current.work, current.chunk(), true)
                .map_err(HandOverError::Context)?;
            let task = current.task(&materials)?;
            return self.send_task(current, attempt, &task, &materials);
        }
        let materials = self
            .dots
            .materials(&current.work, current.chunk(), &attempt.id, None, true)
            .map_err(HandOverError::Context)?;
        if materials.is_empty() {
            return Err(HandOverError::Context(BorrowError::Unavailable));
        }
        let task = current.task(&materials)?;
        // 다시 보낼 때 받은 허락과 준 프로젝트도 보내기 전에 적는다. 앞에 보낸 것이 갔을 수 있으므로 적은 것은 지우지 않는다. 옛
        // 장부의 시도는 앞의 허락을 모르므로 모르는 채로 둔다.
        let (mut current, before, mut attempt) = (current.clone(), attempt, attempt.clone());
        if let Some(known) = &mut attempt.granted_projects {
            let mut granted = materials.granted_projects().unwrap_or_default();
            granted.retain(|project| !known.contains(project));
            known.append(&mut granted);
        }
        let mut given = materials.given(&attempt.id);
        given.retain(|it| !attempt.findings.contains(it));
        attempt.findings.append(&mut given);
        if attempt != *before {
            let change = WorkChange {
                attempts: std::slice::from_ref(&attempt),
                ..WorkChange::default()
            };
            self.ledger.save(&mut current.work, change)?;
        }
        self.send_task(&current, &attempt, &task, &materials)
    }

    fn send_task(
        &self,
        current: &Current,
        attempt: &Attempt,
        task: &str,
        materials: &Materials,
    ) -> Result<HandOver, HandOverError> {
        let chunk = current.chunk();
        self.check_codex_on()?;
        self.dots
            .verify_project(&current.work)
            .map_err(HandOverError::Kernel)?;
        // Reserving an attempt and dispatching it are separate operations.
        // A stop, changed decision or a new owner can land between them.
        let mut latest = self.current(&current.work.id, &chunk.id)?;
        if latest.work.version != current.work.version
            || latest.handed()? != Some(attempt)
            || latest.chunk() != chunk
        {
            return Err(AkraWorkStoreError::Stale.into());
        }
        if self.cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(HandOverError::WorkEnded);
        }
        materials
            .verify(self.dots)
            .map_err(HandOverError::Context)?;
        // V3에서 Sending은 확정 미전송이다. kernel에 건네기 전에 시도 id와 함께
        // Thrown을 적는다. 그 사이 중단되면 판이 바뀌어 전송하지 않는다.
        if current.work.project_id.is_some()
            && matches!(
                attempt.state,
                AttemptState::Sending | AttemptState::Deferred
            )
        {
            let mut sent = attempt.clone();
            sent.state = AttemptState::Thrown;
            let change = WorkChange {
                attempts: &[sent],
                ..Default::default()
            };
            super::cycle::admission::save(self.ledger, &mut latest.work, change)?;
        }
        let outcome = self.kernel.hand_over(AkraWorkHandOver {
            attempt_id: &attempt.id,
            cancel: self.cancel,
            repository: current.repository()?,
            title: &chunk.title,
            task,
            start_commit_sha: current.start_commit(),
            seen_projects: &materials.seen,
            granted_projects: &materials.granted,
        });
        match outcome {
            HandOverOutcome::Accepted => {
                self.record(&current.work.id, &chunk.id, attempt, Seen::Accepted)
            }
            HandOverOutcome::Refused { reason, message } => {
                // 영수증에는 code 만 둔다. kernel 의 글에 비밀로 보이는 것이 있으면 장부가 거절한다.
                tracing::warn!(%reason, detail = %message, attempt = %attempt.id, "the kernel refused the work");
                let line = format!("Codex 에게 맡기지 못했습니다 ({reason})");
                let saved = self.record(
                    &current.work.id,
                    &chunk.id,
                    attempt,
                    Seen::Failed(
                        &line,
                        ModelFailure {
                            stage: Role::Build,
                            kind: ModelFailureKind::NotSent,
                            reason: EndReason::Rejected,
                        },
                    ),
                );
                if current.work.project_id.is_some()
                    && matches!(saved, Err(HandOverError::WorkEnded))
                {
                    self.release_refused(attempt)?;
                }
                saved
            }
            HandOverOutcome::Unknown { detail } => {
                self.record(&current.work.id, &chunk.id, attempt, Seen::Unknown)?;
                Ok(HandOver::Unknown { detail })
            }
        }
    }

    /// 중단을 먼저 적고 뒤늦게 거절을 받았다. 새 일이나 다른 실행의 자리를 놓지 않는다.
    fn release_refused(&self, sent: &Attempt) -> Result<(), HandOverError> {
        use crate::domain::akra_work::share::{Execution, stop_change};
        for _ in 0..SAVE_TRIES {
            let Some(mut work) = self.ledger.work(&sent.work_id)? else {
                return Ok(());
            };
            if work.stage != WorkStage::Stopped {
                return Ok(());
            }
            let attempts = self.ledger.attempts(Some(&sent.work_id))?;
            let Some(closed) = attempts
                .iter()
                .find(|a| a.id == sent.id)
                .and_then(|a| stop_change(a, Execution::NotSent))
            else {
                return Ok(());
            };
            let change = WorkChange {
                attempts: &[closed],
                ..Default::default()
            };
            match self.ledger.save(&mut work, change) {
                Err(AkraWorkStoreError::Stale) => continue,
                saved => return Ok(saved?),
            }
        }
        Err(AkraWorkStoreError::Stale.into())
    }

    /// 본 것을 적는다. 그 사이에 조각이 다른 시도로 갔으면 적지 않는다.
    fn record(
        &self,
        work_id: &str,
        chunk_id: &str,
        attempt: &Attempt,
        seen: Seen<'_>,
    ) -> Result<HandOver, HandOverError> {
        for _ in 0..SAVE_TRIES {
            let mut current = self.current(work_id, chunk_id)?;
            let mut attempt = current
                .handed()?
                .filter(|handed| handed.id == attempt.id)
                .cloned()
                .ok_or(HandOverError::OtherAttempt)?;
            if attempt.state == AttemptState::Failed {
                return self.failed(&attempt);
            }
            let mut receipt = None;
            match seen {
                Seen::Accepted
                    if attempt.state == AttemptState::Sending
                        || attempt.model_failure.is_some() =>
                {
                    attempt.state = AttemptState::Thrown;
                    attempt.model_failure = None;
                }
                Seen::Accepted => return Ok(HandOver::Going(Box::new(attempt))),
                // 묻는 사이에 이었으면 늦은 답이다. 그 뒤에 적은 새 커밋을 덮거나 시도를 닫지 않는다.
                Seen::Pull(_) | Seen::Failed(..) | Seen::Unknown if attempt.linked.is_some() => {
                    return Ok(HandOver::Going(Box::new(attempt)));
                }
                Seen::Pull(pull) => {
                    attempt.model_failure = None;
                    attempt.state = AttemptState::Looking;
                    attempt.linked = Some(LinkedPull {
                        pull: pull.clone(),
                        linked_by: LinkedBy::Delivery,
                    });
                    current.chunk_mut().pull = Some(pull.clone());
                    // PR 은 새로 볼 것이다. 기다리는 동안 쓴 마감을 되돌려 바로 보게 한다.
                    if let Some(state) = &mut attempt.observation {
                        state.deadlines_seen = 0;
                        state.unread_looks = 0;
                    }
                }
                Seen::Unknown => {
                    let failure = ModelFailure {
                        stage: Role::Build,
                        kind: ModelFailureKind::Unknown,
                        reason: EndReason::Unknown,
                    };
                    if attempt.model_failure == Some(failure) {
                        return Ok(HandOver::Going(Box::new(attempt)));
                    }
                    attempt.model_failure = Some(failure);
                }
                Seen::Failed(line, failure) => {
                    attempt.model_failure = Some(failure);
                    attempt.state = AttemptState::Failed;
                    receipt = Some(Receipt {
                        attempt_id: attempt.id.clone(),
                        result: ReceiptResult::Failed,
                        line: line.to_owned(),
                        refs: Vec::new(),
                        touches: vec![chunk_id.to_owned()],
                        target: None,
                        revision: attempt.revision,
                    });
                }
            }
            let change = WorkChange {
                attempts: std::slice::from_ref(&attempt),
                receipt: receipt.as_ref(),
                said: None,
            };
            match self.ledger.save(&mut current.work, change) {
                Err(AkraWorkStoreError::Stale) => continue,
                saved => saved?,
            }
            return Ok(receipt.map_or(HandOver::Going(Box::new(attempt)), HandOver::Failed));
        }
        Err(AkraWorkStoreError::Stale.into())
    }

    fn failed(&self, attempt: &Attempt) -> Result<HandOver, HandOverError> {
        self.ledger
            .receipts(&attempt.work_id)?
            .into_iter()
            .rev()
            .find(|receipt| receipt.attempt_id == attempt.id)
            .map(HandOver::Failed)
            .ok_or(HandOverError::Missing("receipt"))
    }

    /// 넘긴 dot 에게 그만해도 된다고 한 번 말한다. 거절되면 다음 호출이 다시 해 본다. Codex 의 일은 이것을 기다리지 않는다.
    fn stop_dot(&self, work_id: &str, chunk_id: &str) {
        let attempts = self.ledger.attempts(Some(work_id)).unwrap_or_default();
        let moved = attempts.iter().filter(|attempt| {
            attempt.chunk_id.as_deref() == Some(chunk_id)
                && attempt.state == AttemptState::Moved
                && attempt.throw.as_ref().is_some_and(|throw| {
                    throw
                        .messages
                        .iter()
                        .all(|message| message.kind != MessageKind::Stop)
                })
        });
        for attempt in moved {
            if let Err(error) = self.dots.follow_up(work_id, &attempt.id, FollowUp::Stop) {
                tracing::warn!(%error, attempt = %attempt.id, "the dot is not told to stop yet");
            }
        }
    }

    fn check_codex_on(&self) -> Result<(), HandOverError> {
        if self.settings.load().allows(Engine::Codex, None) {
            Ok(())
        } else {
            Err(HandOverError::CodexOff)
        }
    }

    /// 일을 먼저 읽는다. 그 뒤의 다른 쓰기는 저장할 때 판이 달라 드러난다.
    fn current(&self, work_id: &str, chunk_id: &str) -> Result<Current, HandOverError> {
        let work = self
            .ledger
            .work(work_id)?
            .ok_or(HandOverError::Missing("work"))?;
        let attempts = self.ledger.attempts(Some(work_id))?;
        let chunk = work
            .chunks
            .iter()
            .position(|chunk| chunk.id == chunk_id)
            .ok_or(HandOverError::Missing("chunk"))?;
        if matches!(work.stage, WorkStage::Done | WorkStage::Stopped)
            || matches!(
                work.chunks[chunk].state,
                ChunkState::Merged | ChunkState::Dropped
            )
        {
            return Err(HandOverError::WorkEnded);
        }
        Ok(Current {
            work,
            chunk,
            attempts,
        })
    }
}

impl Current {
    fn chunk(&self) -> &Chunk {
        &self.work.chunks[self.chunk]
    }

    fn chunk_mut(&mut self) -> &mut Chunk {
        &mut self.work.chunks[self.chunk]
    }

    fn repository(&self) -> Result<&WorkRepository, HandOverError> {
        let repository = self.work.repository.as_ref();
        repository.ok_or(HandOverError::Missing("repository"))
    }

    fn find(&self, attempt_id: &str) -> Option<&Attempt> {
        self.attempts
            .iter()
            .find(|attempt| attempt.id == attempt_id)
    }

    /// 조각의 지금 시도이다.
    fn attempt(&self) -> Result<Option<&Attempt>, HandOverError> {
        let Some(id) = &self.chunk().attempt_id else {
            return Ok(None);
        };
        let attempt = self.find(id).ok_or(HandOverError::Missing("attempt"))?;
        Ok(Some(attempt))
    }

    /// 조각의 지금 시도가 Codex 의 것이면 그것이다. 열려 있거나 실패로 닫혔다.
    fn handed(&self) -> Result<Option<&Attempt>, HandOverError> {
        let Some(attempt) = self.attempt()?.filter(|it| it.engine == Engine::Codex) else {
            return Ok(None);
        };
        match attempt.state {
            AttemptState::Failed => Ok(Some(attempt)),
            AttemptState::Moved | AttemptState::Dropped => Err(HandOverError::OtherAttempt),
            _ if attempt.revision != self.chunk().revision => Err(HandOverError::OtherAttempt),
            _ => Ok(Some(attempt)),
        }
    }

    /// `reviewed` 를 고치는 시도가 이미 있으면 그것이다. 없으면 `reviewed` 는 고치게 할 수 있는 지금 시도이고, 이은 PR 이
    /// 아직 `pull` 이다.
    fn fixing(&self, reviewed: &str, pull: &PullRef) -> Result<Option<&Attempt>, HandOverError> {
        let handed = self.handed()?.ok_or(HandOverError::OtherAttempt)?;
        let by_codex = |it: &Attempt| it.engine == Engine::Codex;
        if prior_id(&handed.id) == Some(reviewed) && self.find(reviewed).is_some_and(by_codex) {
            return Ok(Some(handed));
        }
        let linked = handed.linked.as_ref().map(|linked| &linked.pull);
        if handed.id == reviewed && !handed.state.is_closed() && linked == Some(pull) {
            return Ok(None);
        }
        Err(HandOverError::OtherAttempt)
    }

    /// 새 Codex 시도와, 함께 적을 시도들이다. 조각과 예산도 고친다. 앞의 시도는 `start` 이면 dot 의 것, 고치기이면
    /// `fixing` 이 확인한 것이다.
    fn reserve(&mut self, now: i64) -> Result<(Attempt, Vec<Attempt>), HandOverError> {
        let previous = self.attempt()?.cloned();
        let id = match &previous {
            Some(attempt) => format!("{}{CODEX}", attempt.id),
            // 결정이 바뀌면 같은 조각이 새 버전으로 다시 온다. 앞의 버전의 시도와 다른 id 이어야 한다.
            None => format!("{}/{}{CODEX}", self.chunk().id, self.chunk().revision),
        };
        let mut changed = Vec::new();
        if let Some(mut previous) = previous {
            if !previous.state.is_closed() {
                previous.state = AttemptState::Moved;
                changed.push(previous);
            } else if previous.state != AttemptState::Failed || !unsent(&previous) {
                return Err(HandOverError::OtherAttempt);
            }
        }
        // 조각이 가리키지 않는 앞의 시도를 덮지 않는다.
        if self.find(&id).is_some() {
            return Err(HandOverError::OtherAttempt);
        }
        if !self.work.budget.reserve_send(now) {
            return Err(HandOverError::BudgetSpent);
        }
        let work_id = self.work.id.clone();
        let chunk = self.chunk_mut();
        chunk.state = ChunkState::Building;
        chunk.attempt_id = Some(id.clone());
        chunk.pull = None;
        let attempt = Attempt {
            id,
            work_id,
            chunk_id: Some(chunk.id.clone()),
            role: Role::Build,
            engine: Engine::Codex,
            // kernel 이 slot 의 설정으로 고른다.
            model: None,
            revision: chunk.revision,
            started_at: now,
            state: AttemptState::Sending,
            throw: None,
            candidates: Vec::new(),
            linked: None,
            observation: None,
            findings: Vec::new(),
            granted_projects: None,
            model_failure: None,
        };
        Ok((attempt, changed))
    }

    /// 앞의 시도에 이은 PR 의 끝이다. 시작하기 전에 거둔 시도에는 PR 이 없으므로 그 앞의 것을 본다. 후보는 남의 코드일 수 있으므로
    /// 쓰지 않는다. 닫힌 시도의 이은 PR 은 바뀌지 않으므로 다시 보내도 같다.
    fn start_commit(&self) -> Option<&str> {
        let id = self.chunk().attempt_id.as_deref()?;
        let before = Some(prior_id(id).unwrap_or(id));
        let mut before = std::iter::successors(before, |id| prior_id(id));
        let linked = before.find_map(|id| self.find(id)?.linked.as_ref())?;
        Some(&linked.pull.head_sha)
    }

    /// 빌린 결정의 본문은 보내기 전에 적은 자료에서만 읽는다.
    fn task(&self, materials: &Materials) -> Result<String, HandOverError> {
        let chunk = self.chunk();
        if protected_text(&chunk.title, &self.work.decisions) {
            return Err(HandOverError::LockedTitle);
        }
        let mut task = chunk.task.trim().to_owned();
        for (index, id) in chunk.keeps.iter().enumerate() {
            let decision = self.work.decisions.iter().find(|it| it.id == *id);
            let decision = decision.ok_or(HandOverError::Undecided)?;
            let answer = decision.answer.as_ref().ok_or(HandOverError::Undecided)?;
            if index == 0 {
                task.push_str("\n\n지킬 결정:");
            }
            if let Some(line) = materials
                .decision(decision)
                .map_err(HandOverError::Context)?
            {
                task.push_str(&format!("\n- {line}"));
                continue;
            }
            task.push_str(&format!("\n- {}: {answer}", decision.ask));
            if decision.locked {
                task.push_str(
                    " (잠긴 결정: 지키되 코드 주석, 커밋, PR, 마지막 답에 옮겨 적지 않는다)",
                );
            }
        }
        if self.start_commit().is_some() {
            task.push_str(
                "\n\n앞의 시도가 만든 코드에서 시작한다. 할 일과 결정에 맞는지 먼저 보고, 모자라거나 틀린 것을 고쳐 끝낸다.",
            );
            if let Some(note) = &chunk.note {
                task.push_str(&format!(" 앞에서 걸린 것: {note}"));
            }
        }
        if materials.enabled() && protected_text(&task, &self.work.decisions) {
            return Err(HandOverError::Context(BorrowError::LockedText));
        }
        task.push_str(&materials.data());
        Ok(task)
    }
}

fn unsent(attempt: &Attempt) -> bool {
    let throw = attempt.throw.as_ref();
    throw.is_none_or(|throw| throw.messages.iter().all(|message| message.sent.is_none()))
}

fn failure_line(failure: HandedWorkFailure) -> &'static str {
    use HandedWorkFailure as Failure;
    match failure {
        Failure::StartCommitUnavailable => {
            "Codex 가 시작하지 못했습니다: 이어서 만들 커밋을 쓸 수 없습니다"
        }
        Failure::BaseBranchChanged => {
            "Codex 가 시작하지 못했습니다: 저장소의 통합 브랜치가 바뀌었습니다"
        }
        // 다시 준비하므로 영수증으로 남지 않는다.
        Failure::ProjectLocked => "할 일의 글이 나온 프로젝트가 잠겨 Codex 가 시작하지 않았습니다",
        Failure::StartupFailed => "Codex 가 시작하지 못했습니다",
        Failure::RunFailed => "Codex 의 실행이 실패했습니다",
        Failure::RunInterrupted => "Codex 를 돌리던 Akra 가 멈췄습니다",
        Failure::DeliveryBlocked => "Codex 의 결과를 PR 로 올리지 못했습니다",
        Failure::NoPullRequest => "Codex 가 PR 없이 끝났습니다",
        Failure::TaskClosed => "사람이 이 작업을 닫았습니다",
    }
}
