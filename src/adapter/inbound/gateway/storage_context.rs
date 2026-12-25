//! Conversation authority is correlated with successful responses from the trusted upstream.
//! Client thread strings, duplicate request IDs and lifecycle notifications cannot grant authority.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const MAX_PENDING: usize = 64;

#[derive(Clone)]
pub(super) struct VerifiedConversation {
    pub thread_id: String,
    pub cwd: Option<String>,
    pub epoch: u64,
    pub current_epoch: Arc<AtomicU64>,
}
#[derive(Default)]
struct State {
    pending: BTreeMap<String, Pending>,
    ambiguous: BTreeSet<String>,
    /// The newest open request that can verify a thread. An older answer cannot.
    verifying: Option<String>,
    thread: Option<String>,
    cwd: Option<String>,
    /// The thread and its cwd from before a start or fork, until the client leaves that thread.
    previous: Option<(String, Option<String>)>,
    tracking_lost: bool,
}
struct Pending {
    expected_thread: Option<String>,
    verifies: bool,
}
#[derive(Default)]
pub(super) struct StorageConversationContext {
    epoch: Arc<AtomicU64>,
    state: Mutex<State>,
}
impl StorageConversationContext {
    pub(super) fn client_message(&self, text: &str) {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let Some(method) = value["method"].as_str() else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        if state.tracking_lost {
            return;
        }
        if matches!(method, "thread/unsubscribe" | "thread/archive")
            && let Some(thread) = value["params"]["threadId"].as_str()
        {
            self.leave(&mut state, thread, method == "thread/unsubscribe");
        }
        if method == "turn/start"
            && let Some(thread) = value["params"]["threadId"].as_str()
            && let Some(cwd) = value["params"]["cwd"].as_str()
        {
            // A turn can override the workspace. Wait for a new upstream thread snapshot
            // before approving any more repository metadata for this connection.
            if state.thread.as_deref() == Some(thread) && state.cwd.as_deref() != Some(cwd) {
                state.cwd = None;
            }
            if let Some((id, known)) = &mut state.previous
                && id == thread
                && known.as_deref() != Some(cwd)
            {
                *known = None;
            }
        }
        let Some(id) = value
            .get("id")
            .filter(|id| id.is_string() || id.is_number())
        else {
            return;
        };
        let id = id.to_string();
        // Track every forwarded request, including thread/read. Otherwise its response can be
        // confused with a resume when a client reuses an outstanding JSON-RPC identifier.
        if state.ambiguous.contains(&id) || state.pending.contains_key(&id) {
            self.advance(&mut state);
            state.pending.remove(&id);
            if state.ambiguous.len() >= MAX_PENDING {
                Self::lose_tracking(&mut state);
            } else {
                // Keep the tombstone for this connection: multiple old replies can arrive.
                state.ambiguous.insert(id);
            }
            return;
        }
        if state.pending.len() >= MAX_PENDING {
            self.advance(&mut state);
            Self::lose_tracking(&mut state);
            return;
        }
        // A successful fork opens a new thread on this connection, like thread/start (#2625).
        let verifies = matches!(method, "thread/start" | "thread/fork" | "thread/resume");
        let expected_thread = if method == "thread/resume" {
            value["params"]["threadId"]
                .as_str()
                .filter(|thread| !thread.is_empty() && thread.len() <= 256)
                .map(str::to_owned)
        } else {
            None
        };
        let verifies = verifies && (method != "thread/resume" || expected_thread.is_some());
        if verifies {
            if expected_thread.is_some() {
                // A resume moves the client. A start or fork moves it only when it succeeds.
                self.advance(&mut state);
            }
            state.verifying = Some(id.clone());
        }
        state.pending.insert(
            id,
            Pending {
                expected_thread,
                verifies,
            },
        );
    }

    pub(super) fn upstream_message(&self, text: &str) {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        if state.tracking_lost {
            return;
        }
        if let Some(method) = value["method"].as_str() {
            if matches!(
                method,
                "thread/closed" | "thread/archived" | "thread/deleted"
            ) && let Some(thread) = value["params"]["threadId"].as_str()
            {
                self.leave(&mut state, thread, false);
            }
            return;
        }
        let Some(id) = value.get("id") else { return };
        let id = id.to_string();
        if state.ambiguous.contains(&id) {
            return;
        }
        let Some(pending) = state.pending.remove(&id) else {
            return;
        };
        if !pending.verifies || state.verifying.as_ref() != Some(&id) {
            return;
        }
        state.verifying = None;
        if value.get("error").is_some() {
            return;
        }
        let Some(thread) = value
            .pointer("/result/thread/id")
            .and_then(Value::as_str)
            .filter(|thread| !thread.is_empty() && thread.len() <= 256)
        else {
            return;
        };
        if pending
            .expected_thread
            .as_deref()
            .is_some_and(|expected| expected != thread)
        {
            return;
        }
        let previous = state.thread.take().map(|id| (id, state.cwd.take()));
        self.advance(&mut state);
        state.previous = previous;
        state.thread = Some(thread.to_owned());
        state.cwd = value
            .pointer("/result/thread/cwd")
            .and_then(Value::as_str)
            .filter(|cwd| !cwd.is_empty() && cwd.len() <= 4096)
            .map(str::to_owned);
    }
    pub(super) fn current(&self) -> Option<VerifiedConversation> {
        let state = self.state.lock().unwrap();
        if state.tracking_lost {
            return None;
        }
        Some(VerifiedConversation {
            thread_id: state.thread.clone()?,
            cwd: state.cwd.clone(),
            epoch: self.epoch.load(Ordering::Acquire),
            current_epoch: self.epoch.clone(),
        })
    }

    pub(super) fn available_request_id(&self, id: &Value) -> bool {
        let state = self.state.lock().unwrap();
        let id = id.to_string();
        !state.tracking_lost && !state.pending.contains_key(&id) && !state.ambiguous.contains(&id)
    }
    pub(super) fn invalidate(&self) {
        let mut state = self.state.lock().unwrap();
        self.advance(&mut state);
        Self::lose_tracking(&mut state);
    }
    /// `thread` ended for this client. An unsubscribed new thread that the client did not open
    /// gives the authority back to the thread that is still open.
    fn leave(&self, state: &mut State, thread: &str, unsubscribed: bool) {
        let previous = state.previous.take_if(|(id, _)| id != thread);
        let source = previous
            .clone()
            .filter(|_| unsubscribed && state.thread.as_deref() == Some(thread));
        if Self::matches_thread(state, thread) {
            self.advance(state);
        } else {
            state.previous = previous;
        }
        if let Some((id, cwd)) = source {
            state.thread = Some(id);
            state.cwd = cwd;
        }
    }
    fn matches_thread(state: &State, thread: &str) -> bool {
        state.thread.as_deref() == Some(thread)
            || state.pending.values().any(|pending| {
                pending.verifies
                    && (pending.expected_thread.is_none()
                        || pending.expected_thread.as_deref() == Some(thread))
            })
    }
    fn lose_tracking(state: &mut State) {
        // A fresh connection is required after bounded correlation state is exhausted.
        state.tracking_lost = true;
        state.pending.clear();
        state.ambiguous.clear();
        state.verifying = None;
        state.thread = None;
        state.cwd = None;
        state.previous = None;
    }
    fn advance(&self, state: &mut State) {
        state.verifying = None;
        state.thread = None;
        state.cwd = None;
        state.previous = None;
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(context: &StorageConversationContext, id: u64, thread: &str) {
        context.client_message(
            &json!({"id":id,"method":"thread/resume","params":{"threadId":thread}}).to_string(),
        );
    }
    fn response(context: &StorageConversationContext, id: u64, thread: &str) {
        context.upstream_message(&json!({"id":id,"result":{"thread":{"id":thread}}}).to_string());
    }

    #[test]
    fn only_successful_correlated_upstream_responses_authorize() {
        let context = StorageConversationContext::default();
        request(&context, 1, "a");
        assert!(context.current().is_none());
        response(&context, 77, "a");
        assert!(context.current().is_none());
        response(&context, 1, "wrong");
        assert!(context.current().is_none());
        request(&context, 2, "a");
        response(&context, 2, "a");
        assert_eq!(context.current().unwrap().thread_id, "a");
    }

    #[test]
    fn switching_threads_and_disconnect_invalidate_inflight_authority() {
        let context = StorageConversationContext::default();
        request(&context, 1, "a");
        response(&context, 1, "a");
        let old = context.current().unwrap();
        request(&context, 2, "b");
        request(&context, 3, "a");
        response(&context, 2, "b");
        assert!(context.current().is_none());
        response(&context, 3, "a");
        assert_eq!(context.current().unwrap().thread_id, "a");
        assert_ne!(old.epoch, old.current_epoch.load(Ordering::Acquire));
        context.invalidate();
        assert!(context.current().is_none());
    }

    #[test]
    fn background_thread_reads_do_not_replace_the_verified_conversation() {
        let context = StorageConversationContext::default();
        request(&context, 1, "selected");
        response(&context, 1, "selected");
        let before = context.current().unwrap();
        context.client_message(
            r#"{"id":2,"method":"thread/read","params":{"threadId":"background"}}"#,
        );
        response(&context, 2, "background");
        assert_eq!(context.current().unwrap().thread_id, "selected");
        assert_eq!(context.current().unwrap().epoch, before.epoch);
    }

    #[test]
    fn unsubscribe_during_resume_cannot_authorize_a_late_response() {
        let context = StorageConversationContext::default();
        request(&context, 1, "a");
        context
            .client_message(r#"{"id":2,"method":"thread/unsubscribe","params":{"threadId":"a"}}"#);
        response(&context, 1, "a");
        assert!(context.current().is_none());
    }

    #[test]
    fn failed_resume_does_not_keep_previous_thread_authority() {
        let context = StorageConversationContext::default();
        request(&context, 1, "a");
        response(&context, 1, "a");
        request(&context, 2, "b");
        context.upstream_message(r#"{"id":2,"error":{"code":-1}}"#);
        assert!(context.current().is_none());
    }
}

#[cfg(test)]
mod correlation_regressions {
    use super::*;
    use serde_json::json;
    fn request(c: &StorageConversationContext, id: u64, method: &str, thread: &str) {
        c.client_message(
            &json!({"id":id,"method":method,"params":{"threadId":thread}}).to_string(),
        );
    }
    fn response(c: &StorageConversationContext, id: u64, thread: &str) {
        c.upstream_message(&json!({"id":id,"result":{"thread":{"id":thread}}}).to_string());
    }
    #[test]
    fn a_read_response_with_a_duplicate_resume_id_never_verifies_a_thread() {
        for (first, second) in [
            ("thread/resume", "thread/read"),
            ("thread/read", "thread/resume"),
            ("thread/start", "thread/start"),
        ] {
            let c = StorageConversationContext::default();
            request(&c, 7, first, "a");
            request(&c, 7, second, "a");
            response(&c, 7, "a");
            response(&c, 7, "a");
            assert!(c.current().is_none());
            request(&c, 7, "thread/resume", "a");
            response(&c, 7, "a");
            assert!(c.current().is_none(), "ambiguous ID remains poisoned");
            request(&c, 8, "thread/resume", "a");
            response(&c, 8, "a");
            assert_eq!(c.current().unwrap().thread_id, "a");
        }
    }
    #[test]
    fn trusted_lifecycle_notifications_invalidate_current_and_pending_threads() {
        for method in ["thread/closed", "thread/archived", "thread/deleted"] {
            let c = StorageConversationContext::default();
            request(&c, 1, "thread/resume", "a");
            response(&c, 1, "a");
            let old = c.current().unwrap();
            c.upstream_message(&json!({"method":method,"params":{"threadId":"a"}}).to_string());
            assert!(c.current().is_none());
            assert_ne!(old.epoch, old.current_epoch.load(Ordering::Acquire));
            request(&c, 2, "thread/resume", "a");
            c.upstream_message(&json!({"method":method,"params":{"threadId":"a"}}).to_string());
            response(&c, 2, "a");
            assert!(c.current().is_none());
        }
    }
    #[test]
    fn a_successful_fork_authorizes_the_new_thread_and_its_unsubscribe_clears_it() {
        let c = StorageConversationContext::default();
        request(&c, 1, "thread/resume", "source");
        response(&c, 1, "source");
        request(&c, 2, "thread/fork", "source");
        response(&c, 2, "child");
        assert_eq!(c.current().unwrap().thread_id, "child");
        // Leaving the source does not clear the fork.
        c.client_message(
            r#"{"id":3,"method":"thread/unsubscribe","params":{"threadId":"source"}}"#,
        );
        assert_eq!(c.current().unwrap().thread_id, "child");
        c.client_message(r#"{"id":4,"method":"thread/unsubscribe","params":{"threadId":"child"}}"#);
        assert!(c.current().is_none());
        request(&c, 5, "thread/fork", "source");
        c.upstream_message(r#"{"id":5,"error":{"code":-32600,"message":"turn not found"}}"#);
        assert!(c.current().is_none());
    }
    #[test]
    fn a_new_thread_that_did_not_open_keeps_the_open_thread_verified() {
        let answer = |c: &StorageConversationContext, id: u64, thread: &str| {
            c.upstream_message(
                &json!({"id":id,"result":{"thread":{"id":thread,"cwd":format!("/{thread}")}}})
                    .to_string(),
            );
        };
        let current = |c: &StorageConversationContext| c.current().map(|v| (v.thread_id, v.cwd));
        let open = Some(("open".to_owned(), Some("/open".to_owned())));
        let unsubscribe = |c: &StorageConversationContext, id: u64, thread: &str| {
            request(c, id, "thread/unsubscribe", thread);
        };
        for method in ["thread/start", "thread/fork"] {
            let c = StorageConversationContext::default();
            request(&c, 1, "thread/resume", "open");
            answer(&c, 1, "open");
            let epoch = c.current().unwrap().epoch;
            request(&c, 2, method, "open");
            assert_eq!(current(&c), open, "{method} has no answer yet");
            c.upstream_message(r#"{"id":2,"error":{"code":-32601}}"#);
            assert_eq!(current(&c), open, "{method} was refused");
            assert_eq!(c.current().unwrap().epoch, epoch);

            request(&c, 3, method, "open");
            answer(&c, 3, "new");
            assert_eq!(c.current().unwrap().thread_id, "new");
            unsubscribe(&c, 4, "new");
            assert_eq!(current(&c), open, "{method} was not opened");
            assert!(c.current().unwrap().epoch > epoch);

            // A new thread after the client left the source gives nothing back.
            request(&c, 5, method, "open");
            answer(&c, 5, "second");
            unsubscribe(&c, 6, "open");
            unsubscribe(&c, 7, "second");
            assert!(c.current().is_none());
        }
    }
    #[test]
    fn a_changed_workspace_of_the_source_stays_unverified_after_a_fork() {
        let c = StorageConversationContext::default();
        request(&c, 1, "thread/resume", "open");
        c.upstream_message(
            &json!({"id":1,"result":{"thread":{"id":"open","cwd":"/open"}}}).to_string(),
        );
        request(&c, 2, "thread/fork", "open");
        response(&c, 2, "new");
        c.client_message(
            &json!({"id":3,"method":"turn/start","params":{"threadId":"open","cwd":"/other"}})
                .to_string(),
        );
        request(&c, 4, "thread/unsubscribe", "new");
        let current = c.current().unwrap();
        assert_eq!((current.thread_id.as_str(), current.cwd), ("open", None));
    }
    #[test]
    fn overflowing_outstanding_correlation_fails_closed_until_reconnect() {
        let c = StorageConversationContext::default();
        for id in 0..=MAX_PENDING as u64 {
            request(&c, id, "thread/read", "a");
        }
        request(&c, 100, "thread/resume", "a");
        response(&c, 100, "a");
        assert!(c.current().is_none());
        assert!(c.state.lock().unwrap().pending.is_empty());
    }
}
