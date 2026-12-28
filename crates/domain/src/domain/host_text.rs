//! ChatGPT host 와 Claude host, 이슈의 쓰기를 거절한 공급자가 화면에 보내는 글이다 (plan 60 §4.3).
use serde::Serialize;

use crate::domain::kernel_text::{filled, kernel_texts};

kernel_texts! {
    pub enum HostText {
        GoalStateUnread => "Akra did not send the message, because it could not read the state of the goal. Check the connection.",
        GoalWorkRunning => "A goal runs or checks its work in this conversation. First check the state of that goal.",
        TurnInterrupted => "The turn stopped because the Gateway started again.",
        HostClosing => "The Gateway is closing.",
        NoSandbox => "The turn did not start, because Claude Code on this computer cannot turn on the sandbox. Akra does not run commands without the sandbox.",
        FolderRequired => "A Claude conversation needs the absolute path (`cwd`) of a work folder that exists.",
        FolderMissing => "The work folder of this conversation does not exist: {}",
        OpenElsewhere => "This conversation is open in another Claude Code (pid {}). Close it there, then send.",
        InputKinds => "You can send only text and PNG, JPEG, WebP, or GIF images to a Claude conversation.",
        EditFile => "Claude asks to edit {}.",
        Unsandboxed => "If you allow this, it can run outside the sandbox, with access to the files and the network of this PC.",
        UseTool => "Tool {}: {}",
        TerminalModel => "{} · Terminal setting",
        DefaultTerminalModel => "Default model · Terminal setting",
        CallTool => "ChatGPT, with the app {}, asks to call {}.",
        UseApp => "ChatGPT asks to use {}.",
        CardAnswer => "Akra clicks the approval card on the ChatGPT page for you: Send clicks \"Allow once\". Decline and Cancel click \"Deny\". Akra does not click \"Always allow\". This tool runs outside the sandbox and the approvals of Akra. This is not a permission approval of Akra.",
        ToolRequest => "This is a tool call request of ChatGPT. It is not known whether it ran, or with what result. If it runs, it can run outside the approvals and the sandbox of Akra.",
        ToolUnanswered => "This is a tool call request of ChatGPT. The ChatGPT record has no tool response for it: ChatGPT did not send the request to the connector, or did not record the response. It is not known whether it ran.",
        RemoteResult => "The result of the remote host is not on this PC.",
        IssueNotChanged => "The issue was not changed. {}",
        JiraTitle => "The issue was not changed. A Jira title must be one line that is not empty, with {} characters or fewer.",
        JiraMarkup => "The issue was not changed. The body has markup that Jira cannot keep as it is. Put an empty line between a paragraph and a list, and put `\\` before a `*` or a backtick that is plain text.",
        JiraReadOnly => "The issue was not changed. Jira does not let you edit the title and the body of this issue.",
        JiraEmptyBody => "The issue was not changed. It is not known whether Jira accepts an empty body. Enter a body.",
        JiraWouldErase => "The issue was not changed. The body in Jira has content that this write would erase. Edit it in Jira.",
        JiraBadRequest => "The issue was not changed. Jira did not accept the format of the title or the body (HTTP 400).",
        JiraUnauthorized => "The issue was not changed. The Jira connection expired (HTTP 401). Connect it again.",
        JiraForbidden => "The issue was not changed. You do not have the Jira permission to edit this issue (HTTP 403).",
        JiraNotFound => "The issue was not changed. Jira does not have this issue, or you do not have the permission to see it (HTTP 404).",
    }
}

/// 화면이 자기 말로 옮길 code 와 값이다. 영어와 함께 보낸다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostTextCode {
    pub code: HostText,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
}

impl HostText {
    pub fn with(self, values: &[&str]) -> HostTextCode {
        HostTextCode {
            code: self,
            values: values.iter().map(ToString::to_string).collect(),
        }
    }
}

impl HostTextCode {
    pub fn english(&self) -> String {
        filled(self.code.english(), self.values.iter().map(String::as_str))
    }
}

impl std::fmt::Display for HostTextCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.english())
    }
}

/// 오류로도 넘긴다. 입력 쪽이 `code` 를 찾아서 보낸다.
impl std::error::Error for HostTextCode {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_sent_as_english_and_a_code_with_its_values() {
        let text = HostText::CallTool.with(&["Akra Tunnel", "Run command"]);
        assert_eq!(
            text.english(),
            "ChatGPT, with the app Akra Tunnel, asks to call Run command."
        );
        assert_eq!(
            serde_json::to_value(text).unwrap(),
            serde_json::json!({"code": "call_tool", "values": ["Akra Tunnel", "Run command"]})
        );
    }
}
