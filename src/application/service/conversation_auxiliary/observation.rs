//! Process-local aggregates. Never retain thread IDs, model text, keys or per-request tokens.
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};

use serde::Serialize;

use super::{AuxiliaryKind, AuxiliaryResult, AuxiliaryUsage, AuxiliaryUsageProgress, MAX_ATTEMPTS};

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenObservation {
    known_total: Option<u64>,
    known_calls: u64,
    #[serde(skip_serializing_if = "is_zero")]
    partial_calls: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl TokenObservation {
    fn observe(&mut self, value: Option<u64>, partial: bool) {
        if let Some(value) = value {
            self.known_total = Some(self.known_total.unwrap_or(0).saturating_add(value));
            self.known_calls = self.known_calls.saturating_add(1);
            if partial {
                self.partial_calls = self.partial_calls.saturating_add(1);
            }
        }
    }
}

#[derive(Default)]
struct KindObservation {
    requests: u64,
    provider_entries: u64,
    outcomes: BTreeMap<&'static str, u64>,
    input_tokens: TokenObservation,
    output_tokens: TokenObservation,
    cached_tokens: TokenObservation,
    elapsed_ms: Vec<u64>,
}

impl KindObservation {
    fn finish(
        &mut self,
        outcome: &'static str,
        elapsed_ms: Option<u64>,
        usage: Option<&AuxiliaryUsage>,
    ) {
        let count = self.outcomes.entry(outcome).or_default();
        *count = count.saturating_add(1);
        if let Some(elapsed) = elapsed_ms {
            // Provider entries are already capped for the lifetime of the service.
            if self.elapsed_ms.len() < MAX_ATTEMPTS {
                self.elapsed_ms.push(elapsed);
            }
        }
        if let Some(usage) = usage {
            self.input_tokens.observe(usage.input_tokens, usage.partial);
            self.output_tokens
                .observe(usage.output_tokens, usage.partial);
            self.cached_tokens.observe(
                usage
                    .cached_tokens
                    .filter(|cached| usage.input_tokens.is_none_or(|input| *cached <= input)),
                usage.partial,
            );
        }
    }

    fn snapshot(&self) -> serde_json::Value {
        let mut elapsed = self.elapsed_ms.clone();
        elapsed.sort_unstable();
        let percentile = |percent: usize| {
            elapsed.len().checked_sub(1).map(|_| {
                let rank = (elapsed.len() * percent).div_ceil(100);
                elapsed[rank - 1]
            })
        };
        serde_json::json!({
            "requests": self.requests,
            "providerEntries": self.provider_entries,
            "settledProviderEntries": elapsed.len(),
            "outcomes": self.outcomes,
            "inputTokens": self.input_tokens,
            "outputTokens": self.output_tokens,
            "cachedTokens": self.cached_tokens,
            "latencyMs": { "p50": percentile(50), "p95": percentile(95) }
        })
    }
}

#[derive(Default)]
struct Ledger {
    title: KindObservation,
    next_prompt: KindObservation,
}

impl Ledger {
    fn kind_mut(&mut self, kind: AuxiliaryKind) -> &mut KindObservation {
        match kind {
            AuxiliaryKind::Title => &mut self.title,
            AuxiliaryKind::NextPrompt => &mut self.next_prompt,
        }
    }
}

#[derive(Default)]
pub(super) struct Observations(Arc<Mutex<Ledger>>);

impl Observations {
    fn update(&self, kind: AuxiliaryKind, update: impl FnOnce(&mut KindObservation)) {
        if let Ok(mut ledger) = self.0.lock() {
            update(ledger.kind_mut(kind));
        }
    }

    pub(super) fn begin(&self, kind: AuxiliaryKind) -> RequestObservation {
        self.update(kind, |stats| {
            stats.requests = stats.requests.saturating_add(1)
        });
        RequestObservation {
            observations: Self(self.0.clone()),
            kind,
            started: None,
            finished: false,
            progress: AuxiliaryUsageProgress::default(),
        }
    }

    pub(super) fn snapshot(&self) -> Option<serde_json::Value> {
        let ledger = self.0.lock().ok()?;
        Some(serde_json::json!({
            "schemaVersion": 1,
            "scope": "gatewayProcess",
            "title": ledger.title.snapshot(),
            "nextPrompt": ledger.next_prompt.snapshot(),
        }))
    }
}

pub(super) struct RequestObservation {
    observations: Observations,
    kind: AuxiliaryKind,
    started: Option<Instant>,
    finished: bool,
    progress: AuxiliaryUsageProgress,
}

impl RequestObservation {
    pub(super) fn progress(&self) -> AuxiliaryUsageProgress {
        self.progress.clone()
    }

    pub(super) fn enter_provider(&mut self) {
        self.started = Some(Instant::now());
        self.observations.update(self.kind, |stats| {
            stats.provider_entries = stats.provider_entries.saturating_add(1);
        });
    }

    pub(super) fn finish(mut self, result: &mut AuxiliaryResult) {
        result.usage = self.progress.seal(result.usage.take());
        let outcome = match result.status {
            "completed" if result.candidate.is_some() => "candidate",
            "completed" => "noCandidate",
            status => status,
        };
        self.record(outcome, result.usage.as_ref());
        self.finished = true;
    }

    fn record(&self, outcome: &'static str, usage: Option<&AuxiliaryUsage>) {
        let elapsed = self
            .started
            .map(|started| u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        self.observations
            .update(self.kind, |stats| stats.finish(outcome, elapsed, usage));
    }
}

impl Drop for RequestObservation {
    fn drop(&mut self) {
        if !self.finished {
            // Local cancellation cannot prove cancellation of an upstream billable operation.
            let usage = self.progress.seal(None);
            self.record("cancelled", usage.as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_distinguishes_known_zero_missing_and_cancelled_without_payload() {
        let observations = Observations::default();
        let mut title = observations.begin(AuxiliaryKind::Title);
        title.enter_provider();
        title.finish(&mut AuxiliaryResult {
            status: "completed",
            candidate: Some("private canary".into()),
            task_evidence: None,
            usage: Some(AuxiliaryUsage {
                input_tokens: Some(18),
                output_tokens: Some(0),
                cached_tokens: Some(4),
                partial: false,
            }),
        });
        let mut next = observations.begin(AuxiliaryKind::NextPrompt);
        next.enter_provider();
        next.finish(&mut AuxiliaryResult {
            status: "completed",
            candidate: None,
            task_evidence: None,
            usage: Some(AuxiliaryUsage {
                input_tokens: Some(10),
                output_tokens: None,
                cached_tokens: Some(11),
                partial: false,
            }),
        });
        let mut cancelled = observations.begin(AuxiliaryKind::NextPrompt);
        cancelled.enter_provider();
        drop(cancelled);
        observations
            .begin(AuxiliaryKind::NextPrompt)
            .finish(&mut AuxiliaryResult::unavailable("busy"));
        let snapshot = observations.snapshot().unwrap();
        assert_eq!(snapshot["title"]["outcomes"]["candidate"], 1);
        assert_eq!(snapshot["title"]["outputTokens"]["knownTotal"], 0);
        assert_eq!(snapshot["title"]["cachedTokens"]["knownTotal"], 4);
        assert_eq!(snapshot["nextPrompt"]["requests"], 3);
        assert_eq!(snapshot["nextPrompt"]["providerEntries"], 2);
        assert_eq!(snapshot["nextPrompt"]["settledProviderEntries"], 2);
        assert_eq!(snapshot["nextPrompt"]["outcomes"]["noCandidate"], 1);
        assert_eq!(snapshot["nextPrompt"]["outcomes"]["cancelled"], 1);
        assert_eq!(snapshot["nextPrompt"]["outcomes"]["busy"], 1);
        assert!(snapshot["nextPrompt"]["outputTokens"]["knownTotal"].is_null());
        assert!(snapshot["nextPrompt"]["cachedTokens"]["knownTotal"].is_null());
        assert!(!snapshot.to_string().contains("private canary"));
    }

    #[test]
    fn latency_percentiles_are_nearest_rank_of_settled_provider_entries() {
        let mut stats = KindObservation::default();
        for elapsed in 1..=20 {
            stats.finish("candidate", Some(elapsed * 10), None);
        }
        let snapshot = stats.snapshot();
        assert_eq!(snapshot["latencyMs"]["p50"], 100);
        assert_eq!(snapshot["latencyMs"]["p95"], 190);
    }
}
