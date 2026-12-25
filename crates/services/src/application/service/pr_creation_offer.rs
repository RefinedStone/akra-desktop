/*
 * PR 생성 제안의 쓰임새이다 (#2819, plan 20 §6.1). 판단 규칙은 domain 에 있다. 이 서비스는 증거를 읽고, 제안을 저장소
 * 키(저장소, PR 번호)로 한 번만 넣고, 결정과 등록 기록을 한 거래로 남긴다. 각 쓰임새는 커널이 기록할 바뀐 상태를
 * 돌려준다. 같은 관찰을 다시 받으면 키가 막으므로 바뀐 것이 없다.
 *
 * "등록"은 저장소의 등록 기록 하나와 기존 방어 PR 리뷰 한 번이다. PR 검증 큐 항목은 만들지 않는다. git, GitHub, 리뷰
 * 설정 읽기는 `correlate`, `read_decision_evidence`, `recover_reviews` 에만 있다. 커널 스레드는 이 셋을 부르지 않는다.
 */
use std::sync::Arc;

use anyhow::{Result, bail};

use crate::application::port::inbound::stored_command_port::StoredCommandRejection;
use crate::application::port::outbound::pr_creation_offer_port::{
    PrCreationEvidencePort, PrCreationOfferCommit, PrCreationOfferJournalPort, PrFlowReviewPort,
    StoredPrCreationOffer,
};
use crate::domain::kernel_spec::ReasonCode;
pub use crate::domain::pr_creation_offer::{
    CommandOutcome, CompletedCommand, DecisionResult, OfferDecision, OfferStatus,
    PrCreationObservation, PrCreationOffer, PrCreationOfferLedger, PrIdentity, PrPollEvidence,
    RegistrationIntent, WorktreeHead,
};
use crate::domain::pr_creation_offer::{
    ObservedCommand, PrCreationOfferResolution, PrDecisionEvidence, PrFlowReview,
};

/// 새로 연 제안이다. 커널이 `pr_creation_offered` 로 기록한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCreationOffered {
    pub thread_id: String,
    pub pr: PrIdentity,
    pub head_sha: String,
    pub expires_at: u64,
    pub revision: u64,
}

/*
 * 결정 하나의 결과이다. `changed` 가 거짓이면 이미 끝난 제안의 지금 상태이다: 기록할 것이 없다. 다시 열었으면
 * (`Revalidated`) 커널은 새 판의 `pr_creation_offered` 를, 그 밖에는 `pr_creation_offer_resolved` 를 기록한다.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCreationOfferResolved {
    pub thread_id: String,
    pub pr: PrIdentity,
    pub resolution: PrCreationOfferResolution,
    /// 등록했을 때만 있다.
    pub review: Option<PrFlowReview>,
    pub changed: bool,
    pub revision: u64,
    pub head_sha: String,
    pub expires_at: u64,
}

type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub struct PrCreationOfferService {
    journal: Arc<dyn PrCreationOfferJournalPort>,
    evidence: Arc<dyn PrCreationEvidencePort>,
    review: Arc<dyn PrFlowReviewPort>,
    clock: Clock,
}

impl PrCreationOfferService {
    pub fn new(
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
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /*
     * 관찰한 명령을 독립된 두 증거와 묶는다. 작업 트리와 GitHub 를 읽으므로 커널 스레드 밖에서 부른다. 모델의 답 글은
     * 여기에 오지 않는다: 입력은 어댑터가 정규화한 명령 항목뿐이다. 명령 폴더의 작업 트리는 대화 폴더의 작업 트리와
     * 같아야 한다: 다른 저장소나 다른 작업 트리에서 만든 PR 은 이 대화의 제안이 아니다.
     */
    pub fn correlate(
        evidence: &dyn PrCreationEvidencePort,
        folder: &str,
        command: &ObservedCommand,
        now: u64,
    ) -> Result<Option<(PrCreationObservation, PrPollEvidence)>> {
        let Some(pr) = command.pr() else {
            return Ok(None);
        };
        let Some(head) = evidence.worktree_head(&command.cwd)? else {
            return Ok(None);
        };
        let folder_worktree = evidence
            .worktree_head(folder)?
            .map(|folder_head| folder_head.worktree_id);
        if folder_worktree.as_deref() != Some(head.worktree_id.as_str()) {
            return Ok(None);
        }
        let Some(observation) = command.observation(head) else {
            return Ok(None);
        };
        let worktree = observation.head().worktree_id.clone();
        Ok(evidence
            .read_pull_request(&worktree, &pr, now)?
            .map(|poll| (observation, poll)))
    }

    /// 제안을 연다. 규칙에 맞지 않거나 같은 PR 을 이미 보았으면 `None` 이다. 증거가 바뀌어 닫힌 제안은 다시 연다.
    pub fn observe(
        &self,
        observation: PrCreationObservation,
        poll: &PrPollEvidence,
    ) -> Result<Option<PrCreationOffered>> {
        let Some(offer) = PrCreationOffer::open(observation, poll, self.now()) else {
            return Ok(None);
        };
        let revision = if self.journal.insert_new(&offer)? {
            1
        } else {
            match self.journal.reopen_changed(&offer)? {
                Some(revision) => revision,
                None => return Ok(None),
            }
        };
        Ok(Some(offered(&offer, revision)))
    }

    /// 마감이 지난 제안을 만료로 닫는다.
    pub fn expire(&self) -> Result<Vec<PrCreationOfferResolved>> {
        Ok(self
            .journal
            .expire_due(self.now())?
            .into_iter()
            .map(|stored| resolved(&stored, PrCreationOfferResolution::Expired, None, true))
            .collect())
    }

    /*
     * 등록 결정에 쓸 증거를 읽는다. 작업 트리, GitHub, 리뷰 설정을 읽으므로 커널 스레드 밖에서 부른다. 기다리는 제안이
     * 없으면 읽지 않는다: 결정은 어차피 지금 상태를 답한다.
     */
    pub fn read_decision_evidence(
        &self,
        repository: &str,
        number: u64,
    ) -> Result<PrDecisionEvidence> {
        let pending = PrIdentity::new(repository, number)
            .map(|pr| self.journal.load(&pr))
            .transpose()?
            .flatten()
            .filter(|stored| stored.offer.status == OfferStatus::Pending);
        let Some(stored) = pending else {
            return Ok(PrDecisionEvidence {
                head: None,
                poll: None,
                review: PrFlowReview::Unavailable,
            });
        };
        let worktree = &stored.offer.observation.head().worktree_id;
        let pr = stored.offer.pr();
        Ok(PrDecisionEvidence {
            head: self.evidence.worktree_head(worktree)?,
            poll: self.evidence.read_pull_request(worktree, pr, self.now())?,
            review: self.review_plan(worktree, pr),
        })
    }

    /*
     * 사람의 결정 하나를 적용한다. 이미 끝난 제안은 바꾸지 않고 그 상태를 답한다. 기다리는 제안의 판이 다르면
     * `decision_superseded` 로 거절한다. 등록은 커널 밖에서 새로 읽은 `evidence` 로만 한다. 없으면 여기서 읽는다.
     */
    pub fn decide(
        &self,
        repository: &str,
        number: u64,
        expected_revision: u64,
        decision: OfferDecision,
        evidence: Option<PrDecisionEvidence>,
    ) -> Result<PrCreationOfferResolved> {
        let pr = PrIdentity::new(repository, number).ok_or_else(superseded)?;
        let stored = self.journal.load(&pr)?.ok_or_else(superseded)?;
        if let Some(resolution) = stored.offer.status.resolution() {
            return Ok(resolved(&stored, resolution, None, false));
        }
        if stored.offer.status != OfferStatus::Pending || stored.revision != expected_revision {
            return Err(superseded());
        }
        let evidence = match (decision, evidence) {
            (OfferDecision::IgnoreOnce, _) => None,
            (OfferDecision::Accept, Some(evidence)) => Some(evidence),
            (OfferDecision::Accept, None) => Some(self.read_decision_evidence(repository, number)?),
        };
        let now = self.now();
        let commit =
            self.journal
                .decide_and_register(&pr, expected_revision, now, &mut |offer| {
                    apply_decision(offer, evidence.as_ref(), now)
                })?;
        let PrCreationOfferCommit::Applied { stored, registered } = commit else {
            return Err(superseded());
        };
        let resolution = match (stored.offer.status, stored.offer.status.resolution()) {
            (_, Some(resolution)) => resolution,
            (OfferStatus::Pending, None) => PrCreationOfferResolution::Revalidated,
            _ => bail!("the PR creation offer decision left no resolution"),
        };
        let review = match evidence {
            Some(evidence) if registered => Some(self.claim_review(&stored.offer, evidence.review)),
            _ => None,
        };
        Ok(resolved(&stored, resolution, review, true))
    }

    /*
     * 등록 거래 뒤, 리뷰 시작을 적기 전에 멈춘 등록을 마친다. 등록마다 리뷰 시작은 한 번만 적고 한 번만 시도한다.
     * 설정을 읽으므로 커널 스레드 밖에서 부른다. 돌려준 끝은 커널이 기록한다.
     */
    pub fn recover_reviews(&self) -> Result<Vec<PrCreationOfferResolved>> {
        let mut recovered = Vec::new();
        for stored in self.journal.unreviewed()? {
            let worktree = &stored.offer.observation.head().worktree_id;
            let plan = self.review_plan(worktree, stored.offer.pr());
            if !self.journal.claim_review(stored.offer.pr(), plan)? {
                continue;
            }
            if plan == PrFlowReview::Started {
                self.review.start_review(worktree, stored.offer.pr());
            }
            recovered.push(resolved(
                &stored,
                PrCreationOfferResolution::Registered,
                Some(plan),
                true,
            ));
        }
        Ok(recovered)
    }

    fn review_plan(&self, worktree: &str, pr: &PrIdentity) -> PrFlowReview {
        match self.review.review_enabled(worktree, pr) {
            Ok(true) => PrFlowReview::Started,
            Ok(false) => PrFlowReview::ReviewOff,
            Err(error) => {
                tracing::warn!(error = %error, "PR review settings could not be read");
                PrFlowReview::Unavailable
            }
        }
    }

    /// 리뷰 시작을 먼저 적고 그 다음에 시작한다. 이미 적혀 있으면 다시 시작하지 않는다.
    fn claim_review(&self, offer: &PrCreationOffer, plan: PrFlowReview) -> PrFlowReview {
        match self.journal.claim_review(offer.pr(), plan) {
            Ok(true) if plan == PrFlowReview::Started => {
                self.review
                    .start_review(&offer.observation.head().worktree_id, offer.pr());
                plan
            }
            Ok(_) => plan,
            Err(error) => {
                tracing::warn!(error = %error, "registered PR review could not be claimed");
                PrFlowReview::Unavailable
            }
        }
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }
}

/// 거래 안에서 다시 읽은 제안에 결정을 적용한다. 등록이면 의도를 돌려준다.
fn apply_decision(
    offer: &mut PrCreationOffer,
    evidence: Option<&PrDecisionEvidence>,
    now: u64,
) -> Option<RegistrationIntent> {
    let Some(evidence) = evidence else {
        offer.ignore_once(now);
        return None;
    };
    let (Some(head), Some(poll)) = (&evidence.head, &evidence.poll) else {
        offer.invalidate(now);
        return None;
    };
    if offer.revalidate(head, poll, now) {
        return None;
    }
    let intent = offer.accept(head, poll, now).ok()?;
    // 등록 기록은 같은 거래에 들어가므로 결과는 알려져 있다.
    offer.record_outcome(&intent, CommandOutcome::Registered);
    Some(intent)
}

fn offered(offer: &PrCreationOffer, revision: u64) -> PrCreationOffered {
    PrCreationOffered {
        thread_id: offer.observation.thread_id().to_owned(),
        pr: offer.pr().clone(),
        head_sha: offer.observation.head().commit_sha.clone(),
        expires_at: offer.expires_at,
        revision,
    }
}

fn resolved(
    stored: &StoredPrCreationOffer,
    resolution: PrCreationOfferResolution,
    review: Option<PrFlowReview>,
    changed: bool,
) -> PrCreationOfferResolved {
    let offer = &stored.offer;
    PrCreationOfferResolved {
        thread_id: offer.observation.thread_id().to_owned(),
        pr: offer.pr().clone(),
        resolution,
        review,
        changed,
        revision: stored.revision,
        head_sha: offer.observation.head().commit_sha.clone(),
        expires_at: offer.expires_at,
    }
}

fn superseded() -> anyhow::Error {
    StoredCommandRejection {
        reason: ReasonCode::DecisionSuperseded,
        message: "the PR creation offer changed since it was shown; read it again".to_owned(),
        planning_revision: None,
    }
    .into()
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, ceil_unix_seconds)
}

/// Keep the service clock on the same rounded-up second boundary as the
/// command-completion and observation timestamps.
fn ceil_unix_seconds(elapsed: std::time::Duration) -> u64 {
    let seconds = elapsed.as_secs();
    if elapsed.subsec_nanos() == 0 {
        seconds
    } else {
        seconds.saturating_add(1)
    }
}

#[cfg(test)]
mod tests;
