//! 봇을 한 번 부른 기록 (시도) 과 그것이 남긴 것이다: 던진 메시지, 후보 PR, 이은 PR, 영수증.
use serde::{Deserialize, Serialize};

use super::engine::{Engine, ModelChoice};

/// 영수증 한 줄의 한도이다. 넘으면 거절한다.
pub const RECEIPT_LINE_MAX_CHARS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Plan,
    Split,
    /// 결과는 PR 이다.
    Build,
    Review,
    Explore,
    /// 바깥 자료를 찾는다. 결과는 출처가 있는 글이다.
    Research,
    /// dot 의 글을 출처가 있는 글로 옮긴다.
    Read,
}

/// 봇 하나를 한 번 부른 것이다. 다시 시키거나 다른 곳에 넘기면 새 시도이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    /// 부르는 쪽의 key 로도 쓴다: 같은 시도를 두 번 시작하지 않는다.
    pub id: String,
    pub work_id: String,
    /// 기획, 쪼개기, 합친 것의 검토에는 없다.
    pub chunk_id: Option<String>,
    pub role: Role,
    pub engine: Engine,
    pub model: Option<ModelChoice>,
    /// 시작할 때 받은 버전이다: 조각이 있으면 `Chunk::revision`, 없으면 `Work::revision`.
    pub revision: u64,
    pub started_at: i64,
    pub state: AttemptState,
    /// dot 에게 던진 시도에만 있다.
    pub throw: Option<Throw>,
    pub candidates: Vec<Candidate>,
    pub linked: Option<LinkedPull>,
    /// 검토의 지적이나, 탐색과 리서치가 찾은 것이다.
    pub findings: Vec<Finding>,
    /// Durable observation cursor and consumed deadlines. Older ledgers have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<Box<super::observation::Observation>>,
    /// 사람이 이번만 허락해 자료를 함께 보낸 잠긴 프로젝트이다. 허락이 필요 없었으면 비어 있다. 자료를 붙이지 않은
    /// 시도와 옛 장부의 시도에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_projects: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AttemptState {
    /// V3에서 Codex에 보내지 않았음을 확인하고 자리를 돌려준 예약이다.
    /// 닫지 않는다. 다시 배정할 때 같은 id와 이미 차감한 횟수를 쓴다.
    Deferred,
    /// 적었고, 보냈다는 답은 아직 없다.
    Sending,
    /// 맡겼다.
    Thrown,
    /// 결과를 보고 있다.
    Looking,
    /// 고쳐 달라고 다시 말했다.
    Again,
    /// 답도 흔적도 없어 한 번 물었거나, dot 의 물음에 답했다.
    Quiet,
    /// 결과가 통과했다. 합치기 전에 커밋이 늘면 `Looking` 으로 돌아간다.
    Passed,
    /// 닫힘: 다른 곳에 넘겼다.
    Moved,
    /// 닫힘: 필요 없어졌다.
    Dropped,
    /// 닫힘: 실패했다.
    Failed,
}

impl AttemptState {
    /// 닫힌 시도는 다시 열리지 않는다. 늦게 온 결과는 진행과 합치기를 바꾸지 못한다.
    pub const fn is_closed(self) -> bool {
        matches!(self, Self::Moved | Self::Dropped | Self::Failed)
    }
}

/// dot 방에 던진 것이다. 메시지는 사용자의 이름으로 간다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Throw {
    pub dot_id: String,
    pub room_id: String,
    /// 던질 때의 계정 지문이다. 보낼 때 `DotsPort::send_room_request` 가 견준다.
    pub account: String,
    pub messages: Vec<ThrowMessage>,
}

/// 보내기 전에 적는다. 메시지마다 `request_id` 가 다르다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrowMessage {
    pub request_id: String,
    pub kind: MessageKind,
    pub text: String,
    /// 없으면 보냈는지 모른다. 다시 보내지 않고 방에서 `request_id` 를 찾는다.
    pub sent: Option<SentMessage>,
    /// The provider or local consent check definitely refused this dispatch. Never resend the request.
    #[serde(default, skip_serializing_if = "is_false")]
    pub not_sent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MessageKind {
    First,
    Nudge,
    Fix,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SentMessage {
    pub message_id: String,
    pub at: i64,
    /// True only for a parsed provider timestamp. Legacy PC fallbacks must be recovered from the room.
    #[serde(default, skip_serializing_if = "is_false")]
    pub service_time: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// PR 하나의 한 시점이다. 커밋이 늘면 다른 값이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PullRef {
    /// `WorkRepository::id` 와 같은 값이다. 안을 해석하지 않는다.
    pub repository_id: String,
    pub number: u64,
    pub head_sha: String,
}

/// 찾았지만 이 일의 결과인지 모르는 PR 이다. 하나뿐이어도 후보이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Candidate {
    pub pull: PullRef,
    pub base_branch: String,
    /// 모르면 true 이다.
    pub from_fork: bool,
    pub opened_at: i64,
    pub seen_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkedPull {
    pub pull: PullRef,
    pub linked_by: LinkedBy,
}

/// 이은 근거이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkedBy {
    /// 던진 메시지에 dot 이 단 답장에 그 PR 이 있다.
    Reply,
    Person,
    /// PR 의 head 브랜치가 던질 때 부탁한 이름 (`work_branch`) 과 같다.
    Branch,
    /// Akra 의 배달 코드가 이 시도의 커밋으로 직접 연 PR 이다. Codex 처럼 저장소 kernel 이 실행한 시도에만 쓴다.
    Delivery,
}

/// 지적이나 찾은 것 하나이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Finding {
    pub id: String,
    pub text: String,
    /// 파일의 자리나 주소이다. 출처가 없는 말은 적지 않는다.
    pub source: String,
}

/// 봇이 Akra 에게 돌려주는 한 줄이다. dot 의 것은 Akra 의 코드가 본 것으로 쓴다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    /// 역할, 조각, 맡은 곳은 이 시도에 있다.
    pub attempt_id: String,
    pub result: ReceiptResult,
    pub line: String,
    /// 결과물의 id 이다 (`Finding::id`).
    pub refs: Vec<String>,
    /// 관계된 일 조각의 id 이다.
    pub touches: Vec<String>,
    /// 무엇을 본 것인가. 볼 결과가 없었으면 없다.
    pub target: Option<ReceiptTarget>,
    /// 시도가 받은 버전 (`Attempt::revision`) 이다.
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReceiptResult {
    /// 기획이나 쪼개기가 끝났다.
    Ready,
    /// 기획: 조사할 사실이 있다.
    Facts,
    /// 기획: 사람만 정할 것이 있다. 만들기: 이은 PR 을 사람이 닫거나 다른 브랜치로 돌렸다.
    Person,
    /// 기획: 정할 것이 없다.
    Small,
    /// 쪼개기, 개발: 기획에 없는 결정을 만났다.
    Gap,
    /// 만들기와 조사가 끝났다. 만들기는 이은 PR 이 있고 CI 가 통과했다.
    Done,
    Pass,
    /// 검토의 지적이나 CI 실패가 있다.
    Fix,
    /// 검토: 남은 것을 다시 나눠야 한다.
    Resplit,
    /// 던지기: 말만 있고 PR 이 없다.
    NoPull,
    /// 던지기: 후보만 있고 잇지 못했다.
    Unlinked,
    /// 던지기: dot 이 물었다.
    Asked,
    /// 던지기: 답도 흔적도 없다.
    Quiet,
    /// 이은 PR 의 검사가 아직 끝나지 않았다. 새 봇을 부르지 않는다.
    Pending,
    /// 읽지 못했거나 근거가 모자라 결과를 모른다. 없음이나 실패로 해석하지 않는다.
    Uncertain,
    /// 부르거나 보내지 못했거나, 결과의 모양이 틀렸다.
    Failed,
}

/// 지금 것과 다르면 그 영수증으로 다음에 가지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ReceiptTarget {
    /// 기획과 나눈 조각이다.
    Plan {
        revision: u64,
    },
    Pull {
        pull: PullRef,
    },
    /// 합친 뒤의 개발 브랜치이다.
    Integrated {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repair_proof: Option<RepairIntegrationProof>,
        sha: String,
    },
}

/// Only the successful guarded repair merge path records this fact; the API
/// confirmed integration of the exact PR head before this time.
/// Older receipts did not attest that the provider atomically compared the
/// base tip. A merged PR discovered later has no such proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepairIntegrationProof {
    /// True only for a direct acknowledgement of the exact atomic repair
    /// operation. Legacy receipts remain readable, but are not new evidence.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub atomic_base: bool,
    pub pull: PullRef,
    pub base_sha: String,
    pub review_attempt_id: String,
    pub confirmed_at: i64,
}
