//! One turn on the ChatGPT page through the local Desktop's delegated driver (plan 37 §5.2, B1).
//!
//! - The turn id is the driver request id. The runner sends it at most once. A send whose delivery it
//!   cannot confirm is only observed, never sent again. A restart observes the same id.
//! - It continues the thread's conversation only when the page account matches the bearer account.
//! - On completion it reads the conversation record once. If that read fails (429 included) it stores
//!   the page's DOM answer and marks the item.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::host::{ChatgptShimState, PendingTurn, new_id};
use super::{approval, lock, wire};
use crate::application::port::outbound::agent_backend_port::Observation;
use crate::application::port::outbound::chat_page_driver_port::{
    ChatPageDriverPort, ChatPageSubmit, NOT_CONNECTED,
};
use crate::application::port::outbound::chats_port::{ChatContentKind, ChatRecord, ChatsPort};
use crate::domain::delegation::{
    AccountMatch, BackendState, ChatSession, Delivery, Phase, Recovery,
};

const CHAT_URL_PREFIX: &str = "https://chatgpt.com/c/";
/// Stop attempts before the turn ends without the page's confirmation.
const STOP_ATTEMPTS: u32 = 5;

/// What the runner talks to. Tests swap the driver, the record reader, and the clock.
pub(super) struct TurnLinks {
    pub(super) driver: Arc<dyn ChatPageDriverPort>,
    pub(super) chats: Arc<dyn ChatsPort>,
    pub(super) poll: Duration,
    /// From the turn start. Long thinking answers take minutes; a lost page must still end the turn.
    pub(super) deadline: Duration,
    /// From the first sight of a tool approval card. The driver refuses a choice 60 s after its own first
    /// sight, which is earlier, so the shim withdraws the card before that.
    pub(super) approval_window: Duration,
}

impl TurnLinks {
    pub(super) fn new(driver: Arc<dyn ChatPageDriverPort>, chats: Arc<dyn ChatsPort>) -> Self {
        Self {
            driver,
            chats,
            poll: Duration::from_secs(2),
            deadline: Duration::from_secs(60 * 60),
            approval_window: Duration::from_secs(50),
        }
    }
}

enum Ending {
    Completed,
    Answer(Value),
    Failed(String),
    Interrupted(String),
}

enum Verdict {
    Wait,
    Complete,
    End(Ending),
}

pub(super) async fn run(
    state: Arc<Mutex<ChatgptShimState>>,
    links: Arc<TurnLinks>,
    turn: PendingTurn,
) {
    let ending = drive(&state, &links, &turn).await;
    // The stop acknowledgement and answer publication use the same state lock.
    // Never publish an item in one lock acquisition and finish in another.
    let mut state = lock(&state);
    let approvals = state.take_approval_notes(&turn.turn_id);
    let (status, error) = if state.stop_requested(&turn.turn_id) {
        let message = match ending {
            Ending::Interrupted(message) => message,
            _ => "stopped by the user; the answer was not published".to_string(),
        };
        ("interrupted", Some(message))
    } else {
        match ending {
            Ending::Completed => ("completed", None),
            Ending::Answer(mut item) => {
                if !approvals.is_empty() {
                    item["akraToolApprovals"] = json!(approvals);
                }
                match state.add_item(&turn.thread_id, &turn.turn_id, &item) {
                    Ok(()) => ("completed", None),
                    Err(error) => (
                        "failed",
                        Some(format!("the answer could not be stored: {error}")),
                    ),
                }
            }
            Ending::Failed(error) => ("failed", Some(error)),
            Ending::Interrupted(error) => ("interrupted", Some(error)),
        }
    };
    let error = match error {
        Some(error) if !approvals.is_empty() => Some(format!("{error} ({})", approvals.join("; "))),
        error => error,
    };
    state.end_turn(&turn, status, error);
}

async fn drive(state: &Mutex<ChatgptShimState>, links: &TurnLinks, turn: &PendingTurn) -> Ending {
    if turn.resumed && lock(state).stop_requested(&turn.turn_id) {
        return stop_page(links, turn).await;
    }
    if turn.resumed && lock(state).has_answer(&turn.thread_id, &turn.turn_id) {
        return Ending::Completed;
    }
    let mut chat_url = turn.session.selected_url().map(str::to_string);
    if !turn.resumed {
        let observation = match send(state, links, turn).await {
            Ok(observation) => observation,
            Err(ending) => return ending,
        };
        if lock(state).stop_requested(&turn.turn_id) {
            return watch(state, links, turn, chat_url).await;
        }
        if let Some(observation) = observation {
            match judge(state, turn, &observation, &mut chat_url) {
                Verdict::Wait => {}
                Verdict::Complete => return answer(state, links, turn, chat_url).await,
                Verdict::End(ending) => return ending,
            }
        }
    } else {
        chat_url = lock(state).conversation_url(&turn.thread_id);
    }
    watch(state, links, turn, chat_url).await
}

/// Checks the driver and the account, then sends once. `Ok(None)`: the send's delivery is unknown.
async fn send(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
) -> Result<Option<Observation>, Ending> {
    let account = links.driver.account_id().await;
    let status = links.driver.status(account.as_deref()).await;
    if status.status.state != BackendState::Ready {
        return Err(Ending::Failed(not_ready(status.status.reason.as_deref())));
    }
    if matches!(turn.session, ChatSession::Continue { .. }) {
        let refusal = match (&account, status.account_match) {
            (Some(_), AccountMatch::Match) => None,
            (None, _) => Some("the ChatGPT account of the bearer token is unknown"),
            (Some(_), AccountMatch::Mismatch) => {
                Some("the delegated ChatGPT page is signed in to another account")
            }
            (Some(_), AccountMatch::Unknown) => {
                Some("the delegated ChatGPT page account could not be compared")
            }
        };
        if let Some(refusal) = refusal {
            return Err(Ending::Failed(format!(
                "{refusal}, so this conversation is not continued. Nothing was sent."
            )));
        }
    }
    {
        let mut state = lock(state);
        if state.stop_requested(&turn.turn_id) {
            return Err(Ending::Interrupted(
                "stopped before sending. Nothing was sent.".into(),
            ));
        }
        state
            .mark_send(&turn.thread_id, &turn.turn_id, true)
            .map_err(|error| {
                Ending::Failed(format!(
                    "the send intent could not be stored. Nothing was sent: {error}"
                ))
            })?;
    }
    let submitted = links
        .driver
        .submit(ChatPageSubmit {
            request_id: &turn.turn_id,
            instruction: &turn.instruction,
            session: &turn.session,
            expected_account_id: account.as_deref(),
            model: turn.driver_input.as_ref().map(|input| input.model.as_str()),
            effort: turn.driver_input.as_ref().and_then(|input| input.effort),
        })
        .await;
    match submitted {
        Ok(observation) => Ok(Some(observation)),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "chatgpt shim send unconfirmed; observing without resending");
            Ok(None)
        }
    }
}

async fn watch(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    mut chat_url: Option<String>,
) -> Ending {
    let deadline = turn.started_ms + links.deadline.as_millis() as i64;
    let mut shown = None;
    loop {
        tokio::time::sleep(links.poll).await;
        if lock(state).stop_requested(&turn.turn_id) {
            return stop_page(links, turn).await;
        }
        if chrono::Utc::now().timestamp_millis() >= deadline {
            let _ = links.driver.stop(&turn.turn_id).await;
            return Ending::Failed(format!(
                "no answer within {} minutes; the page was asked to stop",
                links.deadline.as_secs() / 60
            ));
        }
        if let Some(error) = approval::expire(state, links, turn, &shown).await {
            return Ending::Failed(error);
        }
        // A slow or disconnected driver must not extend an outstanding approval window.
        let observation = if let Some((_, expires)) = &shown {
            tokio::time::timeout_at(
                tokio::time::Instant::from_std(*expires),
                links.driver.observe(&turn.turn_id),
            )
            .await
            .ok()
            .and_then(Result::ok)
        } else {
            links.driver.observe(&turn.turn_id).await.ok()
        };
        let Some(observation) = observation else {
            continue;
        };
        // Interrupt may have arrived during the reverse RPC.
        if lock(state).stop_requested(&turn.turn_id) {
            continue;
        }
        match judge(state, turn, &observation, &mut chat_url) {
            Verdict::Wait => {
                let card = observation.approval.as_ref();
                if let Some(error) = approval::step(state, links, turn, card, &mut shown).await {
                    return Ending::Failed(error);
                }
            }
            Verdict::Complete => return answer(state, links, turn, chat_url).await,
            Verdict::End(ending) => return ending,
        }
    }
}

/// A restart uses the same bounded policy; an unconfirmed stop is never reported as confirmed.
async fn stop_page(links: &TurnLinks, turn: &PendingTurn) -> Ending {
    for attempt in 1..=STOP_ATTEMPTS {
        match links.driver.stop(&turn.turn_id).await {
            Ok(()) => return Ending::Interrupted("stopped by the user".into()),
            Err(error) if attempt == STOP_ATTEMPTS => {
                return Ending::Interrupted(format!(
                    "the page did not confirm the stop ({error:#}); ChatGPT may still finish the answer"
                ));
            }
            Err(_) => tokio::time::sleep(links.poll).await,
        }
    }
    unreachable!()
}

fn judge(
    state: &Mutex<ChatgptShimState>,
    turn: &PendingTurn,
    observation: &Observation,
    chat_url: &mut Option<String>,
) -> Verdict {
    if let Some(url) = observation
        .conversation_url
        .as_deref()
        .filter(|url| conversation_id(url).is_some())
    {
        if let Err(error) = lock(state).remember_conversation(&turn.thread_id, url) {
            return Verdict::End(Ending::Failed(format!(
                "the conversation mapping could not be stored; further sends without a mapping are blocked: {error}"
            )));
        }
        *chat_url = Some(url.to_string());
    }
    if observation.delivery == Delivery::NotSent {
        // If clearing the flag fails, the conservative durable dispatch intent remains.
        let _ = lock(state).mark_send(&turn.thread_id, &turn.turn_id, false);
    }
    let reason = observation.reason.as_deref();
    if reason == Some("chat_job_missing") {
        return Verdict::End(Ending::Failed(
            "the Desktop driver has no record of this send; it was not sent again".into(),
        ));
    }
    match observation.phase {
        Phase::Complete if chat_url.is_none() => Verdict::End(Ending::Failed(
            "the completed answer has no durable conversation mapping".into(),
        )),
        Phase::Complete => Verdict::Complete,
        Phase::Stopped => Verdict::End(Ending::Interrupted(
            "the ChatGPT page stopped the answer".into(),
        )),
        Phase::Failed => Verdict::End(Ending::Failed(failure(
            "the ChatGPT page reported a failure",
            observation,
        ))),
        _ if observation.recovery_exhausted
            || observation.recovery == Some(Recovery::Exhausted) =>
        {
            Verdict::End(Ending::Failed(failure(
                "the ChatGPT page could not be recovered",
                observation,
            )))
        }
        // The driver answers a queued or starting send as `sending`. A stored `not_sent` is final: the page
        // did not click send (real run 2026-12-05).
        _ if observation.delivery == Delivery::NotSent => Verdict::End(Ending::Failed(failure(
            "the ChatGPT page did not send the message",
            observation,
        ))),
        _ => Verdict::Wait,
    }
}

/// Reads the conversation record once; falls back to the page's DOM answer.
async fn answer(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    chat_url: Option<String>,
) -> Ending {
    let page = match links.driver.read_result(&turn.turn_id).await {
        Ok(page) => page,
        Err(error) => {
            return Ending::Failed(format!("the answer could not be read: page: {error:#}"));
        }
    };
    if lock(state).stop_requested(&turn.turn_id) {
        return Ending::Interrupted("stopped by the user".into());
    }
    let record_error = match (
        chat_url.as_deref().and_then(conversation_id),
        page.marker.as_deref(),
    ) {
        (None, _) => "the conversation URL is unknown".to_string(),
        (_, None) => "the driver did not supply a durable message marker".to_string(),
        (Some(id), Some(marker)) => {
            let chats = links.chats.clone();
            let record_id = id.to_string();
            let read = tokio::task::spawn_blocking(move || chats.read_chat_record(&record_id));
            let result = tokio::select! {
                biased;
                _ = wait_for_stop(state, &turn.turn_id, links.poll) => {
                    return Ending::Interrupted("stopped by the user".into());
                }
                result = read => result,
            };
            match result {
                Ok(Ok(record)) => match record_answer(&record, id, marker) {
                    Some(text) => return Ending::Answer(item(&text, None)),
                    None => "the conversation record does not contain this completed user turn"
                        .to_string(),
                },
                Ok(Err(error)) => error.to_string(),
                Err(error) => format!("the record read did not finish: {error}"),
            }
        }
    };
    if page.text.trim().is_empty() {
        Ending::Failed(format!(
            "the answer could not be read: record: {record_error}; page: empty answer"
        ))
    } else {
        Ending::Answer(item(&page.text, Some(&record_error)))
    }
}

pub(super) async fn wait_for_stop(state: &Mutex<ChatgptShimState>, turn_id: &str, poll: Duration) {
    loop {
        if lock(state).stop_requested(turn_id) {
            return;
        }
        tokio::time::sleep(poll).await;
    }
}

/// `record_error` is set when the text is the page's DOM answer, not the record's.
fn item(text: &str, record_error: Option<&str>) -> Value {
    let mut item = wire::agent_message(&new_id("chatgpt-item"), text);
    item["akraAnswerSource"] = json!(if record_error.is_some() {
        "dom"
    } else {
        "conversationRecord"
    });
    if let Some(error) = record_error {
        item["akraRecordError"] = json!(error);
    }
    item
}

/// Only accept a complete record of the exact marked user turn on the expected branch.
fn record_answer(record: &ChatRecord, conversation: &str, marker: &str) -> Option<String> {
    if record.id != conversation
        || record.truncated
        || !marker
            .strip_prefix("[akra-chat:")
            .and_then(|value| value.strip_suffix(']'))
            .is_some_and(|value| {
                value.len() == 36
                    && value.bytes().enumerate().all(|(i, byte)| {
                        if [8, 13, 18, 23].contains(&i) {
                            byte == b'-'
                        } else {
                            byte.is_ascii_hexdigit()
                        }
                    })
            })
    {
        return None;
    }
    let start = record
        .messages
        .iter()
        .rposition(|message| message.role == "user")?;
    let user = &record.messages[start];
    if user.hidden || user.text.lines().next() != Some(marker) {
        return None;
    }
    record.messages[start + 1..]
        .iter()
        .rev()
        .find(|message| {
            message.role == "assistant"
                && !message.hidden
                && matches!(
                    message.kind,
                    ChatContentKind::Text | ChatContentKind::MultimodalText
                )
                && message.recipient.as_deref().is_none_or(|to| to == "all")
                && message.end_turn == Some(true)
                && !message.text.trim().is_empty()
        })
        .map(|message| message.text.clone())
}

fn conversation_id(url: &str) -> Option<&str> {
    ChatSession::Continue {
        chat_url: url.to_string(),
    }
    .valid()
    .then(|| url.strip_prefix(CHAT_URL_PREFIX))
    .flatten()
}

fn not_ready(reason: Option<&str>) -> String {
    match reason {
        Some(NOT_CONNECTED) => {
            "no local Desktop connection: the ChatGPT page driver lives on the local host \
             connection. Connect Desktop to the local host and send again. Nothing was sent."
                .to_string()
        }
        reason => format!(
            "the delegated ChatGPT page is not ready ({}). Nothing was sent.",
            reason.unwrap_or("unavailable")
        ),
    }
}

/// Error text with the driver's reason and, for limits and cooldowns, the retry time.
fn failure(summary: &str, observation: &Observation) -> String {
    let mut text = summary.to_string();
    if let Some(reason) = &observation.reason {
        text.push_str(&format!(" ({reason})"));
    }
    if let Some(retry_at) = observation
        .retry_at
        .and_then(chrono::DateTime::from_timestamp_millis)
    {
        text.push_str(&format!("; retry after {}", retry_at.to_rfc3339()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::chats_port::ChatRecordMessage;

    fn message(role: &str, text: &str) -> ChatRecordMessage {
        ChatRecordMessage {
            id: text.to_string(),
            role: role.to_string(),
            kind: ChatContentKind::Text,
            text: text.to_string(),
            thoughts: Vec::new(),
            recipient: None,
            tool_call: None,
            end_turn: Some(true),
            hidden: false,
        }
    }

    #[test]
    fn the_record_answer_is_the_last_visible_assistant_text_of_the_last_user_turn() {
        let mut tool = message("assistant", "tool call");
        tool.recipient = Some("api_tool.call_tool".into());
        let mut hidden = message("assistant", "hidden");
        hidden.hidden = true;
        const MARKER: &str = "[akra-chat:00000000-0000-4000-8000-000000000001]";
        let record = ChatRecord {
            id: "c".into(),
            title: "t".into(),
            messages: vec![
                message("user", "old"),
                message("assistant", "old answer"),
                message("user", &format!("{MARKER}\n\nnew")),
                message("assistant", "first part"),
                tool,
                message("assistant", "final answer"),
                hidden,
            ],
            truncated: false,
        };
        assert_eq!(
            record_answer(&record, "c", MARKER).as_deref(),
            Some("final answer")
        );
        assert_eq!(record_answer(&record, "other", MARKER), None);
        let mut stale = record.clone();
        stale.messages = vec![message("user", "old"), message("assistant", "old answer")];
        assert_eq!(record_answer(&stale, "c", MARKER), None);
        let mut later = record.clone();
        later.messages.extend([
            message("user", "external turn"),
            message("assistant", "external answer"),
        ]);
        assert_eq!(record_answer(&later, "c", MARKER), None);
        let mut truncated = record.clone();
        truncated.truncated = true;
        assert_eq!(record_answer(&truncated, "c", MARKER), None);
        let unanswered = ChatRecord {
            messages: vec![message("assistant", "old"), message("user", "new")],
            ..record
        };
        assert_eq!(record_answer(&unanswered, "c", MARKER), None);
    }

    #[test]
    fn only_chatgpt_conversation_urls_give_a_record_id() {
        let id = "00000000-0000-0000-0000-00000000000a";
        assert_eq!(conversation_id(&format!("{CHAT_URL_PREFIX}{id}")), Some(id));
        assert_eq!(conversation_id("https://chatgpt.com/c/../x"), None);
        assert_eq!(
            conversation_id(&format!("https://example.com/c/{id}")),
            None
        );
    }
}
