//! Plan 65 B5. Run one already reserved read-only attempt. The caller owns
//! scheduling and retries. A successful call exposes only the ledger receipt.
mod answer;
pub mod cycle;
pub mod dot_throw;
pub mod hand_over;
pub mod host;
pub mod listen;
pub mod look;
mod output_schema;
mod past;
pub mod plan;
mod prompt;
pub mod review;
mod technical;
mod unclean;

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::application::port::inbound::project_context_port::{
    ContextRecipient, FindRequest, FindResponse, LendRequest, ProjectContextError,
    ProjectContextPort,
};
use crate::application::port::outbound::akra_work_bot_port::{AkraWorkBotPort, AkraWorkBotRequest};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, EngineSettingsPort, WorkChange,
};
use crate::domain::akra_work::attempt::{Attempt, AttemptState, Finding, PullRef, Receipt, Role};
use crate::domain::akra_work::engine::{Engine, ModelChoice};
use crate::domain::akra_work::{Work, WorkStage};
use crate::domain::project_context::{
    PieceKind, PieceStatus, Project, ReadPiece,
    rules::{MAX_CONTEXT_CHARS, MAX_PIECES, is_project, project_at},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;

use dot_throw::{as_given, corrected, reference};
use unclean::{Locks, Projects, Unclean, shown_by};

pub enum SpecialistInput<'a> {
    /// `unread` 는 탐색이 골랐지만 줄 수 없는 파일이다. `returned` 는 쪼개기나 검토가 이 기획을 돌려보낸 까닭이다.
    Plan {
        facts: &'a [Finding],
        unread: &'a [String],
        returned: &'a [String],
    },
    /// 같은 기획 호출에서 빌린 결정의 물음도 빠짐없이 대조한다.
    PlanWithContext {
        facts: &'a [Finding],
        unread: &'a [String],
        returned: &'a [String],
        past: &'a PastContext<'a>,
    },
    /// `paths` 는 읽어도 되는 파일이다. 물음에 답할 파일을 고른다. 내용은 코드가 읽는다.
    Explore {
        paths: &'a [String],
    },
    Split {
        code: &'a str,
        returned: &'a [String],
    },
    ReviewPlan,
    ReviewPull {
        pull: &'a PullRef,
        body: &'a str,
        diff: &'a str,
    },
    ReviewIntegrated {
        sha: &'a str,
        diff: &'a str,
    },
    Read {
        dot_text: &'a str,
    },
    /// `said` 는 조각을 맡은 dot 이 방에 한 말이다. 답을 기다리는 물음이 있는지 읽는다.
    DotAsks {
        said: &'a [String],
    },
}

impl SpecialistInput<'_> {
    fn role(&self) -> Role {
        match self {
            Self::Plan { .. } | Self::PlanWithContext { .. } => Role::Plan,
            Self::Explore { .. } => Role::Explore,
            Self::Split { .. } => Role::Split,
            Self::ReviewPlan | Self::ReviewPull { .. } | Self::ReviewIntegrated { .. } => {
                Role::Review
            }
            Self::Read { .. } | Self::DotAsks { .. } => Role::Read,
        }
    }
}

pub struct SpecialistRequest<'a> {
    pub settings: &'a dyn EngineSettingsPort,
    pub work_id: &'a str,
    pub attempt_id: &'a str,
    pub input: SpecialistInput<'a>,
    /// Current model/list pairs supplied by the caller, never by the assistant.
    pub models: &'a [ModelChoice],
}

pub type ProjectCheck<'a> = dyn Fn(&Work) -> Result<()> + Send + Sync + 'a;

pub struct SpecialistService<'a> {
    pub dots: Option<&'a dot_throw::DotThrowService>,
    /// 장부에 프로젝트를 정한 일은 검증 없이는 읽거나 보내지 않는다.
    pub check_project: Option<&'a ProjectCheck<'a>>,
    pub ledger: &'a dyn AkraWorkStorePort,
    pub bot: &'a dyn AkraWorkBotPort,
}

#[derive(Debug)]
pub(super) struct DispatchDeferred(anyhow::Error);
impl std::fmt::Display for DispatchDeferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}
impl std::error::Error for DispatchDeferred {}

impl SpecialistService<'_> {
    // Only use this before any transport invocation. Deferred retains the prepaid
    // attempt but releases admission; a fresh claim can safely reuse its id.
    fn defer_uncalled(&self, work: &mut Work, claimed: &Attempt, reserved: &Attempt) -> Result<()> {
        let mut pending = reserved.clone();
        pending.state = AttemptState::Deferred;
        for _ in 0..8 {
            match self.ledger.save(
                work,
                WorkChange {
                    attempts: std::slice::from_ref(&pending),
                    ..Default::default()
                },
            ) {
                Ok(()) => return Ok(()),
                Err(AkraWorkStoreError::Stale) => {
                    *work = self
                        .ledger
                        .work(&work.id)?
                        .ok_or(AkraWorkStoreError::Stale)?;
                    if matches!(work.stage, WorkStage::Stopped | WorkStage::Done)
                        || !self.ledger.attempts(Some(&work.id))?.contains(claimed)
                        || self
                            .ledger
                            .receipts(&work.id)?
                            .iter()
                            .any(|r| r.attempt_id == claimed.id)
                    {
                        return Err(AkraWorkStoreError::Stale.into());
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(AkraWorkStoreError::Stale.into())
    }

    fn record_model_failure(
        &self,
        attempt: &Attempt,
        model: Option<ModelChoice>,
        failure: crate::domain::akra_work::attempt::ModelFailure,
    ) -> Result<()> {
        let mut failed = attempt.clone();
        failed.model = model;
        failed.model_failure = Some(failure);
        // Only a live unchanged claim may record this metadata. Re-read the
        // work rather than persisting a copy partially changed by output parsing.
        for _ in 0..8 {
            let mut work = self
                .ledger
                .work(&attempt.work_id)?
                .ok_or(AkraWorkStoreError::Stale)?;
            if matches!(work.stage, WorkStage::Stopped | WorkStage::Done)
                || !self
                    .ledger
                    .attempts(Some(&attempt.work_id))?
                    .contains(attempt)
            {
                return Ok(());
            }
            match self.ledger.save(
                &mut work,
                WorkChange {
                    attempts: std::slice::from_ref(&failed),
                    ..Default::default()
                },
            ) {
                Ok(()) => return Ok(()),
                Err(AkraWorkStoreError::Stale) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(AkraWorkStoreError::Stale.into())
    }

    fn verify_project(&self, work: &Work) -> Result<()> {
        if work.project_id.is_some() {
            self.check_project
                .context("akra_project_resolver_missing")?(work)?;
        }
        Ok(())
    }

    /// Claim Sending -> Thrown before dispatch. If the turn or final save
    /// fails, this attempt stays claimed across restarts. The host must use
    /// a fresh budgeted attempt for any retry, never replay this id.
    pub fn run(
        &self,
        request: SpecialistRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
    ) -> Result<Receipt> {
        let (seen, context) = cycle::seen()?;
        let (unclean, context) = (Unclean::default(), context.as_deref());
        self.run_without(request, &unclean, &seen, context, cancellation, timeout)
    }

    /// `unclean` 의 봇이 쓴 글은 요청에 넣지 않는다. `seen` 은 넣은 글을 쓴 봇이 본, 준비할 때 열려 있던 프로젝트이다.
    fn run_without(
        &self,
        request: SpecialistRequest<'_>,
        unclean: &Unclean,
        seen: &Projects,
        context: Option<&dyn ProjectContextPort>,
        cancellation: &AtomicBool,
        timeout: Duration,
    ) -> Result<Receipt> {
        let SpecialistRequest {
            settings,
            work_id,
            attempt_id,
            input,
            models,
        } = request;
        let mut work = self.ledger.work(work_id)?.context("akra_work_missing")?;
        let mut attempt = self
            .ledger
            .attempts(Some(work_id))?
            .into_iter()
            .find(|a| a.id == attempt_id)
            .context("akra_attempt_missing")?;
        ensure!(
            attempt.work_id == work.id
                && work.id == work_id
                && !matches!(work.stage, WorkStage::Stopped | WorkStage::Done)
                && attempt.state == AttemptState::Sending
                && attempt.engine == Engine::Codex
                && attempt.role == input.role()
                && !self
                    .ledger
                    .receipts(work_id)?
                    .iter()
                    .any(|r| r.attempt_id == attempt_id),
            "akra_attempt_not_pending"
        );
        if let SpecialistInput::PlanWithContext { past, .. } = &input {
            past.revalidate()?;
        }
        let prompt = prompt::prepare(&unclean.shown(&work), &attempt, &input, models)?;
        let schema = answer::schema(&input);

        // 원격 확인에 실패하면 아직 부르지 않은 같은 예약(Sending)으로 이어 간다.
        // 확인하는 사이에 멈추거나 판이 바뀌었으면 바로 뒤의 조건부 저장이 거절한다.
        self.verify_project(&work)?;
        // Routing questions and local-only borrowed context stay with the orchestrator.
        let local_only = !seen.is_empty()
            || matches!(
                input,
                SpecialistInput::PlanWithContext { .. } | SpecialistInput::DotAsks { .. }
            )
            || attempt_id.ends_with("/independent");
        let delegation = self.dots.filter(|_| !local_only).and_then(|dots| {
            dots.specialist_request(&work, &attempt, &prompt.instructions, &prompt.data, &schema)
                .filter(|job| {
                    let extra = job.parts.len() - 1;
                    extra <= work.budget.sends_left as usize
                        && (extra as u128) * (dot_throw::MIN_GAP_MS as u128) < timeout.as_millis()
                })
                .map(|job| (dots, job))
        });
        // Research uses the planning turn that resolves open questions from explored files.
        let stage = match &input {
            SpecialistInput::Plan { facts, unread, .. }
            | SpecialistInput::PlanWithContext { facts, unread, .. }
                if (!facts.is_empty() || !unread.is_empty())
                    && work.decisions.iter().any(|d| {
                        d.answer.is_none() && d.by == crate::domain::akra_work::DecidedBy::Research
                    }) =>
            {
                Role::Research
            }
            _ => attempt.role,
        };
        let reserved = attempt.clone();
        if let Some((_, job)) = &delegation {
            for _ in 1..job.parts.len() {
                ensure!(work.budget.reserve_send(job.at), "akra_budget_spent");
            }
            attempt.engine = Engine::Dot;
            attempt.model = None;
        }
        if delegation.is_none() && self.bot.tracks_dispatch() {
            // A crash after the claim may have sent the turn, even without a
            // saved result. Do not convert an abandoned claim into a fresh call.
            attempt.model_failure = Some(crate::domain::akra_work::attempt::ModelFailure {
                stage,
                kind: crate::domain::akra_work::attempt::ModelFailureKind::Unknown,
                reason: crate::domain::delegation::EndReason::Unknown,
            });
        }
        attempt.state = AttemptState::Thrown;
        cycle::admission::save(
            self.ledger,
            &mut work,
            WorkChange {
                attempts: std::slice::from_ref(&attempt),
                ..WorkChange::default()
            },
        )?;
        if let SpecialistInput::PlanWithContext { past, .. } = &input
            && let Err(error) = past.revalidate()
        {
            self.defer_uncalled(&mut work, &attempt, &reserved)?;
            cycle::admission::released(self.ledger)?;
            return Err(DispatchDeferred(error).into());
        }
        // 준비하고 적는 사이에 잠갔을 수 있다. 부르지 않았으므로 되돌려 둔다: 부르는 쪽이 지금 보일 수 있는 것으로 다시 준비한다.
        if Locks::new(context).hides(seen) {
            // Restore the reserved engine too, so the host can prepare it again.
            attempt.engine = Engine::Codex;
            attempt.state = AttemptState::Sending;
            attempt.model_failure = None;
            let change = WorkChange {
                attempts: std::slice::from_ref(&attempt),
                ..WorkChange::default()
            };
            self.ledger.save(&mut work, change)?;
            anyhow::bail!("akra_project_locked");
        }
        let mut dispatched_model = None;
        let output = if let Some((dots, job)) = delegation {
            let valid = || {
                self.verify_project(&work)?;
                ensure!(!Locks::new(context).hides(seen), "akra_project_locked");
                if let SpecialistInput::PlanWithContext { past, .. } = &input {
                    past.revalidate()?;
                }
                Ok(())
            };
            let raw =
                dots.run_specialist(job, &work, &mut attempt, cancellation, timeout, &valid)?;
            valid()?;
            raw
        } else {
            let current = settings.try_load().and_then(|current| {
                ensure!(
                    current.allows(Engine::Codex, None)
                        && !cancellation.load(std::sync::atomic::Ordering::Acquire),
                    "akra_codex_disabled"
                );
                Ok(current)
            });
            let current = match current {
                Ok(current) => current,
                Err(error) => {
                    self.defer_uncalled(&mut work, &attempt, &reserved)?;
                    cycle::admission::released(self.ledger)?;
                    return Err(DispatchDeferred(error).into());
                }
            };
            let model = if stage == Role::Plan {
                current.plan.as_ref()
            } else {
                current.stages.get(&stage)
            };
            dispatched_model = model.cloned();
            let raw = self.bot.read(
                AkraWorkBotRequest {
                    instructions: &prompt.instructions,
                    data: &prompt.data,
                    output_schema: schema.clone(),
                    model,
                },
                cancellation,
                timeout,
            );
            match raw {
                Ok(raw) => raw,
                Err(error) => {
                    if let Some(failure) =
                        error.downcast_ref::<crate::domain::akra_work::attempt::ModelFailure>()
                    {
                        self.record_model_failure(
                            &attempt,
                            dispatched_model.clone(),
                            crate::domain::akra_work::attempt::ModelFailure { stage, ..*failure },
                        )?;
                    }
                    return Err(error);
                }
            }
        };
        // Only retry the local transaction. Never issue a second turn or apply
        // the same artifact twice to a partially mutated copy of the work.
        let owner = |work: &crate::domain::akra_work::Work| {
            work.chunks
                .iter()
                .find(|c| Some(&c.id) == attempt.chunk_id.as_ref())
                .and_then(|c| c.attempt_id.clone())
        };
        let original_owner = owner(&work);
        for retry in 0..8 {
            if retry > 0 {
                work = self
                    .ledger
                    .work(work_id)?
                    .ok_or(AkraWorkStoreError::Stale)?;
                // A pull review follows its chunk revision, not unrelated
                // decisions. Other specialists follow the plan revision.
                if matches!(work.stage, WorkStage::Stopped | WorkStage::Done)
                    || work.id != work_id
                    || owner(&work) != original_owner
                    || !self.ledger.attempts(Some(work_id))?.contains(&attempt)
                    || self
                        .ledger
                        .receipts(work_id)?
                        .iter()
                        .any(|r| r.attempt_id == attempt_id)
                    || !prompt::prepare(&unclean.shown(&work), &attempt, &input, models)
                        .is_ok_and(|current| attempt.role != Role::Review || current == prompt)
                {
                    return Err(AkraWorkStoreError::Stale.into());
                }
            }
            if let SpecialistInput::PlanWithContext { past, .. } = &input {
                past.revalidate()?;
            }
            let mut completed = attempt.clone();
            completed.model = dispatched_model.clone();
            completed.model_failure = None;
            let receipt =
                match answer::record(&mut work, &mut completed, &input, models, &schema, &output) {
                    Ok(receipt) => receipt,
                    Err(error) => {
                        if attempt.engine == Engine::Codex && self.bot.tracks_dispatch() {
                            self.record_model_failure(
                                &attempt,
                                dispatched_model.clone(),
                                crate::domain::akra_work::attempt::ModelFailure {
                                    stage,
                                    kind:
                                        crate::domain::akra_work::attempt::ModelFailureKind::Failed,
                                    reason: crate::domain::delegation::EndReason::ResultInvalid,
                                },
                            )?;
                        }
                        return Err(error);
                    }
                };
            // The host still owns the verdict on the builder.
            completed.state = AttemptState::Passed;
            match self.ledger.save(
                &mut work,
                WorkChange {
                    attempts: &[completed],
                    receipt: Some(&receipt),
                    said: None,
                },
            ) {
                Ok(()) => return Ok(receipt),
                Err(AkraWorkStoreError::Stale) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(AkraWorkStoreError::Stale.into())
    }
}

pub mod give_back;

/// 보낼 때의 원문이다. 조각의 수정으로 이미 보낸 답을 다시 만들지 않는다.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PastAnswer {
    #[serde(serialize_with = "given")]
    pub piece: ReadPiece,
    pub project: String,
}

fn given<S: serde::Serializer>(piece: &ReadPiece, to: S) -> Result<S::Ok, S::Error> {
    as_given(piece).serialize(to)
}

#[derive(Clone, Serialize)]
pub struct PastQuestion {
    pub number: usize,
    pub ask: String,
    pub answers: Vec<PastAnswer>,
    /// 기획에 쓰는 권한으로 확인한 이 물음의 답이 모두 입력에 있는가.
    #[serde(rename = "allAnswersShown")]
    pub all_answers_shown: bool,
}

/// 봇의 출력을 적기 전에도 세대와 잠금을 확인한다. 잊거나 끈 뒤 돌아온 답은 버린다.
pub struct PastContext<'a> {
    port: &'a dyn ProjectContextPort,
    ledger: &'a dyn AkraWorkStorePort,
    projects: Vec<Project>,
    pub questions: Vec<PastQuestion>,
    pub complete: bool,
    /// 자리가 모자라 주지 않은 물음의 수이다.
    pub left_out: usize,
}

/// 찾은 것과 그때의 프로젝트이다. 지금 프로젝트가 잠겼으면 `current` 가 없다.
struct Looked {
    projects: Vec<Project>,
    current: Option<String>,
    found: FindResponse,
}

impl<'a> PastContext<'a> {
    fn prepare(
        port: Option<&'a dyn ProjectContextPort>,
        ledger: &'a dyn AkraWorkStorePort,
        work: &Work,
        attempt: &Attempt,
    ) -> Result<Option<Self>> {
        let Some(port) = port else { return Ok(None) };
        let Looked {
            projects,
            current,
            found,
        } = match Self::look(port, work, attempt) {
            Ok(Some(looked)) => looked,
            Ok(None) => return Ok(None),
            // 아직 빌린 것이 없다. 덤을 읽지 못했다고 기획까지 멈추지 않는다.
            Err(error) if error.is::<ProjectContextError>() => {
                tracing::warn!(%error, attempt = %attempt.id, "planning without the past decisions");
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        Self::borrow(port, ledger, work, attempt, projects, current, found)
    }

    fn look(
        port: &dyn ProjectContextPort,
        work: &Work,
        attempt: &Attempt,
    ) -> Result<Option<Looked>> {
        if !port.status()?.enabled {
            return Ok(None);
        }
        // Sending 에 이미 빌림이 있으면 저장과 claim 사이에 끊긴 것이다. 같은 id에 다른 자료를 섞지 않는다.
        ensure!(
            port.lends(std::slice::from_ref(&attempt.id))?
                .lends
                .is_empty(),
            "akra_past_preclaim_snapshot"
        );
        let listed = port.list()?;
        let projects: Vec<_> = listed
            .projects
            .iter()
            .map(|it| it.project.clone())
            .collect();
        // WorkRepository.id는 GitHub id이고 프로젝트의 repository_id는 로컬 incarnation이다.
        // 같은 workspace에 정확히 하나만 대응할 때만 현재 프로젝트의 로컬 사용을 허용한다.
        let repository = work.repository.as_ref();
        let current = repository
            .and_then(|it| project_at(&projects, &[&it.workspace.0]))
            // 잠긴 프로젝트의 결정은 그 프로젝트의 기획에도 주지 않는다.
            .filter(|project| !project.locked)
            .map(|project| project.id.clone());
        let request = FindRequest {
            query: work.goal.clone(),
            terms: work
                .decisions
                .iter()
                .map(|decision| decision.ask.clone())
                .collect(),
            current_project: current.clone(),
            granted_projects: Vec::new(),
        };
        let mut found = port.find(request.clone())?;
        past::check_file_questions(port, &listed, &projects, work, request, &mut found);
        Ok(Some(Looked {
            projects,
            current,
            found,
        }))
    }

    fn borrow(
        port: &'a dyn ProjectContextPort,
        ledger: &'a dyn AkraWorkStorePort,
        work: &Work,
        attempt: &Attempt,
        projects: Vec<Project>,
        current: Option<String>,
        found: FindResponse,
    ) -> Result<Option<Self>> {
        let mut offered = found.pieces;
        offered.sort_by_key(|piece| Some(&piece.project_id) != current.as_ref());
        let mut questions: Vec<PastQuestion> = Vec::new();
        for piece in offered {
            let Some(project) = projects
                .iter()
                .find(|project| project.id == piece.project_id)
            else {
                continue;
            };
            // M7 이 걸러 준 결과만 쓴다. 가짜 port 의 잘못된 목록도 잠금을 우회하지 못한다.
            if project.locked || corrected(work, &reference(&piece)) {
                continue;
            }
            if piece.kind != PieceKind::Decision || piece.status != PieceStatus::Current {
                continue;
            }
            let Some(ask) = piece.ask.as_ref().filter(|ask| !ask.trim().is_empty()) else {
                continue;
            };
            if piece.text.trim().is_empty() || piece.source_ref.trim().is_empty() {
                continue;
            }
            if questions
                .iter()
                .flat_map(|question| &question.answers)
                .any(|answer| {
                    answer.piece.project_id == piece.project_id
                        && answer.piece.piece_id == piece.piece_id
                })
            {
                continue;
            }
            let key = question_key(ask);
            let number = questions
                .iter()
                .position(|question| question_key(&question.ask) == key);
            let number = number.unwrap_or(questions.len());
            if number == questions.len() {
                questions.push(PastQuestion {
                    number,
                    ask: ask.clone(),
                    answers: Vec::new(),
                    // false가 true보다 길다. 상한 검사 뒤 참으로 바꿔도 넘치지 않는다.
                    all_answers_shown: false,
                });
            }
            questions[number].answers.push(PastAnswer {
                piece,
                project: project.name.clone(),
            });
        }
        // 같은 물음의 다른 답은 통째로 고른다. 상한 때문에 한 답만 남겨 충돌이 사라지면 안 된다.
        let asked = questions.len();
        let mut selected = Vec::new();
        let mut count = 0;
        for mut question in questions {
            question.number = selected.len();
            let size = question.answers.len();
            let mut candidate = selected.clone();
            candidate.push(question);
            if count + size <= MAX_PIECES
                && serde_json::to_string(&candidate)?.chars().count() <= MAX_CONTEXT_CHARS
            {
                selected = candidate;
                count += size;
            }
        }
        if selected.is_empty() {
            return Ok(None);
        }
        let pieces = selected
            .iter()
            .flat_map(|question| &question.answers)
            .map(|answer| reference(&answer.piece))
            .collect();
        let lent = port
            .lend(LendRequest {
                work_id: work.id.clone(),
                attempt_id: attempt.id.clone(),
                current_project: current,
                recipient: ContextRecipient::Local,
                pieces,
                granted_projects: Vec::new(),
            })?
            .lends;
        for answer in selected
            .iter_mut()
            .flat_map(|question| &mut question.answers)
        {
            let saved = lent
                .iter()
                .find(|lend| {
                    lend.work_id == work.id
                        && lend.attempt_id == attempt.id
                        && lend.piece.project_id == answer.piece.project_id
                        && lend.piece.piece_id == answer.piece.piece_id
                })
                .context("akra_past_not_lent")?;
            let mut snapshot = saved.piece.clone();
            // 가짜 port 는 출처를 다시 검사하지 않는다. 다른 필드는 모두 그때 찾은 것과 같아야 한다.
            snapshot.status = answer.piece.status;
            ensure!(snapshot == answer.piece, "akra_past_changed");
            answer.piece = saved.piece.clone();
        }
        let projects = projects
            .into_iter()
            .filter(|project| {
                selected
                    .iter()
                    .flat_map(|question| &question.answers)
                    .flat_map(|answer| shown_by(&answer.piece.project_id, &answer.piece.piece_id))
                    .any(|seen| is_project(&seen, &project.id))
            })
            .collect();
        let left_out = asked - selected.len();
        let mut past = Self {
            port,
            ledger,
            projects,
            questions: selected,
            complete: found.omitted == 0 && left_out == 0,
            left_out,
        };
        let shown = past.check_answers()?;
        for (question, complete) in past.questions.iter_mut().zip(shown) {
            question.all_answers_shown = complete;
        }
        Ok(Some(past))
    }

    pub(super) fn revalidate(&self) -> Result<()> {
        let shown = self.check_answers()?;
        for (question, complete) in self.questions.iter().zip(shown) {
            // 빌린 뒤에 다른 답이 생겼으면 그 사이에 내린 판단을 쓰지 않는다.
            ensure!(!question.all_answers_shown || complete, "akra_past_changed");
        }
        Ok(())
    }

    fn check_answers(&self) -> Result<Vec<bool>> {
        ensure!(self.port.status()?.enabled, "akra_past_changed");
        let listed = self.port.list()?;
        for before in &self.projects {
            ensure!(
                listed.projects.iter().any(|after| after.project == *before),
                "akra_past_changed"
            );
        }
        let projects: Vec<_> = listed.projects.iter().map(|p| p.project.clone()).collect();
        let allowed = crate::domain::project_context::rules::may_lend(&projects, None, &[]);
        let names = listed.locked_names(None, &[]);
        for answer in self.questions.iter().flat_map(|question| &question.answers) {
            let piece = &answer.piece;
            ensure!(
                allowed.shows(&piece.project_id, &piece.piece_id),
                "akra_past_changed"
            );
            ensure!(
                listed.pieces.iter().any(|listed| {
                    if listed.piece.id != piece.piece_id {
                        return false;
                    }
                    let mut current = ReadPiece::from(&listed.piece);
                    names.hide(&mut current);
                    current.project_id == piece.project_id
                        && listed.piece.covered_by.is_none()
                        && listed.status == PieceStatus::Current
                        && current.ask == piece.ask
                        && current.text == piece.text
                        && current.source_ref == piece.source_ref
                        && current.source_version == piece.source_version
                        && current.seen_at == piece.seen_at
                        && current.said_at == piece.said_at
                        && current.source_kind == piece.source_kind
                        && current.kind == piece.kind
                }),
                "akra_past_changed"
            );
        }
        Ok(past::all_answers_shown(
            &self.questions,
            self.ledger,
            &listed,
            &allowed,
            &names,
        ))
    }
}

/// 띄어쓰기·대소문자·끝 물음표만 다른 물음은 하나이다. 의미가 다른 것을 추측으로 합치지 않는다.
fn question_key(ask: &str) -> String {
    ask.trim()
        .trim_end_matches(['?', '？'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
