//! dot 의 물음이다 (D2 §6). dot 에게 답의 모양을 시키지 않으므로 방의 말을 읽기 봇이 읽는다. 정해 둔 것이면 그 결정을 코드가
//! 그대로 적어 답하고, 아니면 기획으로 돌려보낸다. 사람만 아는 것은 기획이 묻는다.
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result};

use super::{Act, CycleService, Now, save, will_look};
use crate::application::port::outbound::akra_work_store_port::{AkraWorkStoreError, WorkChange};
use crate::application::service::akra_work::dot_throw::{DotThrowError, FollowUp, nudge_recorded};
use crate::application::service::akra_work::listen::retire;
use crate::application::service::akra_work::plan::reserved;
use crate::application::service::akra_work::{SpecialistInput, SpecialistRequest};
use crate::domain::akra_work::attempt::{Attempt, AttemptState, Receipt, ReceiptResult, Role};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::{Chunk, WorkStage};

/// 한 던지기에서 dot 의 말을 읽는 횟수이다. 마감도 셋이다.
const MAX_READS: usize = 3;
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
        let words = match self.codex.dots.words(builder) {
            Ok(Some(words)) => words,
            Ok(None) => return Ok(None),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), attempt = %builder.id, "the words of the dot are not read");
                return Ok(None);
            }
        };
        let read_of = format!("{}/asks/", builder.id);
        let id = format!("{read_of}{}", words.last_id);
        let Some(read) = now.attempt(&id) else {
            let reads = now.attempts.iter();
            let reads = reads.filter(|it| it.id.starts_with(&read_of)).count();
            return if reads < MAX_READS {
                self.reserve_read(now, chunk, builder, id)
            } else {
                Ok(None)
            };
        };
        match read.state {
            AttemptState::Sending => self.read_words(now, read, &words.texts, cancel).map(Some),
            AttemptState::Passed => {
                let receipt = now.receipt(&id).context("akra_receipt_missing")?;
                match receipt.result {
                    ReceiptResult::Ready => self.tell_decided(now, builder, read),
                    ReceiptResult::Asked => self.return_to_plan(now, chunk, receipt).map(Some),
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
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
            linked: None,
            findings: Vec::new(),
            observation: None,
        };
        self.put(&mut work, &[read]).map(Some)
    }

    /// 한 번만 부른다. 답하지 못하면 같은 말은 다시 읽지 않는다.
    fn read_words(
        &self,
        now: &Now,
        read: &Attempt,
        said: &[String],
        cancel: &AtomicBool,
    ) -> Result<Act> {
        let request = SpecialistRequest {
            work_id: &now.work.id,
            attempt_id: &read.id,
            input: SpecialistInput::DotAsks { said },
            models: &[],
        };
        let Err(error) = self.review.specialist.run(request, cancel, TIMEOUT) else {
            return Ok(Act::Moved);
        };
        tracing::warn!(error = %format!("{error:#}"), attempt = %read.id, "the words of the dot are not understood");
        let mut latest = self.read(&now.work.id)?;
        let mut failed = latest.attempt(&read.id).cloned();
        let failed = failed.as_mut().context("akra_attempt_missing")?;
        failed.state = AttemptState::Failed;
        self.put(&mut latest.work, std::slice::from_ref(failed))
    }

    /// 봇은 어느 결정인지만 고른다. 보내는 글은 장부의 지금 답이다.
    fn tell_decided(&self, now: &Now, builder: &Attempt, read: &Attempt) -> Result<Option<Act>> {
        // 답한 뒤에 볼 마감이 없으면 답하지 않는다. Codex 는 결정을 처음부터 받는다.
        if !will_look(builder, (self.now)()) || nudge_recorded(builder, &read.id) {
            return Ok(None);
        }
        let decisions = now.work.decisions.iter();
        let decided = decisions
            .filter(|it| !it.locked && read.findings.iter().any(|found| found.source == it.id));
        let lines = decided.filter_map(|it| Some(format!("- {}: {}", it.ask, it.answer.as_ref()?)));
        let lines: Vec<String> = lines.collect();
        if lines.is_empty() {
            return Ok(None);
        }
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
    fn return_to_plan(&self, now: &Now, chunk: &Chunk, asked: &Receipt) -> Result<Act> {
        let asks = now.receipts.iter();
        let asks = asks.filter(|it| it.result == ReceiptResult::Asked);
        if asks.count() > MAX_RETURNS {
            return Ok(Act::Ask(format!("맡은 봇이 묻습니다: {}", asked.line)));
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
        changes.push(reserved(&work, now, Role::Plan, model, at));
        self.put(&mut work, &changes)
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
