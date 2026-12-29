//! 기획의 순환이다 (plan 65 §4.2, #4451): 장부를 읽고 다음 하나만 한다. 기획 봇이 정할 것과 한 장을 적고, 코드에서 알 수 있는
//! 것은 탐색이 찾아 기획으로 돌아가고, 사람만 정할 것은 묻는다. 모두 읽기만 한다: 던지거나 합치지 않는다.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};

use super::answer::plan::question;
use super::cycle::{Now, Step, put_question, read, save};
use super::{SpecialistInput, SpecialistRequest, SpecialistService};
use crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStorePort, EngineSettingsPort, WorkChange,
};
use crate::domain::akra_work::attempt::{Attempt, AttemptState, Finding, Role};
use crate::domain::akra_work::engine::{Engine, ModelChoice};
use crate::domain::akra_work::next::{Next, Progress, next};
use crate::domain::akra_work::{DecidedBy, Decision, Work, WorkStage};

const TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// 기획에 대한 물음이다. 결정의 물음은 기획 봇이 결정과 함께 적는다.
const ABOUT: &str = "plan";
const TWICE: &str =
    "기획을 두 번 해 보았지만 하지 못해 멈췄습니다. 다시 할지, 바꿀 것이 있는지 말씀해 주세요.";
const SPENT: &str = "부를 수 있는 횟수나 시간이 끝나 기획을 멈췄습니다. 이어서 할지 말씀해 주세요.";

pub struct PlanService<'a> {
    pub specialist: SpecialistService<'a>,
    pub settings: &'a dyn EngineSettingsPort,
    pub code: &'a dyn AkraWorkCodePort,
    /// 지금 목록에 있는 모델이다. 고른 모델이 여기에 없으면 Codex 의 기본으로 부른다.
    pub models: &'a [ModelChoice],
    pub now: &'a (dyn Fn() -> i64 + Send + Sync),
}

impl PlanService<'_> {
    /// 일마다 한 곳에서만 부른다: 답이 없는 `Thrown` 시도는 부르던 것이 꺼진 것으로 본다. 몇 번 불러도, 중간에 꺼져도 같은
    /// 시도를 두 번 부르지 않는다.
    pub fn step(&self, work_id: &str, cancel: &AtomicBool) -> Result<Step> {
        let now = read(self.ledger(), work_id)?;
        // 읽지 못한 설정으로 부르지 않는다. 꺼진 것과 다르므로 다시 부르게 알린다.
        let codex_on = self.settings.try_load()?.allows(Engine::Codex, None);
        if now.work.stage != WorkStage::Deciding || !codex_on || cancelled(cancel) {
            return Ok(Step::Idle);
        }
        // 부른 적이 없는 일은 기획을 켜기 전에 적어만 둔 것이다. 사람이 다시 말할 때 시작한다.
        let Some(last) = now.attempts.iter().rev().find(|it| plans(it)) else {
            return Ok(Step::Idle);
        };
        match last.state {
            AttemptState::Sending => self.call(&now, last, cancel),
            AttemptState::Passed if last.role == Role::Explore => {
                self.reserve(&now, None, Role::Plan)
            }
            AttemptState::Passed => self.follow(&now),
            // 끄거나 말이 바뀌어 버린 것이다. 실패로 세지 않는다.
            AttemptState::Dropped => self.reserve(&now, None, last.role),
            // 이미 물었다.
            AttemptState::Failed | AttemptState::Moved => Ok(Step::Idle),
            _ => self.fail(&now, last),
        }
    }

    /// 예산을 센 시도 하나를 부른다. 답은 `SpecialistService` 가 영수증과 함께 적는다.
    fn call(&self, now: &Now, attempt: &Attempt, cancel: &AtomicBool) -> Result<Step> {
        let mut work = now.work.clone();
        // 예약한 뒤에 꺼졌다가 마감이 지나 켜질 수 있다. 횟수는 예약할 때 이미 셌으므로 시각만 본다.
        if (self.now)() >= work.budget.until {
            put_question(&mut work, ABOUT, Some(SPENT.into()));
            return self.save(&mut work, &[closed(attempt, AttemptState::Dropped)]);
        }
        // 아직 부르지 않았으므로 그 사이에 바뀐 문장과 결정을 그대로 받는다.
        if put_question(&mut work, ABOUT, None) || attempt.revision != work.revision {
            let mut attempt = attempt.clone();
            attempt.revision = work.revision;
            return self.save(&mut work, &[attempt]);
        }
        let (facts, paths);
        let input = if attempt.role == Role::Explore {
            let repository = work.repository.as_ref();
            paths = self
                .code
                .paths(repository.context("akra_repository_missing")?)?;
            SpecialistInput::Explore { paths: &paths }
        } else {
            facts = self.facts(now)?;
            SpecialistInput::Plan { facts: &facts }
        };
        let request = SpecialistRequest {
            work_id: &work.id,
            attempt_id: &attempt.id,
            input,
            models: self.models,
        };
        let Err(error) = self.specialist.run(request, cancel, TIMEOUT) else {
            return Ok(Step::Moved);
        };
        let latest = read(self.ledger(), &work.id)?;
        let stored = latest.attempts.iter().find(|it| it.id == attempt.id);
        let stored = stored.context("akra_attempt_missing")?;
        match stored.state {
            AttemptState::Sending if latest.work.version == work.version => Err(error),
            AttemptState::Thrown if cancelled(cancel) => {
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
            for found in &explored.findings {
                if !paths.contains(&found.source) {
                    paths.push(found.source.clone());
                }
            }
        }
        let Some(repository) = now.work.repository.as_ref().filter(|_| !paths.is_empty()) else {
            return Ok(Vec::new());
        };
        let files = self.code.read(repository, &paths)?.into_iter();
        let facts = files.map(|file| Finding {
            id: file.path.clone(),
            text: file.text,
            source: file.path,
        });
        Ok(facts.collect())
    }

    /// 기획이 끝났다. 사람을 기다리는 물음이 있어도 조사할 것이 있으면 이어서 조사한다.
    fn follow(&self, now: &Now) -> Result<Step> {
        let looked = |decision: &Decision| {
            let mut explored = now.attempts.iter().filter(|it| explored(it));
            now.work.repository.is_none() || explored.any(|it| it.revision >= decision.revision)
        };
        let mut open = now.work.decisions.iter().filter(|it| researching(it));
        if open.clone().any(looked) {
            // 찾아 보고도 답하지 못한 것은 사람에게 묻는다. 같은 것을 다시 찾지 않는다.
            let mut work = now.work.clone();
            let unknown = work.decisions.iter_mut();
            for decision in unknown.filter(|it| researching(it) && looked(it)) {
                decision.by = DecidedBy::Person;
                let asked = question(&decision.id, &decision.ask, Vec::new());
                work.questions.push(asked);
            }
            return self.save(&mut work, &[]);
        }
        if open.next().is_some() {
            return self.reserve(now, None, Role::Explore);
        }
        // 사람을 기다리거나, 모두 정했다. 정한 뒤의 쪼개기는 다음 조각이다 (#4451).
        Ok(Step::Idle)
    }

    /// 부르고 답을 적지 못했다: 모양이 틀렸거나, 끊겼거나, 그 사이에 말이 바뀌었다.
    fn fail(&self, now: &Now, attempt: &Attempt) -> Result<Step> {
        let retried = now.attempts.iter().any(|it| {
            it.state == AttemptState::Failed
                && it.role == attempt.role
                && it.revision == attempt.revision
        });
        let progress = Progress {
            now: (self.now)(),
            retried,
            ..Progress::default()
        };
        match next(&now.work, attempt, None, &progress) {
            Next::Ignore => self.close(&now.work, attempt, AttemptState::Dropped),
            Next::RetryFresh(role) => self.reserve(now, Some(attempt), role),
            _ => {
                let mut work = now.work.clone();
                let why = if work.budget.can_send(progress.now) {
                    TWICE
                } else {
                    SPENT
                };
                put_question(&mut work, ABOUT, Some(why.into()));
                self.save(&mut work, &[closed(attempt, AttemptState::Failed)])
            }
        }
    }

    /// 예산을 세고 새 시도를 적는다. 부르는 것은 다음 `step` 이다. 실패한 시도는 같은 쓰기에서 닫는다.
    fn reserve(&self, now: &Now, failed: Option<&Attempt>, role: Role) -> Result<Step> {
        let mut work = now.work.clone();
        let at = (self.now)();
        if !work.budget.reserve_send(at) {
            return if put_question(&mut work, ABOUT, Some(SPENT.into())) {
                self.save(&mut work, &[])
            } else {
                Ok(Step::Idle)
            };
        }
        put_question(&mut work, ABOUT, None);
        let mut attempts: Vec<Attempt> = failed
            .map(|it| closed(it, AttemptState::Failed))
            .into_iter()
            .collect();
        attempts.push(Attempt {
            id: format!("{}/plan/{}", work.id, now.attempts.len()),
            work_id: work.id.clone(),
            chunk_id: None,
            role,
            engine: Engine::Codex,
            model: self.settings.load().plan,
            revision: work.revision,
            started_at: at,
            state: AttemptState::Sending,
            throw: None,
            candidates: Vec::new(),
            linked: None,
            findings: Vec::new(),
            observation: None,
        });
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

fn plans(attempt: &Attempt) -> bool {
    attempt.chunk_id.is_none() && matches!(attempt.role, Role::Plan | Role::Explore)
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
