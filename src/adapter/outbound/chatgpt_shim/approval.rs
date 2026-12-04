//! ChatGPT tool approval cards as approval cards of the Akra thread (plan 37 §5.3, Q-37-7, C3).
//!
//! - A card the driver observes becomes an `mcpServer/elicitation/request` to the thread's subscribers.
//!   A connection that subscribes while the card waits gets the same request.
//! - The first answer from a connection that got the request wins. Accept is "Allow once"; decline and
//!   cancel are "Deny". "Always allow" and session-wide approval do not exist here. Subscribers get
//!   `serverRequest/resolved`. Duplicate, stale and unknown answers are dropped.
//! - The runner takes a choice once and clicks it once through the driver. It does not observe while the
//!   click runs: the click can take about 65 s, and an observe behind it would only time out (4 s).
//! - A card that waits past the decision window is withdrawn, and the page is asked to stop.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde_json::{Value, json};

use super::host::{ChatgptShimState, ConnectionId, PendingTurn, new_id};
use super::turn::{TurnLinks, wait_for_stop};
use super::{lock, wire};
use crate::application::port::outbound::agent_backend_port::ApprovalCard;
use crate::application::port::outbound::chat_page_driver_port::{
    ApprovalDecision, ApprovalOutcome,
};

#[derive(Default)]
pub(super) struct ApprovalBoard {
    /// The card each running turn shows now, by turn id.
    open: HashMap<String, OpenApproval>,
    /// What happened to each turn's cards. The runner adds them to the end of the turn.
    notes: HashMap<String, Vec<String>>,
}

struct OpenApproval {
    request_id: String,
    thread_id: String,
    card: ApprovalCard,
    request: Value,
    sent_to: HashSet<ConnectionId>,
    choice: Option<ApprovalDecision>,
    taken: bool,
}

/// The card the runner showed last: its id and when the runner first saw it (ms).
pub(super) type ShownCard = Option<(String, i64)>;

impl ChatgptShimState {
    /// Shows the card as a server request unless it is the card shown now. A replaced card is withdrawn.
    pub(super) fn offer_approval(&mut self, thread_id: &str, turn_id: &str, card: &ApprovalCard) {
        if self
            .approvals
            .open
            .get(turn_id)
            .is_some_and(|open| open.card.id == card.id)
        {
            return;
        }
        self.withdraw_approval(turn_id);
        let request_id = new_id("chatgpt-approval");
        let request = wire::tool_approval_request(&request_id, thread_id, turn_id, card);
        let sent_to = self.subscribers_of(thread_id);
        for connection in &sent_to {
            self.send(*connection, &request);
        }
        self.approvals.open.insert(
            turn_id.to_string(),
            OpenApproval {
                request_id,
                thread_id: thread_id.to_string(),
                card: card.clone(),
                request,
                sent_to,
                choice: None,
                taken: false,
            },
        );
    }

    /// Ends the turn's open card. True when it had no answer: then subscribers get `serverRequest/resolved`.
    pub(super) fn withdraw_approval(&mut self, turn_id: &str) -> bool {
        let Some(open) = self.approvals.open.remove(turn_id) else {
            return false;
        };
        if open.choice.is_some() {
            return false;
        }
        self.broadcast(&open.thread_id, &resolved(&open));
        true
    }

    /// A client's answer to a server request. Only the first answer from a connection that got the request counts.
    pub(super) fn answer_approval(
        &mut self,
        connection: ConnectionId,
        id: &Value,
        result: Option<&Value>,
    ) {
        let Some(open) = self
            .approvals
            .open
            .values_mut()
            .find(|open| id.as_str() == Some(open.request_id.as_str()))
        else {
            return;
        };
        if open.choice.is_some() || !open.sent_to.contains(&connection) {
            return;
        }
        let Some(decision) = result.and_then(decision) else {
            return;
        };
        open.choice = Some(decision);
        let (thread_id, message) = (open.thread_id.clone(), resolved(open));
        self.broadcast(&thread_id, &message);
    }

    /// A connection that subscribes while a card waits gets its request too.
    pub(super) fn replay_approvals(&mut self, connection: ConnectionId, thread_id: &str) {
        let mut requests = Vec::new();
        for open in self.approvals.open.values_mut() {
            if open.thread_id == thread_id
                && open.choice.is_none()
                && open.sent_to.insert(connection)
            {
                requests.push(open.request.clone());
            }
        }
        for request in &requests {
            self.send(connection, request);
        }
    }

    /// The answered choice of the turn's card, once.
    fn take_approval_choice(&mut self, turn_id: &str) -> Option<(ApprovalCard, ApprovalDecision)> {
        let open = self.approvals.open.get_mut(turn_id)?;
        let decision = open.choice.filter(|_| !open.taken)?;
        open.taken = true;
        Some((open.card.clone(), decision))
    }

    fn note_approval(&mut self, turn_id: &str, note: String) {
        tracing::info!(note = %note, "chatgpt shim tool approval");
        self.approvals
            .notes
            .entry(turn_id.to_string())
            .or_default()
            .push(note);
    }

    pub(super) fn take_approval_notes(&mut self, turn_id: &str) -> Vec<String> {
        self.approvals.notes.remove(turn_id).unwrap_or_default()
    }
}

/// One poll's approval work for the card the page shows (`None`: no card). `Some(error)` ends the turn as
/// failed: a card waited past the decision window and the page was asked to stop.
pub(super) async fn step(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    card: Option<&ApprovalCard>,
    shown: &mut ShownCard,
) -> Option<String> {
    let Some(card) = card else {
        if lock(state).withdraw_approval(&turn.turn_id) {
            note(
                state,
                turn,
                shown,
                "the card closed on the ChatGPT page before a choice in Akra",
            );
        }
        *shown = None;
        return None;
    };
    let now = chrono::Utc::now().timestamp_millis();
    if shown.as_ref().is_none_or(|(id, _)| *id != card.id) {
        *shown = Some((card.id.clone(), now));
        lock(state).offer_approval(&turn.thread_id, &turn.turn_id, card);
    }
    let choice = lock(state).take_approval_choice(&turn.turn_id);
    if let Some((card, decision)) = choice {
        click(state, links, turn, &card, decision).await;
        return None;
    }
    let seen = shown.as_ref().map_or(now, |(_, seen)| *seen);
    if now - seen < links.approval_window.as_millis() as i64 {
        return None;
    }
    let unanswered = lock(state).withdraw_approval(&turn.turn_id);
    let _ = links.driver.stop(&turn.turn_id).await;
    Some(format!(
        "{}: {} within {} seconds; the page was asked to stop",
        label(card),
        if unanswered {
            "no choice was made"
        } else {
            "the card did not close"
        },
        links.approval_window.as_secs()
    ))
}

/// Clicks the choice once. A stop request ends the wait; the driver's stop then refuses the click.
async fn click(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    card: &ApprovalCard,
    decision: ApprovalDecision,
) {
    let choice = match decision {
        ApprovalDecision::AllowOnce => "Allow once",
        ApprovalDecision::Deny => "Deny",
    };
    let resolve = links
        .driver
        .resolve_approval(&turn.turn_id, &card.id, decision);
    let outcome = tokio::select! {
        biased;
        _ = wait_for_stop(state, &turn.turn_id, links.poll) => {
            let text = format!("{}: stopped while {choice} was pending; its result is unknown", label(card));
            lock(state).note_approval(&turn.turn_id, text);
            return;
        }
        outcome = resolve => outcome,
    };
    let result = match outcome {
        Ok(ApprovalOutcome {
            clicked: true,
            reason: None,
        }) => format!("{choice} was clicked"),
        Ok(ApprovalOutcome {
            clicked: true,
            reason: Some(reason),
        }) => format!(
            "{choice} was clicked, but its result is unknown ({reason}); it is not clicked again"
        ),
        Ok(ApprovalOutcome {
            clicked: false,
            reason,
        }) => format!(
            "{choice} was not clicked ({})",
            reason.as_deref().unwrap_or("no reason")
        ),
        Err(error) => {
            format!("the {choice} click result is unknown ({error:#}); it is not sent again")
        }
    };
    lock(state).note_approval(&turn.turn_id, format!("{}: {result}", label(card)));
}

fn note(state: &Mutex<ChatgptShimState>, turn: &PendingTurn, shown: &ShownCard, text: &str) {
    let card = shown.as_ref().map_or("", |(id, _)| id.as_str());
    lock(state).note_approval(&turn.turn_id, format!("tool approval card {card}: {text}"));
}

fn label(card: &ApprovalCard) -> String {
    match card.tool.as_deref() {
        Some(tool) => format!("tool approval {} / {}", card.app, tool),
        None => format!("tool approval {}", card.app),
    }
}

fn decision(result: &Value) -> Option<ApprovalDecision> {
    match result.get("action")?.as_str()? {
        "accept" => Some(ApprovalDecision::AllowOnce),
        "decline" | "cancel" => Some(ApprovalDecision::Deny),
        _ => None,
    }
}

fn resolved(open: &OpenApproval) -> Value {
    wire::notification(
        "serverRequest/resolved",
        json!({ "threadId": open.thread_id, "requestId": open.request_id }),
    )
}
