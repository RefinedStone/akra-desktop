//! The host supplies a scoped execution capability, never a generic shell.
use crate::domain::goal::{GoalVerificationSource, Room, Sample, Task, VerificationEvidence};
use anyhow::Result;
use serde_json::Value;

/// Admission requires durable attempt lookup, stable room identity and observable termination.
/// An adapter that cannot supply them can participate in a probe, never in dispatch.
pub(crate) trait GoalBackendPort {
    fn goal_backend(&self) -> GoalBackend;

    fn goal_support(&self) -> Result<()> {
        self.goal_backend().admit()
    }
}

pub(crate) struct GoalBackend {
    pub id: &'static str,
    pub missing: &'static [GoalCapability],
}

impl GoalBackend {
    fn admit(&self) -> Result<()> {
        if self.missing.is_empty() {
            return Ok(());
        }
        let missing = self
            .missing
            .iter()
            .map(|capability| capability.label())
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::bail!(
            "{} 백엔드에서 목표를 실행할 수 없습니다. 지원하지 않는 기능 · {missing}",
            self.id
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GoalCapability {
    ContinueConversation,
    DurableAttemptLookup,
    ScopedToolEvidence,
    ApprovalStatus,
    ConfirmedTermination,
}

impl GoalCapability {
    fn label(self) -> &'static str {
        match self {
            Self::ContinueConversation => "기존 대화 이어가기",
            Self::DurableAttemptLookup => "재시작 후 요청 조회",
            Self::ScopedToolEvidence => "작업에 연결된 도구 관측",
            Self::ApprovalStatus => "도구 승인 확인",
            Self::ConfirmedTermination => "실행 종료 확인",
        }
    }
}

pub(crate) trait GoalExecutorPort: GoalBackendPort {
    /// Only a newly validated plan may install a private execution binding.
    fn plan_room(&mut self, thread: &str) -> Result<Room> {
        self.room(thread)
    }
    /// An owner-only scheduler must not start unrelated, unbound UI work.
    fn may_dispatch(&self, _thread: &str) -> bool {
        true
    }
    /// Advisory only. The host arbitrates the actual tool invocation atomically.
    fn host_evidence(
        &self,
        _: &crate::domain::goal::ExecutionIntent,
    ) -> crate::domain::goal::HostEvidence {
        crate::domain::goal::HostEvidence::Legacy
    }
    fn tool_denial(&self, _: &crate::domain::goal::ExecutionIntent) -> Option<&'static str> {
        None
    }
    fn capacity(&self, _thread: &str, _now: i64) -> Value {
        Value::Null
    }
    fn configure_capacity(&self, _thread: &str, _command: &Value) -> Result<()> {
        anyhow::bail!("호스트 제어 미지원")
    }
    fn allocation_ready(&self, _thread: &str, _recovery: bool) -> bool {
        true
    }
    fn room_exhausted(&self, _thread: &str, _key: &str) -> bool {
        false
    }
    fn open_successor(&mut self, _from: &str, _key: &str) -> Result<String> {
        anyhow::bail!("새 방 생성 미지원")
    }
    fn transfer(&mut self, from: &str, to: &str) -> Result<()>;
    fn room(&self, thread: &str) -> Result<Room>;
    fn submit(&mut self, thread: &str, key: &str, instruction: &str, planning: bool) -> Result<()>;
    fn submit_execution(
        &mut self,
        intent: &crate::domain::goal::ExecutionIntent,
        text: &str,
    ) -> Result<()> {
        self.submit(&intent.thread, &intent.request, text, false)
    }
    fn sample(&self, thread: &str, key: &str, now: i64) -> Sample;
    fn stop(&mut self, thread: &str, key: &str) -> Result<()>;
    /// The backend the next turn falls back to, when the page refused the room's model choice
    /// before sending, as on a plan without the model picker.
    fn model_fallback(&self, _thread: &str) -> Option<String> {
        None
    }
}

pub(crate) struct VerifyGoalAttempt<'a> {
    pub request_id: &'a str,
    pub plan_version: u64,
    pub send_started_at: Option<i64>,
    pub expected_source: Option<&'a GoalVerificationSource>,
    pub now: i64,
    /// Full automation passes criteria that only a person can check.
    pub accept_user_review: bool,
}

pub(crate) trait GoalPullReaderPort: Send + Sync {
    fn observe(
        &self,
        room: &Room,
        binding: &crate::domain::goal::GoalPull,
        goal: &str,
    ) -> crate::domain::goal::PullObservation;
}

pub(crate) trait GoalVerifierPort: Send + Sync {
    fn verify(
        &self,
        room: &Room,
        task: &Task,
        attempt: VerifyGoalAttempt<'_>,
        report: &str,
    ) -> VerificationEvidence;
    fn same_verification_source(&self, _room: &Room, _source: &GoalVerificationSource) -> bool {
        false
    }
    /// Optional snapshot of only the task's approved local artifact paths.
    fn artifact_digest(&self, _room: &Room, _task: &Task) -> Option<String> {
        None
    }
}

pub(crate) trait GoalControllerPort: Send + Sync {
    fn active_execution(
        &self,
        _thread: &str,
        _request: &str,
    ) -> Option<crate::domain::goal::ExecutionIntent> {
        None
    }
    fn control(
        &self,
        executor: &mut dyn GoalExecutorPort,
        request: &Value,
        now: i64,
    ) -> Result<Value>;
    fn tick(&self, executor: &mut dyn GoalExecutorPort, now: i64) -> Result<()>;
    /// Read-only lifetime guard. A durable queue must include work between turns as well.
    fn has_pending_work(&self) -> bool {
        !matches!(self.turn_blocker(None), Ok(None))
    }
    /// A manual turn must wait for this goal. Storage errors must also prevent dispatch.
    fn turn_blocker(&self, manual_thread: Option<&str>) -> Result<Option<Value>>;
    fn publish(&self, params: &Value) -> Result<Value>;
    /// A coordinator AI answer (#3743). Not a user instruction or approval. Gateway clients cannot call it.
    // shortcut: only tests call it; the coordinator wake applies answers inside the tick. Remove if no outside caller comes.
    #[allow(dead_code)]
    fn advise(
        &self,
        _executor: &mut dyn GoalExecutorPort,
        _request: &Value,
        _now: i64,
    ) -> Result<Value> {
        anyhow::bail!("조정 AI 답변을 받을 수 없습니다.")
    }
    /// True only for the active request of an approved goal in full automation.
    fn auto_approves_tools(&self, _turn_id: &str) -> bool {
        false
    }
}

use crate::domain::goal::Book;

#[derive(Debug)]
pub(crate) struct StaleGoalBook;

impl std::fmt::Display for StaleGoalBook {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("다른 창에서 목표가 변경됐습니다. 다시 확인하세요.")
    }
}

impl std::error::Error for StaleGoalBook {}

pub(crate) trait GoalStorePort: Send + Sync {
    fn load(&self) -> Result<Book>;
    /// Return StaleGoalBook when the journal generation changed after load.
    fn save(&self, book: &mut Book) -> Result<()>;
}

pub(crate) trait PublishGoalPort: Send + Sync {
    fn publish(
        &self,
        goal: &crate::domain::goal::Goal,
        repository: &str,
        confirmed: bool,
        selection: Option<&crate::domain::goal::PublicationSelection>,
    ) -> Result<Value>;
}
