//! PR 생성 제안의 출구이다 (#2819, plan 20 §6.1). 증거 읽기, 저장소 기록, 등록 뒤 리뷰 한 번을 나눈다.

use anyhow::Result;

use crate::domain::pr_creation_offer::{
    ObservedCommand, PrCreationOffer, PrFlowReview, PrIdentity, PrPollEvidence, RegistrationIntent,
    WorktreeHead,
};

/// 모델이 아닌 호스트가 읽는 증거이다. 둘 다 실패하면 `Err`, 대상이 없으면 `None` 이다.
pub(crate) trait PrCreationEvidencePort: Send + Sync {
    /// `worktree` 의 저장소 신원, 브랜치, HEAD 이다. git 작업 트리가 아니면 `None` 이다.
    fn worktree_head(&self, worktree: &str) -> Result<Option<WorktreeHead>>;

    /// GitHub 에서 PR 을 새로 읽는다. `worktree` 의 자격 증명을 쓴다. 없는 PR 은 `None` 이다.
    fn read_pull_request(
        &self,
        worktree: &str,
        pr: &PrIdentity,
        now: u64,
    ) -> Result<Option<PrPollEvidence>>;
}

/// 저장한 제안과 그 판이다. 판은 상태를 바꿀 때마다 하나 오른다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredPrCreationOffer {
    pub offer: PrCreationOffer,
    pub revision: u64,
}

/// 결정 하나를 적용한 결과이다. 판이 다르거나 행이 없으면 아무것도 바꾸지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrCreationOfferCommit {
    Applied {
        stored: Box<StoredPrCreationOffer>,
        registered: bool,
    },
    Superseded,
}

/// 제안 하나를 고친다. 등록 의도를 돌려주면 저장소가 같은 거래에서 등록 기록을 넣는다.
pub(crate) type PrCreationOfferChange<'a> =
    &'a mut dyn FnMut(&mut PrCreationOffer) -> Option<RegistrationIntent>;

pub(crate) trait PrCreationOfferJournalPort: Send + Sync {
    /// 처음 본 PR 이면 넣고 `true` 이다. 같은 PR 은 상태와 무관하게 다시 넣지 않는다.
    fn insert_new(&self, offer: &PrCreationOffer) -> Result<bool>;

    /// 증거가 바뀌어 닫힌 같은 PR 의 행을 새 제안으로 다시 연다. 다시 열었으면 새 판이다.
    fn reopen_changed(&self, offer: &PrCreationOffer) -> Result<Option<u64>>;

    fn load(&self, pr: &PrIdentity) -> Result<Option<StoredPrCreationOffer>>;

    /// 기다리는 제안이다. 마감이 지난 것도 만료 기록 전까지 포함한다.
    fn pending(&self) -> Result<Vec<StoredPrCreationOffer>>;

    /// 마감이 지난 기다리는 제안을 만료로 바꾸고 바꾼 것만 돌려준다.
    fn expire_due(&self, now: u64) -> Result<Vec<StoredPrCreationOffer>>;

    /// 하나의 거래에서 판을 확인하고, 결정을 적용하고, 등록 기록을 넣는다. 등록 기록은 PR 마다 하나이다.
    fn decide_and_register(
        &self,
        pr: &PrIdentity,
        expected_revision: u64,
        now: u64,
        change: PrCreationOfferChange<'_>,
    ) -> Result<PrCreationOfferCommit>;

    /// 리뷰 시작을 아직 적지 않은 등록이다. 등록 거래 뒤에 프로세스가 멈춘 경우이다.
    fn unreviewed(&self) -> Result<Vec<StoredPrCreationOffer>>;

    /// 등록 하나의 리뷰 시작을 한 번만 적는다. 이미 적혀 있으면 `false` 이고 바꾸지 않는다.
    fn claim_review(&self, pr: &PrIdentity, review: PrFlowReview) -> Result<bool>;
}

/// 등록한 PR 의 방어 리뷰 한 번이다.
pub(crate) trait PrFlowReviewPort: Send + Sync {
    /// 이 저장소의 PR 리뷰가 켜져 있는지 읽는다. 설정과 git 을 읽으므로 커널 스레드 밖에서 부른다.
    fn review_enabled(&self, worktree: &str, pr: &PrIdentity) -> Result<bool>;

    /// 리뷰를 바탕 일로 시작하고 기다리지 않는다. 시작 뒤의 실패는 로그에만 남는다.
    fn start_review(&self, worktree: &str, pr: &PrIdentity);
}

/// Gateway 가 본 클라이언트 명령을 그 저장소 커널에 넘기는 출구이다. 중계 고리에서 부르므로 기다리지 않는다.
pub(crate) trait ObservedCommandPort: Send + Sync {
    fn command_completed(&self, folder: &str, command: ObservedCommand);
}
