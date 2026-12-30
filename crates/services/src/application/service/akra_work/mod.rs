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
pub mod plan;
mod prompt;
pub mod review;

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::application::port::outbound::akra_work_bot_port::{AkraWorkBotPort, AkraWorkBotRequest};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, WorkChange,
};
use crate::domain::akra_work::WorkStage;
use crate::domain::akra_work::attempt::{AttemptState, Finding, PullRef, Receipt, Role};
use crate::domain::akra_work::engine::{Engine, ModelChoice};
use anyhow::{Context, Result, ensure};

pub enum SpecialistInput<'a> {
    /// `unread` 는 탐색이 골랐지만 줄 수 없는 파일이다. `returned` 는 쪼개기나 검토가 이 기획을 돌려보낸 까닭이다.
    Plan {
        facts: &'a [Finding],
        unread: &'a [String],
        returned: &'a [String],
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
            Self::Plan { .. } => Role::Plan,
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
    pub work_id: &'a str,
    pub attempt_id: &'a str,
    pub input: SpecialistInput<'a>,
    /// Current model/list pairs supplied by the caller, never by the assistant.
    pub models: &'a [ModelChoice],
}

pub struct SpecialistService<'a> {
    pub ledger: &'a dyn AkraWorkStorePort,
    pub bot: &'a dyn AkraWorkBotPort,
}

impl SpecialistService<'_> {
    /// Claim Sending -> Thrown before dispatch. If the turn or final save
    /// fails, this attempt stays claimed across restarts. The host must use
    /// a fresh budgeted attempt for any retry, never replay this id.
    pub fn run(
        &self,
        request: SpecialistRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
    ) -> Result<Receipt> {
        let SpecialistRequest {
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
        let prompt = prompt::prepare(&work, &attempt, &input, models)?;
        let schema = answer::schema(&input);
        attempt.model = attempt.model.filter(|m| models.contains(m));
        attempt.state = AttemptState::Thrown;
        self.ledger.save(
            &mut work,
            WorkChange {
                attempts: std::slice::from_ref(&attempt),
                ..WorkChange::default()
            },
        )?;
        let output = self.bot.read(
            AkraWorkBotRequest {
                instructions: &prompt.instructions,
                data: &prompt.data,
                output_schema: schema.clone(),
                model: attempt.model.as_ref(),
            },
            cancellation,
            timeout,
        )?;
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
                    || !prompt::prepare(&work, &attempt, &input, models)
                        .is_ok_and(|current| attempt.role != Role::Review || current == prompt)
                {
                    return Err(AkraWorkStoreError::Stale.into());
                }
            }
            let mut completed = attempt.clone();
            let receipt =
                answer::record(&mut work, &mut completed, &input, models, &schema, &output)?;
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
