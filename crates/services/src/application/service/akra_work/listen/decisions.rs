//! Apply one utterance as a single work revision. A delegation is scoped to
//! outstanding questions, never to budget extensions or previously made choices.
use super::{ListenContext, ListenService, reply, retire_chunks};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, WorkChange,
};
use crate::domain::akra_work::attempt::Attempt;
use crate::domain::akra_work::{DecidedBy, Decision, Said, Work};
use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Choice {
    pub decision_id: String,
    pub answer: String,
}

pub(super) fn open(work: &Work, d: &Decision) -> bool {
    !d.locked
        && d.by == DecidedBy::Person
        && d.answer.is_none()
        && work
            .questions
            .iter()
            .any(|q| q.decision_id.as_ref() == Some(&d.id))
}

pub(super) fn delegates(said: &Said) -> bool {
    said.work_id.is_none()
        && matches!(
            said.text
                .trim()
                .trim_end_matches(['.', '!', '。'])
                .trim_end(),
            "만드는 봇이 정한다"
                | "만드는 봇이 정해"
                | "만드는 봇이 정해 주세요"
                | "모두 만드는 봇이 정한다"
                | "전부 만드는 봇이 정한다"
        )
}

impl ListenService {
    /// Read all open questions, including those omitted from a bounded card.
    /// No model gets to select a work, infer consent or reopen the plan here.
    pub(super) fn delegate(&self, context: &ListenContext, number: u64, at: i64) -> Result<()> {
        let mut candidates = self
            .active_works(context)?
            .into_iter()
            .filter(|w| w.decisions.iter().any(|d| open(w, d)));
        let Some(mut work) = candidates.next() else {
            return self.notice(
                context,
                vec![number],
                "지금 맡길 수 있는 열린 물음이 없습니다.",
                at,
            );
        };
        if candidates.next().is_some() {
            return self.notice(
                context,
                vec![number],
                "여러 일에 물음이 남아 있습니다. 어느 일의 물음인지 함께 말씀해 주세요.",
                at,
            );
        }
        let answers: Vec<_> = work
            .decisions
            .iter()
            .filter(|d| open(&work, d))
            .map(|d| Choice {
                decision_id: d.id.clone(),
                answer: "기존 설정과 권한, 예산 한도를 지키며 만드는 봇이 정합니다.".into(),
            })
            .collect();
        let mut said = reply(
            context,
            vec![number],
            format!(
                "열린 물음 {}개는 만드는 봇이 정하도록 적었습니다.",
                answers.len()
            ),
            at,
        );
        said.work_id = Some(work.id.clone());
        let attempts = change_decisions(&mut work, &answers, self.ledger.as_ref())?;
        match self.ledger.save(
            &mut work,
            WorkChange {
                attempts: &attempts,
                said: Some(&said),
                receipt: None,
            },
        ) {
            // Never retarget the same delegation to new questions after a race.
            Err(AkraWorkStoreError::Stale) => self.notice(
                context,
                vec![number],
                "물음이 바뀌었습니다. 확인한 뒤 다시 말씀해 주세요.",
                at,
            ),
            other => Ok(other?),
        }
    }
}

pub(in super::super) fn change_decision(
    work: &mut Work,
    id: &str,
    answer: &str,
    ledger: &dyn AkraWorkStorePort,
) -> Result<Vec<Attempt>> {
    change_decisions(
        work,
        &[Choice {
            decision_id: id.into(),
            answer: answer.into(),
        }],
        ledger,
    )
}

pub(super) fn change_decisions(
    work: &mut Work,
    answers: &[Choice],
    ledger: &dyn AkraWorkStorePort,
) -> Result<Vec<Attempt>> {
    let mut changed = HashSet::new();
    for choice in answers {
        let decision = work
            .decisions
            .iter()
            .find(|d| d.id == choice.decision_id && !d.locked)
            .context("akra_unknown_decision")?;
        if decision.answer.as_deref() != Some(choice.answer.as_str()) {
            changed.insert(choice.decision_id.as_str());
        }
    }
    if changed.is_empty() {
        return Ok(vec![]);
    }
    work.revision = work
        .revision
        .checked_add(1)
        .context("akra_revision_overflow")?;
    for decision in &mut work.decisions {
        if !changed.contains(decision.id.as_str()) {
            continue;
        }
        let choice = answers
            .iter()
            .find(|a| a.decision_id == decision.id)
            .context("akra_unknown_decision")?;
        decision.answer = Some(choice.answer.clone());
        decision.revision = work.revision;
        decision.source = Some("방금 하신 말".into());
        decision.by = DecidedBy::Person;
        decision.check = None;
    }
    work.questions.retain(|q| {
        q.decision_id
            .as_deref()
            .is_none_or(|id| !changed.contains(id))
    });
    retire_chunks(work, Some(&changed), ledger)
}
