//! The auxiliary model boundary: one bounded, tool-free completion per request.
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AuxiliaryKind {
    Title,
    NextPrompt,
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
    pub(crate) fn has_tokens(&self) -> bool {
        self.input_tokens.is_some() || self.output_tokens.is_some() || self.cached_tokens.is_some()
    }

    pub(crate) fn normalize(&mut self) {
        if self
            .cached_tokens
            .zip(self.input_tokens)
            .is_some_and(|(cached, input)| cached > input)
        {
            self.cached_tokens = None;
        }
    }

    pub(crate) fn merge_cumulative(&mut self, other: &Self) {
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

    pub(crate) fn seal(&self, mut terminal: Option<AuxiliaryUsage>) -> Option<AuxiliaryUsage> {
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
pub(crate) trait AuxiliaryModelPort: Send + Sync {
    fn capabilities(&self) -> AuxiliaryCapabilities;
    fn complete<'a>(
        &'a self,
        kind: AuxiliaryKind,
        input: String,
        progress: AuxiliaryUsageProgress,
    ) -> BoxFuture<'a, Option<AuxiliaryModelResult>>;
}
