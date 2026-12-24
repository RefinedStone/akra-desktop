//! 목표 호스트의 입구이다 (#3927). Gateway 가 `goal/*` 요청을 그대로 넘기고, 유휴 종료 전에 남은 일을 묻는다.
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use serde_json::Value;
use std::sync::Arc;

pub trait GoalHostPort: Send + Sync {
    /// Answers one `goal/*` request. The work continues when the client leaves.
    fn request(
        self: Arc<Self>,
        method: String,
        params: Value,
    ) -> BoxFuture<'static, Result<Value, GoalRequestError>>;
    /// One item for one or more goal changes after this call. It has no content: read the goals again.
    /// Host capacity is not in the journal: it can change without an item.
    fn changes(&self) -> BoxStream<'static, ()>;
    /// Read-only lifetime guard. It also counts the work between two turns.
    fn has_pending_work(&self) -> bool;
}

#[derive(Debug, PartialEq, Eq)]
pub enum GoalRequestError {
    /// The method is not a goal request.
    Unsupported,
    Refused(String),
}
