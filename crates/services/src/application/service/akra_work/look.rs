//! C2 observes a thrown build. Events/deadlines invoke one bounded read, never a polling loop.
//! `codex` observes a build that was handed to Codex.
//! This service records evidence and at most one durable nudge. It never retries, hands off or merges.
mod codex;
mod facts;
mod room;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};

use super::dot_throw::{DotThrowError, DotThrowService, FollowUp, fix_recorded, nudge_recorded};
use crate::application::port::inbound::project_context_port::ProjectContextPort;
use crate::application::port::outbound::akra_work_store_port::{
    AkraWorkStoreError, AkraWorkStorePort, WorkChange,
};
use crate::application::port::outbound::dots_port::{DotLiveListener, DotsPort};
use crate::application::port::outbound::github_pull_request_port::{
    GithubListedPullRequest, GithubPullRequestListing, GithubPullRequestObservation,
    GithubPullRequestPort,
};
use crate::domain::akra_work::attempt::{
    Attempt, AttemptState, Candidate, LinkedBy, LinkedPull, MessageKind, PullRef, Receipt,
    ReceiptResult, ReceiptTarget, Role,
};
use crate::domain::akra_work::engine::Engine;
use crate::domain::akra_work::observation::{Observation, PendingNudge};
use crate::domain::akra_work::pull_facts::{
    PullAssignment, PullAssignments, PullContext, PullContextRejection, PullState,
};
use crate::domain::akra_work::pull_link::{
    LinkQuestionState, PullLinkDecision, PullLinkRejection, PullProvenance, asked_branch,
    decide_pull_link,
};
use crate::domain::akra_work::{ChunkState, Work, WorkStage};
use crate::domain::github_review::GithubPullRequestTarget;

use crate::domain::akra_work::share::DOT_DEADLINES as DEADLINES;
/// The host waits 1, 2 and 4 seconds between these looks (`LocalRetry`).
const MAX_UNREAD_LOOKS: u8 = 3;
const NUDGE_KEY: &str = "observe-evidence";
/// PRs read in detail in one look, and candidates kept in the ledger.
const MAX_PULLS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookWake {
    Completed(i64),
    Idle,
    Deadline,
    Nudge,
    Person,
}

/// The host registers the next one-shot deadline. A missed set wakes once, not once per old deadline.
/// Local attempt time and the local clock share a clock; service timestamps are only for provider facts.
pub fn next_deadline(attempt: &Attempt, now: i64) -> Option<i64> {
    deadlines(attempt).next().map(|at| at.max(now))
}

/// Empty: every deadline has been used, or the attempt is not observed.
pub(super) fn deadlines(attempt: &Attempt) -> impl Iterator<Item = i64> + '_ {
    let (since, offsets): (i64, &[i64]) = match attempt.engine {
        _ if attempt.state.is_closed() || attempt.state == AttemptState::Deferred => (0, &[]),
        Engine::Dot => (attempt.started_at, &DEADLINES),
        Engine::Codex => (codex::since(attempt), &codex::DEADLINES),
        _ => (0, &[]),
    };
    let seen = attempt
        .observation
        .as_ref()
        .map_or(0, |state| state.deadlines_seen) as usize;
    offsets
        .iter()
        .skip(seen)
        .map(move |offset| since.saturating_add(*offset))
}

type AccountReader = Box<dyn Fn() -> Option<String> + Send + Sync>;
type Clock = Box<dyn Fn() -> i64 + Send + Sync>;
pub type PullReader = Box<dyn Fn(&Work) -> Result<Arc<dyn GithubPullRequestPort>> + Send + Sync>;

pub struct LookService {
    project_context: OnceLock<Arc<dyn ProjectContextPort>>,
    store: Arc<dyn AkraWorkStorePort>,
    dots: Arc<dyn DotsPort>,
    pulls: PullReader,
    thrower: Arc<DotThrowService>,
    account: AccountReader,
    now: Clock,
    codex: Option<codex::Handed>,
    /// One observer for the Gateway ledger: assignments cannot race between different works.
    turn: Mutex<()>,
}

impl LookService {
    /// M18 이 시작 전에 한 번 꽂는다. M1 은 port 를 부르거나 동작을 켜지 않는다.
    pub fn connect_project_context(
        &self,
        context: Arc<dyn ProjectContextPort>,
    ) -> Result<(), Arc<dyn ProjectContextPort>> {
        self.project_context.set(context)
    }

    /// 비어 있으면 기존 입력과 보내는 글을 그대로 쓴다.
    pub fn project_context(&self) -> Option<&Arc<dyn ProjectContextPort>> {
        self.project_context.get()
    }

    pub fn new(
        store: Arc<dyn AkraWorkStorePort>,
        dots: Arc<dyn DotsPort>,
        pulls: PullReader,
        thrower: Arc<DotThrowService>,
        account: AccountReader,
        now: Clock,
    ) -> Self {
        Self {
            project_context: OnceLock::new(),
            store,
            dots,
            pulls,
            thrower,
            account,
            now,
            codex: None,
            turn: Mutex::new(()),
        }
    }

    pub(super) fn pull_port(&self, work: &Work) -> Result<Arc<dyn GithubPullRequestPort>> {
        (self.pulls)(work)
    }

    pub(super) fn account(&self) -> Option<String> {
        (self.account)()
    }

    /// The host schedules only attempts that this service can read.
    pub(super) fn watches(&self, work: &Work, attempt: &Attempt) -> bool {
        current(work, attempt)
            && match attempt.engine {
                Engine::Codex => self.codex.is_some(),
                _ => attempt.throw.is_some(),
            }
    }

    pub(super) fn watch_room(
        &self,
        room: &str,
        listener: DotLiveListener,
    ) -> Result<Box<dyn Send>> {
        self.dots.watch_room(room, listener)
    }

    /// repository is the host-resolved owner/name, not text taken from a dot message.
    /// The provider's opaque repository id must still match the saved work.
    pub fn look(
        &self,
        work_id: &str,
        attempt_id: &str,
        repository: &str,
        wake: LookWake,
    ) -> Result<Option<Receipt>> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let now = (self.now)();
        let (work, attempts) = self.snapshot(work_id)?;
        let attempt = find_attempt(&attempts, attempt_id)?;
        if !current(&work, attempt) || !due(attempt, now, wake) {
            return Ok(None);
        }
        if attempt.engine == Engine::Codex {
            return match &self.codex {
                Some(handed) => self.look_codex(handed, &work, attempt, repository, wake, now),
                None => Ok(None),
            };
        }
        // Recovery looks for the original request_id. It never dispatches an uncertain message.
        let same_account = attempt
            .throw
            .as_ref()
            .is_some_and(|thrown| (self.account)().as_deref() == Some(thrown.account.as_str()));
        let settled = same_account && self.thrower.settle(work_id, attempt_id).is_ok();
        // Settle can write. Read work BEFORE the complete ledger, including other works and closed attempts.
        let (mut work, attempts) = self.snapshot(work_id)?;
        let mut attempt = find_attempt(&attempts, attempt_id)?.clone();
        if !current(&work, &attempt) || !due(&attempt, now, wake) {
            return Ok(None);
        }
        let mut state = attempt.observation.clone().unwrap_or_default();
        let thrown = attempt.throw.as_ref().context("akra_throw_missing")?;
        let first = thrown
            .messages
            .iter()
            .find(|message| message.kind == MessageKind::First)
            .and_then(|message| message.sent.as_ref())
            .filter(|sent| sent.service_time);
        let account_matches = (self.account)().as_deref() == Some(thrown.account.as_str());
        let mut read = Readings::default();
        let sends_known = thrown
            .messages
            .iter()
            .filter(|message| message.kind != MessageKind::Stop)
            .all(|message| {
                message.not_sent || message.sent.as_ref().is_some_and(|sent| sent.service_time)
            });
        read.delivery_complete = sends_known;
        if settled
            && account_matches
            && let Some(first) = first
        {
            let cursor = state.after_message.clone();
            read.room_complete = room::read(
                self.dots.as_ref(),
                thrown,
                &first.message_id,
                repository,
                &mut state,
            );
            if !sends_known {
                state.after_message = cursor;
            }
            let pulls = (self.pulls)(&work).ok();
            let since = DateTime::<Utc>::from_timestamp_millis(first.at);
            if let (Some(pulls), Some(since)) = (&pulls, since) {
                let listed = match pulls.find_opened_since(repository, since) {
                    Ok(GithubPullRequestListing::Complete(pulls)) => {
                        read.list_complete = true;
                        read.named_complete = true;
                        pulls
                    }
                    Ok(GithubPullRequestListing::Incomplete(pulls)) => pulls,
                    Err(_) => Vec::new(),
                };
                let branch = asked_branch(&attempt);
                read.named = listed
                    .iter()
                    .map(|listed| &listed.pull_request)
                    .filter(|pull| {
                        Some(&pull.head_branch) == branch.as_ref()
                            && pull.head_repository_id.as_ref() == Some(&pull.repository_id)
                    })
                    .map(|pull| pull.number)
                    .collect();
                read.listed = listed;
            }
            // Only a PR that can be linked needs its files and checks. The listing row already tells if another one is
            // a candidate, so a busy repository costs no read, and the evidence cannot be starved by its PRs.
            let evidence: BTreeSet<_> = state
                .replies
                .iter()
                .map(|reply| reply.number)
                .chain(read.named.iter().copied())
                .chain(attempt.linked.iter().map(|linked| linked.pull.number))
                .collect();
            read.listed
                .retain(|listed| !evidence.contains(&listed.pull_request.number));
            read.evidence_complete = evidence.len() <= MAX_PULLS;
            for number in evidence.into_iter().rev().take(MAX_PULLS) {
                let Some(pulls) = &pulls else {
                    read.pull_failed = true;
                    read.evidence_complete = false;
                    break;
                };
                match pulls.read(&GithubPullRequestTarget::new(repository, number)) {
                    Ok(observed) if observed.pull_request.number == number => {
                        read.pulls.push(observed)
                    }
                    _ => {
                        read.pull_failed = true;
                        read.evidence_complete = false;
                    }
                }
            }
        }
        // The account may change during a read. Never save results from another room/account.
        if (self.account)().as_deref() != Some(thrown.account.as_str()) {
            state = attempt.observation.clone().unwrap_or_default();
            read = Readings::default();
        }
        let assignments: Vec<_> = attempts
            .iter()
            .filter_map(|other| {
                other.linked.as_ref().map(|linked| PullAssignment {
                    pull: linked.pull.clone(),
                    attempt_id: other.id.clone(),
                })
            })
            .collect();
        let result = record_pulls(&work, &mut attempt, &state, &mut read, &assignments, now);
        let receipt = receipt(&attempt, &state, &read, result);
        if let LookWake::Completed(at) = wake {
            state.completed_turn = state.completed_turn.max(Some(at));
        }
        // An unknown result neither uses up the deadline nor drops the question: the host looks again.
        // The count is on disk, so events and restarts cannot make the retries endless. After the last
        // one the ledger shows the used deadline and the uncertain receipt.
        let unknown = receipt.result == ReceiptResult::Uncertain;
        let asked = nudge_recorded(&attempt, NUDGE_KEY);
        let timed = matches!(wake, LookWake::Deadline | LookWake::Nudge);
        let again = unknown
            && state.unread_looks < MAX_UNREAD_LOOKS
            && (wake == LookWake::Deadline || (wake == LookWake::Nudge && !asked));
        if timed {
            state.unread_looks = if again { state.unread_looks + 1 } else { 0 };
        }
        // One deadline wake consumes every deadline already due, so startup catch-up runs once. An
        // event or a person's look consumes none: it would use up the wake that may ask.
        if wake == LookWake::Deadline && !again {
            state.deadlines_seen = state.deadlines_seen.max(
                DEADLINES
                    .iter()
                    .take_while(|offset| attempt.started_at.saturating_add(**offset) <= now)
                    .count() as u8,
            );
        }
        // The receipt and its pending question are one durable ledger write. A power loss before
        // follow_up must not consume the final deadline and silently lose the question.
        let branch = asked_branch(&attempt);
        let asks_from = match receipt.result {
            // A dot says within seconds that a helper will do it, then works after its turn (#4448).
            // Other people open PRs meanwhile: without the asked branch they do not mean it is done.
            ReceiptResult::NoPull => 2,
            ReceiptResult::Unlinked if state.saw_dot_message && branch.is_some() => 2,
            ReceiptResult::Unlinked | ReceiptResult::Quiet => 1,
            _ => u8::MAX,
        };
        // Only a deadline opens the question. Other wakes leave an open one to its own timer.
        if (wake == LookWake::Deadline || state.pending_nudge.is_some())
            && state.deadlines_seen >= asks_from
            && !asked
        {
            let ask = match (branch, attempt.candidates.as_slice()) {
                (Some(branch), _) => format!(
                    "`{branch}` 브랜치의 PR 하나를 찾지 못했습니다. 다른 이름으로 올렸으면 PR 주소를, 아직이면 진행 상황을 알려 주세요."
                ),
                (None, [candidate]) => format!("#{} 가 이 일의 PR 인가요?", candidate.pull.number),
                (None, []) => {
                    "이 일의 PR 이 보이지 않습니다. PR 주소와 진행 상황을 알려 주세요.".into()
                }
                (None, _) => "이 일의 PR 이 어느 것인지 주소를 알려 주세요.".into(),
            };
            let ready_at = state
                .pending_nudge
                .as_ref()
                .map_or(now, |pending| pending.ready_at.max(now));
            let storage_retries = state
                .pending_nudge
                .as_ref()
                .map_or(0, |pending| pending.storage_retries);
            state.pending_nudge = Some(PendingNudge {
                ask,
                ready_at,
                storage_retries,
            });
        } else if !unknown || asked || (timed && !again) {
            state.pending_nudge = None;
        }
        attempt.observation = Some(state);
        // 고쳐 달라고 한 커밋의 CI 는 통과해도 끝이 아니다. 끝난 시도는 다시 보지 않으므로 dot 이 올릴 새 커밋을 놓친다.
        let told_to_fix = attempt
            .linked
            .as_ref()
            .is_some_and(|linked| fix_recorded(&attempt, &linked.pull.head_sha));
        attempt.state = if receipt.result == ReceiptResult::Done && !told_to_fix {
            AttemptState::Passed
        } else {
            AttemptState::Looking
        };
        if let Some(chunk) = work
            .chunks
            .iter_mut()
            .find(|chunk| Some(&chunk.id) == attempt.chunk_id.as_ref())
        {
            chunk.pull = attempt.linked.as_ref().map(|linked| linked.pull.clone());
        }
        let repeated = self
            .store
            .receipts(work_id)?
            .iter()
            .rev()
            .find(|prior| prior.attempt_id == attempt_id)
            == Some(&receipt);
        self.store.save(
            &mut work,
            WorkChange {
                attempts: std::slice::from_ref(&attempt),
                receipt: (!repeated).then_some(&receipt),
                said: None,
            },
        )?;
        anyhow::ensure!(!again, "akra_look_unknown");
        if timed
            && attempt
                .observation
                .as_ref()
                .and_then(|state| state.pending_nudge.as_ref())
                .is_some_and(|pending| pending.ready_at <= (self.now)())
        {
            // A failed intent update must propagate: the host schedules a bounded local recovery
            // wake instead of looping on a due time that could not be advanced.
            self.dispatch_nudge(work_id, attempt_id)?;
        }
        Ok(Some(receipt))
    }

    /// One-shot rate-limit/restart wake. Re-observe before asking: a reply or PR may have
    /// arrived while the Gateway was down. A repeated receipt is not appended.
    pub(super) fn nudge(&self, work_id: &str, attempt_id: &str) -> Result<bool> {
        let work = self.store.work(work_id)?.context("akra_work_missing")?;
        self.look(work_id, attempt_id, &work.project, LookWake::Nudge)
            .map(|receipt| receipt.is_some())
    }

    fn dispatch_nudge(&self, work_id: &str, attempt_id: &str) -> Result<bool> {
        let (work, attempts) = self.snapshot(work_id)?;
        let attempt = find_attempt(&attempts, attempt_id)?;
        if !current(&work, attempt) || attempt.state == AttemptState::Passed {
            return Ok(false);
        }
        let Some(pending) = attempt
            .observation
            .as_ref()
            .and_then(|state| state.pending_nudge.as_ref())
        else {
            return Ok(false);
        };
        if pending.ready_at > (self.now)() {
            return Ok(false);
        }
        // A durable reservation proves this key was attempted, even if the process died between
        // reservation/send or the response was lost. Never dispatch that key again.
        let last_negative = self
            .store
            .receipts(work_id)?
            .iter()
            .rev()
            .find(|receipt| receipt.attempt_id == attempt_id)
            .is_some_and(|receipt| {
                receipt.revision == attempt.revision
                    && matches!(
                        receipt.result,
                        ReceiptResult::Unlinked | ReceiptResult::NoPull | ReceiptResult::Quiet
                    )
            });
        let (retry_at, storage_retry) = if !last_negative || nudge_recorded(attempt, NUDGE_KEY) {
            (None, false)
        } else {
            match self.thrower.follow_up(
                work_id,
                attempt_id,
                FollowUp::Nudge {
                    key: NUDGE_KEY,
                    ask: &pending.ask,
                },
            ) {
                Err(DotThrowError::TooSoon { ready_at }) => (Some(ready_at), false),
                Err(DotThrowError::Store(
                    AkraWorkStoreError::Stale | AkraWorkStoreError::Storage(_),
                )) => {
                    // DotThrowError means no dispatch. Still confirm the fixed request row was
                    // never reserved in the fresh snapshot below, before retaining this intent.
                    let retry_at = [1_000, 2_000, 4_000]
                        .get(pending.storage_retries as usize)
                        .map(|delay| (self.now)().saturating_add(*delay));
                    (retry_at, true)
                }
                Ok(_) => (None, false),
                Err(error) => {
                    tracing::warn!(%error, attempt = %attempt_id, "dot question dispatch refused");
                    (None, false)
                }
            }
        };
        // Follow-up writes its own reservation and receipt. Re-read the entire current attempt,
        // never save our older copy over it. Only retry this local intent update after a CAS race.
        for _ in 0..5 {
            let (mut work, attempts) = self.snapshot(work_id)?;
            let mut attempt = find_attempt(&attempts, attempt_id)?.clone();
            if !current(&work, &attempt) {
                return Ok(false);
            }
            let recorded = nudge_recorded(&attempt, NUDGE_KEY);
            let Some(state) = attempt.observation.as_mut() else {
                return Ok(false);
            };
            let Some(saved) = state.pending_nudge.as_mut() else {
                return Ok(false);
            };
            if let Some(ready_at) = retry_at.filter(|_| !recorded) {
                saved.ready_at = ready_at;
                if storage_retry {
                    saved.storage_retries = saved.storage_retries.saturating_add(1);
                }
            } else {
                state.pending_nudge = None;
            }
            match self.store.save(
                &mut work,
                WorkChange {
                    attempts: std::slice::from_ref(&attempt),
                    ..Default::default()
                },
            ) {
                Ok(()) => return Ok(true),
                Err(AkraWorkStoreError::Stale) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        anyhow::bail!("akra_nudge_intent_stale")
    }

    fn snapshot(&self, work_id: &str) -> Result<(Work, Vec<Attempt>)> {
        let work = self.store.work(work_id)?.context("akra_work_missing")?;
        let attempts = self.store.attempts(None)?;
        Ok((work, attempts))
    }
}

#[derive(Default)]
struct Readings {
    delivery_complete: bool,
    room_complete: bool,
    evidence_complete: bool,
    list_complete: bool,
    pull_failed: bool,
    /// Every PR of the listing that no evidence names.
    listed: Vec<GithubListedPullRequest>,
    /// Same-repository PRs of any state whose head is the branch this throw asked for.
    named: BTreeSet<u64>,
    named_complete: bool,
    /// The PRs that evidence names, read in detail.
    pulls: Vec<GithubPullRequestObservation>,
}

fn find_attempt<'a>(attempts: &'a [Attempt], id: &str) -> Result<&'a Attempt> {
    attempts
        .iter()
        .find(|attempt| attempt.id == id)
        .context("akra_attempt_missing")
}

fn current(work: &Work, attempt: &Attempt) -> bool {
    attempt.work_id == work.id
        && matches!(attempt.engine, Engine::Dot | Engine::Codex)
        && attempt.role == Role::Build
        && attempt.state != AttemptState::Deferred
        && !attempt.state.is_closed()
        && !matches!(work.stage, WorkStage::Done | WorkStage::Stopped)
        && work.chunks.iter().any(|chunk| {
            Some(&chunk.id) == attempt.chunk_id.as_ref()
                && chunk.attempt_id.as_deref() == Some(&attempt.id)
                && chunk.revision == attempt.revision
                && matches!(
                    chunk.state,
                    ChunkState::Building | ChunkState::Checking | ChunkState::Fixing
                )
        })
}

fn due(attempt: &Attempt, now: i64, wake: LookWake) -> bool {
    if wake != LookWake::Person && attempt.state == AttemptState::Passed {
        return false;
    }
    match wake {
        LookWake::Nudge => attempt
            .observation
            .as_ref()
            .and_then(|state| state.pending_nudge.as_ref())
            .is_some_and(|pending| pending.ready_at <= now),
        LookWake::Deadline => next_deadline(attempt, now).is_some_and(|at| at <= now),
        LookWake::Completed(at) => {
            let seen = attempt
                .observation
                .as_ref()
                .and_then(|observation| observation.completed_turn);
            let first = attempt
                .throw
                .as_ref()
                .and_then(|throw| throw.messages.first())
                .and_then(|message| message.sent.as_ref())
                .filter(|sent| sent.service_time);
            seen.is_none_or(|seen| at > seen) && first.is_none_or(|first| at >= first.at)
        }
        _ => true,
    }
}

fn provenance(
    attempt: &Attempt,
    state: &Observation,
    read: &Readings,
    pull: PullRef,
    head_branch: &str,
) -> Option<PullProvenance> {
    let known = attempt
        .linked
        .as_ref()
        .filter(|known| {
            known.pull.repository_id == pull.repository_id && known.pull.number == pull.number
        })
        .map(|known| known.linked_by);
    if known == Some(LinkedBy::Person) {
        return Some(PullProvenance::Person {
            pull,
            attempt_id: attempt.id.clone(),
            revision: attempt.revision,
        });
    }
    // Two PRs of one branch name prove nothing. An unfinished list may hide the second one, but it
    // does not take back a link that a full list has proved.
    if asked_branch(attempt).as_deref() == Some(head_branch)
        && read.named.iter().all(|number| *number == pull.number)
        && (read.named_complete || known == Some(LinkedBy::Branch))
    {
        return Some(PullProvenance::Branch {
            pull,
            head_branch: head_branch.into(),
        });
    }
    let thrown = attempt.throw.as_ref()?;
    let reply = state
        .replies
        .iter()
        .find(|reply| reply.number == pull.number)?;
    Some(PullProvenance::Reply {
        pull,
        dot_id: thrown.dot_id.clone(),
        room_id: thrown.room_id.clone(),
        reply_to: reply.reply_to.clone(),
        replied_at: reply.replied_at,
    })
}

fn record_pulls(
    work: &Work,
    attempt: &mut Attempt,
    state: &Observation,
    read: &mut Readings,
    assignments: &[PullAssignment],
    now: i64,
) -> Option<(LinkedPull, ReceiptResult, String)> {
    let mut links = Vec::new();
    let mut candidates = Vec::new();
    // A prior reply is not permission to ignore a later contradictory reply. Validate all
    // native proofs independently, but never replace the durable link automatically.
    // An explicit person link remains authoritative over subsequent dot claims.
    let mut validation = attempt.clone();
    if validation
        .linked
        .as_ref()
        .is_some_and(|linked| matches!(linked.linked_by, LinkedBy::Reply | LinkedBy::Branch))
    {
        validation.linked = None;
    }
    let read_pulls = read.pulls.iter().map(|observed| {
        (
            facts::pull(observed),
            &observed.pull_request,
            Some(observed),
        )
    });
    // A closed PR that no evidence names can be neither linked nor asked about.
    let listed_pulls = read.listed.iter().filter_map(|listed| {
        let facts = facts::listed(listed);
        (!matches!(facts.state, PullState::Closed | PullState::Merged)).then_some((
            facts,
            &listed.pull_request,
            None,
        ))
    });
    for (pull, pull_request, observed) in read_pulls.chain(listed_pulls) {
        let context = PullContext {
            work,
            attempt: &validation,
            pull: &pull,
            assignments: PullAssignments::Complete(assignments),
        };
        let proof = provenance(
            attempt,
            state,
            read,
            pull.pull.clone(),
            &pull_request.head_branch,
        );
        let decision = decide_pull_link(&context, proof.as_ref(), LinkQuestionState::Asked);
        if let PullLinkDecision::Rejected(reason) = decision {
            if matches!(
                reason,
                PullLinkRejection::Context(
                    PullContextRejection::InvalidIdentity
                        | PullContextRejection::BaseUnknown
                        | PullContextRejection::OpenedAtUnknown
                        | PullContextRejection::HeadRepositoryUnknown
                        | PullContextRejection::PullStateUnknown
                        | PullContextRejection::AssignmentsUnknown
                        | PullContextRejection::InvalidAssignment
                )
            ) {
                if proof.is_some()
                    || attempt
                        .linked
                        .as_ref()
                        .is_some_and(|known| known.pull.number == pull.pull.number)
                {
                    read.evidence_complete = false;
                } else {
                    read.pull_failed = true;
                }
            }
            continue;
        }
        // 커밋을 처음 본 때를 지킨다. 순환이 이때부터 기다린다.
        let known = attempt.candidates.iter().find(|it| it.pull == pull.pull);
        candidates.push(Candidate {
            seen_at: known.map_or(now, |known| known.seen_at),
            pull: pull.pull,
            base_branch: pull_request.base_branch.clone(),
            from_fork: pull_request.head_repository_id.as_ref()
                != Some(&pull_request.repository_id),
            opened_at: pull_request.opened_at.timestamp_millis(),
        });
        if let (PullLinkDecision::Linked(linked), Some(observed)) = (decision, observed) {
            let (result, line) = facts::result(observed);
            links.push((linked, result, line));
        }
    }
    // An unfinished listing does not take back a candidate that it did not reach.
    if !read.list_complete {
        let known = |number| {
            let listed = read.listed.iter().map(|listed| &listed.pull_request);
            let mut pulls = listed.chain(read.pulls.iter().map(|observed| &observed.pull_request));
            pulls.any(|pull| pull.number == number)
        };
        let unseen = attempt.candidates.iter();
        candidates.extend(unseen.filter(|it| !known(it.pull.number)).cloned());
    }
    candidates.truncate(MAX_PULLS);
    // Even multiple proven replies can be contradictory. Do not choose arbitrarily.
    if let [selected] = links.as_slice()
        && read.room_complete
        && read.evidence_complete
        && attempt.linked.as_ref().is_none_or(|known| {
            known.pull.repository_id == selected.0.pull.repository_id
                && known.pull.number == selected.0.pull.number
        })
    {
        let selected = selected.clone();
        attempt.linked = Some(selected.0.clone());
        attempt.candidates = candidates;
        return Some(selected);
    }
    if (attempt.linked.is_none() || links.len() > 1)
        && (!candidates.is_empty() || (read.list_complete && !read.pull_failed))
    {
        attempt.candidates = candidates;
    }
    None
}

fn receipt(
    attempt: &Attempt,
    state: &Observation,
    read: &Readings,
    linked: Option<(LinkedPull, ReceiptResult, String)>,
) -> Receipt {
    let (result, line, target) = match linked {
        Some((linked, result, line)) => (
            result,
            line,
            Some(ReceiptTarget::Pull { pull: linked.pull }),
        ),
        None if !read.delivery_complete
            || !read.room_complete
            || !read.evidence_complete
            || !read.list_complete
            || read.pull_failed
            || attempt.linked.is_some() =>
        {
            (
                ReceiptResult::Uncertain,
                "방이나 PR 의 근거를 모두 읽지 못해 결과를 모릅니다.".into(),
                None,
            )
        }
        None if !attempt.candidates.is_empty() => (
            ReceiptResult::Unlinked,
            "PR 후보만 있고 이 일의 결과인지는 확인되지 않았습니다.".into(),
            None,
        ),
        None if state.saw_dot_message => (
            ReceiptResult::NoPull,
            "dot 의 답장은 있지만 이을 PR 은 보이지 않습니다.".into(),
            None,
        ),
        None => (
            ReceiptResult::Quiet,
            "dot 의 답장과 이을 PR 이 아직 보이지 않습니다.".into(),
            None,
        ),
    };
    Receipt {
        attempt_id: attempt.id.clone(),
        result,
        line,
        refs: vec![],
        touches: attempt.chunk_id.clone().into_iter().collect(),
        target,
        revision: attempt.revision,
    }
}

#[cfg(test)]
mod tests;
