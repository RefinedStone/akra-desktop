use crate::adapter::outbound::openai_auxiliary::{self, OpenAiAuxiliary};
use crate::application::service::conversation_auxiliary::ConversationAuxiliary;
use std::sync::Arc;

pub(crate) fn configured(profile: String) -> Option<Arc<ConversationAuxiliary>> {
    Some(Arc::new(ConversationAuxiliary::new(Arc::new(
        OpenAiAuxiliary::configured(profile)?,
    ))))
}

pub(crate) fn set_key_from_stdin() -> anyhow::Result<()> {
    openai_auxiliary::set_key_from_stdin(&super::provider_credentials::profile()?.id)
}

pub(crate) fn clear_key() -> anyhow::Result<()> {
    openai_auxiliary::clear_key(&super::provider_credentials::profile()?.id)
}
