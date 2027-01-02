//! ChatGPT history response decoding.
use std::collections::{HashMap, HashSet};

use anyhow::anyhow;
use serde::{Deserialize, de::DeserializeOwned, de::IgnoredAny};
use serde_json::Value;

use crate::application::port::outbound::chats_port::{
    ChatContentKind, ChatConversation, ChatMessage, ChatRecord, ChatRecordMessage, ChatSummary,
    ChatThought, ChatToolCall, ChatsError,
};

const MAX_CONVERSATION_ID_LENGTH: usize = 128;
pub(super) const MAX_CONVERSATION_MESSAGES: usize = 4_000;

/// Accept only characters that cannot change the conversation URL path or query.
pub(super) fn is_safe_conversation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_CONVERSATION_ID_LENGTH
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

#[derive(Deserialize)]
struct ListResponse {
    #[serde(default)]
    items: Vec<ListItemResponse>,
}

/// 서비스의 대화 하나이다. 쓰는 필드만 읽는다 (경로·필드가 자주 바뀐다).
#[derive(Deserialize)]
struct ListItemResponse {
    id: String,
    #[serde(default)]
    title: Option<String>,
}

// shortcut: 첫 페이지만 읽는다 (`offset`/`cursor` 무시). 오래된 대화가 필요해지면 `offset` 으로 페이지를 넘긴다.
pub(super) fn parse_chat_list(body: &str) -> Result<Vec<ChatSummary>, ChatsError> {
    let response: ListResponse = parse_json(body, "chats list")?;
    Ok(response
        .items
        .into_iter()
        .map(|item| ChatSummary {
            title: non_empty_title(item.title),
            id: item.id,
        })
        .collect())
}

#[derive(Deserialize)]
struct ConversationResponse {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    current_node: Option<String>,
    #[serde(default)]
    mapping: HashMap<String, MappingNode>,
}

#[derive(Deserialize)]
struct MappingNode {
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    message: Option<NodeMessage>,
}

#[derive(Deserialize)]
struct NodeMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    author: Option<MessageAuthor>,
    /// 받는 쪽이다. 사람에게 보이는 메시지는 `all` 이다. 도구 호출은 도구의 이름이다.
    #[serde(default)]
    recipient: Option<String>,
    #[serde(default)]
    content: Option<MessageContent>,
    #[serde(default)]
    metadata: Option<MessageMetadata>,
    /// 원본 기록에만 쓴다. 모양을 믿지 않으므로 `Value` 로 받는다 (사이드바 파싱이 깨지지 않게).
    #[serde(default)]
    end_turn: Option<Value>,
}

#[derive(Deserialize)]
struct MessageAuthor {
    #[serde(default)]
    role: Option<String>,
}

#[derive(Deserialize)]
struct MessageMetadata {
    #[serde(default)]
    is_visually_hidden_from_conversation: bool,
}

#[derive(Deserialize)]
struct MessageContent {
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    parts: Vec<ContentPart>,
    // 아래는 원본 기록에만 쓴다. 모양을 믿지 않으므로 `Value` 로 받는다.
    /// `code`·`execution_output` 의 글이다.
    #[serde(default)]
    text: Option<Value>,
    /// `reasoning_recap` 의 글이다.
    #[serde(default)]
    content: Option<Value>,
    /// `thoughts` 의 조각이다 (`[{"summary":..,"content":..}]`).
    #[serde(default)]
    thoughts: Option<Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ContentPart {
    Text(String),
    Other(IgnoredAny),
}

/// 대화 응답을 보일 메시지로 옮긴다. `current_node` 에서 `parent` 를 따라 뿌리까지 올라간 뒤 뒤집어 오래된 것부터
/// 놓는다 (공식 앱과 같은 경로이다). 사람(`user`)과 에이전트(`assistant`)의 글 메시지만 남긴다: 숨긴 메시지, 도구
/// 호출, 시스템 메시지, 빈 글은 뺀다. 글은 `content.parts` 의 문자열만 잇는다.
pub(super) fn parse_conversation(id: &str, body: &str) -> Result<ChatConversation, ChatsError> {
    let response: ConversationResponse = parse_json(body, "chat conversation")?;
    Ok(ChatConversation {
        id: id.to_string(),
        // 사이드바는 끊긴 가지도 읽은 만큼 보인다.
        messages: current_branch(&response, visible_chat_message).0,
        title: non_empty_title(response.title),
    })
}

/// 외부 응답을 읽는다. serde 오류는 값의 원문(대화 내용)을 담을 수 있으므로 종류와 위치만 남긴다.
fn parse_json<T: DeserializeOwned>(body: &str, label: &str) -> Result<T, ChatsError> {
    serde_json::from_str(body).map_err(|error| {
        ChatsError::Other(anyhow!(
            "failed to parse the {label} response ({:?} error at line {} column {})",
            error.classify(),
            error.line(),
            error.column()
        ))
    })
}

/// 원본 기록을 옮긴다. `parse_conversation` 과 같은 가지를 걷지만 메시지를 거르지 않는다. 메시지가 없는 노드(뿌리)와
/// id 가 없는 메시지만 뺀다. 사이드바와 달리 끊긴 가지는 오류이다: 읽은 만큼을 온전한 기록으로 믿으면 안 된다.
pub(super) fn parse_record(id: &str, body: &str) -> Result<ChatRecord, ChatsError> {
    let response: ConversationResponse = parse_json(body, "chat record")?;
    let (messages, end) = current_branch(&response, record_message);
    let truncated = match end {
        BranchEnd::Root => false,
        BranchEnd::Limit => true,
        BranchEnd::MissingNode | BranchEnd::Cycle => {
            return Err(ChatsError::Other(anyhow!(
                "the chat record branch is broken ({end:?})"
            )));
        }
    };
    Ok(ChatRecord {
        id: id.to_string(),
        messages,
        truncated,
        title: non_empty_title(response.title),
    })
}

/// 가지 걷기가 멈춘 까닭이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BranchEnd {
    /// 뿌리(`parent` 없음)까지 읽었다.
    Root,
    /// `current_node` 가 없거나, 가리킨 노드가 `mapping` 에 없다.
    MissingNode,
    /// `parent` 가 이미 읽은 노드로 돌아왔다.
    Cycle,
    /// 남길 메시지가 상한보다 많다. 최신 것만 남겼다.
    Limit,
}

/// `current_node` 에서 `parent` 를 따라 뿌리까지 올라간 뒤 뒤집어 오래된 것부터 놓는다. 잎에서 `keep` 이 남긴
/// 메시지만 세어 최신 메시지를 남긴다. 순환한 노드는 두 번 읽지 않는다.
fn current_branch<T>(
    response: &ConversationResponse,
    keep: impl Fn(&NodeMessage) -> Option<T>,
) -> (Vec<T>, BranchEnd) {
    let mut visited = HashSet::new();
    let mut cursor = response.current_node.as_deref();
    let mut messages = Vec::new();
    let mut end = if cursor.is_some() {
        BranchEnd::Root
    } else {
        BranchEnd::MissingNode
    };
    while let Some(node_id) = cursor {
        if !visited.insert(node_id) {
            end = BranchEnd::Cycle;
            break;
        }
        let Some(node) = response.mapping.get(node_id) else {
            end = BranchEnd::MissingNode;
            break;
        };
        if let Some(message) = node.message.as_ref().and_then(&keep) {
            // 상한에 닿은 뒤 남길 메시지가 하나 더 있을 때만 잘린 것이다.
            if messages.len() == MAX_CONVERSATION_MESSAGES {
                end = BranchEnd::Limit;
                break;
            }
            messages.push(message);
        }
        cursor = node.parent.as_deref();
    }
    messages.reverse();
    (messages, end)
}

fn record_message(message: &NodeMessage) -> Option<ChatRecordMessage> {
    let content = message.content.as_ref();
    let content_type = content.and_then(|content| content.content_type.as_deref());
    let kind = match content_type {
        // `visible_chat_message` 처럼 content_type 이 없으면 글로 본다.
        None | Some("text") => ChatContentKind::Text,
        Some("multimodal_text") => ChatContentKind::MultimodalText,
        Some("code") => ChatContentKind::Code,
        Some("execution_output") => ChatContentKind::ExecutionOutput,
        Some("reasoning_recap") => ChatContentKind::ReasoningRecap,
        Some("thoughts") => ChatContentKind::Thoughts,
        Some(_) => ChatContentKind::Unknown,
    };
    let text = content
        .map(|content| content_text(kind, content))
        .unwrap_or_default();
    let role = message
        .author
        .as_ref()
        .and_then(|author| author.role.clone())
        .unwrap_or_default();
    // 호출은 assistant 가 도구에게 보낸 것만이다. 도구의 결과가 assistant 에게 돌아오는 모양은 `recipient` 로만 남긴다.
    let tool_call = message
        .recipient
        .as_deref()
        .filter(|recipient| role == "assistant" && *recipient != "all")
        .map(|recipient| tool_call(recipient, &text));
    Some(ChatRecordMessage {
        id: message.id.clone()?,
        role,
        recipient: message.recipient.clone(),
        kind,
        thoughts: content
            .and_then(|content| content.thoughts.as_ref())
            .map(thoughts)
            .unwrap_or_default(),
        text,
        tool_call,
        end_turn: message.end_turn.as_ref().and_then(Value::as_bool),
        hidden: message
            .metadata
            .as_ref()
            .is_some_and(|metadata| metadata.is_visually_hidden_from_conversation),
    })
}

fn content_text(kind: ChatContentKind, content: &MessageContent) -> String {
    let field = |value: &Option<Value>| {
        value
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match kind {
        ChatContentKind::Code | ChatContentKind::ExecutionOutput => field(&content.text),
        ChatContentKind::ReasoningRecap => field(&content.content),
        ChatContentKind::Thoughts => String::new(),
        // 모르는 종류도 글 조각이 있으면 남긴다.
        ChatContentKind::Text | ChatContentKind::MultimodalText | ChatContentKind::Unknown => {
            joined_text_parts(&content.parts)
        }
    }
}

fn thoughts(value: &Value) -> Vec<ChatThought> {
    let text = |thought: &Value, name: &str| {
        thought
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    value
        .as_array()
        .map(|thoughts| {
            thoughts
                .iter()
                .map(|thought| ChatThought {
                    summary: text(thought, "summary"),
                    content: text(thought, "content"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 도구 호출이다. `api_tool.call_tool` 의 원문은 `{"path":"/<appId 또는 connector 이름>/...","args":{...}}` 이다.
/// 2026-12-07 실계정 기록은 `/<connector 이름>/<link id>/<도구>` 였다. 그 모양이 아니면
/// 원문만 남긴다.
fn tool_call(recipient: &str, input: &str) -> ChatToolCall {
    let parsed = serde_json::from_str::<Value>(input).ok();
    let path = parsed
        .as_ref()
        .and_then(|value| value.get("path")?.as_str().map(str::to_string));
    let arguments = path
        .as_ref()
        .and_then(|_| parsed.as_ref()?.get("args").cloned());
    ChatToolCall {
        recipient: recipient.to_string(),
        input: input.to_string(),
        path,
        arguments,
    }
}

fn joined_text_parts(parts: &[ContentPart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(text.as_str()),
            ContentPart::Other(_) => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 보일 메시지이면 옮기고, 아니면 없다. 역할은 `user`/`assistant` 만, 종류는 글(첨부가 붙은 글 포함)만, 숨긴 것과
/// 도구에게 보낸 것은 뺀다. eamonma/chatgpt-etl 의 spec.md §1.3.2/§1.4 는 내보낸 대화 656건에서
/// `all` 이 아닌 도구 수신자와 `multimodal_text` 139건의 혼합 `parts` 를 기록한다.
/// 라이브 조회는 HTTP 429 를 받아 이 필드의 모양을 확인하지 못했다 (2026-11-20).
fn visible_chat_message(message: &NodeMessage) -> Option<ChatMessage> {
    if message
        .metadata
        .as_ref()
        .is_some_and(|metadata| metadata.is_visually_hidden_from_conversation)
    {
        return None;
    }
    // 도구에게 보낸 메시지(메모리 저장, 이미지 생성 등)는 사람에게 한 답이 아니다.
    if message
        .recipient
        .as_deref()
        .is_some_and(|recipient| recipient != "all")
    {
        return None;
    }
    let role = message
        .author
        .as_ref()
        .and_then(|author| author.role.clone())?;
    if role != "user" && role != "assistant" {
        return None;
    }
    let content = message.content.as_ref()?;
    // content_type 이 없으면 글로 본다. `multimodal_text` 는 첨부(이미지, 파일)가 붙은 글이다: 아래에서 글 조각만
    // 남는다. 그 밖(코드 실행, 도구 결과 등)은 뺀다.
    if let Some(content_type) = content.content_type.as_deref()
        && content_type != "text"
        && content_type != "multimodal_text"
    {
        return None;
    }
    let text = joined_text_parts(&content.parts);
    if text.trim().is_empty() {
        return None;
    }
    Some(ChatMessage {
        id: message.id.clone()?,
        role,
        text,
    })
}

fn non_empty_title(title: Option<String>) -> String {
    match title {
        Some(title) if !title.trim().is_empty() => title,
        _ => "(제목 없음)".to_string(),
    }
}
