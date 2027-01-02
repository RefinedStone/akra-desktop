//! 기록 파일 하나를 턴으로 읽는다. Claude Code 는 파일의 뒤에 줄을 붙이기만 한다. 며칠 쓴 대화의 기록은 수백 MB 이고 도는 동안
//! 몇 초마다 바뀌므로, 한 번 읽은 파일은 새 줄만 읽는다.
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use super::items::{ItemEvent, ItemReader};
use super::records::{
    AutomatedTurn, Prompt, RecordThread, is_automated, is_conversation, is_interruption, is_said,
    millis, prompt, recap, sent_during_turn,
};
use super::store::{StoredTurn, ThreadRecord, TurnRecord, TurnStatus};
use super::wire;

/// 앞서 읽은 파일이 그대로인지 볼 만큼의 끝이다.
const SEAM_BYTES: usize = 256;

pub(super) struct TurnReader {
    cwd: String,
    thread_id: String,
    /// 여기까지 읽었다.
    offset: u64,
    /// `offset` 바로 앞의 바이트이다.
    seam: Vec<u8>,
    branch: Branch,
    drafts: Vec<Draft>,
    /// `claude -p` 가 실행한 모든 턴이다.
    automated: Vec<AutomatedTurn>,
    pull_requests: Vec<String>,
}

struct Draft {
    turn: StoredTurn,
    items: ItemReader,
    command: bool,
    /// 이 턴의 마지막 글 뒤에 있는 요약이다. 그 뒤에 일이 더 있으면 지난 요약이다.
    recap: Option<Value>,
}

impl TurnReader {
    pub(super) fn new(thread: &ThreadRecord) -> Self {
        Self::start(thread.cwd.clone(), thread.id.clone())
    }

    fn start(cwd: String, thread_id: String) -> Self {
        Self {
            cwd,
            thread_id,
            offset: 0,
            seam: Vec::new(),
            branch: Branch::default(),
            drafts: Vec::new(),
            automated: Vec::new(),
            pull_requests: Vec::new(),
        }
    }

    pub(super) fn read(&mut self, path: &Path) -> io::Result<()> {
        if !self.go_on(path)? {
            *self = Self::start(
                std::mem::take(&mut self.cwd),
                std::mem::take(&mut self.thread_id),
            );
            self.go_on(path)?;
        }
        Ok(())
    }

    /// 새 줄만 읽는다. 파일이 이어지지 않거나 사용자가 대화를 되돌렸으면 `false` 이다.
    fn go_on(&mut self, path: &Path) -> io::Result<bool> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(self.offset - self.seam.len() as u64))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let Some(new) = bytes.strip_prefix(self.seam.as_slice()) else {
            return Ok(false);
        };
        let whole = whole_lines(new);
        if !self.add(&new[..whole])? {
            return Ok(false);
        }
        self.offset += whole as u64;
        let read = &bytes[..self.seam.len() + whole];
        self.seam = read[read.len().saturating_sub(SEAM_BYTES)..].to_vec();
        Ok(true)
    }

    fn add(&mut self, bytes: &[u8]) -> io::Result<bool> {
        let rows = rows(bytes)?;
        if !self.branch.extend(&rows) {
            return Ok(false);
        }
        for (_, range) in rows.iter().filter(|(row, _)| row.shown) {
            if let Ok(line) = serde_json::from_slice(&bytes[range.clone()]) {
                self.put(&line);
            }
        }
        Ok(true)
    }

    pub(super) fn describe(&self, record: &mut RecordThread) {
        record.thread.turns = self.turns();
        record.automated_turns = self.automated.clone();
        record.pull_requests = self.pull_requests.clone();
    }

    /// 사용자가 되돌린(rewind) 가지를 뺀 턴이다. 답이 없는 명령은 턴이 아니다.
    fn turns(&self) -> Vec<StoredTurn> {
        self.drafts
            .iter()
            .filter(|draft| !draft.command || draft.turn.items.len() > 1)
            .map(|draft| {
                let mut turn = draft.turn.clone();
                turn.items.extend(draft.recap.clone());
                turn
            })
            .collect()
    }

    fn put(&mut self, line: &Value) {
        // Claude Code 는 같은 PR 을 여러 번 적는다.
        if line["type"] == "pr-link"
            && let Some(url) = line["prUrl"].as_str()
            && !self.pull_requests.iter().any(|known| known == url)
        {
            self.pull_requests.push(url.to_string());
        }
        let Some(id) = line["uuid"].as_str() else {
            return;
        };
        if !is_conversation(line) {
            return;
        }
        let active = self.branch.lines.contains(id);
        let at = millis(line);
        if let Some(prompt) = prompt(line) {
            if line["entrypoint"].as_str().is_some_and(is_automated) {
                self.automated.push(AutomatedTurn {
                    id: id.to_string(),
                    started_at_ms: at.unwrap_or_default(),
                    rewound: !active,
                });
            }
            if active {
                self.branch.fix(id);
                self.start_turn(id, at, &prompt);
            }
            return;
        }
        let Some(draft) = self.drafts.last_mut() else {
            return;
        };
        if active && is_interruption(line) {
            self.branch.fix(id);
            draft.turn.record.status = TurnStatus::Interrupted;
        }
        if active && let Some(sent) = sent_during_turn(line) {
            self.branch.fix(id);
            draft
                .turn
                .put_item(wire::user_message(&format!("{id}-prompt"), &sent.input));
        }
        if active && let Some(text) = recap(line) {
            self.branch.fix(id);
            draft.recap = Some(json!({ "type": "akraRecap", "id": id, "text": text }));
        }
        if active && line["type"] == "system" && line["subtype"] == "permission_denied" {
            self.branch.fix(id);
        }
        if active && line["subtype"] == "compact_boundary" {
            self.branch.fix(id);
            draft
                .turn
                .put_item(json!({ "type": "contextCompaction", "id": id }));
        }
        // 병렬 도구 호출은 한 메시지의 여러 줄이고, 그중 일부만 부모 경로에 있다. 도구 결과는 `ItemReader` 가
        // 아는 도구의 것만 받는다.
        let message = line["message"]["id"].as_str();
        if active && line["type"] == "assistant" && message.is_none() {
            self.branch.fix(id);
        }
        let in_branch = active || message.is_some_and(|id| self.branch.messages.contains(id));
        if in_branch || line["type"] == "user" {
            let events = draft.items.read(line);
            if !events.is_empty() || (in_branch && is_said(line)) {
                draft.said(at);
            }
            if active && events.is_empty() && line["type"] != "assistant" && is_said(line) {
                self.branch.fix(id);
            }
            draft.put_events(events);
        }
    }

    fn start_turn(&mut self, id: &str, at: Option<i64>, prompt: &Prompt) {
        // 마지막 턴은 터미널에서 아직 돌 수 있다. 그 도구는 실패한 것이 아니라 끝을 모르는 것이다.
        if let Some(last) = self.drafts.last_mut() {
            let unfinished = last.items.finish();
            last.put_events(unfinished);
        }
        let mut turn = StoredTurn::new(TurnRecord {
            id: id.to_string(),
            thread_id: self.thread_id.clone(),
            status: TurnStatus::Completed,
            started_at_ms: at.unwrap_or_default(),
            completed_at_ms: at,
            error: None,
        });
        turn.put_item(wire::user_message(&format!("{id}-prompt"), &prompt.input));
        self.drafts.push(Draft {
            turn,
            items: ItemReader::new(self.cwd.clone()),
            command: prompt.command,
            recap: None,
        });
    }
}

impl Draft {
    fn said(&mut self, at: Option<i64>) {
        self.turn.record.completed_at_ms = at.or(self.turn.record.completed_at_ms);
        self.recap = None;
    }

    fn put_events(&mut self, events: Vec<ItemEvent>) {
        for event in events {
            match event {
                // 글의 id 는 읽을 때마다 새로 생긴다. 쪽을 나눠 읽는 커서는 바뀌지 않는 id 가 필요하다. 다 쓴 글은 시작과 끝이
                // 함께 오므로 끝만 넣는다.
                ItemEvent::Started(item) if is_text(&item) => {}
                ItemEvent::Completed(mut item) if is_text(&item) => {
                    let at = self.turn.items.len();
                    item["id"] = format!("{}-{at}", self.turn.record.id).into();
                    self.turn.put_item(item);
                }
                ItemEvent::Started(item) | ItemEvent::Completed(item) => self.turn.put_item(item),
                ItemEvent::TextDelta { .. } => {}
            }
        }
    }
}

fn is_text(item: &Value) -> bool {
    item["type"] == "agentMessage" || item["type"] == "reasoning"
}

/// 줄 바꿈까지 다 쓴 줄의 길이이다. 마지막 줄은 아직 쓰는 중일 수 있다.
fn whole_lines(bytes: &[u8]) -> usize {
    let end = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    match serde_json::from_slice::<IgnoredAny>(&bytes[end..]) {
        Ok(_) => bytes.len(),
        Err(_) => end,
    }
}

/// 다 쓰지 않은 줄은 JSON 이 아니므로 빠진다.
pub(super) fn rows(mut lines: impl BufRead) -> io::Result<Vec<(Row, Range<usize>)>> {
    let mut rows = Vec::new();
    let (mut line, mut start) = (Vec::new(), 0);
    // `slice::split` 은 최적화하지 않은 빌드에서 바이트마다 함수를 부른다. 개발하는 사람은 그 빌드를 쓴다.
    loop {
        let length = lines.read_until(b'\n', &mut line)?;
        if length == 0 {
            return Ok(rows);
        }
        if let Ok(row) = Row::read(&line) {
            rows.push((row, start..start + length));
        }
        start += length;
        line.clear();
    }
}

/// 줄에서 가지를 정하는 데 드는 것이다.
pub(super) struct Row {
    /// 화면이 쓰는 줄이다. 나머지는 훅의 기록과 요청의 사본 등이고, 기록의 3분의 1쯤이다.
    pub shown: bool,
    pub uuid: Option<String>,
    parent: Option<String>,
    pub message: Option<String>,
}

impl Row {
    fn read(line: &[u8]) -> serde_json::Result<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Line<'a> {
            #[serde(borrow, rename = "type")]
            kind: Option<Cow<'a, str>>,
            uuid: Option<String>,
            parent_uuid: Option<String>,
            /// 압축한 뒤의 첫 줄은 앞 대화를 이것으로만 가리킨다.
            logical_parent_uuid: Option<String>,
            #[serde(default)]
            is_sidechain: bool,
            message: Option<Message>,
            #[serde(borrow)]
            attachment: Option<Attachment<'a>>,
        }
        #[derive(Deserialize)]
        struct Message {
            id: Option<String>,
        }
        #[derive(Deserialize)]
        struct Attachment<'a> {
            #[serde(borrow, rename = "type")]
            kind: Option<Cow<'a, str>>,
        }
        let line: Line = serde_json::from_slice(line)?;
        let shown = match line.kind.as_deref() {
            Some("pr-link") => true,
            Some("user" | "assistant" | "system") => !line.is_sidechain,
            Some("attachment") => {
                let kind = line.attachment.and_then(|attachment| attachment.kind);
                !line.is_sidechain && kind.as_deref() == Some("queued_command")
            }
            _ => false,
        };
        Ok(Self {
            shown,
            uuid: line.uuid.filter(|_| !line.is_sidechain),
            parent: line.parent_uuid.or(line.logical_parent_uuid),
            message: line.message.and_then(|message| message.id),
        })
    }
}

/// 마지막 줄에서 부모를 따라간 줄이다. 사용자가 되돌린 가지는 들지 않는다.
#[derive(Default)]
pub(super) struct Branch {
    /// 처음부터 마지막 줄까지이다.
    chain: Vec<Link>,
    /// `chain` 의 id 이다.
    pub lines: HashSet<String>,
    /// 그 줄들의 API 메시지 id 이다.
    pub messages: HashSet<String>,
    /// 가지에서 빠지면 이미 읽은 턴이 달라지는 줄이다.
    fixed: HashSet<String>,
    /// 가지 밖의 줄도 든다.
    known: HashSet<String>,
    last: Option<String>,
}

struct Link {
    id: String,
    message: Option<String>,
}

impl Branch {
    fn fix(&mut self, id: &str) {
        self.fixed.insert(id.to_string());
    }

    /// 새 줄을 잇는다. 이미 읽은 턴이 달라지면 아무것도 바꾸지 않고 `false` 이다.
    pub(super) fn extend(&mut self, rows: &[(Row, Range<usize>)]) -> bool {
        let rows: Vec<(&str, &Row)> = rows
            .iter()
            .filter_map(|(row, _)| Some((row.uuid.as_deref()?, row)))
            .collect();
        let Some(&(last, _)) = rows.last() else {
            return true;
        };
        let index: HashMap<&str, usize> = rows
            .iter()
            .enumerate()
            .map(|(at, (id, _))| (*id, at))
            .collect();
        let mut added = Vec::new();
        let mut walked = HashSet::new();
        // 새 가지가 갈라져 나온 앞의 줄이다.
        let mut joined = None;
        let mut current = Some(rows.len() - 1);
        while let Some(at) = current {
            let (id, row) = rows[at];
            if !walked.insert(id) {
                break;
            }
            added.push(Link {
                id: id.to_string(),
                message: row.message.clone(),
            });
            current = row.parent.as_deref().and_then(|parent| {
                let known = index.get(parent).copied();
                if known.is_some() {
                    return known;
                }
                if self.known.contains(parent) {
                    joined = Some(parent);
                    return None;
                }
                // 모르는 부모이면 바로 앞 줄로 간다. 읽지 못한 한 줄 때문에 앞 대화를 잃지 않는다.
                if at == 0 {
                    joined = self.last.as_deref();
                }
                at.checked_sub(1)
            });
        }
        let kept = match joined {
            Some(joined) => self.chain.iter().rposition(|link| link.id == joined),
            None => None,
        }
        .map_or(0, |at| at + 1);
        let (kept_links, dropped) = self.chain.split_at(kept);
        let still_there = |link: &Link| {
            let stays = |message: &String| {
                let mut links = kept_links.iter().rev();
                links.any(|link| link.message.as_ref() == Some(message))
            };
            !self.fixed.contains(&link.id) && link.message.as_ref().is_none_or(stays)
        };
        if (kept == 0 && !self.chain.is_empty()) || !dropped.iter().all(still_there) {
            return false;
        }
        for link in self.chain.drain(kept..) {
            self.lines.remove(&link.id);
        }
        self.last = Some(last.to_string());
        self.known.extend(rows.iter().map(|(id, _)| id.to_string()));
        for link in added.into_iter().rev() {
            self.lines.insert(link.id.clone());
            self.messages.extend(link.message.clone());
            self.chain.push(link);
        }
        true
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// 줄이 하나씩 붙는 파일을 그때마다 이어서 읽는다. 처음부터 한 번에 읽은 것과 언제나 같아야 한다.
    pub(in super::super) fn read_line_by_line(lines: &[Value]) -> Vec<StoredTurn> {
        let path = std::env::temp_dir().join(format!(
            "akra-turns-{}.jsonl",
            super::super::super::new_uuid()
        ));
        let start = || TurnReader::start("/w".to_string(), "claude-s".to_string());
        let shown =
            |reader: &TurnReader| -> Vec<Value> { reader.turns().iter().map(wire::turn).collect() };
        let mut text = String::new();
        let mut going_on = start();
        for line in lines {
            text.push_str(&format!("{line}\n"));
            std::fs::write(&path, &text).unwrap();
            going_on.read(&path).unwrap();
            let mut at_once = start();
            at_once.read(&path).unwrap();
            assert_eq!(shown(&going_on), shown(&at_once), "after {line}");
        }
        std::fs::remove_file(&path).unwrap();
        going_on.turns()
    }

    #[test]
    fn a_line_that_is_still_written_waits_and_a_replaced_file_is_read_again() {
        let path = std::env::temp_dir().join(format!(
            "akra-turns-{}.jsonl",
            super::super::super::new_uuid()
        ));
        let said = |id: &str, text: &str| {
            json!({ "type": "user", "uuid": id, "message": { "content": text } }).to_string()
        };
        let mut reader = TurnReader::start("/w".to_string(), "claude-s".to_string());
        let mut read = |text: String| -> Vec<String> {
            std::fs::write(&path, text).unwrap();
            reader.read(&path).unwrap();
            let words = |turn: &StoredTurn| {
                turn.items[0]["content"][0]["text"]
                    .as_str()
                    .map(str::to_string)
            };
            reader.turns().iter().filter_map(words).collect()
        };
        let (one, two) = (
            said("1", "one"),
            said("2", "two").replace("\"uuid\"", "\"parentUuid\":\"1\",\"uuid\""),
        );
        assert_eq!(read(format!("{one}\n{}", &two[..20])), ["one"]);
        assert_eq!(read(format!("{one}\n{two}")), ["one", "two"]);
        assert_eq!(read(format!("{one}\n{two}\n")), ["one", "two"]);
        for text in ["short".to_string(), "long ".repeat(200)] {
            assert_eq!(read(format!("{}\n", said("3", &text))), [text]);
        }
        std::fs::remove_file(&path).unwrap();
    }
}
