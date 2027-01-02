//! Claude host 의 JSONL 저장소이다 (plan 17 R7 §9 의 2). 한 줄이 기록 하나이다. 같은 id 는 마지막 줄이 이긴다.
//! 이 host 가 실행하고 stream-json 으로 받은 턴만 둔다. 터미널의 턴은 `super::records` 가 Claude 의 기록에서 읽는다.
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const STORE_FILE_NAME: &str = "store.jsonl";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ThreadRecord {
    pub id: String,
    pub session_id: String,
    /// 모델의 첫 출력을 받은 세션만 `--resume` 으로 잇는다. 그 전에 멈춘 실행은 이어 갈 기록이 없을 수 있다.
    pub session_started: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub cwd: String,
    pub preview: String,
    /// 이 대화에서 고른 값이다. 없으면 사용자의 터미널 설정을 따른다.
    pub chosen_model: Option<String>,
    pub chosen_effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TurnRecord {
    pub id: String,
    pub thread_id: String,
    pub status: TurnStatus,
    pub started_at_ms: i64,
    pub completed_at_ms: Option<i64>,
    pub error: Option<String>,
}

/// v2 `TurnStatus` 의 값이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum TurnStatus {
    InProgress,
    Completed,
    Interrupted,
    Failed,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "record", rename_all = "camelCase")]
pub(super) enum StoreRecord {
    Thread(ThreadRecord),
    Turn(TurnRecord),
    #[serde(rename_all = "camelCase")]
    Item {
        thread_id: String,
        turn_id: String,
        /// v2 `ThreadItem` 의 JSON 그대로이다.
        item: Value,
    },
}

#[derive(Clone)]
pub(super) struct StoredTurn {
    pub record: TurnRecord,
    pub items: Vec<Value>,
    /// 아이템의 id 가 있는 자리이다. 한 턴의 아이템은 수천 개일 수 있다.
    places: HashMap<String, usize>,
}

impl StoredTurn {
    pub(super) fn new(record: TurnRecord) -> Self {
        Self {
            record,
            items: Vec::new(),
            places: HashMap::new(),
        }
    }

    /// 같은 id 의 아이템은 제자리에서 바꾼다.
    pub(super) fn put_item(&mut self, item: Value) {
        let id = item["id"].as_str().unwrap_or_default();
        match self.places.get(id) {
            Some(&at) => self.items[at] = item,
            None => {
                self.places.insert(id.to_string(), self.items.len());
                self.items.push(item);
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct StoredThread {
    pub record: ThreadRecord,
    /// Claude 의 기록에 있는 제목이다. 파일에 쓰지 않는다.
    pub name: Option<String>,
    /// 사용자가 자리를 비운 사이에 Claude Code 가 쓴 한 줄 요약이다. 그 뒤에 일이 있었으면 없다. 파일에 쓰지 않는다.
    pub recap: Option<String>,
    /// 사람이나 Claude 가 마지막으로 말한 때이다. `updated_at` 은 터미널을 열거나 닫을 때와 요약을 쓸 때에도 바뀐다. 파일에 쓰지 않는다.
    pub said_at: Option<i64>,
    pub turns: Vec<StoredTurn>,
}

pub(super) struct ClaudeHostStore {
    path: PathBuf,
    threads: Vec<StoredThread>,
}

impl ClaudeHostStore {
    pub(super) fn open(directory: &Path) -> Result<Self> {
        crate::private_directory::ensure_private_directory(directory)?;
        let path = directory.join(STORE_FILE_NAME);
        // 바이트로 읽는다. 쓰기가 글자 중간에서 끊겨도 그 줄만 버린다.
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
        };
        // 끊긴 줄에 다음 기록이 붙지 않게 줄을 끝낸다.
        if bytes.last().is_some_and(|byte| *byte != b'\n') {
            store.write(b"\n")?;
        }
        for (index, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice(line) {
                Ok(record) => store.remember(record),
                Err(error) => {
                    tracing::warn!(line = index + 1, error = %error, "skipping a broken claude host store line");
                }
            }
        }
        Ok(store)
    }

    pub(super) fn threads(&self) -> &[StoredThread] {
        &self.threads
    }

    pub(super) fn thread(&self, id: &str) -> Option<&StoredThread> {
        self.threads.iter().find(|thread| thread.record.id == id)
    }

    /// 파일에 먼저 쓴다. 쓰지 못한 기록은 메모리에도 반영하지 않는다.
    pub(super) fn append(&mut self, record: StoreRecord) -> Result<()> {
        let mut line = serde_json::to_vec(&record).context("failed to encode a store record")?;
        line.push(b'\n');
        self.write(&line)?;
        self.remember(record);
        Ok(())
    }

    fn write(&self, bytes: &[u8]) -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("failed to open `{}`", self.path.display()))?;
        file.write_all(bytes)
            .with_context(|| format!("failed to write `{}`", self.path.display()))
    }

    /// 메모리에만 반영한다. 다시 열면 사라진다.
    pub(super) fn remember(&mut self, record: StoreRecord) {
        match record {
            StoreRecord::Thread(record) => match self.thread_mut(&record.id) {
                Some(thread) => thread.record = record,
                None => self.threads.push(StoredThread {
                    record,
                    name: None,
                    recap: None,
                    said_at: None,
                    turns: Vec::new(),
                }),
            },
            StoreRecord::Turn(record) => {
                let Some(thread) = self.thread_mut(&record.thread_id) else {
                    return;
                };
                match thread
                    .turns
                    .iter_mut()
                    .find(|turn| turn.record.id == record.id)
                {
                    Some(turn) => turn.record = record,
                    None => thread.turns.push(StoredTurn::new(record)),
                }
            }
            StoreRecord::Item {
                thread_id,
                turn_id,
                item,
            } => {
                if let Some(turn) = self.turn_mut(&thread_id, &turn_id) {
                    turn.put_item(item);
                }
            }
        }
    }

    /// 받고 있는 답에 조각을 붙인다. 메모리에만 둔다: 다 받은 답이 파일에 간다.
    pub(super) fn push_text(&mut self, turn: &TurnRecord, item_id: &str, delta: &str) {
        let item = self
            .turn_mut(&turn.thread_id, &turn.id)
            .and_then(|turn| turn.items.iter_mut().find(|item| item["id"] == item_id));
        if let Some(Value::String(text)) = item.and_then(|item| item.get_mut("text")) {
            text.push_str(delta);
        }
    }

    fn turn_mut(&mut self, thread_id: &str, turn_id: &str) -> Option<&mut StoredTurn> {
        self.thread_mut(thread_id)?
            .turns
            .iter_mut()
            .find(|turn| turn.record.id == turn_id)
    }

    fn thread_mut(&mut self, id: &str) -> Option<&mut StoredThread> {
        self.threads
            .iter_mut()
            .find(|thread| thread.record.id == id)
    }
}
