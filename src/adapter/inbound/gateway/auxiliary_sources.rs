//! Bounded, connection-local evidence for auxiliary inference. Only digests of
//! observed text are retained; no history reads or extra upstream calls.
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::application::service::conversation_auxiliary::{
    AuxiliaryKind, AuxiliaryRequest, MAX_FRAME_BYTES,
};

const MAX_SOURCES: usize = 128;
type TextDigest = [u8; 32];

fn digest(text: &str, limit: usize) -> Option<TextDigest> {
    (!text.trim().is_empty() && text.len() <= limit).then(|| Sha256::digest(text.as_bytes()).into())
}

fn plain_input(value: &Value) -> Option<TextDigest> {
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
    digest(text, 4096)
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
    },
}

enum ItemEvidence {
    User(Option<TextDigest>),
    Final(Option<TextDigest>),
    Other,
}

struct ObservedTurn {
    id: String,
    user: TextDigest,
    // Same first-seen item order as Desktop mergeItems. No raw text is retained.
    items: Vec<(String, ItemEvidence)>,
    seen_turn: bool,
    completed: bool,
    next_used: bool,
    eligible: bool,
}

impl ObservedTurn {
    fn new(id: &str, user: TextDigest) -> Self {
        Self {
            id: id.to_owned(),
            user,
            items: Vec::new(),
            seen_turn: false,
            completed: false,
            next_used: false,
            eligible: true,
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
struct Sources {
    fresh: HashSet<String>,
    pending: HashMap<String, Pending>,
    turns: HashMap<String, ObservedTurn>,
}

impl Sources {
    fn forget_turn(&mut self, thread: &str) {
        self.turns.remove(thread);
        self.pending.retain(
            |_, request| !matches!(request, Pending::Turn { thread: id, .. } if id == thread),
        );
    }
    fn forget_thread(&mut self, thread: &str) {
        self.forget_turn(thread);
        self.fresh.remove(thread);
    }

    fn client(&mut self, message: &Value) {
        let thread = bounded_id(&message["params"]["threadId"]);
        match message["method"].as_str() {
            Some("turn/steer" | "turn/interrupt") => {
                if let Some(thread) = thread {
                    self.forget_turn(thread);
                }
                return;
            }
            Some(
                "thread/unsubscribe"
                | "thread/archive"
                | "thread/name/set"
                | "thread/compact/start",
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
            return;
        }
        let pending = match message["method"].as_str() {
            Some("thread/start") => Pending::NewThread,
            Some("turn/start") => {
                let Some(thread) = thread else { return };
                self.forget_turn(thread);
                let Some(user) = plain_input(&message["params"]["input"]) else {
                    return;
                };
                Pending::Turn {
                    thread: thread.to_owned(),
                    user,
                    early: None,
                    ambiguous: false,
                }
            }
            _ => return,
        };
        if self.pending.len() < MAX_SOURCES {
            self.pending.insert(id, pending);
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
                return;
            }
            match pending {
                Pending::NewThread => {
                    let thread = &message["result"]["thread"];
                    if self.fresh.len() < MAX_SOURCES
                        && thread["name"]
                            .as_str()
                            .is_none_or(|name| name.trim().is_empty())
                        && thread["preview"].as_str() == Some("")
                        && thread["ephemeral"] != true
                        && thread["parentThreadId"].is_null()
                    {
                        if let Some(id) = bounded_id(&thread["id"]) {
                            self.fresh.insert(id.to_owned());
                        }
                    }
                }
                Pending::Turn {
                    thread,
                    user,
                    early,
                    ambiguous,
                } => {
                    if !ambiguous && self.turns.len() < MAX_SOURCES {
                        if let Some(id) = bounded_id(&message["result"]["turn"]["id"]) {
                            // A response alone is not the Desktop's transcript. Match early
                            // notification evidence to the accepted ID; never authorize a
                            // prediction solely from items in the acknowledgement.
                            let turn = match early {
                                Some(early) if early.id == id => *early,
                                Some(_) => return,
                                None => ObservedTurn::new(id, user),
                            };
                            self.turns.insert(thread, turn);
                        }
                    }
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
            Some("thread/closed" | "thread/archived" | "thread/deleted")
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
            } else if method == "turn/started" {
                turn.eligible = false;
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
                } else {
                    observed.observe_notification(method, params, true);
                }
                break;
            }
        }
    }

    fn authorize(&mut self, request: &AuxiliaryRequest) -> bool {
        let Some(turn) = self.turns.get_mut(&request.thread_id) else {
            return false;
        };
        if !turn.eligible
            || turn.id != request.turn_id
            || digest(&request.user, 4096) != Some(turn.user)
        {
            return false;
        }
        match request.kind {
            AuxiliaryKind::Title => {
                request.assistant.is_none()
                    && turn.user_matches(false)
                    && self.fresh.remove(&request.thread_id)
            }
            AuxiliaryKind::NextPrompt => {
                if turn.next_used
                    || !turn.completed
                    || !turn.user_matches(true)
                    || turn.final_digest().is_none_or(|hash| {
                        request
                            .assistant
                            .as_deref()
                            .and_then(|text| digest(text, 8192))
                            != Some(hash)
                    })
                {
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
    fn observe(&self, text: &str, client: bool) {
        let Ok(mut sources) = self.0.lock() else {
            return;
        };
        if text.len() > MAX_FRAME_BYTES {
            // Do not parse or retain large frames; lost context means no authorization.
            *sources = Sources::default();
            return;
        }
        if let Ok(message) = serde_json::from_str::<Value>(text) {
            if client {
                sources.client(&message);
            } else {
                sources.upstream(&message);
            }
        }
    }

    pub(super) fn client_message(&self, text: &str) {
        self.observe(text, true);
    }
    pub(super) fn upstream_message(&self, text: &str) {
        self.observe(text, false);
    }
    pub(super) fn authorize(&self, request: &AuxiliaryRequest) -> bool {
        self.0
            .lock()
            .is_ok_and(|mut sources| sources.authorize(request))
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
        }
    }

    fn fresh() -> AuxiliarySources {
        let sources = AuxiliarySources::default();
        sources.client_message(&json!({"id":1,"method":"thread/start","params":{}}).to_string());
        sources.upstream_message(&json!({"id":1,"result":{"thread":{"id":"t","name":null,"preview":"","ephemeral":false,"parentThreadId":null}}}).to_string());
        sources.client_message(&json!({"id":2,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}).to_string());
        sources.upstream_message(&json!({"id":2,"result":{"turn":{"id":"u"}}}).to_string());
        sources.upstream_message(&json!({"method":"turn/started","params":{"threadId":"t","turn":{"id":"u","status":"inProgress","items":[]}}}).to_string());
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
        sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"user","type":"userMessage","content":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}}).to_string());
        sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"a","type":"agentMessage","phase":"final_answer","text":"done"}}}).to_string());
        sources.upstream_message(&json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":[]}}}).to_string());
        assert!(!sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("invented")
        )));
        assert!(sources.authorize(&next));
        assert!(!sources.authorize(&next));
    }

    #[test]
    fn next_prompt_requires_observed_user_and_current_final_item() {
        let sources = fresh();
        let next = request(AuxiliaryKind::NextPrompt, "fix Kafka", Some("done"));
        sources.upstream_message(&json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":[{"id":"a","type":"agentMessage","phase":"final_answer","text":"done"}]}}}).to_string());
        assert!(
            !sources.authorize(&next),
            "an accepted turn without an observed user item is insufficient"
        );
        sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"user","type":"userMessage","content":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}}).to_string());
        sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"a","type":"agentMessage","phase":"commentary","text":"done"}}}).to_string());
        assert!(
            !sources.authorize(&next),
            "same-item phase replacement invalidates the old final digest"
        );
        sources.upstream_message(&json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"id":"a","type":"agentMessage","phase":"final_answer","text":"updated"}}}).to_string());
        assert!(!sources.authorize(&next));
        assert!(sources.authorize(&request(
            AuxiliaryKind::NextPrompt,
            "fix Kafka",
            Some("updated")
        )));
    }

    fn notification(sources: &AuxiliarySources, method: &str, item: Value) {
        sources.upstream_message(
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
        sources.upstream_message(&json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":"completed","items":items}}}).to_string());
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
            sources.client_message(&json!({"id":2,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}).to_string());
            sources.upstream_message(&json!({"method":"turn/started","params":{"threadId":"t","turn":{"id":"u","status":"inProgress","items":[]}}}).to_string());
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
        sources.client_message(&json!({"id":2,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka","text_elements":[]}]}}).to_string());
        sources.upstream_message(&json!({"id":2,"result":{"turn":{"id":"u","items":[user_item("user"),answer("a","final_answer","done")]}}}).to_string());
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
        sources.client_message(
            &json!({"id":3,"method":"turn/steer","params":{"threadId":"t"}}).to_string(),
        );
        assert!(!sources.authorize(&request(AuxiliaryKind::Title, "fix Kafka", None)));
        sources.client_message(&json!({"id":4,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"fix Kafka"},{"type":"image","url":"fixture"}]}}).to_string());
        sources.upstream_message(&json!({"id":4,"result":{"turn":{"id":"u"}}}).to_string());
        assert!(!sources.authorize(&request(AuxiliaryKind::Title, "fix Kafka", None)));
    }
}
