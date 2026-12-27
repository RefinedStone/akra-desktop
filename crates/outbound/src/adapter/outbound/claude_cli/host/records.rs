//! Claude Code 의 세션 기록을 읽는다 (plan 17 R7 C4, §6). 터미널에서 한 대화를 보여 주고 이어 가는 데만 쓴다.
//! 비공식 형식이므로 모르는 줄은 건너뛴다. 대화 원문이 있으므로 읽기만 하고 다른 곳에 쓰지 않는다.
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::input::{Image, UNREAD_IMAGE, UserInput};
use super::items::{ItemEvent, ItemReader};
use super::settings::TerminalSettings;
use super::store::{StoredThread, StoredTurn, ThreadRecord, TurnRecord, TurnStatus};
use super::wire;
use crate::domain::parallel_agent_profile::claude_thread_id;

/// 목록에 보일 대화의 수이다. 기록은 수백 개, 수 GB 가 될 수 있다.
const MAX_LISTED: usize = 100;
/// 목록은 파일의 앞(작업 폴더, 첫 글)과 뒤(제목)만 읽는다. 앞은 첫 글이 나올 때까지이고, 이만큼 읽어도 없으면 멈춘다.
const HEAD_BYTES: usize = 1 << 20;
const TAIL_BYTES: u64 = 64 << 10;
const INTERRUPTED: &str = "[Request interrupted by user";

#[derive(Clone)]
pub(super) struct RecordThread {
    pub thread: StoredThread,
    /// `claude -p` 가 시작한 세션이다. Akra 의 작업자와 이 host 의 턴도 그렇다.
    pub automated: bool,
    pub automated_turns: Vec<AutomatedTurn>,
    /// Claude Code 가 이 대화에 적은 PR 의 주소이다. 처음 적은 순서이다.
    pub pull_requests: Vec<String>,
}

/// `claude -p` 가 실행한 턴이다. 이 host 가 실행한 것과 다른 도구가 실행한 것이 있다.
#[derive(Clone)]
pub(super) struct AutomatedTurn {
    pub id: String,
    pub started_at_ms: i64,
    /// 사용자가 나중에 이 턴의 앞으로 되돌렸다. 대화의 턴에는 없다.
    pub rewound: bool,
}

/// 파일이 바뀌었는지 보는 값이다.
type Stamp = (SystemTime, u64);

pub(super) struct ClaudeRecords {
    config_dir: PathBuf,
    /// 보일 것이 없는 파일은 `None` 이다.
    summaries: HashMap<PathBuf, (Stamp, Option<RecordThread>)>,
    /// 화면은 한 대화를 여러 쪽으로 나눠 읽는다. 그때마다 파일을 다시 풀지 않는다.
    last_read: Option<(PathBuf, Stamp, Arc<RecordThread>)>,
    /// 목록이 보는 턴이다. 글은 없고, 파일마다 따로 기억한다.
    outlines: HashMap<PathBuf, (Stamp, Arc<RecordThread>)>,
}

impl ClaudeRecords {
    /// `config_dir` 은 Claude Code 의 설정 폴더이다 (보통 `~/.claude`). 없으면 기록이 없는 것과 같다.
    pub(super) fn new(config_dir: PathBuf) -> Self {
        Self {
            config_dir,
            summaries: HashMap::new(),
            last_read: None,
            outlines: HashMap::new(),
        }
    }

    pub(super) fn terminal_settings(&self) -> TerminalSettings {
        TerminalSettings::read(&self.config_dir)
    }

    /// 최근에 바뀐 대화부터이다. 자동 실행은 세지 않지만 돌려준다: 이 host 의 대화도 그 안에 있다.
    pub(super) fn recent(&mut self) -> Vec<RecordThread> {
        let mut files: Vec<(PathBuf, Stamp)> = project_directories(&self.config_dir)
            .flat_map(|directory| entries(&directory))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "jsonl")
            })
            .filter_map(|path| Some((path.clone(), stamp(&path)?)))
            .collect();
        files.sort_by_key(|(_, (modified, _))| std::cmp::Reverse(*modified));
        let mut listed = Vec::new();
        let mut people = 0;
        for (path, stamp) in files {
            if people == MAX_LISTED {
                break;
            }
            let known = self
                .summaries
                .get(&path)
                .filter(|(known, _)| *known == stamp);
            let summary = match known {
                Some((_, summary)) => summary.clone(),
                None => {
                    let summary = read_summary(&path, stamp);
                    self.summaries.insert(path, (stamp, summary.clone()));
                    summary
                }
            };
            if let Some(summary) = summary {
                people += usize::from(!summary.automated);
                listed.push(summary);
            }
        }
        listed
    }

    /// 대화 하나를 턴까지 읽는다.
    pub(super) fn read(&mut self, session_id: &str) -> Option<Arc<RecordThread>> {
        let (path, stamp) = self.locate(session_id)?;
        if let Some((known_path, known_stamp, record)) = &self.last_read
            && *known_path == path
            && *known_stamp == stamp
        {
            return Some(record.clone());
        }
        let record = Arc::new(read_record(&path, stamp)?);
        self.last_read = Some((path, stamp, record.clone()));
        Some(record)
    }

    /// `read` 와 같지만 턴에 글이 없다. 바뀌지 않은 파일은 다시 읽지 않는다.
    pub(super) fn outline(&mut self, session_id: &str) -> Option<Arc<RecordThread>> {
        let (path, stamp) = self.locate(session_id)?;
        if let Some((known, outline)) = self.outlines.get(&path)
            && *known == stamp
        {
            return Some(outline.clone());
        }
        let mut record = read_record(&path, stamp)?;
        for turn in &mut record.thread.turns {
            turn.items = Vec::new();
        }
        let outline = Arc::new(record);
        self.outlines.insert(path, (stamp, outline.clone()));
        Some(outline)
    }

    pub(super) fn path(&self, session_id: &str) -> Option<PathBuf> {
        Some(self.locate(session_id)?.0)
    }

    fn locate(&self, session_id: &str) -> Option<(PathBuf, Stamp)> {
        // 클라이언트가 준 값이 파일 이름이 된다.
        if session_id.is_empty()
            || !session_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        let path = project_directories(&self.config_dir)
            .map(|directory| directory.join(format!("{session_id}.jsonl")))
            .find(|path| path.is_file())?;
        let stamp = stamp(&path)?;
        Some((path, stamp))
    }

    /// 기록이 마지막으로 바뀐 때이다. 첫 글을 보내기 전의 세션에는 기록이 없다.
    pub(super) fn changed_at_ms(&self, session_id: &str) -> Option<i64> {
        let (_, (modified, _)) = self.locate(session_id)?;
        Some(chrono::DateTime::<chrono::Utc>::from(modified).timestamp_millis())
    }

    /// 이 세션을 연 다른 Claude Code 의 pid 이다. 두 프로세스가 한 세션에 쓰면 기록이 갈라진다.
    pub(super) fn open_elsewhere(&self, session_id: &str) -> Option<u32> {
        self.open_sessions()
            .find(|(_, session)| session["sessionId"] == session_id)
            .map(|(pid, _)| pid)
    }

    /// 터미널의 Claude Code 가 연 세션이다. `claude -p` 는 뺀다: Akra 의 작업자와 이 host 의 턴도 그렇다.
    pub(super) fn terminals(&self) -> impl Iterator<Item = Value> + use<> {
        self.open_sessions()
            .map(|(_, session)| session)
            .filter(|session| !session["entrypoint"].as_str().is_some_and(is_automated))
    }

    /// Claude Code 는 프로세스마다 `sessions/<pid>.json` 을 쓰고, 끝날 때 지운다.
    fn open_sessions(&self) -> impl Iterator<Item = (u32, Value)> + use<> {
        entries(&self.config_dir.join("sessions"))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .filter_map(|path| serde_json::from_slice::<Value>(&std::fs::read(path).ok()?).ok())
            .filter_map(|session| Some((u32::try_from(session["pid"].as_u64()?).ok()?, session)))
            // shortcut: pid 만 본다. 남은 파일의 pid 를 다른 프로세스가 다시 쓰면 잘못 막는다. 그때는 시작 시각도 비교한다.
            .filter(|(pid, _)| crate::process_liveness::process_is_alive(*pid).unwrap_or(false))
    }
}

fn entries(directory: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
}

fn project_directories(config_dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    entries(&config_dir.join("projects"))
}

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn json_lines<T: DeserializeOwned>(bytes: &[u8]) -> impl DoubleEndedIterator<Item = T> {
    bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
}

/// 사람의 첫 글까지의 줄이다. 줄은 끝까지 읽는다: 그림을 붙인 첫 글은 한 줄이 수 MB 일 수 있다.
fn read_head(file: &mut File) -> Option<(Vec<Value>, Prompt)> {
    let mut reader = BufReader::new(file);
    let mut lines = Vec::new();
    let mut length = 0;
    while length < HEAD_BYTES {
        let mut bytes = Vec::new();
        let read = reader.read_until(b'\n', &mut bytes).ok()?;
        if read == 0 {
            break;
        }
        length += read;
        let Ok(line) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let prompt = is_conversation(&line).then(|| prompt(&line)).flatten();
        lines.push(line);
        if let Some(prompt) = prompt {
            return Some((lines, prompt));
        }
    }
    None
}

fn read_record(path: &Path, stamp: Stamp) -> Option<RecordThread> {
    let mut record = read_summary(path, stamp)?;
    let bytes = std::fs::read(path).ok()?;
    let read = read_turns(&bytes, &record.thread.record.cwd, &record.thread.record.id);
    record.thread.turns = read.turns;
    record.automated_turns = read.automated;
    record.pull_requests = read.pull_requests;
    Some(record)
}

fn read_summary(path: &Path, (modified, length): Stamp) -> Option<RecordThread> {
    let mut file = File::open(path).ok()?;
    let (head, prompt) = read_head(&mut file)?;
    let mut tail = Vec::new();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))
        .ok()?;
    file.take(TAIL_BYTES).read_to_end(&mut tail).ok()?;

    let first = |name: &str| head.iter().find_map(|line| line[name].as_str());
    let title = |kind: &str, name: &str| {
        json_lines(&tail)
            .rev()
            .find(|line: &Value| line["type"] == kind)
            .and_then(|line| Some(line[name].as_str()?.to_string()))
    };
    let session_id = path.file_stem()?.to_str()?.to_string();
    // 파일은 말이 없어도 바뀐다: 터미널을 열거나 닫을 때와 요약을 쓸 때이다. 목록은 마지막으로 말한 때로 놓는다.
    let updated_at = json_lines(&tail)
        .rev()
        .find(is_said)
        .and_then(|line| millis(&line))
        .map_or_else(
            || chrono::DateTime::<chrono::Utc>::from(modified).timestamp(),
            |at| at / 1000,
        );
    Some(RecordThread {
        thread: StoredThread {
            record: ThreadRecord {
                id: claude_thread_id(&session_id),
                session_id,
                session_started: true,
                created_at: head
                    .iter()
                    .find_map(millis)
                    .map_or(updated_at, |at| at / 1000),
                updated_at,
                // `--resume` 은 세션을 시작한 폴더에서만 그 세션을 찾는다.
                cwd: first("cwd")?.to_string(),
                preview: prompt.input.preview(),
                chosen_model: None,
                chosen_effort: None,
            },
            name: title("custom-title", "customTitle").or_else(|| title("ai-title", "aiTitle")),
            recap: json_lines(&tail)
                .rev()
                .find(|line: &Value| recap(line).is_some() || is_said(line))
                .and_then(|line| recap(&line).map(str::to_string)),
            turns: Vec::new(),
        },
        automated: first("entrypoint").is_some_and(is_automated),
        automated_turns: Vec::new(),
        pull_requests: Vec::new(),
    })
}

fn is_automated(entrypoint: &str) -> bool {
    entrypoint.starts_with("sdk-")
}

fn millis(line: &Value) -> Option<i64> {
    let at = chrono::DateTime::parse_from_rfc3339(line["timestamp"].as_str()?).ok()?;
    Some(at.timestamp_millis())
}

/// 하위 에이전트의 줄, 사람에게 안 보이는 줄, 압축 요약을 뺀다.
fn is_conversation(line: &Value) -> bool {
    ["isSidechain", "isMeta", "isCompactSummary"]
        .iter()
        .all(|flag| line[flag] != Value::Bool(true))
}

fn is_said(line: &Value) -> bool {
    is_conversation(line)
        && (line["type"] == "user"
            || line["type"] == "assistant"
            || sent_during_turn(line).is_some())
}

/// 이 줄에서 사람이나 Claude 가 한 말이다. 도구의 입력과 출력은 말이 아니다.
pub(super) fn said(line: &Value) -> Vec<String> {
    if !is_conversation(line) {
        return Vec::new();
    }
    if line["type"] == "assistant" {
        let blocks = line["message"]["content"].as_array().into_iter().flatten();
        return blocks
            .filter(|block| block["type"] == "text")
            .filter_map(|block| Some(block["text"].as_str()?.to_string()))
            .collect();
    }
    prompt(line)
        .or_else(|| sent_during_turn(line))
        .map(|prompt| prompt.input.text)
        .into_iter()
        .collect()
}

fn recap(line: &Value) -> Option<&str> {
    if line["type"] != "system" || line["subtype"] != "away_summary" {
        return None;
    }
    let text = line["content"].as_str()?;
    // 터미널에서만 맞는 안내가 붙어 있을 때가 있다.
    let text = text
        .strip_suffix("(turn off recaps in /config)")
        .unwrap_or(text);
    Some(text.trim_end())
}

struct Prompt {
    input: UserInput,
    /// `/model` 같은 명령이다. 답이 없으면 턴으로 보이지 않는다.
    command: bool,
}

/// 사람이 보낸 글이다. 도구 결과, 백그라운드 알림, 명령의 출력은 아니다.
fn prompt(line: &Value) -> Option<Prompt> {
    let origin = &line["origin"]["kind"];
    if line["type"] != "user" || !(origin.is_null() || origin == "human") {
        return None;
    }
    let mut images = Vec::new();
    let text = match &line["message"]["content"] {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            let mut texts = Vec::new();
            for block in blocks {
                match block["type"].as_str()? {
                    "text" => texts.push(block["text"].as_str()?),
                    "image" => match Image::from_block(block) {
                        Some(image) => images.push(image),
                        None => texts.push(UNREAD_IMAGE),
                    },
                    _ => return None,
                }
            }
            texts.join("\n\n")
        }
        _ => return None,
    };
    // Claude 가 명령으로 쓴 기록은 이 태그로 시작한다. 사용자의 글도 태그를 인용할 수 있다.
    if text.trim_start().starts_with("<command-")
        && let Some(name) = tag(&text, "command-name")
    {
        let arguments = tag(&text, "command-args").unwrap_or_default();
        return Some(Prompt {
            input: UserInput {
                text: format!("{name} {arguments}").trim_end().to_string(),
                images,
            },
            command: true,
        });
    }
    let hidden = ["<local-command-", "<bash-stdout>", INTERRUPTED];
    if (text.trim().is_empty() && images.is_empty())
        || hidden.iter().any(|prefix| text.starts_with(prefix))
    {
        return None;
    }
    Some(Prompt {
        input: UserInput { text, images },
        command: false,
    })
}

/// 턴이 도는 동안 사람이 보낸 말이다. Claude Code 는 사용자의 줄이 아니라 첨부로 적는다. 다른 에이전트의 말과 알림도 그렇다.
fn sent_during_turn(line: &Value) -> Option<Prompt> {
    let sent = &line["attachment"];
    if sent["type"] != "queued_command" || sent["origin"]["kind"] != "human" {
        return None;
    }
    prompt(&json!({ "type": "user", "message": { "content": sent["prompt"] } }))
}

fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{name}>"))?;
    Some(rest.split_once(&format!("</{name}>"))?.0.trim())
}

struct Draft {
    turn: StoredTurn,
    items: ItemReader,
    command: bool,
    /// 이 턴의 마지막 글 뒤에 있는 요약이다. 그 뒤에 일이 더 있으면 지난 요약이다.
    recap: Option<Value>,
}

struct TurnsRead {
    /// 사용자가 되돌린(rewind) 가지를 뺀 턴이다.
    turns: Vec<StoredTurn>,
    /// `claude -p` 가 실행한 모든 턴이다.
    automated: Vec<AutomatedTurn>,
    pull_requests: Vec<String>,
}

fn read_turns(bytes: &[u8], cwd: &str, thread_id: &str) -> TurnsRead {
    let branch = Branch::read(bytes);
    let mut automated = Vec::new();
    let mut pull_requests: Vec<String> = Vec::new();
    let mut drafts: Vec<Draft> = Vec::new();
    for line in json_lines::<Value>(bytes) {
        // Claude Code 는 같은 PR 을 여러 번 적는다.
        if line["type"] == "pr-link"
            && let Some(url) = line["prUrl"].as_str()
            && !pull_requests.iter().any(|known| known == url)
        {
            pull_requests.push(url.to_string());
        }
        let Some(id) = line["uuid"].as_str() else {
            continue;
        };
        if !is_conversation(&line) {
            continue;
        }
        let active = branch.lines.contains(id);
        let at = millis(&line);
        if let Some(prompt) = prompt(&line) {
            if line["entrypoint"].as_str().is_some_and(is_automated) {
                automated.push(AutomatedTurn {
                    id: id.to_string(),
                    started_at_ms: at.unwrap_or_default(),
                    rewound: !active,
                });
            }
            if active {
                drafts.push(Draft {
                    turn: StoredTurn {
                        record: TurnRecord {
                            id: id.to_string(),
                            thread_id: thread_id.to_string(),
                            status: TurnStatus::Completed,
                            started_at_ms: at.unwrap_or_default(),
                            completed_at_ms: at,
                            error: None,
                        },
                        items: vec![wire::user_message(&format!("{id}-prompt"), &prompt.input)],
                    },
                    items: ItemReader::new(cwd.to_string()),
                    command: prompt.command,
                    recap: None,
                });
            }
            continue;
        }
        let Some(draft) = drafts.last_mut() else {
            continue;
        };
        if active && is_interruption(&line) {
            draft.turn.record.status = TurnStatus::Interrupted;
        }
        if active && is_said(&line) {
            draft.turn.record.completed_at_ms = at.or(draft.turn.record.completed_at_ms);
            draft.recap = None;
        }
        if active && let Some(sent) = sent_during_turn(&line) {
            draft
                .turn
                .put_item(wire::user_message(&format!("{id}-prompt"), &sent.input));
        }
        if active && let Some(text) = recap(&line) {
            draft.recap = Some(json!({ "type": "akraRecap", "id": id, "text": text }));
        }
        if active && line["subtype"] == "compact_boundary" {
            draft
                .turn
                .put_item(json!({ "type": "contextCompaction", "id": id }));
        }
        // 병렬 도구 호출은 한 메시지의 여러 줄이고, 그중 일부만 부모 경로에 있다. 도구 결과는 `ItemReader` 가
        // 아는 도구의 것만 받는다.
        let message = line["message"]["id"].as_str();
        if active
            || line["type"] == "user"
            || message.is_some_and(|id| branch.messages.contains(id))
        {
            put_events(&mut draft.turn, draft.items.read(&line));
        }
    }
    let last = drafts.len().saturating_sub(1);
    let turns = drafts
        .into_iter()
        .enumerate()
        .filter_map(|(index, mut draft)| {
            // 마지막 턴은 터미널에서 아직 돌 수 있다. 그 도구는 실패한 것이 아니라 끝을 모르는 것이다.
            if index != last {
                put_events(&mut draft.turn, draft.items.finish());
            }
            if draft.command && draft.turn.items.len() == 1 {
                return None;
            }
            draft.turn.items.extend(draft.recap);
            // 글의 id 는 읽을 때마다 새로 생긴다. 쪽을 나눠 읽는 커서는 바뀌지 않는 id 가 필요하다.
            for (index, item) in draft.turn.items.iter_mut().enumerate() {
                if item["type"] == "agentMessage" || item["type"] == "reasoning" {
                    item["id"] = format!("{}-{index}", draft.turn.record.id).into();
                }
            }
            Some(draft.turn)
        })
        .collect();
    TurnsRead {
        turns,
        automated,
        pull_requests,
    }
}

fn is_interruption(line: &Value) -> bool {
    let content = &line["message"]["content"];
    line["type"] == "user"
        && content
            .as_str()
            .or(content[0]["text"].as_str())
            .is_some_and(|text| text.starts_with(INTERRUPTED))
}

fn put_events(turn: &mut StoredTurn, events: Vec<ItemEvent>) {
    for event in events {
        if let ItemEvent::Started(item) | ItemEvent::Completed(item) = event {
            turn.put_item(item);
        }
    }
}

/// 마지막 줄에서 부모를 따라간 줄이다. 사용자가 되돌린 가지는 들지 않는다.
#[derive(Default)]
struct Branch {
    lines: HashSet<String>,
    /// 그 줄들의 API 메시지 id 이다.
    messages: HashSet<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    uuid: String,
    parent_uuid: Option<String>,
    /// 압축한 뒤의 첫 줄은 앞 대화를 이것으로만 가리킨다.
    logical_parent_uuid: Option<String>,
    #[serde(default)]
    is_sidechain: bool,
    message: Option<RowMessage>,
}

#[derive(Deserialize)]
struct RowMessage {
    id: Option<String>,
}

impl Branch {
    fn read(bytes: &[u8]) -> Self {
        let rows: Vec<Row> = json_lines(bytes)
            .filter(|row: &Row| !row.is_sidechain)
            .collect();
        let index: HashMap<&str, usize> = rows
            .iter()
            .enumerate()
            .map(|(at, row)| (row.uuid.as_str(), at))
            .collect();
        let mut branch = Self::default();
        let mut current = rows.len().checked_sub(1);
        while let Some(at) = current {
            let row = &rows[at];
            if !branch.lines.insert(row.uuid.clone()) {
                break;
            }
            branch
                .messages
                .extend(row.message.as_ref().and_then(|message| message.id.clone()));
            let parent = row
                .parent_uuid
                .as_ref()
                .or(row.logical_parent_uuid.as_ref());
            // 모르는 부모이면 바로 앞 줄로 간다. 읽지 못한 한 줄 때문에 앞 대화를 잃지 않는다.
            current = parent.and_then(|parent| {
                index
                    .get(parent.as_str())
                    .copied()
                    .or_else(|| at.checked_sub(1))
            });
        }
        branch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turns(lines: &[Value]) -> Vec<StoredTurn> {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        read_turns(text.as_bytes(), "/w", "claude-s").turns
    }

    fn user(id: &str, parent: Option<&str>, content: Value) -> Value {
        json!({ "type": "user", "uuid": id, "parentUuid": parent, "message": { "content": content } })
    }

    fn assistant(id: &str, parent: &str, block: Value) -> Value {
        json!({ "type": "assistant", "uuid": id, "parentUuid": parent, "message": { "content": [block] } })
    }

    fn prompts(turns: &[StoredTurn]) -> Vec<&str> {
        turns
            .iter()
            .map(|turn| turn.items[0]["content"][0]["text"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn an_unchanged_file_is_outlined_once() {
        let root = std::env::temp_dir().join(format!("akra-outline-{}", std::process::id()));
        let directory = root.join("projects/-w");
        std::fs::create_dir_all(&directory).unwrap();
        let write = |id: &str, prompts: &[&str]| {
            let lines = prompts.iter().enumerate().map(|(index, text)| {
                let mut line = user(&format!("u{index}"), None, json!(text));
                line["cwd"] = json!("/w");
                format!("{line}\n")
            });
            let text: String = lines.collect();
            std::fs::write(directory.join(format!("{id}.jsonl")), text).unwrap();
        };
        write("one", &["first"]);
        write("two", &["second"]);
        let mut records = ClaudeRecords::new(root.clone());
        let one = records.outline("one").unwrap();
        assert!(one.thread.turns.iter().all(|turn| turn.items.is_empty()));
        // 실패한 대화가 여럿이어도 목록은 바뀐 파일만 다시 읽는다.
        records.outline("two").unwrap();
        assert!(Arc::ptr_eq(&one, &records.outline("one").unwrap()));
        write("one", &["first", "one more"]);
        assert!(!Arc::ptr_eq(&one, &records.outline("one").unwrap()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_conversation_is_as_old_as_its_last_words() {
        let root = std::env::temp_dir().join(format!("akra-age-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("s.jsonl");
        let age = |lines: &[Value]| {
            let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
            std::fs::write(&path, text).unwrap();
            let summary = read_summary(&path, stamp(&path).unwrap()).unwrap();
            summary.thread.record.updated_at
        };
        let mut asked = user("u1", None, json!("list"));
        asked["cwd"] = json!("/w");
        // 때가 없는 기록은 파일이 바뀐 때로 놓는다.
        assert!(age(std::slice::from_ref(&asked)) > 1_700_000_000);
        asked["timestamp"] = json!("2026-01-01T00:00:00Z");
        let mut answered = assistant("a1", "u1", json!({ "type": "text", "text": "done" }));
        answered["timestamp"] = json!("2026-01-01T00:01:00Z");
        let recap = json!({ "type": "system", "subtype": "away_summary", "content": "It is done", "timestamp": "2026-01-01T09:00:00Z" });
        assert_eq!(
            age(&[asked, answered, recap, json!({ "type": "mode" })]),
            1_767_225_660
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_a_tool_of_the_last_turn_can_still_run() {
        let bash = |id: &str| json!({ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "ls" } });
        let read = turns(&[
            user("u1", None, json!("list")),
            assistant("a1", "u1", bash("t1")),
            user("u2", Some("a1"), json!("again")),
            assistant("a2", "u2", bash("t2")),
        ]);
        let status = |turn: usize| read[turn].items[1]["status"].clone();
        assert_eq!([status(0), status(1)], ["failed", "inProgress"]);
    }

    #[test]
    fn parallel_tools_and_their_results_stay_in_the_turn() {
        let bash = |id: &str| json!({ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "ls" } });
        let result =
            |id: &str| json!([{ "type": "tool_result", "tool_use_id": id, "content": "a.txt" }]);
        let lines = [
            user("u1", None, json!("list")),
            assistant("a1", "u1", bash("t1")),
            assistant("a2", "a1", bash("t2")),
            // 두 결과의 부모가 다르다. 다음 줄은 뒤의 결과에만 이어진다.
            user("r1", Some("a1"), result("t1")),
            user("r2", Some("a2"), result("t2")),
            assistant("a3", "r2", json!({ "type": "text", "text": "done" })),
            user(
                "i1",
                Some("a3"),
                json!([{ "type": "text", "text": "[Request interrupted by user]" }]),
            ),
        ];
        let read = turns(&lines);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].record.status, TurnStatus::Interrupted);
        let items = &read[0].items;
        assert_eq!(items.len(), 4);
        assert_eq!(items[1]["aggregatedOutput"], "a.txt");
        assert_eq!(items[2]["status"], "completed");
        assert_eq!(items[3]["text"], "done");
        assert_eq!(items[3]["id"], turns(&lines)[0].items[3]["id"]);
    }

    #[test]
    fn a_text_before_a_tool_is_work_and_the_last_text_is_the_answer() {
        let of = |mut line: Value, reason: &str| {
            line["message"]["stop_reason"] = json!(reason);
            line
        };
        let text = |text: &str| json!({ "type": "text", "text": text });
        let bash =
            json!({ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } });
        let read = turns(&[
            user("u1", None, json!("list")),
            of(assistant("a1", "u1", text("looking")), "tool_use"),
            of(assistant("a2", "a1", bash), "tool_use"),
            of(assistant("a3", "a2", text("done")), "end_turn"),
        ]);
        let items = &read[0].items;
        assert_eq!(items[1]["phase"], "commentary");
        assert_eq!(items[3]["phase"], "final_answer");
    }

    #[test]
    fn what_a_person_sent_during_a_turn_is_in_that_turn() {
        let queued = |id: &str, parent: &str, kind: &str, prompt: Value| {
            json!({ "type": "attachment", "uuid": id, "parentUuid": parent, "attachment": {
                "type": "queued_command", "commandMode": "prompt", "origin": { "kind": kind }, "prompt": prompt,
            } })
        };
        let bash =
            json!({ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } });
        let picture = json!([
            { "type": "text", "text": "like this" },
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "aGk=" } },
        ]);
        let read = turns(&[
            user("u1", None, json!("list")),
            assistant("a1", "u1", bash),
            queued("q1", "a1", "human", json!("also the tests")),
            queued("q2", "q1", "peer", json!("a report")),
            queued("q3", "q2", "human", picture),
            assistant("a2", "q3", json!({ "type": "text", "text": "done" })),
        ]);
        assert_eq!(read.len(), 1);
        let items = &read[0].items;
        assert_eq!(items.len(), 5, "{items:?}");
        assert_eq!(items[2]["type"], "userMessage");
        assert_eq!(items[2]["content"][0]["text"], "also the tests");
        assert_eq!(items[3]["content"][1]["url"], "data:image/png;base64,aGk=");
        assert_eq!(items[4]["text"], "done");
    }

    #[test]
    fn a_recap_stays_until_the_turn_goes_on() {
        let recap = |id: &str, parent: &str, text: &str| json!({ "type": "system", "subtype": "away_summary", "uuid": id, "parentUuid": parent, "content": text });
        let answer =
            |id: &str, parent: &str| assistant(id, parent, json!({ "type": "text", "text": "ok" }));
        let mut notice = user("n1", Some("s1"), json!("<task-notification>"));
        notice["origin"] = json!({ "kind": "task-notification" });
        let read = turns(&[
            user("u1", None, json!("build it")),
            answer("a1", "u1"),
            recap("s1", "a1", "old"),
            notice,
            answer("a2", "n1"),
            recap("s2", "a2", "built (turn off recaps in /config)"),
            user("u2", Some("s2"), json!("test it")),
            json!({ "type": "system", "subtype": "compact_boundary", "uuid": "c1", "parentUuid": null, "logicalParentUuid": "u2" }),
            answer("a3", "c1"),
        ]);
        let shown = |turn: &StoredTurn| -> Vec<String> {
            let kinds = turn.items.iter().skip(1);
            kinds
                .map(|item| {
                    let text = item["text"].as_str().unwrap_or_default();
                    format!("{} {text}", item["type"].as_str().unwrap())
                })
                .collect()
        };
        assert_eq!(
            shown(&read[0]),
            ["agentMessage ok", "agentMessage ok", "akraRecap built"]
        );
        assert_eq!(shown(&read[1]), ["contextCompaction ", "agentMessage ok"]);
    }

    #[test]
    fn a_rewound_branch_is_left_out_and_a_compacted_conversation_is_whole() {
        let lines = [
            user("u1", None, json!("first")),
            user("u2", Some("u1"), json!("rewound")),
            user("u3", Some("u1"), json!("second")),
            json!({ "type": "system", "uuid": "c1", "parentUuid": null, "logicalParentUuid": "u3" }),
            json!({ "type": "user", "uuid": "s1", "parentUuid": "c1", "isCompactSummary": true,
                "message": { "content": "summary" } }),
            user("u4", Some("s1"), json!("third")),
        ];
        assert_eq!(prompts(&turns(&lines)), ["first", "second", "third"]);
    }

    #[test]
    fn a_rewound_answer_is_left_out_and_a_parallel_tool_of_the_same_message_stays() {
        let of_message = |mut line: Value, message: &str| {
            line["message"]["id"] = json!(message);
            line
        };
        let bash = |id: &str| json!({ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "ls" } });
        let text = |text: &str| json!({ "type": "text", "text": text });
        let result =
            |id: &str| json!([{ "type": "tool_result", "tool_use_id": id, "content": "a.txt" }]);
        let lines = [
            user("u1", None, json!("list")),
            of_message(assistant("a1", "u1", bash("t1")), "m1"),
            // 같은 메시지의 다른 도구이다. 다음 줄은 이것을 부모로 두지 않는다.
            of_message(assistant("a2", "a1", bash("t2")), "m1"),
            user("r2", Some("a2"), result("t2")),
            user("r1", Some("a1"), result("t1")),
            of_message(assistant("a3", "r1", text("kept")), "m2"),
            of_message(assistant("a4", "a3", text("rewound")), "m3"),
            of_message(assistant("a5", "a4", bash("t3")), "m4"),
            user("r3", Some("a5"), result("t3")),
            user("u2", Some("a3"), json!("next")),
        ];
        let read = turns(&lines);
        assert_eq!(prompts(&read), ["list", "next"]);
        let items = &read[0].items;
        assert_eq!(items.len(), 4, "{items:?}");
        assert!(items[1..3].iter().all(|item| item["status"] == "completed"));
        assert_eq!(items[3]["text"], "kept");
    }

    #[test]
    fn only_what_a_person_sent_starts_a_turn() {
        let command = "<command-name>/review</command-name>\n<command-args>12</command-args>";
        let quoted = "Why does the log show `<command-name>/model</command-name>`?";
        let mut notice = user("n1", Some("a1"), json!("<task-notification>"));
        notice["origin"] = json!({ "kind": "task-notification" });
        let mut meta = user("m1", Some("n1"), json!("caveat"));
        meta["isMeta"] = json!(true);
        let lines = [
            user("u1", None, json!(command)),
            assistant("a1", "u1", json!({ "type": "text", "text": "reviewed" })),
            notice,
            meta,
            user(
                "u2",
                Some("m1"),
                json!("<command-name>/model</command-name>"),
            ),
            user(
                "u3",
                Some("u2"),
                json!("<local-command-stdout>set</local-command-stdout>"),
            ),
            user(
                "u4",
                Some("u3"),
                json!([{ "type": "image" }, { "type": "text", "text": "look" }]),
            ),
            user("u5", Some("u4"), json!(quoted)),
        ];
        let expected = ["/review 12", "[이미지]\n\nlook", quoted];
        assert_eq!(prompts(&turns(&lines)), expected);
    }

    #[test]
    fn a_picture_that_a_person_sent_is_in_the_turn() {
        let source = json!({ "type": "base64", "media_type": "image/png", "data": "aGk=" });
        let blocks = json!([
            { "type": "text", "text": "[Image #1] look" }, { "type": "image", "source": source },
        ]);
        let turns = turns(&[user("u1", None, blocks)]);
        let content = &turns[0].items[0]["content"];
        assert_eq!(content[0]["text"], "[Image #1] look");
        assert_eq!(content[1]["url"], "data:image/png;base64,aGk=");
    }
}
