//! Akra 의 일을 적는 Gateway 의 사용자 장부와, 일을 맡기는 곳의 설정이다 (plan 65 §4.1, #4436).
use crate::application::port::inbound::project_context_port::PutPieceRequest;
use crate::domain::akra_work::attempt::{Attempt, Receipt};
use crate::domain::akra_work::engine::EngineSettings;
use crate::domain::akra_work::share::{Limits, Place};
use crate::domain::akra_work::speech::{ProjectKey, SpeechPart};
use crate::domain::akra_work::{Said, Work};
use std::collections::{BTreeMap, BTreeSet};

/// 일, 시도, 영수증, 말의 장부이다 (#4439). 보내거나 부르기 전에 먼저 적는다.
pub trait AkraWorkStorePort: Send + Sync {
    /// V3 의 원자적 읽기와 쓰기. 각각의 save 로 대신하지 않는다.
    fn many(&self) -> Option<&dyn ManyProjectStore> {
        None
    }

    /// 말 하나를 적고 장부가 붙인 번호를 돌려준다. `Said::number` 는 읽지 않는다.
    fn say(&self, said: &Said) -> Result<u64, AkraWorkStoreError>;
    /// 번호가 `after` 보다 큰 말을 순서대로 읽는다. 0 이면 처음부터이다.
    fn said(&self, after: u64) -> Result<Vec<Said>, AkraWorkStoreError>;
    fn works(&self) -> Result<Vec<Work>, AkraWorkStoreError>;
    fn work(&self, id: &str) -> Result<Option<Work>, AkraWorkStoreError>;
    /// 일 하나의 시도를 시작한 순서로 읽는다. `None` 이면 모든 일의 것이다: 다른 시도에 이은 PR 과 확인하지 않은
    /// 던지기를 여기서 센다.
    fn attempts(&self, work_id: Option<&str>) -> Result<Vec<Attempt>, AkraWorkStoreError>;
    /// 적은 순서로 읽는다.
    fn receipts(&self, work_id: &str) -> Result<Vec<Receipt>, AkraWorkStoreError>;
    /// 일과 그 변경을 한 번에 적는다. 하나라도 거절되면 아무것도 적지 않는다. `work.version` 이 장부의 것과 같을 때만
    /// 적고, 적은 뒤의 판으로 바꾼다. 새 일의 판은 0 이다.
    fn save(&self, work: &mut Work, change: WorkChange<'_>) -> Result<(), AkraWorkStoreError>;
    /// 같은 거래에 일, 시도, 이 일의 사람 말을 적고, 그 말에 붙인 정확한 번호를 돌려준다.
    fn save_and_say(
        &self,
        work: &mut Work,
        attempts: &[Attempt],
        said: &Said,
    ) -> Result<u64, AkraWorkStoreError>;
}

/// 같은 장부의 여러 프로젝트 기능이다. 하나라도 빠진 구현으로 시작하지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WatchRecord {
    pub work_id: String,
    pub version: u64,
    /// Persisted Work.version at registration (or first reservation of an
    /// inactive legacy watch). It is not the watch's reusable CAS version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adoption_version: Option<u64>,
    pub path: String,
    pub pointer: String,
    pub expected: serde_json::Value,
    pub watch: crate::domain::akra_work::watch::Watch,
    pub last_commit: String,
    pub checked_at: i64,
    pub follow_up: Option<String>,
    pub dot: Option<String>,
    pub repairs_left: u32,
    pub deadline: i64,

    pub failed: bool,
    /// Definite exact-merge refusal for a single reserved repair. Does not
    /// apply to a different request or create new authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_refusal: Option<WatchMergeRefusal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<CiWatch>,
}

/// Durable manual-needed decision, saved before releasing the merge intent.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WatchMergeRefusal {
    pub request_id: String,
    pub adoption_version: Option<u64>,
    pub builder_attempt_id: String,
    pub review_attempt_id: String,
    pub pull: crate::domain::akra_work::attempt::PullRef,
    pub base_sha: String,
    pub reason: WatchMergeRefusalReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatchMergeRefusalReason {
    Unsupported,
    Blocked,
}

/// General checks are notification-only. Old JSON watch rows have no ci field.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CiWatch {
    pub baseline: super::akra_work_code_port::CiSnapshot,
    pub current: Option<super::akra_work_code_port::CiSnapshot>,
    pub decision_digest: String,
    pub reads_left: u32,
    pub until: i64,
    /// Highest verified attempt per run, within the adopted repository/workflow/definition.
    /// Never evict observations to make a stale provider result admissible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<CiAttemptWatermark>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CiAttemptWatermark {
    pub head: String,
    pub cursor: super::akra_work_code_port::CiAttemptCursor,
    /// None means a verified nonterminal attempt, not a failed check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed: Option<bool>,
}

pub trait ManyProjectStore: Send + Sync {
    fn watches(&self) -> StoreResult<Vec<WatchRecord>> {
        Ok(Vec::new())
    }
    /// Read only the watch belonging to this work. Stores should implement a
    /// keyed lookup, so corrupt records of unrelated work do not affect it.
    fn watch_for_work(&self, work_id: &str) -> StoreResult<Option<WatchRecord>> {
        let mut rows = self
            .watches()?
            .into_iter()
            .filter(|row| row.work_id == work_id);
        let row = rows.next();
        if rows.next().is_some() {
            return Err(AkraWorkStoreError::Stale);
        }
        Ok(row)
    }

    /// The prior row version and work version must both match. Save a new repair and its grant together.
    fn set_watch(
        &self,
        _work: &Work,
        _expected: u64,
        _next: Option<&WatchRecord>,
        _update_work: bool,
    ) -> StoreResult<()> {
        Err(AkraWorkStoreError::Stale)
    }

    /// 말, 말의 출처 세대와 일의 상태를 같은 시점에서 읽는다. 말과 그 출처 세대만 after 로 거른다. 예전 말은 legacy_part 로 읽는다.
    fn snapshot(&self, after: u64) -> StoreResult<WorkSnapshot>;

    /// 프로젝트 목록을 연결하지 않은 화면도 답과 출처 정보를 함께 읽는다. 말의 조각은 필요 없다.
    fn conversation(&self, after: u64) -> StoreResult<WorkSnapshot> {
        self.snapshot(after)
    }

    /// 각 조각의 (id, version) 이 중복 방지 키이다. 같은 거래를 다시 보내면 처음 결과를 돌려준다.
    /// 앞선 판과 내용이 다르거나 일부만 겹치면 Stale. 저장한 판의 바로 다음 판만 받는다.
    /// 한 거래 안에서 새로 여는 시도마다 자리를 다시 세고 상한을 확인한다.
    /// 하나라도 거절하면 판과 답의 번호까지 모두 취소한다. 입력은 바꾸지 않는다.
    fn commit(&self, batch: &WorkBatch, limits: Limits) -> StoreResult<CommitResult>;

    /// 모델을 부르기 직전 이 묶음의 모든 원문 번호에 한 번씩 쓴다. 하나라도 네 번 썼으면
    /// 아무것도 바꾸지 않고 false 이다. 다시 시작하거나 묶음이 달라져도 횟수를 잃지 않는다.
    fn reserve_listen(&self, numbers: &[u64]) -> StoreResult<bool>;

    /// 장부에 적힌 뒤에만 맥락에 옮긴다. 같은 조각의 재전송은 put_piece 에서 멱등이다.
    fn pending_pieces(&self) -> StoreResult<Vec<PendingPiece>>;
    fn finish_piece(&self, id: &str) -> StoreResult<()>;
}

pub type StoreResult<T> = Result<T, AkraWorkStoreError>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkSnapshot {
    pub said: Vec<Said>,
    /// 출처가 달린 답 번호와 그 답을 쓸 때 본 프로젝트의 세대이다. 옛 답의 세대를 지금 목록으로 채우지 않는다.
    pub source_projects: BTreeMap<u64, BTreeSet<ProjectKey>>,
    pub works: Vec<Work>,
    pub attempts: Vec<Attempt>,
    pub parts: Vec<SpeechPart>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPiece {
    pub id: String,
    pub request: PutPieceRequest,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkBatch {
    pub works: Vec<Work>,
    pub attempts: Vec<Attempt>,
    pub receipts: Vec<Receipt>,
    pub parts: Vec<SpeechPart>,
    pub said: Vec<Said>,
    pub pieces: Vec<PendingPiece>,
    /// 이 거래에서 출처가 달린 답과 함께 적는다. 화면에 보내는 Said의 일부가 아니다.
    pub source_projects: BTreeSet<ProjectKey>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommitResult {
    /// 각각 요청과 같은 순서이다.
    pub versions: Vec<u64>,
    pub numbers: Vec<u64>,
}

/// 일과 함께 적을 것이다.
#[derive(Clone, Copy, Debug, Default)]
pub struct WorkChange<'a> {
    /// 새 시도와 바뀐 시도이다. 같은 `request_id` 의 메시지는 한 줄이다.
    pub attempts: &'a [Attempt],
    pub receipt: Option<&'a Receipt>,
    /// Akra 가 이 변경과 함께 하는 말이다.
    pub said: Option<&'a Said>,
}

#[derive(Debug)]
pub enum AkraWorkStoreError {
    /// 읽은 뒤에 다른 쓰기가 있었다. 다시 읽고 정한다.
    Stale,
    Full(Place),
    /// 닫힌 시도의 상태나 이은 PR 을 바꾸거나, 영수증을 적으려고 했다. 그만하라는 메시지와 늦게 온 후보는 더할 수 있다.
    AttemptClosed,
    /// 적을 글에 비밀로 보이는 것이 있다.
    SecretInText,
    Storage(anyhow::Error),
}

impl std::fmt::Display for AkraWorkStoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full(_) => formatter.write_str("akra_work_place_full"),
            Self::Stale => formatter.write_str("akra_work_stale"),
            Self::AttemptClosed => formatter.write_str("akra_work_attempt_closed"),
            Self::SecretInText => formatter.write_str("akra_work_secret_in_text"),
            Self::Storage(error) => write!(formatter, "{error:#}"),
        }
    }
}

impl std::error::Error for AkraWorkStoreError {}

/// "Akra 가 일을 맡기는 곳" 의 설정이다 (#4444). 부르거나 보내기 직전마다 `load` 로 다시 읽는다 (#4442).
pub trait EngineSettingsPort: Send + Sync {
    /// 저장한 것이 없으면 `EngineSettings::default()` 이다: dot 은 꺼짐이다. 읽지 못하면 모두 꺼짐이다.
    fn load(&self) -> EngineSettings;
    /// 읽지 못한 것과 꺼 둔 것을 다르게 알려야 하는 곳이 쓴다.
    fn try_load(&self) -> anyhow::Result<EngineSettings> {
        Ok(self.load())
    }
    fn save(&self, settings: &EngineSettings) -> anyhow::Result<()>;
}

/// The trusted, current local Codex model catalog; not a client-provided list.
pub trait EngineModelCatalogPort: Send + Sync {
    fn supports(
        &self,
        choice: &crate::domain::akra_work::engine::ModelChoice,
    ) -> anyhow::Result<bool>;

    /// Check all settings against one catalog. Remote adapters must share one deadline.
    fn unsupported(
        &self,
        choices: &[&crate::domain::akra_work::engine::ModelChoice],
    ) -> anyhow::Result<Vec<crate::domain::akra_work::engine::ModelChoice>> {
        let mut missing = Vec::new();
        for &choice in choices {
            if !self.supports(choice)? {
                missing.push(choice.clone());
            }
        }
        Ok(missing)
    }
}

#[cfg(test)]
mod tests;
