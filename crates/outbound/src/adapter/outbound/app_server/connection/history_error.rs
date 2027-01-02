use std::fmt;

use serde_json::Value;

#[derive(Debug)]
pub struct ThreadHistoryUnmaterialized {
    thread_id: String,
}

impl fmt::Display for ThreadHistoryUnmaterialized {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "thread {} has not materialized history",
            self.thread_id
        )
    }
}

#[cfg(any(test, feature = "test-support"))]
impl ThreadHistoryUnmaterialized {
    pub fn matches_thread(&self, thread_id: &str) -> bool {
        self.thread_id == thread_id
    }
}

pub(super) fn classify_remote_error(
    method: Option<&str>,
    response: &Value,
    diagnostic: anyhow::Error,
) -> anyhow::Error {
    if method == Some("thread/read")
        && response.get("code").and_then(Value::as_i64) == Some(-32600)
        && let Some(thread_id) = response
            .get("message")
            .and_then(Value::as_str)
            .and_then(|message| message.strip_prefix("thread "))
            .and_then(|message| {
                message.strip_suffix(
                    " is not materialized yet; includeTurns is unavailable before first user message",
                )
            })
    {
        return diagnostic.context(ThreadHistoryUnmaterialized {
            thread_id: thread_id.to_owned(),
        });
    }
    diagnostic
}
