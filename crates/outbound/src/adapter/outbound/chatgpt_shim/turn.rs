//! One turn on the ChatGPT page through the local Desktop's delegated driver (plan 37 §5.2, B1).
//!
//! - The turn id is the driver request id. The runner sends it at most once. A send whose delivery it
//!   cannot confirm is only observed, never sent again. A restart observes the same id.
//! - It continues the thread's conversation only when the page account matches the bearer account.
//! - On completion it reads the conversation record once. If that read fails (429 included) it stores
//!   the page's DOM answer and marks the item.
//! - From the record it also stores the user-visible reasoning recap before the answer (D2).
//!   Hidden messages and raw thoughts are never published. The DOM fallback has no reasoning.

mod execution;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::host::{ChatgptShimState, MAX_INSTRUCTION_CHARS, PendingTurn, new_id};
use super::tools::{self, ChatgptToolSource};
use super::{approval, lock, observation, wire};
use crate::application::port::outbound::agent_backend_port::Observation;
use crate::application::port::outbound::chat_page_driver_port::{
    ChatPageDriverPort, ChatPageStatus, ChatPageStopState, ChatPageSubmit, NOT_CONNECTED,
};
use crate::application::port::outbound::chats_port::{
    ChatContentKind, ChatRecord, ChatRecordMessage, ChatsPort,
};
use crate::domain::delegation::{
    AccountMatch, BackendState, ChatSession, Delivery, Phase, Recovery,
};
use crate::domain::goal::{TunnelSignal, observation_is_fresh};

const CHAT_URL_PREFIX: &str = "https://chatgpt.com/c/";
/// Attempts at a stop or at the page's result before the turn ends without it.
const PAGE_ATTEMPTS: u32 = 5;
const GRANT_RENEWAL_MS: i64 = 10 * 60_000;

/// What the runner talks to. Tests swap the driver, the record reader, and the clock.
pub struct TurnLinks {
    pub(super) driver: Arc<dyn ChatPageDriverPort>,
    pub(super) chats: Arc<dyn ChatsPort>,
    pub(super) poll: Duration,
    /// From the turn start. Long thinking answers take minutes; a lost page must still end the turn.
    pub(super) deadline: Duration,
    /// From the start of a goal step. A step can run host tools for hours; this matches the Tunnel's
    /// 12 h goal observation binding (RefinedStone/akra-desktop#3727).
    pub(super) goal_deadline: Duration,
    /// The configured tool host list (C2, plan 38). Each turn sends with its thread's host only.
    pub tools: Option<ChatgptToolSource>,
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
            goal_deadline: Duration::from_secs(12 * 60 * 60),
            tools: None,
            approval_window: Duration::from_secs(50),
        }
    }
}

enum Ending {
    Completed,
    /// The turn's items in order. The answer is last.
    Answer(Vec<Value>),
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
    execution::retire(&turn);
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
            Ending::Answer(mut items) => {
                if !approvals.is_empty()
                    && let Some(answer) = items.last_mut()
                {
                    answer["akraToolApprovals"] = json!(approvals);
                }
                match items
                    .iter()
                    .try_for_each(|item| state.add_item(&turn.thread_id, &turn.turn_id, item))
                {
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

pub(super) const GOAL_IDENTITY: &str = "원래 목표 실행 계정 확인 실패";
pub(super) const GOAL_CONVERSATION: &str = "the observed ChatGPT conversation changed";

/// A bearer and a page can move to the same *different* account. Always check
/// the private pin first. Reconciliation never installs a new pin.
/// `Unknown` means that Desktop gave no answer now. It is not another account.
async fn goal_account(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    page: bool,
) -> AccountMatch {
    if !turn.turn_id.starts_with("goal-") {
        return AccountMatch::Match;
    }
    let Some(id) = links.driver.account_id().await.filter(|s| !s.is_empty()) else {
        return AccountMatch::Unknown;
    };
    let hash = format!("{:x}", Sha256::digest(id.as_bytes()));
    if !lock(state).goal_account_matches(&turn.thread_id, &hash) {
        return AccountMatch::Mismatch;
    }
    if !page {
        return AccountMatch::Match;
    }
    links.driver.status(Some(&id)).await.backend.account_match
}

/// `Err(None)`: no answer now, so observe again. `Err(Some(_))`: another account.
async fn same_account(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    page: bool,
) -> Result<(), Option<Ending>> {
    match goal_account(state, links, turn, page).await {
        AccountMatch::Match => {}
        AccountMatch::Unknown => return Err(None),
        AccountMatch::Mismatch => return Err(Some(Ending::Failed(GOAL_IDENTITY.into()))),
    }
    match bound_web_account(state, links, turn).await {
        AccountMatch::Match => Ok(()),
        AccountMatch::Unknown => Err(None),
        AccountMatch::Mismatch => Err(Some(Ending::Failed(
            "web_execution_result_account_unverified".into(),
        ))),
    }
}

async fn drive(state: &Mutex<ChatgptShimState>, links: &TurnLinks, turn: &PendingTurn) -> Ending {
    if turn.resumed && lock(state).proven_unsent_after_restart(&turn.thread_id, &turn.turn_id) {
        return Ending::Failed("전송 시작 기록 없음 · 미전송 확인".into());
    }
    if turn.resumed {
        loop {
            if lock(state).stop_requested(&turn.turn_id) {
                return stop_page(state, links, turn).await;
            }
            if !lock(state).has_answer(&turn.thread_id, &turn.turn_id) {
                break;
            }
            match goal_account(state, links, turn, true).await {
                AccountMatch::Match => return Ending::Completed,
                AccountMatch::Unknown if wall_ms() < deadline(links, turn) => {}
                _ => return Ending::Failed(GOAL_IDENTITY.into()),
            }
            tokio::time::sleep(links.poll).await;
        }
    }
    let mut chat_url = turn.session.selected_url().map(str::to_string);
    let mut account_match = if turn.resumed && turn.turn_id.starts_with("goal-") {
        AccountMatch::Match
    } else {
        AccountMatch::Unknown
    };
    if !turn.resumed {
        let observation = match send(state, links, turn, &mut account_match).await {
            Ok(observation) => observation,
            Err(ending) => return ending,
        };
        if lock(state).stop_requested(&turn.turn_id) {
            return watch(state, links, turn, chat_url, account_match).await;
        }
        if let Some((observation, observed_at)) = observation {
            match judge(
                state,
                turn,
                &observation,
                &mut chat_url,
                account_match,
                observed_at,
            ) {
                Verdict::Wait | Verdict::Complete => {}
                Verdict::End(ending) => return ending,
            }
        }
    } else {
        chat_url = lock(state).conversation_url(&turn.thread_id);
    }
    watch(state, links, turn, chat_url, account_match).await
}

/// Checks the driver and the account, then sends once. `Ok(None)`: the send's delivery is unknown.
async fn send(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    account_match: &mut AccountMatch,
) -> Result<Option<(Observation, i64)>, Ending> {
    // ADE can begin with an ordinary chat and add a goal later. Establish the
    // first authenticated owner *before* creating its URL; never retrofit a
    // prior conversation from whichever account happens to be signed in now.
    let host_id = links.driver.web_host_id();
    let bound = {
        let host = lock(state);
        host.needs_account_binding(turn)
            || (host.goals.is_some()
                && host_id.is_some()
                && matches!(turn.session, ChatSession::New)
                && !turn.turn_id.starts_with("goal-"))
    };
    let web_host_id = if bound {
        Some(host_id.ok_or_else(|| Ending::Failed("web_host_unavailable".into()))?)
    } else {
        None
    };
    let account = links.driver.account_id().await;
    let health_started_at = wall_ms();
    let status = links.driver.status(account.as_deref()).await;
    note_goal_health(state, turn, &status, health_started_at);
    let status = status.backend;
    *account_match = status.account_match;
    if turn.turn_id.starts_with("goal-") {
        let gate = lock(state).goal_readiness(&turn.thread_id, account.as_deref(), &status);
        if gate != crate::domain::goal::GoalReadiness::Ready {
            return Err(Ending::Failed(format!(
                "{} · 미전송 ({})",
                gate.reason(),
                gate.code()
            )));
        }
    }
    if bound
        && status.tunnel.as_ref().is_some_and(|tunnel| {
            tunnel.readiness == Some(crate::domain::delegation::TunnelReadiness::LoginRequired)
        })
    {
        return Err(Ending::Failed("web_execution_login_required".into()));
    }
    if status.status.state != BackendState::Ready {
        return Err(Ending::Failed(not_ready(status.status.reason.as_deref())));
    }
    if bound {
        let id = account
            .as_deref()
            .filter(|id| !id.is_empty() && status.account_match == AccountMatch::Match)
            .ok_or_else(|| Ending::Failed("web_execution_account_unverified".into()))?;
        let fingerprint = format!("{:x}", Sha256::digest(id.as_bytes()));
        lock(state)
            .record_web_account(turn, &fingerprint)
            .map_err(|error| Ending::Failed(error.to_string()))?;
    }
    if turn.turn_id.starts_with("goal-") {
        let id = account
            .as_deref()
            .filter(|id| !id.is_empty() && status.account_match == AccountMatch::Match)
            .ok_or_else(|| Ending::Failed(format!("{GOAL_IDENTITY} · 미전송")))?;
        let hash = format!("{:x}", Sha256::digest(id.as_bytes()));
        lock(state)
            .pin_goal_account(&turn.thread_id, &hash)
            .map_err(|error| {
                if error.is::<crate::domain::goal::GoalConflict>() {
                    Ending::Failed(format!("{GOAL_IDENTITY} · 미전송"))
                } else {
                    Ending::Failed("목표 실행 계정을 저장하지 못했습니다 · 미전송".into())
                }
            })?;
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
    // Issuance can fail locally. Persist send_started only after it succeeds,
    // so retry_unsent still has durable proof that no driver request ran.
    let prepared = execution::prepare(turn, turn.instruction.clone(), wall_ms()).map_err(|_| {
        Ending::Failed("Tunnel 실행권을 확인하지 못했습니다. Nothing was sent.".into())
    })?;
    let stop_host_id = web_host_id
        .as_ref()
        .and_then(|_| links.driver.stop_host_id());
    let stop_scope = {
        let mut state = lock(state);
        if state.stop_requested(&turn.turn_id) {
            return Err(Ending::Interrupted(
                "stopped before sending. Nothing was sent.".into(),
            ));
        }
        state
            .mark_send(
                &turn.thread_id,
                &turn.turn_id,
                true,
                web_host_id
                    .as_deref()
                    .map(|id| (id, stop_host_id.as_deref())),
            )
            .map_err(|error| {
                Ending::Failed(format!(
                    "the send intent could not be stored. Nothing was sent: {error}"
                ))
            })?;
        if let Some(activity) = state.goal_activity(&turn.turn_id) {
            activity.delivery = Some(Delivery::Sending);
        }
        state.stop_scope(&turn.thread_id, &turn.turn_id)
    };
    // The bind line must keep the message within the driver's limit; otherwise this send asks for none.
    let room = MAX_INSTRUCTION_CHARS
        .saturating_sub(prepared.encode_utf16().count())
        .saturating_sub(2);
    let instruction = match observation_directory(turn).and_then(|directory| {
        observation::bind_request(
            directory,
            &turn.thread_id,
            chrono::Utc::now().timestamp_millis(),
            room,
            turn.turn_id.starts_with("goal-"),
        )
    }) {
        Some(bind) => format!("{prepared}\n\n{bind}"),
        None => prepared,
    };
    let observed_at = wall_ms();
    let submitted = links
        .driver
        .submit(ChatPageSubmit {
            request_id: &turn.turn_id,
            previous_goal_turn: turn.previous_goal_turn.as_deref(),
            instruction: &instruction,
            session: &turn.session,
            expected_account_id: account.as_deref(),
            expected_web_host_id: web_host_id.as_deref(),
            stop_scope: stop_scope.as_ref(),
            model: picker_choice(turn).map(|input| input.model.as_str()),
            effort: picker_choice(turn).and_then(|input| input.effort),
            connector: turn
                .tools
                .as_ref()
                .and_then(|tools| tools.connector.as_ref()),
            images: &turn.images,
        })
        .await;
    match submitted {
        Ok(observation)
            if !turn.turn_id.starts_with("goal-")
                || observation_is_fresh(observed_at, wall_ms()) =>
        {
            Ok(Some((observation, observed_at)))
        }
        Ok(_) => {
            note_send_unconfirmed(state, turn);
            Ok(None)
        }
        Err(error) => {
            note_send_unconfirmed(state, turn);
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
    account_match: AccountMatch,
) -> Ending {
    let mut check_account_at = if turn.resumed {
        0
    } else {
        chrono::Utc::now().timestamp_millis() + 60_000
    };
    let managed = turn.turn_id.starts_with("goal-");
    let deadline = deadline(links, turn);
    let timeout_unknown =
        || Ending::Failed("관찰 시간 초과 · 기존 요청의 외부 실행 종료 미확인".into());
    let mut shown = None;
    let mut recheck_web_account = turn.resumed;
    let mut renew_grant_at = if turn.resumed {
        0
    } else {
        wall_ms() + GRANT_RENEWAL_MS
    };
    let mut result_failures = 0;
    loop {
        tokio::time::sleep(links.poll).await;
        if lock(state).stop_requested(&turn.turn_id) {
            return stop_page(state, links, turn).await;
        }
        // The card's window ends also while the account is unknown.
        if let Some(error) = approval::expire(state, links, turn, &shown).await {
            return Ending::Failed(error);
        }
        let now = wall_ms();
        if managed {
            let Some(id) = links.driver.account_id().await.filter(|s| !s.is_empty()) else {
                if now >= deadline {
                    return timeout_unknown();
                }
                note_identity_unconfirmed(state, turn);
                check_account_at = 0;
                continue;
            };
            let hash = format!("{:x}", Sha256::digest(id.as_bytes()));
            if !lock(state).goal_account_matches(&turn.thread_id, &hash) {
                return Ending::Failed(GOAL_IDENTITY.into());
            }
            if now >= check_account_at || now >= deadline || shown.is_some() {
                let status = links.driver.status(Some(&id)).await;
                note_goal_health(state, turn, &status, now);
                match status.backend.account_match {
                    AccountMatch::Match => check_account_at = now + 60_000,
                    AccountMatch::Unknown if now < deadline => {
                        note_identity_unconfirmed(state, turn);
                        continue;
                    }
                    AccountMatch::Unknown => return timeout_unknown(),
                    AccountMatch::Mismatch => return Ending::Failed(GOAL_IDENTITY.into()),
                }
            }
        }
        if !managed && now >= deadline {
            let _ = ask_to_stop(state, links, turn).await;
            return Ending::Failed(format!(
                "no answer within {} minutes; the page was asked to stop",
                links.deadline.as_secs() / 60
            ));
        }
        // Stamp the start of the call. A wake-up or delayed reply does not refresh a
        // page snapshot taken before the gap.
        let observed_at = wall_ms();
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
            // The first call after a lost transport can navigate a shared page.
            check_account_at = 0;
            recheck_web_account = true;
            if managed {
                if wall_ms() >= deadline {
                    return timeout_unknown();
                }
                note_driver_loss(state, turn, observed_at);
            }
            continue;
        };
        if managed && !observation_is_fresh(observed_at, wall_ms()) {
            check_account_at = 0;
            continue;
        }
        if matches!(observation.phase, Phase::Disconnected | Phase::Unreachable) {
            check_account_at = 0;
            recheck_web_account = true;
        }
        if lock(state).needs_account_binding(turn)
            && observation.reason.as_deref() == Some("chat_manual_action")
        {
            recheck_web_account = true;
            // Keep the original timer even when the page is with the operator.
            lock(state).withdraw_approval(&turn.turn_id);
            continue;
        }
        if recheck_web_account {
            match bound_web_account(state, links, turn).await {
                AccountMatch::Mismatch => {
                    return Ending::Failed("web_execution_account_changed".into());
                }
                AccountMatch::Unknown => continue,
                AccountMatch::Match => recheck_web_account = false,
            }
        }
        if observation.approval.is_some() {
            match goal_account(state, links, turn, true).await {
                AccountMatch::Match => {}
                AccountMatch::Mismatch => return Ending::Failed(GOAL_IDENTITY.into()),
                AccountMatch::Unknown => {
                    note_identity_unconfirmed(state, turn);
                    check_account_at = 0;
                    continue;
                }
            }
        }
        // Interrupt may have arrived during the reverse RPC.
        if lock(state).stop_requested(&turn.turn_id) {
            continue;
        }
        if managed && !observation_is_fresh(observed_at, wall_ms()) {
            check_account_at = 0;
            continue;
        }
        match judge(
            state,
            turn,
            &observation,
            &mut chat_url,
            account_match,
            observed_at,
        ) {
            Verdict::Wait => {
                if managed && wall_ms() >= deadline {
                    return timeout_unknown();
                }
                if wall_ms() >= renew_grant_at
                    && !matches!(observation.phase, Phase::Disconnected | Phase::Unreachable)
                {
                    let wait = if execution::renew(turn, wall_ms()) {
                        GRANT_RENEWAL_MS
                    } else {
                        60_000
                    };
                    renew_grant_at = wall_ms() + wait;
                }
                let card = observation.approval.as_ref();
                if let Some(error) = approval::step(state, links, turn, card, &mut shown).await {
                    return Ending::Failed(error);
                }
            }
            Verdict::Complete => {
                let url = chat_url.as_deref();
                match answer(state, links, turn, url, &mut result_failures).await {
                    Ok(items) => return Ending::Answer(items),
                    Err(Some(ending)) => return ending,
                    Err(None) if managed && wall_ms() >= deadline => return timeout_unknown(),
                    Err(None) => {
                        note_identity_unconfirmed(state, turn);
                        check_account_at = 0;
                        recheck_web_account = true;
                    }
                }
            }
            Verdict::End(ending) => return ending,
        }
    }
}

fn deadline(links: &TurnLinks, turn: &PendingTurn) -> i64 {
    let limit = if turn.turn_id.starts_with("goal-") {
        links.goal_deadline
    } else {
        links.deadline
    };
    turn.started_ms + limit.as_millis() as i64
}

async fn bound_web_account(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
) -> AccountMatch {
    let identity = lock(state).approval_identity(&turn.thread_id, &turn.turn_id);
    let Some((_, expected_hash)) = identity else {
        return AccountMatch::Match;
    };
    let Some(account) = links.driver.account_id().await else {
        return AccountMatch::Unknown;
    };
    if expected_hash != format!("{:x}", Sha256::digest(account.as_bytes())) {
        return AccountMatch::Mismatch;
    }
    links
        .driver
        .status(Some(&account))
        .await
        .backend
        .account_match
}

/// A restart uses the same bounded policy; an unconfirmed stop is never reported as confirmed.
async fn stop_page(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
) -> Ending {
    let mut error = String::new();
    for attempt in 1..=PAGE_ATTEMPTS {
        error = match goal_account(state, links, turn, true).await {
            AccountMatch::Match => match ask_to_stop(state, links, turn).await {
                PageStop::Confirmed => return Ending::Interrupted("stopped by the user".into()),
                PageStop::Used(outcome) => {
                    return Ending::Interrupted(format!(
                        "{outcome}; ChatGPT may still finish the answer"
                    ));
                }
                PageStop::Failed(error) => error,
            },
            AccountMatch::Unknown => "the page account could not be checked".into(),
            AccountMatch::Mismatch => {
                return Ending::Interrupted(format!(
                    "{GOAL_IDENTITY}; the page was not asked to stop"
                ));
            }
        };
        if attempt < PAGE_ATTEMPTS {
            tokio::time::sleep(links.poll).await;
        }
    }
    Ending::Interrupted(format!(
        "the page did not confirm the stop ({error}); ChatGPT may still finish the answer"
    ))
}

pub(super) enum PageStop {
    /// The turn does not run any more.
    Confirmed,
    /// The page took the one stop of this turn, but the end is not confirmed. A repeat does nothing.
    Used(&'static str),
    /// Nothing was stopped, or the reply was lost. The same request may run again.
    Failed(String),
}

/// Asks the page to stop this turn. A turn that was sent with a scope is stopped by that scope only:
/// no refusal, expiry or lost reply leads to the unbound `stop` (#3787).
pub(super) async fn ask_to_stop(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
) -> PageStop {
    let Some(scope) = lock(state).stop_scope(&turn.thread_id, &turn.turn_id) else {
        return match links.driver.stop(&turn.turn_id).await {
            Ok(()) => PageStop::Confirmed,
            Err(error) => PageStop::Failed(format!("{error:#}")),
        };
    };
    let Some(account) = links.driver.account_id().await.filter(|account| {
        format!("{:x}", Sha256::digest(account.as_bytes())) == scope.account_fingerprint()
    }) else {
        return PageStop::Failed("the ChatGPT account of this turn is not signed in".into());
    };
    let outcome = links.driver.stop_bound(&scope, &account).await;
    if matches!(outcome, Ok(ChatPageStopState::Stopped)) {
        return PageStop::Confirmed;
    }
    // The look proves an end that the receipt missed. After a Web Host restart it also opens the
    // conversation again, which a stop never does.
    if let Ok(seen) = links.driver.observe(&turn.turn_id).await
        && matches!(seen.phase, Phase::Complete | Phase::Stopped)
    {
        return PageStop::Confirmed;
    }
    match outcome {
        Ok(ChatPageStopState::ApprovalCancelled) => PageStop::Used(
            "the open tool approval was cancelled, but the turn's end is not confirmed",
        ),
        Ok(ChatPageStopState::Unconfirmed | ChatPageStopState::Replayed) => {
            PageStop::Used("the page did not confirm the stop")
        }
        Ok(refused) => PageStop::Failed(format!("the turn was not stopped: {refused:?}")),
        Err(error) => PageStop::Failed(format!("{error:#}")),
    }
}

fn wall_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn note_driver_loss(state: &Mutex<ChatgptShimState>, turn: &PendingTurn, at: i64) {
    if let Some(activity) = lock(state).goal_activity(&turn.turn_id) {
        activity.transport_lost_at = Some(at);
    }
}

fn note_send_unconfirmed(state: &Mutex<ChatgptShimState>, turn: &PendingTurn) {
    if let Some(activity) = lock(state).goal_activity(&turn.turn_id) {
        activity.delivery = Some(Delivery::Uncertain);
    }
}

fn note_identity_unconfirmed(state: &Mutex<ChatgptShimState>, turn: &PendingTurn) {
    if let Some(activity) = lock(state).goal_activity(&turn.turn_id) {
        activity.identity_unconfirmed = true;
    }
}

fn note_goal_health(
    state: &Mutex<ChatgptShimState>,
    turn: &PendingTurn,
    status: &ChatPageStatus,
    at: i64,
) {
    let local = turn.tools.as_ref().is_some_and(|tools| {
        tools.tool_hosts.len() == 1 && tools.tool_hosts[0].location == "local"
    });
    if let Some(activity) = lock(state).goal_activity(&turn.turn_id) {
        activity.tunnel = status
            .backend
            .tunnel
            .as_ref()
            .filter(|_| local)
            .and_then(|tunnel| tunnel.connection)
            .map(|connection| TunnelSignal {
                observed_at: at,
                connection,
            });
        activity.retry_at = activity.retry_at.max(status.retry_at);
    }
}

fn judge(
    state: &Mutex<ChatgptShimState>,
    turn: &PendingTurn,
    observation: &Observation,
    chat_url: &mut Option<String>,
    account_match: AccountMatch,
    observed_at: i64,
) -> Verdict {
    let page = observation.page_activity.as_ref();
    let wrong_url = chat_url
        .as_deref()
        .zip(observation.conversation_url.as_deref())
        .is_some_and(|(a, b)| a != b);
    if let Some(activity) = lock(state).goal_activity(&turn.turn_id) {
        activity.observed_at = observed_at;
        activity.progress_at = page.and_then(|p| p.progress_at);
        activity.phase = Some(observation.phase);
        activity.delivery = Some(observation.delivery);
        activity.retry_at = activity.retry_at.max(observation.retry_at);
        activity.approval = observation.approval.is_some();
        activity.account_match = account_match;
        activity.room_match = if wrong_url {
            Some(false)
        } else if matches!(observation.phase, Phase::Disconnected | Phase::Unreachable) {
            None
        } else {
            page.map(|p| p.room_match)
        };
        activity.marker_observed_at = page.and_then(|p| p.observed_at);
        match activity.room_match {
            Some(false) => activity.page_bound = false,
            Some(true)
                if account_match == AccountMatch::Match && activity.marker_is_fresh(wall_ms()) =>
            {
                activity.page_bound = true;
            }
            _ => (),
        }
        activity.draft = page.and_then(|p| p.draft);
        activity.transport_lost_at = None;
        activity.identity_unconfirmed = false;
    }
    if wrong_url && turn.turn_id.starts_with("goal-") {
        return Verdict::End(Ending::Failed(GOAL_CONVERSATION.into()));
    }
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
    if matches!(
        observation.delivery,
        Delivery::Observed | Delivery::Accepted
    ) && let Err(error) = lock(state).record_web_delivery(&turn.thread_id, &turn.turn_id)
    {
        return Verdict::End(Ending::Failed(format!(
            "web delivery receipt could not be saved: {error}"
        )));
    }
    if observation.delivery == Delivery::NotSent {
        // If clearing the flag fails, the conservative durable dispatch intent remains.
        let _ = lock(state).mark_send(&turn.thread_id, &turn.turn_id, false, None);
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

/// Gives the turn's items from the conversation record, or from the page's DOM answer.
/// `Err(None)`: Desktop does not answer now. Its result stays, so the caller observes again.
async fn answer(
    state: &Mutex<ChatgptShimState>,
    links: &TurnLinks,
    turn: &PendingTurn,
    chat_url: Option<&str>,
    failures: &mut u32,
) -> Result<Vec<Value>, Option<Ending>> {
    same_account(state, links, turn, true).await?;
    let page = match links.driver.read_result(&turn.turn_id).await {
        Ok(page) => page,
        Err(error) => {
            *failures += 1;
            return Err((*failures >= PAGE_ATTEMPTS).then(|| {
                Ending::Failed(format!("the answer could not be read: page: {error:#}"))
            }));
        }
    };
    if lock(state).stop_requested(&turn.turn_id) {
        return Err(Some(Ending::Interrupted("stopped by the user".into())));
    }
    let record_error = match (chat_url.and_then(conversation_id), page.marker.as_deref()) {
        (None, _) => "the conversation URL is unknown".to_string(),
        (_, None) => "the driver did not supply a durable message marker".to_string(),
        (Some(id), Some(marker)) => {
            let chats = links.chats.clone();
            same_account(state, links, turn, false).await?;
            let record_id = id.to_string();
            let read = tokio::task::spawn_blocking(move || chats.read_chat_record(&record_id));
            let result = tokio::select! {
                biased;
                _ = wait_for_stop(state, &turn.turn_id, links.poll) => {
                    return Err(Some(Ending::Interrupted("stopped by the user".into())));
                }
                result = read => result,
            };
            if let Err(ending) = same_account(state, links, turn, false).await {
                // Each new try reads the record from ChatGPT again, so the tries are limited here.
                *failures += 1;
                return Err(ending.or_else(|| {
                    (*failures >= PAGE_ATTEMPTS)
                        .then(|| Ending::Failed("web_execution_result_account_unverified".into()))
                }));
            }
            match result {
                Ok(Ok(record)) => match record_answer(&record, id, marker, turn.tools.as_ref()) {
                    Some((text, mut items)) => {
                        let mut requests =
                            tools::record_requests(&record, marker, turn.tools.as_ref());
                        tools::mark_remote(&mut requests, turn.tools.as_ref());
                        if let Some(directory) = observation_directory(turn) {
                            // The receipt has only the configured Tunnel's calls.
                            let mut tunnel: Vec<&mut Value> = requests
                                .iter_mut()
                                .filter(|(_, configured)| *configured)
                                .map(|(request, _)| request)
                                .collect();
                            observation::annotate(
                                &mut tunnel,
                                directory,
                                &turn.thread_id,
                                turn.started_ms,
                                &turn.turn_id,
                            );
                        }
                        items.extend(requests.into_iter().map(|(request, _)| request));
                        items.push(item(&text, None));
                        return Ok(items);
                    }
                    None => "the conversation record does not contain this completed user turn"
                        .to_string(),
                },
                Ok(Err(error)) => error.to_string(),
                Err(error) => format!("the record read did not finish: {error}"),
            }
        }
    };
    if page.text.trim().is_empty() {
        Err(Some(Ending::Failed(format!(
            "the answer could not be read: record: {record_error}; page: empty answer"
        ))))
    } else {
        Ok(vec![item(&page.text, Some(&record_error))])
    }
}

fn observation_directory(turn: &PendingTurn) -> Option<&std::path::Path> {
    turn.tools.as_ref()?.observation_directory.as_deref()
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

/// Only accept a complete record of the exact marked user turn on the expected branch. Gives the answer
/// text and the turn's `reasoning` items in record order.
fn record_answer(
    record: &ChatRecord,
    conversation: &str,
    marker: &str,
    source: Option<&ChatgptToolSource>,
) -> Option<(String, Vec<Value>)> {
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
    if user.hidden || !tools::opens_with_marker(&user.text, marker, source) {
        return None;
    }
    let turn = &record.messages[start + 1..];
    let text = turn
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
        .map(|message| message.text.clone())?;
    Some((
        text,
        turn.iter()
            .filter_map(|message| reasoning(message, marker))
            .collect(),
    ))
}

/// Only explicitly user-visible recap messages are eligible. Raw thoughts and hidden or
/// non-public messages are excluded, even if their contents look like a recap.
/// A deterministic item ID makes the same record replay an upsert after a restart.
fn reasoning(message: &ChatRecordMessage, marker: &str) -> Option<Value> {
    if message.role != "assistant"
        || message.hidden
        || message.kind != ChatContentKind::ReasoningRecap
        || message.recipient.as_deref() != Some("all")
        || message.end_turn != Some(false)
        || message.id.trim().is_empty()
        || message.text.trim().is_empty()
    {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(marker.as_bytes());
    hasher.update([0]);
    hasher.update(message.id.as_bytes());
    let id = format!("chatgpt-recap-{:x}", hasher.finalize());
    Some(wire::reasoning(&id, &[message.text.trim().to_string()]))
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
/// The page model opens no picker, so the driver gets no choice.
fn picker_choice(turn: &PendingTurn) -> Option<&super::model::ChatgptDriverInput> {
    turn.driver_input
        .as_ref()
        .filter(|input| input.model != super::model::PAGE_ROW)
}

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
    use crate::application::port::outbound::chats_port::ChatThought;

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

    fn answer_text(record: &ChatRecord, conversation: &str, marker: &str) -> Option<String> {
        record_answer(record, conversation, marker, None).map(|(text, _)| text)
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
            answer_text(&record, "c", MARKER).as_deref(),
            Some("final answer")
        );
        assert_eq!(answer_text(&record, "other", MARKER), None);
        let mut stale = record.clone();
        stale.messages = vec![message("user", "old"), message("assistant", "old answer")];
        assert_eq!(answer_text(&stale, "c", MARKER), None);
        let mut later = record.clone();
        later.messages.extend([
            message("user", "external turn"),
            message("assistant", "external answer"),
        ]);
        assert_eq!(answer_text(&later, "c", MARKER), None);
        let mut truncated = record.clone();
        truncated.truncated = true;
        assert_eq!(answer_text(&truncated, "c", MARKER), None);
        let unanswered = ChatRecord {
            messages: vec![message("assistant", "old"), message("user", "new")],
            ..record
        };
        assert_eq!(answer_text(&unanswered, "c", MARKER), None);
    }

    fn thoughts(id: &str, thoughts: &[(&str, &str)]) -> ChatRecordMessage {
        ChatRecordMessage {
            kind: ChatContentKind::Thoughts,
            text: String::new(),
            thoughts: thoughts
                .iter()
                .map(|(summary, content)| ChatThought {
                    summary: summary.to_string(),
                    content: content.to_string(),
                })
                .collect(),
            end_turn: Some(false),
            ..message("assistant", id)
        }
    }

    fn recap(text: &str) -> ChatRecordMessage {
        ChatRecordMessage {
            kind: ChatContentKind::ReasoningRecap,
            recipient: Some("all".into()),
            end_turn: Some(false),
            ..message("assistant", text)
        }
    }

    /// The marked turn of `cloud_chats/tests/fixtures/thinking_turn.json` (B0b), parsed.
    #[test]
    fn only_visible_recaps_of_the_marked_turn_become_stable_reasoning_items() {
        const MARKER: &str = "[akra-chat:00000000-0000-4000-8000-000000000001]";
        let mut future = message("assistant", "kept");
        future.kind = ChatContentKind::Unknown;
        let mut tool_recap = recap("not reasoning");
        tool_recap.role = "tool".into();
        let mut hidden_recap = recap("hidden");
        hidden_recap.hidden = true;
        let mut private_recap = recap("private");
        private_recap.recipient = Some("internal".into());
        let mut unknown_recap = recap("unknown recipient");
        unknown_recap.recipient = None;
        let mut no_id = recap("missing identity");
        no_id.id.clear();
        let record = ChatRecord {
            id: "c".into(),
            title: "t".into(),
            messages: vec![
                message("user", "old"),
                thoughts("old-thoughts", &[("Old", "earlier turn")]),
                message("user", &format!("{MARKER}\n\nExplain the picture.")),
                thoughts(
                    "msg-thoughts",
                    &[
                        ("Reading the image", "The image shows a square."),
                        ("Planning", "Describe the shape."),
                        ("", "No title."),
                        ("No body", " "),
                        ("", ""),
                    ],
                ),
                thoughts("empty", &[]),
                recap("Thought for 4 seconds"),
                recap("  "),
                tool_recap,
                hidden_recap,
                private_recap,
                unknown_recap,
                no_id,
                future,
                message("assistant", "It is a square."),
            ],
            truncated: false,
        };
        let (text, items) = record_answer(&record, "c", MARKER, None).unwrap();
        assert_eq!(text, "It is a square.");
        let summaries: Vec<&Value> = items.iter().map(|item| &item["summary"]).collect();
        assert_eq!(summaries, [&json!(["Thought for 4 seconds"])]);
        assert_eq!(items[0]["type"], "reasoning");
        assert_eq!(items[0]["content"], json!([]));
        let (_, replayed) = record_answer(&record, "c", MARKER, None).unwrap();
        assert_eq!(items, replayed);
        let other = reasoning(
            &recap("Thought for 4 seconds"),
            "[akra-chat:00000000-0000-4000-8000-000000000002]",
        )
        .unwrap();
        assert_ne!(items[0]["id"], other["id"]);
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
