// dots port 는 사용자의 클라우드 에이전트(dot) 목록을 읽는 능력이다 (D-19). 어느 서비스에 어떤 요청으로 묻는지는
// outbound adapter 가 소유한다. Gateway 는 이 목록을 `akra/dots/list` 로 클라이언트에 준다.
use anyhow::Result;
use serde::Serialize;

/// 사이드바에 보일 dot 하나이다. 외부 서비스의 필드 이름은 adapter 가 이 모양으로 옮긴다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotSummary {
    pub id: String,
    pub display_name: String,
    /// 서비스가 준 상태 글자 그대로이다 (예: `active`).
    pub status: String,
    /// 에이전트 종류이다 (`orbit` = dot).
    pub kind: String,
    pub paused: bool,
    /// dot 의 현재 작업 thread 이다. 클라우드 호스트의 `thread/read` 로 연다.
    pub root_thread_id: Option<String>,
    /// dot 과 사용자가 대화하는 메시지 방이다. 없으면 대화를 읽을 수 없다.
    pub messaging_room_id: Option<String>,
}

/// 메시지 방의 메시지 하나이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotMessage {
    pub id: String,
    /// 서비스가 준 시각 글자 그대로이다 (RFC 3339).
    pub created_at: String,
    /// 보낸 쪽의 이름이다. 방의 구성원 목록에 없으면 빈 글자이다.
    pub author: String,
    /// dot 이 보낸 메시지이다. false 이면 사람이 보냈다.
    pub from_dot: bool,
    pub text: String,
    /// 이 메시지가 답장으로 가리키는 메시지의 id 이다 (`reply_to.message_id`). 위임은 이 칸으로 봉투와 결과를 잇는다
    /// (plan 43 §5.2.1). 위임 안에서만 쓴다: 화면 응답(`akra/dots/messages`)에는 넣지 않는다.
    #[serde(skip)]
    pub reply_to: Option<String>,
    /// 메시지에 붙은 thread 의 id 이다. dot 이 Codex 클라우드 세션을 열면 생긴다 (plan 43 §5.2, `dot_opened_codex`).
    /// 화면 응답에는 넣지 않는다.
    #[serde(skip)]
    pub thread_attachments: Vec<String>,
    /// 보낸 쪽의 계정 id 이다 (`account_user_id`). `from_dot` 은 방의 dot 프로필 중 하나라는 뜻일 뿐이다. 위임은 이 칸을
    /// 결속한 dot 의 구성원 id 와 견준다 (plan 43 §5.2.1). 화면 응답에는 넣지 않는다.
    #[serde(skip)]
    pub sender_id: String,
    /// 보낸 쪽이 정한 요청 id 이다. 위임은 재시작 뒤 봉투를 이 값으로 다시 찾는다. 화면 응답에는 넣지 않는다.
    #[serde(skip)]
    pub request_id: Option<String>,
}

/// 봉투 뒤 메시지의 한 쪽이다 (`after` cursor 로 읽음).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotMessagePage {
    /// 지운 메시지를 뺀 메시지이다. 오래된 것부터 온다.
    pub messages: Vec<DotMessage>,
    /// 다음 쪽을 읽을 때 `after` 로 줄 메시지 id 이다. 지운 메시지를 거르기 전의 마지막 id 이므로, 지운 메시지만 있는
    /// 쪽에서도 넘어간다. 없으면 마지막 쪽이다.
    pub next_after: Option<String>,
    /// 방의 dot 구성원 id 이다 (`member_profile_snapshots`). dot 과 사람의 DM 방이면 하나이다.
    pub dot_member_ids: Vec<String>,
}

/// 보낸 메시지의 영수증이다 (보내기 응답에서 읽는다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotSendReceipt {
    /// 방에 생긴 메시지의 id 이다. 결과 수락의 기준이 된다 (plan 43 §5.2).
    pub message_id: String,
    /// 응답이 보낸 `request_id` 를 그대로 담았다. false 이면 같은 요청의 응답인지 알 수 없다.
    pub request_id_echoed: bool,
    /// 서비스가 적은 메시지 시각 글자 그대로이다 (RFC 3339). 위임은 이 시각 뒤에 시작한 턴만 이 봉투의 턴으로 본다.
    pub created_at: Option<String>,
}

/// dot 이 맡은 일 하나의 장부이다 (activity topic, plan 43 §3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotActivityTopic {
    pub id: String,
    /// 서비스가 준 상태 글자 그대로이다 (`in_progress`, `complete`, `needs_attention`, `failed`, 옛 값 `active`,
    /// `inactive`, `blocked`). 뜻은 부르는 쪽이 정한다.
    pub status: String,
    /// 서비스가 준 시각 글자 그대로이다 (RFC 3339).
    pub created_at: String,
    pub last_activity_at: String,
}

/// topic 목록의 한 쪽이다. 최근에 움직인 topic 부터 온다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotActivityTopicPage {
    pub topics: Vec<DotActivityTopic>,
    /// 다음 쪽을 읽을 cursor 이다. 없으면 마지막 쪽이다.
    pub next_cursor: Option<String>,
}

/// topic 안의 단계 하나이다 (activity item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotActivityItem {
    pub id: String,
    /// 서비스가 준 상태 글자 그대로이다 (`in_progress`, `complete`, `cancelled` 를 보았다).
    pub status: String,
    pub created_at: String,
    pub completed_at: Option<String>,
    /// 이 단계의 요청과 결과 메시지의 id 이다. 위임은 봉투 메시지 id 가 든 item 만 쓴다 (plan 43 §5.2.1).
    pub source_message_ids: Vec<String>,
}

/// 메시지 방의 실시간 상태이다. dot 이 답을 만드는 중인지 알려 준다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotLiveState {
    pub room_id: String,
    /// 실시간 통로가 붙어 있다. false 이면 아래 값은 믿을 수 없다. 다시 붙으면 true 가 온다.
    pub connected: bool,
    /// dot 이 지금 답을 만들고 있다.
    pub working: bool,
    /// 서비스가 준 상태 글자이다 (예: `Thinking`). 일하는 중이 아니면 없다.
    pub activity_label: Option<String>,
    /// dot 이 클라우드 컴퓨터를 쓰고 있다.
    pub using_computer: bool,
    /// 일하는 중이 아니고 방 thread 의 마지막 턴이 정상으로 끝났으면(`turn_status == completed`) 그 턴의 시작
    /// 시각이다 (ms, turn id 의 UUIDv7 시각). `interrupted` 는 넣지 않는다: dot 이 subagent 를 기다리는 중이다.
    /// 위임 완료 판정만 쓴다 (plan 43 §5.2.1). 화면 응답에는 넣지 않는다.
    #[serde(skip)]
    pub finished_turn_started_at: Option<i64>,
}

impl DotLiveState {
    /// 통로가 붙었다. 서비스의 첫 상태가 오기 전이다.
    pub fn connected(room_id: &str) -> Self {
        Self {
            room_id: room_id.to_string(),
            connected: true,
            working: false,
            activity_label: None,
            using_computer: false,
            finished_turn_started_at: None,
        }
    }

    pub fn disconnected(room_id: &str) -> Self {
        Self {
            connected: false,
            ..Self::connected(room_id)
        }
    }
}

/// 실시간 상태를 받는 쪽이다. 상태가 바뀔 때마다 불린다.
pub type DotLiveListener = Box<dyn Fn(DotLiveState) + Send + Sync>;

/// 방의 메시지와, dot 이 어디까지 읽었는지이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DotRoomMessages {
    pub messages: Vec<DotMessage>,
    /// dot 이 방을 마지막으로 읽은 시각이다 (RFC 3339). 이 시각 이전의 내 메시지는 "읽음"이다. 모르면 없다.
    pub dot_read_at: Option<String>,
    /// 방의 dot 구성원 id 이다. 위임 안에서만 쓴다: 화면 응답에는 넣지 않는다.
    #[serde(skip)]
    pub dot_member_ids: Vec<String>,
}

pub trait DotsPort: Send + Sync {
    /// Verify the private two-member room before disclosing specialist inputs.
    fn specialist_member(&self, _room_id: &str, _account: &str) -> Result<String> {
        anyhow::bail!("private dot room verification unavailable")
    }

    /// 사용자의 dot 목록이다. 로그인이 없거나 서비스가 거절하면 오류이다.
    fn list_dots(&self) -> Result<Vec<DotSummary>>;

    /// 메시지 방의 최근 메시지이다. 오래된 것부터 놓는다. 읽기만 한다.
    fn room_messages(&self, room_id: &str) -> Result<DotRoomMessages>;

    /// 방의 실시간 상태를 본다. 읽기만 한다. 돌려준 값을 버리면 멈춘다. tokio 런타임 안에서 부른다.
    fn watch_room(&self, room_id: &str, on_state: DotLiveListener) -> Result<Box<dyn Send>>;

    /// 메시지 방에 글 하나를 보낸다. 실계정 쓰기이다: dot 이 읽고 답한다. 사용자가 허락한 뒤에만 부른다 (D-19).
    fn send_room_message(&self, room_id: &str, text: &str) -> Result<()>;

    /// 정한 `request_id` 로 글 하나를 보내고 영수증을 받는다. 같은 `request_id` 로 다시 보내면 서비스는 메시지를
    /// 하나만 둔다 (plan 43 M0-4). 실계정 쓰기이다. 위임은 시도 id 로 만든 값을 쓴다.
    ///
    /// `account` 는 제출 때 묶은 계정 지문이다. 보낼 자격 증명을 한 번 읽고, 그 계정이 다르면 보내지 않고
    /// [`DotAccountMismatch`] 오류를 돌려준다. 검사와 보내기는 같은 자격 증명을 쓴다 (plan 43 §5.4.1).
    fn send_room_request(
        &self,
        room_id: &str,
        text: &str,
        request_id: &str,
        account: &str,
    ) -> Result<DotSendReceipt>;

    /// 메시지 `after_message_id` 뒤의 메시지를 오래된 것부터 한 쪽(최대 30개) 읽는다. 다음 쪽은 `next_after` 로 다시
    /// 부른다. `next_after` 가 없으면 끝이다. 읽기만 한다.
    fn room_messages_after(&self, room_id: &str, after_message_id: &str) -> Result<DotMessagePage>;

    /// dot 의 activity topic 한 쪽을 읽는다. `cursor` 가 없으면 첫 쪽이다. 읽기만 한다.
    fn activity_topics(&self, dot_id: &str, cursor: Option<&str>) -> Result<DotActivityTopicPage>;

    /// topic 의 최근 item 을 읽는다 (새 것부터, 최대 50개). 읽기만 한다.
    fn activity_items(&self, dot_id: &str, topic_id: &str) -> Result<Vec<DotActivityItem>>;
}

/// 보낼 자격 증명의 계정이 제출 때 묶은 계정과 다르다. 아무것도 보내지 않았다.
#[derive(Debug)]
pub struct DotAccountMismatch;

impl std::fmt::Display for DotAccountMismatch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("dot_account_mismatch")
    }
}

impl std::error::Error for DotAccountMismatch {}
