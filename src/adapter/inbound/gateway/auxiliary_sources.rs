//! Bounded, connection-local evidence for auxiliary inference. Current text is
//! authenticated by digests. Only opt-in fresh root conversations retain a
//! bounded list of previously accepted plain user messages in memory. No
//! history fetch, assistant/tool history, or extra upstream calls.
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::storage_context::VerifiedConversation;
use crate::application::port::inbound::conversation_auxiliary_port::{
    AuxiliaryKind, AuxiliaryRequest, AuxiliaryTaskEvidence, valid_prior_users,
};

const MAX_SOURCES: usize = 128;
type TextDigest = [u8; 32];

struct SourceRevision {
    thread: String,
    turn: String,
    generation: u64,
    user: TextDigest,
    assistant: TextDigest,
}

impl SourceRevision {
    fn from_request(request: &AuxiliaryRequest, generation: u64) -> Option<Self> {
        Some(Self {
            thread: request.thread_id.clone(),
            turn: request.turn_id.clone(),
            generation,
            user: digest(&request.user, 4096)?,
            assistant: digest(request.assistant.as_deref()?, 8192)?,
        })
    }
}

pub(super) struct AuxiliaryContextCheck {
    token: String,
    source: SourceRevision,
    epoch: u64,
    expires_at: Instant,
    pub(super) workspace: String,
    pub(super) evidence: AuxiliaryTaskEvidence,
}

impl AuxiliaryContextCheck {
    pub(super) fn thread_id(&self) -> &str {
        &self.source.thread
    }

    pub(super) fn matches_scope(&self, scope: &VerifiedConversation) -> bool {
        scope.thread_id == self.source.thread
            && scope.epoch == self.epoch
            && scope.cwd.as_deref() == Some(self.workspace.as_str())
    }
}

fn digest(text: &str, limit: usize) -> Option<TextDigest> {
    (!text.trim().is_empty() && text.len() <= limit).then(|| Sha256::digest(text.as_bytes()).into())
}

fn plain_text(value: &Value) -> Option<&str> {
    let [item] = value.as_array()?.as_slice() else {
        return None;
    };
    if item["type"] != "text"
        || item
            .get("text_elements")
            .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
    {
        return None;
    }
    let text = item["text"].as_str()?;
    if text.trim_start().starts_with(['{', '[']) {
        return None;
    }
    digest(text, 4096).map(|_| text)
}

fn plain_input(value: &Value) -> Option<TextDigest> {
    digest(plain_text(value)?, 4096)
}

fn has_extra_context(params: &Value) -> bool {
    [
        "additionalContext",
        "toolOutput",
        "parentTurnId",
        "rootTurnId",
    ]
    .iter()
    .any(|key| {
        params
            .get(*key)
            .is_some_and(|v| !v.is_null() && !v.as_object().is_some_and(serde_json::Map::is_empty))
    })
}

const MAX_ITEMS_PER_TURN: usize = 256;

fn bounded_id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 160)
}

enum Pending {
    NewThread,
    Turn {
        thread: String,
        user: TextDigest,
        early: Option<Box<ObservedTurn>>,
        ambiguous: bool,
        prior_user_text: Option<String>,
    },
}

enum ItemEvidence {
    User(Option<TextDigest>),
    Final(Option<TextDigest>),
    Other,
}

struct ObservedTurn {
    id: String,
    generation: u64,
    user: TextDigest,
    // Same first-seen item order as Desktop mergeItems. No raw text is retained.
    items: Vec<(String, ItemEvidence)>,
    seen_turn: bool,
    completed: bool,
    next_used: bool,
    // #3391: one explicit title regeneration per completed turn.
    title_regenerated: bool,
    eligible: bool,
    // Only a safe, directly submitted user text for a fresh tracked root.
    prior_user_text: Option<String>,
}

impl ObservedTurn {
    fn new(id: &str, user: TextDigest) -> Self {
        Self {
            id: id.to_owned(),
            generation: 0,
            user,
            items: Vec::new(),
            seen_turn: false,
            completed: false,
            next_used: false,
            title_regenerated: false,
            eligible: true,
            prior_user_text: None,
        }
    }

    fn observe_item(&mut self, item: &Value) {
        let Some(id) = bounded_id(&item["id"]) else {
            self.eligible = false;
            return;
        };
        let evidence = match item["type"].as_str() {
            Some("userMessage") => ItemEvidence::User(plain_input(&item["content"])),
            Some("agentMessage") if item["phase"] == "final_answer" => ItemEvidence::Final(
                item["text"]
                    .as_str()
                    .filter(|_| {
                        item["questions"].is_null()
                            || item["questions"].as_array().is_some_and(Vec::is_empty)
                    })
                    .and_then(|text| digest(text, 8192)),
            ),
            _ => ItemEvidence::Other,
        };
        if let Some((_, current)) = self.items.iter_mut().find(|(existing, _)| existing == id) {
            *current = evidence;
        } else if self.items.len() < MAX_ITEMS_PER_TURN {
            self.items.push((id.to_owned(), evidence));
        } else {
            self.eligible = false;
        }
    }

    fn observe_notification(&mut self, method: &str, params: &Value, before_ack: bool) {
        match method {
            "turn/started" | "turn/completed" => {
                let turn = &params["turn"];
                self.seen_turn = true;
                self.completed = method == "turn/completed" && turn["status"] == "completed";
                if method == "turn/completed" && (before_ack || !self.completed) {
                    // Desktop does not offer predictions for pre-ack completions.
                    self.next_used = true;
                }
                if let Some(items) = turn["items"].as_array() {
                    for item in items {
                        self.observe_item(item);
                    }
                }
            }
            "item/started" | "item/completed" if self.seen_turn => {
                self.observe_item(&params["item"])
            }
            "item/agentMessage/delta" if self.seen_turn => {
                if let Some((_, ItemEvidence::Final(hash))) = self
                    .items
                    .iter_mut()
                    .find(|(id, _)| params["itemId"].as_str() == Some(id.as_str()))
                {
                    // Cannot hash an appended delta without retaining the raw text.
                    // Require a later authoritative item replacement.
                    *hash = None;
                }
            }
            _ => {}
        }
    }

    fn user_matches(&self, require_observed: bool) -> bool {
        let mut users = self.items.iter().filter_map(|(_, item)| match item {
            ItemEvidence::User(hash) => Some(*hash),
            _ => None,
        });
        match users.next() {
            Some(hash) => hash == Some(self.user) && users.next().is_none(),
            None => !require_observed,
        }
    }

    fn final_digest(&self) -> Option<TextDigest> {
        // A newer final with invalid evidence blocks fallback to an older final.
        self.items
            .iter()
            .rev()
            .find_map(|(_, item)| match item {
                ItemEvidence::Final(hash) => Some(*hash),
                _ => None,
            })
            .flatten()
    }
}

fn notification_turn_id<'a>(method: &str, params: &'a Value) -> Option<&'a str> {
    match method {
        "turn/started" | "turn/completed" => bounded_id(&params["turn"]["id"]),
        "item/started" | "item/completed" | "item/agentMessage/delta" => {
            bounded_id(&params["turnId"])
        }
        _ => None,
    }
}

#[derive(Default)]
struct ContextHistory {
    prior_users: Vec<String>,
    started: bool,
    blocked: bool,
}

impl ContextHistory {
    fn block(&mut self) {
        self.blocked = true;
        self.prior_users.clear();
    }

    fn next_turn(&mut self, previous: Option<&ObservedTurn>) {
        if self.blocked {
            return;
        }
        if self.started {
            let Some(text) = previous
                .filter(|turn| {
                    turn.eligible
                        && turn.completed
                        && turn.user_matches(true)
                        && turn.final_digest().is_some()
                })
                .and_then(|turn| turn.prior_user_text.as_ref())
            else {
                self.block();
                return;
            };
            self.prior_users.push(text.clone());
            if !valid_prior_users(&self.prior_users) {
                self.block();
            }
        }
        self.started = true;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SourceInvalidation {
    Thread(String),
    All,
}

impl SourceInvalidation {
    pub(super) fn notification(self) -> String {
        let params = match self {
            Self::Thread(thread_id) => serde_json::json!({"threadId": thread_id}),
            Self::All => serde_json::json!({"all": true}),
        };
        serde_json::json!({"jsonrpc":"2.0","method":"akra/auxiliary/sourceInvalidated","params":params}).to_string()
    }
}

#[derive(Default)]
struct Sources {
    fresh: HashSet<String>,
    pending: HashMap<String, Pending>,
    turns: HashMap<String, ObservedTurn>,
    histories: HashMap<String, ContextHistory>,
    history_enabled: bool,
    // Once bounded tracking is lost, no later turn on this connection may
    // masquerade as an untracked/resumed thread. Reconnect to start a new scope.
    history_lost: bool,
    next_generation: u64,
    invalidation: Option<SourceInvalidation>,
    context_check: Option<AuxiliaryContextCheck>,
}

impl Sources {
    fn matches(&self, source: &SourceRevision) -> bool {
        let Some(turn) = self.turns.get(&source.thread) else {
            return false;
        };
        !self.history_lost
            && turn.generation == source.generation
            && turn.eligible
            && turn.completed
            && turn.id == source.turn
            && turn.user_matches(true)
            && turn.user == source.user
            && turn.final_digest() == Some(source.assistant)
            && !self
                .histories
                .get(&source.thread)
                .is_some_and(|history| history.blocked)
    }

    fn forget_turn(&mut self, thread: &str) {
        self.turns.remove(thread);
        self.pending.retain(
            |_, request| !matches!(request, Pending::Turn { thread: id, .. } if id == thread),
        );
    }
    fn invalidate(&mut self, thread: &str) {
        if self
            .context_check
            .as_ref()
            .is_some_and(|check| check.thread_id() == thread)
        {
            self.context_check = None;
        }
        self.invalidation = Some(match self.invalidation.take() {
            None => SourceInvalidation::Thread(thread.to_owned()),
            Some(SourceInvalidation::Thread(previous)) if previous == thread => {
                SourceInvalidation::Thread(previous)
            }
            Some(_) => SourceInvalidation::All,
        });
    }

    fn lose_history(&mut self) {
        self.history_lost |= self.history_enabled;
        self.histories.clear();
        self.fresh.clear();
        self.turns.clear();
        self.pending.clear();
        self.context_check = None;
        self.invalidation = Some(SourceInvalidation::All);
    }

    fn forget_thread(&mut self, thread: &str) {
        self.forget_turn(thread);
        self.fresh.remove(thread);
        // Preserve a bounded tombstone; never turn a tracked root into an
        // untracked latest-only conversation within the same connection.
        self.block_history(thread);
        self.invalidate(thread);
    }

    fn block_history(&mut self, thread: &str) {
        if let Some(history) = self.histories.get_mut(thread) {
            history.block();
            if let Some(turn) = self.turns.get_mut(thread) {
                turn.prior_user_text = None;
            }
            for pending in self.pending.values_mut() {
                if let Pending::Turn {
                    thread: id,
                    prior_user_text,
                    ..
                } = pending
                    && id == thread
                {
                    *prior_user_text = None;
                }
            }
            self.invalidate(thread);
        }
    }

    fn client(&mut self, message: &Value) {
        let thread = bounded_id(&message["params"]["threadId"]);
        match message["method"].as_str() {
            Some("turn/steer" | "turn/interrupt") => {
                if let Some(thread) = thread {
                    self.forget_turn(thread);
                    self.block_history(thread);
                    self.invalidate(thread);
                }
                return;
            }
            Some("thread/name/set") => {
                // A display-name change neither rewrites nor drops user context.
                if let Some(thread) = thread {
                    self.fresh.remove(thread);
                }
                return;
            }
            Some(
                "thread/unsubscribe"
                | "thread/archive"
                | "thread/compact/start"
                | "thread/rollback"
                | "thread/resume"
                | "thread/fork"
                | "thread/settings/update"
                | "thread/goal/set"
                | "thread/goal/clear"
                | "thread/project/update"
                | "thread/attach"
                | "thread/detach",
            ) => {
                if let Some(thread) = thread {
                    self.forget_thread(thread);
                }
                return;
            }
            _ => {}
        }
        let Some(id) = message
            .get("id")
            .filter(|id| id.is_number() || id.is_string())
        else {
            return;
        };
        let id = id.to_string();
        if id.len() > 256 {
            return;
        }
        // Ambiguous reused request IDs must not confer eligibility.
        if self.pending.remove(&id).is_some() {
            // Neither request can now be matched to a response safely.
            self.lose_history();
            return;
        }
        let pending = match message["method"].as_str() {
            Some("thread/start") => Pending::NewThread,
            Some("turn/start") => {
                let Some(thread) = thread else { return };
                if let Some(history) = self.histories.get_mut(thread) {
                    history.next_turn(self.turns.get(thread));
                }
                if self
                    .histories
                    .get(thread)
                    .is_some_and(|history| history.blocked)
                {
                    self.block_history(thread);
                }
                self.forget_turn(thread);
                let params = &message["params"];
                let Some(user) = plain_input(&params["input"]) else {
                    self.block_history(thread);
                    return;
                };
                let prior_user_text = if self
                    .histories
                    .get(thread)
                    .is_some_and(|history| !history.blocked)
                {
                    plain_text(&params["input"])
                        .filter(|text| {
                            !has_extra_context(params) && valid_prior_users(&[text.to_string()])
                        })
                        .map(str::to_owned)
                } else {
                    None
                };
                if prior_user_text.is_none() {
                    self.block_history(thread);
                }
                Pending::Turn {
                    thread: thread.to_owned(),
                    user,
                    early: None,
                    ambiguous: false,
                    prior_user_text,
                }
            }
            _ => return,
        };
        if self.pending.len() < MAX_SOURCES {
            self.pending.insert(id, pending);
        } else {
            self.lose_history();
        }
    }

    fn upstream(&mut self, message: &Value) {
        let method = message["method"].as_str();
        if method.is_none() {
            let Some(id) = message.get("id") else { return };
            let Some(pending) = self.pending.remove(&id.to_string()) else {
                return;
            };
            if message.get("error").is_some() {
                if let Pending::Turn { thread, .. } = pending {
                    self.block_history(&thread);
                }
                return;
            }
            match pending {
                Pending::NewThread => {
                    let thread = &message["result"]["thread"];
                    if thread["name"]
                        .as_str()
                        .is_none_or(|name| name.trim().is_empty())
                        && thread["preview"].as_str() == Some("")
                        && thread["ephemeral"] != true
                        && thread["parentThreadId"].is_null()
                        && let Some(id) = bounded_id(&thread["id"])
                    {
                        if self.fresh.len() >= MAX_SOURCES && !self.fresh.contains(id) {
                            self.lose_history();
                            return;
                        }
                        self.fresh.insert(id.to_owned());
                        if self.history_enabled
                            && !self.history_lost
                            && thread["forkedFromId"].is_null()
                            && thread["attachedToThreadId"].is_null()
                            && thread["turns"].as_array().is_none_or(Vec::is_empty)
                        {
                            if self.histories.contains_key(id)
                                || self.histories.len() >= MAX_SOURCES
                            {
                                self.lose_history();
                                return;
                            }
                            self.histories
                                .insert(id.to_owned(), ContextHistory::default());
                        }
                    }
                }
                Pending::Turn {
                    thread,
                    user,
                    early,
                    ambiguous,
                    prior_user_text,
                } => {
                    if !ambiguous
                        && self.turns.len() < MAX_SOURCES
                        && let Some(id) = bounded_id(&message["result"]["turn"]["id"])
                    {
                        // A response alone is not the Desktop's transcript. Match early
                        // notification evidence to the accepted ID; never authorize a
                        // prediction solely from items in the acknowledgement.
                        let mut turn = match early {
                            Some(early) if early.id == id => *early,
                            Some(_) => {
                                self.block_history(&thread);
                                return;
                            }
                            None => ObservedTurn::new(id, user),
                        };
                        let Some(generation) = self.next_generation.checked_add(1) else {
                            self.lose_history();
                            return;
                        };
                        self.next_generation = generation;
                        turn.generation = generation;
                        turn.prior_user_text = prior_user_text;
                        self.turns.insert(thread, turn);
                        return;
                    }
                    self.block_history(&thread);
                }
            }
            return;
        }
        let params = &message["params"];
        let Some(thread) = bounded_id(&params["threadId"]) else {
            return;
        };
        if matches!(
            method,
            Some(
                "thread/closed"
                    | "thread/archived"
                    | "thread/deleted"
                    | "thread/reverted"
                    | "thread/compacted"
                    | "thread/unarchived"
                    | "thread/settings/updated"
                    | "thread/goal/updated"
                    | "thread/goal/cleared"
                    | "thread/project/updated"
                    | "thread/attached"
                    | "thread/detached"
            )
        ) {
            self.forget_thread(thread);
            return;
        }
        if method == Some("thread/name/updated") {
            self.fresh.remove(thread);
            return;
        }
        let Some(method) = method else { return };
        let Some(turn_id) = notification_turn_id(method, params) else {
            return;
        };
        if let Some(turn) = self.turns.get_mut(thread) {
            if turn.id == turn_id {
                turn.observe_notification(method, params, false);
            } else {
                if method == "turn/started" {
                    turn.eligible = false;
                }
                // A late mutation of a previous turn or an unowned turn
                // invalidates the extended context rather than guessing.
                self.block_history(thread);
            }
            return;
        }
        // Preserve only bounded evidence for the single outstanding start on
        // this thread; don't authorize until the actual upstream ack matches.
        for pending in self.pending.values_mut() {
            if let Pending::Turn {
                thread: source,
                user,
                early,
                ambiguous,
                ..
            } = pending
            {
                if source != thread {
                    continue;
                }
                if *ambiguous {
                    break;
                }
                let observed =
                    early.get_or_insert_with(|| Box::new(ObservedTurn::new(turn_id, *user)));
                if observed.id != turn_id {
                    *ambiguous = true;
                    // The acknowledgement branch will keep the history blocked.
                } else {
                    observed.observe_notification(method, params, true);
                }
                return;
            }
        }
        // This tracked root changed without an observed client turn/start.
        self.block_history(thread);
    }

    fn authorize(&mut self, request: &AuxiliaryRequest) -> bool {
        let history_ok = !self.history_lost
            && !self
                .histories
                .get(&request.thread_id)
                .is_some_and(|history| history.blocked);
        let Some(turn) = self.turns.get_mut(&request.thread_id) else {
            return false;
        };
        if !turn.eligible
            || turn.id != request.turn_id
            || digest(&request.user, 4096) != Some(turn.user)
        {
            return false;
        }
        // A completed turn this connection observed, with the same user text and final answer.
        let completed_source = |turn: &ObservedTurn| {
            history_ok
                && turn.completed
                && turn.user_matches(true)
                && turn.final_digest().is_some_and(|hash| {
                    request
                        .assistant
                        .as_deref()
                        .and_then(|text| digest(text, 8192))
                        == Some(hash)
                })
        };
        match (request.kind, request.assistant.is_some()) {
            (AuxiliaryKind::Title, false) => {
                turn.user_matches(false) && self.fresh.remove(&request.thread_id)
            }
            // #3391: a person asked to regenerate the title from the latest completed turn.
            (AuxiliaryKind::Title, true) => {
                if turn.title_regenerated || !completed_source(turn) {
                    return false;
                }
                turn.title_regenerated = true;
                true
            }
            (AuxiliaryKind::NextPrompt, _) => {
                if turn.next_used || !completed_source(turn) {
                    return false;
                }
                turn.next_used = true;
                true
            }
        }
    }
}

#[derive(Default)]
pub(super) struct AuxiliarySources(Mutex<Sources>);

impl AuxiliarySources {
    pub(super) fn with_history(enabled: bool) -> Self {
        Self(Mutex::new(Sources {
            history_enabled: enabled,
            ..Sources::default()
        }))
    }

    fn observe(&self, text: &str, client: bool) -> Option<SourceInvalidation> {
        let Ok(mut sources) = self.0.lock() else {
            return Some(SourceInvalidation::All);
        };
        // The retained texts have their own limits. A large valid frame is normal traffic.
        if let Ok(message) = serde_json::from_str::<Value>(text) {
            if client {
                sources.client(&message);
            } else {
                sources.upstream(&message);
            }
        } else {
            sources.lose_history();
        }
        sources.invalidation.take()
    }

    pub(super) fn client_message(&self, text: &str) -> Option<SourceInvalidation> {
        self.observe(text, true)
    }
    pub(super) fn upstream_message(&self, text: &str) -> Option<SourceInvalidation> {
        self.observe(text, false)
    }
    pub(super) fn authorize_generation(
        &self,
        request: &AuxiliaryRequest,
    ) -> Option<(Vec<String>, u64)> {
        let mut sources = self.0.lock().ok()?;
        if !sources.authorize(request) {
            return None;
        }
        let generation = sources.turns.get(&request.thread_id)?.generation;
        Some((
            if request.kind == AuxiliaryKind::NextPrompt || request.assistant.is_some() {
                sources
                    .histories
                    .get(&request.thread_id)
                    .map(|history| history.prior_users.clone())
                    .unwrap_or_default()
            } else {
                Vec::new()
            },
            generation,
        ))
    }

    #[cfg(test)]
    fn authorize_context(&self, request: &AuxiliaryRequest) -> Option<Vec<String>> {
        self.authorize_generation(request).map(|(prior, _)| prior)
    }

    /// #3402: a person's regeneration that met a busy slot did not run; let it be asked again.
    pub(super) fn release_title_regeneration(&self, request: &AuxiliaryRequest) {
        let Ok(mut sources) = self.0.lock() else {
            return;
        };
        if let Some(turn) = sources.turns.get_mut(&request.thread_id)
            && turn.id == request.turn_id
        {
            turn.title_regenerated = false;
        }
    }

    pub(super) fn still_current(&self, request: &AuxiliaryRequest, generation: u64) -> bool {
        SourceRevision::from_request(request, generation).is_some_and(|revision| {
            self.0
                .lock()
                .is_ok_and(|sources| sources.matches(&revision))
        })
    }

    pub(super) fn remember_context_check(
        &self,
        request: &AuxiliaryRequest,
        generation: u64,
        scope: VerifiedConversation,
        evidence: AuxiliaryTaskEvidence,
    ) -> Option<String> {
        let source = SourceRevision::from_request(request, generation)?;
        let mut sources = self.0.lock().ok()?;
        if !sources.matches(&source) || scope.thread_id != source.thread {
            return None;
        }
        let token = format!("{:032x}", rand::random::<u128>());
        sources.context_check = Some(AuxiliaryContextCheck {
            token: token.clone(),
            source,
            epoch: scope.epoch,
            expires_at: Instant::now() + Duration::from_secs(60),
            workspace: scope.cwd?,
            evidence,
        });
        Some(token)
    }

    pub(super) fn take_context_check(&self, token: &str) -> Option<AuxiliaryContextCheck> {
        let mut sources = self.0.lock().ok()?;
        if sources.context_check.as_ref()?.token != token {
            return None;
        }
        let check = sources.context_check.take()?;
        (Instant::now() < check.expires_at && sources.matches(&check.source)).then_some(check)
    }

    pub(super) fn context_check_current(&self, check: &AuxiliaryContextCheck) -> bool {
        Instant::now() < check.expires_at
            && self
                .0
                .lock()
                .is_ok_and(|sources| sources.matches(&check.source))
    }

    #[cfg(test)]
    fn authorize(&self, request: &AuxiliaryRequest) -> bool {
        self.authorize_context(request).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(kind: AuxiliaryKind, user: &str, assistant: Option<&str>) -> AuxiliaryRequest {
        AuxiliaryRequest {
            kind,
            thread_id: "t".into(),
            turn_id: "u".into(),
            user: user.into(),
            assistant: assistant.map(str::to_owned),
            check_task_evidence: false,
        }
    }

    fn fresh() -> AuxiliarySources {
        let sources = AuxiliarySources::default();
        let _ = sources
            .client_message(&json!({"id":1,"method":"thread/start","params":{}}).to_string());
        let _ = sources.upstream_message(&json!({"id":1,"result":{"thread":{"id":"t","name":null,"preview":"","ephemeral":false,"parentThreadId":null}}}).to_string());
        let _ = sources.client_message(&json!({"id":2,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}).to_string());
        let _ = sources.upstream_message(&json!({"id":2,"result":{"turn":{"id":"u"}}}).to_string());
        let _ = sources.upstream_message(&json!({"method":"turn/started","params":{"threadId":"t","turn":{"id":"u","status":"inProgress","items":[]}}}).to_string());
        sources
    }

    #[test]
    fn accepted_plain_text_only_and_one_title_per_connection() {
        let sources = fresh();
        assert!(!sources.authorize(&request(AuxiliaryKind::Title, "other text", None)));
        assert!(!AuxiliarySources::default().authorize(&request(
            AuxiliaryKind::Title,
            "fix Kafka",
            None
        )));
        assert!(sources.authorize(&request(AuxiliaryKind::Title, "fix Kafka", None)));
        assert!(!sources.authorize(&request(AuxiliaryKind::Title, "fix Kafka", None)));
    }

    #[test]
    fn successful_final_must_match_and_cannot_be_replayed() {
        let sources = fresh();
        let next = request(AuxiliaryKind::NextPrompt, "fix Kafka", Some("done"));
        assert!(!sources.authorize(&next));
        let _ = sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"user","type":"userMessage","content":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}}).to_string());
        let _ = sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"a","type":"agentMessage","phase":"final_answer","text":"done"}}}).to_string());
        let _ = sources.upstream_message(&json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":[]}}}).to_string());
        assert!(!sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("invented")
        )));
        assert!(sources.authorize(&next));
        assert!(!sources.authorize(&next));
    }

    // #3391: an explicit regeneration needs the same completed source as a next prompt,
    // once per completed turn, and does not consume the next-prompt use.
    #[test]
    fn title_regeneration_needs_the_completed_final_once_per_turn() {
        let sources = fresh();
        let regenerate = request(AuxiliaryKind::Title, "fix Kafka", Some("done"));
        assert!(!sources.authorize(&regenerate), "not completed yet");
        let _ = sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"user","type":"userMessage","content":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}}).to_string());
        let _ = sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"a","type":"agentMessage","phase":"final_answer","text":"done"}}}).to_string());
        let _ = sources.upstream_message(&json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":[]}}}).to_string());
        assert!(!sources.authorize(&request(
            AuxiliaryKind::Title,
            "fix Kafka",
            Some("invented")
        )));
        assert!(sources.authorize(&regenerate));
        assert!(!sources.authorize(&regenerate), "once per completed turn");
        assert!(sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("done")
        )));
    }

    #[test]
    fn next_prompt_requires_observed_user_and_current_final_item() {
        let sources = fresh();
        let next = request(AuxiliaryKind::NextPrompt, "fix Kafka", Some("done"));
        let _ = sources.upstream_message(&json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":[{"id":"a","type":"agentMessage","phase":"final_answer","text":"done"}]}}}).to_string());
        assert!(
            !sources.authorize(&next),
            "an accepted turn without an observed user item is insufficient"
        );
        let _ = sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"user","type":"userMessage","content":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}}).to_string());
        let _ = sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"a","type":"agentMessage","phase":"commentary","text":"done"}}}).to_string());
        assert!(
            !sources.authorize(&next),
            "same-item phase replacement invalidates the old final digest"
        );
        let _ = sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"a","type":"agentMessage","phase":"final_answer","text":"updated"}}}).to_string());
        assert!(!sources.authorize(&next));
        assert!(sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("updated")
        )));
    }

    fn notification(sources: &AuxiliarySources, method: &str, item: Value) {
        let _ = sources.upstream_message(
            &json!({"method":method,"params":{"threadId":"t","turnId":"u","item":item}})
                .to_string(),
        );
    }

    fn user_item(id: &str) -> Value {
        json!({"id":id,"type":"userMessage","content":[{"type":"text","text":"fix Kafka","text_elements":[]}]})
    }

    fn answer(id: &str, phase: &str, text: &str) -> Value {
        json!({"id":id,"type":"agentMessage","phase":phase,"text":text})
    }

    fn complete(sources: &AuxiliarySources, items: Vec<Value>) {
        let _ = sources.upstream_message(&json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":items}}}).to_string());
    }

    #[test]
    fn evidence_check_is_connection_bound_single_use_and_tracks_the_final() {
        let sources = fresh();
        complete(
            &sources,
            vec![user_item("user"), answer("a", "final_answer", "done")],
        );
        let next = request(AuxiliaryKind::NextPrompt, "fix Kafka", Some("done"));
        let (_, generation) = sources.authorize_generation(&next).unwrap();
        let scope = VerifiedConversation {
            thread_id: "t".into(),
            cwd: Some("workspace".into()),
            epoch: 1,
            current_epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        let evidence = AuxiliaryTaskEvidence {
            planning_revision: 1,
            evidence_revision: 2,
            host_passed: 1,
            host_failed: 0,
        };
        let token = sources
            .remember_context_check(&next, generation, scope.clone(), evidence)
            .unwrap();
        assert!(fresh().take_context_check(&token).is_none());
        assert!(sources.take_context_check("wrong").is_none());
        let check = sources.take_context_check(&token).unwrap();
        assert!(sources.take_context_check(&token).is_none());
        assert!(check.matches_scope(&scope));
        assert!(!check.matches_scope(&VerifiedConversation { epoch: 2, ..scope }));
        assert!(sources.context_check_current(&check));
        notification(
            &sources,
            "item/completed",
            answer("a", "final_answer", "changed"),
        );
        assert!(!sources.context_check_current(&check));
    }

    #[test]
    fn late_old_item_cannot_replace_newer_final_or_change_order() {
        let sources = fresh();
        notification(&sources, "item/started", user_item("user"));
        notification(&sources, "item/started", answer("a", "final_answer", ""));
        notification(
            &sources,
            "item/completed",
            answer("a", "final_answer", "old"),
        );
        notification(
            &sources,
            "item/completed",
            answer("b", "final_answer", "latest"),
        );
        complete(&sources, vec![]);
        notification(
            &sources,
            "item/completed",
            answer("a", "final_answer", "old changed"),
        );
        assert!(!sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("old changed")
        )));
        assert!(sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("latest")
        )));
    }

    #[test]
    fn phase_change_and_second_user_started_follow_transcript_order() {
        let sources = fresh();
        complete(
            &sources,
            vec![
                user_item("user"),
                answer("a", "final_answer", "old"),
                answer("b", "final_answer", "latest"),
            ],
        );
        notification(
            &sources,
            "item/started",
            answer("b", "commentary", "latest"),
        );
        assert!(!sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("latest")
        )));
        notification(&sources, "item/started", user_item("another"));
        assert!(!sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("old")
        )));
        // Even if the terminal snapshot is partial, the second user remains.
        complete(&sources, vec![answer("a", "final_answer", "old")]);
        assert!(!sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("old")
        )));
    }

    #[test]
    fn matching_pre_ack_notifications_survive_but_pre_ack_completion_does_not_offer() {
        for terminal_before_ack in [false, true] {
            let sources = AuxiliarySources::default();
            let _ = sources.client_message(&json!({"id":2,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}).to_string());
            let _ = sources.upstream_message(&json!({"method":"turn/started","params":{"threadId":"t","turn":{"id":"u","status":"inProgress","items":[]}}}).to_string());
            notification(&sources, "item/completed", user_item("user"));
            notification(
                &sources,
                "item/completed",
                answer("a", "final_answer", "done"),
            );
            if terminal_before_ack {
                complete(&sources, vec![]);
            }
            assert!(!sources.authorize(&request(
                AuxiliaryKind::NextPrompt,
                "fix Kafka",
                Some("done")
            )));
            let _ =
                sources.upstream_message(&json!({"id":2,"result":{"turn":{"id":"u"}}}).to_string());
            complete(&sources, vec![]);
            assert_eq!(
                sources.authorize(&request(
                    AuxiliaryKind::NextPrompt,
                    "fix Kafka",
                    Some("done")
                )),
                !terminal_before_ack
            );
        }
    }

    #[test]
    fn ack_only_items_are_not_transcript_evidence() {
        let sources = AuxiliarySources::default();
        let _ = sources.client_message(&json!({"id":2,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}).to_string());
        let _ = sources.upstream_message(&json!({"id":2,"result":{"turn":{"id":"u","items":[user_item("user"),answer("a","final_answer","done")]}}}).to_string());
        complete(&sources, vec![]);
        assert!(!sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("done")
        )));
    }

    #[test]
    fn steering_and_attachment_invalidate_source() {
        let sources = fresh();
        let _ = sources.client_message(
            &json!({"id":3,"method":"turn/steer","params":{"threadId":"t"}}).to_string(),
        );
        assert!(!sources.authorize(&request(AuxiliaryKind::Title, "fix Kafka", None)));
        let _ = sources.client_message(&json!({"id":4,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka"},{"type":"image","url":"fixture"}]}}).to_string());
        let _ = sources.upstream_message(&json!({"id":4,"result":{"turn":{"id":"u"}}}).to_string());
        assert!(!sources.authorize(&request(AuxiliaryKind::Title, "fix Kafka", None)));
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;
    use serde_json::json;

    fn send(s: &AuxiliarySources, value: Value) {
        let _ = s.client_message(&value.to_string());
    }
    fn receive(s: &AuxiliarySources, value: Value) {
        let _ = s.upstream_message(&value.to_string());
    }
    fn tracked() -> AuxiliarySources {
        let s = AuxiliarySources::with_history(true);
        send(&s, json!({"id":1,"method":"thread/start","params":{}}));
        receive(
            &s,
            json!({"id":1,"result":{"thread":{"id":"t","name":null,"preview":"","ephemeral":false,"parentThreadId":null}}}),
        );
        s
    }
    fn begin(s: &AuxiliarySources, seq: u64, user: &str) {
        send(
            s,
            json!({"id":seq+1,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":user,"text_elements":[]}]}}),
        );
        receive(
            s,
            json!({"id":seq+1,"result":{"turn":{"id":format!("u{seq}")}}}),
        );
    }
    fn done(s: &AuxiliarySources, seq: u64, user: &str, assistant: &str) {
        receive(
            s,
            json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":format!("u{seq}"),"status":"completed","items":[
                {"id":"user","type":"userMessage","content":[{"type":"text","text":user,"text_elements":[]}]},
                {"id":"a","type":"agentMessage","phase":"final_answer","text":assistant}
            ]}}}),
        );
    }
    fn req(seq: u64, user: &str, assistant: &str) -> AuxiliaryRequest {
        AuxiliaryRequest {
            kind: AuxiliaryKind::NextPrompt,
            thread_id: "t".into(),
            turn_id: format!("u{seq}"),
            user: user.into(),
            assistant: Some(assistant.into()),
            check_task_evidence: false,
        }
    }
    #[test]
    fn auxiliary_context_retains_only_observed_prior_users_and_rejects_late_change() {
        let s = tracked();
        begin(&s, 1, "테스트 작성, 머지하지 마");
        done(
            &s,
            1,
            "테스트 작성, 머지하지 마",
            "unverified old completion",
        );
        assert_eq!(
            s.authorize_context(&req(
                1,
                "테스트 작성, 머지하지 마",
                "unverified old completion"
            )),
            Some(vec![])
        );
        begin(&s, 2, "테스트를 수정해");
        done(&s, 2, "테스트를 수정해", "수정 예시 작성");
        let r = req(2, "테스트를 수정해", "수정 예시 작성");
        let (prior, generation) = s.authorize_generation(&r).unwrap();
        assert_eq!(prior, vec!["테스트 작성, 머지하지 마".to_owned()]);
        assert!(s.still_current(&r, generation));
        receive(
            &s,
            json!({"method":"item/completed","params":{"threadId":"t","turnId":"u1","item":{"id":"a","type":"agentMessage","phase":"final_answer","text":"changed"}}}),
        );
        assert!(!s.still_current(&r, generation));
    }

    #[test]
    fn auxiliary_context_refuses_unsafe_gaps_and_overflow_without_truncating_goals() {
        let s = tracked();
        begin(&s, 1, "Vault 복원 원문");
        done(&s, 1, "Vault 복원 원문", "done");
        begin(&s, 2, "테스트 추가");
        done(&s, 2, "테스트 추가", "done");
        assert!(
            s.authorize_context(&req(2, "테스트 추가", "done"))
                .is_none()
        );

        let s = tracked();
        for seq in 1..=10 {
            begin(&s, seq, "keep tests local");
            done(&s, seq, "keep tests local", "done");
        }
        assert!(
            s.authorize_context(&req(10, "keep tests local", "done"))
                .is_none()
        );

        let s = tracked();
        begin(&s, 1, "only review");
        done(&s, 1, "only review", "done");
        send(
            &s,
            json!({"id":90,"method":"turn/steer","params":{"threadId":"t"}}),
        );
        begin(&s, 2, "test");
        done(&s, 2, "test", "done");
        assert!(s.authorize_context(&req(2, "test", "done")).is_none());
    }

    #[test]
    fn auxiliary_context_preserves_rename_but_tombstones_lifecycle_loss() {
        for method in [
            "thread/rollback",
            "thread/resume",
            "thread/unsubscribe",
            "thread/compact/start",
        ] {
            let s = tracked();
            begin(&s, 1, "review only; do not merge");
            done(&s, 1, "review only; do not merge", "done");
            send(
                &s,
                json!({"id":90,"method":"thread/name/set","params":{"threadId":"t","name":"renamed"}}),
            );
            receive(
                &s,
                json!({"method":"thread/name/updated","params":{"threadId":"t","threadName":"renamed"}}),
            );
            begin(&s, 2, "continue");
            done(&s, 2, "continue", "done");
            let r = req(2, "continue", "done");
            let (prior, generation) = s.authorize_generation(&r).unwrap();
            assert_eq!(prior, ["review only; do not merge"]);
            assert!(s.still_current(&r, generation));
            assert_eq!(
                s.client_message(
                    &json!({"id":91,"method":method,"params":{"threadId":"t"}}).to_string()
                ),
                Some(SourceInvalidation::Thread("t".into()))
            );
            assert!(!s.still_current(&r, generation));
            begin(&s, 3, "continue");
            done(&s, 3, "continue", "done");
            assert!(s.authorize_context(&req(3, "continue", "done")).is_none());
        }
    }

    #[test]
    fn auxiliary_context_external_mutation_and_frame_loss_fail_closed() {
        for method in [
            "thread/reverted",
            "thread/compacted",
            "thread/settings/updated",
            "thread/goal/updated",
        ] {
            let s = tracked();
            begin(&s, 1, "review only");
            done(&s, 1, "review only", "done");
            let r = req(1, "review only", "done");
            let (_, generation) = s.authorize_generation(&r).unwrap();
            assert_eq!(
                s.upstream_message(&json!({"method":method,"params":{"threadId":"t"}}).to_string()),
                Some(SourceInvalidation::Thread("t".into()))
            );
            assert!(!s.still_current(&r, generation));
            begin(&s, 2, "continue");
            done(&s, 2, "continue", "done");
            assert!(s.authorize_context(&req(2, "continue", "done")).is_none());
        }
        let s = tracked();
        begin(&s, 1, "review only");
        done(&s, 1, "review only", "done");
        assert_eq!(
            s.upstream_message(&"x".repeat(25_000)),
            Some(SourceInvalidation::All)
        );
        begin(&s, 2, "continue");
        done(&s, 2, "continue", "done");
        assert!(s.authorize_context(&req(2, "continue", "done")).is_none());
    }

    #[test]
    fn a_large_frame_about_other_threads_keeps_the_history() {
        let s = tracked();
        begin(&s, 1, "review only");
        done(&s, 1, "review only", "done");
        let threads: Vec<_> = (0..100)
            .map(|i| json!({"id":format!("other{i}"),"preview":"p".repeat(900)}))
            .collect();
        send(
            &s,
            json!({"id":50,"method":"thread/list","params":{"limit":100}}),
        );
        receive(&s, json!({"id":50,"result":{"data":threads}}));
        receive(
            &s,
            json!({"method":"item/completed","params":{"threadId":"other1","turnId":"u9","item":{
                "id":"c","type":"commandExecution","aggregatedOutput":"x".repeat(100_000)}}}),
        );
        begin(&s, 2, "continue");
        done(&s, 2, "continue", "done");
        assert_eq!(
            s.authorize_context(&req(2, "continue", "done")),
            Some(vec!["review only".to_owned()])
        );
    }

    #[test]
    fn auxiliary_context_capacity_loss_does_not_reenable_latest_only() {
        let s = tracked();
        for i in 0..MAX_SOURCES {
            send(&s, json!({"id":i+100,"method":"thread/start","params":{}}));
            receive(
                &s,
                json!({"id":i+100,"result":{"thread":{"id":format!("thread{i}"),"name":null,"preview":"","ephemeral":false,"parentThreadId":null}}}),
            );
        }
        begin(&s, 1, "continue");
        done(&s, 1, "continue", "done");
        assert!(s.authorize_context(&req(1, "continue", "done")).is_none());
    }

    #[test]
    fn auxiliary_context_does_not_invent_unobserved_resume_history() {
        let s = AuxiliarySources::with_history(true);
        begin(&s, 1, "new input");
        done(&s, 1, "new input", "done");
        assert_eq!(
            s.authorize_context(&req(1, "new input", "done")),
            Some(vec![])
        );
    }

    #[test]
    fn auxiliary_context_rejects_injected_external_context() {
        let s = tracked();
        send(
            &s,
            json!({"id":2,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"plain","text_elements":[]}],"additionalContext":{"fixture":{"text":"private"}}}}),
        );
        receive(&s, json!({"id":2,"result":{"turn":{"id":"u1"}}}));
        done(&s, 1, "plain", "done");
        assert!(s.authorize_context(&req(1, "plain", "done")).is_none());
    }
}
