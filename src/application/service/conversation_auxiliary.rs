//! Bounded, optional auxiliary inference. The caller supplies only plain, eligible text.
//! No execution, thread mutation, history lookup or persistence is part of this service.
use futures_util::future::BoxFuture;
use serde::Deserialize;
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use unicode_segmentation::UnicodeSegmentation;

use crate::application::port::inbound::conversation_auxiliary_port::{
    AuxiliaryRequest, AuxiliaryResult, AuxiliaryTaskEvidence, ConversationAuxiliaryPort, safe_text,
    unsafe_format, valid_prior_users,
};
pub(crate) use crate::application::port::outbound::auxiliary_model_port::AuxiliaryModelPort;
use crate::application::port::outbound::auxiliary_model_port::{
    AuxiliaryCapabilities, AuxiliaryKind, AuxiliaryModelOutcome, AuxiliaryUsage,
    AuxiliaryUsageProgress,
};

#[cfg(test)]
use crate::application::port::inbound::conversation_auxiliary_port::MAX_PRIOR_USERS;

mod observation;
use observation::{Observations, RequestObservation};

const MAX_CONTEXT_INPUT_BYTES: usize = 16 * 1024;
const MAX_ATTEMPTS: usize = 4096;
const TIMEOUT: Duration = Duration::from_secs(12);
const EVIDENCE_TIMEOUT: Duration = Duration::from_millis(750);
const MAX_CALLS_PER_HOUR: usize = 60;
const BUDGET_WINDOW: Duration = Duration::from_secs(60 * 60);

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
    model: Arc<dyn AuxiliaryModelPort>,
    attempted: Mutex<AttemptBudget>,
    slots: Semaphore,
    observations: Observations,
    evidence_reader: Option<fn(&str, &str) -> Option<AuxiliaryTaskEvidence>>,
}
impl ConversationAuxiliaryPort for ConversationAuxiliary {
    fn capabilities(&self) -> AuxiliaryCapabilities {
        Self::capabilities(self)
    }

    fn usage_snapshot(&self) -> Option<serde_json::Value> {
        Self::usage_snapshot(self)
    }

    fn skipped(&self, kind: AuxiliaryKind, status: &'static str) -> AuxiliaryResult {
        Self::skipped(self, kind, status)
    }

    fn generate_detached(
        self: Arc<Self>,
        request: AuxiliaryRequest,
        prior_users: Vec<String>,
        workspace: Option<String>,
    ) -> BoxFuture<'static, AuxiliaryResult> {
        Box::pin(self.generate_context_for(request, prior_users, workspace, TIMEOUT))
    }

    fn evidence_matches<'a>(
        &'a self,
        workspace: &'a str,
        thread_id: &'a str,
        expected: AuxiliaryTaskEvidence,
    ) -> BoxFuture<'a, bool> {
        Box::pin(
            async move { self.read_evidence(Some(workspace), thread_id).await == Some(expected) },
        )
    }
}

impl ConversationAuxiliary {
    pub(crate) fn new(model: Arc<dyn AuxiliaryModelPort>) -> Self {
        Self {
            model,
            attempted: Mutex::new(AttemptBudget::default()),
            slots: Semaphore::new(1),
            observations: Observations::default(),
            evidence_reader: None,
        }
    }

    pub(crate) fn with_evidence_reader(
        mut self,
        reader: fn(&str, &str) -> Option<AuxiliaryTaskEvidence>,
    ) -> Self {
        self.evidence_reader = Some(reader);
        self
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
        self.generate_context_for(request, Vec::new(), None, timeout)
    }

    fn generate_context_for(
        self: &Arc<Self>,
        request: AuxiliaryRequest,
        prior_users: Vec<String>,
        workspace: Option<String>,
        timeout: Duration,
    ) -> impl std::future::Future<Output = AuxiliaryResult> + Send + 'static {
        let mut observation = self.observations.begin(request.kind);
        let service = self.clone();
        async move {
            let mut result = service
                .generate_inner(request, prior_users, workspace, &mut observation, timeout)
                .await;
            observation.finish(&mut result);
            result
        }
    }

    async fn generate_inner(
        &self,
        request: AuxiliaryRequest,
        prior_users: Vec<String>,
        workspace: Option<String>,
        observation: &mut RequestObservation,
        timeout: Duration,
    ) -> AuxiliaryResult {
        if !self.capabilities().supports(request.kind) {
            return AuxiliaryResult::unavailable("unsupported");
        }
        let Some(mut payload) = request.safe_input_value(&prior_users) else {
            return AuxiliaryResult::unavailable("ineligible");
        };
        let mut input = payload.to_string();
        if input.len() > MAX_CONTEXT_INPUT_BYTES {
            return AuxiliaryResult::unavailable("ineligible");
        }
        let key = (
            request.kind,
            request.thread_id,
            // The first title is once per thread; a regeneration is once per completed turn.
            match (request.kind, request.assistant.is_some()) {
                (AuxiliaryKind::Title, false) => String::new(),
                _ => request.turn_id,
            },
        );
        // A person asked for a regeneration: contention must not use their one try.
        let regeneration = key.0 == AuxiliaryKind::Title && !key.2.is_empty();
        let _slot = {
            let Ok(mut attempted) = self.attempted.lock() else {
                return AuxiliaryResult::unavailable("unavailable");
            };
            // Automatic requests consume once even after timeout, budget exhaustion or contention.
            if attempted.keys.len() >= MAX_ATTEMPTS || !attempted.keys.insert(key.clone()) {
                return AuxiliaryResult::unavailable("alreadyAttempted");
            }
            let Ok(slot) = self.slots.try_acquire() else {
                if regeneration {
                    attempted.keys.remove(&key);
                }
                return AuxiliaryResult::unavailable("busy");
            };
            if !attempted.reserve_call(Instant::now()) {
                return AuxiliaryResult::unavailable("budgetExhausted");
            }
            slot
        };
        let mut evidence = None;
        if request.kind == AuxiliaryKind::NextPrompt
            && let Some(current) = self.read_evidence(workspace.as_deref(), &key.1).await
        {
            payload["taskEvidence"] = serde_json::json!(current);
            let encoded = payload.to_string();
            if encoded.len() <= MAX_CONTEXT_INPUT_BYTES {
                input = encoded;
                evidence = Some(current);
            }
        }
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
        if candidate.is_some()
            && evidence.is_some()
            && self.read_evidence(workspace.as_deref(), &key.1).await != evidence
        {
            return AuxiliaryResult {
                status: "stale",
                candidate: None,
                usage: result.usage,
                task_evidence: None,
            };
        }
        let task_evidence = candidate.as_ref().and(evidence);
        AuxiliaryResult {
            status,
            candidate,
            usage: result.usage,
            task_evidence,
        }
    }

    async fn read_evidence(
        &self,
        workspace: Option<&str>,
        thread_id: &str,
    ) -> Option<AuxiliaryTaskEvidence> {
        let reader = self.evidence_reader?;
        let workspace = workspace?.to_owned();
        let thread_id = thread_id.to_owned();
        tokio::time::timeout(
            EVIDENCE_TIMEOUT,
            tokio::task::spawn_blocking(move || reader(&workspace, &thread_id)),
        )
        .await
        .ok()?
        .ok()?
    }
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}
impl AuxiliaryRequest {
    fn safe_input_value(&self, prior_users: &[String]) -> Option<serde_json::Value> {
        // Context goes only to requests that carry a completed turn (next prompt, title regeneration).
        if (!prior_users.is_empty() && self.assistant.is_none()) || !valid_prior_users(prior_users)
        {
            return None;
        }
        if !valid_id(&self.thread_id) || !valid_id(&self.turn_id) || !safe_text(&self.user, 4096) {
            return None;
        }
        let assistant = match (self.kind, &self.assistant) {
            (AuxiliaryKind::Title, None) => None,
            (_, Some(text)) if safe_text(text, 8192) => Some(text),
            _ => return None,
        };
        // IDs, workspace and provider metadata are deliberately not sent.
        let mut input = serde_json::json!({ "user": self.user, "assistant": assistant });
        if !prior_users.is_empty() {
            input["priorUserMessages"] = serde_json::json!(prior_users);
        }
        Some(input)
    }

    #[cfg(test)]
    fn safe_input_with_context(&self, prior_users: &[String]) -> Option<String> {
        let encoded = self.safe_input_value(prior_users)?.to_string();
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
    use crate::application::port::outbound::auxiliary_model_port::AuxiliaryModelResult;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Fake(AtomicUsize);
    impl AuxiliaryModelPort for Fake {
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
            check_task_evidence: false,
        }
    }

    #[tokio::test]
    async fn next_prompt_uses_versioned_evidence_and_discards_a_stale_candidate() {
        static REVISION: AtomicUsize = AtomicUsize::new(1);
        struct EvidenceModel {
            payload: Mutex<String>,
            advance: bool,
        }
        impl AuxiliaryModelPort for EvidenceModel {
            fn capabilities(&self) -> AuxiliaryCapabilities {
                AuxiliaryCapabilities {
                    next_prompt: true,
                    ..Default::default()
                }
            }
            fn complete<'a>(
                &'a self,
                _: AuxiliaryKind,
                input: String,
                _: AuxiliaryUsageProgress,
            ) -> BoxFuture<'a, Option<AuxiliaryModelResult>> {
                Box::pin(async move {
                    *self.payload.lock().unwrap() = input;
                    if self.advance {
                        REVISION.fetch_add(1, Ordering::SeqCst);
                    }
                    Some(AuxiliaryModelResult {
                        outcome: AuxiliaryModelOutcome::Text(
                            r#"{"suggestion":"Check the remaining work"}"#.into(),
                        ),
                        usage: None,
                    })
                })
            }
        }
        for (workspace, advance, expected) in [
            (Some("private-workspace".to_owned()), false, "completed"),
            (Some("private-workspace".to_owned()), true, "stale"),
            (None, false, "completed"),
        ] {
            let model = Arc::new(EvidenceModel {
                payload: Mutex::new(String::new()),
                advance,
            });
            let service = Arc::new(
                ConversationAuxiliary::new(model.clone()).with_evidence_reader(
                    |workspace, thread| {
                        assert_eq!((workspace, thread), ("private-workspace", "thread-1"));
                        Some(AuxiliaryTaskEvidence {
                            planning_revision: 2,
                            evidence_revision: REVISION.load(Ordering::SeqCst) as u64,
                            host_passed: 1,
                            host_failed: 2,
                        })
                    },
                ),
            );
            let result = service
                .generate_context_for(
                    req(AuxiliaryKind::NextPrompt, "turn"),
                    Vec::new(),
                    workspace.clone(),
                    TIMEOUT,
                )
                .await;
            assert_eq!(result.status, expected);
            assert_eq!(result.candidate.is_some(), !advance);
            let payload = model.payload.lock().unwrap();
            assert!(!payload.contains("private-workspace") && !payload.contains("thread-1"));
            let input: serde_json::Value = serde_json::from_str(&payload).unwrap();
            if workspace.is_some() {
                assert_eq!(
                    input["taskEvidence"],
                    serde_json::json!({"planningRevision":2,"evidenceRevision":1,"hostPassed":1,"hostFailed":2})
                );
            } else {
                assert!(input.get("taskEvidence").is_none());
            }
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
    impl AuxiliaryModelPort for OutcomeModel {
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
    impl AuxiliaryModelPort for StreamingModel {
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
    // #3391: a regeneration carries the completed turn's final answer. It is once per
    // completed turn and separate from the first title of the thread.
    #[tokio::test]
    async fn title_regeneration_is_once_per_completed_turn() {
        let model = Arc::new(Fake(AtomicUsize::new(0)));
        let service = Arc::new(ConversationAuxiliary::new(model.clone()));
        let regenerate = |turn: &str| {
            let mut request = req(AuxiliaryKind::Title, turn);
            request.assistant = Some("수정 완료".into());
            request
        };
        assert!(
            service
                .generate(req(AuxiliaryKind::Title, "turn-1"))
                .await
                .candidate
                .is_some()
        );
        assert!(
            service
                .generate(regenerate("turn-1"))
                .await
                .candidate
                .is_some()
        );
        assert_eq!(
            service.generate(regenerate("turn-1")).await.status,
            "alreadyAttempted"
        );
        assert!(
            service
                .generate(regenerate("turn-2"))
                .await
                .candidate
                .is_some()
        );
        assert_eq!(model.0.load(Ordering::SeqCst), 3);
        let prior = vec!["리뷰만 해줘".to_owned()];
        assert!(
            regenerate("turn-3")
                .safe_input_with_context(&prior)
                .is_some()
        );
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
