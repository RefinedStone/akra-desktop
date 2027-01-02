//! Validate explicit selection against the same app-server that owns the resumed thread.

use super::protocol::AdvertisedModel;
use super::{AppServerConnection, ConversationRuntimeObservedValue, ConversationTurnOptions};
use crate::domain::conversation::{
    ConversationReasoningEffort, TURN_SELECTION_RESTORE_FAILED, TURN_SELECTION_UNAVAILABLE,
    TURN_SELECTION_UNBOUND, TURN_SELECTION_UNSUPPORTED,
};
use crate::domain::conversation_runtime_envelope::ConversationRuntimeConfigurationObservation;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;

const MAX_MODEL_CATALOG_PAGES: usize = 16;

pub(super) fn catalog(
    connection: &mut AppServerConnection,
    include_hidden: bool,
) -> Result<Vec<AdvertisedModel>> {
    let mut models = Vec::new();
    let mut seen_cursors = BTreeSet::new();
    let mut cursor = None;
    for _ in 0..MAX_MODEL_CATALOG_PAGES {
        let page = connection
            .list_models(cursor.as_deref(), include_hidden)
            .context("failed to read the model catalog")?;
        models.extend(page.data);
        let Some(next) = page.next_cursor else {
            return Ok(models);
        };
        ensure!(
            !next.trim().is_empty() && seen_cursors.insert(next.clone()),
            "model catalog returned an invalid pagination cursor"
        );
        cursor = Some(next);
    }
    anyhow::bail!("model catalog exceeded its page limit");
}

/// Codex makes both turn/start choices sticky. Never send an override
/// unless we can reassert an authoritative, complete baseline for this thread.
pub(super) struct Baseline<'a> {
    model: &'a str,
    effort: &'static str,
}

impl<'a> Baseline<'a> {
    pub(super) fn prepare(
        connection: &mut AppServerConnection,
        thread_id: &str,
        applied: &ConversationRuntimeConfigurationObservation,
        saved: &'a ConversationTurnOptions,
        requested: &ConversationTurnOptions,
    ) -> Result<(Self, ConversationTurnOptions)> {
        let model = saved.model.as_deref().context(TURN_SELECTION_UNBOUND)?;
        let effort = saved
            .reasoning_effort
            .context(TURN_SELECTION_UNBOUND)?
            .label();
        ensure!(
            matches!(&applied.model, ConversationRuntimeObservedValue::Observed(value) if value == model)
                && matches!(&applied.reasoning_effort, ConversationRuntimeObservedValue::Observed(value) if value == effort),
            TURN_SELECTION_UNBOUND
        );
        let models = catalog(connection, false).context(TURN_SELECTION_UNAVAILABLE)?;
        resolve(&models, &applied.model, saved).context(TURN_SELECTION_UNBOUND)?;
        let selected =
            resolve(&models, &applied.model, requested).context(TURN_SELECTION_UNAVAILABLE)?;
        // A no-op update proves this peer supports the restoration RPC. Do not
        // optimistically start a sticky turn on an older peer.
        connection
            .restore_thread_settings(thread_id, model, effort)
            .context(TURN_SELECTION_UNSUPPORTED)?;
        Ok((Self { model, effort }, selected))
    }

    pub(super) fn restore(
        self,
        connection: &mut AppServerConnection,
        thread_id: &str,
    ) -> Result<()> {
        connection
            .restore_thread_settings(thread_id, self.model, self.effort)
            .context(TURN_SELECTION_RESTORE_FAILED)
    }
}

fn resolve(
    models: &[AdvertisedModel],
    current: &ConversationRuntimeObservedValue<String>,
    selection: &ConversationTurnOptions,
) -> Result<ConversationTurnOptions> {
    // An effort-only request must never take its model from the viewed thread or global defaults.
    let model = match (&selection.model, current) {
        (Some(model), _) => model,
        (None, ConversationRuntimeObservedValue::Observed(model))
            if selection.reasoning_effort.is_some() =>
        {
            model
        }
        _ => anyhow::bail!("cannot verify the resumed thread model"),
    };
    let mut matches = models
        .iter()
        .filter(|entry| !entry.hidden.unwrap_or(false) && entry.model == *model);
    let entry = matches.next().context("selected model is not available")?;
    ensure!(
        matches.next().is_none() && !model.trim().is_empty(),
        "ambiguous model selection"
    );
    let supported = &entry.supported_reasoning_efforts;
    let reasoning_effort = match selection.reasoning_effort {
        Some(effort) => effort,
        None => {
            let label = entry
                .default_reasoning_effort
                .as_deref()
                .context("model has no advertised default effort; specify --effort")?;
            ConversationReasoningEffort::parse(label)
                .filter(|effort| effort.label() == label)
                .context("unrecognized default effort; specify --effort")?
        }
    };
    ensure!(
        supported
            .iter()
            .any(|value| value.reasoning_effort == reasoning_effort.label()),
        "selected effort is not supported by this model"
    );
    Ok(ConversationTurnOptions {
        model: Some(model.clone()),
        reasoning_effort: Some(reasoning_effort),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_turn_selection_rejects_unknown_or_ambiguous_models_and_invalid_defaults() {
        let row = |hidden: bool, default: &str| {
            serde_json::from_value::<AdvertisedModel>(json!({
                "model":"m", "hidden":hidden, "defaultReasoningEffort":default,
                "supportedReasoningEfforts":[{"reasoningEffort":"medium"}],
            }))
            .unwrap()
        };
        let missing = ConversationRuntimeObservedValue::Missing;
        let model = ConversationTurnOptions {
            model: Some("m".into()),
            reasoning_effort: None,
        };
        for rows in [
            vec![row(true, "medium")],
            vec![row(false, "medium"), row(false, "medium")],
            vec![row(false, "high")],
            vec![row(false, "unrecognized")],
        ] {
            assert!(resolve(&rows, &missing, &model).is_err());
        }
        let effort = ConversationTurnOptions {
            model: None,
            reasoning_effort: Some(ConversationReasoningEffort::Medium),
        };
        assert!(resolve(&[row(false, "medium")], &missing, &effort).is_err());
    }
}
