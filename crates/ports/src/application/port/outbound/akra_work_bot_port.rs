//! A single isolated, read-only delegation. No session handle crosses this port.
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::domain::akra_work::engine::ModelChoice;

pub struct AkraWorkBotRequest<'a> {
    pub instructions: &'a str,
    pub data: &'a str,
    pub output_schema: serde_json::Value,
    pub model: Option<&'a ModelChoice>,
}

pub trait AkraWorkBotPort: Send + Sync {
    /// The adapter reports execution delivery via the closed ModelFailure type.
    fn tracks_dispatch(&self) -> bool {
        false
    }

    /// 설치한 Codex 가 이 port 가 받는 판보다 오래되었으면 그 판이다. 모르면 없다. 부르지 않으므로 예산과 시도를 쓰지 않는다.
    fn old_codex(&self) -> Option<String> {
        None
    }

    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
    ) -> anyhow::Result<String>;
}
