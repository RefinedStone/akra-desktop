//! 사람과 Claude 의 말만 처음부터 나누어 읽고, 대화의 목록을 준다 (plan 65-D1 §5). 기록만 읽고 Claude 를 부르지 않는다.
//!
//! 말은 파일의 차례대로 준다. Claude Code 는 파일의 뒤에 줄을 붙이기만 하므로, 마지막으로 읽은 줄 하나로 옛 말과 새 말을
//! 모두 잇는다. 그 줄이 지금의 가지에 없으면 사람이 대화를 되돌린 것이다. 그때는 처음부터 다시 준다.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ClaudeHost;
use super::records::{
    ClaudeRecords, HEAD_BYTES, Stamp, is_automated, is_conversation, millis, prompt, said,
};
use super::store::TurnRecord;
use super::turns::{Branch, rows};
use crate::adapter::outbound::app_server::thread_transcript::own_words;
use crate::application::port::outbound::thread_transcript_port::{
    Talk, TalkPage, TalkSourcePort, ThreadTextFragment,
};
use crate::domain::handed_work::HANDED_WORK_MARK;
use crate::domain::parallel_agent_profile::{claude_session_id, claude_thread_id};

/// 한 쪽에 담는 말의 수와, 그 쪽을 만들며 읽는 줄의 크기이다. 줄의 대부분은 도구의 결과이고 길다.
const PAGE_WORDS: usize = 500;
const PAGE_BYTES: usize = 8 << 20;
/// 요청이 실패했을 때처럼 Claude Code 가 답의 자리에 스스로 적은 글의 모델이다.
const SYNTHETIC_MODEL: &str = "<synthetic>";
/// 사람의 글 앞이나 뒤에 Claude Code 와 편집기가 붙이는 덩어리이다. `bash-input` 은 사람이 `!` 로 실행한 명령이다.
const NOTES: [&str; 7] = [
    "system-reminder",
    "ide_opened_file",
    "ide_selection",
    "user-prompt-submit-hook",
    "task-notification",
    "teammate-message",
    "bash-input",
];

/// 이 PC 의 Claude Code 대화이다. 터미널의 대화와 Desktop 에서 Claude 와 한 대화이다.
pub struct ClaudeTalks {
    host: Arc<ClaudeHost>,
    records: ClaudeRecords,
    /// 대화가 아닌 파일은 `None` 이고, 바뀌면 다시 본다. 대화의 앞부분은 바뀌지 않는다.
    heads: Mutex<HashMap<PathBuf, (Stamp, Option<Head>)>>,
    /// 다 읽지 못한 기록이다. 긴 대화의 다음 쪽마다 파일을 모두 훑지 않는다.
    opened: Mutex<Option<Opened>>,
}

#[derive(Clone)]
struct Head {
    cwd: String,
    /// `claude -p` 가 시작했다. Desktop 의 대화와 Akra 의 작업자가 모두 그렇다.
    automated: bool,
}

/// 되돌린 가지를 뺀 줄이다. 도구의 줄과 안내도 있다.
struct Opened {
    path: PathBuf,
    stamp: Stamp,
    lines: Vec<(String, Range<usize>)>,
}

/// 마지막으로 읽은 줄이다.
#[derive(Clone, Serialize, Deserialize)]
struct Place {
    /// 그 줄이 든 턴이다. 화면의 턴과 같은 id 이다.
    turn: String,
    line: String,
    /// 끝까지 읽었을 때의 파일이다. 그대로이면 열지 않는다.
    done: Option<Stamp>,
}

impl ClaudeTalks {
    pub(super) fn new(host: Arc<ClaudeHost>, records: ClaudeRecords) -> Self {
        Self {
            host,
            records,
            heads: Mutex::default(),
            opened: Mutex::default(),
        }
    }
}

impl TalkSourcePort for ClaudeTalks {
    /// 파일의 앞에서 폴더만 읽는다. 말은 읽지 않는다.
    fn talks(&self, go_on: &dyn Fn() -> bool) -> Result<Vec<Talk>> {
        let ours = self.host.state().sessions();
        let mut heads = lock(&self.heads);
        let mut talks = Vec::new();
        for (path, stamp) in self.records.files() {
            let Some(session_id) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            let known = heads.get(&path);
            let known = known.filter(|(seen, head)| head.is_some() || *seen == stamp);
            let head = match known {
                Some((_, head)) => head.clone(),
                // 지금 열지 못한 파일은 기억하지 않는다. 다음 목록에서 다시 연다.
                None => {
                    ensure!(go_on(), "the list of the Claude talks was stopped");
                    let Ok(head) = read_head(&path) else {
                        continue;
                    };
                    heads.insert(path.clone(), (stamp, head.clone()));
                    head
                }
            };
            let ours = ours.get(session_id);
            let Some(head) = head.filter(|head| !head.automated || ours.is_some()) else {
                continue;
            };
            talks.push(Talk {
                id: ours.map_or_else(|| claude_thread_id(session_id), String::clone),
                cwd: head.cwd,
                repository: None,
                updated_at: chrono::DateTime::<chrono::Utc>::from(stamp.0).timestamp(),
            });
        }
        Ok(talks)
    }

    fn talk_after(&self, talk_id: &str, position: Option<&str>) -> Result<TalkPage> {
        let (ours, own_turns) = {
            let host = self.host.state();
            (host.sessions(), host.own_turns(talk_id))
        };
        let ours = ours.iter().find(|(_, thread_id)| *thread_id == talk_id);
        let session_id = ours.map(|(session_id, _)| session_id.as_str());
        let (path, stamp) = session_id
            .or_else(|| claude_session_id(talk_id))
            .and_then(|session_id| self.records.locate(session_id))
            .context("the Claude talk has no record")?;
        // 읽을 수 없는 자리는 없는 자리와 같다. 처음부터 다시 읽어도 같은 말은 id 가 같다.
        let place: Option<Place> = position.and_then(|text| serde_json::from_str(text).ok());
        if place
            .as_ref()
            .is_some_and(|place| place.done == Some(stamp))
        {
            return Ok(TalkPage {
                position: position.map(str::to_owned),
                ..TalkPage::default()
            });
        }
        let opened = lock(&self.opened).take();
        let opened = match opened.filter(|opened| opened.path == path && opened.stamp == stamp) {
            Some(opened) => opened,
            None => Opened::read(path, stamp)?,
        };
        let page = opened.page_after(place, &own_turns)?;
        if page.more {
            *lock(&self.opened) = Some(opened);
        }
        Ok(page)
    }
}

impl Opened {
    /// shortcut: 바뀐 파일은 처음부터 훑는다. 새 줄이 어느 줄에 이어지는지 알아야 되돌린 말을 뺀다. 한 번에 한 줄만 메모리에
    /// 올린다. 수 GB 의 기록이 흔해지면 앞의 가지를 이어서 쓴다 (`TurnReader` 처럼).
    fn read(path: PathBuf, stamp: Stamp) -> Result<Self> {
        let rows = rows(BufReader::new(File::open(&path)?))?;
        let mut branch = Branch::default();
        branch.extend(&rows);
        let mut seen = HashSet::new();
        let lines = rows
            .into_iter()
            .filter(|(row, _)| row.shown)
            .filter_map(|(row, range)| {
                let id = row.uuid?;
                let mate = |message: String| branch.messages.contains(&message);
                let active = branch.lines.contains(&id) || row.message.is_some_and(mate);
                (active && seen.insert(id.clone())).then_some((id, range))
            })
            .collect();
        Ok(Self { path, stamp, lines })
    }

    fn page_after(&self, place: Option<Place>, own_turns: &[TurnRecord]) -> Result<TalkPage> {
        let at = place
            .as_ref()
            .and_then(|place| self.lines.iter().position(|(id, _)| *id == place.line));
        let mut next = at.map_or(0, |at| at + 1);
        let mut place = place.filter(|_| at.is_some());
        let mut file = File::open(&self.path)?;
        let mut fragments = Vec::new();
        let mut read = 0;
        while let Some((id, range)) = self.lines.get(next)
            && fragments.len() < PAGE_WORDS
            && read < PAGE_BYTES
        {
            let mut bytes = vec![0; range.len()];
            file.seek(SeekFrom::Start(range.start as u64))?;
            file.read_exact(&mut bytes)?;
            // 풀 수 없는 줄 하나가 대화 전체를 막지 않는다. 화면도 그 줄을 뺀다.
            let line: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let turn = if starts_turn(&line) {
                own_turn(&line, own_turns).unwrap_or(id).to_owned()
            } else {
                place.map(|place| place.turn).unwrap_or_default()
            };
            fragments.extend(fragment(&line, &turn, id));
            place = Some(Place {
                turn,
                line: id.clone(),
                done: None,
            });
            read += bytes.len();
            next += 1;
        }
        let more = next < self.lines.len();
        if let Some(place) = &mut place {
            place.done = (!more).then_some(self.stamp);
        }
        Ok(TalkPage {
            fragments,
            position: place
                .map(|place| serde_json::to_string(&place))
                .transpose()?,
            more,
        })
    }
}

/// 화면 (`TurnReader`) 과 같은 자리에서 턴이 바뀐다. 안내와 압축 요약은 턴을 시작하지 않는다.
fn starts_turn(line: &Value) -> bool {
    is_conversation(line) && prompt(line).is_some()
}

/// Desktop 에서 보낸 턴은 화면에서 host 가 만든 id 를 쓴다. 기록에는 그 id 가 없으므로 화면과 같이 실행한 시간으로 찾는다.
fn own_turn<'a>(line: &Value, own_turns: &'a [TurnRecord]) -> Option<&'a String> {
    line["entrypoint"]
        .as_str()
        .filter(|name| is_automated(name))?;
    let at = millis(line)?;
    let ran = |turn: &&TurnRecord| {
        (turn.started_at_ms..=turn.completed_at_ms.unwrap_or(i64::MAX)).contains(&at)
    };
    own_turns.iter().rev().find(ran).map(|turn| &turn.id)
}

/// 사람이나 Claude 가 한 말이면 준다. 줄의 id 는 대화 안에서 하나이고, 앞의 턴은 화면이 그 자리를 여는 데 쓴다.
fn fragment(line: &Value, turn: &str, id: &str) -> Option<ThreadTextFragment> {
    let agent = line["type"] == "assistant";
    if line["message"]["model"] == SYNTHETIC_MODEL {
        return None;
    }
    let mut text = said(line).join("\n\n");
    if !agent {
        text = own_words(without_notes(&text))?;
    }
    (!text.trim().is_empty()).then(|| ThreadTextFragment {
        item_id: serde_json::json!([turn, id]).to_string(),
        source: if agent { "agent" } else { "user" }.to_owned(),
        text,
        said_at: millis(line),
    })
}

/// 가운데에 있는 것은 사람이 인용한 글일 수 있으므로 그대로 둔다.
fn without_notes(text: &str) -> &str {
    let text = text.trim();
    let shorter = NOTES.iter().find_map(|tag| {
        let end = format!("</{tag}>");
        let start = |at: usize| {
            let rest = text[at..].strip_prefix('<')?.strip_prefix(tag)?;
            rest.starts_with(['>', ' ']).then_some(at)
        };
        match start(0) {
            Some(_) => text.split_once(&*end).map(|(_, words)| words),
            None => {
                let whole = text.strip_suffix(&*end)?;
                let at = whole.rfind(&format!("<{tag}")).and_then(start)?;
                Some(&text[..at])
            }
        }
    });
    shorter.map_or(text, without_notes)
}

/// 사람의 첫 줄까지에서 폴더와 시작한 방법만 풀어 읽는다. 첫 줄이 없으면 대화가 아니다: 하위 에이전트의 옛 기록이 그렇다.
/// 맡긴 일의 대화도 주지 않는다.
fn read_head(path: &Path) -> io::Result<Option<Head>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Line {
        #[serde(rename = "type")]
        kind: Option<String>,
        cwd: Option<String>,
        entrypoint: Option<String>,
        #[serde(default)]
        is_sidechain: bool,
        #[serde(default)]
        is_meta: bool,
    }
    let mut reader = BufReader::new(File::open(path)?);
    let (mut cwd, mut entrypoint, mut length) = (None, None, 0);
    while length < HEAD_BYTES {
        let mut bytes = Vec::new();
        let read = reader.read_until(b'\n', &mut bytes)?;
        if read == 0 {
            break;
        }
        length += read;
        let Ok(line) = serde_json::from_slice::<Line>(&bytes) else {
            continue;
        };
        cwd = cwd.or(line.cwd);
        entrypoint = entrypoint.or(line.entrypoint);
        if line.kind.as_deref() == Some("user") && !line.is_sidechain && !line.is_meta {
            // 사람이 터미널에서 갈라 낸 작업자의 대화는 시작한 방법으로 알 수 없다.
            let first = serde_json::from_slice(&bytes).unwrap_or_default();
            if said(&first)
                .iter()
                .any(|text| text.starts_with(HANDED_WORK_MARK))
            {
                return Ok(None);
            }
            return Ok(cwd.map(|cwd| Head {
                cwd,
                automated: entrypoint.as_deref().is_some_and(is_automated),
            }));
        }
    }
    Ok(None)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
