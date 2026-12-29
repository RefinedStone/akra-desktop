//! Akra 의 일을 적는 Gateway 의 사용자 장부와, 일을 맡기는 곳의 설정이다 (plan 65 §4.1, #4436).
use crate::domain::akra_work::attempt::{Attempt, Receipt};
use crate::domain::akra_work::engine::EngineSettings;
use crate::domain::akra_work::{Said, Work};

/// 일, 시도, 영수증, 말의 장부이다 (#4439). 보내거나 부르기 전에 먼저 적는다.
pub trait AkraWorkStorePort: Send + Sync {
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
    /// 닫힌 시도의 상태나 이은 PR 을 바꾸거나, 영수증을 적으려고 했다. 그만하라는 메시지와 늦게 온 후보는 더할 수 있다.
    AttemptClosed,
    /// 적을 글에 비밀로 보이는 것이 있다.
    SecretInText,
    Storage(anyhow::Error),
}

impl std::fmt::Display for AkraWorkStoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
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
}
