//! Advisory tool results from the Akra Tunnel observation channel (plan 37 D1, decision A, 2026-12-07).
//!
//! - On, only when `tools.json` names `observationDirectory` and the Tunnel runtime holds its
//!   `active.lock` there. The Tunnel side is `akra-tunnel docs/CHAT_OBSERVATION.md`.
//! - Before a send, a thread without a receipt gets a one-time "presenter" permit. The message asks
//!   ChatGPT to call `akra_bind` with its token first.
//! - After the turn, the receipt's tool responses annotate the record's tool requests, only when the
//!   tool names match one to one in order. Any doubt leaves every request without a result.
//!   A request the record shows without a tool answer is not matched: ChatGPT may not have sent it.
//! - The receipt is `localAdvisory`: the same OS user can write it. It is shown as a reference and is
//!   never used for approval, and the request stays `chatgptExecutionUnverified`.

use crate::domain::goal::{ToolReceipt, ToolReceiptState};
use std::io::Write;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PERMIT_TTL_MS: i64 = 5 * 60_000;
/// The Tunnel refuses a permit that expires more than five minutes after its own clock reads it.
const PERMIT_MARGIN_MS: i64 = 5_000;
// Matches the Tunnel writer cap (16 MiB per receipt, #3727 short-term raise).
// shortcut: each poll re-reads the whole receipt; read only appended bytes in #3729.
const RECEIPT_MAX_BYTES: u64 = 16 * 1024 * 1024;
const TRUST: &str = "localAdvisory";
const BIND_TOOL: &str = "akra_bind";

/// Writes a permit for a thread that has no receipt and returns the line to append to the message.
/// `None`: observation is off, the thread is bound or fenced, the line is longer than `room`
/// (UTF-16 code units), or the permit could not be written.
pub(super) fn bind_request(
    directory: &Path,
    thread_id: &str,
    now_ms: i64,
    room: usize,
    goal: bool,
) -> Option<String> {
    if !directory.join("active.lock").is_file()
        || directory.join(format!("thread-{thread_id}.jsonl")).exists()
    {
        return None;
    }
    let token = format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    );
    let line = format!(
        "Akra: before any other tool, call `{BIND_TOOL}` once with threadId `{thread_id}` and bindingToken `{token}`."
    );
    if line.encode_utf16().count() > room {
        return None;
    }
    let permit = directory.join(format!("permit-{thread_id}.json"));
    // An unconsumed permit of an earlier turn is this shim's own; replace it.
    let _ = std::fs::remove_file(&permit);
    let body = json!({
        "tokenSha256": format!("{:x}", Sha256::digest(token.as_bytes())),
        "expiresAt": now_ms + PERMIT_TTL_MS - PERMIT_MARGIN_MS,
        "sessionBinding": "presenter",
        "goalObservation": goal,
    });
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&permit)
        .and_then(|mut file| file.write_all(body.to_string().as_bytes()));
    if let Err(error) = written {
        tracing::warn!(error = %error, "chatgpt shim observation permit was not written; no binding is requested");
        let _ = std::fs::remove_file(&permit);
        return None;
    }
    Some(line)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    schema_version: u32,
    trust: String,
    thread_id: String,
    seq: u64,
    mcp_session_fingerprint: Option<String>,
    expires_at: Option<i64>,
    trace_id: Option<String>,
    execution: Option<Value>,
    time: String,
    event: String,
    tool: Option<String>,
    duration_ms: Option<u64>,
    result: Option<Value>,
}

/// Adds `akraObservation` to the turn's tool requests when the receipt's responses since `since_ms`
/// match them one to one by tool name and order. `items` are the configured Tunnel connector's
/// requests only. `akra_bind` requests are not observed, so skipped. So are requests the record shows
/// without a tool answer (`akraRecordAnswered: false`): ChatGPT may not have sent them to the Tunnel.
pub(super) fn annotate(
    items: &mut [&mut Value],
    directory: &Path,
    thread_id: &str,
    since_ms: i64,
    request: &str,
) {
    let Some(responses) = responses_since(directory, thread_id, since_ms, request) else {
        return;
    };
    let requests: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item["akraExecution"] == "chatgptExecutionUnverified"
                && item["tool"] != BIND_TOOL
                && !item["tool"].as_str().is_some_and(diagnostic)
                && item["akraRecordAnswered"] != false
        })
        .map(|(index, _)| index)
        .collect();
    let same = requests.len() == responses.len()
        && requests
            .iter()
            .zip(&responses)
            .all(|(&index, event)| items[index]["tool"].as_str() == event.tool.as_deref());
    if requests.is_empty() || !same {
        return;
    }
    for (index, event) in requests.into_iter().zip(responses) {
        let result = event.result.unwrap_or(Value::Null);
        let mut observation = json!({
            "trust": TRUST,
            "outcome": result.get("outcome").cloned().unwrap_or(Value::Null),
            "durationMs": event.duration_ms,
        });
        for key in ["exitCode", "timedOut"] {
            if let Some(value) = result.get(key) {
                observation[key] = value.clone();
            }
        }
        items[index]["akraObservation"] = observation;
    }
}

/// The receipt's tool responses at or after `since_ms`, in order. `None` when the receipt is missing,
/// not this thread's, malformed, or its channel became unavailable in that window.
fn responses_since(
    directory: &Path,
    thread_id: &str,
    since_ms: i64,
    request: &str,
) -> Option<Vec<Event>> {
    let events = read_receipt(directory, thread_id, false)?;
    let mut responses = Vec::new();
    let mut foreign = std::collections::HashSet::new();
    let attempt = format!("{:x}", Sha256::digest(request.as_bytes()));
    for event in events {
        let time = chrono::DateTime::parse_from_rfc3339(&event.time)
            .ok()?
            .timestamp_millis();
        if event.event == "request.received"
            && event
                .execution
                .as_ref()
                .is_some_and(|e| e["attempt"] != attempt)
        {
            foreign.insert(event.trace_id.clone()?);
        }
        if time < since_ms
            || event
                .trace_id
                .as_ref()
                .is_some_and(|trace| foreign.contains(trace))
        {
            continue;
        }
        match event.event.as_str() {
            "process.ended" => continue,
            "channel.unavailable" => return None,
            "tool.response" if !event.tool.as_deref().is_some_and(diagnostic) => {
                responses.push(event)
            }
            _ => {}
        }
    }
    Some(responses)
}

fn receipt_path(directory: &Path, thread_id: &str) -> Option<std::path::PathBuf> {
    (!thread_id.is_empty()
        && thread_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then(|| directory.join(format!("thread-{thread_id}.jsonl")))
}

#[cfg(test)]
thread_local! {
    // Per test thread so unrelated shim polls cannot contaminate the R0 measurement.
    pub(super) static RECEIPT_BYTES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn read_receipt(directory: &Path, thread_id: &str, live: bool) -> Option<Vec<Event>> {
    use std::io::Read;
    let path = receipt_path(directory, thread_id)?;
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > RECEIPT_MAX_BYTES {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(&path)
        .ok()?
        .take(RECEIPT_MAX_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    #[cfg(test)]
    RECEIPT_BYTES_READ.set(RECEIPT_BYTES_READ.get() + text.len());
    if text.len() as u64 > RECEIPT_MAX_BYTES || (live && !text.ends_with('\n')) {
        return None;
    }
    let mut events = Vec::new();
    let mut last_seq = 0;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let event: Event = serde_json::from_str(line).ok()?;
        if event.schema_version != 1
            || event.trust != TRUST
            || event.thread_id != thread_id
            || event.seq <= last_seq
        {
            return None;
        }
        last_seq = event.seq;
        events.push(event);
    }
    if events.first().map(|event| event.event.as_str()) != Some("bound") {
        return None;
    }
    Some(events)
}

#[derive(Default)]
pub(super) struct ReceiptActivity {
    pub(super) receipt: ToolReceipt,
    pub(super) calls: u64,
    pub(super) tool_at: Option<i64>,
    pub(super) response_at: Option<i64>,
    pub(super) pending: bool,
    pub(super) running: bool,
    pub(super) terminal: bool,
}

impl ReceiptActivity {
    pub(super) fn unavailable(state: ToolReceiptState) -> Self {
        Self {
            receipt: ToolReceipt {
                state,
                ..ToolReceipt::default()
            },
            ..Self::default()
        }
    }
}

// Keep diagnostic traffic in the receipt for sequence and trace checks. It
// can never establish activity, progress or process termination for a turn.
fn diagnostic(tool: &str) -> bool {
    matches!(
        tool,
        "akra_peek"
            | "akra_status"
            | "list_processes"
            | "task_list"
            | "task_status"
            | "task_find"
            | "task_events"
            | "task_recover"
            | "task_wait"
            | "task_resume"
            | "chatgpt_image_worker_status"
            | "get_file_export_status"
    )
}

/// Read-only D1 hints for a dispatched turn's time window. Only the
/// conversation is bound by D1. Tool traffic cannot verify task progress.
pub(super) fn activity(
    directory: &Path,
    thread_id: &str,
    since_ms: i64,
    now_ms: i64,
    request: &str,
) -> ReceiptActivity {
    let attempt = format!("{:x}", Sha256::digest(request.as_bytes()));
    use ToolReceiptState::*;

    let invalid = || ReceiptActivity::unavailable(Invalid);
    let channel_active = || directory.join("active.lock").is_file();
    let Some(path) = receipt_path(directory, thread_id) else {
        return invalid();
    };
    match path.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ReceiptActivity::unavailable(if channel_active() {
                Missing
            } else {
                ChannelUnavailable
            });
        }
        Ok(metadata) if metadata.is_file() => {}
        _ => return invalid(),
    }
    let Some(events) = read_receipt(directory, thread_id, true) else {
        return invalid();
    };
    let Some(first) = events.first() else {
        return invalid();
    };
    let (Some(expires), Some(session)) = (
        first.expires_at,
        first
            .mcp_session_fingerprint
            .as_deref()
            .filter(|s| !s.is_empty()),
    ) else {
        return invalid();
    };
    let mut pending = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut running = std::collections::HashMap::new();
    let mut reading = ReceiptActivity::default();
    let mut last_at = None;
    let snapshot = |state, observed_at| ToolReceipt {
        state,
        observed_at,
        expires_at: Some(expires),
    };
    for (index, event) in events.iter().enumerate() {
        if event.expires_at != Some(expires)
            || event.mcp_session_fingerprint.as_deref() != Some(session)
            || event.seq != index as u64 + 1
        {
            return invalid();
        }
        let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(&event.time) else {
            return invalid();
        };
        let at = parsed.timestamp_millis();
        if at > now_ms || at >= expires || last_at.is_some_and(|previous| at < previous) {
            return invalid();
        }
        last_at = Some(at);
        if index == 0 {
            continue;
        }
        if event.event == "channel.unavailable" {
            return ReceiptActivity {
                receipt: snapshot(
                    if now_ms >= expires {
                        Expired
                    } else {
                        ChannelUnavailable
                    },
                    last_at,
                ),
                ..ReceiptActivity::default()
            };
        }
        if event.event == "process.ended" {
            let Some(trace) = event.trace_id.as_deref() else {
                return invalid();
            };
            let Some(belongs) = running.remove(trace) else {
                return invalid();
            };
            if !event
                .result
                .as_ref()
                .is_some_and(|r| r["exitCode"].is_i64())
            {
                return invalid();
            }
            if belongs {
                reading.response_at = Some(at);
                reading.terminal = true;
            }
            continue;
        }
        let (Some(trace), Some(tool)) = (event.trace_id.as_deref(), event.tool.as_deref()) else {
            return invalid();
        };
        if trace.is_empty() || tool.is_empty() {
            return invalid();
        }
        match event.event.as_str() {
            "request.received" if seen.insert(trace) => {
                let belongs = !diagnostic(tool)
                    && event
                        .execution
                        .as_ref()
                        .is_none_or(|e| e["attempt"] == attempt);
                pending.insert(trace, (tool, at, belongs));
                if belongs && at >= since_ms {
                    reading.calls += 1;
                    reading.tool_at = Some(at);
                }
            }
            "tool.response" => {
                let Some((request, started, belongs)) = pending.remove(trace) else {
                    return invalid();
                };
                if request != tool {
                    return invalid();
                }
                let result = event.result.as_ref();
                let current = belongs && started >= since_ms;
                // A later tool response cannot settle another trace, even in the same turn.
                if result.is_some_and(|r| r["running"] == true) {
                    running.insert(trace, current);
                }
                if !current {
                    continue;
                }
                reading.response_at = Some(at);
                reading.terminal =
                    result.is_some_and(|r| r["exitCode"].is_i64() && r["timedOut"] != true);
            }
            _ => return invalid(),
        }
    }
    let state = if now_ms >= expires {
        Expired
    } else if !channel_active() {
        ChannelUnavailable
    } else {
        LocalAdvisory
    };
    let receipt = snapshot(state, last_at);
    if state != LocalAdvisory {
        return ReceiptActivity {
            receipt,
            ..ReceiptActivity::default()
        };
    }
    reading.pending = pending
        .values()
        .any(|(_, at, belongs)| *belongs && *at >= since_ms);
    reading.running = running.values().any(|current| *current);
    reading.terminal &= !reading.pending && !reading.running;
    reading.receipt = receipt;
    reading
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREAD: &str = "chatgpt-thread-0123456789abcdef0123456789abcdef";

    fn directory(name: &str) -> std::path::PathBuf {
        let path = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-shim-observation-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn line(seq: u64, time: &str, event: &str, extra: Value) -> String {
        let mut value = json!({
            "schemaVersion": 1, "trust": TRUST, "threadId": THREAD, "mcpSessionFingerprint": "f",
            "expiresAt": 0, "seq": seq, "time": time, "event": event,
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        value.to_string()
    }

    fn response(seq: u64, tool: &str, outcome: &str) -> String {
        line(
            seq,
            "2026-12-07T00:00:10Z",
            "tool.response",
            json!({
                "traceId": format!("t{seq}"), "tool": tool, "durationMs": 1200,
                "result": { "outcome": outcome, "exitCode": 0, "totalOutputBytes": 9 },
            }),
        )
    }

    fn receipt(directory: &Path, lines: &[String]) {
        std::fs::write(
            directory.join(format!("thread-{THREAD}.jsonl")),
            lines.join("\n") + "\n",
        )
        .unwrap();
    }

    fn request(tool: &str) -> Value {
        json!({ "type": "mcpToolCall", "tool": tool, "akraExecution": "chatgptExecutionUnverified" })
    }

    fn annotate_all(items: &mut [Value], dir: &Path) {
        let mut requests: Vec<&mut Value> = items.iter_mut().collect();
        annotate(&mut requests, dir, THREAD, since(), "test");
    }

    fn since() -> i64 {
        chrono::DateTime::parse_from_rfc3339("2026-12-07T00:00:05Z")
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn a_permit_is_written_only_when_the_tunnel_observes_and_the_thread_has_no_receipt() {
        let dir = directory("permit");
        assert_eq!(bind_request(&dir, THREAD, 1_000, usize::MAX, true), None);
        std::fs::write(dir.join("active.lock"), "").unwrap();
        // A line that would not fit writes no permit.
        assert_eq!(bind_request(&dir, THREAD, 1_000, 100, true), None);
        assert!(!dir.join(format!("permit-{THREAD}.json")).exists());
        let line = bind_request(&dir, THREAD, 1_000, usize::MAX, true).unwrap();
        let token = line.split('`').nth(5).unwrap();
        assert_eq!(token.len(), 64);
        let permit: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join(format!("permit-{THREAD}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(permit["sessionBinding"], "presenter");
        assert_eq!(permit["goalObservation"], true);
        assert_eq!(
            permit["tokenSha256"],
            format!("{:x}", Sha256::digest(token.as_bytes()))
        );
        assert_eq!(
            permit["expiresAt"],
            1_000 + PERMIT_TTL_MS - PERMIT_MARGIN_MS
        );
        assert!(permit.get("expectedSessionFingerprint").is_none());
        // A second turn replaces its own unconsumed permit with a new token.
        let again = bind_request(&dir, THREAD, 2_000, usize::MAX, true).unwrap();
        assert_ne!(again, line);
        receipt(&dir, &[line_bound()]);
        assert_eq!(bind_request(&dir, THREAD, 3_000, usize::MAX, true), None);
    }

    fn line_bound() -> String {
        line(
            1,
            "2026-12-07T00:00:01Z",
            "bound",
            json!({ "sessionBinding": "presenter" }),
        )
    }

    #[test]
    fn matching_responses_annotate_requests_as_advisory_results() {
        let dir = directory("match");
        receipt(
            &dir,
            &[
                line_bound(),
                line(
                    2,
                    "2026-12-07T00:00:02Z",
                    "tool.response",
                    json!({ "tool": "read_file", "result": { "outcome": "ok" } }),
                ),
                line(
                    3,
                    "2026-12-07T00:00:09Z",
                    "request.received",
                    json!({ "traceId": "t4", "tool": "exec_command" }),
                ),
                response(4, "exec_command", "ok"),
                response(5, "read_file", "tool_error"),
            ],
        );
        let mut items = vec![
            request("akra_bind"),
            request("exec_command"),
            request("read_file"),
            json!({ "type": "agentMessage" }),
        ];
        annotate_all(&mut items, &dir);
        assert!(items[0].get("akraObservation").is_none());
        assert_eq!(
            items[1]["akraObservation"],
            json!({ "trust": TRUST, "outcome": "ok", "durationMs": 1200, "exitCode": 0 })
        );
        assert_eq!(items[2]["akraObservation"]["outcome"], "tool_error");
        assert_eq!(items[1]["akraExecution"], "chatgptExecutionUnverified");
        assert!(items[3].get("akraObservation").is_none());
    }

    #[test]
    fn any_doubt_leaves_every_request_without_a_result() {
        let cases: Vec<(&str, Vec<String>, Vec<Value>)> = vec![
            (
                "order",
                vec![
                    line_bound(),
                    response(2, "read_file", "ok"),
                    response(3, "exec_command", "ok"),
                ],
                vec![request("exec_command"), request("read_file")],
            ),
            (
                "count",
                vec![line_bound(), response(2, "exec_command", "ok")],
                vec![request("exec_command"), request("exec_command")],
            ),
            (
                "unavailable",
                vec![
                    line_bound(),
                    response(2, "exec_command", "ok"),
                    line(
                        3,
                        "2026-12-07T00:00:11Z",
                        "channel.unavailable",
                        json!({ "reason": "capacity" }),
                    ),
                ],
                vec![request("exec_command")],
            ),
            (
                "not-bound-first",
                vec![response(1, "exec_command", "ok")],
                vec![request("exec_command")],
            ),
            (
                "seq",
                vec![
                    line_bound(),
                    response(3, "exec_command", "ok"),
                    response(2, "exec_command", "ok"),
                ],
                vec![request("exec_command"), request("exec_command")],
            ),
            (
                "other-trust",
                vec![
                    line_bound(),
                    response(2, "exec_command", "ok").replace(TRUST, "verified"),
                ],
                vec![request("exec_command")],
            ),
        ];
        for (name, lines, mut items) in cases {
            let dir = directory(name);
            receipt(&dir, &lines);
            annotate_all(&mut items, &dir);
            assert!(
                items
                    .iter()
                    .all(|item| item.get("akraObservation").is_none()),
                "{name}"
            );
        }
        let mut items = vec![request("exec_command")];
        annotate_all(&mut items, &directory("missing"));
        assert!(items[0].get("akraObservation").is_none());
    }

    #[test]
    fn peek_in_record_does_not_displace_the_tool_response() {
        let dir = directory("peek-and-tool");
        receipt(&dir, &[line_bound(), response(2, "exec_command", "ok")]);
        let mut items = vec![request("akra_peek"), request("exec_command")];
        annotate_all(&mut items, &dir);
        assert!(items[0].get("akraObservation").is_none());
        assert_eq!(items[1]["akraObservation"]["outcome"], "ok");
    }

    #[test]
    fn peek_diagnostics_cannot_extend_or_complete_a_turn() {
        let dir = directory("peek");
        std::fs::write(dir.join("active.lock"), "").unwrap();
        let now = since() + 10000;
        let mut lines = Vec::new();
        let mut push = |event: &str, data: Value| {
            let seq = lines.len() as u64 + 1;
            let mut value: Value =
                serde_json::from_str(&line(seq, "2026-12-07T00:00:09Z", event, data)).unwrap();
            value["expiresAt"] = json!(now + 60000);
            lines.push(value.to_string());
        };
        push("bound", json!({}));
        push(
            "request.received",
            json!({"traceId":"work","tool":"exec_command"}),
        );
        for i in 0..100 {
            let tool = ["akra_peek", "task_status", "akra_status", "list_processes"][i % 4];
            let id = format!("query-{i}");
            push("request.received", json!({"traceId":id,"tool":tool}));
            push(
                "tool.response",
                json!({"traceId":id,"tool":tool,"result":{"exitCode":0}}),
            );
        }
        receipt(&dir, &lines);
        let a = activity(&dir, THREAD, since(), now, "one");
        assert_eq!(a.calls, 1);
        assert!(a.pending);
        assert!(!a.terminal);
        assert_eq!(a.response_at, None);
        assert_eq!(a.tool_at, Some(since() + 4000));
        lines.pop();
        lines.remove(4);
        receipt(&dir, &lines);
        let broken = activity(&dir, THREAD, since(), now, "one");
        assert_eq!(broken.receipt.state, ToolReceiptState::Invalid);
        assert!(!broken.terminal);
    }

    #[test]
    fn plan40_correlates_only_this_turn_and_expires_without_success() {
        let dir = directory("plan40-live");
        let expiry = since() + 30 * 60_000;
        std::fs::write(dir.join("active.lock"), "").unwrap();
        let live = |seq, time, event, data| {
            let mut v: Value = serde_json::from_str(&line(seq, time, event, data)).unwrap();
            v["expiresAt"] = json!(expiry);
            v.to_string()
        };
        let now = since() + 10_000;
        let get = || activity(&dir, THREAD, since(), now, "test");
        let mut lines = vec![
            live(1, "2026-12-07T00:00:01Z", "bound", json!({})),
            live(
                2,
                "2026-12-07T00:00:02Z",
                "request.received",
                json!({"traceId":"old","tool":"read_file"}),
            ),
            live(
                3,
                "2026-12-07T00:00:07Z",
                "tool.response",
                json!({"traceId":"old","tool":"read_file"}),
            ),
            live(
                4,
                "2026-12-07T00:00:09Z",
                "request.received",
                json!({"traceId":"a","tool":"exec_command"}),
            ),
        ];
        receipt(&dir, &lines);
        let mut delayed = lines.clone();
        let mut request: Value = serde_json::from_str(&delayed[3]).unwrap();
        request["execution"] = json!({"attempt":format!("{:x}",Sha256::digest(b"previous"))});
        delayed[3] = request.to_string();
        receipt(&dir, &delayed);
        assert_eq!(get().calls, 0);
        assert!(!get().pending);
        assert_eq!(activity(&dir, THREAD, since(), now, "previous").calls, 1);
        receipt(&dir, &lines);
        let a = get();
        assert_eq!(a.calls, 1);
        assert_eq!(a.tool_at, Some(since() + 4000));
        assert!(a.response_at.is_none());
        assert!(a.pending);
        assert_eq!(
            activity(&dir, "other", since(), now, "test").receipt.state,
            ToolReceiptState::Missing
        );
        let other = [
            live(1, "2026-12-07T00:00:01Z", "bound", json!({})),
            live(
                2,
                "2026-12-07T00:00:12Z",
                "request.received",
                json!({"traceId":"other","tool":"read_file"}),
            ),
        ];
        let other = other.map(|line| line.replace(THREAD, "other"));
        std::fs::write(dir.join("thread-other.jsonl"), other.join("\n") + "\n").unwrap();
        assert_eq!(activity(&dir, "other", since(), now, "test").calls, 1);
        assert_eq!(get().calls, a.calls);
        assert_eq!(get().receipt.observed_at, a.receipt.observed_at);
        lines.push(live(
            5,
            "2026-12-07T00:00:10Z",
            "tool.response",
            json!({"traceId":"a","tool":"exec_command","result":{"running":true}}),
        ));
        receipt(&dir, &lines);
        let a = get();
        assert!(a.running);
        assert!(!a.pending);
        assert!(!a.terminal);
        assert_eq!(a.response_at, Some(since() + 5000));
        assert_eq!(a.receipt.observed_at, Some(now - 5000));
        assert_eq!(
            activity(&dir, THREAD, since(), expiry - 1, "test").receipt,
            a.receipt
        );
        let mut tracked = lines.clone();
        tracked.push(live(
            6,
            "2026-12-07T00:00:11Z",
            "request.received",
            json!({"traceId":"b","tool":"exec_command"}),
        ));
        tracked.push(live(
            7,
            "2026-12-07T00:00:12Z",
            "tool.response",
            json!({"traceId":"b","tool":"exec_command","result":{"running":true}}),
        ));
        tracked.push(live(
            8,
            "2026-12-07T00:00:13Z",
            "process.ended",
            json!({"traceId":"b","result":{"exitCode":0}}),
        ));
        receipt(&dir, &tracked);
        assert!(get().running && !get().terminal);
        tracked.push(live(
            9,
            "2026-12-07T00:00:14Z",
            "process.ended",
            json!({"traceId":"a","result":{"exitCode":1}}),
        ));
        receipt(&dir, &tracked);
        assert!(get().terminal && !get().running);
        assert_eq!(get().calls, 2);
        tracked.push(live(
            10,
            "2026-12-07T00:00:14Z",
            "process.ended",
            json!({"traceId":"a","result":{"exitCode":1}}),
        ));
        receipt(&dir, &tracked);
        assert_eq!(get().receipt.state, ToolReceiptState::Invalid);
        receipt(&dir, &lines);
        let expired = activity(&dir, THREAD, since(), expiry + 10 * 60_000, "test");
        assert_eq!(expired.receipt.state, ToolReceiptState::Expired);
        assert_eq!(expired.receipt.expires_at, Some(expiry));
        assert!(!expired.terminal);
        assert_eq!(expired.calls, 0);
        lines[4] = live(
            5,
            "2026-12-07T00:00:10Z",
            "tool.response",
            json!({"traceId":"a","tool":"exec_command","result":{"exitCode":0}}),
        );
        receipt(&dir, &lines);
        assert!(get().terminal);
        lines.push(live(
            6,
            "2026-12-07T00:00:11Z",
            "channel.unavailable",
            json!({}),
        ));
        receipt(&dir, &lines);
        assert_eq!(get().receipt.state, ToolReceiptState::ChannelUnavailable);
        lines[5] = live(
            6,
            "2026-12-07T00:00:11Z",
            "request.received",
            json!({"traceId":"b","tool":"read_file","mcpSessionFingerprint":"wrong"}),
        );
        receipt(&dir, &lines);
        assert_eq!(get().receipt.state, ToolReceiptState::Invalid);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
