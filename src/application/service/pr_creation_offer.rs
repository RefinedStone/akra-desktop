/*
 * PR 생성 제안의 쓰임새이다 (#2819, plan 20 §6.1). 판단 규칙은 domain 에 있다. 이 서비스는 증거를 읽고, 제안을 저장소
 * 키(저장소, PR 번호)로 한 번만 넣고, 결정과 등록 기록을 한 거래로 남긴다. 각 쓰임새는 커널이 기록할 바뀐 상태를
 * 돌려준다. 같은 관찰을 다시 받으면 키가 막으므로 바뀐 것이 없다.
 *
 * "등록"은 저장소의 등록 기록 하나와 기존 방어 PR 리뷰 한 번이다. PR 검증 큐 항목은 만들지 않는다.
 */
use std::sync::Arc;

use anyhow::{Result, bail};

use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
use crate::application::port::outbound::pr_creation_offer_port::{
    PrCreationEvidencePort, PrCreationOfferCommit, PrCreationOfferJournalPort, PrFlowReviewPort,
};
use crate::domain::kernel_spec::ReasonCode;
pub use crate::domain::pr_creation_offer::{
    CommandOutcome, CompletedCommand, DecisionResult, OfferDecision, OfferStatus,
    PrCreationObservation, PrCreationOffer, PrCreationOfferLedger, PrIdentity, PrPollEvidence,
    RegistrationIntent, WorktreeHead,
};
use crate::domain::pr_creation_offer::{ObservedCommand, PrCreationOfferResolution, PrFlowReview};

/// 새로 연 제안이다. 커널이 `pr_creation_offered` 로 기록한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCreationOffered {
    pub thread_id: String,
    pub pr: PrIdentity,
    pub head_sha: String,
    pub expires_at: u64,
    pub revision: u64,
}

/// 끝난 제안이다. 커널이 `pr_creation_offer_resolved` 로 기록한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCreationOfferResolved {
    pub thread_id: String,
    pub pr: PrIdentity,
    pub resolution: PrCreationOfferResolution,
    /// 등록했을 때만 있다.
    pub review: Option<PrFlowReview>,
}

type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub struct PrCreationOfferService {
    journal: Arc<dyn PrCreationOfferJournalPort>,
    evidence: Arc<dyn PrCreationEvidencePort>,
    review: Arc<dyn PrFlowReviewPort>,
    clock: Clock,
}

impl PrCreationOfferService {
    pub(crate) fn new(
        journal: Arc<dyn PrCreationOfferJournalPort>,
        evidence: Arc<dyn PrCreationEvidencePort>,
        review: Arc<dyn PrFlowReviewPort>,
    ) -> Self {
        Self {
            journal,
            evidence,
            review,
            clock: Arc::new(unix_seconds),
        }
    }

    /// 시험이 시계를 정한다.
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /*
     * 관찰한 명령을 독립된 두 증거와 묶는다. 작업 트리와 GitHub 를 읽으므로 커널 스레드 밖에서 부른다. 모델의 답 글은
     * 여기에 오지 않는다: 입력은 어댑터가 정규화한 명령 항목뿐이다.
     */
    pub(crate) fn correlate(
        evidence: &dyn PrCreationEvidencePort,
        command: &ObservedCommand,
        now: u64,
    ) -> Result<Option<(PrCreationObservation, PrPollEvidence)>> {
        let Some(pr) = command.pr() else {
            return Ok(None);
        };
        let Some(head) = evidence.worktree_head(&command.cwd)? else {
            return Ok(None);
        };
        let Some(observation) = command.observation(head) else {
            return Ok(None);
        };
        let worktree = observation.head().worktree_id.clone();
        Ok(evidence
            .read_pull_request(&worktree, &pr, now)?
            .map(|poll| (observation, poll)))
    }

    /// 제안을 연다. 규칙에 맞지 않거나 같은 PR 을 이미 보았으면 `None` 이다.
    pub fn observe(
        &self,
        observation: PrCreationObservation,
        poll: &PrPollEvidence,
    ) -> Result<Option<PrCreationOffered>> {
        let Some(offer) = PrCreationOffer::open(observation, poll, self.now()) else {
            return Ok(None);
        };
        if !self.journal.insert_new(&offer)? {
            return Ok(None);
        }
        Ok(Some(PrCreationOffered {
            thread_id: offer.observation.thread_id().to_owned(),
            pr: offer.pr().clone(),
            head_sha: offer.observation.head().commit_sha.clone(),
            expires_at: offer.expires_at,
            revision: 1,
        }))
    }

    /// 마감이 지난 제안을 만료로 닫는다.
    pub fn expire(&self) -> Result<Vec<PrCreationOfferResolved>> {
        Ok(self
            .journal
            .expire_due(self.now())?
            .into_iter()
            .map(|stored| resolved(&stored.offer, PrCreationOfferResolution::Expired, None))
            .collect())
    }

    /*
     * 사람의 결정 하나를 적용한다. 판이 다르거나 이미 끝난 제안은 `decision_superseded` 로 거절하고 아무것도 바꾸지
     * 않는다. 등록은 작업 트리와 GitHub 를 새로 읽은 뒤에만 한다. 읽기 자체가 실패하면 상태를 바꾸지 않고 실패한다.
     */
    pub fn decide(
        &self,
        repository: &str,
        number: u64,
        expected_revision: u64,
        decision: OfferDecision,
    ) -> Result<PrCreationOfferResolved> {
        let pr = PrIdentity::new(repository, number).ok_or_else(superseded)?;
        let stored = self
            .journal
            .load(&pr)?
            .filter(|stored| {
                stored.revision == expected_revision && stored.offer.status == OfferStatus::Pending
            })
            .ok_or_else(superseded)?;
        let now = self.now();
        let fresh = match decision {
            OfferDecision::IgnoreOnce => None,
            OfferDecision::Accept => Some(self.fresh_evidence(&stored.offer, &pr, now)?),
        };
        let commit =
            self.journal
                .decide_and_register(&pr, expected_revision, now, &mut |offer| {
                    apply_decision(offer, fresh.as_ref(), now)
                })?;
        let PrCreationOfferCommit::Applied { stored, registered } = commit else {
            return Err(superseded());
        };
        let Some(resolution) = stored.offer.status.resolution() else {
            bail!("the PR creation offer decision left no resolution");
        };
        let review = registered.then(|| self.start_review(&stored.offer));
        Ok(resolved(&stored.offer, resolution, review))
    }

    fn fresh_evidence(
        &self,
        offer: &PrCreationOffer,
        pr: &PrIdentity,
        now: u64,
    ) -> Result<(Option<WorktreeHead>, Option<PrPollEvidence>)> {
        let worktree = &offer.observation.head().worktree_id;
        let head = self.evidence.worktree_head(worktree)?;
        let poll = self.evidence.read_pull_request(worktree, pr, now)?;
        Ok((head, poll))
    }

    fn start_review(&self, offer: &PrCreationOffer) -> PrFlowReview {
        let worktree = &offer.observation.head().worktree_id;
        self.review
            .start_review(worktree, offer.pr())
            .unwrap_or_else(|error| {
                tracing::warn!(error = %error, "registered PR review could not start");
                PrFlowReview::Unavailable
            })
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }
}

type FreshEvidence = (Option<WorktreeHead>, Option<PrPollEvidence>);

/// 거래 안에서 다시 읽은 제안에 결정을 적용한다. 등록이면 의도를 돌려준다.
fn apply_decision(
    offer: &mut PrCreationOffer,
    fresh: Option<&FreshEvidence>,
    now: u64,
) -> Option<RegistrationIntent> {
    let Some(fresh) = fresh else {
        offer.ignore_once(now);
        return None;
    };
    let (Some(head), Some(poll)) = fresh else {
        offer.invalidate(now);
        return None;
    };
    let intent = offer.accept(head, poll, now).ok()?;
    // 등록 기록은 같은 거래에 들어가므로 결과는 알려져 있다.
    offer.record_outcome(&intent, CommandOutcome::Registered);
    Some(intent)
}

fn resolved(
    offer: &PrCreationOffer,
    resolution: PrCreationOfferResolution,
    review: Option<PrFlowReview>,
) -> PrCreationOfferResolved {
    PrCreationOfferResolved {
        thread_id: offer.observation.thread_id().to_owned(),
        pr: offer.pr().clone(),
        resolution,
        review,
    }
}

fn superseded() -> anyhow::Error {
    StoredCommandRejection {
        reason: ReasonCode::DecisionSuperseded,
        message: "the PR creation offer was already decided, expired or changed".to_owned(),
        planning_revision: None,
    }
    .into()
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests;
