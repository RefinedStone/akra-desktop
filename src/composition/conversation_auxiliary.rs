use crate::adapter::outbound::app_server::codex_thread::auxiliary::CodexNativeAuxiliary;
use crate::adapter::outbound::openai_auxiliary::{self, OpenAiAuxiliary};
use crate::application::port::inbound::conversation_auxiliary_port::ConversationAuxiliaryPort;
use crate::application::service::conversation_auxiliary::{
    AuxiliaryModelPort, ConversationAuxiliary,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Selection {
    Codex,
    Responses,
    Disabled,
}

fn select(value: Result<String, std::env::VarError>) -> Selection {
    match value.as_deref() {
        Ok("codex") => Selection::Codex,
        // Preserve existing explicit per-kind Responses model settings on upgrade.
        Ok("responses") | Err(std::env::VarError::NotPresent) => Selection::Responses,
        _ => Selection::Disabled,
    }
}

pub(crate) fn configured(
    profile: String,
    codex_version: Option<&str>,
) -> Option<Arc<dyn ConversationAuxiliaryPort>> {
    let model: Arc<dyn AuxiliaryModelPort> =
        match select(std::env::var("AKRA_CONVERSATION_AUXILIARY_BACKEND")) {
            Selection::Codex => Arc::new(CodexNativeAuxiliary::configured(codex_version)?),
            Selection::Responses => Arc::new(OpenAiAuxiliary::configured(profile)?),
            Selection::Disabled => return None,
        };
    // A process has exactly one route, one deduplication budget and one usage
    // ledger. Failure of a selected route never falls through to another bill.
    Some(Arc::new(
        ConversationAuxiliary::new(model).with_evidence_reader(|workspace, thread_id| {
            super::task_evidence::build(workspace).conversation_evidence(thread_id)
        }),
    ))
}

pub(crate) fn set_key_from_stdin() -> anyhow::Result<()> {
    openai_auxiliary::set_key_from_stdin(&super::provider_credentials::profile()?.id)
}

pub(crate) fn clear_key() -> anyhow::Result<()> {
    openai_auxiliary::clear_key(&super::provider_credentials::profile()?.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backend_selection_is_exclusive_and_unknown_values_disable_it() {
        use std::env::VarError;
        assert_eq!(select(Ok("codex".into())), Selection::Codex);
        assert_eq!(select(Ok("responses".into())), Selection::Responses);
        assert_eq!(select(Err(VarError::NotPresent)), Selection::Responses);
        for value in ["", "off", "native", "auto", "Codex"] {
            assert_eq!(select(Ok(value.into())), Selection::Disabled);
        }
    }
}

#[cfg(test)]
mod evaluation_tests;
