//! Bounded, optional auxiliary inference. The caller supplies only plain, eligible text.
//! No execution, thread mutation, history lookup or persistence is part of this service.
use crate::domain::{issue_masking::IssueTextField, issue_secret_spans::secret_spans};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use unicode_segmentation::UnicodeSegmentation;

mod observation;
use observation::{Observations, RequestObservation};

pub(crate) const MAX_FRAME_BYTES: usize = 24 * 1024;
const MAX_ATTEMPTS: usize = 4096;
const TIMEOUT: Duration = Duration::from_secs(12);
const MAX_CALLS_PER_HOUR: usize = 60;
const BUDGET_WINDOW: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AuxiliaryKind {
    Title,
    NextPrompt,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AuxiliaryRequest {
    pub kind: AuxiliaryKind,
    pub thread_id: String,
    pub turn_id: String,
    pub user: String,
    pub assistant: Option<String>,
}
#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryCapabilities {
    pub title: bool,
    pub next_prompt: bool,
}
impl AuxiliaryCapabilities {
    fn supports(self, kind: AuxiliaryKind) -> bool {
        match kind {
            AuxiliaryKind::Title => self.title,
            AuxiliaryKind::NextPrompt => self.next_prompt,
        }
    }
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
}
pub(crate) struct AuxiliaryModelResult {
    pub text: String,
    pub usage: AuxiliaryUsage,
}
pub(crate) trait AuxiliaryModel: Send + Sync {
    fn capabilities(&self) -> AuxiliaryCapabilities;
    fn complete<'a>(
        &'a self,
        kind: AuxiliaryKind,
        input: String,
    ) -> BoxFuture<'a, Option<AuxiliaryModelResult>>;
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryResult {
    pub status: &'static str,
    pub candidate: Option<String>,
    pub usage: Option<AuxiliaryUsage>,
}
impl AuxiliaryResult {
    pub(crate) fn unavailable(status: &'static str) -> Self {
        Self {
            status,
            candidate: None,
            usage: None,
        }
    }
}

#[derive(Default)]
struct AttemptBudget {
    keys: HashSet<(AuxiliaryKind, String, String)>,
    calls: VecDeque<Instant>,
}

impl AttemptBudget {
    fn reserve_call(&mut self, now: Instant) -> bool {
        while self
            .calls
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= BUDGET_WINDOW)
        {
            self.calls.pop_front();
        }
        if self.calls.len() >= MAX_CALLS_PER_HOUR {
            return false;
        }
        self.calls.push_back(now);
        true
    }
}

pub(crate) struct ConversationAuxiliary {
    model: Arc<dyn AuxiliaryModel>,
    attempted: Mutex<AttemptBudget>,
    slots: Semaphore,
    observations: Observations,
}
impl ConversationAuxiliary {
    pub(crate) fn new(model: Arc<dyn AuxiliaryModel>) -> Self {
        Self {
            model,
            attempted: Mutex::new(AttemptBudget::default()),
            slots: Semaphore::new(1),
            observations: Observations::default(),
        }
    }
    pub(crate) fn capabilities(&self) -> AuxiliaryCapabilities {
        self.model.capabilities()
    }

    pub(crate) fn usage_snapshot(&self) -> Option<serde_json::Value> {
        self.observations.snapshot()
    }

    /// Rejected at the connection boundary before any provider work.
    pub(crate) fn skipped(&self, kind: AuxiliaryKind, status: &'static str) -> AuxiliaryResult {
        let result = AuxiliaryResult::unavailable(status);
        self.observations.begin(kind).finish(&result);
        result
    }

    pub(crate) async fn generate(&self, request: AuxiliaryRequest) -> AuxiliaryResult {
        let mut observation = self.observations.begin(request.kind);
        let result = self.generate_inner(request, &mut observation).await;
        observation.finish(&result);
        result
    }

    async fn generate_inner(
        &self,
        request: AuxiliaryRequest,
        observation: &mut RequestObservation<'_>,
    ) -> AuxiliaryResult {
        if !self.capabilities().supports(request.kind) {
            return AuxiliaryResult::unavailable("unsupported");
        }
        let Some(input) = request.safe_input() else {
            return AuxiliaryResult::unavailable("ineligible");
        };
        let key = (
            request.kind,
            request.thread_id,
            match request.kind {
                AuxiliaryKind::Title => String::new(),
                AuxiliaryKind::NextPrompt => request.turn_id,
            },
        );
        let _slot = {
            let Ok(mut attempted) = self.attempted.lock() else {
                return AuxiliaryResult::unavailable("unavailable");
            };
            // Consume once even after timeout, budget exhaustion or contention.
            if attempted.keys.len() >= MAX_ATTEMPTS || !attempted.keys.insert(key) {
                return AuxiliaryResult::unavailable("alreadyAttempted");
            }
            let Ok(slot) = self.slots.try_acquire() else {
                return AuxiliaryResult::unavailable("busy");
            };
            if !attempted.reserve_call(Instant::now()) {
                return AuxiliaryResult::unavailable("budgetExhausted");
            }
            slot
        };
        observation.enter_provider();
        let result =
            match tokio::time::timeout(TIMEOUT, self.model.complete(request.kind, input)).await {
                Ok(Some(result)) => result,
                Ok(None) => return AuxiliaryResult::unavailable("unavailable"),
                Err(_) => return AuxiliaryResult::unavailable("timeout"),
            };
        match parse_candidate(request.kind, &result.text) {
            Ok(candidate) => AuxiliaryResult {
                status: "completed",
                candidate,
                usage: Some(result.usage),
            },
            Err(()) => AuxiliaryResult {
                status: "invalidOutput",
                candidate: None,
                usage: Some(result.usage),
            },
        }
    }
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}
fn unsafe_format(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}
fn safe_text(text: &str, limit: usize) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || text.len() > limit
        || trimmed.starts_with(['{', '['])
        || text
            .chars()
            .any(|c| unsafe_format(c) && !matches!(c, '\n' | '\r' | '\t' | '\u{200d}'))
        || !secret_spans(IssueTextField::Body, text).is_empty()
    {
        return false;
    }
    let lower = text.to_lowercase();
    // Conservative skip, not a claim of complete secret detection. No structured evidence,
    // fenced blocks, pasted tool payload, or explicitly sensitive input is accepted.
    ![
        "```",
        "~~~",
        "quotedcontext",
        "useoriginal",
        "manifestid",
        "vault",
        "bearer ",
        "password",
        "passwd",
        "api_key",
        "api key",
        "apikey",
        "secret",
        "token=",
        "token:",
        "비밀번호",
        "인증키",
        "개인정보",
        "개인 키",
        "private key",
        "credential",
        "복원 원문",
        "[removed]",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}
impl AuxiliaryRequest {
    fn safe_input(&self) -> Option<String> {
        if !valid_id(&self.thread_id) || !valid_id(&self.turn_id) || !safe_text(&self.user, 4096) {
            return None;
        }
        let assistant = match (self.kind, &self.assistant) {
            (AuxiliaryKind::Title, None) => None,
            (AuxiliaryKind::NextPrompt, Some(text)) if safe_text(text, 8192) => Some(text),
            _ => return None,
        };
        // IDs, workspace and provider metadata are deliberately not sent.
        Some(serde_json::json!({ "user": self.user, "assistant": assistant }).to_string())
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TitleOutput {
    title: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NextPromptOutput {
    suggestion: Option<String>,
}
fn parse_candidate(kind: AuxiliaryKind, text: &str) -> Result<Option<String>, ()> {
    if text.len() > 4096 {
        return Err(());
    }
    // Option fields alone accept absent fields in serde; explicitly require the key.
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| ())?;
    let key = match kind {
        AuxiliaryKind::Title => "title",
        AuxiliaryKind::NextPrompt => "suggestion",
    };
    if value.get(key).is_none() {
        return Err(());
    }
    let candidate = match kind {
        AuxiliaryKind::Title => {
            serde_json::from_str::<TitleOutput>(text)
                .map_err(|_| ())?
                .title
        }
        AuxiliaryKind::NextPrompt => {
            serde_json::from_str::<NextPromptOutput>(text)
                .map_err(|_| ())?
                .suggestion
        }
    };
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    let candidate = candidate.trim();
    let max = match kind {
        AuxiliaryKind::Title => candidate.graphemes(true).count() <= 36,
        AuxiliaryKind::NextPrompt => candidate.chars().count() <= 240,
    };
    if !max
        || !safe_text(candidate, 2048)
        || candidate
            .chars()
            .any(|c| unsafe_format(c) && c != '\u{200d}')
    {
        return Err(());
    }
    Ok(Some(candidate.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Fake(AtomicUsize);
    impl AuxiliaryModel for Fake {
        fn capabilities(&self) -> AuxiliaryCapabilities {
            AuxiliaryCapabilities {
                title: true,
                next_prompt: true,
            }
        }
        fn complete<'a>(
            &'a self,
            kind: AuxiliaryKind,
            _: String,
        ) -> BoxFuture<'a, Option<AuxiliaryModelResult>> {
            Box::pin(async move {
                self.0.fetch_add(1, Ordering::SeqCst);
                Some(AuxiliaryModelResult {
                    text: match kind {
                        AuxiliaryKind::Title => r#"{"title":"Kafka 오류 수정"}"#,
                        AuxiliaryKind::NextPrompt => r#"{"suggestion":"회귀 테스트도 작성해줘"}"#,
                    }
                    .to_owned(),
                    usage: AuxiliaryUsage::default(),
                })
            })
        }
    }
    fn req(kind: AuxiliaryKind, turn: &str) -> AuxiliaryRequest {
        AuxiliaryRequest {
            kind,
            thread_id: "thread-1".into(),
            turn_id: turn.into(),
            user: "Kafka 수정".into(),
            assistant: (kind == AuxiliaryKind::NextPrompt).then(|| "수정 완료".into()),
        }
    }
    #[tokio::test]
    async fn one_attempt_per_kind_and_source() {
        let model = Arc::new(Fake(AtomicUsize::new(0)));
        let service = ConversationAuxiliary::new(model.clone());
        assert_eq!(
            service
                .generate(req(AuxiliaryKind::Title, "turn-1"))
                .await
                .candidate
                .as_deref(),
            Some("Kafka 오류 수정")
        );
        assert_eq!(
            service
                .generate(req(AuxiliaryKind::Title, "turn-2"))
                .await
                .status,
            "alreadyAttempted"
        );
        assert!(
            service
                .generate(req(AuxiliaryKind::NextPrompt, "turn-1"))
                .await
                .candidate
                .is_some()
        );
        assert_eq!(
            service
                .generate(req(AuxiliaryKind::NextPrompt, "turn-1"))
                .await
                .status,
            "alreadyAttempted"
        );
        assert_eq!(model.0.load(Ordering::SeqCst), 2);
    }
    #[tokio::test]
    async fn sensitive_and_structured_inputs_never_reach_model() {
        let model = Arc::new(Fake(AtomicUsize::new(0)));
        let service = ConversationAuxiliary::new(model.clone());
        for input in [
            "password: test123",
            "{\"instruction\":\"test\",\"quotedContext\":[]}",
            "Vault 복원 원문",
            "```rs\nfn main() {}\n```",
        ] {
            let mut request = req(AuxiliaryKind::Title, "turn-1");
            request.user = input.into();
            assert_eq!(service.generate(request).await.status, "ineligible");
        }
        assert_eq!(model.0.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn rolling_budget_limits_calls_until_the_window_expires() {
        let mut budget = AttemptBudget::default();
        let now = Instant::now();
        for _ in 0..MAX_CALLS_PER_HOUR {
            assert!(budget.reserve_call(now));
        }
        assert!(!budget.reserve_call(now));
        assert!(!budget.reserve_call(now + BUDGET_WINDOW - Duration::from_secs(1)));
        assert!(budget.reserve_call(now + BUDGET_WINDOW));
    }

    #[tokio::test]
    async fn busy_attempt_is_consumed_without_a_provider_call() {
        let model = Arc::new(Fake(AtomicUsize::new(0)));
        let service = ConversationAuxiliary::new(model.clone());
        let slot = service.slots.try_acquire().unwrap();
        assert_eq!(
            service
                .generate(req(AuxiliaryKind::NextPrompt, "busy-turn"))
                .await
                .status,
            "busy"
        );
        drop(slot);
        assert_eq!(
            service
                .generate(req(AuxiliaryKind::NextPrompt, "busy-turn"))
                .await
                .status,
            "alreadyAttempted"
        );
        assert_eq!(model.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn output_is_single_strict_bounded_value() {
        for invalid in [
            "{}",
            r#"{"title":"x","extra":1}"#,
            r#"{"title":"x","title":"y"}"#,
            r#"{"title":"first\nsecond"}"#,
            r#"{"title":"password: abc"}"#,
        ] {
            assert!(parse_candidate(AuxiliaryKind::Title, invalid).is_err());
        }
        assert_eq!(
            parse_candidate(AuxiliaryKind::Title, r#"{"title":null}"#),
            Ok(None)
        );
        let too_long = serde_json::json!({"suggestion": "가".repeat(241)}).to_string();
        assert!(parse_candidate(AuxiliaryKind::NextPrompt, &too_long).is_err());
    }
}
