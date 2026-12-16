use super::*;
use crate::adapter::outbound::chatgpt_shim::observation::RECEIPT_BYTES_READ;
use serde_json::{Value, json};
use std::io::Write;

const THREAD: &str = "chatgpt-thread-11111111111111111111111111111111";
const START: i64 = 1_796_688_000_000;
const END: i64 = START + 30 * 60_000;

struct Fixture {
    dir: PathBuf,
    file: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = crate::test_utils::platform_safe_temp_dir()
            .join(format!("observation-r1-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("active.lock"), "").unwrap();
        let file = receipt_path(&dir, THREAD).unwrap();
        Self { dir, file }
    }

    fn append(&self, bytes: &[u8]) {
        std::fs::OpenOptions::new()
            .append(true)
            .open(&self.file)
            .unwrap()
            .write_all(bytes)
            .unwrap();
    }

    fn sample(&self, reader: &mut ObservationReader) -> ReceiptActivity {
        reader.activity(&self.dir, THREAD, START, START + 1, "turn-1")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn event(seq: u64, kind: &str, fields: Value) -> String {
    let mut data = json!({
        "schemaVersion": 1, "trust": TRUST, "threadId": THREAD, "seq": seq,
        "mcpSessionFingerprint": "fixture", "expiresAt": END, "event": kind,
        "time": chrono::DateTime::from_timestamp_millis(START).unwrap().to_rfc3339()
    });
    data.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    data.to_string() + "\n"
}

#[test]
fn r1_reads_zero_unchanged_and_only_a_bounded_delta_on_growth() {
    let f = Fixture::new();
    let mut content = event(1, "bound", json!({"capacityPolicy":"negotiatedV1"}));
    for n in 1..=300 {
        content.push_str(&event(
            2 * n,
            "request.received",
            json!({"traceId":n.to_string(), "tool":"exec_command", "pad":" ".repeat(1000)}),
        ));
        content.push_str(&event(
            2 * n + 1,
            "tool.response",
            json!({"traceId":n.to_string(), "tool":"exec_command", "result":{"exitCode":0}}),
        ));
    }
    std::fs::write(&f.file, &content).unwrap();
    let mut reader = ObservationReader::default();
    RECEIPT_BYTES_READ.set(0);
    assert_eq!(f.sample(&mut reader).calls, 300);
    assert_eq!(RECEIPT_BYTES_READ.get(), content.len());
    RECEIPT_BYTES_READ.set(0);
    assert!(f.sample(&mut reader).terminal);
    assert_eq!(RECEIPT_BYTES_READ.get(), 0);

    let partial = event(
        602,
        "request.received",
        json!({"traceId":"new", "tool":"exec_command", "extra":"한글"}),
    );
    let split = partial.find('한').unwrap() + 1;
    f.append(&partial.as_bytes()[..split]);
    assert_eq!(f.sample(&mut reader).receipt.state, Invalid);
    assert!(RECEIPT_BYTES_READ.get() <= split + 2 * ANCHOR_BYTES);
    RECEIPT_BYTES_READ.set(0);
    assert!(!f.sample(&mut reader).terminal);
    assert_eq!(RECEIPT_BYTES_READ.get(), 0);
    f.append(&partial.as_bytes()[split..]);
    let reading = f.sample(&mut reader);
    assert!(reading.pending);
    assert_eq!(reading.calls, 301);
    assert!(!reading.terminal);
    assert!(RECEIPT_BYTES_READ.get() <= partial.len() - split + 2 * ANCHOR_BYTES);
}

#[test]
fn r1_follows_a_fixed_snapshot_and_reads_concurrent_append_on_next_poll() {
    let f = Fixture::new();
    let header = event(1, "bound", json!({}));
    std::fs::write(&f.file, &header).unwrap();
    let mut file = File::open(&f.file).unwrap();
    let stamp = FileStamp::of(&file).unwrap();
    let key = CursorKey {
        path: f.file.clone(),
        since_ms: START,
        attempt: "fixture".into(),
    };
    f.append(
        event(
            2,
            "request.received",
            json!({"traceId":"b","tool":"exec_command"}),
        )
        .as_bytes(),
    );
    let first = ObservationReader::read_snapshot(&mut file, None, &key, THREAD, stamp).unwrap();
    assert_eq!(first.stamp.len, header.len() as u64);
    assert_eq!(first.projection.seq, 1);
    let next = ObservationReader::refresh(&mut file, Some(first), &key, THREAD).unwrap();
    assert_eq!(next.projection.seq, 2);
    assert!(next.projection.sample(START + 1, true).pending);
}

#[test]
fn r1_resynchronizes_after_replacement_shrink_missing_and_sequence_error() {
    let f = Fixture::new();
    let h = event(1, "bound", json!({}));
    let req = event(
        2,
        "request.received",
        json!({"traceId":"trace", "tool":"exec_command"}),
    );
    let answer = event(
        3,
        "tool.response",
        json!({"traceId":"trace", "tool":"exec_command","result":{"exitCode":0}}),
    );
    let closed = h.clone() + &req + &answer;
    let mut reader = ObservationReader::default();
    std::fs::write(&f.file, &closed).unwrap();
    assert!(f.sample(&mut reader).terminal);

    // Equal length and mtime must not hide a generation change.
    let original = FileStamp::of(&File::open(&f.file).unwrap()).unwrap();
    let replacement = f.dir.join("replacement");
    let mut bounded = h.clone();
    bounded.push_str(&" ".repeat(closed.len() - h.len() - 1));
    bounded.push('\n');
    std::fs::write(&replacement, bounded).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(original.modified)
        .unwrap();
    std::fs::rename(replacement, &f.file).unwrap();
    let replaced = FileStamp::of(&File::open(&f.file).unwrap()).unwrap();
    assert_eq!(
        (replaced.len, replaced.modified),
        (original.len, original.modified)
    );
    assert_ne!(replaced.id, original.id);
    assert!(!f.sample(&mut reader).terminal);
    assert_eq!(f.sample(&mut reader).calls, 0);

    std::fs::write(&f.file, &h).unwrap();
    assert_eq!(f.sample(&mut reader).receipt.state, LocalAdvisory);
    f.append(answer.as_bytes()); // Seq=3 without seq=2 is not progress.
    assert_eq!(f.sample(&mut reader).receipt.state, Invalid);
    RECEIPT_BYTES_READ.set(0);
    assert_eq!(f.sample(&mut reader).receipt.state, Invalid);
    assert_eq!(RECEIPT_BYTES_READ.get(), 0);
    std::fs::remove_file(&f.file).unwrap();
    assert_eq!(f.sample(&mut reader).receipt.state, Missing);
    std::fs::write(&f.file, h + &req).unwrap();
    assert!(f.sample(&mut reader).pending);
    assert_eq!(
        reader
            .activity(&f.dir, THREAD, START, END, "turn-1")
            .receipt
            .state,
        Expired
    );
    std::fs::remove_file(f.dir.join("active.lock")).unwrap();
    assert_eq!(f.sample(&mut reader).receipt.state, ChannelUnavailable);
}

#[test]
fn r1_accepts_old_and_new_receipt_shapes_at_exact_bounded_file_sizes() {
    let f = Fixture::new();
    for (limit, policy) in [
        (256 * 1024, None),
        (256 * 1024, Some("legacyReader")),
        (RECEIPT_MAX_BYTES as usize, Some("negotiatedV1")),
    ] {
        for size in [limit - 1, limit, limit + 1] {
            let mut sample = event(1, "bound", json!({"capacityPolicy": policy})).into_bytes();
            while sample.len() < size {
                let take = (size - sample.len()).min(MAX_RECORD_BYTES);
                sample.resize(sample.len() + take - 1, b' ');
                sample.push(b'\n');
            }
            std::fs::write(&f.file, sample).unwrap();
            let mut reader = ObservationReader::default();
            RECEIPT_BYTES_READ.set(0);
            let reading = f.sample(&mut reader);
            if size > RECEIPT_MAX_BYTES as usize {
                assert_eq!(reading.receipt.state, Invalid);
                assert_eq!(RECEIPT_BYTES_READ.get(), 0);
            } else {
                assert_eq!(reading.receipt.state, LocalAdvisory);
                assert_eq!(RECEIPT_BYTES_READ.get(), size);
                assert_eq!(
                    reading.receipt.limit,
                    match policy {
                        None => Some(ToolReceiptLimit::UnknownWriter),
                        Some("legacyReader") => Some(ToolReceiptLimit::LegacyReader),
                        _ => None,
                    }
                );
            }
        }
    }
}

fn poll_fixture(allow: bool) -> String {
    let bound = if allow {
        json!({"observationPollSummaryVersion":1})
    } else {
        json!({})
    };
    [
        event(1, "bound", bound),
        event(
            2,
            "request.received",
            json!({"traceId":"tail", "tool":"read_process_tail"}),
        ),
        event(
            3,
            "tool.response",
            json!({"traceId":"tail", "tool":"read_process_tail", "result":{"running":true}}),
        ),
    ]
    .concat()
}

fn summary(seq: u64, anchor: &str) -> String {
    event(
        seq,
        "poll.summary",
        json!({
            "version":1,"anchorTraceId":anchor,"tool":"read_process_tail",
            "count":64,"firstAt":START,"lastAt":START
        }),
    )
}

#[test]
fn r2_summary_has_no_effect_on_work_progress_or_process_exit() {
    for include_summary in [true, false] {
        let f = Fixture::new();
        std::fs::write(&f.file, poll_fixture(true)).unwrap();
        let mut reader = ObservationReader::default();
        let before = f.sample(&mut reader);
        assert!(before.running);
        let exit_seq = if include_summary {
            f.append(summary(4, "tail").as_bytes());
            let during = f.sample(&mut reader);
            assert_eq!(during.receipt.state, LocalAdvisory);
            assert_eq!(during.calls, before.calls);
            assert_eq!(during.tool_at, before.tool_at);
            assert_eq!(during.response_at, before.response_at);
            assert!(during.running);
            assert!(!during.terminal);
            5
        } else {
            4
        };
        f.append(
            event(
                exit_seq,
                "process.ended",
                json!({"traceId":"tail","result":{"exitCode":7}}),
            )
            .as_bytes(),
        );
        let after = f.sample(&mut reader);
        assert_eq!(after.calls, 1);
        assert!(!after.running);
        assert!(after.terminal);
    }
}

#[test]
fn r2_unnegotiated_summary_mismatched_anchor_and_gapped_sequence_are_invalid() {
    for (allow, appended) in [
        (false, summary(4, "tail")),
        (true, summary(4, "foreign")),
        (true, summary(5, "tail")),
    ] {
        let f = Fixture::new();
        std::fs::write(&f.file, poll_fixture(allow) + &appended).unwrap();
        let reading = f.sample(&mut ObservationReader::default());
        assert_eq!(reading.receipt.state, Invalid);
        assert!(!reading.terminal);
    }
}

#[test]
fn r2_deferred_starts_from_older_turn_do_not_settle_current_or_displace_its_timestamps() {
    let f = Fixture::new();
    std::fs::write(&f.file, poll_fixture(true)).unwrap();
    f.append(event(4, "poll.deferred", json!({
        "version":1,"traceId":"old","tool":"read_process_tail","receivedAt":START-1,"result":{"exitCode":0}
    })).as_bytes());
    let reading = f.sample(&mut ObservationReader::default());
    assert_eq!(reading.receipt.state, LocalAdvisory);
    assert_eq!(reading.calls, 1);
    assert!(reading.running);
    assert!(!reading.terminal);
}

#[test]
fn r2_lost_deferred_reply_leaves_an_unconfirmed_request_even_after_original_exit() {
    let f = Fixture::new();
    std::fs::write(&f.file, poll_fixture(true)).unwrap();
    f.append(
        event(
            4,
            "poll.gap",
            json!({
                "version":1,"traceId":"lost","tool":"read_process_tail","receivedAt":START
            }),
        )
        .as_bytes(),
    );
    f.append(
        event(
            5,
            "process.ended",
            json!({"traceId":"tail","result":{"exitCode":0}}),
        )
        .as_bytes(),
    );
    let reading = f.sample(&mut ObservationReader::default());
    assert_eq!(reading.receipt.state, LocalAdvisory);
    assert!(reading.pending);
    assert!(!reading.running);
    assert!(!reading.terminal);
}
