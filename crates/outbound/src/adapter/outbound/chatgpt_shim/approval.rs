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

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::host::{ChatgptShimState, ConnectionId, PendingTurn, new_id};
use super::store::ApprovalClickState;
use super::turn::{TurnLinks, ask_to_stop, wait_for_stop};
use super::{lock, wire};
use crate::application::port::outbound::agent_backend_port::ApprovalCard;
use crate::application::port::outbound::chat_page_driver_port::{
    ApprovalDecision, ApprovalOutcome, ChatPageApproval, ChatPageApprovalConfirmation,
};

#[derive(Default)]
pub(super) struct ApprovalBoard {
    /// The card each running turn shows now, by turn id.
    open: HashMap<String, OpenApproval>,
    /// What happened to each turn's cards. The runner adds them to the end of the turn.
    notes: HashMap<String, Vec<String>>,
}

struct OpenApproval {
    thread_id: String,
    approval_id: String,
    card: ApprovalCard,
    deadline: Instant,
    // Every (re)subscription gets its own generation of the request.
    sent_to: HashMap<ConnectionId, String>,
    choice: Option<ApprovalDecision>,
    taken: bool,
}

/// The card the runner showed last: its id and monotonic decision deadline.
pub(super) type ShownCard = Option<(String, Instant)>;

impl ChatgptShimState {
    pub(super) fn pending_approval(&self, thread_id: &str) -> Option<Value> {
        let (turn_id, open) = self.approvals.open.iter().find(|(turn_id, open)| {
            open.thread_id == thread_id
                && open.choice.is_none()
                && Instant::now() < open.deadline
                && !self.stop_requested(turn_id)
        })?;
        Some(json!({
            "approvalId": open.approval_id,
            "turnId": turn_id,
            "app": open.card.app,
            "tool": open.card.tool,
            "remainingMs": u64::try_from(open.deadline.saturating_duration_since(Instant::now()).as_millis()).ok()?,
            "host": "chatgpt-poc",
        }))
    }

    /// Offer a fresh card only while the turn is live and the complete description can be shown.
    pub(super) fn offer_approval(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        card: &ApprovalCard,
        deadline: Instant,
    ) {
        self.withdraw_approval(turn_id);
        if self.stop_requested(turn_id) || Instant::now() >= deadline {
            return;
        }
        let mut open = OpenApproval {
            thread_id: thread_id.to_string(),
            approval_id: new_id("web-approval"),
            card: card.clone(),
            deadline,
            sent_to: HashMap::new(),
            choice: None,
            taken: false,
        };
        for connection in self.subscribers_of(thread_id) {
            let id = new_id("chatgpt-approval");
            self.send(
                connection,
                &wire::tool_approval_request(&id, thread_id, turn_id, card),
            );
            open.sent_to.insert(connection, id);
        }
        self.approvals.open.insert(turn_id.to_string(), open);
    }

    /// Full automation answers its own goal's open card with "Allow once". "Always allow" is never
    /// chosen. Each poll asks again, so a goal switched to full automation also answers a waiting card.
    fn auto_allow(&mut self, turn_id: &str) {
        let waiting = self
            .approvals
            .open
            .get(turn_id)
            .is_some_and(|open| open.choice.is_none());
        if waiting
            && self
                .goals
                .as_ref()
                .is_some_and(|goals| goals.auto_approves_tools(turn_id))
        {
            self.set_approval_choice(turn_id, ApprovalDecision::AllowOnce);
            self.note_approval(turn_id, "full automation chose Allow once".into());
        }
    }

    /// Ends the card and resolves each connection's own request generation.
    pub(super) fn withdraw_approval(&mut self, turn_id: &str) -> bool {
        let Some(open) = self.approvals.open.remove(turn_id) else {
            return false;
        };
        if open.choice.is_some() {
            return false;
        }
        for (connection, id) in &open.sent_to {
            self.send(*connection, &resolved(&open.thread_id, id));
        }
        true
    }

    /// Revoke a connection's authority as soon as it unsubscribes or disconnects.
    pub(super) fn revoke_approvals(&mut self, connection: ConnectionId, thread_id: Option<&str>) {
        let mut messages = Vec::new();
        for open in self.approvals.open.values_mut() {
            if thread_id.is_none_or(|id| id == open.thread_id)
                && let Some(id) = open.sent_to.remove(&connection)
            {
                messages.push(resolved(&open.thread_id, &id));
            }
        }
        for message in messages {
            self.send(connection, &message);
        }
    }

    /// Accept only a current subscriber, matching generation, live turn and unexpired card.
    pub(super) fn answer_approval(
        &mut self,
        connection: ConnectionId,
        id: &Value,
        result: Option<&Value>,
    ) {
        let Some(decision) = result.and_then(decision) else {
            return;
        };
        let Some((turn_id, open)) = self.approvals.open.iter().find(|(_, open)| {
            open.sent_to
                .get(&connection)
                .is_some_and(|request| id.as_str() == Some(request.as_str()))
        }) else {
            return;
        };
        if open.choice.is_some()
            || Instant::now() >= open.deadline
            || self.stop_requested(turn_id)
            || !self.subscribers_of(&open.thread_id).contains(&connection)
        {
            return;
        }
        self.set_approval_choice(&turn_id.clone(), decision);
    }

    pub(super) fn request_human_approval(&mut self, params: &Value) -> anyhow::Result<()> {
        let thread_id = params["threadId"].as_str().unwrap_or_default();
        let turn_id = params["turnId"].as_str().unwrap_or_default();
        let approval_id = params["approvalId"].as_str().unwrap_or_default();
        let decision: ApprovalDecision = serde_json::from_value(params["choice"].clone())?;
        anyhow::ensure!(
            self.approval_identity(thread_id, turn_id).is_some(),
            "the turn has no verified Web Host approval context"
        );
        let open = self.approvals.open.get(turn_id).filter(|open| {
            open.thread_id == thread_id
                && open.approval_id == approval_id
                && open.choice.is_none()
                && Instant::now() < open.deadline
                && !self.stop_requested(turn_id)
        });
        anyhow::ensure!(open.is_some(), "web approval is stale or already requested");
        self.set_approval_choice(turn_id, decision);
        Ok(())
    }

    fn set_approval_choice(&mut self, turn_id: &str, decision: ApprovalDecision) {
        let Some(open) = self.approvals.open.get_mut(turn_id) else {
            return;
        };
        open.choice = Some(decision);
        let thread_id = open.thread_id.clone();
        let requests = std::mem::take(&mut open.sent_to);
        for (connection, id) in requests {
            self.send(connection, &resolved(&thread_id, &id));
        }
    }

    /// A resume rotates only this connection's request ID, including after OFF -> ON.
    pub(super) fn replay_approvals(&mut self, connection: ConnectionId, thread_id: &str) {
        let mut messages = Vec::new();
        for (turn_id, open) in &mut self.approvals.open {
            if open.thread_id != thread_id
                || open.choice.is_some()
                || Instant::now() >= open.deadline
            {
                continue;
            }
            let id = new_id("chatgpt-approval");
            if let Some(old) = open.sent_to.insert(connection, id.clone()) {
                messages.push(resolved(thread_id, &old));
            }
            messages.push(wire::tool_approval_request(
                &id, thread_id, turn_id, &open.card,
            ));
        }
        for request in messages {
            self.send(connection, &request);
        }
    }

    fn take_approval_choice(
        &mut self,
        turn_id: &str,
    ) -> Option<(ApprovalCard, ApprovalDecision, Instant)> {
        if self.stop_requested(turn_id) {
            return None;
        }
        let open = self.approvals.open.get_mut(turn_id)?;
        if Instant::now() >= open.deadline {
            return None;
        }
        let decision = open.choice.filter(|_| !open.taken)?;
        open.taken = true;
        Some((open.card.clone(), decision, open.deadline))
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
    if shown.as_ref().is_none_or(|(id, _)| *id != card.id) {
        // A restart cannot prove the age of an approval shown before the crash.
        // Do not reset that decision window or permit a new click.
        if turn.resumed || !wire::approval_details_fit(card) {
            lock(state).withdraw_approval(&turn.turn_id);
            let _ = ask_to_stop(state, links, turn).await;
            return Some(
                "approval age or complete details cannot be verified; the page was asked to stop"
                    .into(),
            );
        }
        let deadline = Instant::now() + links.approval_window;
        *shown = Some((card.id.clone(), deadline));
        lock(state).offer_approval(&turn.thread_id, &turn.turn_id, card, deadline);
    } else if let Some((_, deadline)) = shown {
        let mut state = lock(state);
        if !state.approvals.open.contains_key(&turn.turn_id)
            && !state.approval_click_recorded(&turn.thread_id, &turn.turn_id, &card.id)
        {
            state.offer_approval(&turn.thread_id, &turn.turn_id, card, *deadline);
        }
    }
    if let Some(error) = expire(state, links, turn, shown).await {
        return Some(error);
    }
    let choice = {
        let mut state = lock(state);
        state.auto_allow(&turn.turn_id);
        state.take_approval_choice(&turn.turn_id)
    };
    if let Some((card, decision, deadline)) = choice {
        click(state, links, turn, &card, decision, deadline).await;
    }
    None
}

/// Expiration must not depend on a successful observation RPC.
pub(super) async fn expire(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    shown: &ShownCard,
) -> Option<String> {
    let (id, deadline) = shown.as_ref()?;
    if Instant::now() < *deadline {
        return None;
    }
    let unanswered = lock(state).withdraw_approval(&turn.turn_id);
    let _ = ask_to_stop(state, links, turn).await;
    Some(format!(
        "tool approval card {id}: {} within {} seconds; the page was asked to stop",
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
    deadline: Instant,
) {
    let choice = match decision {
        ApprovalDecision::AllowOnce => "Allow once",
        ApprovalDecision::Deny => "Deny",
    };
    if lock(state)
        .record_approval_intent(&turn.thread_id, &turn.turn_id, &card.id, decision)
        .is_err()
    {
        lock(state).note_approval(
            &turn.turn_id,
            format!(
                "{}: {choice} intent was unavailable; no click was sent",
                label(card)
            ),
        );
        return;
    }
    let identity = lock(state).approval_identity(&turn.thread_id, &turn.turn_id);
    let resolve = async {
        let mut approval = ChatPageApproval {
            request_id: &turn.turn_id,
            card_id: &card.id,
            decision,
            expected_account_id: None,
            expected_web_host_id: None,
            confirmation: None,
        };
        if let Some((host, hash)) = &identity {
            let account = links.driver.account_id().await;
            let matched = account.as_ref().is_some_and(|account| {
                format!("{:x}", Sha256::digest(account.as_bytes())) == *hash
            });
            if !matched || links.driver.web_host_id().as_deref() != Some(host.as_str()) {
                return Ok(ApprovalOutcome {
                    clicked: false,
                    reason: Some("approval_identity_changed".into()),
                });
            }
            approval.expected_account_id = account.as_deref();
            approval.expected_web_host_id = Some(host);
            approval.confirmation = Some(ChatPageApprovalConfirmation {
                app: &card.app,
                tool: card.tool.as_deref(),
                details: card.details.as_deref(),
                expires_at_ms: chrono::Utc::now().timestamp_millis().saturating_add(
                    i64::try_from(
                        deadline
                            .saturating_duration_since(Instant::now())
                            .as_millis(),
                    )
                    .unwrap_or(i64::MAX),
                ),
            });
            links.driver.resolve_approval(approval).await
        } else {
            links.driver.resolve_approval(approval).await
        }
    };
    let (result, text) = tokio::select! {
        biased;
        _ = wait_for_stop(state, &turn.turn_id, links.poll) => {
            (ApprovalClickState::Unknown, format!("stopped while {choice} was pending; its result is unknown"))
        }
        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
            (ApprovalClickState::Unknown, format!("{choice} reached the deadline; its result is unknown"))
        }
        outcome = resolve => click_result(choice, outcome),
    };
    let mut state = lock(state);
    if state
        .record_approval_result(&turn.thread_id, &turn.turn_id, &card.id, result)
        .is_err()
    {
        state.note_approval(
            &turn.turn_id,
            format!("{}: could not persist click result", label(card)),
        );
    }
    state.note_approval(&turn.turn_id, format!("{}: {text}", label(card)));
}

fn click_result(
    choice: &str,
    outcome: anyhow::Result<ApprovalOutcome>,
) -> (ApprovalClickState, String) {
    match outcome {
        Ok(ApprovalOutcome {
            clicked: true,
            reason: None,
        }) => (ApprovalClickState::Clicked, format!("{choice} was clicked")),
        Ok(ApprovalOutcome {
            clicked: true,
            reason: Some(reason),
        }) => (
            ApprovalClickState::Unknown,
            format!(
                "{choice} was clicked, but its result is unknown ({reason}); it is not clicked again"
            ),
        ),
        Ok(ApprovalOutcome {
            clicked: false,
            reason,
        }) => (
            ApprovalClickState::NotClicked,
            format!(
                "{choice} was not clicked ({})",
                reason.as_deref().unwrap_or("no reason")
            ),
        ),
        Err(error) => (
            ApprovalClickState::Unknown,
            format!("the {choice} click result is unknown ({error:#}); it is not sent again"),
        ),
    }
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

fn resolved(thread_id: &str, request_id: &str) -> Value {
    wire::notification(
        "serverRequest/resolved",
        json!({ "threadId": thread_id, "requestId": request_id }),
    )
}
