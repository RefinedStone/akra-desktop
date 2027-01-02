//! shim 전용 JSONL 저장소이다 (plan 37 §5.1, Q-37-1). 한 줄이 기록 하나이다. 기록은 덧붙이기만 하고, 같은
//! id 의 thread 와 turn 은 마지막 줄이 이긴다. 열 때 처음부터 다시 읽어 메모리 상태를 만든다.
//!
//! 쓰기는 파일에 먼저 쓰고 성공한 뒤에만 메모리에 반영한다. 그래서 쓰기에 실패한 기록은 응답에도 나오지 않는다.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::ChatgptDriverInput;
use crate::application::port::outbound::chat_page_driver_port::ApprovalDecision;

/// 저장소 파일의 이름이다. shim 폴더 안에 있다.
const STORE_FILE_NAME: &str = "store.jsonl";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ThreadRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) initial_model: Option<ChatgptDriverInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) client_request: Option<ClientRequestBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) account_binding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) task_scope: Option<WebTaskScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) goal_account_hash: Option<String>,
    pub(super) id: String,
    pub(super) created_at: i64,
    pub(super) updated_at: i64,
    pub(super) cwd: String,
    pub(super) preview: String,
    /// The ChatGPT conversation of this thread (`https://chatgpt.com/c/<id>`). The next turn continues it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) conversation_url: Option<String>,
    /// False on threads stored before plan 38 S4. Those threads refuse new turns (Q-38-5).
    #[serde(default)]
    pub(super) tool_host_recorded: bool,
    /// The tool host chosen at `thread/start` (plan 38 §5.2). `None` with `tool_host_recorded` is "no tools".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) tool_host: Option<ToolHostSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WebTaskScope {
    pub(super) task_id: String,
    pub(super) workspace: String,
}

/// The tool host fields fixed for the thread's life. Turns compare them with the current `tools.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ToolHostSnapshot {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) app_id: String,
    pub(super) location: String,
    pub(super) label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TurnRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) client_request: Option<ClientRequestBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) web_host_id: Option<String>,
    /// The Web Host profile that bound this turn to its own stop. `None`: the turn has no stop scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stop_host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) approval_clicks: Vec<ApprovalClickRecord>,
    /// Also the driver request id of the turn's one send. A restart observes the same id again.
    pub(super) id: String,
    pub(super) thread_id: String,
    /// v2 `TurnStatus` 값이다: `inProgress`, `completed`, `interrupted`, `failed`.
    pub(super) status: String,
    pub(super) started_at: i64,
    pub(super) completed_at: Option<i64>,
    pub(super) duration_ms: Option<i64>,
    /// `failed` 턴의 오류 글이다.
    #[serde(default)]
    pub(super) error: Option<String>,
    #[serde(default)]
    pub(super) stop_requested: bool,
    /// Durable dispatch intent: until a conversation is mapped or no send is proven,
    /// a later turn must not silently create another conversation.
    #[serde(default)]
    pub(super) send_started: bool,
    #[serde(default)]
    pub(super) send_observed: bool,
    /// Exact lower bound for this request's advisory time window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) send_started_at_ms: Option<i64>,
    /// Effective model/effort persisted per turn for inheritance; None is a legacy record (B6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) driver_input: Option<ChatgptDriverInput>,
    /// Immutable goal input on the same record as its request ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) goal_input_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ApprovalClickRecord {
    pub(super) card_id: String,
    pub(super) decision: ApprovalDecision,
    pub(super) state: ApprovalClickState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ApprovalClickState {
    Intent,
    Clicked,
    NotClicked,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ClientRequestBinding {
    pub(super) id: String,
    pub(super) input_hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ItemRecord {
    pub(super) thread_id: String,
    pub(super) turn_id: String,
    /// v2 `ThreadItem` 의 JSON 그대로이다. 뒤 단계(C2, D2)의 항목 종류도 같은 자리에 둔다.
    pub(super) item: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "record", rename_all = "camelCase")]
pub(super) enum StoreRecord {
    Thread(ThreadRecord),
    Turn(TurnRecord),
    Item(ItemRecord),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct StoredTurn {
    pub(super) record: TurnRecord,
    pub(super) items: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct StoredThread {
    pub(super) record: ThreadRecord,
    pub(super) turns: Vec<StoredTurn>,
}

impl StoredThread {
    /// The last turn was refused before sending because the page could not apply its model
    /// choice, as on a plan without the picker. Pinned legacy requests must never fall back to the page.
    pub(super) fn refused_model_choice(&self) -> bool {
        self.turns.last().is_some_and(|turn| {
            let record = &turn.record;
            record.status == "failed"
                && !record.send_started
                && record.driver_input.as_ref().is_some_and(|input| {
                    !matches!(
                        input.model.as_str(),
                        super::model::PAGE_ROW | super::model::LEGACY_ROW
                    )
                })
                && record.error.as_deref().is_some_and(|error| {
                    ["model_unavailable)", "model_unconfirmed)"]
                        .iter()
                        .any(|reason| error.ends_with(reason))
                })
        })
    }
}

pub(super) struct ChatgptShimStore {
    path: PathBuf,
    threads: Vec<StoredThread>,
    #[cfg(test)]
    fail_after: Option<usize>,
}

impl ChatgptShimStore {
    /// `directory` 아래의 저장소를 열고 다시 읽는다. 폴더와 파일이 없으면 만든다.
    pub(super) fn open(directory: &Path) -> Result<Self> {
        crate::private_directory::ensure_private_directory(directory)?;
        let path = directory.join(STORE_FILE_NAME);
        // 바이트로 읽는다. 쓰기가 UTF-8 글자 중간에서 끊겨도 그 줄만 버리고 나머지 기록은 쓴다.
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("failed to read `{}`", path.display()));
            }
        };
        let mut store = Self {
            path,
            threads: Vec::new(),
            #[cfg(test)]
            fail_after: None,
        };
        for (index, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice::<StoreRecord>(line) {
                Ok(record) => store.apply(record),
                // 중간에 끊긴 줄(깨진 UTF-8 포함)은 버린다. 나머지 기록은 그대로 쓴다.
                Err(error) => {
                    tracing::warn!(line = index + 1, error = %error, "skipping a broken chatgpt shim store line")
                }
            }
        }
        Ok(store)
    }

    pub(super) fn threads(&self) -> &[StoredThread] {
        &self.threads
    }

    pub(super) fn thread(&self, thread_id: &str) -> Option<&StoredThread> {
        self.threads
            .iter()
            .find(|thread| thread.record.id == thread_id)
    }

    /// 파일에 쓰지 못한 기록을 이 실행의 메모리에만 반영한다. 다시 열면 사라진다.
    pub(super) fn remember(&mut self, record: StoreRecord) {
        self.apply(record);
    }

    /// 기록을 파일에 쓰고, 성공하면 메모리에 반영한다.
    pub(super) fn append(&mut self, record: StoreRecord) -> Result<()> {
        #[cfg(test)]
        if let Some(remaining) = self.fail_after {
            if remaining == 0 {
                self.fail_after = None;
                anyhow::bail!("injected store write failure");
            }
            self.fail_after = Some(remaining - 1);
        }
        let line = serde_json::to_string(&record).context("failed to encode a store record")?;
        self.write_line(&line)?;
        self.apply(record);
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fail_append_after(&mut self, successful_writes: usize) {
        self.fail_after = Some(successful_writes);
    }

    fn write_line(&self, line: &str) -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("failed to open `{}`", self.path.display()))?;
        // 앞선 쓰기가 줄 중간에서 끊겼으면 (프로세스 종료, 디스크 부족) 그 조각을 먼저 끝낸다. 그러지 않으면 새
        // 기록이 조각에 붙어, 다시 읽을 때 함께 버려진다.
        let separator = if ends_mid_line(&mut file)? { "\n" } else { "" };
        file.write_all(format!("{separator}{line}\n").as_bytes())
            .and_then(|()| file.flush())
            .with_context(|| format!("failed to write `{}`", self.path.display()))
    }

    fn apply(&mut self, record: StoreRecord) {
        match record {
            StoreRecord::Thread(record) => self.apply_thread(record),
            StoreRecord::Turn(record) => self.apply_turn(record),
            StoreRecord::Item(record) => self.apply_item(record),
        }
    }

    fn apply_thread(&mut self, record: ThreadRecord) {
        match self.thread_mut(&record.id) {
            Some(thread) => thread.record = record,
            None => self.threads.push(StoredThread {
                record,
                turns: Vec::new(),
            }),
        }
    }

    fn apply_turn(&mut self, record: TurnRecord) {
        let Some(thread) = self.thread_mut(&record.thread_id) else {
            return;
        };
        match thread
            .turns
            .iter_mut()
            .find(|turn| turn.record.id == record.id)
        {
            Some(turn) => turn.record = record,
            None => thread.turns.push(StoredTurn {
                record,
                items: Vec::new(),
            }),
        }
    }

    fn apply_item(&mut self, record: ItemRecord) {
        let Some(turn) = self.thread_mut(&record.thread_id).and_then(|thread| {
            thread
                .turns
                .iter_mut()
                .find(|turn| turn.record.id == record.turn_id)
        }) else {
            return;
        };
        let id = record.item.get("id").cloned();
        match turn
            .items
            .iter_mut()
            .find(|item| id.is_some() && item.get("id") == id.as_ref())
        {
            Some(item) => *item = record.item,
            None => turn.items.push(record.item),
        }
    }

    fn thread_mut(&mut self, thread_id: &str) -> Option<&mut StoredThread> {
        self.threads
            .iter_mut()
            .find(|thread| thread.record.id == thread_id)
    }
}

fn ends_mid_line(file: &mut std::fs::File) -> Result<bool> {
    let length = file
        .metadata()
        .context("failed to inspect the store")?
        .len();
    if length == 0 {
        return Ok(false);
    }
    let mut last = [0_u8; 1];
    file.seek(SeekFrom::Start(length - 1))
        .and_then(|_| file.read_exact(&mut last))
        .context("failed to read the end of the store")?;
    Ok(last[0] != b'\n')
}
