//! First slice of plan 20 §6.1: correlate independent, normalized host observations.
//!
//! These values are not an IPC request or a registration authority. The command
//! observer and GitHub adapter must supply trusted provenance; arbitrary model
//! prose, renderer input and command arguments alone cannot establish it.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PrIdentity {
    repository: String,
    number: u64,
}

impl PrIdentity {
    pub fn from_url(output: &str) -> Option<Self> {
        // Deliberately fail closed on mixed/multiple output lines, query strings,
        // lookalike hosts, userinfo, encoded paths and noncanonical PR numbers.
        if output.len() > 512 {
            return None;
        }
        let url = output.trim();
        let path = url.strip_prefix("https://github.com/")?;
        let mut segments = path.split('/');
        let owner = segments.next()?;
        let name = segments.next()?;
        if !valid_repository_part(owner) || !valid_repository_part(name) {
            return None;
        }
        if segments.next()? != "pull" {
            return None;
        }
        let digits = segments.next()?;
        let number = digits.parse::<u64>().ok()?;
        if number == 0 || number.to_string() != digits || segments.next().is_some() {
            return None;
        }
        Some(Self {
            repository: format!("{owner}/{name}").to_ascii_lowercase(),
            number,
        })
    }

    pub fn repository(&self) -> &str {
        &self.repository
    }

    pub fn number(&self) -> u64 {
        self.number
    }

    /// 저장소가 같은 규칙으로 정규화한 값에서 다시 만든다. URL 이 아닌 입력은 URL 규칙으로 검사한다.
    pub fn new(repository: &str, number: u64) -> Option<Self> {
        Self::from_url(&format!("https://github.com/{repository}/pull/{number}"))
    }
}

fn valid_repository_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// A canonical worktree identity and its host-observed branch/commit.
/// The adapter, not the model, resolves identity and HEAD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeHead {
    pub worktree_id: String,
    pub repository: String,
    pub branch: String,
    pub commit_sha: String,
}

impl WorktreeHead {
    fn valid(&self) -> bool {
        !self.worktree_id.is_empty()
            && !self.branch.is_empty()
            && self.branch != "HEAD"
            && !self.branch.chars().any(char::is_control)
            && self.commit_sha.len() == 40
            && self.commit_sha.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

/// Trusted observation of a completed commandExecution item. No raw command,
/// output, environment, or tool arguments are retained.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCreationObservation {
    pr: PrIdentity,
    thread_id: String,
    item_id: String,
    head: WorktreeHead,
    started_at: u64,
    completed_at: u64,
}

/// Normalized evidence supplied by the trusted command observer, not a UI request.
pub struct CompletedCommand<'a> {
    pub argv: &'a [&'a str],
    pub exit_code: Option<i32>,
    pub output: &'a str,
    pub thread_id: &'a str,
    pub item_id: &'a str,
    pub started_at: u64,
    pub completed_at: u64,
}

/*
 * Gateway 어댑터가 commandExecution 항목 하나에서 정규화한 명령이다 (#2819). 명령 글 전체와 출력은 담지 않는다.
 * `pr_url` 은 출력의 마지막 줄이다. 시각은 초이다. 시작은 내림, 끝은 올림이다.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedCommand {
    pub argv: Vec<String>,
    pub exit_code: Option<i32>,
    pub pr_url: String,
    pub thread_id: String,
    pub item_id: String,
    pub cwd: String,
    pub started_at: u64,
    pub completed_at: u64,
}

impl ObservedCommand {
    pub fn pr(&self) -> Option<PrIdentity> {
        PrIdentity::from_url(&self.pr_url)
    }

    /// 호스트가 읽은 작업 트리와 묶는다. 규칙은 `from_completed_command` 와 같다.
    pub fn observation(&self, head: WorktreeHead) -> Option<PrCreationObservation> {
        let argv: Vec<&str> = self.argv.iter().map(String::as_str).collect();
        PrCreationObservation::from_completed_command(
            CompletedCommand {
                argv: &argv,
                exit_code: self.exit_code,
                output: &self.pr_url,
                thread_id: &self.thread_id,
                item_id: &self.item_id,
                started_at: self.started_at,
                completed_at: self.completed_at,
            },
            head,
        )
    }
}

impl PrCreationObservation {
    pub fn pr(&self) -> &PrIdentity {
        &self.pr
    }

    pub fn thread_id(&self) -> &str {
        &self.thread_id
    }

    pub fn head(&self) -> &WorktreeHead {
        &self.head
    }

    /// Accept only normalized argv for a completed, successful gh pr create.
    /// The adapter must reject compound shell commands and untrusted argv.
    pub fn from_completed_command(
        command: CompletedCommand<'_>,
        head: WorktreeHead,
    ) -> Option<Self> {
        let CompletedCommand {
            argv,
            exit_code,
            output,
            thread_id,
            item_id,
            started_at,
            completed_at,
        } = command;
        if !argv.starts_with(&["gh", "pr", "create"])
            || exit_code != Some(0)
            || started_at > completed_at
            || thread_id.is_empty()
            || item_id.is_empty()
            || !head.valid()
        {
            return None;
        }
        let pr = PrIdentity::from_url(output)?;
        if !pr.repository.eq_ignore_ascii_case(&head.repository) {
            return None;
        }
        Some(Self {
            pr,
            thread_id: thread_id.to_owned(),
            item_id: item_id.to_owned(),
            head,
            started_at,
            completed_at,
        })
    }
}

/// Separate GitHub read evidence; timestamps are seconds from the host clock.
/// A polling adapter must actually verify open state, creation time, head
/// repository, branch and SHA. A review activity snapshot alone is insufficient.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrPollEvidence {
    pub pr: PrIdentity,
    pub head_repository: String,
    pub head_branch: String,
    pub head_sha: String,
    pub base_branch: String,
    pub created_at: u64,
    pub observed_at: u64,
    pub open: bool,
}

const MAX_OBSERVATION_AGE: u64 = 120;
pub const OFFER_TTL: u64 = 600;
/*
 * GitHub 의 `created_at` 과 명령 구간은 다른 시계이다. 두 시계의 차이와 GitHub 의 초 단위 내림을 이 만큼 받는다.
 * 이 값이 커지면 같은 브랜치의 앞선 PR 을 새로 만든 PR 로 잘못 볼 수 있다.
 */
const CLOCK_SKEW: u64 = 5;

impl PrPollEvidence {
    fn matches(&self, observation: &PrCreationObservation, head: &WorktreeHead, now: u64) -> bool {
        self.open
            && self.pr == observation.pr
            && self.head_repository.eq_ignore_ascii_case(&head.repository)
            && self.head_branch == head.branch
            && self.head_sha.eq_ignore_ascii_case(&head.commit_sha)
            && !self.base_branch.is_empty()
            && self.created_at.saturating_add(CLOCK_SKEW) >= observation.started_at
            && self.created_at <= observation.completed_at.saturating_add(CLOCK_SKEW)
            && self.observed_at >= observation.completed_at
            && now
                .checked_sub(self.observed_at)
                .is_some_and(|age| age <= MAX_OBSERVATION_AGE)
            && head == &observation.head
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandOutcome {
    Registered,
    Rejected,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferStatus {
    Pending,
    Ignored,
    Expired,
    EvidenceChanged,
    /// A registration intent was issued once; its actual result is unknown.
    Accepted,
    Finished(CommandOutcome),
}

impl OfferStatus {
    /// 저장소의 `status` 열 값이다. 기다리는 제안은 `pending` 만이다.
    pub fn storage_name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ignored => "ignored",
            Self::Expired => "expired",
            Self::EvidenceChanged => "evidence_changed",
            Self::Accepted => "accepted",
            Self::Finished(CommandOutcome::Registered) => "registered",
            Self::Finished(CommandOutcome::Rejected) => "rejected",
            Self::Finished(CommandOutcome::Unknown) => "unknown",
        }
    }

    /// 기록할 끝이다. 아직 끝나지 않은 상태는 `None` 이다.
    pub fn resolution(self) -> Option<PrCreationOfferResolution> {
        match self {
            Self::Ignored => Some(PrCreationOfferResolution::Ignored),
            Self::Expired => Some(PrCreationOfferResolution::Expired),
            Self::EvidenceChanged => Some(PrCreationOfferResolution::EvidenceChanged),
            Self::Finished(CommandOutcome::Registered) => {
                Some(PrCreationOfferResolution::Registered)
            }
            Self::Pending | Self::Accepted | Self::Finished(_) => None,
        }
    }
}

/// 제안 하나의 끝이다. 커널 기록과 명령 결과가 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrCreationOfferResolution {
    Ignored,
    Expired,
    EvidenceChanged,
    Registered,
    /// 같은 PR 브랜치에 새 커밋이 있어 새 HEAD 로 제안을 다시 열었다. 사람이 다시 정해야 한다.
    Revalidated,
}

/*
 * 결정 하나를 위해 커널 스레드 밖에서 읽은 증거이다 (#2819). 작업 트리와 GitHub 를 새로 읽은 값과 등록하면 할 리뷰이다.
 * 대상이 없으면 `None` 이다. 읽기 자체가 실패하면 이 값을 만들지 않는다.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrDecisionEvidence {
    pub head: Option<WorktreeHead>,
    pub poll: Option<PrPollEvidence>,
    pub review: PrFlowReview,
}

/// 등록 뒤의 방어 리뷰 한 번이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrFlowReview {
    /// 리뷰를 바탕 일로 한 번 시작했다. 같은 PR/HEAD 의 중복은 리뷰 기록이 막는다.
    Started,
    /// 이 저장소의 PR 리뷰가 꺼져 있다. 리뷰하지 않았다.
    ReviewOff,
    /// 리뷰를 시작하지 못했다. 등록은 남는다.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCreationOffer {
    pub observation: PrCreationObservation,
    pub base_branch: String,
    pub offered_at: u64,
    pub expires_at: u64,
    pub status: OfferStatus,
}

impl PrCreationOffer {
    /// 두 증거가 맞을 때만 제안을 연다. 같은 PR 의 중복은 저장소의 키가 막는다.
    pub fn open(
        observation: PrCreationObservation,
        poll: &PrPollEvidence,
        now: u64,
    ) -> Option<Self> {
        if !poll.matches(&observation, &observation.head, now)
            || now
                .checked_sub(observation.completed_at)
                .is_none_or(|age| age > MAX_OBSERVATION_AGE)
        {
            return None;
        }
        Some(Self {
            observation,
            base_branch: poll.base_branch.clone(),
            offered_at: now,
            expires_at: now.saturating_add(OFFER_TTL),
            status: OfferStatus::Pending,
        })
    }

    pub fn pr(&self) -> &PrIdentity {
        &self.observation.pr
    }

    /// 기다리는 제안의 마감이 지났으면 만료로 바꾼다. 바꾸었으면 `true` 이다.
    pub fn expire_if_due(&mut self, now: u64) -> bool {
        if self.status == OfferStatus::Pending && now >= self.expires_at {
            self.status = OfferStatus::Expired;
            return true;
        }
        false
    }

    fn require_pending(&mut self, now: u64) -> Result<(), DecisionResult> {
        self.expire_if_due(now);
        match self.status {
            OfferStatus::Pending => Ok(()),
            OfferStatus::Expired => Err(DecisionResult::Expired),
            _ => Err(DecisionResult::AlreadyDecided),
        }
    }

    /// 이번 PR 만 무시한다. 결과는 늘 `Err` 이다: 등록 의도는 생기지 않는다.
    pub fn ignore_once(&mut self, now: u64) -> DecisionResult {
        if let Err(result) = self.require_pending(now) {
            return result;
        }
        self.status = OfferStatus::Ignored;
        DecisionResult::Ignored
    }

    /// 호스트가 작업 트리나 PR 을 다시 읽지 못했다. 증거가 바뀐 것으로 닫는다.
    pub fn invalidate(&mut self, now: u64) -> DecisionResult {
        if let Err(result) = self.require_pending(now) {
            return result;
        }
        self.status = OfferStatus::EvidenceChanged;
        DecisionResult::EvidenceChanged
    }

    /// Revalidate the exact reviewed worktree/head/base against a fresh read.
    /// Changed evidence never authorizes a different PR or a later revision.
    pub fn accept(
        &mut self,
        current_head: &WorktreeHead,
        fresh_poll: &PrPollEvidence,
        now: u64,
    ) -> Result<RegistrationIntent, DecisionResult> {
        self.require_pending(now)?;
        if !fresh_poll.matches(&self.observation, current_head, now)
            || self.base_branch != fresh_poll.base_branch
            || fresh_poll.observed_at < self.offered_at
        {
            self.status = OfferStatus::EvidenceChanged;
            return Err(DecisionResult::EvidenceChanged);
        }
        // Reserve before handing off; unknown outcomes cannot issue another intent.
        self.status = OfferStatus::Accepted;
        Ok(RegistrationIntent {
            pr: self.observation.pr.clone(),
            head: current_head.clone(),
            base_branch: self.base_branch.clone(),
            idempotency_key: registration_key(&self.observation.pr),
        })
    }

    /*
     * 같은 작업 트리, 같은 PR 브랜치에 새 커밋이 생겼으면 새 HEAD 로 제안을 다시 연다. 등록하지 않는다: 사람이 새 HEAD
     * 를 보고 다시 정한다. PR 이 닫혔거나 브랜치, 저장소, 기준 브랜치가 바뀌었으면 다시 열지 않는다.
     */
    pub fn revalidate(
        &mut self,
        current_head: &WorktreeHead,
        fresh_poll: &PrPollEvidence,
        now: u64,
    ) -> bool {
        if self.require_pending(now).is_err() || !self.advanced_to(current_head, fresh_poll, now) {
            return false;
        }
        self.observation.head = current_head.clone();
        self.offered_at = now;
        self.expires_at = now.saturating_add(OFFER_TTL);
        true
    }

    fn advanced_to(&self, head: &WorktreeHead, poll: &PrPollEvidence, now: u64) -> bool {
        let reviewed = &self.observation.head;
        head.valid()
            && poll.open
            && poll.pr == self.observation.pr
            && head.worktree_id == reviewed.worktree_id
            && head.repository.eq_ignore_ascii_case(&reviewed.repository)
            && head.branch == reviewed.branch
            && !head.commit_sha.eq_ignore_ascii_case(&reviewed.commit_sha)
            && poll.head_repository.eq_ignore_ascii_case(&head.repository)
            && poll.head_branch == head.branch
            && poll.head_sha.eq_ignore_ascii_case(&head.commit_sha)
            && poll.base_branch == self.base_branch
            && now
                .checked_sub(poll.observed_at)
                .is_some_and(|age| age <= MAX_OBSERVATION_AGE)
    }

    /// 증거가 바뀌어 닫힌 제안을 같은 PR 의 새 관찰로 다시 연다. 무시한 제안과 등록한 제안은 다시 열지 않는다.
    pub fn reopen_with(&mut self, fresh: PrCreationOffer) -> bool {
        if self.status != OfferStatus::EvidenceChanged || fresh.pr() != self.pr() {
            return false;
        }
        *self = fresh;
        true
    }

    pub fn record_outcome(&mut self, intent: &RegistrationIntent, outcome: CommandOutcome) -> bool {
        if self.status != OfferStatus::Accepted
            || intent.pr != self.observation.pr
            || intent.head != self.observation.head
            || intent.base_branch != self.base_branch
            || intent.idempotency_key != registration_key(&intent.pr)
        {
            return false;
        }
        self.status = OfferStatus::Finished(outcome);
        true
    }
}

fn registration_key(pr: &PrIdentity) -> String {
    format!("pr-creation:{}/{}", pr.repository(), pr.number())
}

/// Registration intent only. This is NOT a registered PR or permission to
/// merge/push. The eventual command boundary must enforce its own policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationIntent {
    pub pr: PrIdentity,
    pub head: WorktreeHead,
    pub base_branch: String,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferDecision {
    Accept,
    IgnoreOnce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionResult {
    Missing,
    AlreadyDecided,
    Expired,
    EvidenceChanged,
    Ignored,
}

/// One process-local ledger. The owner must serialize calls (e.g. a kernel
/// coordinator). Durable journal and command dispatch are subsequent wiring.
#[derive(Debug, Default)]
pub struct PrCreationOfferLedger {
    offers: BTreeMap<PrIdentity, PrCreationOffer>,
}

impl PrCreationOfferLedger {
    pub fn observe(
        &mut self,
        observation: PrCreationObservation,
        poll: &PrPollEvidence,
        now: u64,
    ) -> bool {
        let pr = observation.pr.clone();
        if self.offers.len() >= 1024 || self.offers.contains_key(&pr) {
            return false;
        }
        let Some(offer) = PrCreationOffer::open(observation, poll, now) else {
            return false;
        };
        self.offers.insert(pr, offer);
        true
    }

    pub fn get(&self, pr: &PrIdentity) -> Option<&PrCreationOffer> {
        self.offers.get(pr)
    }

    pub fn expire(&mut self, now: u64) {
        for offer in self.offers.values_mut() {
            offer.expire_if_due(now);
        }
    }

    /// The caller must explicitly review again outside this first slice.
    pub fn decide(
        &mut self,
        pr: &PrIdentity,
        decision: OfferDecision,
        current_head: &WorktreeHead,
        fresh_poll: &PrPollEvidence,
        now: u64,
    ) -> Result<RegistrationIntent, DecisionResult> {
        self.expire(now);
        let offer = self.offers.get_mut(pr).ok_or(DecisionResult::Missing)?;
        match decision {
            OfferDecision::IgnoreOnce => Err(offer.ignore_once(now)),
            OfferDecision::Accept => offer.accept(current_head, fresh_poll, now),
        }
    }

    pub fn record_outcome(&mut self, intent: &RegistrationIntent, outcome: CommandOutcome) -> bool {
        self.offers
            .get_mut(&intent.pr)
            .is_some_and(|offer| offer.record_outcome(intent, outcome))
    }
}

#[cfg(test)]
mod tests;
