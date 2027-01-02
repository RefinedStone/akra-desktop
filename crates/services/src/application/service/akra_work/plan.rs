//! 기획과 쪼개기의 순환이다 (plan 65 §4.2, #4451): 장부를 읽고 다음 하나만 한다. 기획 봇이 정할 것과 한 장을 적고, 코드에서
//! 알 수 있는 것은 탐색이 찾아 기획으로 돌아가고, 사람만 정할 것은 묻는다. 모두 정하면 조각으로 나누고, 조각이 많으면 검토한
//! 뒤에 `Doing` 으로 옮긴다. 거기부터는 `CycleService` 가 한다. 모두 읽기만 한다: 던지거나 합치지 않는다.
mod paths;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::application::port::inbound::project_context_port::ProjectContextPort;
use anyhow::{Context, Result};

use super::cycle::{Now, SPENT, Step, WHOLE, put_question, read, save};
use super::listen::retire;
use super::unclean::{Locks, Unclean, clear_sheet, fresh, is_fresh, keep_answers, written};
use super::{PastContext, SpecialistInput, SpecialistRequest, SpecialistService};
use crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStorePort, EngineSettingsPort, WorkChange,
};
use crate::domain::akra_work::attempt::{
    Attempt, AttemptState, Finding, Receipt, ReceiptResult, ReceiptTarget, Role,
};
use crate::domain::akra_work::engine::{Engine, ModelChoice};
use crate::domain::akra_work::next::{Next, Progress, next};
use crate::domain::akra_work::{
    Chunk, ChunkState, DecidedBy, Decision, Said, Speaker, Work, WorkStage,
};

const TIMEOUT: Duration = Duration::from_secs(10 * 60);
const TITLE_MAX_CHARS: usize = 80;
/// 사람이 한 번 시킨 기획이 코드를 찾아 보는 수이다. 봇은 못 찾은 것을 말만 바꾸어 끝없이 다시 묻기도 한다.
const MAX_EXPLORES: usize = 3;
const NOTHING_LEFT: &str =
    "결정이 바뀌어 만들 것이 남지 않았습니다. 그만둘지, 다른 것을 만들지 말씀해 주세요.";
const TWICE: &str =
    "기획을 두 번 해 보았지만 하지 못해 멈췄습니다. 다시 할지, 바꿀 것이 있는지 말씀해 주세요.";

pub struct PlanService<'a> {
    pub specialist: SpecialistService<'a>,
    pub settings: &'a dyn EngineSettingsPort,
    pub code: &'a dyn AkraWorkCodePort,
    /// 조각을 이어서 만드는 순환이 켜져 있다. 아니면 나눈 것을 적고 시작하지 않았다고 말한다.
    pub building: bool,
    pub now: &'a (dyn Fn() -> i64 + Send + Sync),
}

impl PlanService<'_> {
    /// 일마다 한 곳에서만 부른다: 답이 없는 `Thrown` 시도는 부르던 것이 꺼진 것으로 본다. 몇 번 불러도, 중간에 꺼져도 같은
    /// 시도를 두 번 부르지 않는다.
    pub fn step(&self, work_id: &str, cancel: &AtomicBool) -> Result<Step> {
        self.step_with_context(work_id, cancel, None)
    }

    /// M1 의 빈 자리는 예전 요청의 bytes 를 바꾸지 않는다. 허락과 빌림은 M7 에 맡긴다.
    pub fn step_with_context(
        &self,
        work_id: &str,
        cancel: &AtomicBool,
        context: Option<&dyn ProjectContextPort>,
    ) -> Result<Step> {
        let now = read(self.ledger(), work_id)?;
        // 읽지 못한 설정으로 부르지 않는다. 꺼진 것과 다르므로 다시 부르게 알린다.
        let codex_on = self.settings.try_load()?.allows(Engine::Codex, None);
        if now.work.stage != WorkStage::Deciding || !codex_on || cancelled(cancel) {
            return Ok(Step::Idle);
        }
        let Some(last) = now.attempts.iter().rev().find(|it| plans(work_id, it)) else {
            // 여러 프로젝트에서는 듣기가 자리와 예산을 쓰지 않고 일만 적는다.
            // 조각이 없던 이전 판의 일은 사람이 다시 말할 때 시작한다.
            if now.work.project_id.is_some() && super::cycle::admission::active() {
                return self.reserve(&now, None, Role::Plan);
            }
            return Ok(Step::Idle);
        };
        match last.state {
            AttemptState::Deferred => {
                if (self.now)() >= now.work.budget.until {
                    return self.ask(&now, Some(SPENT.into()));
                }
                // 같은 시도에 이미 횟수를 썼다. 다시 자리를 얻기 전에는 코드도 읽지 않는다.
                // A borrowed snapshot is immutable under its old attempt id.
                // Transfer the prepaid turn (not a failed-model retry) to a fresh
                // id if preparation had already persisted a lend before dispatch.
                if let Some(context) = context
                    && !context
                        .lends(std::slice::from_ref(&last.id))?
                        .lends
                        .is_empty()
                {
                    let next = reserved(
                        &now.work,
                        &now,
                        last.role,
                        last.model.clone(),
                        last.started_at,
                    );
                    return self.save(
                        &mut now.work.clone(),
                        &[closed(last, AttemptState::Dropped), next],
                    );
                }
                let mut pending = last.clone();
                pending.state = AttemptState::Sending;
                self.save(&mut now.work.clone(), &[pending])
            }
            AttemptState::Sending => self.call(&now, last, cancel, context),
            AttemptState::Passed if last.role == Role::Explore => {
                self.reserve(&now, None, Role::Plan)
            }
            AttemptState::Passed => self.follow(&now, last, context),
            // 끄거나 말이 바뀌어 버린 것이다. 실패로 세지 않는다. 나눈 뒤에 결정이 바뀌었으면 검토하기 전에 다시 나눈다.
            AttemptState::Dropped if outdated_review(&now.work, last) => {
                self.reserve(&now, None, Role::Split)
            }
            AttemptState::Dropped => self.reserve(&now, None, last.role),
            // 이미 물었다.
            AttemptState::Failed | AttemptState::Moved => Ok(Step::Idle),
            _ => self.fail(&now, last),
        }
    }

    /// 예산을 센 시도 하나를 부른다. 답은 `SpecialistService` 가 영수증과 함께 적는다.
    fn call(
        &self,
        now: &Now,
        attempt: &Attempt,
        cancel: &AtomicBool,
        context: Option<&dyn ProjectContextPort>,
    ) -> Result<Step> {
        let mut work = now.work.clone();
        // 예약한 뒤에 꺼졌다가 마감이 지나 켜질 수 있다. 횟수는 예약할 때 이미 셌으므로 시각만 본다.
        if (self.now)() >= work.budget.until {
            put_question(&mut work, WHOLE, Some(SPENT.into()));
            return self.save(&mut work, &[closed(attempt, AttemptState::Dropped)]);
        }
        if outdated_review(&work, attempt) {
            return self.close(&work, attempt, AttemptState::Dropped);
        }
        // 채운 뒤에 잠글 수 있어 부를 때마다 본다. 읽지 못하면 부르지 않고 나중에 다시 본다.
        let unclean = Locks::new(context).unclean(&work, &now.attempts)?;
        if unclean.saw(&attempt.id) {
            return self.start_over(now, attempt, &unclean);
        }
        if let Some(attempt) = unclean.receives(&work, attempt) {
            return self.save(&mut work, &[attempt]);
        }
        // 아직 부르지 않았으므로 그 사이에 바뀐 문장과 결정을 그대로 받는다.
        if attempt.revision != work.revision {
            let mut attempt = attempt.clone();
            attempt.revision = work.revision;
            return self.save(&mut work, &[attempt]);
        }
        let (facts, unread, paths, code);
        let past;
        let returned = now.returned(&work.id, &unclean);
        let input = match attempt.role {
            Role::Explore => {
                let repository = work.repository.as_ref();
                self.specialist.verify_project(&work)?;
                let offered = self
                    .code
                    .paths(repository.context("akra_repository_missing")?)?;
                paths = paths::shortlist(&work, offered);
                SpecialistInput::Explore { paths: &paths }
            }
            Role::Split => {
                code = serde_json::to_string(&self.facts(now)?)?;
                SpecialistInput::Split {
                    code: &code,
                    returned: &returned,
                }
            }
            Role::Review => SpecialistInput::ReviewPlan,
            _ => {
                facts = self.facts(now)?;
                unread = now.unread(&facts);
                past = match PastContext::prepare(context, self.specialist.ledger, &work, attempt) {
                    Ok(past) => past,
                    Err(error) => {
                        tracing::warn!(%error, attempt = %attempt.id, "the plan context snapshot cannot be reused");
                        return self.fail(now, attempt);
                    }
                };
                if let Some(past) = past.as_ref() {
                    SpecialistInput::PlanWithContext {
                        facts: &facts,
                        unread: &unread,
                        returned: &returned,
                        past,
                    }
                } else {
                    SpecialistInput::Plan {
                        facts: &facts,
                        unread: &unread,
                        returned: &returned,
                    }
                }
            }
        };
        let contextual = matches!(&input, SpecialistInput::PlanWithContext { .. });
        let request = SpecialistRequest {
            settings: self.settings,
            work_id: &work.id,
            attempt_id: &attempt.id,
            input,
            models: &[],
        };
        let seen = unclean.shows().cloned().collect();
        let Err(error) = self
            .specialist
            .run_without(request, &unclean, &seen, context, cancel, TIMEOUT)
        else {
            return Ok(Step::Moved);
        };
        if error.is::<super::DispatchDeferred>() {
            return Err(error);
        }
        let latest = read(self.ledger(), &work.id)?;
        let stored = latest.attempts.iter().find(|it| it.id == attempt.id);
        let stored = stored.context("akra_attempt_missing")?;
        match stored.state {
            AttemptState::Sending if latest.work.version == work.version && contextual => {
                self.fail(&latest, stored)
            }
            AttemptState::Sending if latest.work.version == work.version => Err(error),
            AttemptState::Thrown
                if cancelled(cancel)
                    && !stored.model_failure.is_some_and(|failure| {
                        failure.kind == crate::domain::akra_work::attempt::ModelFailureKind::Unknown
                    }) =>
            {
                self.close(&latest.work, stored, AttemptState::Dropped)
            }
            _ => {
                tracing::warn!(error = %format!("{error:#}"), attempt = %attempt.id, "the akra plan bot left no answer");
                Ok(Step::Moved)
            }
        }
    }

    /// 탐색이 고른 파일의 지금 내용이다. 장부에는 경로만 있다. 나중에 고른 것이 먼저이다.
    fn facts(&self, now: &Now) -> Result<Vec<Finding>> {
        let mut paths: Vec<String> = Vec::new();
        for explored in now.attempts.iter().rev().filter(|it| explored(it)) {
            for found in written(explored) {
                if !paths.contains(&found.source) {
                    paths.push(found.source.clone());
                }
            }
        }
        let Some(repository) = now.work.repository.as_ref().filter(|_| !paths.is_empty()) else {
            return Ok(Vec::new());
        };
        self.specialist.verify_project(&now.work)?;
        let files = self.code.read(repository, &paths)?.into_iter();
        let facts = files.map(|file| Finding {
            id: file.path.clone(),
            text: file.text,
            source: file.path,
        });
        Ok(facts.collect())
    }

    /// 봇 하나가 끝났다. 사람을 기다리는 물음이 있어도 조사할 것이 있으면 이어서 조사한다. 정할 것이 남아 있으면 나누지 않는다.
    fn follow(
        &self,
        now: &Now,
        last: &Attempt,
        context: Option<&dyn ProjectContextPort>,
    ) -> Result<Step> {
        let round = now.round(&now.work.id).into_iter();
        let explores = round.filter(|(it, _)| explored(it)).count();
        let looked = |decision: &Decision| {
            let mut explored = now.attempts.iter().filter(|it| explored(it));
            now.work.repository.is_none()
                || explores >= MAX_EXPLORES
                || explored.any(|it| it.revision >= decision.revision)
        };
        let mut open = now.work.decisions.iter().filter(|it| researching(it));
        if open.clone().any(looked) {
            // 찾아 보고도 답하지 못한 것은 사람에게 묻는다. 같은 것을 다시 찾지 않는다.
            let mut work = now.work.clone();
            let unknown = work.decisions.iter_mut().enumerate();
            for (position, decision) in unknown.filter(|(_, it)| researching(it) && looked(it)) {
                // A code lookup is a constraint for the builder, not a factual answer.
                // Do not invent evidence or write a user answer into project memory.
                let topic = decision.research_ask.as_ref().unwrap_or(&decision.ask);
                if work.repository.is_some()
                    && !decision.locked
                    && decision.borrowed.is_none()
                    && super::technical::lookup(topic)
                    && (topic == &decision.ask || !decision.ask.contains(['?', '？']))
                {
                    decision.answer = Some(super::listen::DELEGATED.into());
                    decision.check =
                        Some("구현 전에 저장소에서 확인하고 관련 테스트로 검증한다.".into());
                    decision.revision = work.revision;
                    continue;
                }
                decision.by = DecidedBy::Person;
                let asked = super::answer::plan::unresolved_question(decision, position);
                work.questions.push(asked);
            }
            return self.save(&mut work, &[]);
        }
        if open.next().is_some() {
            return self.reserve(now, None, Role::Explore);
        }
        let mut open = now.work.decisions.iter().filter(|it| it.answer.is_none());
        if open.clone().next().is_some() {
            // 가려진 물음에는 사람이 답할 수 없다. 그 글 없이 다시 기획해 여쭙는다. 잠금을 읽지 못하면 기다린다.
            let unclean = Locks::new(context).unclean(&now.work, &now.attempts);
            return if unclean.is_ok_and(|it| open.any(|open| it.hides(&open.id))) {
                self.reserve(now, None, Role::Plan)
            } else {
                self.ask(now, None)
            };
        }
        let receipt = now.receipt(&last.id).context("akra_receipt_missing")?;
        match (last.role, receipt.result) {
            (Role::Plan, ReceiptResult::Small) => self.build_small(now, last),
            (Role::Plan, _) => self.reserve(now, None, Role::Split),
            _ => self.divided(now, last, receipt),
        }
    }

    /// 나눈 것이나 그 검토의 다음이다. 순서는 `next` 의 표가 정한다.
    fn divided(&self, now: &Now, last: &Attempt, receipt: &Receipt) -> Result<Step> {
        let sent_back = |result: ReceiptResult| {
            let round = now.round(&now.work.id).into_iter();
            round
                .filter(|(_, receipt)| receipt.result == result)
                .count()
        };
        let progress = Progress {
            now: (self.now)(),
            target: receipt.target.as_ref(),
            plan_fixes: u32::from(sent_back(ReceiptResult::Fix) > 1),
            ..Progress::default()
        };
        let left = |chunk: &Chunk| !matches!(chunk.state, ChunkState::Merged | ChunkState::Dropped);
        let current = receipt.target
            == Some(ReceiptTarget::Plan {
                revision: now.work.revision,
            });
        if current && receipt.result == ReceiptResult::Ready && !now.work.chunks.iter().any(left) {
            // 바뀐 결정에 더 만들 것이 없다. 합친 것이 있으면 순환이 처음부터 다시 본다.
            let mut chunks = now.work.chunks.iter();
            return if chunks.any(|chunk| chunk.state == ChunkState::Merged) {
                self.start(now.work.clone())
            } else {
                self.ask(now, Some(NOTHING_LEFT.into()))
            };
        }
        match next(&now.work, last, Some(receipt), &progress) {
            Next::Build(_) | Next::Wait => self.start(now.work.clone()),
            Next::Review(ReceiptTarget::Plan { .. }) => self.reserve(now, None, Role::Review),
            // 같은 곳에서 거듭 돌지 않는다.
            Next::Call(Role::Plan) if sent_back(ReceiptResult::Gap) < 2 => {
                let mut work = now.work.clone();
                // 검토가 돌려보낸 조각이다. 다시 나눌 때 남겨 두지 않는다.
                let waiting = work.chunks.iter_mut();
                for chunk in waiting.filter(|it| it.state == ChunkState::Waiting) {
                    chunk.state = ChunkState::Dropped;
                    chunk.note = Some("다시 나눴습니다.".into());
                }
                self.reserve_in(work, now, None, Role::Plan)
            }
            // 나눈 뒤에 결정이 바뀌었다. 합친 조각이 지키던 것이면 되돌리는 조각이 더해진다.
            Next::Ignore => self.reserve(now, None, Role::Split),
            _ if !now.work.budget.can_send(progress.now) => self.ask(now, Some(SPENT.into())),
            _ => {
                let why = now.returned(&now.work.id, &Unclean::default()).join("; ");
                let why = format!(
                    "일을 조각으로 나누지 못해 멈췄습니다: {why}. 어떻게 할지 말씀해 주세요."
                );
                self.ask(now, Some(why))
            }
        }
    }

    /// 정할 것이 없는 일은 나누지 않고 조각 하나로 만든다. 이미 합친 것이 있으면 남은 것을 나누는 봇이 본다.
    fn build_small(&self, now: &Now, plan: &Attempt) -> Result<Step> {
        let mut work = now.work.clone();
        let started =
            |chunk: &Chunk| !matches!(chunk.state, ChunkState::Waiting | ChunkState::Dropped);
        if work.chunks.iter().any(started) {
            return self.reserve(now, None, Role::Split);
        }
        let title = work.goal.lines().next().unwrap_or_default();
        work.chunks.push(Chunk {
            id: super::answer::split::new_chunk_id(&plan.id, 0),
            title: title.chars().take(TITLE_MAX_CHARS).collect(),
            task: work.goal.clone(),
            needs: Vec::new(),
            keeps: Vec::new(),
            // 나누지 않은 일이므로 모른다.
            expected_lines: 0,
            model: None,
            revision: work.revision,
            state: ChunkState::Waiting,
            note: None,
            attempt_id: None,
            pull: None,
        });
        self.start(work)
    }

    /// 조각이 정해졌다. 순환이 꺼져 있으면 시작했다고 말하지 않는다.
    fn start(&self, mut work: Work) -> Result<Step> {
        work.stage = WorkStage::Doing;
        put_question(&mut work, WHOLE, None);
        let waiting = work.chunks.iter();
        let count = waiting
            .filter(|chunk| chunk.state == ChunkState::Waiting)
            .count();
        let said = self.said(
            &work,
            format!(
                "만들 것을 조각 {count}개로 나눠 적었습니다. 만들기는 꺼져 있어 시작하지 않았습니다."
            ),
        );
        let change = WorkChange {
            said: (!self.building && count > 0).then_some(&said),
            ..WorkChange::default()
        };
        save(self.ledger(), &mut work, change)?;
        Ok(Step::Moved)
    }

    /// 잠기거나 잊은 프로젝트의 답을 본 봇의 글로는 이어 갈 수 없다. 그 답을 보기 전에 정한 것과, 이미 만들고 있거나 합친 조각이
    /// 지키는 것만 남기고 다시 기획한다. 부르지 않은 시도의 횟수를 새 시도가 쓴다.
    fn start_over(&self, now: &Now, attempt: &Attempt, unclean: &Unclean) -> Result<Step> {
        let mut work = now.work.clone();
        let revision = work.revision.checked_add(1);
        work.revision = revision.context("akra_revision_overflow")?;
        let waiting = |chunk: &Chunk| chunk.state == ChunkState::Waiting;
        let mut attempts = retire(&mut work, waiting, "다시 기획합니다.", self.ledger())?;
        // 새로 나눌 조각이 지켜야 하는데 그 글을 보일 수 없으면 새 기획이 정한다.
        let owed = super::answer::split::owed(&work);
        let (gone, left): (Vec<_>, Vec<_>) = std::mem::take(&mut work.decisions)
            .into_iter()
            .partition(|it| owed.contains(&it.id) && unclean.hides(&it.id));
        work.decisions = left;
        let lost = |id: &String| gone.iter().any(|it| it.id == *id);
        work.questions
            .retain(|it| !it.decision_id.as_ref().is_some_and(lost));
        for chunk in &mut work.chunks {
            chunk.keeps.retain(|it| !lost(it));
        }
        put_question(&mut work, WHOLE, None);
        work.check = None;
        clear_sheet(&mut work);
        let by_person = gone.iter().filter(|it| it.by == DecidedBy::Person);
        let answers: Vec<_> = by_person.filter_map(|it| it.answer.clone()).collect();
        let again = match answers.len() {
            0 => String::new(),
            count => format!(" 정하신 것 {count}개도 필요하면 다시 여쭙습니다."),
        };
        keep_answers(&mut work, answers);
        attempts.push(closed(attempt, AttemptState::Dropped));
        let model = self.settings.load().plan;
        let next = reserved(&work, now, Role::Plan, model, (self.now)());
        attempts.push(fresh(next, now.attempts.len(), unclean));
        let said = self.said(
            &work,
            format!("맥락에서 본 프로젝트가 잠겼거나 지워졌습니다. 그 답을 보고 쓴 계획은 버리고 다시 기획합니다.{again}"),
        );
        let change = WorkChange {
            attempts: &attempts,
            said: Some(&said),
            ..WorkChange::default()
        };
        save(self.ledger(), &mut work, change)?;
        Ok(Step::Moved)
    }

    fn said(&self, work: &Work, text: String) -> Said {
        Said {
            read_pieces: Vec::new(),
            project_candidates: Vec::new(),
            project_id: None,
            question_number: None,
            number: 0,
            who: Speaker::Akra,
            text,
            at: (self.now)(),
            work_id: Some(work.id.clone()),
            workspace: work.repository.as_ref().map(|it| it.workspace.0.clone()),
            answers: Vec::new(),
        }
    }

    /// 물을 것을 한 번 적거나, 까닭이 없어진 물음을 지운다. 그대로면 기다린다.
    fn ask(&self, now: &Now, text: Option<String>) -> Result<Step> {
        let mut work = now.work.clone();
        if put_question(&mut work, WHOLE, text) {
            self.save(&mut work, &[])
        } else {
            Ok(Step::Idle)
        }
    }

    /// 부르고 답을 적지 못했다: 모양이 틀렸거나, 끊겼거나, 그 사이에 말이 바뀌었다.
    fn fail(&self, now: &Now, attempt: &Attempt) -> Result<Step> {
        let retried = now.attempts.iter().any(|it| {
            it.state == AttemptState::Failed
                && it.role == attempt.role
                && it.revision == attempt.revision
        });
        let reviewed = ReceiptTarget::Plan {
            revision: attempt.revision,
        };
        let progress = Progress {
            now: (self.now)(),
            retried,
            target: (attempt.role == Role::Review).then_some(&reviewed),
            ..Progress::default()
        };
        let uncertain = attempt.model_failure.is_some_and(|failure| {
            failure.kind == crate::domain::akra_work::attempt::ModelFailureKind::Unknown
        });
        let action = if uncertain {
            Next::AskPerson
        } else {
            next(&now.work, attempt, None, &progress)
        };
        match action {
            Next::Ignore => self.close(&now.work, attempt, AttemptState::Dropped),
            Next::RetryFresh(role) => self.reserve(now, Some(attempt), role),
            _ => {
                let mut work = now.work.clone();
                // 예산이 끝나 새로 부르지 못한 것은 버린다. 사람이 이어서 하기를 고르면 새 시도로 다시 부른다.
                let (why, state) = if uncertain {
                    (
                        "기존 모델 시도의 결과를 확인하지 못했습니다. 확인되기 전에는 같은 시도를 다시 실행하지 않습니다.",
                        AttemptState::Failed,
                    )
                } else if work.budget.can_send(progress.now) {
                    (TWICE, AttemptState::Failed)
                } else {
                    (SPENT, AttemptState::Dropped)
                };
                put_question(&mut work, WHOLE, Some(why.into()));
                self.save(&mut work, &[closed(attempt, state)])
            }
        }
    }

    /// 예산을 세고 새 시도를 적는다. 부르는 것은 다음 `step` 이다. 실패한 시도는 같은 쓰기에서 닫는다.
    fn reserve(&self, now: &Now, failed: Option<&Attempt>, role: Role) -> Result<Step> {
        self.reserve_in(now.work.clone(), now, failed, role)
    }

    /// `work` 는 함께 적을 `now` 의 일이다.
    fn reserve_in(
        &self,
        mut work: Work,
        now: &Now,
        failed: Option<&Attempt>,
        role: Role,
    ) -> Result<Step> {
        let at = (self.now)();
        if !work.budget.reserve_send(at) {
            return self.ask(now, Some(SPENT.into()));
        }
        put_question(&mut work, WHOLE, None);
        let mut attempts: Vec<Attempt> = failed
            .map(|it| closed(it, AttemptState::Failed))
            .into_iter()
            .collect();
        let model = matches!(role, Role::Plan | Role::Explore)
            .then(|| self.settings.load().plan)
            .flatten();
        let mut next = reserved(&work, now, role, model, at);
        if work.project_id.is_some()
            && role == Role::Plan
            && !now.attempts.iter().any(|a| plans(&work.id, a))
        {
            let view = self
                .ledger()
                .many()
                .context("akra_many_projects_not_connected")?
                .snapshot(u64::MAX)?;
            let part = view
                .parts
                .iter()
                .find(|p| {
                    p.work_id.as_ref() == Some(&work.id)
                        && p.project == work.project_id
                        && p.id.work_id(p.version) == work.id
                        && p.state == crate::domain::akra_work::speech::PartState::Assigned
                })
                .context("akra_assigned_part_missing")?;
            next.id = part.id.plan_id(part.version);
        }
        attempts.push(next);
        self.save(&mut work, &attempts)
    }

    fn close(&self, work: &Work, attempt: &Attempt, state: AttemptState) -> Result<Step> {
        self.save(&mut work.clone(), &[closed(attempt, state)])
    }

    /// 그 사이에 다른 쓰기가 있었으면 적지 않는다. 어느 쪽이든 다시 불러 처음부터 정한다.
    fn save(&self, work: &mut Work, attempts: &[Attempt]) -> Result<Step> {
        let change = WorkChange {
            attempts,
            ..WorkChange::default()
        };
        save(self.ledger(), work, change)?;
        Ok(Step::Moved)
    }

    fn ledger(&self) -> &dyn AkraWorkStorePort {
        self.specialist.ledger
    }
}

/// 예산을 센 새 시도이다. 부르는 것은 `PlanService::step` 이다.
pub(super) fn reserved(
    work: &Work,
    now: &Now,
    role: Role,
    model: Option<ModelChoice>,
    at: i64,
) -> Attempt {
    Attempt {
        id: format!("{}{}", own(&work.id), now.attempts.len()),
        work_id: work.id.clone(),
        chunk_id: None,
        role,
        engine: Engine::Codex,
        model,
        revision: work.revision,
        started_at: at,
        state: AttemptState::Sending,
        throw: None,
        candidates: Vec::new(),
        granted_projects: None,
        model_failure: None,
        linked: None,
        findings: Vec::new(),
        observation: None,
    }
}

impl Now {
    /// 사람이 마지막으로 시킨 기획부터 답한 것이다. 새것이 먼저이다.
    fn round(&self, work_id: &str) -> Vec<(&Attempt, &Receipt)> {
        let mut round = Vec::new();
        for attempt in self.attempts.iter().rev().filter(|it| plans(work_id, it)) {
            if let Some(receipt) = self.receipt(&attempt.id) {
                round.push((attempt, receipt));
            }
            if !attempt.id.starts_with(&own(work_id)) {
                break;
            }
        }
        round
    }

    /// 마지막 탐색이 골랐지만 읽지 못한 파일이다.
    fn unread(&self, facts: &[Finding]) -> Vec<String> {
        let last = self.attempts.iter().rev().find(|it| explored(it));
        let picked = last.into_iter().flat_map(written);
        picked
            .map(|it| it.source.clone())
            .filter(|path| facts.iter().all(|fact| fact.source != *path))
            .collect()
    }

    /// 맡은 봇의 물음이다. 그 뒤에 기획이나 쪼개기가 한 번 답하면 없다: 그다음의 까닭은 그 답에 있다.
    fn asked(&self) -> Option<&Receipt> {
        let attempts = self.attempts.iter().rev();
        let mut since = attempts
            .take_while(|it| !is_fresh(it))
            .take_while(|it| it.chunk_id.is_some() || it.state != AttemptState::Passed)
            .filter_map(|it| self.receipt(&it.id));
        since.find(|receipt| receipt.result == ReceiptResult::Asked)
    }

    /// 마지막으로 나눈 것을 돌려보낸 까닭이다. 다시 나눈 뒤에는 없다.
    fn returned(&self, work_id: &str, unclean: &Unclean) -> Vec<String> {
        if let Some(asked) = self.asked() {
            if unclean.saw(&asked.attempt_id) {
                return vec!["맡은 봇이 물었다. 그 글은 보일 수 없다.".into()];
            }
            return vec![format!("맡은 봇이 물었다: {}", asked.line)];
        }
        for (attempt, receipt) in self.round(work_id) {
            match (attempt.role, receipt.result) {
                (Role::Split, ReceiptResult::Gap) => return vec![receipt.line.clone()],
                (Role::Review, ReceiptResult::Fix) => {
                    return written(attempt)
                        .map(|it| format!("{} ({})", it.text, it.source))
                        .collect();
                }
                (Role::Split | Role::Review, _) => break,
                _ => {}
            }
        }
        Vec::new()
    }
}

/// 이 서비스가 부르는 시도의 id 앞부분이다. 사람이 시킨 기획은 듣기가 다른 id 로 적는다.
fn own(work_id: &str) -> String {
    format!("{work_id}/plan/")
}

/// 합친 것의 검토는 `CycleService` 의 것이다.
fn plans(work_id: &str, attempt: &Attempt) -> bool {
    let review = attempt.role == Role::Review && attempt.id.starts_with(&own(work_id));
    attempt.chunk_id.is_none()
        && (review || matches!(attempt.role, Role::Plan | Role::Explore | Role::Split))
}

fn outdated_review(work: &Work, attempt: &Attempt) -> bool {
    attempt.role == Role::Review && attempt.revision != work.revision
}

fn explored(attempt: &Attempt) -> bool {
    attempt.role == Role::Explore && attempt.state == AttemptState::Passed
}

/// 코드에서 찾을 것이다.
fn researching(decision: &Decision) -> bool {
    decision.answer.is_none() && decision.by == DecidedBy::Research
}

fn closed(attempt: &Attempt, state: AttemptState) -> Attempt {
    Attempt {
        state,
        ..attempt.clone()
    }
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}
