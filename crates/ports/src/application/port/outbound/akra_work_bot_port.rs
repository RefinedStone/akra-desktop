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
    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        cancellation: &AtomicBool,
        timeout: Duration,
    ) -> anyhow::Result<String>;
}
