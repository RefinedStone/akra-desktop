/*
 * Runtime drives the headless core boundary behind a composition-owned facade.
 * Inbound adapters receive CoreInput/AppEvent/Snapshot contracts without raw
 * driver, executor, or mailbox construction capability.
 */
mod driver;
mod input_mailbox;

pub(crate) use driver::{CoreEffectExecutor, CoreRuntime};
#[cfg(test)]
pub(crate) use input_mailbox::MailboxWaitReason;
pub(crate) use input_mailbox::{CoreInputSender, CoreInputWaker, core_input_channel};
