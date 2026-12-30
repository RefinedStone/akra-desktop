//! 사람과 AI 의 말만 처음부터 나누어 읽고, 대화의 목록을 준다 (plan 65-D1 §5).
//!
//! 오래된 것부터 읽는다. 끝난 아이템은 바뀌지 않고 새 아이템은 끝에만 붙으므로, 자리 하나로 옛 말과 새 말을 모두 잇는다.
//!
//! 자리의 기준은 마지막으로 읽은 아이템이다. app-server 의 cursor 는 그 아이템이 든 쪽을 바로 여는 데만 쓴다. cursor 는
//! 연결에 묶이지 않지만 뜻을 밝히지 않은 값이고, Codex 가 그 모양을 바꾼 적이 있다. 그래서 거절당하면 버리고 아이템을 찾는다.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    AppServerThreadTranscript, MAX_PAGES, PAGE_LIMIT, connect_for, fragment_from_item, request,
};
use crate::application::port::outbound::gateway_upstream_port::GatewayUpstreamPort;
use crate::application::port::outbound::thread_transcript_port::{
    Talk, TalkPage, TalkSourcePort, ThreadTextFragment,
};
use crate::domain::work_context::turn_delivery::CONTEXT_LABEL;

const CLIENT: &str = "akra-talk-source";

/// 마지막으로 읽은 아이템이다. 아이템의 id 는 턴 안에서만 하나라고 약속되어 있어서 턴도 적는다.
#[derive(Clone, Serialize, Deserialize)]
struct Place {
    turn: String,
    item: String,
    /// 그 아이템이 든 쪽을 연 cursor 이다. 첫 쪽이면 없다.
    cursor: Option<String>,
}

impl Place {
    fn of(entry: &Value, cursor: Option<String>) -> Result<Self> {
        Ok(Self {
            turn: text_of(&entry["turnId"]).context("a talk item has no turn")?,
            item: text_of(&entry["item"]["id"]).context("a talk item has no id")?,
            cursor,
        })
    }

    fn is_at(&self, entry: &Value) -> bool {
        entry["turnId"].as_str() == Some(&self.turn)
            && entry["item"]["id"].as_str() == Some(&self.item)
    }
}

impl TalkSourcePort for AppServerThreadTranscript {
    /// 블로킹 호출이다. `text_after` 와 같다.
    fn talks(&self) -> Result<Vec<Talk>> {
        block_on(read_talks(self.upstream.as_ref()))
    }

    fn talk_after(&self, talk_id: &str, position: Option<&str>) -> Result<TalkPage> {
        block_on(read_talk_after(self.upstream.as_ref(), talk_id, position))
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
    let mut websocket = connect_for(upstream, CLIENT, true).await?;
    for page_index in 0..MAX_PAGES {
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
        let known = sought
            .as_ref()
            .and_then(|known| entries.iter().position(|entry| known.is_at(entry)));
        let already_given = match known {
            Some(index) => index + 1,
            None if sought.is_some() => entries.len(),
            None => 0,
        };
        if known.is_some() {
            sought = None;
        }
        fragments.extend(entries[already_given..].iter().filter_map(said));

        match (&mut place, entries.last()) {
            // 찾는 중에 상한에 닿으면 다음에 이 쪽부터 찾는다.
            (Some(place), _) if sought.is_some() => place.cursor = cursor.clone(),
            (_, Some(last)) => place = Some(Place::of(last, cursor.clone())?),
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

/// 사람이나 AI 가 한 말이면 준다. 추론, 압축 표시, hook 의 글은 아이템의 종류로 빠진다.
fn said(entry: &Value) -> Option<ThreadTextFragment> {
    let item = &entry["item"];
    let mut fragment = fragment_from_item(item)?;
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
fn own_words(text: &str) -> Option<String> {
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
fn file_message_words(text: &str) -> Option<String> {
    if !text.starts_with("{\n  \"instruction\": ") {
        return None;
    }
    let message: Value = serde_json::from_str(text).ok()?;
    let quoted = message.get("quotedContext").and_then(Value::as_array);
    if quoted.is_none() && message.get("viewing").is_none() {
        return None;
    }
    let notes = quoted
        .into_iter()
        .flatten()
        .filter_map(|file| file["feedback"].as_str());
    Some(
        std::iter::once(message["instruction"].as_str()?)
            .chain(notes)
            .filter(|words| !words.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[cfg(test)]
mod tests;
