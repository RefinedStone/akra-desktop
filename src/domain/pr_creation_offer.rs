//! First slice of plan 20 §6.1: correlate independent, normalized host observations.
//!
//! These values are not an IPC request or a registration authority. The command
//! observer and GitHub adapter must supply trusted provenance; arbitrary model
//! prose, renderer input and command arguments alone cannot establish it.
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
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

impl PrCreationObservation {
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
const OFFER_TTL: u64 = 600;

impl PrPollEvidence {
    fn matches(&self, observation: &PrCreationObservation, head: &WorktreeHead, now: u64) -> bool {
        self.open
            && self.pr == observation.pr
            && self.head_repository.eq_ignore_ascii_case(&head.repository)
            && self.head_branch == head.branch
            && self.head_sha.eq_ignore_ascii_case(&head.commit_sha)
            && !self.base_branch.is_empty()
            && self.created_at >= observation.started_at
            && self.created_at <= observation.completed_at
            && self.observed_at >= observation.completed_at
            && now
                .checked_sub(self.observed_at)
                .is_some_and(|age| age <= MAX_OBSERVATION_AGE)
            && head == &observation.head
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    Registered,
    Rejected,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferStatus {
    Pending,
    Ignored,
    Expired,
    EvidenceChanged,
    /// A registration intent was issued once; its actual result is unknown.
    Accepted,
    Finished(CommandOutcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCreationOffer {
    pub observation: PrCreationObservation,
    pub base_branch: String,
    pub offered_at: u64,
    pub expires_at: u64,
    pub status: OfferStatus,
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
        if self.offers.len() >= 1024
            || self.offers.contains_key(&pr)
            || !poll.matches(&observation, &observation.head, now)
            || now
                .checked_sub(observation.completed_at)
                .is_none_or(|age| age > MAX_OBSERVATION_AGE)
        {
            return false;
        }
        self.offers.insert(
            pr,
            PrCreationOffer {
                observation,
                base_branch: poll.base_branch.clone(),
                offered_at: now,
                expires_at: now.saturating_add(OFFER_TTL),
                status: OfferStatus::Pending,
            },
        );
        true
    }

    pub fn get(&self, pr: &PrIdentity) -> Option<&PrCreationOffer> {
        self.offers.get(pr)
    }

    pub fn expire(&mut self, now: u64) {
        for offer in self.offers.values_mut() {
            if offer.status == OfferStatus::Pending && now >= offer.expires_at {
                offer.status = OfferStatus::Expired;
            }
        }
    }

    /// Revalidate the exact reviewed worktree/head/base against a fresh read.
    /// Changed evidence never authorizes a different PR or a later revision.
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
        match offer.status {
            OfferStatus::Pending => {}
            OfferStatus::Expired => return Err(DecisionResult::Expired),
            _ => return Err(DecisionResult::AlreadyDecided),
        }
        if decision == OfferDecision::IgnoreOnce {
            offer.status = OfferStatus::Ignored;
            return Err(DecisionResult::Ignored);
        }
        if !fresh_poll.matches(&offer.observation, current_head, now)
            || offer.base_branch != fresh_poll.base_branch
            || fresh_poll.observed_at < offer.offered_at
        {
            offer.status = OfferStatus::EvidenceChanged;
            return Err(DecisionResult::EvidenceChanged);
        }
        // Reserve before handing off; unknown outcomes cannot issue another intent.
        offer.status = OfferStatus::Accepted;
        Ok(RegistrationIntent {
            pr: pr.clone(),
            head: current_head.clone(),
            base_branch: offer.base_branch.clone(),
            idempotency_key: format!("pr-creation:{}/{}", pr.repository(), pr.number()),
        })
    }

    pub fn record_outcome(&mut self, intent: &RegistrationIntent, outcome: CommandOutcome) -> bool {
        let Some(offer) = self.offers.get_mut(&intent.pr) else {
            return false;
        };
        if offer.status != OfferStatus::Accepted
            || intent.head != offer.observation.head
            || intent.base_branch != offer.base_branch
            || intent.idempotency_key
                != format!(
                    "pr-creation:{}/{}",
                    intent.pr.repository(),
                    intent.pr.number()
                )
        {
            return false;
        }
        offer.status = OfferStatus::Finished(outcome);
        true
    }
}

#[cfg(test)]
mod tests;
