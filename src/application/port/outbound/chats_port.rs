// chats port 는 사용자의 ChatGPT 개인 대화를 읽는 능력이다 (D-19, plan 25). dots 와 같은 토큰을 쓰지만 다른
// 경로이다: dot 은 `/tbo`·메시지 방, chat 은 `/backend-api/conversations`·`/backend-api/conversation/{id}`.
// 공식 Codex 데스크톱 앱이 ChatGPT 기록을 읽는 것과 같은 요청이다. 읽기만 한다. 보내기는 없다.
use serde::Serialize;

/// 사이드바에 보일 대화 하나이다. 외부 서비스의 필드 이름은 adapter 가 이 모양으로 옮긴다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub id: String,
    /// 서비스가 준 제목이다. 없으면 기본 글자이다.
    pub title: String,
}

/// 대화 한 건의 메시지 하나이다. 걸러진 뒤의 보일 메시지이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    /// 보낸 쪽이다 (`user` 또는 `assistant`). 그 밖의 역할은 걸러진다.
    pub role: String,
    pub text: String,
}

/// 대화 한 건의 전체이다. 메시지는 오래된 것부터 놓는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatConversation {
    pub id: String,
    pub title: String,
    pub messages: Vec<ChatMessage>,
}

/// 대화 한 건의 원본 기록이다 (plan 37 §4.6). 메시지는 현재 가지의 것만, 오래된 것부터 놓는다. 걸러 내지 않는다:
/// 숨긴 메시지, 도구 호출, 시스템 메시지도 남긴다.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRecord {
    pub id: String,
    pub title: String,
    pub messages: Vec<ChatRecordMessage>,
    /// 메시지가 상한보다 많아 최신 것만 담았다. 끊긴 가지(없는 노드, 순환)는 기록이 아니라 오류이다.
    pub truncated: bool,
}

/// 원본 기록의 메시지 하나이다.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRecordMessage {
    pub id: String,
    /// 보낸 쪽이다 (`user`, `assistant`, `system`, `tool` 등). 없으면 빈 글자이다.
    pub role: String,
    pub kind: ChatContentKind,
    /// 글이다. `text`·`multimodal_text` 는 글 조각을 잇고, `code`·`execution_output` 은 `text`,
    /// `reasoning_recap` 은 `content` 이다. 그 밖은 빈 글자이다.
    pub text: String,
    /// `thoughts` 종류의 생각 조각이다.
    pub thoughts: Vec<ChatThought>,
    /// 서비스가 준 받는 쪽의 원문이다.
    pub recipient: Option<String>,
    /// assistant 가 `all` 이 아닌 받는 쪽에게 보낸 메시지이면 도구 호출이다.
    pub tool_call: Option<ChatToolCall>,
    /// 서비스가 준 턴 끝 표시이다 (`end_turn`). 뜻은 실기록으로 아직 확인하지 않았다 (plan 37 §14).
    pub end_turn: Option<bool>,
    /// 서비스가 화면에서 숨긴 메시지이다.
    pub hidden: bool,
}

/// 메시지 content 의 종류이다. 모르는 종류는 버리지 않고 `Unknown` 이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatContentKind {
    Text,
    MultimodalText,
    Code,
    ExecutionOutput,
    ReasoningRecap,
    Thoughts,
    Unknown,
}

/// `thoughts` content 의 조각 하나이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatThought {
    pub summary: String,
    pub content: String,
}

/// 도구에게 보낸 메시지이다. 기록에는 호출만 남고 결과는 남지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatToolCall {
    /// 받는 도구이다 (예: `api_tool.call_tool`).
    pub recipient: String,
    /// 메시지의 원문이다.
    pub input: String,
    /// 원문이 `{"path":...,"args":...}` 모양일 때의 `path` 이다.
    pub path: Option<String>,
    /// 원문이 `{"path":...,"args":...}` 모양일 때의 `args` 이다.
    pub arguments: Option<serde_json::Value>,
}

/// chats 조회의 오류이다. 제한(HTTP 429)과 그 밖을 나눈다. 서비스는 계정 단위 기록 조회 제한을 걸고, 공식 앱도
/// 같은 제한을 쓴다. 제한은 재시도까지의 시간을 담아 클라이언트가 백오프한다.
#[derive(Debug)]
pub enum ChatsError {
    /// 서비스가 기록 조회를 제한했다. `retry_after_seconds` 는 서비스가 준 `Retry-After` 이다 (없을 수 있다).
    RateLimited { retry_after_seconds: Option<u64> },
    /// 그 밖의 실패이다 (연결, 인증, 파싱 등).
    Other(anyhow::Error),
}

impl std::fmt::Display for ChatsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChatsError::RateLimited {
                retry_after_seconds,
            } => match retry_after_seconds {
                Some(seconds) => write!(
                    formatter,
                    "ChatGPT limited history reads; retry after {seconds} seconds"
                ),
                None => write!(formatter, "ChatGPT limited history reads; retry later"),
            },
            ChatsError::Other(error) => write!(formatter, "{error:#}"),
        }
    }
}

impl std::error::Error for ChatsError {}

impl From<anyhow::Error> for ChatsError {
    fn from(error: anyhow::Error) -> Self {
        ChatsError::Other(error)
    }
}

/// 서비스가 지금 기록 조회를 제한하고 있다. 값은 제한 전에 마지막으로 읽은 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatsLimited {
    /// 서비스가 준 `Retry-After` 이다 (없을 수 있다).
    pub retry_after_seconds: Option<u64>,
}

/// 조회의 답이다. `limited` 가 있으면 `value` 는 지금 값이 아닐 수 있다: 클라이언트는 그것을 보이고 백오프한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatsRead<T> {
    pub value: T,
    pub limited: Option<ChatsLimited>,
}

impl<T> ChatsRead<T> {
    /// 서비스에서 방금 읽은 값이다.
    pub fn fresh(value: T) -> Self {
        Self {
            value,
            limited: None,
        }
    }

    /// 제한 때문에 돌려주는 마지막 성공이다.
    pub fn last_good(value: T, retry_after_seconds: Option<u64>) -> Self {
        Self {
            value,
            limited: Some(ChatsLimited {
                retry_after_seconds,
            }),
        }
    }
}

pub trait ChatsPort: Send + Sync {
    /// 최근 대화 목록이다. 서비스가 주는 순서(최신 먼저)를 그대로 둔다. 첫 페이지만 읽는다. 읽기만 한다.
    fn list_chats(&self) -> Result<ChatsRead<Vec<ChatSummary>>, ChatsError>;

    /// 대화 한 건의 메시지이다. 오래된 것부터 놓는다. 읽기만 한다.
    fn read_chat(&self, id: &str) -> Result<ChatsRead<ChatConversation>, ChatsError>;

    /// 대화 한 건의 원본 기록이다 (plan 37 §4.6). 마지막 성공을 두지 않는다: 제한 중이면 `RateLimited` 이다. 읽기만 한다.
    /// 기본은 지원하지 않음이다: 사이드바만 쓰는 대역은 이것을 구현하지 않는다.
    fn read_chat_record(&self, id: &str) -> Result<ChatRecord, ChatsError> {
        let _ = id;
        Err(ChatsError::Other(anyhow::anyhow!(
            "chat records are not supported by this adapter"
        )))
    }
}
