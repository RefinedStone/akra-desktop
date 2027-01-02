//! Akra 의 순환이다 (plan 65 §4.2, D2 §6, C4, #4449): 장부를 읽고 다음 하나만 한다. 순서를 모델에게 묻지 않는다.
//! `ReviewPolicy::enabled` 일 때만 돈다. 한 일은 장부의 시도와 영수증으로만 안다: 중간에 꺼져도 다음 호출이 그 자리에서
//! 잇는다. 네트워크와 모델을 기다린다: async 안에서는 `spawn_blocking` 으로 부른다.
pub(crate) mod admission;
mod question;
mod whole;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};

use super::dot_throw::{
    BorrowError, DATA_HEADER, DotThrowError, FollowUp, MIN_GAP_MS, fix_recorded, locked_past,
    locked_texts, past_piece, shown_title,
};
use super::hand_over::{CODEX_LENT, HandOver, HandOverError, HandOverService};
use super::look::next_deadline;
use super::review::{ReviewOutcome, ReviewRequest, ReviewService};
use super::unclean::{self, Locks, Origins, Projects, Unclean, may_hold, shown_by};
use crate::application::port::inbound::project_context_port::{
    LendResponse, ProjectContextError, ProjectContextPort,
};
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, WorkChange,
};
use crate::application::port::outbound::github_pr_validation_port::GithubPrMergeState;
use crate::application::port::outbound::github_pull_request_port::{
    GithubPullRequestMergeOutcome as Merge, GithubPullRequestObservation, GithubRequiredCheck,
    GithubRequiredCheckStatus,
};
use crate::domain::akra_work::attempt::{
    Attempt, AttemptState, MessageKind, PullRef, Receipt, ReceiptResult, ReceiptTarget,
    RepairIntegrationProof, Role,
};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::next::{Next, Progress, after_merge, next};
use crate::domain::akra_work::pull_facts::PullContextRejection;
use crate::domain::akra_work::pull_merge::{
    PullMergeDecision, PullMergeRejection, RequiredCheckStatus, SensitiveChange,
};
use crate::domain::akra_work::{
    Chunk, ChunkState, Decision, Question, QuestionOption, Work, WorkStage,
};
use crate::domain::github_review::GithubPullRequestTarget;

/// 같은 PR 을 고치게 하는 횟수이다 (D2 §6).
const MAX_FIXES: u32 = 2;
/// 마지막으로 말한 뒤에 dot 을 기다리는 시간이다. 마지막 보기 마감 (D2 §5) 과 같다.
const DOT_PATIENCE_MS: i64 = 45 * 60_000;
/// 사건이 오지 않는 것 (Codex 의 실행, 바뀐 base 의 CI) 을 다시 보는 간격이다.
const RECHECK_MS: i64 = 5 * 60_000;
const REVIEW_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const REVIEW_TIMEOUT_MS: i64 = 10 * 60_000;
const READ_TRIES: usize = 8;
/// 검토할 변경에 빌려준 글이 있거나, 있는지 확인할 수 없다.
const LOCKED_CHANGE: &str = "변경에 잠기거나 잊은 프로젝트의 글이 들어 있거나 들어 있는지 확인할 수 없어 검토를 멈췄으니, 변경에서 그 글을 빼거나 맥락을 켜 주세요. 잊은 프로젝트의 글이면 직접 보고 말씀해 주세요.";
/// 조각이 아니라 일 전체에 대한 물음이다.
pub(super) const WHOLE: &str = "whole";
/// 예산이 끝나 멈춘 물음이다. 이것에만 이어서 하는 선택지가 있다.
pub(super) const SPENT: &str =
    "맡길 수 있는 횟수나 시간이 끝나 멈췄습니다. 이어서 할지 말씀해 주세요.";
pub(super) const MORE: &str = "more";

pub struct CycleService<'a> {
    pub review: ReviewService<'a>,
    /// `review` 와 같은 장부로 만든 것이다. 던지는 것도 이것의 `dots` 로 한다.
    pub codex: HandOverService<'a>,
    pub now: &'a (dyn Fn() -> i64 + Send + Sync),
    pub unchanged: &'a Unchanged<'a>,
}

/// 밖으로 나가는 일 (검토, 합치기, 던지기, 넘기기) 의 바로 앞에서 부른다. 일의 폴더가 아직 그 저장소인지 본다. 검토하고 합칠
/// 시도를 주면 그것이 조각의 지금 시도이고 던진 계정이 지금 계정인지도 본다. 읽지 못하면 오류이다: 바뀌었다고 하지 않는다.
pub type Unchanged<'a> = dyn Fn(Option<&Attempt>) -> Result<bool> + Send + Sync + 'a;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// 할 것이 없거나 다른 사건을 기다린다.
    Idle,
    /// 하나를 했다. 바로 다시 부른다.
    Moved,
    /// 이 시각 뒤에 다시 부른다. 그 전에 사건이 오면 먼저 불러도 된다.
    Again { at: i64 },
    /// 사람에게 물을 것을 장부에 적었다.
    AskPerson,
}

/// 한 조각에서 정한 것이다. 물음은 `step` 이 장부에 적는다.
enum Act {
    Wait,
    Moved,
    Again(i64),
    Ask(String),
    Permission(Box<Question>),
}

impl From<BorrowError> for Act {
    fn from(error: BorrowError) -> Self {
        match error {
            BorrowError::Ask(question) => Self::Permission(question),
            BorrowError::Required => {
                Self::Ask("지켜야 할 결정이 잠긴 프로젝트의 것이라 맡기지 않았으니, 직접 하시거나 그 결정 없이 새로 말씀해 주세요.".into())
            }
            BorrowError::LockedText => {
                Self::Ask("할 일에 잠긴 프로젝트의 글이 들어 있거나, 잠기거나 잊은 프로젝트의 글이 있는지 확인할 수 없어 맡기지 않았으니, 잠금을 풀거나 맥락을 켜거나 그 글을 빼고 다시 말씀해 주세요.".into())
            }
            BorrowError::Unavailable => {
                Self::Ask("보낼 자료를 확인하거나 기록하지 못해 맡기지 않았습니다.".into())
            }
        }
    }
}

/// 장부의 한 판이다.
pub(super) struct Now {
    pub work: Work,
    pub attempts: Vec<Attempt>,
    pub receipts: Vec<Receipt>,
}

/// 만든 시도와 그 PR 이다.
struct Built<'a> {
    now: &'a Now,
    chunk: &'a Chunk,
    builder: &'a Attempt,
    pull: &'a PullRef,
}

// 검토의 키를 만들 때와 실제 요청을 만들 때 같은 보호 규칙을 쓴다. 동기 step 안에서만
// 해당 일의 맥락을 볼 수 있다. 다른 순환이나 기획, 다음 실행으로 허락을 이어 주지 않는다.
tokio::task_local! {
    static REVIEW_CONTEXT: ReviewContext;
}

struct ReviewContext {
    work_id: String,
    port: Option<Arc<dyn ProjectContextPort>>,
    /// 답을 본 시도를 찾는다.
    attempts: Vec<Attempt>,
    builders: Vec<String>,
    /// 사람이 잠긴 자료를 허락해서 보낸 시도와 그 프로젝트이다. 옛 장부의 시도이면 허락했는지, 어느 것인지 모른다.
    granted: Vec<(String, Option<String>)>,
    /// 지난 답을 그대로 쓰는 결정이다.
    past: Vec<Decision>,
    /// 이 일의 봇들과 만든 시도가 본, 이 실행을 시작할 때 열려 있던 프로젝트이다. 잠금을 읽지 못했으면 없다.
    seen: Option<Projects>,
}

impl ReviewContext {
    fn new(now: &Now, port: Option<Arc<dyn ProjectContextPort>>) -> Self {
        let mut builders = Vec::new();
        let mut granted = Vec::new();
        let mut seen = Origins::of(&now.work, &now.attempts).into_all();
        // 고치거나 넘긴 뒤에도 앞 시도의 코드가 남는다. 닫힌 시도까지 전부 본다.
        let builds = now.attempts.iter().filter(|a| a.role == Role::Build);
        builders.extend(builds.map(|attempt| attempt.id.clone()));
        for attempt in unclean::builders(&now.attempts) {
            seen.append(&mut may_hold(attempt));
            match &attempt.granted_projects {
                Some(projects) => {
                    let projects = projects.iter().cloned();
                    granted.extend(projects.map(|project| (attempt.id.clone(), Some(project))));
                }
                None if was_lent(attempt) => granted.push((attempt.id.clone(), None)),
                None => {}
            }
        }
        let decisions = now.work.decisions.iter();
        // 옛 장부의 Codex 의 시도에는 빌려준 것이 적혀 있지 않다. 맥락의 장부에는 있다.
        let lends = match &port {
            Some(port) if !builders.is_empty() => port.lends(&builders),
            _ => Ok(LendResponse::default()),
        };
        // 장부를 읽지 못한 것은 빌려준 것이 없는 것이 아니다.
        let unread = matches!(&lends, Err(error) if *error != ProjectContextError::Disabled);
        for lend in lends.into_iter().flat_map(|it| it.lends) {
            seen.extend(shown_by(&lend.piece.project_id, &lend.piece.piece_id));
        }
        let locks = Locks::new(port.as_deref());
        let read = !unread && (seen.is_empty() || locks.projects().is_ok());
        Self {
            seen: read.then(|| locks.open(seen)),
            work_id: now.work.id.clone(),
            port,
            attempts: now.attempts.clone(),
            builders,
            granted,
            past: decisions
                .filter(|decision| past_piece(decision).is_some())
                .cloned()
                .collect(),
        }
    }

    /// 검토에 넘어가면 안 되는 글이다. 맥락을 쓰지 않는 일이면 없다. `of_change` 이면 만든 변경을 넘긴다.
    fn locked_texts(&self, of_change: bool) -> Result<Option<Vec<String>>> {
        let port = self.port.as_deref();
        let enabled = port.map_or(Ok(false), |port| port.status().map(|it| it.enabled))?;
        let lends = match port {
            Some(port) if enabled => port.lends(&self.builders)?.lends,
            _ => Vec::new(),
        };
        // 껐거나 잊어서 기록을 확인할 수 없으면, 허락해서 보낸 잠긴 글이 없는 척하지 않는다.
        let recorded = |(attempt, project): &(String, Option<String>)| {
            let mut lends = lends.iter().filter(|it| it.attempt_id == *attempt);
            lends.any(|it| project.as_ref().is_none_or(|id| *id == it.piece.project_id))
        };
        anyhow::ensure!(
            self.granted.iter().all(recorded),
            super::prompt::ProtectedInput
        );
        // 열려 있을 때 빌려준 것도, 지금 보일 수 없으면 기록에서 그 글을 읽을 수 있어야 한다 (#4732).
        let locks = Locks::new(port);
        for attempt in unclean::builders(&self.attempts).filter(|_| of_change) {
            let lost = locks.lost(attempt, &lends, None)?;
            anyhow::ensure!(!lost, super::prompt::ProtectedInput);
        }
        let Some(port) = port.filter(|_| enabled || !self.past.is_empty()) else {
            return Ok(None);
        };
        let mut texts = locked_texts(port, lends)?;
        let past = locked_past(port, self.past.iter())?;
        texts.extend(
            past.into_iter()
                .filter_map(|decision| decision.answer.clone()),
        );
        Ok(Some(texts))
    }
}

/// 자료를 붙여 보낸 시도이다. 표시 (`granted_projects`) 가 없는 옛 장부에서 알아본다.
fn was_lent(attempt: &Attempt) -> bool {
    let first = attempt.throw.as_ref().and_then(|it| it.messages.first());
    attempt.id.ends_with(CODEX_LENT) || first.is_some_and(|it| it.text.contains(DATA_HEADER))
}

/// 순환이 부르는 봇에게 보낼 글이 나온 프로젝트이다. 보내기 바로 앞에서 다시 본다 (#4704). 읽지 못했으면 오류이다: 부르는 쪽은
/// 아무것도 적지 않고, 호스트가 쉬었다가 다시 부르며 사람에게 알린다.
pub(super) fn seen() -> Result<(Projects, Option<Arc<dyn ProjectContextPort>>)> {
    REVIEW_CONTEXT
        .try_with(|ctx| Some((ctx.seen.clone()?, ctx.port.clone())))
        .unwrap_or_else(|_| Some(Default::default()))
        .context("akra_project_locks_unread")
}

/// 지금 보일 수 없는 답을 본 봇의 글이다. 검토에서 뺀다. 시도를 적기 앞에서도 부르므로, 본 것을 다 읽지 못했으면 여기서 멈춘다.
pub(super) fn unclean(work: &Work) -> Result<Unclean> {
    seen()?;
    REVIEW_CONTEXT
        .try_with(|ctx| Ok(Locks::new(ctx.port.as_deref()).unclean(work, &ctx.attempts)?))
        .unwrap_or_else(|_| Ok(Unclean::default()))
}

/// 있으면 맥락을 쓰는 일의 검토이다: 만든 봇의 설명과 빌린 조각을 빼고, 여기 있는 잠긴 글이 들어가면 멈춘다. 만든 변경을 넘기는데
/// (`of_change`) 그 안에 무엇이 있을지 모르면 여기서 멈춘다.
pub(super) fn review_materials(work: &Work, of_change: bool) -> Result<Option<Vec<String>>> {
    let locked = REVIEW_CONTEXT
        .try_with(|ctx| {
            anyhow::ensure!(ctx.work_id == work.id, super::prompt::ProtectedInput);
            ctx.locked_texts(of_change)
        })
        .unwrap_or(Ok(None))?;
    // 꺼도, 잊어도, 보기만 하고 빌리지 않았어도 맥락을 쓴 일이다.
    let used = REVIEW_CONTEXT.try_with(|ctx| {
        !Origins::of(work, &ctx.attempts).is_empty() || ctx.attempts.iter().any(was_lent)
    });
    let borrowed = work.decisions.iter().any(|d| d.borrowed.is_some());
    Ok(locked.or_else(|| (borrowed || used.unwrap_or(false)).then(Vec::new)))
}

impl CycleService<'_> {
    /// 장부를 읽고 다음 하나만 한다. 몇 번 불러도, 중간에 꺼져도 같은 일을 두 번 하지 않는다. `Err` 이면 장부나 밖을 읽지
    /// 못한 것이고, 적은 것은 그대로이다.
    pub fn step(&self, work_id: &str, cancel: &AtomicBool) -> Result<Step> {
        let now = self.read(work_id)?;
        if !self.review.policy.enabled || cancelled(cancel) || thrown_by_person(&now.work) {
            return Ok(Step::Idle);
        }
        let context = ReviewContext::new(&now, self.codex.dots.project_context().cloned());
        REVIEW_CONTEXT.sync_scope(context, || match now.work.stage {
            // `PlanService` 가 한다.
            WorkStage::Deciding => Ok(Step::Idle),
            WorkStage::Done | WorkStage::Stopped => close_rest(
                self.ledger(),
                &now.work,
                &now.attempts,
                Some(self.codex.kernel),
                (self.now)(),
            ),
            WorkStage::Checking => {
                let act = self.check_whole(&now, cancel)?;
                self.answer(work_id, WHOLE, act, cancel)
            }
            WorkStage::Doing => self.build(&now, cancel),
        })
    }

    /// 조각마다 다음을 보고 처음 한 것에서 멈춘다. 묻거나 기다리는 조각은 다른 조각을 막지 않는다.
    fn build(&self, now: &Now, cancel: &AtomicBool) -> Result<Step> {
        let work = &now.work;
        if let Some(why) = self.halted(work) {
            return self.answer(&work.id, WHOLE, Act::Ask(why.into()), cancel);
        }
        let sha = now.merged_sha().unwrap_or_default();
        let ready = match after_merge(work, sha, (self.now)()) {
            Next::Review(_) => {
                let mut work = work.clone();
                work.stage = WorkStage::Checking;
                self.write(&mut work, WorkChange::default())?;
                return Ok(Step::Moved);
            }
            Next::Build(ids) => ids,
            _ if work.chunks.iter().any(|chunk| is_running(chunk.state)) => Vec::new(),
            _ => {
                let why = "남은 일 조각을 시작할 수 없습니다. 어떻게 할지 말씀해 주세요.";
                return self.answer(&work.id, WHOLE, Act::Ask(why.into()), cancel);
            }
        };
        let mut soonest: Option<i64> = None;
        let mut blocked = None;
        for chunk in &work.chunks {
            let act = if is_running(chunk.state) {
                self.follow(now, chunk, cancel)
            } else if blocked.is_none() && ready.contains(&chunk.id) {
                self.throw(work, chunk)
            } else {
                continue;
            };
            // 같은 일의 뒤 조각이 이미 이 자리를 쓰고 있을 수 있다. 그 끝은 계속 본다.
            let act = match act {
                Err(error) if admission::full(&error) => {
                    blocked = Some(error);
                    continue;
                }
                result => result?,
            };
            // 어느 조각의 물음인지 보인다.
            let act = match act {
                Act::Ask(why) => {
                    let sources = self.codex.dots.sources(work, chunk, false);
                    let title = shown_title(work, chunk, !sources.is_ok_and(|it| it.is_empty()));
                    Act::Ask(format!("\"{title}\": {why}"))
                }
                act => act,
            };
            match self.answer(&work.id, &chunk.id, act, cancel)? {
                Step::Idle => {}
                Step::Again { at } => soonest = Some(soonest.map_or(at, |known| known.min(at))),
                step => return Ok(step),
            }
        }
        if let Some(error) = blocked {
            return Err(match soonest {
                Some(at) => error.context(admission::RetryAt(at)),
                None => error,
            });
        }
        // 앞에서 멈춘 까닭 (예산, 설정) 이 없어졌으면 그 물음을 지운다.
        let rest = soonest.map_or(Act::Wait, Act::Again);
        self.answer(&work.id, WHOLE, rest, cancel)
    }

    /// 저장소나 계정이 바뀌었으면 밖으로 나가지 않고 묻는다.
    fn barred(&self, builder: Option<&Attempt>) -> Result<Option<Act>> {
        let why =
            "일의 폴더나 로그인한 계정이 바뀌어 멈췄습니다. 되돌리거나 어떻게 할지 말씀해 주세요.";
        Ok((!(self.unchanged)(builder)?).then(|| Act::Ask(why.into())))
    }

    fn throw(&self, work: &Work, chunk: &Chunk) -> Result<Act> {
        if let Some(barred) = self.barred(None)? {
            return Ok(barred);
        }
        // 결정이 바뀌면 같은 조각이 새 버전으로 다시 온다.
        let attempt_id = format!("{}/{}/dot", chunk.id, chunk.revision);
        match self.codex.dots.throw(&work.id, &chunk.id, &attempt_id) {
            Err(DotThrowError::Context(error)) => Ok(error.into()),
            Ok(thrown) if !thrown.state.is_closed() => Ok(Act::Moved),
            Err(DotThrowError::TooSoon { ready_at }) => Ok(Act::Again(ready_at)),
            Err(DotThrowError::TooManyOpen) => Ok(Act::Again((self.now)() + MIN_GAP_MS)),
            // 그 사이에 바뀌었다. 다시 읽고 정한다.
            Err(
                DotThrowError::WorkEnded
                | DotThrowError::ChunkTaken
                | DotThrowError::AttemptTaken
                | DotThrowError::Store(AkraWorkStoreError::Stale),
            ) => Ok(Act::Moved),
            Err(DotThrowError::Store(error)) => Err(error.into()),
            // 보내지 않은 것이 분명하다.
            Ok(_) => self.hand_over(&work.id, &chunk.id),
            Err(error) => {
                tracing::info!(%error, chunk = %chunk.id, "the dot does not take the work");
                self.hand_over(&work.id, &chunk.id)
            }
        }
    }

    fn hand_over(&self, work_id: &str, chunk_id: &str) -> Result<Act> {
        if chunk_id.contains("/watch/") {
            return Ok(Act::Ask(
                "허용한 DOTS에 보낼 수 없어 수정을 중단했습니다.".into(),
            ));
        }
        if let Some(barred) = self.barred(None)? {
            return Ok(barred);
        }
        self.handed(self.codex.start(work_id, chunk_id, (self.now)()))
    }

    fn handed(&self, outcome: Result<HandOver, HandOverError>) -> Result<Act> {
        match outcome {
            Err(HandOverError::Context(error)) => Ok(error.into()),
            Err(HandOverError::LockedTitle) => Ok(BorrowError::LockedText.into()),
            Ok(HandOver::Going(_)) => Ok(Act::Moved),
            Ok(HandOver::Unknown { detail }) => {
                tracing::warn!(%detail, "the kernel may not have the work yet");
                Ok(Act::Again((self.now)() + MIN_GAP_MS))
            }
            Ok(HandOver::Failed(receipt)) => Ok(Act::Ask(receipt.line)),
            // 예산과 설정은 다음 호출이 처음에 보고 묻는다.
            Err(
                HandOverError::WorkEnded
                | HandOverError::BudgetSpent
                | HandOverError::CodexOff
                | HandOverError::Store(AkraWorkStoreError::Stale),
            ) => Ok(Act::Moved),
            Err(HandOverError::Store(error)) => Err(error.into()),
            Err(HandOverError::Kernel(error)) => Err(error),
            Err(error) => {
                tracing::warn!(%error, "the work is not handed over to Codex");
                let why = "이 조각을 Codex 에게 맡기지 못했습니다. 어떻게 할지 말씀해 주세요.";
                Ok(Act::Ask(why.into()))
            }
        }
    }

    /// 도는 조각 하나의 다음이다 (D2 §6 의 표).
    fn follow(&self, now: &Now, chunk: &Chunk, cancel: &AtomicBool) -> Result<Act> {
        let builder = chunk.attempt_id.as_deref().and_then(|id| now.attempt(id));
        let builder = builder.context("akra_attempt_missing")?;
        if builder.engine == Engine::Codex && builder.linked.is_none() {
            // kernel 이 모르면 다시 보낸다.
            if let Some(barred) = self.barred(None)? {
                return Ok(barred);
            }
            return match self.codex.look(&now.work.id, &chunk.id, (self.now)()) {
                Ok(HandOver::Going(seen)) if seen.linked.is_none() => {
                    Ok(self.wait_for_look(builder))
                }
                looked => self.handed(looked),
            };
        }
        if let Some(throw) = &builder.throw {
            // 재촉을 보내지 못한 것은 dot 이 일하지 않는다는 뜻이 아니다.
            if throw
                .messages
                .last()
                .is_some_and(|last| last.not_sent && last.kind != MessageKind::Nudge)
            {
                return self.hand_over(&now.work.id, &chunk.id);
            }
            // 말한 뒤에 아직 보지 않았다. 있는 영수증은 말하기 전의 것이다.
            if matches!(builder.state, AttemptState::Again | AttemptState::Quiet) {
                // 재촉한 뒤에도 그 앞의 물음은 읽는다.
                if builder.linked.is_none()
                    && let Some(asked) = self.dot_asks(now, chunk, builder, cancel)?
                {
                    return Ok(asked);
                }
                return self.wait_for_dot(now, chunk, builder);
            }
        }
        let Some(receipt) = now.receipt(&builder.id) else {
            return Ok(self.wait_for_look(builder));
        };
        let target = receipt.target.as_ref().and(chunk.pull.clone());
        let target = target.map(|pull| ReceiptTarget::Pull { pull });
        let progress = Progress {
            now: (self.now)(),
            target: target.as_ref(),
            // 방 하나에 여러 일의 말이 섞여 같은 영수증이 몇 분에 여럿 쌓인다. 영수증의 수로 "바뀌지 않았다" 를 세지
            // 않는다 (#4448 의 실제 dot).
            consecutive_unchanged: 0,
            ..Progress::default()
        };
        let action = next(&now.work, builder, Some(receipt), &progress);
        let linked = builder.linked.as_ref().map(|linked| &linked.pull);
        let built = |pull| Built {
            now,
            chunk,
            builder,
            pull,
        };
        match (action, linked) {
            (Next::Review(_), Some(pull)) => self.review(&built(pull), cancel),
            // Codex 의 시도에는 던지기의 다음이 없어 표가 다시 시키기로 답한다.
            (Next::FollowThrow(_) | Next::RetryFresh(_), Some(pull))
                if receipt.result == ReceiptResult::Fix =>
            {
                self.fix_checks(&built(pull), cancel)
            }
            // dot 은 바로 답하고 뒤에서 일한다. 마지막 마감까지 본 뒤에만 넘긴다. 물음은 C2 가 한다: 마감이 다 지났는데
            // 물은 것도 물을 것도 없으면 물음을 보내지 못한 것이다.
            (
                Next::FollowThrow(
                    ReceiptResult::Quiet | ReceiptResult::NoPull | ReceiptResult::Unlinked,
                ),
                _,
            ) => {
                if let Some(asked) = self.dot_asks(now, chunk, builder, cancel)? {
                    Ok(asked)
                } else if will_look(builder, progress.now) || will_ask(builder) {
                    Ok(Act::Wait)
                } else {
                    self.hand_over(&now.work.id, &chunk.id)
                }
            }
            // dot 이 스스로 합쳤으면 C2 는 "모름" 이라고 적는다.
            (Next::Wait, Some(pull)) => {
                let built = built(pull);
                let read = self.read_pull(&built)?;
                if let Some(merged) = self.merged_outside(&built, &read)? {
                    return Ok(merged);
                }
                if receipt.result == ReceiptResult::Pending && !will_look(builder, progress.now) {
                    return self.follow_checks(&built, &read, cancel);
                }
                Ok(self.wait_for_look(builder))
            }
            (Next::Wait | Next::Ignore, _) => Ok(self.wait_for_look(builder)),
            _ => Ok(Act::Ask(receipt.line.clone())),
        }
    }

    /// 결과를 아직 모른다. C2 가 볼 마감이 남았으면 그것을, 없으면 정한 시간만큼 다시 보고, 그래도 모르면 묻는다: 말없이
    /// 멈추지 않는다. Codex 의 시도는 예산의 마감까지 다시 본다.
    fn wait_for_look(&self, builder: &Attempt) -> Act {
        let clock = (self.now)();
        if will_look(builder, clock) {
            Act::Wait
        } else if builder.throw.is_none() || clock < silent_until(builder) {
            Act::Again(clock + RECHECK_MS)
        } else {
            Act::Ask("맡긴 일의 결과를 확인하지 못했습니다. 직접 보고 알려 주세요.".into())
        }
    }

    /// 지금 GitHub 의 CI 로 정한다: 실패는 고치게 하고, 모두 통과했으면 검토한다. 아직 모르면 `wait_for_look` 의 기한까지
    /// 기다린다. 합쳐도 되는지는 `ReviewService` 가 다시 정한다.
    fn follow_checks(
        &self,
        built: &Built<'_>,
        read: &GithubPullRequestObservation,
        cancel: &AtomicBool,
    ) -> Result<Act> {
        use GithubRequiredCheckStatus::{Failed, Passed, Skipped};
        let checks = match &read.required_checks {
            Ok(required) if read.pull_request.head_sha.as_str() == built.pull.head_sha => {
                &required.checks
            }
            _ => return Ok(self.wait_for_look(built.builder)),
        };
        let failed = checks.iter().filter(|check| check.status == Failed);
        let failed: Vec<&str> = failed.map(|check| check.name.as_str()).collect();
        if !failed.is_empty() {
            let number = built.pull.number;
            let seen = format!("PR #{number}, CI 실패: {}", failed.join(", "));
            return self.fix(built, &seen);
        }
        let passed = |check: &GithubRequiredCheck| matches!(check.status, Passed | Skipped);
        if checks.iter().all(passed) {
            self.review(built, cancel)
        } else {
            Ok(self.wait_for_look(built.builder))
        }
    }

    /// 말한 뒤에 본 것이 없다. C2 가 볼 마감이 남았으면 그것을, 없으면 마지막 말 뒤로 더 기다린 뒤에 넘긴다.
    fn wait_for_dot(&self, now: &Now, chunk: &Chunk, builder: &Attempt) -> Result<Act> {
        let clock = (self.now)();
        if will_look(builder, clock) {
            return Ok(Act::Wait);
        }
        let until = silent_until(builder);
        if clock < until {
            return Ok(Act::Again(until));
        }
        if let Some(linked) = &builder.linked {
            let built = Built {
                now,
                chunk,
                builder,
                pull: &linked.pull,
            };
            // 말없이 올린 커밋이 있으면 버리지 않는다.
            if let Some(changed) = self.changed_outside(&built, &self.read_pull(&built)?)? {
                return Ok(changed);
            }
        }
        self.hand_over(&now.work.id, &chunk.id)
    }

    /// 만들지 않은 봇이 검토하고, 통과하면 합친다. 합치기 직전의 SHA 는 `ReviewService` 가 다시 읽는다.
    fn review(&self, built: &Built<'_>, cancel: &AtomicBool) -> Result<Act> {
        let (work, chunk) = (&built.now.work, built.chunk);
        // 고쳐 달라고 한 커밋이면 아직 고치는 중이다.
        if chunk.state != ChunkState::Checking && !fix_recorded(built.builder, &built.pull.head_sha)
        {
            self.mark(&work.id, &chunk.id, ChunkState::Checking, None)?;
            return Ok(Act::Moved);
        }
        if let Some(barred) = self.barred(Some(built.builder))? {
            return Ok(barred);
        }
        let number = built.pull.number;
        if let Some(refusal) = self.review.blocked_repair(work, built.builder) {
            // Read only: a person may have integrated the blocked repair.
            // Never replay the rejected merge or reserve another review.
            if let Some(merged) = self.merged_outside(built, &self.read_pull(built)?)? {
                return Ok(merged);
            }
            return Ok(Act::Ask(blocked_line(
                number,
                repair_refusal_line(&refusal),
            )));
        }
        let request = ReviewRequest {
            work_id: &work.id,
            builder_id: &built.builder.id,
            target: &GithubPullRequestTarget::new(&work.project, number),
            pull_fixes: built.fixes(),
        };
        let unchanged = || (self.unchanged)(Some(built.builder)).unwrap_or(false);
        let reviewed =
            match self
                .review
                .run_guarded(request, cancel, REVIEW_TIMEOUT, self.now, unchanged)
            {
                Err(error) if error.is::<super::prompt::ProtectedInput>() => {
                    return Ok(Act::Ask(LOCKED_CHANGE.into()));
                }
                result => result?,
            };
        match reviewed {
            ReviewOutcome::Merge(Merge::Merged { merge_sha } | Merge::Reconciled { merge_sha }) => {
                self.merged(built, merge_sha.as_str(), None)
            }
            // 우리가 합친 것이 아니다. 다음 호출이 닫힌 PR 을 읽고 어디에 합쳤는지 본다.
            ReviewOutcome::VerifiedRepairMerge { merge_sha, proof } => {
                self.merged(built, merge_sha.as_str(), Some(proof))
            }
            ReviewOutcome::Merge(Merge::AlreadyMerged { .. }) => Ok(Act::Moved),
            ReviewOutcome::Merge(Merge::Unknown) | ReviewOutcome::Next(Next::Wait) => {
                self.wait_for_review(built)
            }
            ReviewOutcome::Merge(Merge::HeadChanged { .. })
            | ReviewOutcome::Blocked(PullMergeDecision::Rejected(
                PullMergeRejection::LinkedHeadChanged,
            )) => self.look_again(built),
            ReviewOutcome::Merge(Merge::AtomicBaseUnsupported) => Ok(Act::Ask(blocked_line(
                number,
                repair_refusal_line(&Merge::AtomicBaseUnsupported),
            ))),
            ReviewOutcome::Merge(refused) => {
                tracing::info!(?refused, number, "the pull request is not merged");
                Ok(Act::Ask(blocked_line(
                    number,
                    "저장소가 합치기를 막았습니다",
                )))
            }
            ReviewOutcome::CheckPatch(found) => {
                tracing::info!(?found, number, "the pull request needs a person");
                Ok(Act::Ask(blocked_line(number, &found.reason())))
            }
            ReviewOutcome::Blocked(decision) => self.blocked(built, &decision),
            ReviewOutcome::Next(Next::RetryFresh(_)) => Ok(Act::Moved),
            // 검토하는 사이에 장부가 바뀌었다.
            ReviewOutcome::Next(Next::Ignore) => Ok(Act::Again((self.now)() + MIN_GAP_MS)),
            ReviewOutcome::Next(action) => self.judged(built, &action, cancel),
        }
    }

    fn blocked(&self, built: &Built<'_>, decision: &PullMergeDecision) -> Result<Act> {
        use PullMergeRejection as Reject;
        let number = built.pull.number;
        let why = match decision {
            PullMergeDecision::NeedsPerson(change) => sensitive(*change),
            PullMergeDecision::Rejected(Reject::Context(PullContextRejection::PullNotOpen)) => {
                let merged = self.merged_outside(built, &self.read_pull(built)?)?;
                let closed = || Act::Ask(blocked_line(number, "합치지 않고 닫혔습니다"));
                return Ok(merged.unwrap_or_else(closed));
            }
            // base 가 바뀌어 다시 돈 CI 가 실패했다.
            PullMergeDecision::Rejected(Reject::RequiredCheck {
                name,
                status: RequiredCheckStatus::Failed,
            }) => return self.fix(built, &format!("PR #{number}, CI 실패: {name}")),
            PullMergeDecision::Rejected(reason) if unknown_yet(reason) => {
                return Ok(Act::Again((self.now)() + RECHECK_MS));
            }
            PullMergeDecision::Rejected(Reject::Draft) => "초안입니다",
            PullMergeDecision::Rejected(
                Reject::RepositoryRulesBlocked | Reject::PermissionDenied,
            ) => "저장소가 합치기를 막았습니다",
            PullMergeDecision::Rejected(_) | PullMergeDecision::Allowed(_) => {
                "합칠 조건에 맞지 않습니다"
            }
        };
        tracing::info!(?decision, number, "the pull request needs a person");
        Ok(Act::Ask(blocked_line(number, why)))
    }

    /// 합치지 않은 검토이다.
    fn judged(&self, built: &Built<'_>, action: &Next, cancel: &AtomicBool) -> Result<Act> {
        let now = self.read(&built.now.work.id)?;
        if cancelled(cancel) {
            return Ok(Act::Wait);
        }
        // 그 사이에 예산이 끝나거나 Codex 가 꺼졌다. 다음 호출이 묻는다.
        if self.halted(&now.work).is_some() {
            return Ok(Act::Moved);
        }
        match (action, now.verdict(built.pull)) {
            (Next::Build(_) | Next::Resplit(_), Some((review, receipt)))
                if receipt.result == ReceiptResult::Fix =>
            {
                let seen = format!("PR #{}, 검토: {}", built.pull.number, findings(review));
                self.fix(built, &seen)
            }
            (Next::Resplit(_), Some((_, receipt))) => Ok(Act::Ask(receipt.line.clone())),
            _ => {
                let why = blocked_line(built.pull.number, "스스로 검토하지 못했습니다");
                // 검토하는 동안 저장소나 계정이 바뀌었을 수 있다.
                let barred = self.barred(Some(built.builder))?;
                Ok(barred.unwrap_or(Act::Ask(why)))
            }
        }
    }

    /// CI 가 실패했다고 적혔다. 그 사이에 다시 돌았을 수 있으므로 지금 것을 읽는다.
    fn fix_checks(&self, built: &Built<'_>, cancel: &AtomicBool) -> Result<Act> {
        let read = self.read_pull(built)?;
        match self.changed_outside(built, &read)? {
            Some(changed) => Ok(changed),
            None => self.follow_checks(built, &read, cancel),
        }
    }

    /// 본 것을 그대로 적어 다시 시킨다. 두 번까지이고, 그다음은 dot 이면 Codex 에게 넘긴다.
    fn fix(&self, built: &Built<'_>, seen: &str) -> Result<Act> {
        if let Some(barred) = self.barred(None)? {
            return Ok(barred);
        }
        let (work, chunk, builder) = (&built.now.work, built.chunk, built.builder);
        if builder.engine != Engine::Dot {
            if built.fixes() >= MAX_FIXES {
                return Ok(Act::Ask(format!("두 번 고쳤지만 또 걸렸습니다. {seen}")));
            }
            let clock = (self.now)();
            let fixed = self
                .codex
                .fix(&work.id, &chunk.id, &builder.id, built.pull, seen, clock);
            return self.handed(fixed);
        }
        // 이 커밋은 이미 고쳐 달라고 했다. 새 커밋을 기다린다.
        let key = &built.pull.head_sha;
        if fix_recorded(builder, key) {
            return self.wait_for_dot(built.now, chunk, builder);
        }
        if !self.mark(&work.id, &chunk.id, ChunkState::Fixing, Some(seen))? {
            return Ok(Act::Moved);
        }
        if built.fixes() >= MAX_FIXES {
            return self.hand_over(&work.id, &chunk.id);
        }
        match self
            .codex
            .dots
            .follow_up(&work.id, &builder.id, FollowUp::Fix { key, seen })
        {
            Ok(_)
            | Err(
                DotThrowError::WorkEnded
                | DotThrowError::AttemptClosed
                | DotThrowError::AttemptTaken
                | DotThrowError::Store(AkraWorkStoreError::Stale),
            ) => Ok(Act::Moved),
            Err(DotThrowError::TooSoon { ready_at }) => Ok(Act::Again(ready_at)),
            Err(DotThrowError::Store(error)) => Err(error.into()),
            Err(error) => {
                tracing::info!(%error, chunk = %chunk.id, "the dot cannot be told to fix");
                self.hand_over(&work.id, &chunk.id)
            }
        }
    }

    /// 검토를 부르는 중이거나 합쳤는지 모른다. 다시 합치지 않고 PR 이 합쳐졌는지만 본다.
    fn wait_for_review(&self, built: &Built<'_>) -> Result<Act> {
        let now = self.read(&built.now.work.id)?;
        let reviews = now.attempts.iter().filter(|attempt| {
            attempt.role == Role::Review
                && attempt.chunk_id.as_ref() == Some(&built.chunk.id)
                && is_open(attempt.state)
        });
        let started = reviews.map(|attempt| attempt.started_at).max();
        let clock = (self.now)();
        if started.is_none_or(|at| clock <= at + REVIEW_TIMEOUT_MS) {
            return Ok(Act::Again(clock + MIN_GAP_MS));
        }
        let number = built.pull.number;
        Ok(Act::Ask(blocked_line(
            number,
            "합쳤는지 확인하지 못했습니다",
        )))
    }

    /// 검토한 뒤에 새 커밋이 왔다. 앞의 영수증으로 합치지 않고 다시 보게 한다.
    fn look_again(&self, built: &Built<'_>) -> Result<Act> {
        // 검토하는 동안 장부가 바뀌었다.
        let mut now = self.read(&built.now.work.id)?;
        let mut builder = now.attempt(&built.builder.id).cloned();
        let builder = builder.as_mut().context("akra_attempt_missing")?;
        if builder.state.is_closed() {
            return Ok(Act::Moved);
        }
        builder.state = AttemptState::Looking;
        let line = format!("PR #{} 에 새 커밋이 있어 다시 봅니다", built.pull.number);
        let receipt = built.receipt(ReceiptResult::Uncertain, line, None);
        let change = WorkChange {
            attempts: std::slice::from_ref(builder),
            receipt: Some(&receipt),
            said: None,
        };
        self.write(&mut now.work, change)?;
        Ok(Act::Moved)
    }

    /// 다른 쪽이 (dot 이나 사람이) 합쳤거나, 합친 뒤에 적지 못했다. 되돌리지 않는다: 합친 것의 검토가 본다. 이 일의 개발
    /// 브랜치에 합친 것만 끝난 것이다.
    fn merged_outside(
        &self,
        built: &Built<'_>,
        read: &GithubPullRequestObservation,
    ) -> Result<Option<Act>> {
        if read.state != GithubPrMergeState::Merged {
            return Ok(None);
        }
        let (pull, repository) = (&read.pull_request, &built.now.work.repository);
        let ours = pull.repository_id == built.pull.repository_id
            && pull.number == built.pull.number
            && repository
                .as_ref()
                .is_some_and(|repository| repository.base_branch.0 == pull.base_branch);
        let act = match &read.merge_sha {
            _ if !ours => Act::Ask(format!(
                "PR #{} 이 이 일의 개발 브랜치가 아닌 곳에 합쳐졌습니다. 어떻게 할지 말씀해 주세요.",
                built.pull.number
            )),
            Some(sha) => self.merged(built, sha.as_str(), None)?,
            None => Act::Again((self.now)() + RECHECK_MS),
        };
        Ok(Some(act))
    }

    /// 영수증을 적은 뒤에 합쳐졌거나 새 커밋이 왔으면 그것을 적는다.
    fn changed_outside(
        &self,
        built: &Built<'_>,
        read: &GithubPullRequestObservation,
    ) -> Result<Option<Act>> {
        if let Some(merged) = self.merged_outside(built, read)? {
            return Ok(Some(merged));
        }
        let changed = read.pull_request.head_sha.as_str() != built.pull.head_sha;
        changed.then(|| self.look_again(built)).transpose()
    }

    /// 합친 것을 적는다. 합친 SHA 의 순서는 이 영수증에서 읽는다.
    fn merged(
        &self,
        built: &Built<'_>,
        sha: &str,
        repair_proof: Option<RepairIntegrationProof>,
    ) -> Result<Act> {
        let Now {
            mut work, attempts, ..
        } = self.read(&built.now.work.id)?;
        let builder_id = &built.builder.id;
        let current = |chunk: &&mut Chunk| chunk.attempt_id.as_ref() == Some(builder_id);
        let Some(chunk) = work.chunks.iter_mut().find(current) else {
            return Ok(Act::Moved);
        };
        chunk.state = ChunkState::Merged;
        chunk.note = None;
        // Keep the actual successful merge permit with the integrated receipt
        // only if it still belongs to this exact builder and pull. An external
        // or lost-response merge is general integration, not attributed repair.
        let repair_proof = repair_proof.filter(|proof| {
            &proof.pull == built.pull
                && chunk.pull.as_ref() == Some(&proof.pull)
                && attempts.iter().any(|attempt| {
                    attempt.id == *builder_id
                        && attempt.linked.as_ref().map(|linked| &linked.pull) == Some(&proof.pull)
                })
        });
        let mut passed: Vec<Attempt> = attempts
            .into_iter()
            .filter(|attempt| {
                attempt.id == *builder_id
                    || (attempt.role == Role::Review
                        && attempt.chunk_id.as_ref() == Some(&chunk.id)
                        && attempt.state == AttemptState::Looking)
            })
            .collect();
        for attempt in &mut passed {
            attempt.state = AttemptState::Passed;
        }
        let line = format!("PR #{}, 합쳐짐", built.pull.number);
        let target = ReceiptTarget::Integrated {
            sha: sha.into(),
            repair_proof,
        };
        let receipt = built.receipt(ReceiptResult::Done, line, Some(target));
        let change = WorkChange {
            attempts: &passed,
            receipt: Some(&receipt),
            said: None,
        };
        self.write(&mut work, change)?;
        Ok(Act::Moved)
    }

    fn read_pull(&self, built: &Built<'_>) -> Result<GithubPullRequestObservation> {
        let target = GithubPullRequestTarget::new(&built.now.work.project, built.pull.number);
        Ok(self.review.github.read(&target)?)
    }

    /// 새로 부르지 않고 사람에게 물을 까닭이다. 검토할 곳이 없으면 하던 일도 멈춘다 (D2 §7).
    fn halted(&self, work: &Work) -> Option<&'static str> {
        if !work.budget.can_send((self.now)()) {
            return Some(SPENT);
        }
        let codex_on = self.review.settings.load().allows(Engine::Codex, None);
        (!codex_on).then_some("설정에서 Codex 가 꺼져 있어 멈췄습니다. 켜면 이어서 합니다.")
    }

    fn mark(
        &self,
        work_id: &str,
        chunk_id: &str,
        state: ChunkState,
        note: Option<&str>,
    ) -> Result<bool> {
        let mut work = self.read(work_id)?.work;
        let chunk = work.chunks.iter_mut().find(|chunk| chunk.id == chunk_id);
        let chunk = chunk.context("akra_chunk_missing")?;
        if !is_running(chunk.state) {
            return Ok(false);
        }
        chunk.state = state;
        if let Some(note) = note {
            chunk.note = Some(note.into());
        }
        self.write(&mut work, WorkChange::default())
    }

    /// 물을 것이면 한 번 적고, 아니면 까닭이 없어진 물음을 지운다.
    fn answer(&self, work_id: &str, about: &str, act: Act, cancel: &AtomicBool) -> Result<Step> {
        let (step, text) = match act {
            Act::Wait => (Step::Idle, None),
            Act::Moved => (Step::Moved, None),
            Act::Again(at) => (Step::Again { at }, None),
            Act::Ask(_) | Act::Permission(_) if cancelled(cancel) => return Ok(Step::Idle),
            Act::Ask(text) => (Step::AskPerson, Some(text)),
            Act::Permission(question) => return self.ask_permission(work_id, about, *question),
        };
        Ok(match set_question(self.ledger(), work_id, about, text)? {
            Asked::Before if step == Step::AskPerson => Step::Idle,
            Asked::Before | Asked::Written => step,
            Asked::Stale => Step::Moved,
        })
    }

    /// 묻기 전에 읽은 판과 다르면 새로 읽는다. 같은 물음을 거듭 적으면 사람이 고른 답이 늦어질 수 있다.
    fn ask_permission(&self, work_id: &str, about: &str, question: Question) -> Result<Step> {
        let mut work = self.ledger().work(work_id)?.context("akra_work_missing")?;
        if question.id != format!("{work_id}/cycle/{about}/{}", work.version) {
            return Ok(Step::Moved);
        }
        let same = |q: &Question| is_asked(q, work_id, Some(about));
        if work
            .questions
            .iter()
            .any(|q| same(q) && q.options == question.options && q.text == question.text)
        {
            return Ok(Step::Idle);
        }
        work.questions.retain(|q| !same(q));
        work.questions.push(question);
        Ok(if self.write(&mut work, WorkChange::default())? {
            Step::AskPerson
        } else {
            Step::Moved
        })
    }

    /// 그 사이에 다른 쓰기가 있었으면 적지 않고 거짓이다. 다시 불러 처음부터 정한다.
    fn write(&self, work: &mut Work, change: WorkChange<'_>) -> Result<bool> {
        save(self.ledger(), work, change)
    }

    fn read(&self, work_id: &str) -> Result<Now> {
        read(self.ledger(), work_id)
    }

    fn ledger(&self) -> &dyn AkraWorkStorePort {
        self.review.specialist.ledger
    }
}

impl Now {
    pub(super) fn attempt(&self, id: &str) -> Option<&Attempt> {
        self.attempts.iter().find(|attempt| attempt.id == id)
    }

    /// 이 시도의 마지막 영수증이다.
    pub(super) fn receipt(&self, attempt_id: &str) -> Option<&Receipt> {
        let mut receipts = self.receipts.iter().rev();
        receipts.find(|receipt| receipt.attempt_id == attempt_id)
    }

    /// 이 커밋을 본 마지막 검토이다.
    fn verdict(&self, pull: &PullRef) -> Option<(&Attempt, &Receipt)> {
        self.attempts.iter().rev().find_map(|review| {
            let receipt = self.receipt(&review.id)?;
            let seen =
                matches!(&receipt.target, Some(ReceiptTarget::Pull { pull: seen }) if seen == pull);
            (review.role == Role::Review && seen).then_some((review, receipt))
        })
    }

    /// 마지막으로 합친 커밋이다.
    pub(super) fn merged_sha(&self) -> Option<&str> {
        self.receipts.iter().rev().find_map(|receipt| {
            let builder = self.attempt(&receipt.attempt_id)?;
            match &receipt.target {
                Some(ReceiptTarget::Integrated { sha, .. }) if builder.role == Role::Build => {
                    Some(sha.as_str())
                }
                _ => None,
            }
        })
    }
}

impl Built<'_> {
    /// 지금 맡은 곳이 이 조각을 고친 횟수이다. Codex 는 고칠 때마다 새 시도이다.
    fn fixes(&self) -> u32 {
        let count = match &self.builder.throw {
            Some(throw) => {
                let fixes = throw
                    .messages
                    .iter()
                    .filter(|it| it.kind == MessageKind::Fix);
                fixes.count()
            }
            None => {
                let codex = self.now.attempts.iter().filter(|attempt| {
                    attempt.role == Role::Build
                        && attempt.engine == Engine::Codex
                        && attempt.chunk_id == self.builder.chunk_id
                        && attempt.revision == self.builder.revision
                        // 시작하기 전에 거둔 시도는 고친 것이 아니다.
                        && (attempt.state != AttemptState::Moved || attempt.linked.is_some())
                });
                codex.count().saturating_sub(1)
            }
        };
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    fn receipt(
        &self,
        result: ReceiptResult,
        line: String,
        target: Option<ReceiptTarget>,
    ) -> Receipt {
        Receipt {
            attempt_id: self.builder.id.clone(),
            result,
            line,
            refs: Vec::new(),
            touches: vec![self.chunk.id.clone()],
            target,
            revision: self.builder.revision,
        }
    }
}

/// 호스트가 `step` 을 부를 일이다: 조각을 만드는 중이거나, 끝났는데 닫지 않은 시도가 있다.
pub(super) fn needs_step(work: &Work, attempts: &[Attempt]) -> bool {
    let open = |attempt: &Attempt| attempt.work_id == work.id && is_open(attempt.state);
    !thrown_by_person(work)
        && match work.stage {
            WorkStage::Deciding => false,
            WorkStage::Doing | WorkStage::Checking => true,
            WorkStage::Done | WorkStage::Stopped => attempts.iter().any(open),
        }
}

/// 사람에게는 이미 끝난 일이다. kernel의 실행은 같은 id가 끝났다는 답이 올 때만 닫는다.
/// NotKnown은 앞의 요청이 가는 중일 수 있다. 보내지 않고 기존 kernel 관찰 간격에 다시 본다.
pub(super) fn close_rest(
    ledger: &dyn AkraWorkStorePort,
    work: &Work,
    attempts: &[Attempt],
    kernel: Option<
        &dyn crate::application::port::outbound::akra_work_kernel_port::AkraWorkKernelPort,
    >,
    now: i64,
) -> Result<Step> {
    use crate::application::port::outbound::akra_work_kernel_port::KernelWork;
    use crate::domain::akra_work::share::{Execution, Place, stop_change};
    let mut pending = false;
    let mut rest = vec![];
    for a in attempts
        .iter()
        .filter(|a| is_open(a.state) && a.work_id == work.id)
    {
        let kernel_job = work.project_id.is_some() && Place::held_by(a) == Some(Place::Kernel);
        if kernel_job && a.state == AttemptState::Sending {
            rest.extend(stop_change(a, Execution::NotSent));
            continue;
        }
        let confirmed = !kernel_job
            || kernel
                .zip(work.repository.as_ref())
                .is_some_and(|(port, repo)| {
                    matches!(
                        port.look(repo, &a.id),
                        Ok(KernelWork::Failed(_) | KernelWork::Pull(_))
                    )
                });
        if confirmed {
            rest.extend(stop_change(a, Execution::Finished));
        } else {
            pending = true;
        }
    }
    if rest.is_empty() {
        return Ok(if pending && kernel.is_some() {
            Step::Again {
                at: now.saturating_add(RECHECK_MS),
            }
        } else {
            Step::Idle
        });
    }
    let change = WorkChange {
        attempts: &rest,
        ..WorkChange::default()
    };
    save(ledger, &mut work.clone(), change)?;
    Ok(Step::Moved)
}

/// `step` 이 거듭 실패했다. 사람이 볼 수 있게 한 번 적는다. 다시 되면 `step` 이 지운다.
pub(super) fn tell_failure(ledger: &dyn AkraWorkStorePort, work_id: &str) -> Result<()> {
    let why = "GitHub, 일의 폴더, 프로젝트의 잠금 가운데 하나를 읽지 못해 멈췄습니다. 로그인과 폴더를 확인하고 알려 주세요.";
    set_question(ledger, work_id, WHOLE, Some(why.into()))?;
    Ok(())
}

enum Asked {
    /// 이미 그대로였다.
    Before,
    Written,
    /// 그 사이에 장부가 바뀌었다.
    Stale,
}

/// `about` 의 물음을 `text` 로 바꾸거나, 없으면 지운다.
fn set_question(
    ledger: &dyn AkraWorkStorePort,
    work_id: &str,
    about: &str,
    text: Option<String>,
) -> Result<Asked> {
    let mut work = ledger.work(work_id)?.context("akra_work_missing")?;
    if matches!(work.stage, WorkStage::Stopped | WorkStage::Done)
        || !put_question(&mut work, about, text)
    {
        return Ok(Asked::Before);
    }
    Ok(if save(ledger, &mut work, WorkChange::default())? {
        Asked::Written
    } else {
        Asked::Stale
    })
}

/// 장부에 적기 전의 `set_question` 이다. 바뀐 것이 있으면 참이다.
pub(super) fn put_question(work: &mut Work, about: &str, text: Option<String>) -> bool {
    let work_id = work.id.clone();
    let asked = |question: &Question| is_asked(question, &work_id, Some(about));
    let mut before = work.questions.iter().filter(|it| asked(it));
    let same = match &text {
        Some(text) => before.any(|question| question.text == *text),
        None => before.next().is_none(),
    };
    if same {
        return false;
    }
    work.questions.retain(|question| !asked(question));
    work.questions.extend(text.map(|text| {
        Question {
            // 답한 물음의 id 를 다시 쓰지 않는다.
            id: format!("{work_id}/cycle/{about}/{}", work.version),
            decision_id: None,
            options: (text == SPENT)
                .then(|| QuestionOption {
                    id: MORE.into(),
                    label: "이어서 하기".into(),
                })
                .into_iter()
                .collect(),
            text,
        }
    }));
    true
}

/// 읽는 사이에 적힌 것이 섞이지 않은 한 판이다. 섞이면 묻기 전의 시도와 물은 뒤의 영수증을 함께 볼 수 있다.
pub(super) fn read(ledger: &dyn AkraWorkStorePort, work_id: &str) -> Result<Now> {
    for _ in 0..READ_TRIES {
        let now = Now {
            work: ledger.work(work_id)?.context("akra_work_missing")?,
            attempts: ledger.attempts(Some(work_id))?,
            receipts: ledger.receipts(work_id)?,
        };
        let again = ledger.work(work_id)?.context("akra_work_missing")?;
        if again.version == now.work.version {
            return Ok(now);
        }
    }
    Err(AkraWorkStoreError::Stale.into())
}

/// 그 사이에 다른 쓰기가 있었으면 적지 않고 거짓이다.
pub(super) fn save(
    ledger: &dyn AkraWorkStorePort,
    work: &mut Work,
    change: WorkChange<'_>,
) -> Result<bool> {
    match admission::save(ledger, work, change) {
        Ok(()) => Ok(true),
        Err(AkraWorkStoreError::Stale) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// 사람이 `akra dots throw` 로 던진 일이다. 검토하거나 합치지 않는다. 장부에 표시가 없으므로 호스트가 그 일에만 붙이는
/// 조각의 id 로 안다. 사람이 그 일을 다시 기획하게 했으면 그 조각은 빠지고 순환의 일이 된다.
pub(super) fn thrown_by_person(work: &Work) -> bool {
    let id = format!("{}/chunk", work.id);
    let mut chunks = work.chunks.iter();
    chunks.any(|chunk| chunk.id == id && chunk.state != ChunkState::Dropped)
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

const fn is_running(state: ChunkState) -> bool {
    matches!(
        state,
        ChunkState::Building | ChunkState::Checking | ChunkState::Fixing
    )
}

/// 아직 끝을 모르는 시도이다.
fn is_open(state: AttemptState) -> bool {
    !state.is_closed() && state != AttemptState::Passed
}

pub(super) fn dropped(attempts: &[Attempt]) -> Vec<Attempt> {
    let mut open: Vec<Attempt> = attempts
        .iter()
        .filter(|it| is_open(it.state))
        .cloned()
        .collect();
    for attempt in &mut open {
        attempt.state = AttemptState::Dropped;
    }
    open
}

/// C2 의 마감이 남았다. 지났지만 아직 보지 않은 것도 남은 것이다: 꺼져 있던 동안의 마감은 켜지면 C2 가 먼저 본다.
fn will_look(builder: &Attempt, clock: i64) -> bool {
    next_deadline(builder, clock).is_some()
}

/// 마지막으로 말했거나 지금 커밋을 처음 본 뒤에 기다리는 끝이다. 커밋마다 CI 가 다시 돈다.
fn silent_until(builder: &Attempt) -> i64 {
    let messages = builder.throw.iter().flat_map(|throw| &throw.messages);
    let said_at = messages.filter_map(|message| message.sent.as_ref().map(|sent| sent.at));
    let linked = builder.linked.as_ref().map(|linked| &linked.pull);
    let commits = builder.candidates.iter();
    let seen_at = commits.filter_map(|seen| (Some(&seen.pull) == linked).then_some(seen.seen_at));
    said_at.chain(seen_at).fold(builder.started_at, i64::max) + DOT_PATIENCE_MS
}

fn will_ask(builder: &Attempt) -> bool {
    let observation = builder.observation.as_ref();
    observation.is_some_and(|observation| observation.pending_nudge.is_some())
}

/// 순환이 적은 물음이다. `about` 이 없으면 이 일의 모든 것이다.
fn is_asked(question: &Question, work_id: &str, about: Option<&str>) -> bool {
    let prefix = format!("{work_id}/cycle/");
    let Some((asked, _)) = question
        .id
        .strip_prefix(&prefix)
        .and_then(|it| it.rsplit_once('/'))
    else {
        return false;
    };
    about.is_none_or(|about| about == asked)
}

/// 지적을 줄이지 않고 옮긴다.
fn findings(review: &Attempt) -> String {
    let lines = review
        .findings
        .iter()
        .map(|it| format!("{} ({})", it.text, it.source));
    lines.collect::<Vec<_>>().join("; ")
}

fn repair_refusal_line(refusal: &Merge) -> &'static str {
    if *refusal == Merge::AtomicBaseUnsupported {
        "저장소가 확인한 기준 커밋을 고정한 자동 병합을 지원하지 않습니다"
    } else {
        "저장소가 합치기를 막았습니다"
    }
}

fn blocked_line(number: u64, why: &str) -> String {
    format!("PR #{number}: {why}. 직접 보고 합치거나 닫은 뒤에 알려 주세요.")
}

fn sensitive(change: SensitiveChange) -> &'static str {
    match change {
        SensitiveChange::CiConfiguration => "CI 설정과 관련된 파일 경로가 있습니다",
        SensitiveChange::RepositoryRules => "저장소 규칙과 관련된 파일 경로가 있습니다",
        SensitiveChange::Permissions => "권한과 관련된 파일 경로가 있습니다",
        SensitiveChange::Secrets => "비밀 정보와 관련된 파일 경로가 있습니다",
        SensitiveChange::DependencyInstallScripts => {
            "설치 또는 의존성과 관련된 파일 경로가 있습니다"
        }
    }
}

/// 조금 뒤에 다시 읽으면 알 수 있는 것이다. 없음이나 실패로 읽지 않는다.
fn unknown_yet(reason: &PullMergeRejection) -> bool {
    use PullContextRejection as Context;
    use PullMergeRejection as Reject;
    matches!(
        reason,
        // 실패한 검사는 앞에서 고치게 한다.
        Reject::RequiredCheck { .. }
            | Reject::BaseShaUnknown
            | Reject::CiArtifactUnknown
            | Reject::TestMergeHeadChanged
            | Reject::TestMergeBaseChanged
            | Reject::ChecksUnknown
            | Reject::CheckArtifactChanged
            | Reject::RepositoryRulesUnknown
            | Reject::PermissionUnknown
            | Reject::Context(
                Context::BaseUnknown
                    | Context::OpenedAtUnknown
                    | Context::HeadRepositoryUnknown
                    | Context::PullStateUnknown
            )
    )
}
