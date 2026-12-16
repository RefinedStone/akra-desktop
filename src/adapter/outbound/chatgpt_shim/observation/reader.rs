//! Incremental local-advisory projection for the live goal poll.
use super::{
    Event, RECEIPT_MAX_BYTES, ReceiptActivity, TRUST, diagnostic, process_poll, receipt_path,
};
use crate::domain::goal::{ToolReceipt, ToolReceiptLimit, ToolReceiptState::*};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(test)]
mod tests;

const MAX_RECORD_BYTES: usize = 64 * 1024;
const CURSOR_COUNT: usize = 4;
const ANCHOR_BYTES: usize = 256;

// Scoped to one shim. Only the four latest sampled turns retain projections.
#[derive(Default)]
pub(in super::super) struct ObservationReader {
    cursors: VecDeque<(CursorKey, Cursor)>,
}

#[derive(PartialEq, Eq)]
struct CursorKey {
    path: PathBuf,
    since_ms: i64,
    attempt: String,
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    id: (u64, u64),
    len: u64,
    modified: SystemTime,
}

impl FileStamp {
    fn of(file: &File) -> Option<Self> {
        let metadata = file.metadata().ok()?;
        Some(Self {
            id: file_id(file)?,
            len: metadata.len(),
            modified: metadata.modified().ok()?,
        })
    }
}

#[cfg(unix)]
fn file_id(file: &File) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata().ok()?;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn file_id(file: &File) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed handle and the output remain valid for the call.
    (unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } != 0).then_some(
        (
            u64::from(information.dwVolumeSerialNumber),
            (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow),
        ),
    )
}

struct RunningTrace {
    tool: String,
    current: bool,
    response_at: i64,
}

#[derive(Default)]
struct Projection {
    binding: Option<(i64, String, Option<ToolReceiptLimit>)>,
    seen: HashSet<String>,
    pending: HashMap<String, (String, bool)>,
    running: HashMap<String, RunningTrace>,
    pending_count: usize,
    running_count: usize,
    reading: ReceiptActivity,
    last_at: Option<i64>,
    seq: u64,
    sealed: bool,
    poll_summaries: bool,
}

impl Projection {
    fn apply(&mut self, event: Event, key: &CursorKey, thread_id: &str) -> Option<()> {
        if event.schema_version != 1
            || event.trust != TRUST
            || event.thread_id != thread_id
            || event.seq != self.seq + 1
            || self.sealed
        {
            return None;
        }
        let at = chrono::DateTime::parse_from_rfc3339(&event.time)
            .ok()?
            .timestamp_millis();
        let expires = event.expires_at?;
        let session = event
            .mcp_session_fingerprint
            .as_deref()
            .filter(|s| !s.is_empty())?;
        if at >= expires || self.last_at.is_some_and(|last| at < last) {
            return None;
        }
        if let Some((bound_expires, bound_session, _)) = &self.binding {
            if expires != *bound_expires || session != bound_session {
                return None;
            }
        } else {
            if event.event != "bound" {
                return None;
            }
            let limit = match event.capacity_policy.as_deref() {
                Some("negotiatedV1") => None,
                Some("legacyReader") => Some(ToolReceiptLimit::LegacyReader),
                _ => Some(ToolReceiptLimit::UnknownWriter),
            };
            self.binding = Some((expires, session.to_owned(), limit));
            self.poll_summaries = event.observation_poll_summary_version == Some(1);
        }
        self.seq = event.seq;
        self.last_at = Some(at);
        if self.seq == 1 {
            return Some(());
        }
        if event.event == "channel.unavailable" {
            self.sealed = true;
            return Some(());
        }
        if event.event == "process.ended" {
            let trace = event.trace_id.as_deref()?;
            let running = self.running.remove(trace)?;
            if !event.result.is_some_and(|r| r["exitCode"].is_i64()) {
                return None;
            }
            if running.current {
                self.running_count -= 1;
                self.reading.response_at = Some(at);
                self.reading.terminal = true;
            }
            return Some(());
        }
        if event.event == "poll.summary" {
            let anchor = self.running.get(event.anchor_trace_id.as_deref()?)?;
            let first = event.first_at?;
            let last = event.last_at?;
            return (self.poll_summaries
                && event.version == Some(1)
                && process_poll(&anchor.tool)
                && event.tool.as_deref() == Some(anchor.tool.as_str())
                && event.count.is_some_and(|count| (1..=64).contains(&count))
                && anchor.response_at <= first
                && first <= last
                && last <= at
                && event.trace_id.is_none()
                && event.result.is_none()
                && event.execution.is_none())
            .then_some(());
        }
        let (trace, tool) = (event.trace_id?, event.tool?);
        if trace.is_empty() || tool.is_empty() {
            return None;
        }
        match event.event.as_str() {
            "request.received" => self.start(trace, tool, at, event.execution, key),
            "tool.response" => self.respond(trace, tool, at, event.result),
            "poll.deferred" | "poll.gap"
                if self.poll_summaries && process_poll(&tool) && event.version == Some(1) =>
            {
                // A deferred request keeps its original turn window, even if
                // the RPC settles after newer records have already arrived.
                let received_at = event.received_at?;
                if received_at < 0 || received_at > at {
                    return None;
                }
                self.start(
                    trace.clone(),
                    tool.clone(),
                    received_at,
                    event.execution,
                    key,
                )?;
                if event.event == "poll.deferred" {
                    event.result.as_ref()?.as_object()?;
                    self.respond(trace, tool, at, event.result)
                } else {
                    event.result.is_none().then_some(())
                }
            }
            _ => None,
        }
    }

    fn start(
        &mut self,
        trace: String,
        tool: String,
        at: i64,
        execution: Option<serde_json::Value>,
        key: &CursorKey,
    ) -> Option<()> {
        if !self.seen.insert(trace.clone()) {
            return None;
        }
        let current = at >= key.since_ms
            && !diagnostic(&tool)
            && execution
                .as_ref()
                .is_none_or(|e| e["attempt"] == key.attempt);
        if current {
            self.pending_count += 1;
            self.reading.calls += 1;
            self.reading.tool_at = Some(self.reading.tool_at.map_or(at, |last| last.max(at)));
        }
        self.pending.insert(trace, (tool, current));
        Some(())
    }

    fn respond(
        &mut self,
        trace: String,
        tool: String,
        at: i64,
        result: Option<serde_json::Value>,
    ) -> Option<()> {
        let (request, current) = self.pending.remove(&trace)?;
        if request != tool {
            return None;
        }
        if result.as_ref().is_some_and(|r| r["running"] == true) {
            self.running.insert(
                trace,
                RunningTrace {
                    tool,
                    current,
                    response_at: at,
                },
            );
            self.running_count += usize::from(current);
        }
        if current {
            // A later response never settles another trace, even in this turn.
            self.pending_count -= 1;
            self.reading.response_at = Some(at);
            self.reading.terminal =
                result.is_some_and(|r| r["exitCode"].is_i64() && r["timedOut"] != true);
        }
        Some(())
    }

    fn sample(&self, now_ms: i64, channel_active: bool) -> ReceiptActivity {
        let Some((expires, _, limit)) = &self.binding else {
            return ReceiptActivity::unavailable(Invalid);
        };
        if self.last_at.is_some_and(|at| at > now_ms) {
            return ReceiptActivity::unavailable(Invalid);
        }
        let state = if now_ms >= *expires {
            Expired
        } else if self.sealed || !channel_active {
            ChannelUnavailable
        } else {
            LocalAdvisory
        };
        let receipt = ToolReceipt {
            state,
            observed_at: self.last_at,
            expires_at: Some(*expires),
            limit: *limit,
        };
        if state != LocalAdvisory {
            return ReceiptActivity {
                receipt,
                ..ReceiptActivity::default()
            };
        }
        let mut reading = self.reading.clone();
        reading.receipt = receipt;
        reading.pending = self.pending_count != 0;
        reading.running = self.running_count != 0;
        reading.terminal &= !reading.pending && !reading.running;
        reading
    }
}

struct Cursor {
    stamp: FileStamp,
    prefix: Vec<u8>,
    tail: Vec<u8>,
    partial: Vec<u8>,
    projection: Projection,
    invalid: bool,
}

fn read_at(file: &mut File, offset: u64, count: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; count];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    #[cfg(test)]
    super::RECEIPT_BYTES_READ.set(super::RECEIPT_BYTES_READ.get() + bytes.len());
    Some(bytes)
}

fn open_regular(path: &Path) -> Option<File> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

impl ObservationReader {
    pub(in super::super) fn activity(
        &mut self,
        directory: &Path,
        thread_id: &str,
        since_ms: i64,
        now_ms: i64,
        request: &str,
    ) -> ReceiptActivity {
        let Some(path) = receipt_path(directory, thread_id) else {
            return ReceiptActivity::unavailable(Invalid);
        };
        let key = CursorKey {
            path,
            since_ms,
            attempt: format!("{:x}", Sha256::digest(request.as_bytes())),
        };
        let previous = self
            .cursors
            .iter()
            .position(|(k, _)| k == &key)
            .and_then(|index| self.cursors.remove(index))
            .map(|(_, cursor)| cursor);
        let active = || directory.join("active.lock").is_file();
        let Some(mut file) = open_regular(&key.path) else {
            let state = match key.path.symlink_metadata() {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if active() {
                        Missing
                    } else {
                        ChannelUnavailable
                    }
                }
                _ => Invalid,
            };
            return ReceiptActivity::unavailable(state);
        };
        let Some(cursor) = Self::refresh(&mut file, previous, &key, thread_id) else {
            return ReceiptActivity::unavailable(Invalid);
        };
        let mut reading = cursor.projection.sample(now_ms, active());
        if cursor.invalid || (!cursor.partial.is_empty() && reading.receipt.state == LocalAdvisory)
        {
            // Never expose an earlier terminal result while the next record is partial.
            reading = ReceiptActivity::unavailable(Invalid);
        }
        self.cursors.push_front((key, cursor));
        self.cursors.truncate(CURSOR_COUNT);
        reading
    }

    fn refresh(
        file: &mut File,
        previous: Option<Cursor>,
        key: &CursorKey,
        thread_id: &str,
    ) -> Option<Cursor> {
        let stamp = FileStamp::of(file)?;
        Self::read_snapshot(file, previous, key, thread_id, stamp)
    }

    fn read_snapshot(
        file: &mut File,
        previous: Option<Cursor>,
        key: &CursorKey,
        thread_id: &str,
        stamp: FileStamp,
    ) -> Option<Cursor> {
        if stamp.len > RECEIPT_MAX_BYTES {
            return None;
        }
        let mut cursor = previous
            .filter(|cursor| {
                if cursor.stamp == stamp {
                    return true;
                }
                // An append preserves the ends of the previous snapshot. A changed file ID,
                // shrink or observed rewrite restarts from zero.
                !cursor.invalid
                    && cursor.stamp.id == stamp.id
                    && cursor.stamp.len < stamp.len
                    && read_at(file, 0, cursor.prefix.len()).as_ref() == Some(&cursor.prefix)
                    && read_at(
                        file,
                        cursor.stamp.len - cursor.tail.len() as u64,
                        cursor.tail.len(),
                    )
                    .as_ref()
                        == Some(&cursor.tail)
            })
            .unwrap_or_else(|| Cursor {
                stamp: FileStamp {
                    id: stamp.id,
                    len: 0,
                    modified: stamp.modified,
                },
                prefix: Vec::new(),
                tail: Vec::new(),
                partial: Vec::new(),
                projection: Projection::default(),
                invalid: false,
            });
        let offset = cursor.stamp.len;
        if stamp.len != offset {
            let delta = read_at(file, offset, (stamp.len - offset) as usize)?;
            let prefix_needed = ANCHOR_BYTES - cursor.prefix.len();
            cursor
                .prefix
                .extend_from_slice(&delta[..prefix_needed.min(delta.len())]);
            let tail_count = delta.len().min(ANCHOR_BYTES);
            let keep = cursor.tail.len().min(ANCHOR_BYTES - tail_count);
            cursor.tail.drain(..cursor.tail.len() - keep);
            cursor
                .tail
                .extend_from_slice(&delta[delta.len() - tail_count..]);
            for part in delta.split_inclusive(|byte| *byte == b'\n') {
                if cursor.partial.len() + part.len() > MAX_RECORD_BYTES {
                    cursor.invalid = true;
                    break;
                }
                if part.ends_with(b"\n") {
                    let line = if cursor.partial.is_empty() {
                        part
                    } else {
                        cursor.partial.extend_from_slice(part);
                        &cursor.partial
                    };
                    if !line.iter().all(u8::is_ascii_whitespace)
                        && serde_json::from_slice(line)
                            .ok()
                            .and_then(|event| cursor.projection.apply(event, key, thread_id))
                            .is_none()
                    {
                        cursor.invalid = true;
                        break;
                    }
                    cursor.partial.clear();
                } else {
                    cursor.partial.extend_from_slice(part);
                }
            }
        }
        // Compare to the current path, not only our read handle. A complete append after the
        // snapshot may wait until the next poll, but a swap or shrink cannot publish old state.
        let after = FileStamp::of(&open_regular(&key.path)?)?;
        if after.id != stamp.id
            || after.len < stamp.len
            || after.len > RECEIPT_MAX_BYTES
            || (after.len == stamp.len && after.modified != stamp.modified)
        {
            return None;
        }
        cursor.stamp = stamp;
        Some(cursor)
    }
}
