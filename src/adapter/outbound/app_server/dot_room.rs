//! plan 43 P1d: `dot_room` 위임 백엔드이다. 봉투를 dot 의 메시지 방에 보내고, 방과 activity 를 다시 읽어
//! `dot_room_judge` 로 판정한다 (§5.2). 위임 coordinator 가 `dot_room` 시도에 부른다.
//!
//! 보내기 바로 전에 제출 때 묶은 값(`Dispatch::dot`)을 지금 정책과 견주고, 보낼 자격 증명의 계정을 견준다 (§5.4.1).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::DateTime;
use futures_util::future::BoxFuture;
use sha2::{Digest, Sha256};

use super::cloud_dots::MAX_MESSAGE_CHARS;
use super::dot_room_judge::{DotAttempt, judge, topics_to_read};
use crate::application::port::outbound::agent_backend_port::{
    AgentBackendPort, BackendHealth, Dispatch, Observation,
};
use crate::application::port::outbound::dots_port::{
    DotAccountMismatch, DotActivityItem, DotLiveListener, DotMessage, DotSummary, DotsPort,
};
use crate::domain::delegation::policy::{DOT_BACKEND_DISABLED, DotRoute};
use crate::domain::delegation::usage::{UsageChange, UsageReading, usage_change};
use crate::domain::delegation::{BackendState, BackendStatus, Delivery, DotSettings, Phase};

/// 방과 activity 를 다시 읽는 가장 짧은 간격이다. kernel 은 2초마다 `observe` 를 부른다. dot 이 턴을 마쳤다는 실시간
/// 상태가 오면 간격을 기다리지 않는다 (`watch`).
const READ_EVERY_MS: i64 = 20_000;
/// 로컬 시계와 서비스 시계의 차이를 견디는 폭이다. topic 은 보낸 시각보다 이만큼 앞서 움직인 것부터 읽는다.
const CLOCK_SLACK_MS: i64 = 60_000;
// 한 번 읽기에서 방은 20쪽(600개), topic 은 5쪽까지 넘긴다. 넘치면 완료를 정하지 않고 다음 `observe` 에서 이어 읽는다.
const MAX_MESSAGE_PAGES: usize = 20;
const MAX_TOPIC_PAGES: usize = 5;
/// 재시작 뒤 첫 관찰과 마감 때의 관찰이 방의 live 상태를 기다리는 가장 긴 시간이다. 서비스는 구독하자마자 지금 상태를
/// 보낸다 (2026-11-14 실측: 1 초 안).
const LIVE_STATE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// 지금 정책의 `dot_room` 경로 값이다. 꺼졌거나 확인하지 못하면 없다. 정책 파일과 자격 증명을 읽는다.
pub(crate) type CurrentDotRoute = Arc<dyn Fn() -> Option<DotRoute> + Send + Sync>;
/// 로컬 app-server 의 계정 사용량 읽기이다 (§5.5). 읽지 못하면 없다.
pub(crate) type UsageReader = Arc<dyn Fn() -> Option<UsageReading> + Send + Sync>;

pub(crate) struct DotRoomBackend {
    dots: Arc<dyn DotsPort>,
    current: CurrentDotRoute,
    usage: UsageReader,
    /// 관찰 마감이다 (ms, §5.2.1 `attention_grace`).
    attention_grace_ms: i64,
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    attempts: Mutex<HashMap<String, AttemptRecord>>,
    /// 시도가 있는 방의 실시간 상태 구독이다. dot 이 답을 다 만들면 다음 `observe` 가 간격을 기다리지 않고 읽는다.
    watches: Mutex<HashMap<String, Box<dyn Send>>>,
    /// 실시간 신호가 다시 읽으라고 한 방이다. 기록과 따로 둔다: 읽는 도중 온 신호를 늦게 끝난 읽기가 지우지 않는다.
    stale_rooms: Arc<Mutex<HashSet<String>>>,
    /// 방마다 마지막 live 상태이다: 지금 턴이 정상으로 끝났으면 그 턴의 시작 시각 (ms, 서비스 시계), 아니면 `None`.
    /// 열쇠가 없으면 아직 상태를 받지 못했거나 통로가 끊겼다. 완료 판정이 쓴다 (§5.2.1).
    live_turns: Arc<Mutex<HashMap<String, Option<i64>>>>,
    /// 마지막 상태 확인이다. 줄에서 기다리는 작업이 2초마다 dots 목록을 묻지 않게 한다.
    health: Mutex<Option<HealthCheck>>,
    /// 보내기와 읽기를 차례로 한다. 같은 시도를 두 번 보내거나, 늦게 돌아온 읽기가 새 기록을 덮지 않는다.
    // shortcut: 모든 시도가 한 줄로 선다. `max_running = 1` 이라 충분하다 (§5.4). 늘리면 시도마다 나눈다.
    serial: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct HealthCheck {
    at: i64,
    dot_id: String,
    problem: Option<&'static str>,
    /// dot 의 이름이다. Desktop 의 dot 줄이 보인다.
    name: Option<String>,
}

/// 시도 하나의 기억이다. 재시작하면 잃는다: 그때는 방에서 `request_id` 로 봉투를 다시 찾는다.
#[derive(Clone)]
struct AttemptRecord {
    dot_id: String,
    room_id: String,
    /// 보내기 응답이나 방 읽기로 확인한 봉투 메시지 id 이다. 없으면 보냈는지 아직 모른다.
    envelope_id: Option<String>,
    /// 봉투의 서비스 시각이다 (ms). 이 시각 뒤에 시작한 턴만 이 봉투의 턴이다. 모르면 끝을 정하지 않는다.
    envelope_at: Option<i64>,
    sent_at_ms: i64,
    /// 작업 마감이다. 지나면 앞 읽기를 다시 쓰지 않고 방을 읽는다. 재시작 뒤의 기록은 모른다: 첫 관찰이 어차피 읽는다.
    deadline_ms: Option<i64>,
    delivery: Delivery,
    phase: Phase,
    reason: Option<&'static str>,
    // shortcut: 재시작하면 `needs_attention` 시작 시각을 잃고 새로 센다 (§5.2.1: 보류가 늦어질 뿐이다). 장부에 두는
    // 것은 kernel 연결 때 한다.
    attention_since: Option<i64>,
    read_at: Option<i64>,
    /// 지금까지 읽은 봉투 뒤 메시지이다. 다음 읽기는 `after` 뒤부터 이어 읽는다.
    messages: Vec<DotMessage>,
    after: Option<String>,
    result: Option<String>,
    /// 보내기 바로 전에 읽은 계정 사용량이다 (§5.5). 재시작하면 잃는다: 그 시도의 변화는 모름이다.
    usage_before: Option<UsageReading>,
}

impl AttemptRecord {
    fn new(dot_id: String, room_id: String, sent_at_ms: i64) -> Self {
        Self {
            dot_id,
            room_id,
            envelope_id: None,
            envelope_at: None,
            sent_at_ms,
            deadline_ms: None,
            delivery: Delivery::Uncertain,
            phase: Phase::Working,
            reason: None,
            attention_since: None,
            read_at: None,
            messages: Vec::new(),
            after: None,
            result: None,
            usage_before: None,
        }
    }

    fn observation(&self) -> Observation {
        observation(self.delivery, self.phase, self.reason)
    }
}

/// 한 번 읽은 방과 activity 이다.
struct Reading {
    /// 이번에 새로 읽은 메시지이다.
    messages: Vec<DotMessage>,
    dot_member_ids: Vec<String>,
    items: Vec<DotActivityItem>,
    /// 다음 읽기를 시작할 메시지 id 이다.
    after: String,
    /// 쪽 상한에 닿지 않고 끝까지 읽었다.
    complete: bool,
}

impl DotRoomBackend {
    pub(crate) fn new(
        dots: Arc<dyn DotsPort>,
        current: CurrentDotRoute,
        usage: UsageReader,
        attention_grace_ms: i64,
        now: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        Self {
            dots,
            current,
            usage,
            attention_grace_ms,
            now,
            attempts: Mutex::new(HashMap::new()),
            watches: Mutex::new(HashMap::new()),
            stale_rooms: Arc::new(Mutex::new(HashSet::new())),
            live_turns: Arc::new(Mutex::new(HashMap::new())),
            health: Mutex::new(None),
            serial: tokio::sync::Mutex::new(()),
        }
    }

    /// `DotsPort` 는 curl 을 기다린다. 비동기 실행기를 막지 않도록 따로 돌린다.
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&dyn DotsPort) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let dots = self.dots.clone();
        tokio::task::spawn_blocking(move || work(dots.as_ref()))
            .await
            .context("the dots request stopped")?
    }

    async fn list_dots(&self) -> Result<Vec<DotSummary>> {
        self.run(|dots| dots.list_dots()).await
    }

    async fn current_route(&self) -> Option<DotRoute> {
        let current = self.current.clone();
        tokio::task::spawn_blocking(move || current())
            .await
            .ok()
            .flatten()
    }

    async fn read_usage(&self) -> Option<UsageReading> {
        let usage = self.usage.clone();
        tokio::task::spawn_blocking(move || usage())
            .await
            .ok()
            .flatten()
    }

    async fn send(
        &self,
        attempt_id: &str,
        instruction: &str,
        bound: Option<&DotRoute>,
        settings: Option<&DotSettings>,
        deadline_ms: i64,
    ) -> Observation {
        let _serial = self.serial.lock().await;
        // 같은 시도는 한 번만 보낸다. 기록이 있으면 보내지 않고 기록을 돌려준다.
        if let Some(record) = self.attempts.lock().unwrap().get(attempt_id) {
            return record.observation();
        }
        let Some(bound) = bound else {
            return observation(Delivery::NotSent, Phase::Failed, Some("rejected"));
        };
        let model = settings
            .and_then(|settings| settings.model.as_deref())
            .unwrap_or(&bound.subagent_model);
        let effort = settings
            .and_then(|settings| settings.effort.as_deref())
            .unwrap_or(&bound.subagent_effort);
        let envelope = envelope(instruction, model, effort);
        if envelope.chars().count() > MAX_MESSAGE_CHARS {
            return observation(Delivery::NotSent, Phase::Failed, Some("rejected"));
        }
        let room_id = match self.list_dots().await {
            Ok(dots) => match ready_room(&dots, &bound.dot_id) {
                Ok(room_id) => room_id,
                Err(_) => {
                    return observation(Delivery::NotSent, Phase::Failed, Some("unavailable"));
                }
            },
            Err(_) => return observation(Delivery::NotSent, Phase::Failed, Some("unavailable")),
        };
        // 계량 가드의 앞 읽기이다 (§5.5). 결속 확인이 마지막 외부 조회로 남도록 그 앞에서 읽는다.
        let usage_before = self.read_usage().await;
        // 마지막 외부 조회 뒤, 보내기 바로 전에 지금 정책과 마감을 본다. 다르면 보내지 않는다 (§5.4.1).
        if let Some(reason) = self.binding_problem(bound, settings).await {
            return observation(Delivery::NotSent, Phase::Blocked, Some(reason));
        }
        if (self.now)() >= deadline_ms {
            return observation(Delivery::NotSent, Phase::Failed, Some("deadline_exceeded"));
        }
        // 보내기 전에 기록을 남긴다. 응답을 잃거나 같은 시도가 다시 와도 다시 보내지 않고 방을 읽는다 (plan 29 원칙 5).
        let mut record = AttemptRecord::new(bound.dot_id.clone(), room_id.clone(), (self.now)());
        record.deadline_ms = Some(deadline_ms);
        record.usage_before = usage_before;
        self.attempts
            .lock()
            .unwrap()
            .insert(attempt_id.to_string(), record);
        self.watch(&room_id);
        let request_id = request_id_for(attempt_id);
        let account = bound.account.clone().unwrap_or_default();
        let sent = self
            .run(move |dots| dots.send_room_request(&room_id, &envelope, &request_id, &account))
            .await;
        // 보낼 자격 증명의 계정이 다르다. 보내지 않았으므로 기록과, 그 방의 마지막 시도이면 구독도 지운다.
        if sent
            .as_ref()
            .is_err_and(|error| error.is::<DotAccountMismatch>())
        {
            self.forget(attempt_id);
            return observation(
                Delivery::NotSent,
                Phase::Blocked,
                Some("dot_account_mismatch"),
            );
        }
        let mut attempts = self.attempts.lock().unwrap();
        let Some(record) = attempts.get_mut(attempt_id) else {
            return observation(Delivery::Uncertain, Phase::Working, None);
        };
        // 응답이 같은 `request_id` 를 담았을 때만 접수이다. 아니면 모르는 채로 두고 방에서 찾는다.
        if let Ok(receipt) = sent
            && receipt.request_id_echoed
        {
            record.envelope_id = Some(receipt.message_id);
            record.envelope_at = receipt.created_at.as_deref().and_then(millis);
            record.delivery = Delivery::Accepted;
        }
        record.observation()
    }

    async fn observe_attempt(
        &self,
        attempt_id: &str,
        bound: Option<DotRoute>,
    ) -> Result<Observation> {
        let _serial = self.serial.lock().await;
        let now = (self.now)();
        let known = self.attempts.lock().unwrap().get(attempt_id).cloned();
        let existed = known.is_some();
        let mut record = match known {
            Some(record) if !self.must_read(&record, now) => return Ok(record.observation()),
            Some(record) => record,
            None => self.recovered_record(bound).await?,
        };
        record.read_at = Some(now);
        // 재시작 뒤 첫 관찰과 마감 때의 관찰은 결과를 받을 마지막 기회일 수 있다. 방의 live 상태를 먼저 받는다.
        if !existed || record.deadline_ms.is_some_and(|deadline| now >= deadline) {
            self.watch(&record.room_id);
            self.wait_for_live_state(&record.room_id).await;
        }
        if record.envelope_id.is_none() {
            let room_id = record.room_id.clone();
            let request_id = request_id_for(attempt_id);
            match self
                .run(move |dots| find_envelope(dots, &room_id, &request_id))
                .await?
            {
                Ok((envelope_id, sent_at_ms)) => {
                    // 방에 봉투가 보인다: 보낸 것이 확인되었다.
                    record.envelope_id = Some(envelope_id);
                    record.envelope_at = sent_at_ms;
                    record.sent_at_ms = sent_at_ms.unwrap_or(record.sent_at_ms);
                    record.delivery = Delivery::Observed;
                }
                Err(reason) => {
                    record.phase = Phase::Unknown;
                    record.reason = Some(reason);
                    return Ok(self.keep(attempt_id, existed, record));
                }
            }
        }
        if record.envelope_at.is_none() {
            // 영수증에 시각이 없었다. 방에서 같은 봉투를 찾아 시각만 채운다. 못 찾으면 다음 읽기에서 다시 본다.
            let room_id = record.room_id.clone();
            let request_id = request_id_for(attempt_id);
            if let Ok(Ok((found, at))) = self
                .run(move |dots| find_envelope(dots, &room_id, &request_id))
                .await
                && record.envelope_id.as_ref() == Some(&found)
            {
                record.envelope_at = at;
            }
        }
        let envelope_id = record.envelope_id.clone().unwrap_or_default();
        // 끝난 턴은 방을 읽기 전에 본다. 그 턴이 보낸 결과는 이 읽기에 모두 보인다: 턴은 결과를 보낸 뒤에 끝난다.
        let before = self.live_turn(&record.room_id);
        let reading = {
            let dot_id = record.dot_id.clone();
            let room_id = record.room_id.clone();
            let after = record.after.clone().unwrap_or_else(|| envelope_id.clone());
            let sent_at_ms = record.sent_at_ms;
            self.run(move |dots| read_attempt(dots, &dot_id, &room_id, &after, sent_at_ms))
                .await?
        };
        record.messages.extend(reading.messages);
        record.after = Some(reading.after);
        // shortcut: dot 구성원 id 는 읽을 때 방에서 얻는다. DM 방의 dot 하나일 때만 결속한다. 제출 때 결속해 장부에
        // 고정하는 것은 §5.4.1 조각에서 한다.
        let dot_member_id = match reading.dot_member_ids.as_slice() {
            [only] => only.as_str(),
            _ => "",
        };
        // 읽는 동안 live 상태가 바뀌었으면 (새 턴, 끊김) 그 끝난 턴으로 정하지 않는다. 다음 관찰이 바로 다시 읽는다.
        let after = self.live_turn(&record.room_id);
        if after != before {
            self.stale_rooms
                .lock()
                .unwrap()
                .insert(record.room_id.clone());
        }
        let finished_turn_started_at = before.filter(|_| after == before);
        let judgement = judge(&DotAttempt {
            envelope_id: &envelope_id,
            dot_member_id,
            messages: &record.messages,
            items: &reading.items,
            envelope_at: record.envelope_at,
            finished_turn_started_at,
            attention_since: record.attention_since,
            now,
            attention_grace_ms: self.attention_grace_ms,
        });
        record.attention_since = judgement.attention_since;
        if judgement.progress {
            record.delivery = Delivery::Observed;
        }
        // 판정할 수 없는 것(결속 없음, item 여럿)은 사람이 본다.
        let mut phase = match judgement.phase {
            Phase::Unknown => Phase::Blocked,
            phase => phase,
        };
        if !reading.complete {
            // 쪽 상한에 닿았다. 다음 `observe` 에서 바로 이어 읽는다. 덜 읽은 채로 완료를 정하지 않는다.
            record.read_at = None;
            if phase == Phase::Complete {
                phase = Phase::Working;
            }
        }
        record.phase = phase;
        record.reason = judgement.reason;
        if record.phase == Phase::Complete {
            record.result = Some(result_text(&judgement.accepted, &record.messages));
        }
        Ok(self.keep(attempt_id, existed, record))
    }

    /// 방의 지금 끝난 턴의 시작 시각이다. 상태를 받지 못했거나, 일하는 중이거나, `interrupted` 이면 없다.
    fn live_turn(&self, room_id: &str) -> Option<i64> {
        self.live_turns
            .lock()
            .unwrap()
            .get(room_id)
            .copied()
            .flatten()
    }

    /// 방의 첫 live 상태를 `LIVE_STATE_WAIT` 까지 기다린다. 오지 않으면 그냥 읽는다: 끝은 마감이 정한다.
    async fn wait_for_live_state(&self, room_id: &str) {
        let step = std::time::Duration::from_millis(100);
        let mut waited = std::time::Duration::ZERO;
        while !self.live_turns.lock().unwrap().contains_key(room_id) && waited < LIVE_STATE_WAIT {
            tokio::time::sleep(step).await;
            waited += step;
        }
    }

    /// 묶은 값이 지금 정책과 다르면 그 이유이다. 고른 값은 지금 목록에 아직 있는지만 본다 (plan 45 §5.3).
    async fn binding_problem(
        &self,
        bound: &DotRoute,
        settings: Option<&DotSettings>,
    ) -> Option<&'static str> {
        let Some(current) = self.current_route().await else {
            return Some(DOT_BACKEND_DISABLED);
        };
        if bound.account.is_none() || current.account != bound.account {
            Some("dot_account_mismatch")
        } else if !current.same_binding(bound)
            || settings.is_some_and(|settings| !current.allows(settings))
        {
            Some("dot_binding_changed")
        } else {
            None
        }
    }

    /// 재시작 뒤의 시도이다. 제출 때 묶은 dot 의 방을 읽는다. 정책이 그 뒤에 꺼지거나 바뀌어도, 이미 보낸 일의 결과는
    /// 원래 방에서 읽는다. 묶은 값이 없으면 지금 정책의 dot 을 쓴다.
    // shortcut: 방은 지금 그 dot 의 방이다 (dot 의 방은 하나). 읽기는 지금 자격 증명으로 한다: 계정이 바뀌었으면 방 읽기가
    // 실패하고 작업은 사람에게 가거나 마감까지 남는다.
    async fn recovered_record(&self, bound: Option<DotRoute>) -> Result<AttemptRecord> {
        let dot_id = match bound {
            Some(bound) => bound.dot_id,
            None => {
                self.current_route()
                    .await
                    .context("dot_room is not enabled now")?
                    .dot_id
            }
        };
        let dots = self.list_dots().await?;
        let room_id = dots
            .iter()
            .find(|dot| dot.id == dot_id)
            .and_then(|dot| dot.messaging_room_id.clone())
            .context("the bound dot has no message room")?;
        Ok(AttemptRecord::new(dot_id, room_id, (self.now)()))
    }

    /// 기록을 저장한다. 읽는 동안 `forget` 한 시도는 되살리지 않는다.
    fn keep(&self, attempt_id: &str, existed: bool, record: AttemptRecord) -> Observation {
        let observed = record.observation();
        let room_id = record.room_id.clone();
        let kept = {
            let mut attempts = self.attempts.lock().unwrap();
            let kept = !existed || attempts.contains_key(attempt_id);
            if kept {
                attempts.insert(attempt_id.to_string(), record);
            }
            kept
        };
        if kept {
            self.watch(&room_id);
        }
        observed
    }

    /// 앞 읽기를 다시 쓰지 않고 방을 읽어야 한다. 간격이 지났거나, 실시간 신호가 왔거나, 마감이 지났다 (마감 때의 마지막
    /// 판정은 지금 방으로 한다).
    fn must_read(&self, record: &AttemptRecord, now: i64) -> bool {
        // 신호는 읽기 전에 지운다. 읽는 동안 온 신호는 다음 관찰이 읽는다.
        let signalled = self.stale_rooms.lock().unwrap().remove(&record.room_id);
        signalled
            || record.read_at.is_none_or(|at| now - at >= READ_EVERY_MS)
            || record.deadline_ms.is_some_and(|deadline| now >= deadline)
    }

    /// 방의 실시간 상태를 구독한다 (P1b). dot 이 턴을 마치거나 통로가 다시 붙으면 그 방의 시도를 바로 다시 읽게 한다.
    /// 정상으로 끝난 턴의 시작 시각은 완료 판정을 위해 둔다. 구독하지 못하면 정한 간격으로만 읽고, 끝은 마감이 정한다.
    fn watch(&self, room_id: &str) {
        let mut watches = self.watches.lock().unwrap();
        if watches.contains_key(room_id) {
            return;
        }
        let stale_rooms = self.stale_rooms.clone();
        let live_turns = self.live_turns.clone();
        let room = room_id.to_string();
        let last = Mutex::new((true, false));
        let listener: DotLiveListener = Box::new(move |state| {
            let (was_connected, was_working) =
                std::mem::replace(&mut *last.lock().unwrap(), (state.connected, state.working));
            // 상태를 먼저 둔다: 신호를 본 관찰이 그 상태를 읽는다. 마지막 상태만 둔다: dot 이 새 턴을 열거나 턴이
            // `interrupted` 이면 앞의 끝난 턴을 지운다. 끊기면 모르는 것으로 둔다.
            if state.connected {
                live_turns
                    .lock()
                    .unwrap()
                    .insert(room.clone(), state.finished_turn_started_at);
            } else {
                live_turns.lock().unwrap().remove(&room);
            }
            let finished = state.connected
                && (was_working && !state.working || state.finished_turn_started_at.is_some());
            let reconnected = state.connected && !was_connected;
            if finished || reconnected {
                stale_rooms.lock().unwrap().insert(room.clone());
            }
        });
        if let Ok(handle) = self.dots.watch_room(room_id, listener) {
            watches.insert(room_id.to_string(), handle);
        }
    }
}

impl AgentBackendPort for DotRoomBackend {
    fn health(&self) -> BoxFuture<'_, BackendHealth> {
        Box::pin(async move {
            let now = (self.now)();
            let route = self.current_route().await;
            let dot_choices = route.as_ref().map(DotRoute::choices);
            let dot_target_version = route.as_ref().map(DotRoute::target_version);
            let (problem, name) = match route {
                None => (Some(DOT_BACKEND_DISABLED), None),
                Some(route) => {
                    let cached = self.health.lock().unwrap().clone().filter(|check| {
                        check.dot_id == route.dot_id && now - check.at < READ_EVERY_MS
                    });
                    let check = match cached {
                        Some(check) => check,
                        None => {
                            let (problem, name) = match self.list_dots().await {
                                Ok(dots) => (
                                    ready_room(&dots, &route.dot_id).err(),
                                    dots.iter()
                                        .find(|dot| dot.id == route.dot_id)
                                        .map(|dot| dot.display_name.clone()),
                                ),
                                Err(_) => (Some("dots_unavailable"), None),
                            };
                            let check = HealthCheck {
                                at: now,
                                dot_id: route.dot_id,
                                problem,
                                name,
                            };
                            *self.health.lock().unwrap() = Some(check.clone());
                            check
                        }
                    };
                    (check.problem, check.name)
                }
            };
            BackendHealth {
                status: BackendStatus {
                    state: if problem.is_none() {
                        BackendState::Ready
                    } else {
                        BackendState::Unavailable
                    },
                    reason: problem.map(str::to_owned),
                },
                retry_at: None,
                name,
                dot_choices,
                dot_target_version,
            }
        })
    }

    fn dispatch<'a>(&'a self, request: Dispatch<'a>) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(async move {
            let timeout = i64::try_from(request.timeout.as_millis()).unwrap_or(i64::MAX);
            let deadline_ms = (self.now)().saturating_add(timeout);
            Ok(self
                .send(
                    request.attempt_id,
                    request.instruction,
                    request.dot,
                    request.dot_settings,
                    deadline_ms,
                )
                .await)
        })
    }

    fn observe<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(self.observe_attempt(attempt_id, None))
    }

    fn observe_bound<'a>(
        &'a self,
        attempt_id: &'a str,
        dot: Option<&'a DotRoute>,
    ) -> BoxFuture<'a, Result<Observation>> {
        Box::pin(self.observe_attempt(attempt_id, dot.cloned()))
    }

    fn collect<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            self.attempts
                .lock()
                .unwrap()
                .get(attempt_id)
                .and_then(|record| record.result.clone())
                .context("the dot result is not available")
        })
    }

    fn stop<'a>(&'a self, _attempt_id: &'a str) -> BoxFuture<'a, Result<()>> {
        // 멈춤 요청은 방에 보내는 실계정 쓰기이다 (§5.2). 처음에는 지원하지 않는다.
        Box::pin(async { anyhow::bail!("the dot_room backend cannot stop a dot task") })
    }

    fn forget(&self, attempt_id: &str) {
        let mut attempts = self.attempts.lock().unwrap();
        if let Some(record) = attempts.remove(attempt_id)
            && !attempts
                .values()
                .any(|other| other.room_id == record.room_id)
        {
            // 그 방의 마지막 시도이다. 구독을 버리면 멈춘다.
            self.watches.lock().unwrap().remove(&record.room_id);
            self.live_turns.lock().unwrap().remove(&record.room_id);
        }
    }

    fn usage_change<'a>(&'a self, attempt_id: &'a str) -> BoxFuture<'a, UsageChange> {
        Box::pin(async move {
            let before = self
                .attempts
                .lock()
                .unwrap()
                .get(attempt_id)
                .and_then(|record| record.usage_before.clone());
            // 앞 읽기가 없으면 (재시작, 읽기 실패) 뒤를 읽어도 모름이다.
            if before.is_none() {
                return UsageChange::Unknown;
            }
            let after = self.read_usage().await;
            usage_change(before.as_ref(), after.as_ref())
        })
    }
}

fn observation(delivery: Delivery, phase: Phase, reason: Option<&str>) -> Observation {
    Observation {
        delivery,
        phase,
        reason: reason.map(str::to_owned),
        conversation_url: None,
        // 끝난 시도는 되살리지 않는다. 실패를 `Interrupted` 로 두지 않고 끝낸다.
        recovery_exhausted: matches!(phase, Phase::Complete | Phase::Failed | Phase::Stopped),
        recovery: None,
        resumes: None,
        retry_at: None,
        approval: None,
        page_activity: None,
    }
}

/// 정책의 dot 이 일을 받을 수 있으면 메시지 방 id 를 돌려준다.
fn ready_room(dots: &[DotSummary], dot_id: &str) -> Result<String, &'static str> {
    let dot = dots
        .iter()
        .find(|dot| dot.id == dot_id)
        .ok_or("dot_missing")?;
    if dot.status != "active" {
        return Err("dot_inactive");
    }
    if dot.paused {
        return Err("dot_paused");
    }
    dot.messaging_room_id.clone().ok_or("dot_room_missing")
}

/// 작업 봉투이다 (§5.3). 작업 id 같은 표식은 넣지 않는다. 시도와 결과는 `request_id` 와 `reply_to` 로 잇는다.
fn envelope(instruction: &str, model: &str, effort: &str) -> String {
    format!(
        "이 일은 앞의 대화와 상관없는 새 작업입니다. 앞의 맥락이나 앞의 결과를 쓰지 마세요.\n\n\
         할 일: {}\n\n\
         실행 방법: Codex 를 호출하지 마세요 (Codex 작업이나 Codex 클라우드 세션을 시작하지 마세요). 자체 dots \
         서브에이전트로 진행하세요. 일을 서로 독립인 하위 작업 2개 이상으로 나누고, 서브에이전트를 병렬로 띄워 하나씩 \
         맡기세요. 직접 하지 말고 서브에이전트의 결과를 모으기만 하세요.\n\n\
         서브에이전트 설정: 서브에이전트마다 모델 {}, effort {}, 앞 대화는 넘기지 마세요.\n\n\
         결과 보내는 방법: 결과는 새 메시지가 아니라 이 메시지에 대한 답장(reply)으로 보내 주세요. 결과가 길어 여러 \
         메시지로 나누면 모두 이 메시지에 대한 답장으로 보내 주세요.",
        instruction.trim(),
        model,
        effort,
    )
}

/// 시도 id 로 정한 UUID 모양의 요청 id 이다. 같은 시도는 늘 같은 값이다: 서비스는 같은 `request_id` 의 메시지를
/// 하나만 두고 (M0-4), 재시작 뒤에는 방에서 이 값으로 봉투를 찾는다.
fn request_id_for(attempt_id: &str) -> String {
    let digest = Sha256::digest(format!("akra-dot-room:{attempt_id}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// 방의 최근 메시지에서 이 시도의 봉투를 찾는다. 봉투 id 와 서비스가 적은 보낸 시각(ms)을 돌려준다. 같은
/// `request_id` 의 메시지가 꼭 하나이고 사람 쪽이 보냈을 때만 받는다. 아니면 이유를 돌려준다.
// shortcut: 최근 30개에서만 찾는다. 봉투 뒤에 메시지가 그보다 많으면 찾지 못하고 사람에게 넘긴다 (다시 보내지 않는다).
fn find_envelope(
    dots: &dyn DotsPort,
    room_id: &str,
    request_id: &str,
) -> Result<Result<(String, Option<i64>), &'static str>> {
    let room = dots.room_messages(room_id)?;
    let matches: Vec<&DotMessage> = room
        .messages
        .iter()
        .filter(|message| message.request_id.as_deref() == Some(request_id))
        .collect();
    let [found] = matches.as_slice() else {
        return Ok(Err(if matches.is_empty() {
            "dot_envelope_missing"
        } else {
            "dot_envelope_ambiguous"
        }));
    };
    if found.from_dot || room.dot_member_ids.contains(&found.sender_id) {
        return Ok(Err("dot_envelope_mismatch"));
    }
    Ok(Ok((found.id.clone(), millis(&found.created_at))))
}

/// `after` 뒤의 방 메시지와, 보낸 뒤에 움직인 topic 의 item 을 읽는다 (§5.2.1).
fn read_attempt(
    dots: &dyn DotsPort,
    dot_id: &str,
    room_id: &str,
    after: &str,
    sent_at_ms: i64,
) -> Result<Reading> {
    let mut messages = Vec::new();
    let mut dot_member_ids = Vec::new();
    let mut after = after.to_string();
    let mut messages_done = false;
    for _ in 0..MAX_MESSAGE_PAGES {
        let page = dots.room_messages_after(room_id, &after)?;
        dot_member_ids = page.dot_member_ids;
        let more = page.next_after.is_some();
        // 다음 읽기는 마지막으로 본 메시지 뒤부터이다. 빈 쪽이면 그대로 둔다.
        if let Some(last) = page
            .next_after
            .or_else(|| page.messages.last().map(|message| message.id.clone()))
        {
            after = last;
        }
        messages.extend(page.messages);
        if !more {
            messages_done = true;
            break;
        }
    }
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    let mut topics_done = false;
    for _ in 0..MAX_TOPIC_PAGES {
        let page = dots.activity_topics(dot_id, cursor.as_deref())?;
        let (chosen, read_next_page) =
            topics_to_read(&page.topics, sent_at_ms.saturating_sub(CLOCK_SLACK_MS));
        for topic_id in chosen {
            items.extend(dots.activity_items(dot_id, topic_id)?);
        }
        match page.next_cursor {
            Some(next) if read_next_page => cursor = Some(next),
            _ => {
                topics_done = true;
                break;
            }
        }
    }
    Ok(Reading {
        messages,
        dot_member_ids,
        items,
        after,
        complete: messages_done && topics_done,
    })
}

fn millis(at: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.timestamp_millis())
}

/// 받아들인 메시지의 본문을 받은 순서대로 잇는다. 결과는 자료이다: 지시문으로 실행하지 않는다 (plan 29 원칙 7).
fn result_text(accepted: &[String], messages: &[DotMessage]) -> String {
    accepted
        .iter()
        .filter_map(|id| messages.iter().find(|message| &message.id == id))
        .map(|message| message.text.trim())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    use anyhow::anyhow;

    use super::super::cloud_dots::account_fingerprint;
    use super::*;
    use crate::application::port::outbound::dots_port::{
        DotActivityTopic, DotActivityTopicPage, DotLiveListener, DotMessagePage, DotRoomMessages,
        DotSendReceipt,
    };

    const DOT: &str = "calpico-9";
    const ENVELOPE: &str = "env~1";

    /// 한 방과 한 topic 을 가진 가짜 dots 이다. 보내기와 읽기를 센다.
    struct FakeDots {
        dot: Mutex<DotSummary>,
        /// 지금 정책의 경로 값이다. 시험이 바꾼다.
        current: Mutex<Option<DotRoute>>,
        /// 보낼 자격 증명의 계정 지문이다.
        account: Mutex<String>,
        /// 방의 실시간 상태 구독이다. 시험이 상태를 보낸다.
        listener: Mutex<Option<DotLiveListener>>,
        /// 다음 방 읽기 도중 dot 이 일을 마쳤다는 신호를 보낸다.
        finish_during_read: std::sync::atomic::AtomicBool,
        /// 다음 방 읽기 도중 dot 이 새 턴을 연다.
        new_turn_during_read: std::sync::atomic::AtomicBool,
        /// 구독하자마자 서비스가 보내는 지금 상태의 끝난 턴이다.
        initial_turn: Option<i64>,
        /// 다음 dots 목록 조회 때 정책을 끈다. 마지막 확인과 보내기 사이의 변화를 흉내 낸다.
        disable_on_list: std::sync::atomic::AtomicBool,
        echo: bool,
        /// 보내기 영수증의 시각이다.
        receipt_at: Option<String>,
        send_fails: bool,
        sent: Mutex<Vec<(String, String, String)>>,
        latest: Mutex<Vec<DotMessage>>,
        after: Mutex<Vec<DotMessage>>,
        members: Vec<String>,
        items: Mutex<Vec<DotActivityItem>>,
        reads: AtomicUsize,
        page_size: usize,
        /// 차례로 돌려줄 계정 사용량 읽기이다. 비면 읽지 못한다.
        usage: Mutex<Vec<Option<UsageReading>>>,
        /// 읽을 때마다 그때까지 보낸 수를 남긴다. 읽기가 보내기 앞인지 뒤인지 본다.
        usage_reads: Mutex<Vec<usize>>,
    }

    impl FakeDots {
        fn new() -> Self {
            Self {
                dot: Mutex::new(DotSummary {
                    id: "dot-1".into(),
                    display_name: "Mika".into(),
                    status: "active".into(),
                    kind: "orbit".into(),
                    paused: false,
                    root_thread_id: None,
                    messaging_room_id: Some("room-1".into()),
                }),
                current: Mutex::new(Some(route())),
                account: Mutex::new(account_fingerprint("acc-1")),
                listener: Mutex::new(None),
                finish_during_read: std::sync::atomic::AtomicBool::new(false),
                new_turn_during_read: std::sync::atomic::AtomicBool::new(false),
                initial_turn: None,
                disable_on_list: std::sync::atomic::AtomicBool::new(false),
                echo: true,
                receipt_at: Some("2026-12-16T12:00:00Z".into()),
                send_fails: false,
                sent: Mutex::new(Vec::new()),
                latest: Mutex::new(Vec::new()),
                after: Mutex::new(Vec::new()),
                members: vec![DOT.into()],
                items: Mutex::new(Vec::new()),
                reads: AtomicUsize::new(0),
                page_size: 30,
                usage: Mutex::new(Vec::new()),
                usage_reads: Mutex::new(Vec::new()),
            }
        }
    }

    impl DotsPort for FakeDots {
        fn list_dots(&self) -> Result<Vec<DotSummary>> {
            if self.disable_on_list.swap(false, Ordering::SeqCst) {
                *self.current.lock().unwrap() = None;
            }
            Ok(vec![self.dot.lock().unwrap().clone()])
        }

        fn room_messages(&self, _: &str) -> Result<DotRoomMessages> {
            Ok(DotRoomMessages {
                messages: self.latest.lock().unwrap().clone(),
                dot_read_at: None,
                dot_member_ids: self.members.clone(),
            })
        }

        fn watch_room(&self, _: &str, on_state: DotLiveListener) -> Result<Box<dyn Send>> {
            // 서비스처럼 구독하자마자 지금 상태를 한 번 보낸다.
            on_state(
                crate::application::port::outbound::dots_port::DotLiveState {
                    finished_turn_started_at: self.initial_turn,
                    ..live_state(false)
                },
            );
            *self.listener.lock().unwrap() = Some(on_state);
            Ok(Box::new(()))
        }

        fn send_room_message(&self, _: &str, _: &str) -> Result<()> {
            Err(anyhow!("not used"))
        }

        fn send_room_request(
            &self,
            room_id: &str,
            text: &str,
            request_id: &str,
            account: &str,
        ) -> Result<DotSendReceipt> {
            if account != *self.account.lock().unwrap() {
                return Err(DotAccountMismatch.into());
            }
            self.sent
                .lock()
                .unwrap()
                .push((room_id.into(), text.into(), request_id.into()));
            if self.send_fails {
                return Err(anyhow!(
                    "the dots send message request failed (exit status: 28)"
                ));
            }
            Ok(DotSendReceipt {
                message_id: ENVELOPE.into(),
                request_id_echoed: self.echo,
                created_at: self.receipt_at.clone(),
            })
        }

        fn room_messages_after(&self, _: &str, after: &str) -> Result<DotMessagePage> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if self.finish_during_read.swap(false, Ordering::SeqCst) {
                let listener = self.listener.lock().unwrap();
                let listener = listener.as_ref().expect("the room is watched");
                listener(live_state(true));
                listener(live_state(false));
            }
            if self.new_turn_during_read.swap(false, Ordering::SeqCst) {
                let listener = self.listener.lock().unwrap();
                listener.as_ref().expect("the room is watched")(live_state(true));
            }
            // 봉투 id 는 목록에 없으므로 처음부터이다. 아니면 그 메시지 뒤부터 한 쪽이다.
            let all = self.after.lock().unwrap().clone();
            let start = all
                .iter()
                .position(|message| message.id == after)
                .map_or(0, |index| index + 1);
            let rest = &all[start..];
            let page: Vec<DotMessage> = rest.iter().take(self.page_size).cloned().collect();
            Ok(DotMessagePage {
                next_after: (rest.len() > self.page_size)
                    .then(|| page.last().map(|message| message.id.clone()))
                    .flatten(),
                messages: page,
                dot_member_ids: self.members.clone(),
            })
        }

        fn activity_topics(&self, _: &str, _: Option<&str>) -> Result<DotActivityTopicPage> {
            Ok(DotActivityTopicPage {
                topics: vec![DotActivityTopic {
                    id: "topic-1".into(),
                    status: "in_progress".into(),
                    created_at: "2026-11-01T00:00:00Z".into(),
                    last_activity_at: "2026-12-16T12:00:00Z".into(),
                }],
                next_cursor: None,
            })
        }

        fn activity_items(&self, _: &str, _: &str) -> Result<Vec<DotActivityItem>> {
            Ok(self.items.lock().unwrap().clone())
        }
    }

    fn reply(id: &str, text: &str) -> DotMessage {
        DotMessage {
            id: id.into(),
            created_at: "2026-12-16T12:00:05Z".into(),
            author: "Mika".into(),
            from_dot: true,
            text: text.into(),
            reply_to: Some(ENVELOPE.into()),
            thread_attachments: Vec::new(),
            sender_id: DOT.into(),
            request_id: None,
        }
    }

    fn item(status: &str, sources: &[&str]) -> DotActivityItem {
        DotActivityItem {
            id: "item-1".into(),
            status: status.into(),
            created_at: "2026-12-16T12:00:01Z".into(),
            completed_at: (status == "complete").then(|| "2026-12-16T12:01:00Z".into()),
            source_message_ids: sources.iter().map(|id| id.to_string()).collect(),
        }
    }

    /// 2026-12-16T12:00:00Z 이다.
    const START: i64 = 1_797_422_400_000;

    fn route() -> DotRoute {
        DotRoute {
            dot_id: "dot-1".into(),
            workspace: "/work/repo".into(),
            subagent_model: "gpt-6.3-astra".into(),
            subagent_effort: "high".into(),
            account: Some(account_fingerprint("acc-1")),
            subagent_models: Vec::new(),
            subagent_efforts: Vec::new(),
        }
    }

    static ROUTE: std::sync::LazyLock<DotRoute> = std::sync::LazyLock::new(route);

    fn backend(dots: Arc<FakeDots>, clock: Arc<AtomicI64>) -> DotRoomBackend {
        let current = dots.clone();
        let usage = dots.clone();
        DotRoomBackend::new(
            dots,
            Arc::new(move || current.current.lock().unwrap().clone()),
            Arc::new(move || {
                let sent = usage.sent.lock().unwrap().len();
                usage.usage_reads.lock().unwrap().push(sent);
                let mut readings = usage.usage.lock().unwrap();
                (!readings.is_empty()).then(|| readings.remove(0)).flatten()
            }),
            600_000,
            Arc::new(move || clock.load(Ordering::SeqCst)),
        )
    }

    fn dispatch_request<'a>(attempt_id: &'a str, instruction: &'a str) -> Dispatch<'a> {
        Dispatch {
            attempt_id,
            job_id: "job-1",
            instruction,
            max_resumes: None,
            chat_session: None,
            callback_token: "",
            callback_workspace: "",
            model: None,
            profile: None,
            timeout: std::time::Duration::from_secs(60),
            dot: Some(&ROUTE),
            dot_settings: None,
        }
    }

    #[test]
    fn the_envelope_forbids_codex_and_asks_for_replies() {
        let text = envelope("  조사해 주세요  ", "gpt-6.3-astra", "high");
        assert!(text.contains("할 일: 조사해 주세요\n"));
        assert!(text.contains("Codex 를 호출하지 마세요"));
        assert!(text.contains("자체 dots 서브에이전트로 진행하세요"));
        assert!(text.contains("모델 gpt-6.3-astra, effort high"));
        assert!(text.contains("이 메시지에 대한 답장(reply)"));
        // 같은 시도는 같은 요청 id, 다른 시도는 다른 요청 id 이다. UUID v4 모양이다.
        let id = request_id_for("attempt-1");
        assert_eq!(id, request_id_for("attempt-1"));
        assert_ne!(id, request_id_for("attempt-2"));
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
    }

    #[tokio::test]
    async fn a_send_needs_the_bound_policy_and_account_now_or_sends_nothing() {
        let dots = Arc::new(FakeDots::new());
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        let blocked = |reason: &'static str| (Delivery::NotSent, Phase::Blocked, Some(reason));
        let mut changed = route();
        changed.subagent_model = "gpt-6.3-luna".into();
        let mut switched = route();
        switched.account = Some(account_fingerprint("acc-2"));
        for (attempt, current, reason) in [
            ("off", None, "dot_backend_disabled"),
            ("changed", Some(changed), "dot_binding_changed"),
            ("switched", Some(switched), "dot_account_mismatch"),
        ] {
            *dots.current.lock().unwrap() = current;
            let sent = backend
                .dispatch(dispatch_request(attempt, "일"))
                .await
                .unwrap();
            assert_eq!(
                (sent.delivery, sent.phase, sent.reason.as_deref()),
                blocked(reason),
                "{attempt}"
            );
        }
        // 정책은 그대로이고 dots 자격 증명의 계정만 바뀌었다 (Chat 계정과 상관없다).
        *dots.current.lock().unwrap() = Some(route());
        *dots.account.lock().unwrap() = account_fingerprint("acc-2");
        let sent = backend
            .dispatch(dispatch_request("dots-only", "일"))
            .await
            .unwrap();
        assert_eq!(
            (sent.delivery, sent.phase, sent.reason.as_deref()),
            blocked("dot_account_mismatch")
        );
        assert!(dots.sent.lock().unwrap().is_empty());
        assert!(backend.watches.lock().unwrap().is_empty(), "no watch left");
        // 같은 시도는 기록이 없으므로 다시 검사한다. 모두 같아지면 한 번 보낸다.
        *dots.account.lock().unwrap() = account_fingerprint("acc-1");
        let sent = backend
            .dispatch(dispatch_request("dots-only", "일"))
            .await
            .unwrap();
        assert_eq!(sent.delivery, Delivery::Accepted);
        assert_eq!(dots.sent.lock().unwrap().len(), 1);
        *dots.current.lock().unwrap() = None;
        assert_eq!(
            backend.health().await.status.reason.as_deref(),
            Some("dot_backend_disabled")
        );
    }

    #[tokio::test]
    async fn a_chosen_setting_goes_into_the_envelope_while_the_policy_still_lists_it() {
        let dots = Arc::new(FakeDots::new());
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        let listed = || DotRoute {
            subagent_models: vec!["gpt-6.3-astra".into(), "gpt-6.3-luna".into()],
            subagent_efforts: vec!["high".into(), "xhigh".into()],
            ..route()
        };
        let chosen = DotSettings {
            model: Some("gpt-6.3-luna".into()),
            effort: Some("xhigh".into()),
        };
        let request = |attempt| Dispatch {
            dot_settings: Some(&chosen),
            ..dispatch_request(attempt, "일")
        };
        // 목록에서 고른 값이 빠졌다. 결속은 그대로이지만 보내지 않는다 (plan 45 §5.3).
        *dots.current.lock().unwrap() = Some(DotRoute {
            subagent_efforts: vec!["high".into()],
            ..listed()
        });
        let sent = backend.dispatch(request("dropped")).await.unwrap();
        assert_eq!(
            (sent.delivery, sent.phase, sent.reason.as_deref()),
            (
                Delivery::NotSent,
                Phase::Blocked,
                Some("dot_binding_changed")
            )
        );
        // 목록만 바뀐 것은 결속 변경이 아니다. 고른 값이 봉투에 들어간다.
        *dots.current.lock().unwrap() = Some(listed());
        let sent = backend.dispatch(request("listed")).await.unwrap();
        assert_eq!(sent.delivery, Delivery::Accepted);
        let sent = dots.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].1.contains("모델 gpt-6.3-luna, effort xhigh"));
        assert_eq!(listed().choices().default_effort, "high");
    }

    #[tokio::test]
    async fn the_last_check_runs_after_the_room_lookup_and_honours_the_deadline() {
        let dots = Arc::new(FakeDots::new());
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        // 방을 찾는 동안 정책이 꺼졌다.
        dots.disable_on_list.store(true, Ordering::SeqCst);
        let sent = backend
            .dispatch(dispatch_request("flipped", "일"))
            .await
            .unwrap();
        assert_eq!(sent.reason.as_deref(), Some("dot_backend_disabled"));
        // 마감이 지났다.
        *dots.current.lock().unwrap() = Some(route());
        let mut late = dispatch_request("late", "일");
        late.timeout = std::time::Duration::ZERO;
        let sent = backend.dispatch(late).await.unwrap();
        assert_eq!(
            (sent.delivery, sent.reason.as_deref()),
            (Delivery::NotSent, Some("deadline_exceeded"))
        );
        assert!(dots.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_room_is_read_again_when_the_dot_finishes_and_unwatched_when_forgotten() {
        use crate::application::port::outbound::dots_port::DotLiveState;

        let dots = Arc::new(FakeDots::new());
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        backend
            .dispatch(dispatch_request("attempt-1", "일"))
            .await
            .unwrap();
        backend.observe("attempt-1").await.unwrap();
        let reads = dots.reads.load(Ordering::SeqCst);
        backend.observe("attempt-1").await.unwrap();
        assert_eq!(
            dots.reads.load(Ordering::SeqCst),
            reads,
            "within the interval"
        );
        let state = |working| DotLiveState {
            room_id: "room-1".into(),
            connected: true,
            working,
            activity_label: None,
            using_computer: false,
            finished_turn_started_at: None,
        };
        {
            let listener = dots.listener.lock().unwrap();
            let listener = listener.as_ref().expect("the room is watched");
            listener(state(true));
            listener(state(true));
        }
        backend.observe("attempt-1").await.unwrap();
        assert_eq!(dots.reads.load(Ordering::SeqCst), reads, "still working");
        dots.listener.lock().unwrap().as_ref().unwrap()(state(false));
        backend.observe("attempt-1").await.unwrap();
        assert!(
            dots.reads.load(Ordering::SeqCst) > reads,
            "the dot finished"
        );
        backend.forget("attempt-1");
        assert!(backend.watches.lock().unwrap().is_empty());
    }

    fn live_state(working: bool) -> crate::application::port::outbound::dots_port::DotLiveState {
        crate::application::port::outbound::dots_port::DotLiveState {
            room_id: "room-1".into(),
            connected: true,
            working,
            activity_label: None,
            using_computer: false,
            finished_turn_started_at: None,
        }
    }

    /// dot 의 방 thread 가 `started_at` 에 시작한 턴을 정상으로 끝냈다는 live 상태를 보낸다.
    fn finish_turn(dots: &FakeDots, started_at: i64) {
        let listener = dots.listener.lock().unwrap();
        listener.as_ref().expect("the room is watched")(
            crate::application::port::outbound::dots_port::DotLiveState {
                finished_turn_started_at: Some(started_at),
                ..live_state(false)
            },
        );
    }

    #[tokio::test]
    async fn a_signal_during_a_read_and_a_passed_deadline_both_force_the_next_read() {
        let dots = Arc::new(FakeDots::new());
        let clock = Arc::new(AtomicI64::new(START));
        let backend = backend(dots.clone(), clock.clone());
        let mut request = dispatch_request("attempt-1", "일");
        request.timeout = std::time::Duration::from_secs(5);
        backend.dispatch(request).await.unwrap();
        // 읽는 도중 dot 이 일을 마쳤다. 늦게 끝난 읽기가 그 신호를 지우지 않는다.
        dots.finish_during_read.store(true, Ordering::SeqCst);
        backend.observe("attempt-1").await.unwrap();
        let reads = dots.reads.load(Ordering::SeqCst);
        backend.observe("attempt-1").await.unwrap();
        let after_signal = dots.reads.load(Ordering::SeqCst);
        assert!(after_signal > reads, "the signal survives the read");
        backend.observe("attempt-1").await.unwrap();
        assert_eq!(
            dots.reads.load(Ordering::SeqCst),
            after_signal,
            "within the interval"
        );
        // 마감이 지났다: 20 초 안이어도 지금 방을 읽는다.
        clock.fetch_add(6_000, Ordering::SeqCst);
        backend.observe("attempt-1").await.unwrap();
        assert!(
            dots.reads.load(Ordering::SeqCst) > after_signal,
            "the deadline read"
        );
    }

    #[tokio::test]
    async fn health_needs_an_active_unpaused_dot_with_a_room() {
        let dots = Arc::new(FakeDots::new());
        let clock = Arc::new(AtomicI64::new(START));
        let backend = backend(dots.clone(), clock.clone());
        let ready = backend.health().await;
        assert_eq!(ready.status.state, BackendState::Ready);
        // dot 줄이 이름을 보인다. 이름도 앞의 확인에서 온다.
        let name = dots.dot.lock().unwrap().display_name.clone();
        assert_eq!(ready.name, Some(name));
        dots.dot.lock().unwrap().paused = true;
        // 읽는 간격 안에서는 앞의 확인을 쓴다.
        assert_eq!(backend.health().await.status.state, BackendState::Ready);
        clock.fetch_add(READ_EVERY_MS, Ordering::SeqCst);
        assert_eq!(
            backend.health().await.status.reason.as_deref(),
            Some("dot_paused")
        );
        dots.dot.lock().unwrap().id = "dot-2".into();
        clock.fetch_add(READ_EVERY_MS, Ordering::SeqCst);
        assert_eq!(
            backend.health().await.status.reason.as_deref(),
            Some("dot_missing")
        );
    }

    #[tokio::test]
    async fn a_dispatch_sends_one_envelope_and_a_finished_turn_gives_the_replies() {
        let dots = Arc::new(FakeDots::new());
        let clock = Arc::new(AtomicI64::new(START));
        let backend = backend(dots.clone(), clock.clone());
        let sent = backend
            .dispatch(dispatch_request("attempt-1", "조사해 주세요"))
            .await
            .unwrap();
        assert_eq!(
            (sent.delivery, sent.phase),
            (Delivery::Accepted, Phase::Working)
        );
        {
            let sent = dots.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].0, "room-1");
            assert!(sent[0].1.contains("할 일: 조사해 주세요"));
            assert_eq!(sent[0].2, request_id_for("attempt-1"));
        }
        // 접수 응답만 왔다: 일하는 중이다.
        *dots.after.lock().unwrap() = vec![reply("ack", "받았습니다")];
        let working = backend.observe("attempt-1").await.unwrap();
        assert_eq!(
            (working.delivery, working.phase),
            (Delivery::Observed, Phase::Working)
        );
        // 앞 일의 끝난 턴은 이 일의 끝이 아니다. dot 이 새 턴을 열면 지운다.
        finish_turn(&dots, START - 10_000);
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Working
        );
        dots.listener.lock().unwrap().as_ref().unwrap()(live_state(true));
        assert_eq!(backend.live_turn("room-1"), None);
        // 결과가 왔지만 dot 의 턴이 아직 끝나지 않았다 (subagent 를 기다리면 `interrupted` 이다).
        dots.after
            .lock()
            .unwrap()
            .extend([reply("r1", "결과 1"), reply("r2", "결과 2")]);
        let reads = dots.reads.load(Ordering::SeqCst);
        clock.fetch_add(READ_EVERY_MS, Ordering::SeqCst);
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Working
        );
        assert!(dots.reads.load(Ordering::SeqCst) > reads);
        // 봉투 뒤에 시작한 턴이 정상으로 끝났다: 간격을 기다리지 않고 읽어 답장을 모두 받는다.
        finish_turn(&dots, START + 2_000);
        let done = backend.observe("attempt-1").await.unwrap();
        assert_eq!(done.phase, Phase::Complete);
        assert!(done.recovery_exhausted);
        assert_eq!(
            backend.collect("attempt-1").await.unwrap(),
            "받았습니다\n\n결과 1\n\n결과 2"
        );
        assert_eq!(dots.sent.lock().unwrap().len(), 1);
        backend.forget("attempt-1");
        assert!(backend.collect("attempt-1").await.is_err());
    }

    #[tokio::test]
    async fn the_account_usage_is_read_before_the_send_and_after_the_result() {
        use crate::domain::delegation::usage::UsageWindow;
        let reading = |used| UsageReading {
            account: "acc".into(),
            limit_id: "codex".into(),
            windows: vec![UsageWindow {
                slot: "primary",
                minutes: Some(300),
                resets_at: Some(100),
                used_percent: used,
            }],
        };
        let dots = Arc::new(FakeDots::new());
        *dots.usage.lock().unwrap() = vec![Some(reading(10)), Some(reading(14))];
        let clock = Arc::new(AtomicI64::new(START));
        let backend = backend(dots.clone(), clock.clone());
        backend
            .dispatch(dispatch_request("attempt-1", "조사해 주세요"))
            .await
            .unwrap();
        assert_eq!(
            *dots.usage_reads.lock().unwrap(),
            [0],
            "read once before the send"
        );
        *dots.after.lock().unwrap() = vec![reply("r1", "결과 1")];
        finish_turn(&dots, START + 2_000);
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Complete
        );
        assert_eq!(
            backend.usage_change("attempt-1").await,
            UsageChange::Points(4)
        );
        assert_eq!(*dots.usage_reads.lock().unwrap(), [0, 1]);
        // 앞 읽기가 없는 시도(재시작 뒤)는 뒤를 읽지 않고 모름이다.
        *dots.usage.lock().unwrap() = vec![Some(reading(20))];
        assert_eq!(
            backend.usage_change("restarted").await,
            UsageChange::Unknown
        );
        assert_eq!(dots.usage_reads.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn an_unconfirmed_send_is_found_in_the_room_and_never_sent_again() {
        for send_fails in [false, true] {
            let dots = Arc::new(FakeDots {
                echo: false,
                send_fails,
                ..FakeDots::new()
            });
            let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
            let sent = backend
                .dispatch(dispatch_request("attempt-1", "일"))
                .await
                .unwrap();
            assert_eq!(sent.delivery, Delivery::Uncertain);
            // 방에 봉투가 아직 보이지 않는다: 모르는 채로 사람에게 넘긴다.
            let missing = backend.observe("attempt-1").await.unwrap();
            assert_eq!(
                (missing.delivery, missing.phase, missing.reason.as_deref()),
                (
                    Delivery::Uncertain,
                    Phase::Unknown,
                    Some("dot_envelope_missing")
                )
            );
            assert_eq!(
                dots.sent.lock().unwrap().len(),
                1,
                "send_fails={send_fails}"
            );
        }
        // 방에 같은 요청 id 의 봉투가 있으면 보낸 것으로 확인하고 이어 본다.
        let dots = Arc::new(FakeDots {
            echo: false,
            ..FakeDots::new()
        });
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        backend
            .dispatch(dispatch_request("attempt-1", "일"))
            .await
            .unwrap();
        let mut envelope = reply(ENVELOPE, "봉투");
        envelope.from_dot = false;
        envelope.sender_id = "user-1".into();
        envelope.reply_to = None;
        envelope.request_id = Some(request_id_for("attempt-1"));
        *dots.latest.lock().unwrap() = vec![envelope];
        *dots.items.lock().unwrap() = vec![item("in_progress", &[ENVELOPE])];
        let found = backend.observe("attempt-1").await.unwrap();
        assert_eq!(
            (found.delivery, found.phase),
            (Delivery::Observed, Phase::Working)
        );
        assert_eq!(dots.sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_new_turn_or_a_lost_link_during_the_read_holds_the_finish() {
        let dots = Arc::new(FakeDots::new());
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        backend
            .dispatch(dispatch_request("attempt-1", "일"))
            .await
            .unwrap();
        *dots.after.lock().unwrap() = vec![reply("r1", "결과")];
        // 읽는 도중 dot 이 새 턴을 열었다: 읽기 전에 본 끝난 턴으로 정하지 않고 다음 관찰이 바로 다시 읽는다.
        finish_turn(&dots, START + 2_000);
        dots.new_turn_during_read.store(true, Ordering::SeqCst);
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Working
        );
        let reads = dots.reads.load(Ordering::SeqCst);
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Working
        );
        assert!(dots.reads.load(Ordering::SeqCst) > reads, "read again");
        // 끝난 턴 뒤에 통로가 끊겼다: 모르는 것으로 둔다.
        finish_turn(&dots, START + 3_000);
        dots.listener.lock().unwrap().as_ref().unwrap()(
            crate::application::port::outbound::dots_port::DotLiveState::disconnected("room-1"),
        );
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Working
        );
        // 다시 붙은 첫 상태가 끝난 턴이면 받는다.
        finish_turn(&dots, START + 3_000);
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Complete
        );
        assert_eq!(dots.sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_receipt_without_a_time_takes_the_envelope_time_from_the_room() {
        let dots = Arc::new(FakeDots {
            receipt_at: None,
            ..FakeDots::new()
        });
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        let sent = backend
            .dispatch(dispatch_request("attempt-1", "일"))
            .await
            .unwrap();
        assert_eq!(sent.delivery, Delivery::Accepted);
        *dots.after.lock().unwrap() = vec![reply("r1", "결과")];
        finish_turn(&dots, START + 2_000);
        // 방에 봉투가 아직 보이지 않는다: 끝을 정하지 않는다.
        assert_eq!(
            backend.observe("attempt-1").await.unwrap().phase,
            Phase::Working
        );
        let mut envelope = reply(ENVELOPE, "봉투");
        envelope.from_dot = false;
        envelope.sender_id = "user-1".into();
        envelope.reply_to = None;
        envelope.created_at = "2026-12-16T12:00:00Z".into();
        envelope.request_id = Some(request_id_for("attempt-1"));
        *dots.latest.lock().unwrap() = vec![envelope];
        finish_turn(&dots, START + 2_000);
        let done = backend.observe("attempt-1").await.unwrap();
        assert_eq!(
            (done.delivery, done.phase),
            (Delivery::Observed, Phase::Complete)
        );
        assert_eq!(backend.collect("attempt-1").await.unwrap(), "결과");
        assert_eq!(dots.sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn one_attempt_is_sent_once_even_when_dispatched_twice_or_together() {
        let dots = Arc::new(FakeDots::new());
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        let (first, second) = tokio::join!(
            backend.dispatch(dispatch_request("attempt-1", "일")),
            backend.dispatch(dispatch_request("attempt-1", "일")),
        );
        assert_eq!(first.unwrap().delivery, Delivery::Accepted);
        assert_eq!(second.unwrap().delivery, Delivery::Accepted);
        backend
            .dispatch(dispatch_request("attempt-1", "일"))
            .await
            .unwrap();
        assert_eq!(dots.sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_long_room_is_read_on_across_observes_before_completing() {
        let dots = Arc::new(FakeDots {
            page_size: 1,
            ..FakeDots::new()
        });
        let results: Vec<String> = (1..=MAX_MESSAGE_PAGES + 2)
            .map(|n| format!("r{n}"))
            .collect();
        *dots.after.lock().unwrap() = results.iter().map(|id| reply(id, id)).collect();
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        backend
            .dispatch(dispatch_request("attempt-1", "일"))
            .await
            .unwrap();
        finish_turn(&dots, START + 2_000);
        // 쪽 상한에 닿았다: 완료로 정하지 않는다.
        let partial = backend.observe("attempt-1").await.unwrap();
        assert_eq!(partial.phase, Phase::Working);
        assert_eq!(dots.reads.load(Ordering::SeqCst), MAX_MESSAGE_PAGES);
        // 다음 읽기는 이어서 읽고, 같은 메시지를 두 번 모으지 않는다.
        let done = backend.observe("attempt-1").await.unwrap();
        assert_eq!(done.phase, Phase::Complete);
        assert_eq!(
            backend.collect("attempt-1").await.unwrap(),
            results.join("\n\n")
        );
    }

    #[tokio::test]
    async fn a_restart_accepts_only_one_envelope_sent_by_the_person() {
        let request_id = request_id_for("attempt-7");
        let envelope_like = |id: &str, sender: &str, from_dot: bool| {
            let mut message = reply(id, "봉투");
            message.sender_id = sender.into();
            message.from_dot = from_dot;
            message.reply_to = None;
            message.request_id = Some(request_id.clone());
            message
        };
        for (latest, reason) in [
            (
                vec![
                    envelope_like("a", "user-1", false),
                    envelope_like("b", "user-1", false),
                ],
                "dot_envelope_ambiguous",
            ),
            (vec![envelope_like("a", DOT, true)], "dot_envelope_mismatch"),
            (Vec::new(), "dot_envelope_missing"),
        ] {
            let dots = Arc::new(FakeDots::new());
            *dots.latest.lock().unwrap() = latest;
            let restarted = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
            let unknown = restarted.observe("attempt-7").await.unwrap();
            assert_eq!(
                (unknown.delivery, unknown.phase, unknown.reason.as_deref()),
                (Delivery::Uncertain, Phase::Unknown, Some(reason))
            );
            assert!(dots.sent.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn after_a_restart_the_envelope_is_found_by_its_request_id() {
        let dots = Arc::new(FakeDots::new());
        let mut envelope = reply(ENVELOPE, "봉투");
        envelope.from_dot = false;
        envelope.sender_id = "user-1".into();
        envelope.reply_to = None;
        envelope.created_at = "2026-12-16T11:59:00Z".into();
        envelope.request_id = Some(request_id_for("attempt-7"));
        *dots.latest.lock().unwrap() = vec![reply("other", "다른 일"), envelope];
        *dots.after.lock().unwrap() = vec![reply("r1", "결과")];
        let dots = Arc::new(FakeDots {
            initial_turn: Some(START - 59_000),
            ..Arc::into_inner(dots).unwrap()
        });
        // 보낸 적 없는 새 프로세스이다. 정책은 그 뒤에 꺼졌지만, 묶은 dot 의 방에서 결과를 읽는다.
        *dots.current.lock().unwrap() = None;
        let restarted = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        assert!(restarted.observe("attempt-7").await.is_err());
        // 재시작 뒤 첫 관찰은 읽기 전에 방을 구독해 첫 상태를 받는다. 그 상태가 이미 끝난 턴이다 (봉투 11:59:00 뒤에
        // 시작). 마감이 지난 마지막 관찰이어도 이 한 번으로 결과를 받는다.
        let done = restarted
            .observe_bound("attempt-7", Some(&ROUTE))
            .await
            .unwrap();
        assert_eq!(
            (done.delivery, done.phase),
            (Delivery::Observed, Phase::Complete)
        );
        assert_eq!(restarted.collect("attempt-7").await.unwrap(), "결과");
        assert!(dots.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_unbound_room_or_a_long_envelope_does_not_guess() {
        // dot 구성원이 둘이면 누구의 답인지 모른다: 사람이 본다.
        let dots = Arc::new(FakeDots {
            members: vec![DOT.into(), "calpico-other".into()],
            ..FakeDots::new()
        });
        *dots.after.lock().unwrap() = vec![reply("r1", "결과")];
        let backend = backend(dots.clone(), Arc::new(AtomicI64::new(START)));
        backend
            .dispatch(dispatch_request("attempt-1", "일"))
            .await
            .unwrap();
        let unbound = backend.observe("attempt-1").await.unwrap();
        assert_eq!(
            (unbound.phase, unbound.reason.as_deref()),
            (Phase::Blocked, Some("dot_unbound"))
        );
        // 너무 긴 일은 보내지 않는다.
        let long = "가".repeat(MAX_MESSAGE_CHARS);
        let rejected = backend
            .dispatch(dispatch_request("attempt-2", &long))
            .await
            .unwrap();
        assert_eq!(
            (
                rejected.delivery,
                rejected.phase,
                rejected.reason.as_deref()
            ),
            (Delivery::NotSent, Phase::Failed, Some("rejected"))
        );
        assert_eq!(dots.sent.lock().unwrap().len(), 1);
        assert!(backend.stop("attempt-1").await.is_err());
    }
}
