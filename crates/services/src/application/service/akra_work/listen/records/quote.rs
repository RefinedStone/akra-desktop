//! #4807. 한 토막의 온전한 문장을 골랐지만 대상 이름이나 결정의 물음이 빠진 경우만 다시 듣는다.
use super::super::{Answer, Batch, Hearing, ListenService, Turn, answer_schema, read_turn};
use super::{Action, Kind, Records};
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::domain::akra_work::engine::Engine;
use crate::domain::project_context::rules::{contains_statement, mentions_name};
use anyhow::Result;
use std::sync::atomic::Ordering;

const AGAIN: &str = " 지난 대화 인용을 다시 고른다. 대상 이름이나 결정의 물음이 빠졌다. 같은 물음에 대한 reply 또는 partial 한 개만 낸다. 대상과 토막을 바꾸지 않는다. 각 인용에 지목한 이름이 있는지 확인한다. 지난 대화의 문장을 사실로 인용할 때는 kind=fact로 적는다. 근거가 없으면 unknown이다.";

/// 중단한 말은 확인 불가로도 답하지 않는다. 다음에 다시 들을 말이다.
pub(in super::super) enum QuoteCheck {
    Unchanged,
    Retried,
    Stopped,
}

impl ListenService {
    /// 검색어로 다시 듣는 것과 둘 중 하나이다. 첫 응답을 보내거나 저장하지 않는다.
    pub(in super::super) fn recheck_quote(
        &self,
        hearing: &Hearing<'_>,
        batch: &mut Batch,
        turn: &mut Turn,
        data: &str,
    ) -> Result<QuoteCheck> {
        let [message] = batch.messages.as_slice() else {
            return Ok(QuoteCheck::Unchanged);
        };
        if batch.before.is_some()
            || message.picked.is_some()
            || !batch
                .records
                .as_ref()
                .is_some_and(|records| records.needs_quote_retry(turn, message.speech()))
        {
            return Ok(QuoteCheck::Unchanged);
        }
        let port = hearing.context.past.as_deref();
        let stopped = || -> Result<bool> {
            let enabled = self.settings.try_load()?.allows(Engine::Codex, None);
            Ok(!enabled || hearing.cancel.load(Ordering::Relaxed))
        };
        let ready = batch.check_sources(port);
        let current = self.settings.try_load()?;
        if !current.allows(Engine::Codex, None) || hearing.cancel.load(Ordering::Acquire) {
            return Ok(QuoteCheck::Stopped);
        }
        if !ready {
            return Ok(QuoteCheck::Unchanged);
        }
        let output = self.call_model(
            AkraWorkBotRequest {
                instructions: &(super::instructions(super::super::INSTRUCTIONS) + AGAIN),
                data,
                output_schema: answer_schema(true, false, false),
                model: current
                    .stages
                    .get(&crate::domain::akra_work::attempt::Role::Read),
            },
            hearing.cancel,
            hearing.timeout,
        )?;
        if let Some(next) = turn.revised_quote(&output)
            && batch.check_sources(port)
        {
            *turn = next;
        }
        if stopped()? {
            return Ok(QuoteCheck::Stopped);
        }
        // 고치지 못한 첫 답도 apply에서 대상, 물음, 원문 검사를 그대로 받는다.
        Ok(QuoteCheck::Retried)
    }
}

impl Records {
    fn needs_quote_retry(&self, turn: &mut Turn, speech: &str) -> bool {
        let [id] = turn.cites.as_slice() else {
            return false;
        };
        let Some(excerpt) = self.excerpts.iter().find(|e| e.id == *id) else {
            return false;
        };
        if !turn.quote_only()
            || self.refuses(turn)
            || !self.matches_projects(turn, &[Some(excerpt.from.project_id.as_str())].into())
        {
            return false;
        }
        self.include_subject(turn);
        let subject = turn.more.subject.trim();
        if !subject.is_empty() && !mentions_name(speech, subject) {
            return false;
        }
        let mut missing = false;
        for keep in &turn.more.keep {
            let text = keep.text.trim();
            if !contains_statement(&excerpt.text, text) {
                return false;
            }
            if !subject.is_empty() && !mentions_name(text, subject) {
                if !excerpt
                    .text
                    .lines()
                    .any(|line| line.contains(text) && mentions_name(line, subject))
                {
                    return false;
                }
                missing = true;
            }
            missing |= matches!(keep.kind, Kind::Decision) && keep.ask.trim().is_empty();
        }
        missing
    }
}

impl Turn {
    fn quote_only(&self) -> bool {
        matches!(self.more.action, Action::Reply | Action::Partial)
            && self.work_id.is_empty()
            && self.answers.is_empty()
            && !self.continues
            && !self.reply.trim().is_empty()
            && !self.more.keep.is_empty()
            && self
                .more
                .keep
                .iter()
                .all(|k| k.covers.is_empty() && self.cites.contains(&k.source))
    }

    fn revised_quote(&self, output: &str) -> Option<Self> {
        let answer: Answer = serde_json::from_str(output).ok()?;
        let [value]: [_; 1] = answer.turns.try_into().ok()?;
        let next = read_turn(value, true)?;
        let subject = self.more.subject.trim();
        if !answer.search.is_empty()
            || !next.quote_only()
            || next.heard != self.heard
            || next.cites != self.cites
            || next.more.project != self.more.project
            || next.more.subject.trim() != subject
            || (matches!(self.more.action, Action::Partial)
                && !matches!(next.more.action, Action::Partial))
        {
            return None;
        }
        // 이름이 없던 문장을 다른 문장 뒤에 붙여 하나로 인용해도 여전히 근거가 아니다.
        for old in &self.more.keep {
            let text = old.text.trim();
            if !subject.is_empty()
                && !mentions_name(text, subject)
                && next
                    .more
                    .keep
                    .iter()
                    .any(|k| contains_statement(k.text.trim(), text))
            {
                return None;
            }
        }
        Some(next)
    }
}
