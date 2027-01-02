//! 조각이 모두 끝난 뒤이다: 합친 것을 다시 보고, 걸리면 고치는 조각을 더하고, 통과하면 일을 끝낸다.
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result};

use super::{
    Act, CycleService, LOCKED_CHANGE, Now, REVIEW_TIMEOUT, REVIEW_TIMEOUT_MS, cancelled, dropped,
    findings, is_asked,
};
use crate::application::port::outbound::akra_work_store_port::WorkChange;
use crate::application::port::outbound::github_pr_validation_port::GithubPrMergeState;
use crate::application::service::akra_work::give_back::{
    GiveBackService, may_read, project_of, read_id, reader,
};
use crate::application::service::akra_work::prompt::{ProtectedInput, prepare};
use crate::application::service::akra_work::review::facts::is_complete;
use crate::application::service::akra_work::unclean::{Locks, REPAIR, Unclean};
use crate::application::service::akra_work::{SpecialistInput, SpecialistRequest};
use crate::domain::akra_work::attempt::{
    Attempt, AttemptState, ModelFailureKind, ReceiptResult, ReceiptTarget, Role,
};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::next::{Next, Progress, next};
use crate::domain::akra_work::{Chunk, ChunkState, Said, Speaker, Work, WorkStage};
use crate::domain::github_review::GithubPullRequestTarget;

const READ_TIMEOUT: Duration = Duration::from_secs(3 * 60);

impl CycleService<'_> {
    /// 조각이 모두 끝났다. 합친 것을 기획의 처음부터 다시 본다.
    pub(super) fn check_whole(&self, now: &Now, cancel: &AtomicBool) -> Result<Act> {
        let work = &now.work;
        let sha = now.merged_sha().context("akra_merge_missing")?;
        // 잠그기 전의 검토는 지금 보일 수 없는 답을 보고 썼을 수 있다. 그 답을 빼고 다시 본다.
        let unclean = super::unclean(work)?;
        let without = unclean.without();
        let first = format!("{}/whole/{}/{sha}{without}", work.id, work.revision);
        let failed = |attempt: &Attempt| attempt.state == AttemptState::Failed;
        if now.attempt(&first).is_some_and(|attempt| {
            failed(attempt)
                && attempt
                    .model_failure
                    .is_some_and(|failure| failure.kind == ModelFailureKind::Unknown)
        }) {
            return Ok(Act::Ask("기존 최종 검토의 실행 결과를 확인하지 못했습니다. 같은 시도를 다시 실행하지 않습니다.".into()));
        }
        let retried = now.attempt(&first).is_some_and(failed);
        let id = if retried {
            format!("{first}/retry")
        } else {
            first
        };
        let prepaid = now
            .attempt(&id)
            .is_some_and(|a| a.state == AttemptState::Deferred);
        if let Some(review) = now.attempt(&id).filter(|_| !prepaid) {
            return self.judge_whole(now, review, sha, &unclean, cancel);
        }
        let Some(files) = self.merged_files(work)? else {
            let why = "합친 것에 글로 볼 수 없는 변경이 있어 스스로 검토하지 못했습니다. 직접 보고 말씀해 주세요.";
            return Ok(Act::Ask(why.into()));
        };
        if cancelled(cancel) {
            return Ok(Act::Wait);
        }
        if let Some(why) = self.halted(work) {
            return Ok(Act::Ask(why.into()));
        }
        if let Some(barred) = self.barred(None)? {
            return Ok(barred);
        }
        let clock = (self.now)();
        let mut work = work.clone();
        let review = Attempt {
            id,
            work_id: work.id.clone(),
            chunk_id: None,
            role: Role::Review,
            engine: Engine::Codex,
            model: None,
            revision: work.revision,
            started_at: clock,
            state: AttemptState::Sending,
            throw: None,
            candidates: Vec::new(),
            granted_projects: None,
            model_failure: None,
            linked: None,
            findings: Vec::new(),
            observation: None,
        };
        let input = SpecialistInput::ReviewIntegrated { sha, diff: &files };
        // 보낼 수 없는 것이면 시도를 적지 않고 까닭을 말한다. 풀거나 맥락을 켜면 다시 본다.
        let refused = prepare(&work, &review, &input, &[]).err();
        if refused.is_some_and(|it| it.is::<ProtectedInput>()) {
            return Ok(Act::Ask(LOCKED_CHANGE.into()));
        }
        let change = WorkChange {
            attempts: std::slice::from_ref(&review),
            ..WorkChange::default()
        };
        if (!prepaid && !work.budget.reserve_send(clock)) || !self.write(&mut work, change)? {
            return Ok(Act::Moved);
        }
        let request = SpecialistRequest {
            settings: self.review.settings,
            work_id: &work.id,
            attempt_id: &review.id,
            input,
            models: &[],
        };
        let specialist = &self.review.specialist;
        if let Err(error) = specialist.run(request, cancel, REVIEW_TIMEOUT) {
            if error.is::<super::super::DispatchDeferred>() {
                return Err(error);
            }
            tracing::warn!(%error, attempt = %review.id, "the merged result is not reviewed");
            self.give_up(&work.id, &review.id)?;
        }
        Ok(Act::Moved)
    }

    fn judge_whole(
        &self,
        now: &Now,
        review: &Attempt,
        sha: &str,
        unclean: &Unclean,
        cancel: &AtomicBool,
    ) -> Result<Act> {
        let work = &now.work;
        let Some(receipt) = now.receipt(&review.id) else {
            if review.state == AttemptState::Failed {
                let why = "합친 것을 검토하지 못했습니다. 직접 보고 말씀해 주세요.";
                return Ok(Act::Ask(why.into()));
            }
            // 부르다가 꺼졌다. 답이 올 수 있는 동안은 다시 부르지 않는다.
            let until = review.started_at + REVIEW_TIMEOUT_MS;
            if (self.now)() <= until {
                return Ok(Act::Again(until + 1));
            }
            self.give_up(&work.id, &review.id)?;
            return Ok(Act::Moved);
        };
        // 끝내는 것은 새로 부르지 않으므로 예산이 끝났어도 한다.
        if receipt.result == ReceiptResult::Pass {
            return match self.read_facts(now, cancel)? {
                Some(act) => Ok(act),
                None => self.finish(now),
            };
        }
        if let Some(why) = self.halted(work) {
            return Ok(Act::Ask(why.into()));
        }
        let target = ReceiptTarget::Integrated { sha: sha.into() };
        let progress = Progress {
            now: (self.now)(),
            target: Some(&target),
            ..Progress::default()
        };
        let repair_id = format!("{}{REPAIR}{sha}{}", work.id, unclean.without());
        let known = work.chunks.iter().any(|chunk| chunk.id == repair_id);
        match next(work, review, Some(receipt), &progress) {
            Next::AddRepair if !known => self.repair(work, repair_id, unclean, &findings(review)),
            _ => Ok(Act::Ask(receipt.line.clone())),
        }
    }

    /// 합친 것에서 걸린 것을 고치는 조각을 더한다.
    fn repair(&self, work: &Work, id: String, unclean: &Unclean, seen: &str) -> Result<Act> {
        let mut work = work.clone();
        let merged = work
            .chunks
            .iter()
            .filter(|it| it.state == ChunkState::Merged);
        let keeps = merged.flat_map(|chunk| chunk.keeps.clone());
        let keeps: BTreeSet<String> = keeps.filter(|id| !unclean.hides(id)).collect();
        work.chunks.push(Chunk {
            id,
            title: "합친 것에서 걸린 것 고치기".into(),
            task: format!(
                "합친 것을 처음부터 다시 검토하니 아래가 걸렸습니다. 고쳐 주세요.\n\n{seen}"
            ),
            needs: Vec::new(),
            keeps: keeps.into_iter().collect(),
            // 쪼개지 않은 일이므로 모른다.
            expected_lines: 0,
            model: None,
            revision: work.revision,
            state: ChunkState::Waiting,
            note: None,
            attempt_id: None,
            pull: None,
        });
        work.stage = WorkStage::Doing;
        self.write(&mut work, WorkChange::default())?;
        Ok(Act::Moved)
    }

    /// 일을 끝낸다. 넘긴 뒤 열린 채 남은 PR 은 같은 거래에서 한 번 말한다. 닫는 것은 사람이 정한다.
    fn finish(&self, now: &Now) -> Result<Act> {
        let mut work = now.work.clone();
        let mut left = Vec::new();
        let moved = now
            .attempts
            .iter()
            .filter(|it| it.state == AttemptState::Moved);
        for pull in moved.filter_map(|attempt| Some(&attempt.linked.as_ref()?.pull)) {
            let target = GithubPullRequestTarget::new(&work.project, pull.number);
            if self.review.github.read(&target)?.state == GithubPrMergeState::Open {
                left.push(format!("#{}", pull.number));
            }
        }
        work.stage = WorkStage::Done;
        work.questions
            .retain(|question| !is_asked(question, &now.work.id, None));
        let said = Said {
            read_pieces: Vec::new(),
            project_candidates: Vec::new(),
            project_id: None,
            question_number: None,
            number: 0,
            who: Speaker::Akra,
            text: format!(
                "일을 끝냈습니다. 다른 곳에 넘긴 뒤 열린 채 남은 PR 이 있습니다: {}. 닫을지 정해 주세요.",
                left.join(", ")
            ),
            at: (self.now)(),
            work_id: Some(work.id.clone()),
            workspace: None,
            answers: Vec::new(),
        };
        let change = WorkChange {
            attempts: &dropped(&now.attempts),
            receipt: None,
            said: (!left.is_empty()).then_some(&said),
        };
        if self.write(&mut work, change)?
            && let Some(context) = self.codex.dots.project_context()
        {
            let service = GiveBackService {
                ledger: self.ledger(),
                context: context.as_ref(),
                now: (self.now)(),
            };
            // 일은 이미 끝났다. 돌려주지 못한 것은 맥락이 다음에 채운다.
            if let Err(error) = service.give(std::slice::from_ref(&work.id)) {
                tracing::warn!(%error, work = %work.id, "the finished work is not given back yet");
            }
        }
        Ok(Act::Moved)
    }

    /// 끝내기 전에, 만든 dot 의 답장에서 출처가 있는 사실을 이 일의 예산으로 한 번만 뽑는다. 끝난 일에는 봇을 부르지 못한다.
    /// 부르다가 꺼졌거나 실패했으면 다시 부르지 않고 끝낸다.
    fn read_facts(&self, now: &Now, cancel: &AtomicBool) -> Result<Option<Act>> {
        let work = &now.work;
        let id = read_id(&work.id);
        let prepaid = now
            .attempt(&id)
            .is_some_and(|a| a.state == AttemptState::Deferred);
        if (now.attempt(&id).is_some() && !prepaid) || self.halted(work).is_some() {
            return Ok(None);
        }
        let replies = self.replies(now);
        if replies.is_empty() {
            return Ok(None);
        }
        if cancelled(cancel) {
            return Ok(Some(Act::Wait));
        }
        let (mut work, clock) = (work.clone(), (self.now)());
        let read = reader(&work, id, clock);
        let change = WorkChange {
            attempts: std::slice::from_ref(&read),
            ..WorkChange::default()
        };
        if (!prepaid && !work.budget.reserve_send(clock)) || !self.write(&mut work, change)? {
            return Ok(Some(Act::Moved));
        }
        let request = SpecialistRequest {
            settings: self.review.settings,
            work_id: &work.id,
            attempt_id: &read.id,
            input: SpecialistInput::Read {
                dot_text: &replies.join("\n\n"),
            },
            models: &[],
        };
        if let Err(error) = self.review.specialist.run(request, cancel, READ_TIMEOUT) {
            if error.is::<super::super::DispatchDeferred>() {
                return Err(error);
            }
            tracing::warn!(%error, attempt = %read.id, "the facts of the dot are not read");
            self.give_up(&work.id, &read.id)?;
        }
        Ok(Some(Act::Moved))
    }

    /// 합친 PR 을 만든 dot 의 답장이다. 넘기거나 버린 시도의 말은 뺀다. 맥락이 꺼졌거나, 이 일의 프로젝트가 없거나, 맥락을 읽지
    /// 못하면 비어 있다. 잠금은 방을 읽은 뒤에 본다: 읽는 사이에 잠갔을 수 있다.
    fn replies(&self, now: &Now) -> Vec<String> {
        let work = &now.work;
        let context = self.codex.dots.project_context();
        let Some(context) = context.filter(|it| it.status().is_ok_and(|status| status.enabled))
        else {
            return Vec::new();
        };
        let mut said = Vec::new();
        for chunk in &work.chunks {
            let builder = chunk.attempt_id.as_deref().and_then(|id| now.attempt(id));
            let Some(builder) = builder.filter(|_| chunk.state == ChunkState::Merged) else {
                continue;
            };
            let first = builder.throw.as_ref().and_then(|it| it.messages.first());
            let Some(first) = first.and_then(|it| it.sent.as_ref()) else {
                continue;
            };
            match self.codex.dots.words(builder, Some(&first.message_id)) {
                Ok(words) => said.extend(words.map(|it| (builder, it.replies))),
                Err(error) => {
                    tracing::warn!(error = %format!("{error:#}"), attempt = %builder.id, "the replies of the dot are not read");
                }
            }
        }
        if said.is_empty() {
            return Vec::new();
        }
        let Ok(listed) = context.list() else {
            return Vec::new();
        };
        let Some(own) = project_of(work, &listed) else {
            return Vec::new();
        };
        let Ok(unclean) = Locks::new(Some(context.as_ref())).unclean(work, &now.attempts) else {
            return Vec::new();
        };
        said.retain(|(builder, _)| {
            !unclean.hides_words(builder) && may_read(builder, work, own, &listed)
        });
        said.into_iter().flat_map(|(_, replies)| replies).collect()
    }

    /// 답이 없는 검토를 실패로 닫는다. 그 사이에 답이 왔으면 그대로 둔다.
    fn give_up(&self, work_id: &str, review_id: &str) -> Result<()> {
        let mut now = self.read(work_id)?;
        if now.receipt(review_id).is_some() {
            return Ok(());
        }
        let mut review = now
            .attempt(review_id)
            .context("akra_attempt_missing")?
            .clone();
        if !super::is_open(review.state)
            || review.state == AttemptState::Deferred
            || now.work.stage == WorkStage::Stopped
        {
            return Ok(());
        }
        review.state = AttemptState::Failed;
        let change = WorkChange {
            attempts: &[review],
            ..WorkChange::default()
        };
        self.write(&mut now.work, change)?;
        Ok(())
    }

    /// 합친 PR 이 바꾼 파일이다. 다 볼 수 없으면 없다: 빠진 것을 본 것으로 치지 않는다.
    fn merged_files(&self, work: &Work) -> Result<Option<String>> {
        let mut files = Vec::new();
        for chunk in work
            .chunks
            .iter()
            .filter(|it| it.state == ChunkState::Merged)
        {
            let Some(pull) = &chunk.pull else { continue };
            let target = GithubPullRequestTarget::new(&work.project, pull.number);
            let changed = self.review.github.read(&target)?.changed_files?;
            if !is_complete(&changed) {
                return Ok(None);
            }
            files.extend(
                changed
                    .into_iter()
                    .map(|it| (it.path, it.previous_path, it.patch)),
            );
        }
        Ok(Some(serde_json::to_string(&files)?))
    }
}
