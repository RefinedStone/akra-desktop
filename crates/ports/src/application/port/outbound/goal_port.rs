//! The host supplies a scoped execution capability, never a generic shell.
use crate::application::port::goal_protocol::CapacityChange;
use crate::domain::goal::{
    Evidence, ExecutionIntent, GoalReadiness, GoalVerificationSource, Room, Sample, Task,
    VerificationEvidence,
};
use anyhow::Result;
use futures_util::future::BoxFuture;
use serde_json::Value;

/// Admission requires durable attempt lookup, stable room identity and observable termination.
/// An adapter that cannot supply them can participate in a probe, never in dispatch.
pub trait GoalBackendPort {
    fn goal_backend(&self) -> GoalBackend;

    fn goal_support(&self) -> Result<()> {
        self.goal_backend().admit()
    }
}

pub struct GoalBackend {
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
pub enum GoalCapability {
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

/// One execution backend, as the goal host sees it. It runs what the host asks for and decides nothing.
pub trait GoalExecutionPort: Send + Sync {
    /// False while no client and no Web Host can run or observe a turn.
    fn attached(&self) -> bool;
    /// Calls `wake` when a turn ends or a client joins, so that the host looks at its goals. The backend can hold
    /// its lock during the call: `wake` only sets a signal. A lost call is safe.
    fn on_change(&self, wake: Box<dyn Fn() + Send + Sync>);
    /// The backend for one goal operation. Each call locks the backend only for that call, so a slow
    /// operation of the host never blocks a conversation. A new plan is pinned to `owner`.
    fn executor(&self, owner: Option<GoalOwner>) -> Box<dyn GoalExecutorPort + '_>;
    /// Checks the live account and browser for one conversation. It never sends.
    fn admission<'a>(&'a self, thread: &'a str) -> BoxFuture<'a, GoalAdmission>;
}

pub struct GoalAdmission {
    pub readiness: GoalReadiness,
    /// The verified account of a new plan. `None` while no Web Host is registered.
    pub owner: Option<GoalOwner>,
}

/// The digest of the verified account. It never comes from a request.
pub struct GoalOwner(pub String);

/// Another turn started after the host read the room. The backend refused before it stored or sent anything.
#[derive(Debug)]
pub struct RoomChanged;

impl std::fmt::Display for RoomChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("다른 턴이 먼저 시작되어 보내지 않았습니다.")
    }
}

impl std::error::Error for RoomChanged {}

pub trait GoalExecutorPort: GoalBackendPort {
    /// Only a newly validated plan may install a private execution binding.
    fn plan_room(&mut self, thread: &str) -> Result<Room> {
        self.room(thread)
    }
    /// An owner-only scheduler must not start unrelated, unbound UI work.
    fn may_dispatch(&self, _thread: &str) -> bool {
        true
    }
    /// Advisory only. The host arbitrates the actual tool invocation atomically.
    fn host_evidence(&self, _: &ExecutionIntent) -> crate::domain::goal::HostEvidence {
        crate::domain::goal::HostEvidence::Legacy
    }
    fn tool_denial(&self, _: &ExecutionIntent) -> Option<&'static str> {
        None
    }
    fn capacity(&self, _thread: &str, _now: i64) -> Value {
        Value::Null
    }
    fn configure_capacity(&self, _thread: &str, _command: &CapacityChange) -> Result<()> {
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
    /// Starts one turn. The backend checks `room` again under the lock that also starts a person's turn,
    /// and returns `RoomChanged` when another turn runs or the conversation moved.
    fn submit(&mut self, room: &Room, key: &str, instruction: &str, planning: bool) -> Result<()>;
    fn submit_execution(
        &mut self,
        room: &Room,
        intent: &ExecutionIntent,
        text: &str,
    ) -> Result<()> {
        self.submit(room, &intent.request, text, false)
    }
    fn sample(&self, thread: &str, key: &str, now: i64) -> Sample;
    fn stop(&mut self, thread: &str, key: &str) -> Result<()>;
    /// The backend the next turn falls back to, when the page refused the room's model choice
    /// before sending, as on a plan without the model picker.
    fn model_fallback(&self, _thread: &str) -> Option<String> {
        None
    }
}

pub struct VerifyGoalAttempt<'a> {
    pub request_id: &'a str,
    pub plan_version: u64,
    pub send_started_at: Option<i64>,
    pub expected_source: Option<&'a GoalVerificationSource>,
    pub now: i64,
    /// Full automation passes criteria that only a person can check.
    pub accept_user_review: bool,
    /// The kernel's answer to a `changes-only:` criterion.
    pub changes: Evidence,
}

pub trait GoalPullReaderPort: Send + Sync {
    fn observe(
        &self,
        room: &Room,
        binding: &crate::domain::goal::GoalPull,
        goal: &str,
    ) -> crate::domain::goal::PullObservation;
}

pub trait GoalVerifierPort: Send + Sync {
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
    /// The Git tree of every file in the workspace now, with uncommitted and untracked files.
    /// `Pending` can be read later. `NeedsReview` needs a person.
    fn workspace_tree(&self, _room: &Room) -> Result<String, Evidence> {
        Err(Evidence::NeedsReview)
    }
    /// Added, changed and deleted paths between two trees. A rename gives both paths.
    fn changed_paths(&self, _room: &Room, _from: &str, _to: &str) -> Result<Vec<String>, Evidence> {
        Err(Evidence::NeedsReview)
    }
    /// Optional snapshot of only the task's approved local artifact paths.
    fn artifact_digest(&self, _room: &Room, _task: &Task) -> Option<String> {
        None
    }
    /// True only when every local file criterion of the task passes now.
    fn artifact_criteria_pass(&self, _room: &Room, _task: &Task) -> bool {
        false
    }
}

/// What a backend may ask the goal journal while it holds its own lock. Every method only reads the journal.
/// A backend never moves a goal: the goal host owns the clock, the requests and the order of sends (#3927).
pub trait GoalTurnGuardPort: Send + Sync {
    /// The approved execution that owns this request, for a turn that a restart left open.
    fn active_execution(&self, thread: &str, request: &str) -> Option<ExecutionIntent>;
    /// A person's turn must wait for this goal. A storage error must also prevent the turn.
    fn turn_blocker(&self, manual_thread: Option<&str>) -> Result<Option<Value>>;
    /// True only for the active request of an approved goal in full automation.
    fn auto_approves_tools(&self, _turn_id: &str) -> bool {
        false
    }
}

use crate::domain::goal::Book;

#[derive(Debug)]
pub struct StaleGoalBook;

impl std::fmt::Display for StaleGoalBook {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("다른 창에서 목표가 변경됐습니다. 다시 확인하세요.")
    }
}

impl std::error::Error for StaleGoalBook {}

pub trait GoalStorePort: Send + Sync {
    fn load(&self) -> Result<Book>;
    /// Return StaleGoalBook when the journal generation changed after load.
    fn save(&self, book: &mut Book) -> Result<()>;
}

pub trait PublishGoalPort: Send + Sync {
    fn publish(
        &self,
        goal: &crate::domain::goal::Goal,
        repository: &str,
        confirmed: bool,
        selection: Option<&crate::domain::goal::PublicationSelection>,
    ) -> Result<Value>;
}
