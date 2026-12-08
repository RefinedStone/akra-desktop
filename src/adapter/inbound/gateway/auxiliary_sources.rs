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

enum Pending {
    NewThread,
    Turn { thread: String, user: TextDigest },
}

struct ObservedTurn {
    id: String,
    user: TextDigest,
    user_item: Option<String>,
    final_item: Option<(String, TextDigest)>,
    completed: bool,
    next_used: bool,
    eligible: bool,
}

impl ObservedTurn {
    fn observe_item(&mut self, item: &Value) {
        match item["type"].as_str() {
            Some("userMessage") => {
                let id = item["id"].as_str();
                if id.is_none()
                    || plain_input(&item["content"]) != Some(self.user)
                    || self.user_item.as_deref().is_some_and(|old| Some(old) != id)
                {
                    self.eligible = false;
                } else {
                    self.user_item = id.map(str::to_owned);
                }
            }
            Some("agentMessage") if item["phase"] == "final_answer" => {
                self.final_item = item["id"]
                    .as_str()
                    .zip(item["text"].as_str())
                    .filter(|_| {
                        item["questions"].is_null()
                            || item["questions"].as_array().is_some_and(Vec::is_empty)
                    })
                    .and_then(|(id, text)| digest(text, 8192).map(|hash| (id.to_owned(), hash)));
            }
            Some("agentMessage")
                if self
                    .final_item
                    .as_ref()
                    .is_some_and(|(id, _)| item["id"].as_str() == Some(id.as_str())) =>
            {
                self.final_item = None;
            }
            _ => {}
        }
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
        let thread = message["params"]["threadId"].as_str();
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
                        if let Some(id) = thread["id"].as_str() {
                            self.fresh.insert(id.to_owned());
                        }
                    }
                }
                Pending::Turn { thread, user } => {
                    if self.turns.len() < MAX_SOURCES {
                        if let Some(id) = message["result"]["turn"]["id"].as_str() {
                            self.turns.insert(
                                thread,
                                ObservedTurn {
                                    id: id.to_owned(),
                                    user,
                                    user_item: None,
                                    final_item: None,
                                    completed: false,
                                    next_used: false,
                                    eligible: true,
                                },
                            );
                        }
                    }
                }
            }
            return;
        }
        let params = &message["params"];
        let Some(thread) = params["threadId"].as_str() else {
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
        let Some(turn) = self.turns.get_mut(thread) else {
            return;
        };
        match method {
            Some("turn/started") if params["turn"]["id"].as_str() != Some(turn.id.as_str()) => {
                turn.eligible = false;
            }
            Some("item/completed") if params["turnId"].as_str() == Some(turn.id.as_str()) => {
                turn.observe_item(&params["item"]);
            }
            Some("item/agentMessage/delta")
                if params["turnId"].as_str() == Some(turn.id.as_str())
                    && turn
                        .final_item
                        .as_ref()
                        .is_some_and(|(id, _)| params["itemId"].as_str() == Some(id.as_str())) =>
            {
                turn.final_item = None;
            }
            Some("turn/completed") if params["turn"]["id"].as_str() == Some(turn.id.as_str()) => {
                if params["turn"]["status"] != "completed" {
                    turn.eligible = false;
                    return;
                }
                if let Some(items) = params["turn"]["items"].as_array() {
                    for item in items {
                        turn.observe_item(item);
                    }
                }
                turn.completed = true;
            }
            _ => {}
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
                request.assistant.is_none() && self.fresh.remove(&request.thread_id)
            }
            AuxiliaryKind::NextPrompt => {
                if turn.next_used
                    || !turn.completed
                    || turn.user_item.is_none()
                    || turn.final_item.as_ref().is_none_or(|(_, hash)| {
                        request
                            .assistant
                            .as_deref()
                            .and_then(|text| digest(text, 8192))
                            != Some(*hash)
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
