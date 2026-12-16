//! R0 (#3728): replay the v1 writer boundary through the real shim sampler.
//! Only the last process is real. No browser, account, driver or model is started.

use super::super::observation::RECEIPT_BYTES_READ;
use super::*;
use crate::application::port::outbound::goal_port::GoalExecutorPort;
use crate::domain::goal::{Outcome, ToolReceiptState};
use crate::subprocess::{spawn, wait_with_output_timeout};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

const KEY: &str = "goal-r0";
const START: i64 = 1_797_379_200_000;
const LEGACY: usize = 256 * 1024;
const RESERVE: usize = 1024;
const LAST: usize = 239;

#[test]
#[ignore = "child of the R0 replay; requires the parent-owned stdin pipe"]
fn r0_process_probe() {
    if std::env::var("AKRA_TEST_R0_PROBE").as_deref() == Ok("1") {
        let mut release = [0];
        std::io::stdin().read_exact(&mut release).unwrap();
        assert_eq!(release, *b"x");
        println!("probe released");
    }
}

fn trace(n: usize) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

// The writer fixture checks UTF-8 bytes including LF, not the event count. The
// reserve is for the availability marker, NOT a promised process result.
struct Receipt<'a> {
    room: &'a str,
    file: std::fs::File,
    cap: usize,
    seq: usize,
    sealed: bool,
}

impl Receipt<'_> {
    fn append(&mut self, at: i64, event: &str, data: Value) {
        if self.sealed {
            return;
        }
        let mut record = json!({
            "schemaVersion": 1, "trust": "localAdvisory", "threadId": self.room,
            "mcpSessionFingerprint": format!("hmac-sha256:{}", "a".repeat(64)),
            "expiresAt": START + 12 * 60 * 60_000, "seq": self.seq + 1,
            "time": chrono::DateTime::from_timestamp_millis(at).unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "event": event,
        });
        record
            .as_object_mut()
            .unwrap()
            .extend(data.as_object().unwrap().clone());
        let size = self.size();
        if size + record.to_string().len() + 1 > self.cap - RESERVE {
            record
                .as_object_mut()
                .unwrap()
                .retain(|key, _| data.get(key).is_none());
            record["event"] = json!("channel.unavailable");
            record["reason"] = json!("capacity");
            self.sealed = true;
        }
        writeln!(self.file, "{record}").unwrap();
        self.seq += 1;
        assert!(self.size() <= self.cap);
    }

    fn size(&self) -> usize {
        self.file.metadata().unwrap().len() as usize
    }

    fn history(&mut self) {
        self.append(START, "bound", json!({"sessionBinding":"presenter"}));
        for n in 1..=LAST {
            let running = n <= 120 || n == LAST;
            let tool = if running {
                "exec_command"
            } else {
                "read_process"
            };
            self.append(
                START,
                "request.received",
                json!({"traceId": trace(n), "tool": tool}),
            );
            // Adjust only allowed scalars: 209 five-digit and 30 four-digit durations.
            self.append(START, "tool.response", json!({
                "traceId": trace(n), "tool": tool, "durationMs": if n <= 209 { 10000 } else { 1000 },
                "result": {"outcome":"ok", "running":running, "totalOutputBytes":101,
                    "droppedOutputBytes":0, "timedOut":false, "hasError":false, "bytesRead":0}
            }));
            if n <= 120 {
                self.append(
                    START,
                    "process.ended",
                    json!({"traceId":trace(n), "result":{"exitCode":0}}),
                );
            }
        }
        assert!(!self.sealed);
        assert_eq!((self.seq, self.size()), (599, LEGACY - RESERVE));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Capacity,
    Chat,
}

#[test]
fn observation_loss_and_chat_loss_are_independent() {
    use Fault::*;
    for faults in [
        &[][..],
        &[Capacity],
        &[Chat],
        &[Capacity, Chat],
        &[Chat, Capacity],
    ] {
        replay(faults);
    }
}

fn replay(faults: &[Fault]) {
    let dir = crate::test_utils::platform_safe_temp_dir().join(new_id("akra-r0"));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("active.lock"), []).unwrap();
    let mut host = ChatgptShimState::open(&dir).unwrap();
    host.tool_source = Some(
        serde_json::from_value(json!({
            "connector":{"name":"fixture","appId":"app-fixture"}, "observationDirectory":dir
        }))
        .unwrap(),
    );
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let conn = host.connect(tx);
    let thread = host
        .start_thread(conn, &json!({}), &mut vec![])
        .ok()
        .unwrap();
    let room = thread["thread"]["id"].as_str().unwrap();
    host.submit(room, KEY, "probe", false).unwrap();
    let sends = host.started.len();
    assert_eq!(sends, 1);
    let turn = host.started.pop().unwrap();
    let mut sent = host.store.thread(room).unwrap().turns[0].record.clone();
    sent.send_started = true;
    sent.send_started_at_ms = Some(START);
    host.store.append(StoreRecord::Turn(sent)).unwrap();
    host.goal_activity(KEY).unwrap().page_bound = true;

    let mut child = spawn(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "adapter::outbound::chatgpt_shim::host::recovery_baseline::r0_process_probe",
                "--nocapture",
            ])
            .env("AKRA_TEST_R0_PROBE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .unwrap();
    let mut receipt = Receipt {
        room,
        file: std::fs::File::create(dir.join(format!("thread-{room}.jsonl"))).unwrap(),
        cap: if faults.contains(&Fault::Capacity) {
            LEGACY
        } else {
            16 * 1024 * 1024
        },
        seq: 0,
        sealed: false,
    };
    receipt.history();
    RECEIPT_BYTES_READ.set(0);
    let mut now = START;
    let first = host.sample(room, KEY, now);
    assert_eq!(first.activity.calls, LAST as u64);
    assert!(first.activity.running && !first.activity.terminal);
    let mut lost = None;
    for fault in faults {
        now += 1000;
        match fault {
            Fault::Capacity => {
                receipt.append(
                    now,
                    "request.received",
                    json!({"traceId":trace(LAST + 1), "tool":"read_process"}),
                );
                assert!(receipt.sealed);
                assert_eq!(receipt.seq, 600);
            }
            Fault::Chat => {
                lost = Some(now);
                host.goal_activity(KEY).unwrap().transport_lost_at = lost;
                host.end_turn(
                    &turn,
                    "failed",
                    Some("the Desktop driver has no record of this send".into()),
                );
            }
        }
        let sample = host.sample(room, KEY, now);
        assert_eq!(sample.activity.transport_lost_at, lost);
        assert_eq!(
            sample.state,
            if lost.is_some() {
                Outcome::DriverMissing
            } else {
                Outcome::Live
            }
        );
        assert_eq!(
            sample.activity.tool_receipt.state,
            if receipt.sealed {
                ToolReceiptState::ChannelUnavailable
            } else {
                ToolReceiptState::LocalAdvisory
            }
        );
        assert_eq!(sample.activity.running, !receipt.sealed);
        assert!(!sample.activity.terminal);
        assert!(child.try_wait().unwrap().is_none());
    }

    // Same intent after the fault cannot dispatch a second turn.
    host.submit(room, KEY, "probe", false).unwrap();
    assert!(host.started.is_empty());
    child.take_stdin().unwrap().write_all(b"x").unwrap();
    let result = wait_with_output_timeout(child, "R0 probe", Duration::from_secs(10)).unwrap();
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("probe released"));
    let ended = now + 1000;
    receipt.append(
        ended,
        "process.ended",
        json!({"traceId":trace(LAST),"result":{"exitCode":result.status.code()}}),
    );
    if lost.is_none() {
        host.remember_conversation(
            room,
            "https://chatgpt.com/c/00000000-0000-4000-8000-000000000000",
        )
        .unwrap();
        let mut answer = wire::agent_message("answer", "done");
        answer["akraAnswerSource"] = json!("conversationRecord");
        host.add_item(room, KEY, &answer).unwrap();
        host.end_turn(&turn, "completed", None);
    }
    let sample = host.sample(room, KEY, ended + 2000);
    assert_eq!(sample.activity.terminal, !receipt.sealed);
    assert_eq!(sample.state == Outcome::DriverMissing, lost.is_some());
    assert_eq!(
        matches!(sample.state, Outcome::Complete { exact: true, .. }),
        lost.is_none()
    );
    let latency_ms = sample.activity.response_at.map(|at| ended + 2000 - at);
    assert_eq!(receipt.seq, 600);
    if faults.contains(&Fault::Capacity) {
        assert_eq!(receipt.size(), 261_448);
        assert_eq!(
            sample.activity.tool_receipt.state,
            ToolReceiptState::ChannelUnavailable
        );
        assert_eq!(sample.activity.response_at, None);
        assert_eq!(latency_ms, None);
    } else {
        assert_eq!(receipt.size(), 261_495);
        assert_eq!(
            sample.activity.tool_receipt.state,
            ToolReceiptState::LocalAdvisory
        );
        assert_eq!(sample.activity.response_at, Some(ended));
        assert_eq!(latency_ms, Some(2000));
    }
    eprintln!(
        "R0 {faults:?}: sends={sends} starts=1 terminal={} size={} read={} latency_ms={latency_ms:?}",
        usize::from(sample.activity.terminal),
        receipt.size(),
        RECEIPT_BYTES_READ.get()
    );
    drop(receipt);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}
