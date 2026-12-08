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
pub(crate) const MAX_PRIOR_USERS: usize = 8;
const MAX_PRIOR_BYTES: usize = 4096;
const MAX_CONTEXT_INPUT_BYTES: usize = 16 * 1024;

/// Only previously observed, completed plain user turns may contribute.
pub(crate) fn valid_prior_users(users: &[String]) -> bool {
    users.len() <= MAX_PRIOR_USERS
        && users.iter().all(|text| safe_text(text, 4096))
        && serde_json::to_vec(users).is_ok_and(|data| data.len() <= MAX_PRIOR_BYTES)
}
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
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AuxiliaryRequest {
    pub kind: AuxiliaryKind,
    pub thread_id: String,
    pub turn_id: String,
    pub user: String,
    pub assistant: Option<String>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AuxiliaryBackend {
    Codex,
    ResponsesApi,
}
#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryCapabilities {
    pub title: bool,
    pub next_prompt: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<AuxiliaryBackend>,
}
impl AuxiliaryCapabilities {
    pub(crate) fn supports(self, kind: AuxiliaryKind) -> bool {
        match kind {
            AuxiliaryKind::Title => self.title,
            AuxiliaryKind::NextPrompt => self.next_prompt,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AuxiliaryUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    /// A locally observed lower bound, not evidence of the provider's final total.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

impl AuxiliaryUsage {
    fn has_tokens(&self) -> bool {
        self.input_tokens.is_some() || self.output_tokens.is_some() || self.cached_tokens.is_some()
    }

    fn normalize(&mut self) {
        if self
            .cached_tokens
            .zip(self.input_tokens)
            .is_some_and(|(cached, input)| cached > input)
        {
            self.cached_tokens = None;
        }
    }

    fn merge_cumulative(&mut self, other: &Self) {
        self.input_tokens = self.input_tokens.max(other.input_tokens);
        self.output_tokens = self.output_tokens.max(other.output_tokens);
        self.cached_tokens = self.cached_tokens.max(other.cached_tokens);
        self.normalize();
    }
}

/// One request's cumulative observations. A terminal receipt seals it exactly
/// once. Late reports from a cancelled worker cannot mutate the ledger.
#[derive(Clone, Default)]
pub(crate) struct AuxiliaryUsageProgress(Arc<Mutex<UsageProgressState>>);

#[derive(Default)]
struct UsageProgressState {
    latest: Option<AuxiliaryUsage>,
    sealed: bool,
}

impl AuxiliaryUsageProgress {
    pub(crate) fn report(&self, mut usage: AuxiliaryUsage) {
        usage.normalize();
        if !usage.has_tokens() {
            return;
        }
        usage.partial = true;
        if let Ok(mut state) = self.0.lock()
            && !state.sealed
        {
            if let Some(latest) = &mut state.latest {
                latest.merge_cumulative(&usage);
            } else {
                state.latest = Some(usage);
            }
        }
    }

    fn seal(&self, mut terminal: Option<AuxiliaryUsage>) -> Option<AuxiliaryUsage> {
        let Ok(mut state) = self.0.lock() else {
            return terminal;
        };
        if state.sealed {
            return None;
        }
        state.sealed = true;
        let progress = state.latest.take();
        if let Some(final_usage) = &mut terminal {
            final_usage.normalize();
            if let Some(progress) = progress {
                let previous = final_usage.clone();
                final_usage.merge_cumulative(&progress);
                // Preserve earlier known fields (or a larger cumulative total)
                // if the terminal report is missing, partial, or contradictory.
                if *final_usage != previous {
                    final_usage.partial = true;
                }
            }
        } else {
            terminal = progress;
        }
        terminal.filter(AuxiliaryUsage::has_tokens)
    }
}

pub(crate) enum AuxiliaryModelOutcome {
    Text(String),
    Incomplete,
    Refused,
    InvalidOutput,
    ProviderError,
    RateLimited,
}
pub(crate) struct AuxiliaryModelResult {
    pub outcome: AuxiliaryModelOutcome,
    pub usage: Option<AuxiliaryUsage>,
}
pub(crate) trait AuxiliaryModel: Send + Sync {
    fn capabilities(&self) -> AuxiliaryCapabilities;
    fn complete<'a>(
        &'a self,
        kind: AuxiliaryKind,
        input: String,
        progress: AuxiliaryUsageProgress,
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
        let mut result = AuxiliaryResult::unavailable(status);
        self.observations.begin(kind).finish(&mut result);
        result
    }

    /// Construct the receipt at Gateway admission, before spawning/polling the job.
    /// Dropping an unpolled future still accounts for the cancelled request.
    #[cfg(test)]
    pub(crate) fn generate(
        self: &Arc<Self>,
        request: AuxiliaryRequest,
    ) -> impl std::future::Future<Output = AuxiliaryResult> + Send + 'static {
        self.generate_for(request, TIMEOUT)
    }

    #[cfg(test)]
    fn generate_for(
        self: &Arc<Self>,
        request: AuxiliaryRequest,
        timeout: Duration,
    ) -> impl std::future::Future<Output = AuxiliaryResult> + Send + 'static {
        self.generate_context_for(request, Vec::new(), timeout)
    }

    /// Context is supplied only by Gateway observation, never by wire params.
    pub(crate) fn generate_with_context(
        self: &Arc<Self>,
        request: AuxiliaryRequest,
        prior_users: Vec<String>,
    ) -> impl std::future::Future<Output = AuxiliaryResult> + Send + 'static {
        self.generate_context_for(request, prior_users, TIMEOUT)
    }

    fn generate_context_for(
        self: &Arc<Self>,
        request: AuxiliaryRequest,
        prior_users: Vec<String>,
        timeout: Duration,
    ) -> impl std::future::Future<Output = AuxiliaryResult> + Send + 'static {
        let mut observation = self.observations.begin(request.kind);
        let service = self.clone();
        async move {
            let mut result = service
                .generate_inner(request, prior_users, &mut observation, timeout)
                .await;
            observation.finish(&mut result);
            result
        }
    }

    async fn generate_inner(
        &self,
        request: AuxiliaryRequest,
        prior_users: Vec<String>,
        observation: &mut RequestObservation,
        timeout: Duration,
    ) -> AuxiliaryResult {
        if !self.capabilities().supports(request.kind) {
            return AuxiliaryResult::unavailable("unsupported");
        }
        let Some(input) = request.safe_input_with_context(&prior_users) else {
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
        let result = match tokio::time::timeout(
            timeout,
            self.model
                .complete(request.kind, input, observation.progress()),
        )
        .await
        {
            Ok(Some(result)) => result,
            Ok(None) => return AuxiliaryResult::unavailable("unavailable"),
            Err(_) => return AuxiliaryResult::unavailable("timeout"),
        };
        let (status, candidate) = match result.outcome {
            AuxiliaryModelOutcome::Text(text) => match parse_candidate(request.kind, &text) {
                Ok(candidate) => ("completed", candidate),
                Err(()) => ("invalidOutput", None),
            },
            AuxiliaryModelOutcome::Incomplete => ("incomplete", None),
            AuxiliaryModelOutcome::Refused => ("refused", None),
            AuxiliaryModelOutcome::InvalidOutput => ("invalidOutput", None),
            AuxiliaryModelOutcome::ProviderError => ("providerError", None),
            AuxiliaryModelOutcome::RateLimited => ("rateLimited", None),
        };
        AuxiliaryResult {
            status,
            candidate,
            usage: result.usage,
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
    fn safe_input_with_context(&self, prior_users: &[String]) -> Option<String> {
        if (!prior_users.is_empty() && self.kind != AuxiliaryKind::NextPrompt)
            || !valid_prior_users(prior_users)
        {
            return None;
        }
        if !valid_id(&self.thread_id) || !valid_id(&self.turn_id) || !safe_text(&self.user, 4096) {
            return None;
        }
        let assistant = match (self.kind, &self.assistant) {
            (AuxiliaryKind::Title, None) => None,
            (AuxiliaryKind::NextPrompt, Some(text)) if safe_text(text, 8192) => Some(text),
            _ => return None,
        };
        // IDs, workspace and provider metadata are deliberately not sent.
        let mut input = serde_json::json!({ "user": self.user, "assistant": assistant });
        if !prior_users.is_empty() {
            input["priorUserMessages"] = serde_json::json!(prior_users);
        }
        let encoded = input.to_string();
        (encoded.len() <= MAX_CONTEXT_INPUT_BYTES).then_some(encoded)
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
                ..Default::default()
            }
        }
        fn complete<'a>(
            &'a self,
            kind: AuxiliaryKind,
            _: String,
            _: AuxiliaryUsageProgress,
        ) -> BoxFuture<'a, Option<AuxiliaryModelResult>> {
            Box::pin(async move {
                self.0.fetch_add(1, Ordering::SeqCst);
                Some(AuxiliaryModelResult {
                    outcome: AuxiliaryModelOutcome::Text(
                        match kind {
                            AuxiliaryKind::Title => r#"{"title":"Kafka 오류 수정"}"#,
                            AuxiliaryKind::NextPrompt => {
                                r#"{"suggestion":"회귀 테스트도 작성해줘"}"#
                            }
                        }
                        .to_owned(),
                    ),
                    usage: None,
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
    #[test]
    fn unpolled_admitted_future_is_counted_as_cancelled_without_provider_entry() {
        let model = Arc::new(Fake(AtomicUsize::new(0)));
        let service = Arc::new(ConversationAuxiliary::new(model.clone()));
        let work = service.generate(req(AuxiliaryKind::Title, "not-polled"));
        assert_eq!(service.usage_snapshot().unwrap()["title"]["requests"], 1);
        drop(work);
        let usage = service.usage_snapshot().unwrap();
        assert_eq!(usage["title"]["outcomes"]["cancelled"], 1);
        assert_eq!(usage["title"]["providerEntries"], 0);
        assert_eq!(model.0.load(Ordering::SeqCst), 0);
    }

    struct OutcomeModel(Mutex<Option<AuxiliaryModelResult>>);
    impl AuxiliaryModel for OutcomeModel {
        fn capabilities(&self) -> AuxiliaryCapabilities {
            AuxiliaryCapabilities {
                title: true,
                next_prompt: true,
                ..Default::default()
            }
        }
        fn complete<'a>(
            &'a self,
            _: AuxiliaryKind,
            _: String,
            _: AuxiliaryUsageProgress,
        ) -> BoxFuture<'a, Option<AuxiliaryModelResult>> {
            Box::pin(async move { self.0.lock().unwrap().take() })
        }
    }

    #[tokio::test]
    async fn rejected_candidates_preserve_reported_usage_and_unknown_transport_failure() {
        use AuxiliaryModelOutcome::*;
        for (outcome, status) in [
            (Incomplete, "incomplete"),
            (Refused, "refused"),
            (InvalidOutput, "invalidOutput"),
            (ProviderError, "providerError"),
            (RateLimited, "rateLimited"),
            (Text("not valid JSON".into()), "invalidOutput"),
            (Text(r#"{"title":null}"#.into()), "completed"),
        ] {
            let model = Arc::new(OutcomeModel(Mutex::new(Some(AuxiliaryModelResult {
                outcome,
                usage: Some(AuxiliaryUsage {
                    input_tokens: Some(120),
                    output_tokens: Some(0),
                    cached_tokens: None,
                    partial: false,
                }),
            }))));
            let service = Arc::new(ConversationAuxiliary::new(model));
            let result = service.generate(req(AuxiliaryKind::Title, "turn")).await;
            assert_eq!(result.status, status);
            assert!(result.candidate.is_none());
            let receipt = service.usage_snapshot().unwrap();
            let key = if status == "completed" {
                "noCandidate"
            } else {
                status
            };
            assert_eq!(receipt["title"]["outcomes"][key], 1);
            assert_eq!(receipt["title"]["inputTokens"]["knownTotal"], 120);
            assert_eq!(receipt["title"]["outputTokens"]["knownTotal"], 0);
            assert!(receipt["title"]["cachedTokens"]["knownTotal"].is_null());
        }
        let service = Arc::new(ConversationAuxiliary::new(Arc::new(OutcomeModel(
            Mutex::new(None),
        ))));
        assert_eq!(
            service
                .generate(req(AuxiliaryKind::Title, "turn"))
                .await
                .status,
            "unavailable"
        );
        let usage = service.usage_snapshot().unwrap();
        assert!(usage["title"]["inputTokens"]["knownTotal"].is_null());
        assert_eq!(usage["title"]["outcomes"]["unavailable"], 1);
    }

    struct StreamingModel;
    impl AuxiliaryModel for StreamingModel {
        fn capabilities(&self) -> AuxiliaryCapabilities {
            AuxiliaryCapabilities {
                title: true,
                next_prompt: false,
                ..Default::default()
            }
        }
        fn complete<'a>(
            &'a self,
            _: AuxiliaryKind,
            _: String,
            progress: AuxiliaryUsageProgress,
        ) -> BoxFuture<'a, Option<AuxiliaryModelResult>> {
            Box::pin(async move {
                for input in [120, 120, 144, 120] {
                    progress.report(AuxiliaryUsage {
                        input_tokens: Some(input),
                        output_tokens: Some(4),
                        cached_tokens: None,
                        partial: true,
                    });
                }
                std::future::pending().await
            })
        }
    }

    #[tokio::test]
    async fn timeout_settles_observed_cumulative_tokens_once_and_disabled_kind_never_enters() {
        let service = Arc::new(ConversationAuxiliary::new(Arc::new(StreamingModel)));
        assert_eq!(
            service
                .generate(req(AuxiliaryKind::NextPrompt, "disabled"))
                .await
                .status,
            "unsupported"
        );
        let result = service
            .generate_for(req(AuxiliaryKind::Title, "hang"), Duration::from_millis(30))
            .await;
        assert_eq!(result.status, "timeout");
        let usage = result.usage.unwrap();
        assert_eq!(usage.input_tokens, Some(144));
        assert_eq!(usage.output_tokens, Some(4));
        assert!(usage.partial);
        let snapshot = service.usage_snapshot().unwrap();
        assert_eq!(
            snapshot["title"]["inputTokens"],
            serde_json::json!({"knownTotal":144,"knownCalls":1,"partialCalls":1})
        );
        assert_eq!(snapshot["title"]["outcomes"]["timeout"], 1);
        assert_eq!(snapshot["nextPrompt"]["providerEntries"], 0);
    }

    #[test]
    fn progress_is_sealed_once_and_terminal_counts_are_not_summed() {
        let progress = AuxiliaryUsageProgress::default();
        let counts = |input, output| AuxiliaryUsage {
            input_tokens: Some(input),
            output_tokens: Some(output),
            cached_tokens: Some(20),
            partial: false,
        };
        for usage in [
            counts(120, 4),
            counts(120, 4),
            counts(144, 8),
            counts(120, 4),
        ] {
            progress.report(usage);
        }
        assert_eq!(progress.seal(Some(counts(144, 8))), Some(counts(144, 8)));
        progress.report(counts(1000, 1000));
        assert_eq!(progress.seal(None), None);
        let progress = AuxiliaryUsageProgress::default();
        progress.report(counts(144, 8));
        let receipt = progress.seal(Some(counts(120, 4))).unwrap();
        assert_eq!(receipt.input_tokens, Some(144));
        assert_eq!(receipt.output_tokens, Some(8));
        assert!(receipt.partial);
        assert!(AuxiliaryUsageProgress::default().seal(None).is_none());
    }

    #[test]
    fn auxiliary_context_is_bounded_and_cannot_be_supplied_on_wire() {
        let request = req(AuxiliaryKind::NextPrompt, "turn");
        let prior = vec!["리뷰만, 머지하지 마".to_owned()];
        let input: serde_json::Value =
            serde_json::from_str(&request.safe_input_with_context(&prior).unwrap()).unwrap();
        assert_eq!(input["priorUserMessages"], serde_json::json!(prior));
        assert!(
            request
                .safe_input_with_context(&["Vault 복원 원문".to_owned()])
                .is_none()
        );
        assert!(
            request
                .safe_input_with_context(&vec!["prior".to_owned(); MAX_PRIOR_USERS + 1])
                .is_none()
        );
        assert!(
            req(AuxiliaryKind::Title, "turn")
                .safe_input_with_context(&prior)
                .is_none()
        );
        assert!(
            serde_json::from_value::<AuxiliaryRequest>(serde_json::json!({
                "kind":"nextPrompt","threadId":"t","turnId":"u","user":"plain",
                "assistant":"done","priorUserMessages":["forged"]
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn one_attempt_per_kind_and_source() {
        let model = Arc::new(Fake(AtomicUsize::new(0)));
        let service = Arc::new(ConversationAuxiliary::new(model.clone()));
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
        let service = Arc::new(ConversationAuxiliary::new(model.clone()));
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
        let service = Arc::new(ConversationAuxiliary::new(model.clone()));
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
