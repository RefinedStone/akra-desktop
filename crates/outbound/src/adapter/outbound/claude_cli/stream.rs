//! `claude -p --output-format stream-json` 의 stdout 한 줄을 읽는다.
//! 형식은 Claude Code 문서의 SDK 메시지 형식이다. 모르는 종류와 필드는 건너뛴다.
use serde_json::Value;

use crate::domain::turn_terminal::{
    ConversationTurnError, ConversationTurnErrorInfo, ConversationTurnTerminalOutcome,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ClaudeEvent {
    Init {
        session_id: String,
        cwd: String,
        model: Option<String>,
    },
    Text {
        /// 한 메시지의 블록은 같은 id 를 가진 여러 줄로 올 수 있다.
        message_id: String,
        item_id: String,
        text: String,
    },
    Tool {
        item_id: String,
        use_: ClaudeToolUse,
    },
    Retrying {
        attempt: u64,
        max_retries: u64,
    },
    PermissionDenied {
        tool_name: String,
    },
    Result(ClaudeResult),
    /// `--prompt-suggestions` 를 준 턴에만 온다. Claude 가 만들지 않는 턴도 있다.
    PromptSuggestion(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ClaudeToolUse {
    Command(String),
    FileChange(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ClaudeResult {
    pub session_id: String,
    pub outcome: ConversationTurnTerminalOutcome,
}

/// 설정한 sandbox 를 켤 수 없어서 시작하지 않은 실행의 결과이다.
pub(super) fn sandbox_unavailable(line: &[u8]) -> bool {
    serde_json::from_slice::<Value>(line)
        .is_ok_and(|value| value["startup_failure_reason"] == "sandbox_required_unavailable")
}

/// 한 assistant 줄에 글과 도구 사용이 함께 있을 수 있어서 여러 개를 준다.
/// JSON 이 아닌 줄은 건너뛴다. 깨진 줄이 결과였다면 결과가 없는 턴이 되고, 그 턴은 완료가 아니다.
pub(super) fn parse_line(line: &[u8]) -> Vec<ClaudeEvent> {
    serde_json::from_slice::<Value>(line)
        .map(|value| parse_value(&value))
        .unwrap_or_default()
}

pub(super) fn parse_value(value: &Value) -> Vec<ClaudeEvent> {
    match text(value, "type") {
        Some("system") => system_event(value).into_iter().collect(),
        // 하위 에이전트의 글은 작업자의 답이 아니다.
        Some("assistant") if value["parent_tool_use_id"].is_null() => assistant_events(value),
        Some("result") => vec![ClaudeEvent::Result(ClaudeResult {
            session_id: owned(value, "session_id"),
            outcome: result_outcome(value),
        })],
        Some("prompt_suggestion") => text(value, "suggestion")
            .map(|suggestion| ClaudeEvent::PromptSuggestion(suggestion.to_string()))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn system_event(value: &Value) -> Option<ClaudeEvent> {
    match text(value, "subtype")? {
        "init" => Some(ClaudeEvent::Init {
            session_id: owned(value, "session_id"),
            cwd: owned(value, "cwd"),
            model: text(value, "model").map(str::to_string),
        }),
        "api_retry" => Some(ClaudeEvent::Retrying {
            attempt: value["attempt"].as_u64().unwrap_or_default(),
            max_retries: value["max_retries"].as_u64().unwrap_or_default(),
        }),
        "permission_denied" => Some(ClaudeEvent::PermissionDenied {
            tool_name: owned(value, "tool_name"),
        }),
        _ => None,
    }
}

fn assistant_events(value: &Value) -> Vec<ClaudeEvent> {
    let blocks = value["message"]["content"].as_array();
    blocks
        .into_iter()
        .flatten()
        .filter_map(|block| match text(block, "type")? {
            "text" => Some(ClaudeEvent::Text {
                message_id: owned(&value["message"], "id"),
                item_id: owned(value, "uuid"),
                text: owned(block, "text"),
            }),
            "tool_use" => Some(ClaudeEvent::Tool {
                item_id: owned(block, "id"),
                use_: tool_use(block)?,
            }),
            _ => None,
        })
        .collect()
}

fn tool_use(block: &Value) -> Option<ClaudeToolUse> {
    let input = &block["input"];
    match text(block, "name")? {
        "Bash" | "PowerShell" => {
            text(input, "command").map(|command| ClaudeToolUse::Command(command.to_string()))
        }
        "Edit" | "Write" | "NotebookEdit" => text(input, "file_path")
            .or_else(|| text(input, "notebook_path"))
            .map(|path| ClaudeToolUse::FileChange(path.to_string())),
        _ => None,
    }
}

/// API 오류로 끝난 턴도 `subtype` 은 `success` 이다. 그래서 `is_error` 도 본다.
fn result_outcome(value: &Value) -> ConversationTurnTerminalOutcome {
    if text(value, "subtype") == Some("success") && value["is_error"] == Value::Bool(false) {
        return ConversationTurnTerminalOutcome::Completed;
    }
    let message = text(value, "result")
        .map(str::to_string)
        .or_else(|| {
            let errors = value["errors"].as_array()?;
            Some(
                errors
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })
        .filter(|message| !message.trim().is_empty())
        .unwrap_or_else(|| "Claude ended the turn with an error".to_string());
    ConversationTurnTerminalOutcome::Failed {
        error: ConversationTurnError::new(message, text(value, "subtype"), Some(error_info(value))),
    }
}

fn error_info(value: &Value) -> ConversationTurnErrorInfo {
    match value["api_error_status"].as_u64() {
        Some(400) => ConversationTurnErrorInfo::BadRequest,
        Some(401 | 403) => ConversationTurnErrorInfo::Unauthorized,
        Some(429) => ConversationTurnErrorInfo::UsageLimitExceeded,
        Some(503 | 529) => ConversationTurnErrorInfo::ServerOverloaded,
        Some(500..=599) => ConversationTurnErrorInfo::InternalServerError,
        _ => ConversationTurnErrorInfo::Other,
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str()
}

fn owned(value: &Value, key: &str) -> String {
    text(value, key).unwrap_or_default().to_string()
}
