//! dot 의 물음이다 (D2 §6). dot 에게 답의 모양을 시키지 않으므로 방의 말을 읽기 봇이 읽는다. 정해 둔 것이면 그 결정을 코드가
//! 그대로 적어 답하고, 아니면 기획으로 돌려보낸다. 사람만 아는 것은 기획이 묻는다.
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result};

use super::{Act, CycleService, Now, save, will_look};
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStoreError, WorkChange};
use crate::application::service::akra_work::answer::told;
use crate::application::service::akra_work::dot_throw::{DotThrowError, FollowUp, nudge_recorded};
use crate::application::service::akra_work::listen::retire;
use crate::application::service::akra_work::look::deadlines;
use crate::application::service::akra_work::plan::reserved;
use crate::application::service::akra_work::unclean::ASKS;
use crate::application::service::akra_work::{SpecialistInput, SpecialistRequest};
use crate::domain::akra_work::attempt::{Attempt, AttemptState, Receipt, ReceiptResult, Role};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::{Chunk, Decision, WorkStage};

/// 읽기와 읽기 사이이다. 방에는 다른 일의 말도 섞인다: 횟수로 막으면 그 말들이 물음보다 먼저 다 쓴다.
const READ_GAP_MS: i64 = 10 * 60_000;
/// 답한 뒤에 dot 이 일할 시간이다. 마지막 마감까지 이만큼 남지 않았으면 답하지 않는다.
const WORK_LEFT_MS: i64 = 10 * 60_000;
/// 한 일에서 물음을 기획으로 돌려보내는 횟수이다. 그 뒤에는 바로 사람에게 묻는다.
const MAX_RETURNS: usize = 2;
const TIMEOUT: Duration = Duration::from_secs(3 * 60);

impl CycleService<'_> {
    /// PR 이 아직 없는 던지기에서 부른다. 물음이 없거나 읽지 못하면 `None` 이고, 앞의 순서 (기다리기, 넘기기) 대로 간다.
    pub(super) fn dot_asks(
        &self,
        now: &Now,
        chunk: &Chunk,
        builder: &Attempt,
        cancel: &AtomicBool,
    ) -> Result<Option<Act>> {
        // dot 은 몇 초 만에 "맡기겠습니다" 라고 답한다. 첫 마감까지의 말은 모아서 한 번 읽는다.
        let spoke = builder.observation.as_ref();
        if !spoke.is_some_and(|it| it.saw_dot_message && it.deadlines_seen > 0) {
            return Ok(None);
        }
        let read_of = format!("{}{ASKS}", builder.id);
        // 답을 기다리는 물음은 그 뒤의 말이나 읽지 못한 방 때문에 없어지지 않는다.
        let mut asked = now.receipts.iter().rev();
        if let Some(asked) = asked
            .find(|it| it.result == ReceiptResult::Asked && it.attempt_id.starts_with(&read_of))
        {
            return self.return_to_plan(now, chunk, builder, asked).map(Some);
        }
        let reads = now.attempts.iter().filter(|it| it.id.starts_with(&read_of));
        let last = reads.clone().next_back();
        // 읽은 뒤에 새 말이 와도 받은 답을 먼저 쓴다.
        if let Some(read) = last.filter(|it| it.state == AttemptState::Passed)
            && now
                .receipt(&read.id)
                .is_some_and(|it| it.result == ReceiptResult::Ready)
            && let Some(told) = self.tell_decided(now, chunk, builder, read)?
        {
            return Ok(Some(told));
        }
        // 답은 읽은 것까지만 답한다. 그 사이에 온 말은 다음에 읽는다.
        let passed = reads.clone().rfind(|it| it.state == AttemptState::Passed);
        let since = passed.and_then(|it| it.id.strip_prefix(&read_of));
        let words = match self.codex.dots.words(builder, since) {
            Ok(Some(words)) => words,
            Ok(None) => return Ok(None),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), attempt = %builder.id, "the words of the dot are not read");
                return Ok(None);
            }
        };
        // 예약한 뒤에 온 말도 함께 읽는다. 다시 예약하지 않는다.
        if let Some(read) = last.filter(|it| it.state == AttemptState::Deferred) {
            let mut pending = read.clone();
            pending.state = AttemptState::Sending;
            return self.put(&mut now.work.clone(), &[pending]).map(Some);
        }
        if let Some(read) = last.filter(|it| it.state == AttemptState::Sending) {
            return self.read_words(now, read, &words.texts, cancel).map(Some);
        }
        let id = format!("{read_of}{}", words.last_id);
        if now.attempt(&id).is_some() {
            return Ok(None);
        }
        let ready_at = reads.map(|it| it.started_at + READ_GAP_MS).max();
        let clock = (self.now)();
        match ready_at.filter(|at| clock < *at) {
            Some(at) if will_look(builder, clock) => Ok(Some(Act::Again(at))),
            Some(_) => Ok(None),
            None => self.reserve_read(now, chunk, builder, id),
        }
    }

    /// 예산을 세고 적는다. 부르는 것은 다음 `step` 이다.
    fn reserve_read(
        &self,
        now: &Now,
        chunk: &Chunk,
        builder: &Attempt,
        id: String,
    ) -> Result<Option<Act>> {
        if let Some(barred) = self.barred(Some(builder))? {
            return Ok(Some(barred));
        }
        let (mut work, at) = (now.work.clone(), (self.now)());
        if !work.budget.reserve_send(at) {
            return Ok(None);
        }
        let read = Attempt {
            id,
            work_id: work.id.clone(),
            chunk_id: Some(chunk.id.clone()),
            role: Role::Read,
            engine: Engine::Codex,
            model: None,
            revision: builder.revision,
            started_at: at,
            state: AttemptState::Sending,
            throw: None,
            candidates: Vec::new(),
            granted_projects: None,
            model_failure: None,
            linked: None,
            findings: Vec::new(),
            observation: None,
        };
        self.put(&mut work, &[read]).map(Some)
    }

    /// 한 번만 부른다. 답하지 못하면 같은 말은 다시 읽지 않는다. 부르기 전에 장부가 바뀐 것이면 다시 정한다.
    fn read_words(
        &self,
        now: &Now,
        read: &Attempt,
        said: &[String],
        cancel: &AtomicBool,
    ) -> Result<Act> {
        // 잠금을 읽지 못하는 동안에는 적어 둔 시도를 실패로 닫지 않는다.
        super::seen()?;
        let request = SpecialistRequest {
            settings: self.review.settings,
            work_id: &now.work.id,
            attempt_id: &read.id,
            input: SpecialistInput::DotAsks { said },
            models: &[],
        };
        let Err(error) = self.review.specialist.run(request, cancel, TIMEOUT) else {
            return Ok(Act::Moved);
        };
        if error.is::<super::super::DispatchDeferred>() {
            return Err(error);
        }
        let mut latest = self.read(&now.work.id)?;
        let mut failed = latest.attempt(&read.id).cloned();
        let failed = failed.as_mut().context("akra_attempt_missing")?;
        if matches!(failed.state, AttemptState::Sending | AttemptState::Deferred)
            && latest.work.version != now.work.version
        {
            return Ok(Act::Moved);
        }
        tracing::warn!(error = %format!("{error:#}"), attempt = %read.id, "the words of the dot are not understood");
        failed.state = AttemptState::Failed;
        self.put(&mut latest.work, std::slice::from_ref(failed))
    }

    /// 봇은 어느 결정인지만 고른다. 보내는 글은 장부의 지금 답이다.
    fn tell_decided(
        &self,
        now: &Now,
        chunk: &Chunk,
        builder: &Attempt,
        read: &Attempt,
    ) -> Result<Option<Act>> {
        // 답하고 바로 넘기지 않는다. Codex 는 결정을 처음부터 받는다.
        let enough = (self.now)() + WORK_LEFT_MS;
        let last = deadlines(builder).last();
        if last.is_none_or(|at| at < enough) || nudge_recorded(builder, &read.id) {
            return Ok(None);
        }
        let decided: Vec<&Decision> = told(&now.work)
            .filter(|it| read.findings.iter().any(|found| found.source == it.id))
            .collect();
        if decided.is_empty() {
            return Ok(None);
        }
        // 이제 이 조각이 지킬 결정이다. 말하기 전에 적는다: 뒤에 바뀌면 조각을 다시 나누고, 검토도 이것을 본다.
        let new = decided.iter().filter(|it| !chunk.keeps.contains(&it.id));
        let new: Vec<String> = new.map(|it| it.id.clone()).collect();
        if !new.is_empty() {
            let mut work = now.work.clone();
            let kept = work.chunks.iter_mut().find(|it| it.id == chunk.id);
            kept.context("akra_chunk_missing")?.keeps.extend(new);
            return self.put(&mut work, &[]).map(Some);
        }
        let lines = decided.iter();
        let lines = lines.filter_map(|it| Some(format!("- {}: {}", it.ask, it.answer.as_ref()?)));
        let lines: Vec<String> = lines.collect();
        if let Some(barred) = self.barred(Some(builder))? {
            return Ok(Some(barred));
        }
        let ask = format!(
            "물으신 것은 이미 정했습니다. 이대로 이어서 해 주세요.\n{}",
            lines.join("\n")
        );
        let say = FollowUp::Nudge {
            key: &read.id,
            ask: &ask,
        };
        match self.codex.dots.follow_up(&now.work.id, &builder.id, say) {
            Ok(_)
            | Err(
                DotThrowError::WorkEnded
                | DotThrowError::AttemptClosed
                | DotThrowError::AttemptTaken
                | DotThrowError::Store(AkraWorkStoreError::Stale),
            ) => Ok(Some(Act::Moved)),
            Err(DotThrowError::TooSoon { ready_at }) => Ok(Some(Act::Again(ready_at))),
            Err(DotThrowError::Store(error)) => Err(error.into()),
            Err(error) => {
                tracing::info!(%error, attempt = %builder.id, "the dot is not answered");
                Ok(None)
            }
        }
    }

    /// 정하지 않은 것을 만났다. 이 조각을 빼고 기획을 다시 부른다. 정하면 새 답으로 다시 나눈다.
    fn return_to_plan(
        &self,
        now: &Now,
        chunk: &Chunk,
        builder: &Attempt,
        asked: &Receipt,
    ) -> Result<Act> {
        let asks = now.receipts.iter();
        let asks = asks.filter(|it| it.result == ReceiptResult::Asked);
        if asks.count() > MAX_RETURNS {
            return Ok(Act::Ask(format!("맡은 봇이 묻습니다: {}", asked.line)));
        }
        // 빼고 나면 이 조각은 다시 보지 않는다. 그만하라고 바로 말할 수 있을 때 뺀다.
        if let Some(at) = self.codex.dots.ready_at()? {
            return Ok(Act::Again(at));
        }
        let (mut work, at) = (now.work.clone(), (self.now)());
        if !work.budget.reserve_send(at) {
            return Ok(Act::Moved);
        }
        work.revision = work
            .revision
            .checked_add(1)
            .context("akra_revision_overflow")?;
        work.stage = WorkStage::Deciding;
        let mut changes = retire(
            &mut work,
            |it| it.id == chunk.id,
            "맡은 봇이 물어 다시 정합니다.",
            self.ledger(),
        )?;
        let model = self.review.settings.load().plan;
        changes.push(Attempt {
            // `plan::own` 으로 시작하지 않는 id 는 새 차례이다: 앞에서 돌려보낸 횟수를 잇지 않는다. 조각과 시도의 id 는
            // 그것으로 시작한다.
            id: format!("asked/{}", asked.attempt_id),
            ..reserved(&work, now, Role::Plan, model, at)
        });
        let change = WorkChange {
            attempts: &changes,
            ..WorkChange::default()
        };
        // 한 번 부탁한다. 듣지 않고 올린 PR 은 닫힌 시도의 것이라 합치지 않는다.
        if save(self.ledger(), &mut work, change)?
            && let Err(error) = (self.codex.dots).follow_up(&work.id, &builder.id, FollowUp::Stop)
        {
            tracing::info!(%error, attempt = %builder.id, "the dot is not told to stop");
        }
        Ok(Act::Moved)
    }

    fn put(&self, work: &mut crate::domain::akra_work::Work, attempts: &[Attempt]) -> Result<Act> {
        let change = WorkChange {
            attempts,
            ..WorkChange::default()
        };
        save(self.ledger(), work, change)?;
        Ok(Act::Moved)
    }
}
