//! Gateway가 구독한 스레드의 폴더와 턴 상태를 기억한다 (#2850).
//! 구독 응답은 요청 ID로 구분한다. thread/read 같은 일회 조회는 이후 알림을 보장하지 않는다.
//! 이 접속이 `turn/start` 로 낸 턴만 끝을 커널 기록에 넘긴다 (#2818). 같은 thread 를 보는 다른 창과 다시 붙은 접속은
//! 그 턴을 내지 않았으므로 넘기지 않는다. 그래서 턴 하나의 끝은 한 번만 기록된다.
//! 같은 턴의 `gh pr create` 명령 항목도 이 접속만 넘긴다 (#2819).
mod pr_command;

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::Value;

use crate::application::port::inbound::turn_activity_port::TurnActivityObserverPort;
use crate::domain::kernel_event::TurnEndOutcome;

enum PendingThreadRequest {
    Subscribe {
        expected_thread: Option<String>,
    },
    Unsubscribe {
        thread_id: String,
    },
    TurnStart {
        thread_id: String,
        cwd: Option<String>,
    },
}

type TurnKey = (String, String);

/// 이 접속이 `turn/start` 로 낸 턴이다. 키는 `(thread id, turn id)` 이다.
#[derive(Default)]
struct ClientTurns {
    /// 시작 응답을 받았고 아직 끝나지 않은 턴이다.
    started: HashMap<TurnKey, Option<String>>,
    /// 시작 응답보다 먼저 온 끝이다. 그 thread 에 답을 기다리는 `turn/start` 가 있을 때만 둔다.
    early_ends: HashMap<TurnKey, TurnEndOutcome>,
    accepted_cwds: HashMap<String, String>,
}

/// 클라이언트와 upstream 고리가 함께 쓴다. 접속 종료 때 observer가 이 접속의 기록만 지운다.
pub(super) struct TurnActivityTracker {
    observer: Box<dyn TurnActivityObserverPort>,
    pending: Mutex<HashMap<String, PendingThreadRequest>>,
    client_turns: Mutex<ClientTurns>,
}

impl TurnActivityTracker {
    pub(super) fn new(observer: Box<dyn TurnActivityObserverPort>) -> Self {
        Self {
            observer,
            pending: Mutex::new(HashMap::new()),
            client_turns: Mutex::new(ClientTurns::default()),
        }
    }

    pub(super) fn client_message(&self, text: &str) {
        if !text.contains("\"thread/") && !text.contains("\"turn/start\"") {
            return;
        }
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let Some(id) = message
            .get("id")
            .filter(|id| id.is_string() || id.is_number())
        else {
            return;
        };
        let thread_id = message["params"]["threadId"].as_str().map(str::to_owned);
        let request = match message["method"].as_str() {
            Some("thread/start" | "thread/fork") => PendingThreadRequest::Subscribe {
                expected_thread: None,
            },
            Some("thread/resume") if thread_id.is_some() => PendingThreadRequest::Subscribe {
                expected_thread: thread_id,
            },
            Some("thread/unsubscribe") => {
                let Some(thread_id) = thread_id else { return };
                PendingThreadRequest::Unsubscribe { thread_id }
            }
            Some("turn/start") => {
                let Some(thread_id) = thread_id else { return };
                let cwd = message["params"]["cwd"].as_str().map(str::to_owned);
                PendingThreadRequest::TurnStart { thread_id, cwd }
            }
            _ => return,
        };
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id.to_string(), request);
    }

    pub(super) fn upstream_message(&self, text: &str) {
        // 출력 delta는 풀지 않는다. 요청 응답, 턴 알림과 스레드 알림만 필요하다.
        if !["\"id\"", "\"turn/", "\"thread/"]
            .iter()
            .any(|marker| text.contains(marker))
        {
            return;
        }
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let method = message["method"].as_str();
        if method.is_none() {
            let Some(id) = message.get("id") else { return };
            let pending = self
                .pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&id.to_string());
            if let Some(PendingThreadRequest::TurnStart { thread_id, cwd }) = pending {
                let turn_id = message["result"]["turn"]["id"].as_str();
                self.client_turn_started(thread_id, turn_id, cwd);
                return;
            }
            if message.get("error").is_some() {
                return;
            }
            match pending {
                Some(PendingThreadRequest::Subscribe { expected_thread }) => {
                    let thread = &message["result"]["thread"];
                    if expected_thread
                        .as_deref()
                        .is_none_or(|expected| thread["id"].as_str() == Some(expected))
                    {
                        self.observe_thread(thread);
                    }
                }
                Some(PendingThreadRequest::Unsubscribe { thread_id }) => {
                    if matches!(
                        message["result"]["status"].as_str(),
                        Some("unsubscribed" | "notSubscribed" | "notLoaded")
                    ) {
                        self.observer.forget_thread(&thread_id);
                    }
                }
                Some(PendingThreadRequest::TurnStart { .. }) | None => {}
            }
            return;
        }
        let params = &message["params"];
        if method == Some("thread/started") {
            self.observe_thread(&params["thread"]);
        }
        let Some(thread_id) = params["threadId"].as_str() else {
            return;
        };
        match method {
            Some("turn/started") => self.observer.turn_running(thread_id, true),
            Some("turn/completed") => {
                self.observer.turn_running(thread_id, false);
                self.client_turn_completed(thread_id, &params["turn"]);
            }
            Some("thread/status/changed") => {
                self.observer.turn_running(
                    thread_id,
                    params["status"]["type"].as_str() == Some("active"),
                );
            }
            Some("thread/closed" | "thread/archived" | "thread/deleted") => {
                self.observer.forget_thread(thread_id);
            }
            Some("item/completed") => self.client_item_completed(thread_id, params),
            _ => {}
        }
    }

    /// 이 접속이 낸 턴의 명령 항목만 본다. 다른 창의 턴은 그 창의 접속이 넘긴다.
    fn client_item_completed(&self, thread_id: &str, params: &Value) {
        let Some(turn_id) = params["turnId"].as_str() else {
            return;
        };
        let key = (thread_id.to_owned(), turn_id.to_owned());
        if !self.lock_client_turns().started.contains_key(&key) {
            return;
        }
        if let Some(command) = pr_command::observed_pr_command(thread_id, &params["item"]) {
            self.observer.command_completed(thread_id, command);
        }
    }

    fn client_turn_completed(&self, thread_id: &str, turn: &Value) {
        let Some(turn_id) = turn["id"].as_str() else {
            return;
        };
        let outcome = match turn["status"].as_str() {
            Some("completed") => TurnEndOutcome::Completed,
            Some("interrupted") => TurnEndOutcome::Interrupted,
            Some("failed") => TurnEndOutcome::Failed,
            _ => return,
        };
        let starting = self.has_pending_turn_start(thread_id);
        let key = (thread_id.to_owned(), turn_id.to_owned());
        let mut turns = self.lock_client_turns();
        if let Some(cwd) = turns.started.remove(&key) {
            drop(turns);
            self.emit_turn_end(thread_id, turn_id, outcome, cwd.as_deref());
        } else if starting {
            turns.early_ends.insert(key, outcome);
        }
    }

    /// 시작 응답을 받았다. 실패한 시작은 `turn_id` 가 없다. 먼저 온 끝이 있으면 지금 넘긴다.
    fn client_turn_started(&self, thread_id: String, turn_id: Option<&str>, cwd: Option<String>) {
        let starting = self.has_pending_turn_start(&thread_id);
        let mut turns = self.lock_client_turns();
        let cwd = if turn_id.is_some() {
            if let Some(cwd) = cwd {
                turns.accepted_cwds.insert(thread_id.clone(), cwd.clone());
                Some(cwd)
            } else {
                turns.accepted_cwds.get(&thread_id).cloned()
            }
        } else {
            None
        };
        let early_end = turn_id.and_then(|turn_id| {
            let key = (thread_id.clone(), turn_id.to_owned());
            let early_end = turns.early_ends.remove(&key);
            if early_end.is_none() {
                turns.started.insert(key, cwd.clone());
            }
            early_end
        });
        if !starting {
            // 기다리는 시작이 없으면 남은 끝은 다른 창이나 커널의 턴이다.
            turns
                .early_ends
                .retain(|(thread, _), _| *thread != thread_id);
        }
        drop(turns);
        if let (Some(turn_id), Some(outcome)) = (turn_id, early_end) {
            self.emit_turn_end(&thread_id, turn_id, outcome, cwd.as_deref());
        }
    }

    fn emit_turn_end(
        &self,
        thread_id: &str,
        turn_id: &str,
        outcome: TurnEndOutcome,
        cwd: Option<&str>,
    ) {
        self.observer.turn_ended(thread_id, turn_id, outcome);
        if outcome == TurnEndOutcome::Completed {
            self.observer
                .context_turn_completed(thread_id, turn_id, cwd);
        }
    }

    fn has_pending_turn_start(&self, thread_id: &str) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .any(|request| {
                matches!(request, PendingThreadRequest::TurnStart { thread_id: pending, .. } if pending == thread_id)
            })
    }

    fn lock_client_turns(&self) -> std::sync::MutexGuard<'_, ClientTurns> {
        self.client_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn observe_thread(&self, thread: &Value) {
        if let (Some(id), Some(cwd)) = (thread["id"].as_str(), thread["cwd"].as_str()) {
            self.lock_client_turns().accepted_cwds.remove(id);
            let running = thread["status"]["type"]
                .as_str()
                .map(|status| status == "active");
            self.observer.thread_snapshot(id, cwd, running);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::application::port::inbound::turn_activity_port::TurnActivityPort;
    use crate::application::service::turn_activity::TurnActivityRegistry;

    #[test]
    fn upstream_turn_and_thread_messages_update_running_folders() {
        let registry = Arc::new(TurnActivityRegistry::default());
        let tracker = TurnActivityTracker::new(registry.clone().observe_connection());
        tracker.client_message(r#"{"id":2,"method":"thread/resume","params":{"threadId":"t1"}}"#);
        tracker.upstream_message(
            r#"{"id":2,"result":{"thread":{"id":"t1","cwd":"/repo/app","status":{"type":"idle"}}}}"#,
        );
        tracker.upstream_message(
            r#"{"method":"thread/started","params":{"thread":{"id":"t2","cwd":"/other"}}}"#,
        );
        tracker.upstream_message(
            r#"{"method":"turn/started","params":{"threadId":"t1","turn":{"id":"u1"}}}"#,
        );
        tracker.upstream_message(
            r#"{"method":"thread/status/changed","params":{"threadId":"t2","status":{"type":"active","activeFlags":[]}}}"#,
        );
        assert_eq!(registry.running_folders(), ["/other", "/repo/app"]);
        tracker.upstream_message(
            r#"{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"u1"}}}"#,
        );
        tracker.upstream_message(
            r#"{"method":"thread/status/changed","params":{"threadId":"t2","status":{"type":"idle"}}}"#,
        );
        tracker.upstream_message(
            r#"{"method":"item/agentMessage/delta","params":{"threadId":"t1","delta":"\"turn/started\""}}"#,
        );
        tracker.upstream_message("not json \"turn/");
        assert!(registry.running_folders().is_empty());
    }

    #[test]
    fn active_thread_snapshot_blocks_before_the_next_notification() {
        for method in ["thread/start", "thread/resume", "thread/fork"] {
            let registry = Arc::new(TurnActivityRegistry::default());
            let tracker = TurnActivityTracker::new(registry.clone().observe_connection());
            tracker.client_message(
                &serde_json::json!({"id":2,"method":method,"params":{"threadId":"active"}})
                    .to_string(),
            );
            tracker.upstream_message(
                r#"{"id":2,"result":{"thread":{"id":"active","cwd":"/repo/src","status":{"type":"active","activeFlags":["waitingOnApproval"]}}}}"#,
            );
            assert_eq!(registry.running_folders(), ["/repo/src"], "{method}");
            tracker.upstream_message(
                r#"{"method":"turn/completed","params":{"threadId":"active","turn":{"id":"turn-1"}}}"#,
            );
            assert!(registry.running_folders().is_empty());
        }
    }

    #[test]
    fn closed_thread_forgets_only_its_own_connection_record() {
        let registry = Arc::new(TurnActivityRegistry::default());
        let tracker = TurnActivityTracker::new(registry.clone().observe_connection());
        let other = registry.observer();
        for method in ["thread/closed", "thread/archived", "thread/deleted"] {
            tracker.observer.thread_snapshot("closed", "/repo", None);
            tracker.observer.turn_running("closed", true);
            other.thread_folder("closed", "/repo");
            other.turn_running("closed", true);
            other.thread_folder("other", "/other");
            other.turn_running("other", true);
            tracker.upstream_message(
                &serde_json::json!({"method":method,"params":{"threadId":"closed"}}).to_string(),
            );
            assert_eq!(registry.running_folders(), ["/other", "/repo"]);
            other.turn_running("closed", false);
            assert_eq!(registry.running_folders(), ["/other"], "{method}");
        }
    }

    #[test]
    fn only_successful_unsubscribe_responses_forget_the_running_thread() {
        for status in ["unsubscribed", "notSubscribed", "notLoaded"] {
            let registry = Arc::new(TurnActivityRegistry::default());
            let tracker = TurnActivityTracker::new(registry.clone().observe_connection());
            tracker.observer.thread_snapshot("t1", "/repo", None);
            tracker.observer.turn_running("t1", true);
            tracker.client_message(
                r#"{"id":1,"method":"thread/unsubscribe","params":{"threadId":"t1"}}"#,
            );
            assert_eq!(registry.running_folders(), ["/repo"]);
            tracker.upstream_message(
                r#"{"id":1,"error":{"code":-32603,"message":"not unsubscribed"}}"#,
            );
            assert_eq!(registry.running_folders(), ["/repo"]);
            tracker.client_message(
                r#"{"id":"1","method":"thread/unsubscribe","params":{"threadId":"t1"}}"#,
            );
            // JSON-RPC string and numeric IDs are distinct.
            tracker.upstream_message(
                &serde_json::json!({"id":1,"result":{"status":status}}).to_string(),
            );
            assert_eq!(registry.running_folders(), ["/repo"]);
            tracker.upstream_message(
                &serde_json::json!({"id":"1","result":{"status":status}}).to_string(),
            );
            assert!(registry.running_folders().is_empty(), "{status}");
        }
    }

    #[derive(Default)]
    struct EndedTurns(
        Mutex<Vec<(String, String, String, TurnEndOutcome)>>,
        Mutex<Vec<(String, String, String)>>,
    );

    impl crate::application::port::outbound::observed_turn_port::ObservedTurnPort for EndedTurns {
        fn turn_ended(
            &self,
            folder: &str,
            thread_id: &str,
            turn_id: &str,
            outcome: TurnEndOutcome,
        ) {
            self.0.lock().unwrap().push((
                folder.to_owned(),
                thread_id.to_owned(),
                turn_id.to_owned(),
                outcome,
            ));
        }

        fn context_turn_completed(&self, folder: &str, thread: &str, turn: &str) {
            self.1
                .lock()
                .unwrap()
                .push((folder.into(), thread.into(), turn.into()));
        }
    }

    fn subscribed_tracker(
        ended: &Arc<EndedTurns>,
    ) -> (Arc<TurnActivityRegistry>, TurnActivityTracker) {
        let registry = Arc::new(TurnActivityRegistry::with_observed_turns(ended.clone()));
        let tracker = TurnActivityTracker::new(registry.clone().observe_connection());
        tracker.client_message(r#"{"id":1,"method":"thread/resume","params":{"threadId":"t1"}}"#);
        tracker.upstream_message(
            r#"{"id":1,"result":{"thread":{"id":"t1","cwd":"/repo","status":{"type":"idle"}}}}"#,
        );
        (registry, tracker)
    }

    fn start_turn(tracker: &TurnActivityTracker, request: u32, turn: &str) {
        tracker.client_message(
            &serde_json::json!({"id":request,"method":"turn/start","params":{"threadId":"t1","input":[]}})
                .to_string(),
        );
        tracker.upstream_message(
            &serde_json::json!({"id":request,"result":{"turn":{"id":turn,"status":"inProgress"}}})
                .to_string(),
        );
    }

    fn complete_turn(tracker: &TurnActivityTracker, turn: &str, status: &str) {
        tracker.upstream_message(
            &serde_json::json!({"method":"turn/completed","params":{"threadId":"t1","turn":{"id":turn,"status":status}}})
                .to_string(),
        );
    }

    #[test]
    fn context_observation_uses_the_working_directory_of_the_acknowledged_successful_turn() {
        let ended = Arc::new(EndedTurns::default());
        let (_registry, tracker) = subscribed_tracker(&ended);
        tracker.client_message(
            r#"{"id":2,"method":"turn/start","params":{"threadId":"t1","cwd":"/linked-worktree"}}"#,
        );
        complete_turn(&tracker, "u1", "completed");
        assert!(ended.1.lock().unwrap().is_empty());
        tracker.upstream_message(r#"{"id":2,"result":{"turn":{"id":"u1","status":"inProgress"}}}"#);
        complete_turn(&tracker, "u1", "completed");
        start_turn(&tracker, 3, "failed");
        complete_turn(&tracker, "failed", "failed");
        start_turn(&tracker, 4, "u2");
        complete_turn(&tracker, "u2", "completed");
        assert_eq!(
            *ended.1.lock().unwrap(),
            [
                ("/linked-worktree".into(), "t1".into(), "u1".into()),
                ("/linked-worktree".into(), "t1".into(), "u2".into()),
            ]
        );
    }

    #[test]
    fn only_turns_this_client_started_end_in_the_kernel_record_once() {
        let ended = Arc::new(EndedTurns::default());
        let (_registry, tracker) = subscribed_tracker(&ended);
        start_turn(&tracker, 2, "u1");
        start_turn(&tracker, 3, "u2");
        start_turn(&tracker, 4, "u3");
        // 다른 창이나 커널이 낸 턴이다. 이 접속은 그 턴을 내지 않았다.
        complete_turn(&tracker, "kernel-turn", "failed");
        complete_turn(&tracker, "u2", "interrupted");
        complete_turn(&tracker, "u1", "failed");
        // 다시 온 같은 알림은 두 번 기록하지 않는다.
        complete_turn(&tracker, "u1", "failed");
        complete_turn(&tracker, "u3", "completed");
        let ended = ended.0.lock().unwrap();
        let outcomes: Vec<_> = ended
            .iter()
            .map(|(folder, thread, turn, outcome)| {
                assert_eq!((folder.as_str(), thread.as_str()), ("/repo", "t1"));
                (turn.as_str(), *outcome)
            })
            .collect();
        assert_eq!(
            outcomes,
            [
                ("u2", TurnEndOutcome::Interrupted),
                ("u1", TurnEndOutcome::Failed),
                ("u3", TurnEndOutcome::Completed),
            ]
        );
    }

    #[test]
    fn an_end_before_the_start_response_is_recorded_once_after_the_response() {
        let ended = Arc::new(EndedTurns::default());
        let (_registry, tracker) = subscribed_tracker(&ended);
        // 기다리는 시작이 없을 때의 끝은 다른 창의 턴이다.
        complete_turn(&tracker, "other", "failed");
        tracker.client_message(r#"{"id":2,"method":"turn/start","params":{"threadId":"t1"}}"#);
        complete_turn(&tracker, "other", "failed");
        complete_turn(&tracker, "u1", "failed");
        assert!(ended.0.lock().unwrap().is_empty());
        tracker.upstream_message(r#"{"id":2,"result":{"turn":{"id":"u1","status":"inProgress"}}}"#);
        complete_turn(&tracker, "u1", "failed");
        let ended = ended.0.lock().unwrap();
        assert_eq!(ended.len(), 1);
        assert_eq!(
            (ended[0].2.as_str(), ended[0].3),
            ("u1", TurnEndOutcome::Failed)
        );
        assert!(tracker.lock_client_turns().early_ends.is_empty());
    }

    #[derive(Default)]
    struct Commands(Mutex<Vec<(String, crate::domain::pr_creation_offer::ObservedCommand)>>);

    impl crate::application::port::outbound::pr_creation_offer_port::ObservedCommandPort for Commands {
        fn command_completed(
            &self,
            folder: &str,
            command: crate::domain::pr_creation_offer::ObservedCommand,
        ) {
            self.0.lock().unwrap().push((folder.to_owned(), command));
        }
    }

    fn complete_item(tracker: &TurnActivityTracker, turn: &str, item: serde_json::Value) {
        tracker.upstream_message(
            &serde_json::json!({"method":"item/completed","params":{"threadId":"t1","turnId":turn,"item":item}})
                .to_string(),
        );
    }

    #[test]
    fn only_this_clients_pr_create_command_is_observed_and_never_answer_text() {
        let commands = Arc::new(Commands::default());
        let registry = Arc::new(
            TurnActivityRegistry::with_observed_turns(Arc::new(EndedTurns::default()))
                .with_observed_commands(commands.clone()),
        );
        let tracker = TurnActivityTracker::new(registry.clone().observe_connection());
        tracker.client_message(r#"{"id":1,"method":"thread/resume","params":{"threadId":"t1"}}"#);
        tracker.upstream_message(
            r#"{"id":1,"result":{"thread":{"id":"t1","cwd":"/repo","status":{"type":"idle"}}}}"#,
        );
        start_turn(&tracker, 2, "u1");
        let command = serde_json::json!({
            "type":"commandExecution","id":"exec-1","cwd":"/repo/app","status":"completed",
            "command":"/bin/zsh -lc 'gh pr create --fill'",
            "commandActions":[{"type":"unknown","command":"gh pr create --fill"}],
            "aggregatedOutput":"https://github.com/acme/project/pull/7\n","exitCode":0,
            "startedAtMs":1_000_000_u64,"completedAtMs":1_002_000_u64
        });
        // 다른 창이나 커널이 낸 턴의 같은 명령이다.
        complete_item(&tracker, "other-turn", command.clone());
        // 모델의 답 글에 있는 PR URL 은 증거가 아니다.
        complete_item(
            &tracker,
            "u1",
            serde_json::json!({"type":"agentMessage","id":"msg-1","text":"https://github.com/acme/project/pull/7"}),
        );
        assert!(commands.0.lock().unwrap().is_empty());
        complete_item(&tracker, "u1", command);
        let commands = commands.0.lock().unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, "/repo");
        assert_eq!(commands[0].1.cwd, "/repo/app");
        assert_eq!(commands[0].1.thread_id, "t1");
    }

    #[test]
    fn a_rejected_turn_start_is_not_a_client_turn() {
        let ended = Arc::new(EndedTurns::default());
        let (_registry, tracker) = subscribed_tracker(&ended);
        tracker.client_message(r#"{"id":2,"method":"turn/start","params":{"threadId":"t1"}}"#);
        tracker.upstream_message(r#"{"id":2,"error":{"code":-32600,"message":"busy"}}"#);
        complete_turn(&tracker, "u1", "failed");
        assert!(ended.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_one_off_read_does_not_seed_unobserved_turns_or_override_a_subscription() {
        let registry = Arc::new(TurnActivityRegistry::default());
        let tracker = TurnActivityTracker::new(registry.clone().observe_connection());
        tracker.client_message(r#"{"id":1,"method":"thread/resume","params":{"threadId":"live"}}"#);
        tracker.client_message(
            r#"{"id":2,"method":"thread/read","params":{"threadId":"unobserved"}}"#,
        );
        tracker.upstream_message(
            r#"{"id":2,"result":{"thread":{"id":"unobserved","cwd":"/other","status":{"type":"active"}}}}"#,
        );
        assert!(registry.running_folders().is_empty());
        tracker.upstream_message(
            r#"{"id":1,"result":{"thread":{"id":"live","cwd":"/repo","status":{"type":"active"}}}}"#,
        );
        assert_eq!(registry.running_folders(), ["/repo"]);
        tracker.client_message(r#"{"id":3,"method":"thread/read","params":{"threadId":"live"}}"#);
        tracker.upstream_message(
            r#"{"id":3,"result":{"thread":{"id":"live","cwd":"/repo","status":{"type":"idle"}}}}"#,
        );
        assert_eq!(registry.running_folders(), ["/repo"]);
        drop(tracker);
        assert!(registry.running_folders().is_empty());
    }
}
