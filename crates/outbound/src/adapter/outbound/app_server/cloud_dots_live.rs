//! dot 메시지 방의 실시간 상태를 본다 (D-19, dots-integration §4 "실시간"). dot 이 답을 만드는 중인지, 끝났는지를
//! 서비스가 밀어 준다. Desktop 은 이것으로 "생각 중" 표시와 새 답 알림을 만든다.
//!
//! 통로는 둘이고 순서가 있다 (2026-11-14 실계정 확인):
//! 1. `GET /celsius/ws/user` 가 서명된 `websocket_url` 을 준다. 그 WebSocket 에 명령 묶음(JSON 배열)으로 `connect`
//!    와 주제 `calpico-room-live:<방 id>` 의 `subscribe` 를 보낸다.
//! 2. 구독 답을 받은 뒤 `POST /messaging/rooms/{id}/live` (SSE)를 연다. 이 스트림은 `calpico-room-live-ready` 와 ping
//!    만 준다. 열려 있는 동안 서비스가 상태를 WebSocket 의 주제로 민다. SSE 없이 구독만 하면 아무것도 오지 않는다.
//!
//! 읽기만 한다. `websocket_url` 은 서명을 담으므로 로그에 남기지 않는다.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::cloud_dots::CloudDotsRestAdapter;
use super::cloud_upstream::{CONNECT_TIMEOUT, Keepalive, ensure_crypto_provider};
use crate::application::port::outbound::dots_port::{DotLiveListener, DotLiveState};

const LIVE_SOCKET_URL: &str = "https://chatgpt.com/backend-api/celsius/ws/user";
const ROOMS_URL: &str = "https://chatgpt.com/backend-api/messaging/rooms";
const LIVE_TOPIC_PREFIX: &str = "calpico-room-live:";
const CONNECT_COMMAND_ID: u64 = 1;
const SUBSCRIBE_COMMAND_ID: u64 = 2;
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(15);
/// 잠에서 깬 컴퓨터처럼 끊긴 줄 모르는 연결은 답이 없다. 그대로 두면 마지막 상태("일하는 중")가 남는다.
const KEEPALIVE: Keepalive = Keepalive {
    ping_every: Duration::from_secs(25),
    silence_limit: Duration::from_secs(60),
};
/// 다시 붙기 전에 기다리는 시간이다. 실패가 이어지면 두 배씩 늘려 상한에서 멈춘다.
const RECONNECT_FIRST: Duration = Duration::from_secs(5);
const RECONNECT_MAX: Duration = Duration::from_secs(60);

/// 방 하나의 실시간 보기를 시작한다. 돌려준 값을 버리면 보기를 멈추고 연결과 curl 을 정리한다.
pub(super) fn start_room_watch(
    adapter: CloudDotsRestAdapter,
    room_id: String,
    on_state: DotLiveListener,
) -> Box<dyn Send> {
    Box::new(AbortOnDrop(tokio::spawn(run_watch(
        adapter, room_id, on_state,
    ))))
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// 끊기면 다시 붙는다. 끊긴 동안은 `connected: false` 를 한 번 알린다.
async fn run_watch(adapter: CloudDotsRestAdapter, room_id: String, on_state: DotLiveListener) {
    let mut wait = RECONNECT_FIRST;
    loop {
        let mut live_seen = false;
        let outcome = watch_once(&adapter, &room_id, &on_state, &mut live_seen).await;
        if let Err(error) = outcome {
            // 주소(서명)와 토큰은 오류 글자에 넣지 않는다.
            tracing::warn!(error = %format!("{error:#}"), "dots live watch ended");
        }
        on_state(DotLiveState::disconnected(&room_id));
        wait = next_reconnect_wait(wait, live_seen);
        tokio::time::sleep(wait).await;
    }
}

/// 방의 실제 상태를 준 연결이 끊겼으면 처음 간격으로 돌아간다. 상태를 받지 못했으면 간격을 늘린다: 구독은 되고
/// live stream 만 거절될 수도 있다.
fn next_reconnect_wait(previous: Duration, live_seen: bool) -> Duration {
    if live_seen {
        RECONNECT_FIRST
    } else {
        (previous * 2).min(RECONNECT_MAX)
    }
}

async fn watch_once(
    adapter: &CloudDotsRestAdapter,
    room_id: &str,
    on_state: &DotLiveListener,
    live_seen: &mut bool,
) -> Result<()> {
    let descriptor = {
        let adapter = adapter.clone();
        tokio::task::spawn_blocking(move || adapter.get(LIVE_SOCKET_URL, "dots live socket"))
            .await
            .context("the dots live socket request stopped")??
    };
    let socket_url = parse_socket_url(&descriptor)?;
    ensure_crypto_provider();
    let connecting = tokio_tungstenite::connect_async(socket_url.as_str());
    let (mut socket, _response) = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .map_err(|_| anyhow!("the dots live socket did not connect in time"))?
        .map_err(|_| anyhow!("the dots live socket did not connect"))?;
    socket
        .send(Message::text(connect_batch(room_id)))
        .await
        .map_err(|_| anyhow!("the dots live socket closed before the subscription"))?;

    // 구독 답을 받은 뒤에 SSE 를 연다. 공식 앱과 같은 순서이다.
    let subscription = tokio::time::timeout(SUBSCRIBE_TIMEOUT, async {
        while let Some(frame) = socket.next().await {
            if let Ok(Message::Text(text)) = frame
                && let Some(outcome) = subscription_outcome(text.as_str())
            {
                return outcome;
            }
        }
        Err(anyhow!(
            "the dots live socket closed before the subscription"
        ))
    })
    .await
    .map_err(|_| anyhow!("the dots live subscription timed out"))?;
    subscription?;

    // 붙었다는 것만으로는 상태를 알리지 않는다. 서비스의 첫 실제 상태가 "연결됨"을 알린다. 여기서 "연결됨, 일하지
    // 않음"을 먼저 보내면, 끊기기 전에 일하던 방이 아직 일하는 중이어도 받는 쪽이 답이 끝난 것으로 본다.
    let mut live_stream = start_live_stream(adapter, room_id).await?;
    let stream_ended = async move {
        let status = live_stream.wait().await;
        status.map(|status| status.to_string()).unwrap_or_default()
    };
    follow_live_states(
        socket,
        room_id,
        on_state,
        live_seen,
        stream_ended,
        KEEPALIVE,
    )
    .await
}

/// 연결이 끊길 때까지 방의 상태를 알린다. 상태를 하나라도 받았으면 `live_seen` 을 켠다.
async fn follow_live_states<S>(
    mut socket: WebSocketStream<S>,
    room_id: &str,
    on_state: &DotLiveListener,
    live_seen: &mut bool,
    stream_ended: impl Future<Output = String>,
    keepalive: Keepalive,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    tokio::pin!(stream_ended);
    let mut ping = tokio::time::interval(keepalive.ping_every);
    let mut heard_at = tokio::time::Instant::now();
    loop {
        tokio::select! {
            frame = socket.next() => match frame.inspect(|_| heard_at = tokio::time::Instant::now()) {
                Some(Ok(Message::Text(text))) => {
                    // plan 43 M0 조사: 숨은 subagent 의 thread 가 live 상태에 나오는지 원래 프레임을 본다.
                    #[cfg(test)]
                    if std::env::var("AKRA_M0_LIVE_RAW").is_ok() {
                        eprintln!("m0 live {} {}", chrono::Utc::now().format("%H:%M:%S"), text.as_str());
                    }
                    for state in parse_live_states(text.as_str(), room_id) {
                        *live_seen = true;
                        on_state(state);
                    }
                }
                Some(Ok(Message::Close(_))) | None => bail!("the dots live socket closed"),
                Some(Ok(_)) => {}
                Some(Err(_)) => bail!("the dots live socket failed"),
            },
            status = &mut stream_ended => bail!("the dots live stream ended ({status})"),
            _ = ping.tick() => {
                if heard_at.elapsed() > keepalive.silence_limit {
                    bail!("the dots live socket is silent");
                }
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    bail!("the dots live socket closed");
                }
            }
        }
    }
}

/// `connect` 와 주제 구독을 한 묶음으로 보낸다. presence 는 `background` 이다: 이 연결은 화면이 아니라 데몬이다.
fn connect_batch(room_id: &str) -> String {
    serde_json::json!([
        {
            "id": CONNECT_COMMAND_ID,
            "command": { "type": "connect", "presence": { "type": "presence", "state": "background" } },
        },
        {
            "id": SUBSCRIBE_COMMAND_ID,
            "command": { "type": "subscribe", "topic_id": format!("{LIVE_TOPIC_PREFIX}{room_id}") },
        },
    ])
    .to_string()
}

#[derive(Deserialize)]
struct SocketDescriptor {
    websocket_url: String,
}

fn parse_socket_url(descriptor: &str) -> Result<String> {
    let descriptor: SocketDescriptor = serde_json::from_str(descriptor)
        .context("failed to parse the dots live socket response")?;
    if !descriptor.websocket_url.starts_with("wss://") {
        bail!("the dots live socket address is not a secure WebSocket");
    }
    Ok(descriptor.websocket_url)
}

/// 서비스의 프레임은 항목의 배열이다. 구독 명령의 답이 있으면 그 결과이고, 없으면 `None` 이다.
fn subscription_outcome(text: &str) -> Option<Result<()>> {
    let frames: Vec<serde_json::Value> = serde_json::from_str(text).ok()?;
    frames.iter().find_map(|frame| {
        let id = frame.get("id")?.as_u64()?;
        let kind = frame.get("type")?.as_str()?;
        match (id, kind) {
            (SUBSCRIBE_COMMAND_ID, "reply") => Some(Ok(())),
            (CONNECT_COMMAND_ID | SUBSCRIBE_COMMAND_ID, "error") => Some(Err(anyhow!(
                "the dots live socket refused the subscription ({})",
                frame
                    .get("error")
                    .and_then(|error| error.as_str())
                    .unwrap_or("unknown")
            ))),
            _ => None,
        }
    })
}

#[derive(Deserialize)]
struct LiveThread {
    #[serde(default)]
    stream_state: Option<String>,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    turn_status: Option<String>,
    #[serde(default)]
    is_active: Option<bool>,
    #[serde(default)]
    computer_status: Option<String>,
    #[serde(default)]
    activity_status: Option<LiveActivity>,
}

#[derive(Deserialize)]
struct LiveActivity {
    #[serde(default)]
    status_label: Option<String>,
}

/// 프레임에서 이 방의 `calpico-room-live-state` 를 꺼낸다. 다른 주제, 다른 방, 모르는 종류는 버린다.
///
/// 붙는 중(`stream_state: attaching`)인 thread 뿐인 상태도 버린다. 그 상태는 턴의 상태를 아직 모른다
/// (`turn_status: null`). 일하지 않는 것으로 읽으면, 다시 붙은 직후에 답이 끝난 것처럼 보인다. 서비스는 바로 뒤에
/// `attached` 상태를 보낸다 (2026-11-14 실측: 0.6초 뒤).
fn parse_live_states(text: &str, room_id: &str) -> Vec<DotLiveState> {
    let Ok(frames) = serde_json::from_str::<Vec<serde_json::Value>>(text) else {
        return Vec::new();
    };
    frames
        .iter()
        .filter(|frame| frame.get("type").and_then(|kind| kind.as_str()) == Some("message"))
        .filter_map(|frame| frame.get("payload")?.get("payload"))
        .filter(|state| {
            state.get("type").and_then(|kind| kind.as_str()) == Some("calpico-room-live-state")
                && state.get("room_id").and_then(|room| room.as_str()) == Some(room_id)
        })
        .filter_map(|state| {
            let threads: Vec<LiveThread> =
                serde_json::from_value(state.get("threads")?.clone()).ok()?;
            if !threads.is_empty()
                && threads
                    .iter()
                    .all(|thread| thread.stream_state.as_deref() == Some("attaching"))
            {
                return None;
            }
            let working = threads.iter().any(|thread| {
                thread.turn_status.as_deref() == Some("in_progress")
                    || thread.is_active == Some(true)
            });
            Some(DotLiveState {
                room_id: room_id.to_string(),
                connected: true,
                working,
                // 일하는 중일 때만 서비스의 상태 글자를 쓴다. 끝난 턴의 글자는 지난 상태이다.
                activity_label: threads
                    .iter()
                    .filter(|_| working)
                    .find_map(|thread| thread.activity_status.as_ref()?.status_label.clone())
                    .filter(|label| !label.trim().is_empty()),
                using_computer: threads
                    .iter()
                    .any(|thread| thread.computer_status.as_deref() == Some("using_computer")),
                finished_turn_started_at: threads
                    .iter()
                    .filter(|_| !working)
                    .filter(|thread| thread.turn_status.as_deref() == Some("completed"))
                    .filter_map(|thread| uuid_v7_millis(thread.turn_id.as_deref()?))
                    .max(),
            })
        })
        .collect()
}

/// UUIDv7 의 앞 48 비트는 만든 시각(ms)이다. turn id 는 이 모양이다 (2026-12-17 측정: 턴 시작과 맞았다). 다른 판이면 없다.
fn uuid_v7_millis(id: &str) -> Option<i64> {
    let hex: String = id.chars().filter(|char| *char != '-').collect();
    if hex.len() != 32 || !hex.is_ascii() || hex.as_bytes()[12] != b'7' {
        return None;
    }
    i64::from_str_radix(&hex[..12], 16).ok()
}

/// SSE 를 curl 로 연다. 토큰은 stdin 의 config 로만 넘긴다. 본문(ready, ping)은 쓰지 않으므로 버린다. 자식은 값을
/// 버리면 끝난다.
async fn start_live_stream(
    adapter: &CloudDotsRestAdapter,
    room_id: &str,
) -> Result<tokio::process::Child> {
    let (command, config) = adapter.stream_command(&format!("{ROOMS_URL}/{room_id}/live"), "{}")?;
    let mut command = tokio::process::Command::from(command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command
        .spawn()
        .context("failed to start curl for the dots live stream")?;
    let mut stdin = child
        .stdin
        .take()
        .context("the dots live stream has no stdin")?;
    stdin
        .write_all(config.as_bytes())
        .await
        .context("failed to configure the dots live stream")?;
    drop(stdin);
    Ok(child)
}

/// 데몬이 curl 을 띄울 때 콘솔 창이 뜨지 않게 한다.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio_tungstenite::tungstenite::protocol::Role;

    const ROOM: &str = "room1";

    fn state_frame(room: &str, threads: serde_json::Value) -> String {
        serde_json::json!([{
            "type": "message",
            "topic_id": format!("calpico-room-live:{room}"),
            "payload": {
                "type": "calpico-room-live",
                "payload": {
                    "type": "calpico-room-live-state",
                    "version": 1,
                    "room_id": room,
                    "threads": threads,
                    "subscription_id": "sub-1",
                    "revision": 3,
                },
                "metadata": null,
            },
        }])
        .to_string()
    }

    #[test]
    fn the_first_frame_connects_and_subscribes_to_the_room_topic() {
        let batch: serde_json::Value = serde_json::from_str(&connect_batch(ROOM)).unwrap();
        assert_eq!(batch[0]["command"]["type"], "connect");
        assert_eq!(batch[0]["command"]["presence"]["state"], "background");
        assert_eq!(batch[1]["id"], SUBSCRIBE_COMMAND_ID);
        assert_eq!(batch[1]["command"]["type"], "subscribe");
        assert_eq!(batch[1]["command"]["topic_id"], "calpico-room-live:room1");
    }

    #[test]
    fn the_subscription_reply_or_an_error_ends_the_wait() {
        let replies = r#"[{"id":1,"type":"reply","reply":{"type":"connect"}},{"id":2,"type":"reply","reply":{"type":"subscribe","topic_id":"calpico-room-live:room1","recovered":false}}]"#;
        assert!(subscription_outcome(replies).unwrap().is_ok());
        let refused = r#"[{"id":2,"type":"error","error":"not_connected"}]"#;
        let error = subscription_outcome(refused).unwrap().unwrap_err();
        assert!(format!("{error:#}").contains("not_connected"));
        // 연결 답만 있으면 아직 기다린다.
        assert!(
            subscription_outcome(r#"[{"id":1,"type":"reply","reply":{"type":"connect"}}]"#)
                .is_none()
        );
        assert!(subscription_outcome("not json").is_none());
    }

    #[test]
    fn a_turn_in_progress_is_working_with_the_service_label() {
        let frame = state_frame(
            ROOM,
            serde_json::json!([{
                "thread_id": "t1", "stream_state": "attached", "turn_id": "turn-1",
                "turn_status": "in_progress", "is_active": true, "summary": [],
                "activity_status": { "status_type": "thinking", "status_label": "Thinking" },
            }]),
        );
        let states = parse_live_states(&frame, ROOM);
        assert_eq!(
            states,
            vec![DotLiveState {
                room_id: ROOM.to_string(),
                connected: true,
                working: true,
                activity_label: Some("Thinking".to_string()),
                using_computer: false,
                finished_turn_started_at: None,
            }]
        );
    }

    #[test]
    fn a_finished_turn_is_idle_and_drops_the_old_label() {
        let frame = state_frame(
            ROOM,
            serde_json::json!([{
                "thread_id": "t1", "stream_state": "attached", "turn_id": "turn-1",
                "turn_status": "completed", "is_active": false,
                "computer_status": "using_computer",
                "activity_status": { "status_type": "thinking", "status_label": "Thinking" },
            }]),
        );
        let states = parse_live_states(&frame, ROOM);
        assert!(!states[0].working);
        assert_eq!(states[0].activity_label, None);
        assert!(states[0].using_computer);
        // turn id 가 UUIDv7 이 아니면 끝난 턴의 시각을 모른다.
        assert_eq!(states[0].finished_turn_started_at, None);
    }

    #[test]
    fn a_completed_turn_gives_its_start_time_and_an_interrupted_turn_does_not() {
        // 측정 3 의 마지막 턴이다: 05:23:38.687 에 시작했다.
        let turn = |status: &str| {
            state_frame(
                ROOM,
                serde_json::json!([{
                    "thread_id": "t1", "stream_state": "attached",
                    "turn_id": "01a28274-be3f-7587-9677-3326658911b6",
                    "turn_status": status, "is_active": false,
                }]),
            )
        };
        let started = chrono::DateTime::parse_from_rfc3339("2026-12-17T05:23:38.687Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            parse_live_states(&turn("completed"), ROOM)[0].finished_turn_started_at,
            Some(started)
        );
        // `interrupted` 는 dot 이 subagent 를 기다리는 중이다. 끝이 아니다.
        for status in ["interrupted", "in_progress"] {
            assert_eq!(
                parse_live_states(&turn(status), ROOM)[0].finished_turn_started_at,
                None,
                "{status}"
            );
        }
        assert_eq!(uuid_v7_millis("01a28274-be3f-4587-9677-3326658911b6"), None);
        assert_eq!(uuid_v7_millis("turn-1"), None);
    }

    #[test]
    fn a_thread_that_is_still_attaching_says_nothing_about_the_turn() {
        // 다시 붙은 직후의 첫 상태이다. 턴의 상태를 모른다. "일하지 않음"으로 알리면 답이 끝난 것처럼 보인다.
        let attaching = state_frame(
            ROOM,
            serde_json::json!([{
                "thread_id": "t1", "stream_state": "attaching", "turn_id": null,
                "turn_status": null, "is_active": null, "summary": [],
            }]),
        );
        assert!(parse_live_states(&attaching, ROOM).is_empty());
        // 붙은 뒤의 상태는 알린다.
        let attached = state_frame(
            ROOM,
            serde_json::json!([{
                "thread_id": "t1", "stream_state": "attached", "turn_id": "turn-1",
                "turn_status": "in_progress", "is_active": true,
            }]),
        );
        assert!(parse_live_states(&attached, ROOM)[0].working);
    }

    #[test]
    fn other_rooms_other_events_and_replies_are_ignored() {
        assert!(
            parse_live_states(&state_frame("other-room", serde_json::json!([])), ROOM).is_empty()
        );
        let error = r#"[{"type":"message","topic_id":"calpico-room-live:room1","payload":{"type":"calpico-room-live","payload":{"type":"calpico-room-live-error","room_id":"room1","code":"room_unavailable"}}}]"#;
        assert!(parse_live_states(error, ROOM).is_empty());
        assert!(parse_live_states(r#"[{"id":2,"type":"reply","reply":{}}]"#, ROOM).is_empty());
        assert!(parse_live_states("not json", ROOM).is_empty());
    }

    #[test]
    fn the_socket_address_must_be_a_secure_websocket() {
        assert_eq!(
            parse_socket_url(r#"{"websocket_url":"wss://ws.example/p/ws/user/u?verify=x"}"#)
                .unwrap(),
            "wss://ws.example/p/ws/user/u?verify=x"
        );
        assert!(parse_socket_url(r#"{"websocket_url":"ws://plain.example/"}"#).is_err());
        assert!(parse_socket_url("{}").is_err());
    }

    #[test]
    fn reconnect_waits_grow_until_a_live_state_resets_them() {
        let mut wait = RECONNECT_FIRST;
        let mut seen = Vec::new();
        for _ in 0..6 {
            wait = next_reconnect_wait(wait, false);
            seen.push(wait.as_secs());
        }
        assert_eq!(seen, vec![10, 20, 40, 60, 60, 60]);
        assert_eq!(next_reconnect_wait(wait, true), RECONNECT_FIRST);
    }

    /// 서비스가 `frame` 을 보낸 뒤 live stream 이 끝난 연결이다. 방의 상태를 받은 것으로 치는지 돌려준다.
    async fn live_seen_after(frame: String) -> bool {
        let (near, far) = tokio::io::duplex(4096);
        let watch = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
        let mut service = WebSocketStream::from_raw_socket(far, Role::Server, None).await;
        service.send(Message::text(frame)).await.unwrap();
        let on_state: DotLiveListener = Box::new(|_| {});
        let stream_ended = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            "exit status: 22".to_string()
        };
        let mut live_seen = false;
        let error = follow_live_states(
            watch,
            ROOM,
            &on_state,
            &mut live_seen,
            stream_ended,
            KEEPALIVE,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("exit status: 22"), "{error:#}");
        live_seen
    }

    #[tokio::test]
    async fn a_silent_live_socket_ends_the_watch() {
        let (near, _far) = tokio::io::duplex(4096);
        let watch = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
        let on_state: DotLiveListener = Box::new(|_| {});
        let keepalive = Keepalive {
            ping_every: Duration::from_millis(10),
            silence_limit: Duration::from_millis(50),
        };
        let mut live_seen = false;
        let watching = follow_live_states(
            watch,
            ROOM,
            &on_state,
            &mut live_seen,
            std::future::pending(),
            keepalive,
        );
        let error = tokio::time::timeout(Duration::from_secs(5), watching)
            .await
            .expect("the watch must end by itself")
            .unwrap_err();
        assert!(error.to_string().contains("silent"), "{error:#}");
    }

    #[tokio::test]
    async fn a_refused_live_stream_without_a_state_keeps_the_reconnect_wait_growing() {
        let reply = r#"[{"id":2,"type":"reply","reply":{}}]"#.to_string();
        assert!(!live_seen_after(reply).await);
        assert!(live_seen_after(state_frame(ROOM, serde_json::json!([]))).await);
    }

    /// 실계정 읽기 확인이다 (조회만, 메시지를 보내지 않는다). 첫 dot 의 방을 12초 본다. 구독과 SSE 가 되면 서비스가
    /// 현재 상태를 한 번 민다. 받은 상태의 수와 종류만 찍는다.
    /// 수동 실행: `cargo test --lib cloud_dots_live::tests::live_room_watch -- --ignored --nocapture`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "real ChatGPT account and network; run manually"]
    async fn live_room_watch() {
        use crate::application::port::outbound::dots_port::DotsPort;
        let auth_path = super::super::cloud_upstream::codex_auth_path().expect("auth path");
        let adapter = CloudDotsRestAdapter::new(auth_path);
        let dots = {
            let adapter = adapter.clone();
            tokio::task::spawn_blocking(move || adapter.list_dots())
                .await
                .unwrap()
                .expect("the dot list must load")
        };
        let room_id = dots
            .iter()
            .find_map(|dot| dot.messaging_room_id.clone())
            .expect("a dot with a message room");
        let seen: Arc<Mutex<Vec<DotLiveState>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let watch = start_room_watch(
            adapter,
            room_id,
            Box::new(move |state| sink.lock().unwrap().push(state)),
        );
        tokio::time::sleep(Duration::from_secs(12)).await;
        drop(watch);
        let seen = seen.lock().unwrap();
        eprintln!(
            "live: {} states, connected {}, working {}, disconnected {}",
            seen.len(),
            seen.iter().filter(|state| state.connected).count(),
            seen.iter().filter(|state| state.working).count(),
            seen.iter().filter(|state| !state.connected).count()
        );
        assert!(
            seen.iter().any(|state| state.connected),
            "the watch must connect"
        );
    }
}
