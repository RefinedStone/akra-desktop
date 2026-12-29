//! Bind one intent to one durable driver request. Never retry turn/start on a lost reply.
//! The goal host reaches this state through `goal_executor.rs`.
use super::*;
use crate::application::port::goal_protocol::CapacityChange;
use crate::application::port::outbound::goal_port::RoomChanged;
use crate::domain::delegation::{AccountMatch, BackendState, ChatBackendStatus, TunnelReadiness};
use crate::domain::goal::{
    Activity, GoalConflict, GoalReadiness, Outcome, Room, Sample, ToolReceiptState,
};
use anyhow::{anyhow, ensure};
use sha2::{Digest, Sha256};

pub(super) struct GoalSubmission<'a> {
    pub(super) key: &'a str,
    pub(super) planning: bool,
    pub(super) input_hash: String,
}

fn input_hash(instruction: &str, planning: bool) -> String {
    let mut hash = Sha256::new();
    hash.update([u8::from(planning)]);
    hash.update(instruction.as_bytes());
    format!("{:x}", hash.finalize())
}

// Terminal refusal codes are emitted only before mark_send. The exact legacy
// error can be recovered too, but an identity failure after a send never can.
fn unsent_readiness(turn: &TurnRecord) -> Option<GoalReadiness> {
    if turn.send_started || turn.status != "failed" {
        return None;
    }
    let error = turn.error.as_deref()?;
    if error == "원래 목표 실행 계정 확인 실패 · 미전송" {
        return Some(GoalReadiness::AccountUnverified);
    }
    [
        GoalReadiness::LoginRequired,
        GoalReadiness::AccountMismatch,
        GoalReadiness::AccountUnverified,
        GoalReadiness::DriverUnavailable,
        GoalReadiness::Manual,
        GoalReadiness::Challenge,
    ]
    .into_iter()
    .find(|gate| error == format!("{} · 미전송 ({})", gate.reason(), gate.code()))
}

fn failed_outcome(turn: &TurnRecord) -> Outcome {
    use super::super::turn::{GOAL_CONVERSATION, GOAL_IDENTITY};

    let error = turn.error.as_deref().unwrap_or_default();
    if unsent_readiness(turn).is_some() {
        Outcome::NotSent
    } else if error.starts_with(GOAL_IDENTITY) {
        Outcome::Conflict(GoalConflict::Account)
    } else if error.starts_with(GOAL_CONVERSATION) {
        Outcome::Conflict(GoalConflict::Conversation)
    } else if !turn.send_started {
        Outcome::NotSent
    } else {
        Outcome::Failed
    }
}

fn confirmed_stop(message: &str) -> bool {
    message == "stopped by the user"
        || (message.starts_with("stopped by the user (") && message.ends_with(')'))
}

impl ChatgptShimState {
    /// A client or a Web Host can run or observe a turn.
    pub(in crate::adapter::outbound::chatgpt_shim) fn attached(&self) -> bool {
        !self.connections.is_empty() || self.has_web_owner()
    }

    fn has_web_owner(&self) -> bool {
        self.owner
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .and_then(|driver| driver.web_host_id())
            .is_some()
    }

    // A blank room may inherit a proven target. An existing conversation must
    // already have its own account evidence; never infer it from today's login.
    fn bind_owner_account(&mut self, thread: &str, hash: &str) -> Result<()> {
        let mut record = self
            .store
            .thread(thread)
            .ok_or_else(|| anyhow!("unknown goal room"))?
            .record
            .clone();
        ensure!(
            record
                .goal_account_hash
                .as_ref()
                .is_none_or(|saved| saved == hash)
                && record
                    .account_binding
                    .as_ref()
                    .is_none_or(|saved| saved == hash),
            GoalConflict::Account
        );
        ensure!(
            record.conversation_url.is_none()
                || record.account_binding.is_some()
                || record.goal_account_hash.is_some(),
            "unbound prior conversation"
        );
        if record.account_binding.is_none() || record.goal_account_hash.is_none() {
            record.account_binding = Some(hash.to_owned());
            record.goal_account_hash = Some(hash.to_owned());
            self.store.append(StoreRecord::Thread(record))?;
        }
        Ok(())
    }

    fn goal_connection(&self, thread: &str) -> Result<ConnectionId> {
        if let Some(id) = self
            .subscribers_of(thread)
            .into_iter()
            .next()
            .or_else(|| self.connections.keys().next().copied())
        {
            return Ok(id);
        }
        ensure!(self.may_dispatch(thread), "no bound Web Host for this goal");
        // Zero never subscribes or receives approvals, just like handle_runtime_request.
        Ok(0)
    }

    pub(crate) fn goal_readiness(
        &self,
        thread: &str,
        account: Option<&str>,
        status: &ChatBackendStatus,
    ) -> GoalReadiness {
        use GoalReadiness::*;
        let Some(t) = self.store.thread(thread) else {
            return AccountUnverified;
        };
        let tunnel = status.tunnel.as_ref();
        if tunnel.and_then(|t| t.readiness) == Some(TunnelReadiness::LoginRequired) {
            return LoginRequired;
        }
        if tunnel.and_then(|t| t.readiness) == Some(TunnelReadiness::Challenge) {
            return Challenge;
        }
        if status.status.state != BackendState::Ready {
            return DriverUnavailable;
        }
        if tunnel.and_then(|t| t.manual) == Some(true) {
            return Manual;
        }
        if status.account_match == AccountMatch::Mismatch {
            return AccountMismatch;
        }
        let Some(account) = account.filter(|id| !id.is_empty()) else {
            return AccountUnverified;
        };
        if status.account_match != AccountMatch::Match {
            return AccountUnverified;
        }
        let hash = format!("{:x}", Sha256::digest(account.as_bytes()));
        if [
            t.record.goal_account_hash.as_ref(),
            t.record.account_binding.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|saved| saved != &hash)
        {
            return AccountMismatch;
        }
        if t.record.conversation_url.is_some()
            && t.record.goal_account_hash.is_none()
            && t.record.account_binding.is_none()
        {
            return AccountUnverified;
        }
        Ready
    }

    pub(crate) fn goal_account_matches(&self, thread: &str, hash: &str) -> bool {
        self.store
            .thread(thread)
            .and_then(|t| t.record.goal_account_hash.as_deref())
            == Some(hash)
    }

    pub fn pin_goal_account(&mut self, thread: &str, hash: &str) -> Result<()> {
        let mut record = self
            .store
            .thread(thread)
            .ok_or_else(|| anyhow!("대화 기록 없음"))?
            .record
            .clone();
        if let Some(saved) = record.goal_account_hash {
            ensure!(saved == hash, GoalConflict::Account);
            return Ok(());
        }
        record.goal_account_hash = Some(hash.to_owned());
        self.store.append(StoreRecord::Thread(record))?;
        Ok(())
    }
    pub(crate) fn goal_activity(&mut self, turn_id: &str) -> Option<&mut Activity> {
        if !turn_id.starts_with("goal-") {
            return None;
        }
        if self.activity.len() >= 128 && !self.activity.contains_key(turn_id) {
            self.activity.retain(|id, _| {
                self.store
                    .threads()
                    .iter()
                    .any(|t| t.turns.last().is_some_and(|last| last.record.id == *id))
            });
        }
        Some(self.activity.entry(turn_id.to_owned()).or_default())
    }
}

impl ChatgptShimState {
    /// Pins a new plan to the verified account and reads the room it will use.
    pub fn plan_room(&mut self, thread: &str, owner: &str) -> Result<Room> {
        self.room(thread)?;
        self.bind_owner_account(thread, owner)?;
        self.room(thread)
    }

    pub fn may_dispatch(&self, thread: &str) -> bool {
        !self.connections.is_empty()
            || (self.has_web_owner()
                && self.store.thread(thread).is_some_and(|t| {
                    t.record.goal_account_hash.is_some()
                        && (t.record.client_request.is_some()
                            || t.record.account_binding == t.record.goal_account_hash)
                }))
    }

    pub fn host_evidence(
        &self,
        intent: &crate::domain::goal::ExecutionIntent,
    ) -> crate::domain::goal::HostEvidence {
        let tools = self
            .store
            .thread(&intent.thread)
            .and_then(|t| self.resumed_tools(&t.record));
        super::super::admission::evidence(
            tools
                .as_ref()
                .and_then(|t| t.observation_directory.as_deref()),
            intent,
        )
    }
    pub fn capacity(&self, thread: &str, now: i64) -> Value {
        let tools = self
            .store
            .thread(thread)
            .and_then(|t| self.resumed_tools(&t.record));
        super::super::admission::capacity::inspect(
            tools
                .as_ref()
                .and_then(|s| s.observation_directory.as_deref()),
            thread,
            now,
        )
    }
    pub fn configure_capacity(&self, thread: &str, command: &CapacityChange) -> Result<()> {
        let tools = self
            .store
            .thread(thread)
            .and_then(|t| self.resumed_tools(&t.record));
        let dir = tools
            .as_ref()
            .and_then(|s| s.observation_directory.as_deref())
            .ok_or_else(|| anyhow!("로컬 호스트 확인 필요"))?;
        super::super::admission::capacity::change(dir, command)
    }
    pub fn allocation_ready(&self, thread: &str, recovery: bool) -> bool {
        let Some(t) = self.store.thread(thread) else {
            return true;
        };
        let tools = self.resumed_tools(&t.record);
        let directory = tools
            .as_ref()
            .and_then(|s| s.observation_directory.as_deref());
        super::super::admission::ready(directory, recovery, thread)
    }
    pub fn room_exhausted(&self, thread: &str, key: &str) -> bool {
        self.store.thread(thread).and_then(|t|t.turns.last()).is_some_and(|turn|{
            let r=&turn.record;
            r.id==key && !r.send_started && r.status=="failed" &&
            matches!(r.error.as_deref(),Some("the ChatGPT page did not send the message (chat_conversation_length)" |
                "the ChatGPT page did not send the message (chat_conversation_read_only)"))
        })
    }
    pub fn open_successor(&mut self, from: &str, key: &str) -> Result<String> {
        let old = self
            .store
            .thread(from)
            .ok_or_else(|| anyhow!("기존 방 기록 없음"))?;
        let id = old.record.tool_host.as_ref().map(|h| h.id.clone());
        let model = old
            .turns
            .iter()
            .rev()
            .find_map(|turn| turn.record.driver_input.clone())
            .or_else(|| old.record.initial_model.clone());
        let request = format!("handoff-{:x}", Sha256::digest(key));
        let params = json!({"akraToolHost":id,"cwd":old.record.cwd,"requestKey":request});
        let conn = self.goal_connection(from)?;
        let room = self
            .start_scoped_thread(conn, &params, &mut vec![], None, model)
            .map_err(|e| anyhow!(e.message))?;
        room["thread"]["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("새 방 식별자 없음"))
    }
    pub fn transfer(&mut self, from: &str, to: &str) -> Result<()> {
        let old = self
            .store
            .thread(from)
            .ok_or_else(|| anyhow!("이전 방 기록 없음"))?;
        let new = self
            .store
            .thread(to)
            .ok_or_else(|| anyhow!("대상 방 기록 없음"))?;
        ensure!(
            old.record.tool_host == new.record.tool_host
                && new.record.conversation_url.is_none()
                && new.turns.is_empty(),
            "동일 호스트의 새 대화가 필요합니다."
        );
        let saved = old
            .record
            .goal_account_hash
            .clone()
            .ok_or_else(|| anyhow!("기존 실행 계정 미확인"))?;
        ensure!(
            old.record
                .account_binding
                .as_ref()
                .is_none_or(|bound| bound == &saved),
            GoalConflict::Account
        );
        // Persist both pins in a single Thread record before reconciliation can
        // observe Ready. Dispatch still rechecks the live owner, account and room.
        self.bind_owner_account(to, &saved)
    }
    pub fn room(&self, thread: &str) -> Result<Room> {
        let t = self
            .store
            .thread(thread)
            .ok_or_else(|| anyhow!("대화방을 찾을 수 없습니다."))?;
        self.turn_tools(&t.record)
            .map_err(|_| GoalConflict::ToolHost)?;
        let target = t.record.tool_host.as_ref();
        let host = target
            .map(|h| h.name.clone())
            .unwrap_or_else(|| "도구 없음".into());
        let busy = self
            .store
            .threads()
            .iter()
            .flat_map(|t| &t.turns)
            .any(|r| r.record.status == "inProgress");
        let identity = t.record.goal_account_hash.as_ref().map(|hash| {
            crate::domain::goal_orchestration::model::ExecutionTarget {
                account_id: hash.clone(),
                profile_id: self.home.clone(),
                tool_host_id: target.map_or_else(|| "no-tools".into(), |h| h.id.clone()),
                connector_id: target.map(|h| h.app_id.clone()),
                thread_id: thread.to_owned(),
                conversation_id: t.record.conversation_url.clone(),
            }
        });
        Ok(Room {
            target: identity,
            thread_id: thread.to_owned(),
            host,
            cwd: t.record.cwd.clone(),
            remote: target.is_none_or(|h| h.location == "remote"),
            last: t.turns.last().map(|v| v.record.id.clone()),
            busy,
            backend: format!(
                "chatgpt-poc · {}",
                self.models.model_id(
                    t.turns
                        .iter()
                        .rev()
                        .find_map(|t| t.record.driver_input.as_ref())
                        .or(t.record.initial_model.as_ref())
                )
            ),
        })
    }
    pub fn submit(
        &mut self,
        thread: &str,
        key: &str,
        instruction: &str,
        planning: bool,
    ) -> Result<()> {
        ensure!(
            key.starts_with("goal-") && !instruction.is_empty(),
            "유효하지 않은 작업 요청"
        );
        let input_hash = input_hash(instruction, planning);
        if let Some(existing) = self
            .store
            .threads()
            .iter()
            .flat_map(|t| &t.turns)
            .find(|t| t.record.id == key)
        {
            let same_input = match existing.record.goal_input_hash.as_deref() {
                Some(saved) => saved == input_hash,
                // Older stores only retain the message item. An absent item supplies no proof.
                None => existing
                    .items
                    .first()
                    .is_some_and(|item| item["content"][0]["text"] == instruction),
            };
            ensure!(
                existing.record.thread_id == thread && same_input,
                "같은 요청 키의 방이나 입력이 다릅니다."
            );
            return Ok(());
        }
        ensure!(!self.room(thread)?.busy, "다른 작업이 진행 중입니다.");
        let conn = self.goal_connection(thread)?;
        let params = json!({"threadId":thread,"input":[{"type":"text","text":instruction,"text_elements":[]}]});
        let mut notifications = Vec::new();
        let goal = GoalSubmission {
            key,
            planning,
            input_hash,
        };
        self.start_turn(conn, &params, &mut notifications, Some(goal))
            .map_err(|e| anyhow!(e.message))?;
        for (id, msg) in notifications {
            self.broadcast(&id, &msg);
        }
        Ok(())
    }
    /// The last check before a goal turn is stored. A person's turn takes the same lock.
    pub fn submit_from(
        &mut self,
        room: &Room,
        key: &str,
        instruction: &str,
        planning: bool,
    ) -> Result<()> {
        let stored = self
            .store
            .threads()
            .iter()
            .any(|thread| thread.turns.iter().any(|turn| turn.record.id == key));
        if !stored {
            let now = self.room(&room.thread_id)?;
            ensure!(!now.busy && now.last == room.last, RoomChanged);
        }
        self.submit(&room.thread_id, key, instruction, planning)
    }
    pub fn submit_execution(
        &mut self,
        room: &Room,
        intent: &crate::domain::goal::ExecutionIntent,
        text: &str,
    ) -> Result<()> {
        let now = self.room(&intent.thread)?;
        ensure!(
            now.target == intent.target && now.cwd == intent.scope,
            "실행 대상 변경"
        );
        self.submit_from(room, &intent.request, text, false)?;
        if let Some(turn) = self
            .started
            .iter_mut()
            .find(|turn| turn.turn_id == intent.request)
        {
            ensure!(
                turn.execution.as_ref().is_none_or(|old| old == intent),
                "실행권 충돌"
            );
            turn.execution = Some(intent.clone());
        }
        Ok(())
    }
    pub fn sample(&self, thread: &str, key: &str, now: i64) -> Sample {
        let unknown = |state| Sample {
            state,
            activity: Activity::default(),
        };
        let Some(t) = self.store.thread(thread) else {
            return unknown(Outcome::Missing);
        };
        let Some(turn) = t.turns.iter().find(|x| x.record.id == key) else {
            return unknown(Outcome::Missing);
        };
        if t.turns.last().is_none_or(|x| x.record.id != key) {
            return unknown(Outcome::Conflict(GoalConflict::RecentTurn));
        }
        if self.turn_tools(&t.record).is_err() {
            return unknown(Outcome::Conflict(GoalConflict::ToolHost));
        }
        let mut activity: Activity = self.activity.get(key).cloned().unwrap_or_default();
        if activity.terminal_write_failed {
            return Sample {
                state: Outcome::Failed,
                activity,
            };
        }
        let state = match turn.record.status.as_str() {
            "inProgress" => Outcome::Live,
            "interrupted"
                if turn.record.stop_requested
                    && turn.record.error.as_deref().is_some_and(confirmed_stop) =>
            {
                Outcome::Stopped
            }
            "completed" if t.record.conversation_url.is_some() => {
                match turn
                    .items
                    .iter()
                    .rev()
                    .find(|v| v["type"] == "agentMessage")
                {
                    Some(v) => Outcome::Complete {
                        answer: v["text"].as_str().unwrap_or_default().to_owned(),
                        exact: v["akraAnswerSource"] == "conversationRecord",
                    },
                    None => Outcome::Missing,
                }
            }
            "interrupted" if turn.record.stop_requested && !turn.record.send_started => {
                Outcome::NotSent
            }
            "interrupted" if turn.record.stop_requested => Outcome::StopUnknown,
            "failed"
                if turn.record.error.as_deref().is_some_and(|e| {
                    e.starts_with("the Desktop driver has no record of this send")
                }) =>
            {
                Outcome::DriverMissing
            }
            "failed" if turn.items.iter().any(|item| item["type"] == "agentMessage") => {
                Outcome::Failed
            }
            "failed" => failed_outcome(&turn.record),
            _ => Outcome::Failed,
        };
        // The terminal no-send receipt survives Desktop/Gateway restart.
        // Only the driver's exact draft refusal is interpreted as a draft.
        if state == Outcome::NotSent
            && turn.record.error.as_deref().is_some_and(|error| {
                error.starts_with(
                    "the ChatGPT page did not send the message (chat_previous_draft_present)",
                )
            })
        {
            activity.draft = Some(true);
        }
        if state == Outcome::NotSent {
            activity.readiness_refusal = unsent_readiness(&turn.record);
        }
        activity.send_started_at = turn.record.send_started_at_ms;
        use ToolReceiptState::*;
        let tools = self.resumed_tools(&t.record);
        let directory = tools
            .as_ref()
            .and_then(|s| s.observation_directory.as_deref());
        let exact_page =
            activity.account_match == AccountMatch::Match && activity.room_match == Some(true);
        let bound = activity.page_bound || matches!(state, Outcome::Complete { exact: true, .. });
        if !exact_page {
            activity.progress_at = None;
        }
        let unavailable = super::super::observation::ReceiptActivity::unavailable;
        let reading = match (
            &t.record.tool_host,
            directory,
            turn.record.send_started_at_ms,
        ) {
            (None, _, _) => unavailable(NoToolHost),
            (Some(host), _, _) if host.location == "remote" => unavailable(RemoteUnsupported),
            (_, None, _) => unavailable(NotConfigured),
            (_, Some(directory), Some(since)) if bound && since <= now => self
                .observation
                .borrow_mut()
                .activity(directory, thread, since, now, key),
            _ => unavailable(UnboundTurn),
        };
        activity.tool_receipt = reading.receipt;
        activity.available = reading.receipt.state == LocalAdvisory;
        activity.terminal = reading.terminal;
        activity.calls = reading.calls;
        activity.tool_at = reading.tool_at;
        activity.response_at = reading.response_at;
        activity.pending = reading.pending;
        activity.running = reading.running;
        Sample { state, activity }
    }
    pub fn model_fallback(&self, thread: &str) -> Option<String> {
        self.store
            .thread(thread)
            .filter(|t| t.refused_model_choice())
            .map(|_| format!("chatgpt-poc · {}", super::super::model::PAGE_MODEL_ID))
    }
    pub fn stop(&mut self, thread: &str, key: &str) -> Result<()> {
        self.request_stop(&json!({"threadId":thread,"turnId":key}))
            .map_err(|e| anyhow!(e.message))?;
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod paired_origin_fixture;

#[test]
fn plan40_handoff_keeps_page_model_and_reuses_the_same_empty_thread() {
    let path = std::env::temp_dir().join(new_id("room-model"));
    let mut host = ChatgptShimState::open(&path).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let conn = host.connect(tx);
    let session = host
        .start_scoped_thread(
            conn,
            &json!({}),
            &mut vec![],
            None,
            Some(ChatgptModelCatalog::page_input()),
        )
        .unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(session["model"], "chatgpt-page");
    let from = session["thread"]["id"].as_str().unwrap();
    let next = host.open_successor(from, "handoff-key").unwrap();
    assert_eq!(
        host.room(&next).unwrap().backend,
        host.room(from).unwrap().backend
    );
    assert!(host.room(&next).unwrap().backend.contains("chatgpt-page"));
    drop(host);
    let mut host = ChatgptShimState::open(&path).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    host.connect(tx);
    assert_eq!(host.open_successor(from, "handoff-key").unwrap(), next);
    host.submit(&next, "goal-first", "continue", false).unwrap();
    assert_eq!(
        host.started.last().unwrap().driver_input,
        Some(ChatgptModelCatalog::page_input())
    );
    drop(host);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_goal_turn_is_not_stored_when_the_room_moved_after_the_goal_read_it() {
    let path = std::env::temp_dir().join(new_id("goal-room-moved"));
    let mut host = ChatgptShimState::open(&path).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let conn = host.connect(tx);
    let started = host
        .start_thread(conn, &json!({}), &mut vec![])
        .ok()
        .unwrap();
    let id = started["thread"]["id"].as_str().unwrap();
    let read = host.room(id).unwrap();
    // A person's turn comes between the read and the send.
    host.submit(id, "goal-manual", "hello", false).unwrap();
    let manual = host.take_started().pop().unwrap();
    let refused = |host: &mut ChatgptShimState, room: &Room| {
        host.submit_from(room, "goal-one", "step", false)
            .unwrap_err()
            .is::<RoomChanged>()
    };
    assert!(refused(&mut host, &read), "the room is busy");
    let (woken, wakes) = std::sync::mpsc::channel();
    host.wake_goals = Some(Box::new(move || {
        let _ = woken.send(());
    }));
    host.end_turn(&manual, "completed", None);
    assert!(wakes.try_recv().is_ok(), "the goal host looks again");
    assert!(refused(&mut host, &read), "the last request moved");
    assert!(host.take_started().is_empty());

    let read = host.room(id).unwrap();
    host.submit_from(&read, "goal-one", "step", false).unwrap();
    // A repeated request finds its stored turn, although the room now moved because of it.
    host.submit_from(&read, "goal-one", "step", false).unwrap();
    assert_eq!(host.take_started().len(), 1);
    drop(host);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn plan40_intent_survives_response_loss_and_rejects_conflicting_replay() {
    for failed_message_write in [false, true] {
        let path = std::env::temp_dir().join(new_id("plan40-intent"));
        let mut host = ChatgptShimState::open(&path).unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let conn = host.connect(tx);
        let t = host
            .start_thread(conn, &json!({}), &mut vec![])
            .ok()
            .unwrap();
        let id = t["thread"]["id"].as_str().unwrap();
        if failed_message_write {
            // The turn ID and its fingerprint survive even though the user item does not.
            host.fail_append_after(1);
        }
        host.submit(id, "goal-key", "do one", false).unwrap();
        host.submit(id, "goal-key", "do one", false).unwrap();
        assert_eq!(host.started.len(), usize::from(!failed_message_write));
        drop(host);

        let mut reopened = ChatgptShimState::open(&path).unwrap();
        reopened.submit(id, "goal-key", "do one", false).unwrap();
        assert!(reopened.submit(id, "goal-key", "other", false).is_err());
        assert!(reopened.submit(id, "goal-key", "do one", true).is_err());
        assert!(
            reopened
                .submit("other-room", "goal-key", "do one", false)
                .is_err()
        );
        assert!(reopened.started.is_empty());
        assert_eq!(
            reopened.unfinished_turns().len(),
            usize::from(!failed_message_write)
        );
        let state = if failed_message_write {
            Outcome::NotSent
        } else {
            Outcome::Live
        };
        assert_eq!(reopened.sample(id, "goal-key", 0).state, state);

        let mut record = reopened.store.thread(id).unwrap().record.clone();
        record.tool_host_recorded = false;
        reopened.store.append(StoreRecord::Thread(record)).unwrap();
        assert_eq!(
            reopened.sample(id, "goal-key", 0).state,
            Outcome::Conflict(GoalConflict::ToolHost)
        );
        assert!(reopened.room(id).unwrap_err().is::<GoalConflict>());
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[cfg(any(test, feature = "test-support"))]
impl super::super::ChatgptShimGatewayUpstream {
    // Keep the private shim state here. Composition can drive it only through the executor port.
    pub fn with_persisted_dom_goal(
        check: impl FnOnce(
            &mut dyn crate::application::port::outbound::goal_port::GoalExecutorPort,
            &Path,
            &str,
            &str,
            i64,
        ),
    ) {
        use crate::application::port::outbound::goal_port::GoalExecutionPort;
        let path =
            crate::test_utils::platform_safe_temp_dir().join(new_id("goal-dom-human-boundary"));
        let shim = super::super::test_support::open_shim(&path);
        let mut host = shim.upstream.state.lock().unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let conn = host.connect(tx);
        let thread = host
            .start_thread(conn, &json!({}), &mut vec![])
            .ok()
            .expect("create a synthetic no-tools room");
        let id = thread["thread"]["id"].as_str().unwrap();
        let key = "goal-parked-1";
        host.pin_goal_account(id, "fixture-account").unwrap();
        host.submit(id, key, "test", false).unwrap();
        let pending = host.started.pop().unwrap();
        host.mark_send(id, key, true, None).unwrap();
        host.remember_conversation(
            id,
            "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc",
        )
        .unwrap();
        let result = json!({"taskId":"T1","status":"done","processesFinished":true,
            "checkpoint":{"needsUser":true,"question":"Expand scope?"}})
        .to_string();
        let mut answer = wire::agent_message("answer", &result);
        answer["akraAnswerSource"] = json!("dom");
        host.add_item(id, key, &answer).unwrap();
        host.end_turn(&pending, "completed", None);
        let now = chrono::Utc::now().timestamp_millis();
        let a = host.goal_activity(key).unwrap();
        a.account_match = AccountMatch::Match;
        a.room_match = Some(true);
        a.observed_at = now;
        a.marker_observed_at = Some(now);
        let sample = host.sample(id, key, now);
        assert_eq!(
            sample.state,
            Outcome::Complete {
                answer: result,
                exact: false
            }
        );
        assert_eq!(sample.activity.calls, 0);
        assert_eq!(
            sample.activity.tool_receipt.state,
            ToolReceiptState::NoToolHost
        );

        drop(host);
        check(shim.upstream.executor(None).as_mut(), &path, id, key, now);
        assert!(shim.upstream.state.lock().unwrap().started.is_empty());
        assert!(shim.driver.submits().is_empty());
        drop(shim);
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn plan40_failed_terminal_write_keeps_the_old_attempt_unconfirmed() {
    let path = std::env::temp_dir().join(new_id("plan40-terminal-write"));
    let mut host = ChatgptShimState::open(&path).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let conn = host.connect(tx);
    let thread = host
        .start_thread(conn, &json!({}), &mut vec![])
        .ok()
        .unwrap();
    let id = thread["thread"]["id"].as_str().unwrap();
    host.submit(id, "goal-key", "do one", false).unwrap();
    let pending = host.started.pop().unwrap();
    let mut stored = host.store.thread(id).unwrap().record.clone();
    stored.conversation_url = Some("https://chatgpt.com/c/goal-room".into());
    host.store.append(StoreRecord::Thread(stored)).unwrap();
    let mut answer = wire::agent_message("answer", "finished");
    answer["akraAnswerSource"] = json!("conversationRecord");
    host.add_item(id, "goal-key", &answer).unwrap();
    host.fail_append_after(0);
    host.end_turn(&pending, "completed", None);
    let sample = host.sample(id, "goal-key", 0);
    assert_eq!(sample.state, Outcome::Failed);
    assert!(sample.activity.terminal_write_failed);
    drop(host);

    let reopened = ChatgptShimState::open(&path).unwrap();
    assert_eq!(reopened.sample(id, "goal-key", 0).state, Outcome::Live);
    drop(reopened);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn plan40_stop_accepts_approval_history_but_not_an_unconfirmed_stop() {
    assert!(confirmed_stop("stopped by the user"));
    assert!(confirmed_stop(
        "stopped by the user (one approval; second approval)"
    ));
    assert!(!confirmed_stop("the page did not confirm the stop"));
    assert!(!confirmed_stop(
        "stopped by the user; the answer was not published"
    ));
}

#[test]
fn plan40_retry_anchors_to_last_sent_turn_not_the_failed_unsent_attempt() {
    let path = std::env::temp_dir().join(new_id("plan40-retry-anchor"));
    let mut host = ChatgptShimState::open(&path).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let conn = host.connect(tx);
    let thread = host
        .start_thread(conn, &json!({}), &mut vec![])
        .ok()
        .unwrap();
    let id = thread["thread"]["id"].as_str().unwrap();
    host.submit(id, "goal-plan", "plan", true).unwrap();
    let plan = host.started.pop().unwrap();
    host.mark_send(id, "goal-plan", true, None).unwrap();
    host.remember_conversation(
        id,
        "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc",
    )
    .unwrap();
    host.add_item(
        id,
        "goal-plan",
        &wire::agent_message("answer", "plan result"),
    )
    .unwrap();
    host.end_turn(&plan, "completed", None);
    host.submit(id, "goal-first", "task one", false).unwrap();
    let failed = host.started.pop().unwrap();
    assert_eq!(failed.previous_goal_turn.as_deref(), Some("goal-plan"));
    host.end_turn(&failed, "failed", Some("not sent".into()));
    assert_eq!(host.sample(id, "goal-first", 0).state, Outcome::NotSent);
    host.submit(id, "goal-retry", "task one", false).unwrap();
    let retry = host.started.pop().unwrap();
    assert_eq!(retry.previous_goal_turn.as_deref(), Some("goal-plan"));
    // An unknown send or a real response can never be skipped.
    host.mark_send(id, "goal-retry", true, None).unwrap();
    host.end_turn(&retry, "failed", Some("send unknown".into()));
    host.submit(id, "goal-next", "next", false).unwrap();
    assert_eq!(
        host.started.pop().unwrap().previous_goal_turn.as_deref(),
        Some("goal-retry")
    );
    drop(host);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_stop_before_the_send_is_not_an_unknown_stop() {
    let path = std::env::temp_dir().join(new_id("goal-early-stop"));
    let mut host = ChatgptShimState::open(&path).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let conn = host.connect(tx);
    let thread = host
        .start_thread(conn, &json!({}), &mut vec![])
        .ok()
        .unwrap();
    let id = thread["thread"]["id"].as_str().unwrap();
    for (key, sent, expected, previous) in [
        ("goal-early", false, Outcome::NotSent, None),
        ("goal-late", true, Outcome::StopUnknown, None),
        ("goal-next", false, Outcome::NotSent, Some("goal-late")),
    ] {
        host.submit(id, key, "step", false).unwrap();
        let pending = host.started.pop().unwrap();
        // The page has no marker of a turn that was never sent.
        assert_eq!(pending.previous_goal_turn.as_deref(), previous, "{key}");
        if sent {
            host.mark_send(id, key, true, None).unwrap();
            let url = "https://chatgpt.com/c/12345678-1234-1234-1234-123456789abc";
            host.remember_conversation(id, url).unwrap();
        }
        host.stop(id, key).unwrap();
        let ended = "stopped before sending. Nothing was sent.";
        host.end_turn(&pending, "interrupted", Some(ended.into()));
        assert_eq!(host.sample(id, key, 0).state, expected);
    }
    drop(host);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn plan40_legacy_identity_refusal_is_recoverable_only_when_proven_unsent() {
    let path = std::env::temp_dir().join(new_id("plan40-login-recovery"));
    let mut host = ChatgptShimState::open(&path).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let conn = host.connect(tx);
    let thread = host
        .start_thread(conn, &json!({}), &mut vec![])
        .ok()
        .unwrap();
    let id = thread["thread"]["id"].as_str().unwrap();
    for (key, sent, error, expected) in [
        (
            "goal-legacy",
            false,
            "원래 목표 실행 계정 확인 실패 · 미전송".to_owned(),
            Outcome::NotSent,
        ),
        (
            "goal-login",
            false,
            format!(
                "{} · 미전송 ({})",
                GoalReadiness::LoginRequired.reason(),
                GoalReadiness::LoginRequired.code()
            ),
            Outcome::NotSent,
        ),
        (
            "goal-unknown-send",
            true,
            "원래 목표 실행 계정 확인 실패".to_owned(),
            Outcome::Conflict(GoalConflict::Account),
        ),
    ] {
        host.submit(id, key, "plan", true).unwrap();
        let pending = host.started.pop().unwrap();
        if sent {
            host.mark_send(id, key, true, None).unwrap();
        }
        host.end_turn(&pending, "failed", Some(error));
        let sample = host.sample(id, key, 0);
        assert_eq!(sample.state, expected);
        let gate = if key == "goal-legacy" {
            Some(GoalReadiness::AccountUnverified)
        } else if key == "goal-login" {
            Some(GoalReadiness::LoginRequired)
        } else {
            None
        };
        assert_eq!(sample.activity.readiness_refusal, gate);
    }
    drop(host);
    std::fs::remove_dir_all(path).unwrap();
}
