//! 사람과 AI 의 말만 처음부터 나누어 읽고, 대화의 목록을 준다 (plan 65-D1 §5).
//!
//! 오래된 것부터 읽는다. 끝난 아이템은 바뀌지 않고 새 아이템은 끝에만 붙으므로, 자리 하나로 옛 말과 새 말을 모두 잇는다.
//!
//! 자리의 기준은 마지막으로 읽은 아이템이다. app-server 의 cursor 는 그 아이템이 든 쪽을 바로 여는 데만 쓴다. cursor 는
//! 연결에 묶이지 않지만 뜻을 밝히지 않은 값이고, Codex 가 그 모양을 바꾼 적이 있다. 그래서 거절당하면 버리고 아이템을 찾는다.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    AppServerThreadTranscript, MAX_PAGES, PAGE_LIMIT, Upstream, connect_for, fragment_from_item,
    request,
};
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamPort;
use crate::application::port::outbound::thread_transcript_port::{
    Talk, TalkPage, TalkSourcePort, ThreadTextFragment,
};
use crate::domain::handed_work::HANDED_WORK_MARK;
use crate::domain::project_context::repository_address::RepositoryAddress;
use crate::domain::work_context::turn_delivery::CONTEXT_LABEL;

const CLIENT: &str = "akra-talk-source";

/// 마지막으로 읽은 아이템이다.
#[derive(Clone, Serialize, Deserialize)]
struct Place {
    item: String,
    /// 그 아이템이 든 쪽을 연 cursor 이다. 첫 쪽이면 없다.
    cursor: Option<String>,
}

/// 대화 안에서 하나뿐인 id 이다. Codex 는 아이템의 id 가 턴 안에서만 하나라고 약속하므로 턴의 id 를 함께 적는다.
/// 두 id 의 경계가 섞이지 않게 JSON 배열로 적는다.
fn item_id(entry: &Value) -> Result<String> {
    let turn = entry["turnId"]
        .as_str()
        .context("a talk item has no turn")?;
    let item = entry["item"]["id"]
        .as_str()
        .context("a talk item has no id")?;
    Ok(json!([turn, item]).to_string())
}

impl TalkSourcePort for AppServerThreadTranscript {
    /// 블로킹 호출이다. `text_after` 와 같다.
    fn talks(&self, _go_on: &dyn Fn() -> bool) -> Result<Vec<Talk>> {
        block_on(read_talks(self.upstream.as_ref()))
    }

    fn talk_after(&self, talk_id: &str, position: Option<&str>) -> Result<TalkPage> {
        block_on(read_talk_after(self.upstream.as_ref(), talk_id, position))
    }

    /// 긴 대화에서도 쪽을 넘기지 않는다.
    fn item_text(
        &self,
        talk_id: &str,
        item_id: &str,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Option<String>> {
        block_on(read_item(self.upstream.as_ref(), talk_id, item_id, go_on))
    }
}

fn block_on<T>(read: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("failed to start the talk reader")?
        .block_on(read)
}

fn text_of(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

async fn read_talks(upstream: &dyn GatewayUpstreamPort) -> Result<Vec<Talk>> {
    let mut websocket = connect_for(upstream, CLIENT, false).await?;
    let mut talks = Vec::new();
    let mut cursors = BTreeSet::new();
    let mut cursor: Option<String> = None;
    for id in 2.. {
        // 만든 순서는 읽는 사이에 바뀌지 않는다. 바뀐 순서로 읽으면 그 사이에 바뀐 대화가 빠진다.
        // 상태 DB 만 읽는다. 거기에 없는 대화는 아이템도 읽을 수 없고, 파일을 모두 검사하면 수십 초가 걸린다.
        let params = json!({
            "limit": PAGE_LIMIT, "sortKey": "created_at", "modelProviders": [], "useStateDbOnly": true, "cursor": cursor
        });
        let page = request(&mut websocket, id, "thread/list", params).await?;
        for thread in page["data"].as_array().context("invalid talk list")? {
            talks.push(Talk {
                id: text_of(&thread["id"]).context("a talk has no id")?,
                cwd: text_of(&thread["cwd"]).context("a talk has no working directory")?,
                repository: thread["gitInfo"]["originUrl"]
                    .as_str()
                    .and_then(RepositoryAddress::parse),
                updated_at: thread["updatedAt"]
                    .as_i64()
                    .context("a talk has no update time")?,
            });
        }
        cursor = text_of(&page["nextCursor"]);
        let Some(next) = &cursor else {
            break;
        };
        ensure!(cursors.insert(next.clone()), "repeated talk list cursor");
    }
    let _ = websocket.close(None).await;
    talks.sort_by_key(|talk| Reverse(talk.updated_at));
    Ok(talks)
}

async fn read_talk_after(
    upstream: &dyn GatewayUpstreamPort,
    talk_id: &str,
    position: Option<&str>,
) -> Result<TalkPage> {
    // 읽을 수 없는 자리는 없는 자리와 같다. 처음부터 다시 읽어도 같은 말은 id 가 같다.
    let mut place: Option<Place> = position.and_then(|text| serde_json::from_str(text).ok());
    // 지난번에 마지막으로 읽은 아이템이다. 만날 때까지의 말은 이미 주었다.
    let mut sought = place.clone();
    let mut cursor = place.as_ref().and_then(|place| place.cursor.clone());
    let mut fragments = Vec::new();
    let mut more = true;
    let mut saw_first_message = true;
    let mut websocket = connect_for(upstream, CLIENT, true).await?;
    for page_index in 0..MAX_PAGES {
        // 저장한 자리에서 이어 읽으면 첫 글은 전에 보았다. 처음부터 읽을 때마다 다시 본다.
        if cursor.is_none() {
            saw_first_message = false;
        }
        let params = json!({
            "threadId": talk_id, "limit": PAGE_LIMIT, "sortDirection": "asc", "deferImages": true, "cursor": cursor
        });
        let id = page_index as u64 + 2;
        let page = match request(&mut websocket, id, "thread/items/list", params).await {
            // 저장한 cursor 가 더는 통하지 않는다. 처음부터 읽으며 아이템을 찾는다.
            Err(_) if page_index == 0 && cursor.is_some() => {
                cursor = None;
                continue;
            }
            page => page?,
        };
        let entries = page["data"].as_array().context("invalid talk item list")?;
        // 목록의 `preview` 와 `threadSource` 로는 모른다. Codex 는 `preview` 에서 `## My request for Codex:` 앞을 지우고,
        // 갈라 낸 대화의 `threadSource` 를 비운다. 자리를 주지 않으므로 다음에도 첫 글부터 본다.
        // 뒤의 글은 보지 않는다. 사람이 자신의 대화에 작업자의 글을 붙여 넣을 수 있다.
        if !saw_first_message
            && let Some(first) = entries.iter().find(|entry| is_message_of_user(entry))
        {
            if starts_with_handed_work(first) {
                (fragments, place, more) = (Vec::new(), None, false);
                break;
            }
            saw_first_message = true;
        }
        let ids = entries.iter().map(item_id).collect::<Result<Vec<_>>>()?;
        let known = sought
            .as_ref()
            .and_then(|known| ids.iter().position(|id| *id == known.item));
        let already_given = match known {
            Some(index) => index + 1,
            None if sought.is_some() => entries.len(),
            None => 0,
        };
        if known.is_some() {
            sought = None;
        }
        fragments.extend(
            std::iter::zip(entries, &ids)
                .skip(already_given)
                .filter_map(|(entry, id)| said(entry, id)),
        );

        match (&mut place, ids.last()) {
            // 찾는 중에 상한에 닿으면 다음에 이 쪽부터 찾는다.
            (Some(place), _) if sought.is_some() => place.cursor = cursor.clone(),
            (_, Some(last)) => {
                place = Some(Place {
                    item: last.clone(),
                    cursor: cursor.clone(),
                })
            }
            _ => {}
        }
        let next = text_of(&page["nextCursor"]);
        ensure!(next.is_none() || next != cursor, "repeated talk cursor");
        if next.is_none() && sought.is_none() {
            more = false;
            break;
        }
        if next.is_none() {
            // 끝까지 없다. 대화를 되돌려서 그 아이템이 사라졌다.
            sought = None;
            place = None;
        }
        cursor = next;
    }
    let _ = websocket.close(None).await;
    Ok(TalkPage {
        fragments,
        position: place
            .map(|place| serde_json::to_string(&place))
            .transpose()?,
        more,
    })
}

const STOPPED: &str = "the talk is not read any more";

/// 아이템의 id 에 턴의 id 가 있으므로 그 턴에서 바로 읽는다. 맡긴 일의 대화는 `read_talk_after` 처럼 주지 않는다.
async fn read_item(
    upstream: &dyn GatewayUpstreamPort,
    talk_id: &str,
    id: &str,
    go_on: &dyn Fn() -> bool,
) -> Result<Option<String>> {
    let [turn, item]: [String; 2] = serde_json::from_str(id).context("invalid talk item id")?;
    let mut websocket = connect_for(upstream, CLIENT, true).await?;
    // 끄면 다음 요청을 보내지 않는다.
    let mut calls = (2..).take_while(|_| go_on());
    let is_it = |entry: &Value| item_id(entry).is_ok_and(|it| it == id);
    // 사람의 말이 없는 대화도 있다. 그때는 찾는 말까지만 본다.
    let first_or_it = |entry: &Value| is_message_of_user(entry) || is_it(entry);
    let first = find_entry(&mut websocket, &mut calls, talk_id, None, first_or_it).await?;
    let Some(first) = first.filter(|it| !starts_with_handed_work(it)) else {
        return Ok(None);
    };
    if is_it(&first) {
        return Ok(said(&first, id).map(|it| it.text));
    }
    let params = json!({
        "threadId": talk_id, "turnId": turn, "itemIds": [item], "deferImages": true
    });
    let call = calls.next().context(STOPPED)?;
    let entry = match request(&mut websocket, call, "thread/items/read", params).await {
        Ok(read) => read["data"].get(0).cloned(),
        // 옛 Codex 에는 이 요청이 없다. 그 턴의 쪽만 넘긴다.
        Err(_) => find_entry(&mut websocket, &mut calls, talk_id, Some(&turn), is_it).await?,
    };
    let _ = websocket.close(None).await;
    Ok(entry.and_then(|entry| said(&entry, id)).map(|it| it.text))
}

/// 오래된 것부터 보다가 찾으면 멈춘다. `turn` 이 있으면 그 턴만 본다.
async fn find_entry(
    websocket: &mut Upstream,
    calls: &mut impl Iterator<Item = u64>,
    talk_id: &str,
    turn: Option<&str>,
    wanted: impl Fn(&Value) -> bool,
) -> Result<Option<Value>> {
    let mut cursor: Option<String> = None;
    for call in calls {
        let params = json!({
            "threadId": talk_id, "turnId": turn, "limit": PAGE_LIMIT, "sortDirection": "asc", "deferImages": true, "cursor": cursor
        });
        let page = request(websocket, call, "thread/items/list", params).await?;
        let mut entries = page["data"]
            .as_array()
            .context("invalid talk item list")?
            .iter();
        if let Some(entry) = entries.find(|entry| wanted(entry)) {
            return Ok(Some(entry.clone()));
        }
        let next = text_of(&page["nextCursor"]);
        ensure!(next.is_none() || next != cursor, "repeated talk cursor");
        if next.is_none() {
            return Ok(None);
        }
        cursor = next;
    }
    bail!(STOPPED)
}

fn is_message_of_user(entry: &Value) -> bool {
    entry["item"]["type"] == "userMessage"
}

/// kernel 은 표지를 첫 조각의 맨 앞에 둔다. 다른 자리의 표지는 인용이다.
fn starts_with_handed_work(message: &Value) -> bool {
    message["item"]["content"][0]["text"]
        .as_str()
        .is_some_and(|text| text.starts_with(HANDED_WORK_MARK))
}

/// 사람이나 AI 가 한 말이면 준다. 추론, 압축 표시, hook 의 글은 아이템의 종류로 빠진다.
fn said(entry: &Value, id: &str) -> Option<ThreadTextFragment> {
    let item = &entry["item"];
    let mut fragment = fragment_from_item(item)?;
    fragment.item_id = id.to_owned();
    // Codex 가 적은 때이다. 적지 않은 옛 아이템은 null 이다.
    let recorded = |field: &str| entry[field].as_i64();
    fragment.said_at = recorded("completedAtMs").or_else(|| recorded("startedAtMs"));
    match fragment.source.as_str() {
        "user" => {
            fragment.text = item["content"]
                .as_array()?
                .iter()
                .filter_map(|part| own_words(part["text"].as_str()?))
                .collect::<Vec<_>>()
                .join("\n");
        }
        "agent" => {}
        _ => return None,
    }
    (!fragment.text.trim().is_empty()).then_some(fragment)
}

/// 사용자 메시지에서 앱이 넣은 글을 뺀다. 아는 모양은 Gateway 가 붙이는 문서 목록과, Desktop 의 `appRequest.ts` 와
/// `fileAttachment.ts` 가 아는 것이다. 모르는 모양은 그대로 둔다.
pub(in crate::adapter::outbound) fn own_words(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let scheduled = trimmed.starts_with("<heartbeat>")
        && trimmed.contains("<instructions>")
        && trimmed.ends_with("</heartbeat>");
    if scheduled || text.starts_with(CONTEXT_LABEL) {
        return None;
    }
    file_message_words(text).or_else(|| Some(after_app_context(text).unwrap_or(text).to_owned()))
}

/// Codex 앱은 브라우저의 상태와 붙인 파일을 앞에 적고, 사람의 말을 `## My request:` 뒤에 둔다. 그 모양이 아니면 `None` 이다.
fn after_app_context(text: &str) -> Option<&str> {
    let text = text.trim_start();
    let mut rest = text;
    if ["<in-app-browser-context ", "<in-app-browser-context>"]
        .iter()
        .any(|tag| text.starts_with(tag))
    {
        rest = text.split_once("</in-app-browser-context>")?.1.trim_start();
    }
    if ["mentioned", "pasted"]
        .iter()
        .any(|how| rest.starts_with(&format!("# Files {how} by the user:")))
    {
        let listed: usize = rest
            .split_inclusive('\n')
            .take_while(|line| !is_request_heading(line))
            .map(str::len)
            .sum();
        rest = &rest[listed..];
    }
    let (heading, words) = rest.split_once('\n')?;
    (rest.len() < text.len() && is_request_heading(heading)).then_some(words)
}

fn is_request_heading(line: &str) -> bool {
    matches!(
        line.trim_end(),
        "## My request:" | "## My request for Codex:"
    )
}

/// Akra Desktop 이 파일이나 보던 자리를 붙인 메시지이다. 사람이 쓴 지시와 줄에 단 의견만 남긴다.
/// 칸이 하나라도 다르면 사람이 쓴 JSON 으로 보고 `None` 을 준다.
fn file_message_words(text: &str) -> Option<String> {
    if !text.starts_with("{\n  \"instruction\": ") {
        return None;
    }
    let message: FileMessage = serde_json::from_str(text).ok()?;
    if message.quoted_context.is_empty() && message.viewing.is_none() {
        return None;
    }
    let notes = message.quoted_context.into_iter().map(|file| file.feedback);
    Some(
        std::iter::once(message.instruction)
            .chain(notes)
            .filter(|words| !words.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// 모양은 Desktop 의 `parseFileMessage` 가 확인하는 것과 같다. 읽지 않는 칸은 모양을 확인하는 데만 쓴다.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FileMessage {
    instruction: String,
    #[serde(default)]
    quoted_context: Vec<QuotedFile>,
    viewing: Option<Viewing>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct QuotedFile {
    file_path: String,
    source_kind: String,
    side: String,
    start_line: i64,
    end_line: i64,
    before: String,
    selected: String,
    after: String,
    diff_excerpt: String,
    feedback: String,
    partial: bool,
    use_original: bool,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[allow(dead_code)]
enum Viewing {
    Commit {
        cwd: String,
        commit: String,
    },
    Browser {
        url: String,
        #[serde(deserialize_with = "Option::deserialize")]
        title: Option<String>,
    },
    Issue {
        provider: String,
        repository_id: String,
        issue_id: String,
        #[serde(deserialize_with = "Option::deserialize")]
        number: Option<serde_json::Number>,
    },
}

#[cfg(test)]
mod tests;
