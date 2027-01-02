//! Akra 에게 맡긴 일의 입구와 Gateway method 의 계약이다 (plan 65 V1, #4436). 요청과 응답의 본보기는
//! `tests/fixtures/akra_work_contract_v1.json` 이고 Desktop 시험도 같은 파일을 읽는다.
use std::collections::BTreeMap;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::akra_work::attempt::{Attempt, AttemptState, Receipt, Role};
use crate::domain::akra_work::engine::{Engine, EngineSettings, ModelChoice};
use crate::domain::akra_work::speech::{PartId, PartState, ProjectKey, SpeechPart};
use crate::domain::akra_work::{Said, Work};

/// `SayRequest` -> `SayResponse`. 말을 적고 바로 답한다. 모델을 기다리지 않는다.
pub const WORK_SAY_METHOD: &str = "akra/work/say";
/// `AnswerRequest` -> `SayResponse`. 고른 선택지도 대화의 말로 적는다.
pub const WORK_ANSWER_METHOD: &str = "akra/work/answer";
/// `StopRequest` -> `StopResponse`. 화면에서 확인한 일 하나를 끝낸다.
pub const WORK_STOP_METHOD: &str = "akra/work/stop";
/// `ReadRequest` -> `ReadResponse`. 화면이 받는 전부이다.
pub const WORK_READ_METHOD: &str = "akra/work/read";
/// `{}` -> `{}`. 답하지 못한 말을 다시 듣는다. 모델을 기다리지 않는다. 답할 말이 없으면 아무 일도 하지 않는다.
pub const WORK_LISTEN_METHOD: &str = "akra/work/listen";
/// 알림이다. params 는 `{}` 이다. 말이나 일이 바뀌었으므로 다시 읽는다.
pub const WORK_CHANGED_NOTIFICATION: &str = "akra/work/changed";
/// `ThrowRequest` -> `ThrowRecord`. 일 하나를 dot 에게 던진다. 실계정 쓰기이다.
pub const DOTS_THROW_METHOD: &str = "akra/dots/throw";
/// `{}` -> `ThrowsResponse`.
pub const DOTS_THROWS_METHOD: &str = "akra/dots/throws";
/// `LookRequest` -> `ThrowRecord`. A person requests a fresh observation of a throw.
pub const DOTS_LOOK_METHOD: &str = "akra/dots/look";
/// `{}` -> `EnginesResponse`. 이 method 와 다음 것은 일의 호스트가 아니라 설정이 답한다 (#4444).
pub const ENGINES_READ_METHOD: &str = "akra/engines/read";
/// `UpdateEnginesRequest` -> `EnginesResponse`. `ready` 가 아닌 곳을 켜면 거절한다.
pub const ENGINES_UPDATE_METHOD: &str = "akra/engines/update";

pub trait AkraWorkHostPort: Send + Sync {
    /// `akra/work/*`, `akra/dots/throw`, `akra/dots/throws` 요청 하나에 답한다. 클라이언트가 떠나도 일은 이어진다.
    fn request(
        self: Arc<Self>,
        method: String,
        params: Value,
    ) -> BoxFuture<'static, Result<Value, AkraWorkRequestError>>;
    /// 이 호출 뒤에 바뀔 때마다 하나가 온다. 내용은 없다.
    fn changes(&self) -> BoxStream<'static, ()>;
    /// 사람이 일을 맡기는 곳을 바꿨다. 듣던 것을 멈추고, 켜져 있으면 답하지 않은 말을 다시 듣는다.
    /// 기다리지 않는다.
    fn engines_changed(self: Arc<Self>);
    /// 유휴 종료 전에 묻는다. 장부를 읽지 못하면 남은 일이 있는 것으로 답한다.
    fn has_pending_work(&self) -> bool;
}

#[derive(Debug, PartialEq, Eq)]
pub enum AkraWorkRequestError {
    /// 이 호스트의 method 가 아니다.
    Unsupported,
    Refused(String),
    /// 확실히 적지 않은 대화 요청. 클라이언트는 안전하게 다시 입력할 수 있다.
    InvalidParams(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SayRequest {
    pub text: String,
    /// 열려 있는 폴더이다. 저장소와 관계없는 말이면 없다.
    pub workspace: Option<String>,
    /// 후보의 단추로 고른 프로젝트 (`ProjectCandidate::project_id`) 이다. `text` 는 그 단추의 글이다. 고르지 않았으면
    /// 보내지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// 그 단추로 물은 말의 번호 (`Said::number`) 이다. 단추로 고른 말에만 보낸다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_number: Option<u64>,
    /// 조각의 프로젝트를 고른다. 이미 맡긴 일은 화면에 보인 판을 함께 보내야 고칠 수 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<AssignPart>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssignPart {
    pub part_id: PartId,
    pub version: u64,
    pub project: ProjectKey,
    pub previous: Option<StopRequest>,
}

impl AssignPart {
    /// 후보를 골랐을 때 장부에 남은 물음과 현재 목록의 세대를 각각 확인한다.
    /// 이미 맡긴 일의 정정은 별도로 일의 revision 까지 대조한다.
    pub fn matches_pick(&self, part: &SpeechPart, current: &ProjectKey) -> bool {
        self.previous.is_none()
            && self.part_id == part.id
            && self.version == part.version
            && part.state == PartState::Asking
            && part.work_id.is_none()
            && &self.project == current
            && part.candidates.iter().any(|c| c.project == self.project)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SayResponse {
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnswerRequest {
    pub work_id: String,
    pub question_id: String,
    pub option_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopRequest {
    pub work_id: String,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopResponse {
    pub work_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadRequest {
    /// 이 번호 뒤의 말만 받는다. 처음에는 0 이다. 일은 늘 모두 받는다.
    pub after: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadResponse {
    /// 이 Gateway 가 사람의 말을 듣고 답한다. 참일 때만 보낸다: 없으면 말을 적기만 하고 답하지 않는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub answering: bool,
    /// 듣고 있지도 실패하지도 않았으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening: Option<Listening>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_failure: Option<crate::domain::akra_work::attempt::ModelFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_failure_version: Option<u64>,
    /// 설치한 Codex 가 봇에게 너무 오래되어 봇을 부르지 않는다. 그 판이다. 사람이 올린 뒤 `WORK_LISTEN_METHOD` 로 다시 한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_codex: Option<String>,
    pub said: Vec<Said>,
    /// V3에서 폴더를 가린 사람의 말에만 붙인다. 이번에 보낸 발화 번호에서 전송 장부의 지문으로 간다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub delivery_proofs: BTreeMap<u64, String>,
    /// 짧은 물음은 일을 만들지 않는다. 그러면 화면은 한 장을 열지 않는다.
    pub works: Vec<WorkView>,
    /// V3 에서만 네 칸을 함께 보낸다. 빈 목록은 지원하지 않는 것과 다르다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<ProjectView>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others: Option<OtherProjects>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_changes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<SpeechPart>>,
}

/// Desktop의 전송 확인 장부와 같은 UTF-8 JSON [원문, 원래 폴더]의 SHA-256을 소문자 16진수로 쓴다.
/// 폴더를 생략한 요청이나 글이 같은 다른 폴더의 요청으로 오인하지 않는다.
pub fn delivery_proof(text: &str, workspace: &str) -> String {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(&(text, workspace)).expect("a pair of strings is JSON");
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectView {
    pub id: String,
    pub generation: u64,
    /// 잠겼거나 지금 잠금을 확인할 수 없으면 없다.
    pub name: Option<String>,
    pub state: ProjectState,
    pub reason: Option<WaitReason>,
    pub work_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OtherProjects {
    pub count: usize,
    pub working: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectState {
    Deciding,
    Working,
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitReason {
    Place,
    Answer,
    Budget,
    Repository,
    CycleOff,
    NotStarted,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Listening {
    Now,
    /// 마지막으로 들으려다 답하지 못했다. 말은 남아 있고 `WORK_LISTEN_METHOD` 로 다시 듣는다.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkView {
    pub work: Work,
    /// Unresolved implementation lookups. These IDs never authorize an answer or a send.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub technical_question_ids: Vec<String>,
    /// 던진 적이 있으면 그 dot 방이다. 화면은 이 방을 여는 단추만 둔다.
    pub dot_room: Option<DotRoom>,
    /// 적기만 했고 기획을 시작하지 않았다. 참일 때만 보낸다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_started: bool,
    /// 지금 부른 봇이다. 구조 보기만 쓴다. 비어 있으면 보내지 않는다. 채우는 일은 #4570 이다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bots: Vec<CalledBot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_failures: Vec<crate::domain::akra_work::attempt::ModelFailure>,
    /// 한 장의 부분, 조각, 결정의 id 마다 그 글을 쓴 봇이 맥락에서 본 프로젝트이다. 없으면 보지 않았다. 그 가운데 지금
    /// 잠겼거나 잊은 것이 있으면 화면은 그 글을 가린다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub past_projects: BTreeMap<String, Vec<String>>,
}

/// 닫히지도 통과하지도 않은 `Attempt` 하나이다. 빌린 조각은 `akra/project/lends` 에 `attempt_id` 로 묻는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CalledBot {
    pub attempt_id: String,
    pub chunk_id: Option<String>,
    pub role: Role,
    pub engine: Engine,
    pub state: AttemptState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DotRoom {
    pub dot_id: String,
    pub room_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrowRequest {
    /// 클라이언트가 만드는 일의 id 이다. 같은 id 로 다시 부르면 던지지 않고 있는 기록을 돌려준다.
    pub id: String,
    pub workspace: String,
    /// 할 일 하나이다.
    pub task: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LookRequest {
    pub id: String,
}

/// 던진 시도 하나와, 가서 본 것이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrowRecord {
    pub attempt: Attempt,
    pub receipts: Vec<Receipt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrowsResponse {
    pub throws: Vec<ThrowRecord>,
}

/// A compare-and-set protects a previously revoked delegation from stale settings windows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateEnginesRequest {
    pub on: Vec<Engine>,
    pub dot_id: Option<String>,
    pub plan: Option<ModelChoice>,
    /// Omission preserves overrides. An empty map clears them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stages:
        Option<std::collections::BTreeMap<crate::domain::akra_work::attempt::Role, ModelChoice>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<EngineSettings>,
}

impl UpdateEnginesRequest {
    pub fn settings(&self) -> EngineSettings {
        EngineSettings {
            on: self.on.clone(),
            dot_id: self.dot_id.clone(),
            plan: self.plan.clone(),
            stages: self.stages.clone().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnginesResponse {
    pub settings: EngineSettings,
    /// 켤 수 있는 곳이다. 나머지는 "준비 중" 으로 보인다.
    pub ready: Vec<Engine>,
}

/// The settings authority is separate from the work ledger and ordinary human sends.
pub trait EngineSettingsHostPort: Send + Sync {
    fn read(&self) -> anyhow::Result<EnginesResponse>;
    fn update(&self, request: UpdateEnginesRequest) -> anyhow::Result<EnginesResponse>;
    /// Read the current authorization just before dispatching to the exact destination.
    fn allows_send(&self, engine: Engine, dot_id: Option<&str>) -> bool;
}

#[derive(Debug)]
pub struct StaleEngineSettings;
impl std::fmt::Display for StaleEngineSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("engine settings changed; read again")
    }
}
impl std::error::Error for StaleEngineSettings {}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;

    use super::*;
    use crate::domain::akra_work::sheet::{RowMark, SheetBody, SheetPart};
    use crate::domain::akra_work::{ChunkState, WorkStage};

    /// 값이 정해진 글자인 칸이다. 모르는 글자는 거절해야 한다.
    const CLOSED_KEYS: &[&str] = &[
        "stage",
        "state",
        "by",
        "who",
        "kind",
        "mark",
        "role",
        "engine",
        "result",
        "linkedBy",
        "listening",
        "reason",
    ];

    fn contract() -> Value {
        serde_json::from_str(include_str!(
            "../../../../../../tests/fixtures/akra_work_contract_v1.json"
        ))
        .unwrap()
    }

    /// 읽고 다시 쓰면 같다. 어디에 모르는 칸이나 모르는 값을 넣어도 거절한다.
    fn assert_closed<T: DeserializeOwned + Serialize>(sample: &Value) {
        let read: T = serde_json::from_value(sample.clone()).unwrap();
        assert_eq!(&serde_json::to_value(&read).unwrap(), sample);
        for broken in broken_copies(sample) {
            assert!(
                serde_json::from_value::<T>(broken.clone()).is_err(),
                "{broken}"
            );
        }
    }

    /// `value` 의 한 자리만 틀린 사본들이다.
    fn broken_copies(value: &Value) -> Vec<Value> {
        let mut copies = Vec::new();
        match value {
            Value::Object(fields) => {
                let mut extra = fields.clone();
                extra.insert("unknown".into(), Value::Null);
                copies.push(Value::Object(extra));
                for (key, field) in fields {
                    let closed = CLOSED_KEYS.contains(&key.as_str()) && field.is_string();
                    let inner = if closed {
                        vec!["unknown".into()]
                    } else {
                        broken_copies(field)
                    };
                    copies.extend(inner.into_iter().map(|broken| {
                        let mut copy = fields.clone();
                        copy.insert(key.clone(), broken);
                        Value::Object(copy)
                    }));
                }
            }
            Value::Array(items) => {
                for (at, item) in items.iter().enumerate() {
                    copies.extend(broken_copies(item).into_iter().map(|broken| {
                        let mut copy = items.clone();
                        copy[at] = broken;
                        Value::Array(copy)
                    }));
                }
            }
            _ => {}
        }
        copies
    }

    fn assert_method<P, R>(name: &str, method: &str)
    where
        P: DeserializeOwned + Serialize,
        R: DeserializeOwned + Serialize,
    {
        let sample = &contract()["methods"][name];
        assert_eq!(sample["method"], method);
        assert_closed::<P>(&sample["params"]);
        assert_closed::<R>(&sample["result"]);
    }

    #[test]
    fn every_method_reads_and_writes_its_sample() {
        assert_method::<SayRequest, SayResponse>("say", WORK_SAY_METHOD);
        assert_method::<AnswerRequest, SayResponse>("answer", WORK_ANSWER_METHOD);
        assert_method::<StopRequest, StopResponse>("stop", WORK_STOP_METHOD);
        assert_method::<ThrowRequest, ThrowRecord>("throw", DOTS_THROW_METHOD);
        assert_method::<LookRequest, ThrowRecord>("look", DOTS_LOOK_METHOD);
        assert_method::<UpdateEnginesRequest, EnginesResponse>(
            "updateEngines",
            ENGINES_UPDATE_METHOD,
        );

        let contract = contract();
        for (name, method) in [
            ("throws", DOTS_THROWS_METHOD),
            ("readEngines", ENGINES_READ_METHOD),
            ("listen", WORK_LISTEN_METHOD),
        ] {
            assert_eq!(contract["methods"][name]["method"], method);
            assert_eq!(contract["methods"][name]["params"], serde_json::json!({}));
        }
        assert_eq!(
            contract["methods"]["listen"]["result"],
            serde_json::json!({})
        );
        assert_closed::<ThrowsResponse>(&contract["methods"]["throws"]["result"]);
        assert_closed::<EnginesResponse>(&contract["methods"]["readEngines"]["result"]);
        assert_eq!(contract["changed"]["method"], WORK_CHANGED_NOTIFICATION);
    }

    #[test]
    fn a_picked_project_and_called_bots_are_sent_only_when_present() {
        let sample = &contract()["projectContext"];
        assert_closed::<SayRequest>(&sample["say"]);
        assert_closed::<Vec<CalledBot>>(&sample["bots"]);
        let mut view = contract()["methods"]["read"]["results"]["feature"]["works"][0].clone();
        view["bots"] = sample["bots"].clone();
        view["pastProjects"] = sample["pastProjects"].clone();
        assert_closed::<WorkView>(&view);
        let say = SayRequest {
            text: "말".into(),
            workspace: None,
            project_id: None,
            question_number: None,
            assignment: None,
        };
        assert_eq!(
            serde_json::to_string(&say).unwrap(),
            r#"{"text":"말","workspace":null}"#
        );
    }

    #[test]
    fn many_projects_and_one_assignment_are_closed() {
        let sample = &contract()["manyProjects"];
        assert_closed::<ReadResponse>(&sample["read"]);
        assert_closed::<SayRequest>(&sample["pick"]);
        assert_closed::<SayRequest>(&sample["correct"]);

        let read: ReadResponse = serde_json::from_value(sample["read"].clone()).unwrap();
        let human = &read.said[0];
        let proof = &read.delivery_proofs[&human.number];
        assert_eq!(human.workspace, None);
        assert_eq!(*proof, delivery_proof(&human.text, "/sample/달빛"));
        assert_ne!(*proof, delivery_proof(&human.text, "/sample/blue"));
        assert_ne!(*proof, delivery_proof("다른 말", "/sample/달빛"));
        let part = &read.parts.unwrap()[1];
        let candidate = &part.candidates[0];
        assert!(
            read.projects
                .unwrap()
                .iter()
                .all(|p| p.id != candidate.project.id)
        );
        let pick = AssignPart {
            part_id: part.id,
            version: part.version,
            project: candidate.project.clone(),
            previous: None,
        };
        assert_eq!(
            serde_json::to_value(&pick).unwrap(),
            sample["pick"]["assignment"]
        );
        assert!(pick.matches_pick(part, &candidate.project));
        let mut later = candidate.project.clone();
        later.generation += 1;
        assert!(!pick.matches_pick(part, &later));
        let changed = AssignPart {
            project: later.clone(),
            ..pick
        };
        assert!(!changed.matches_pick(part, &later));
    }

    #[test]
    fn different_works_are_the_same_type() {
        let contract = contract();
        let read = &contract["methods"]["read"];
        assert_eq!(read["method"], WORK_READ_METHOD);
        assert_closed::<ReadRequest>(&read["params"]);
        for name in ["deciding", "feature", "research", "bug", "question"] {
            let result = &read["results"][name];
            assert_closed::<ReadResponse>(result);
            let mut silent = result.clone();
            silent.as_object_mut().unwrap().remove("answering");
            assert_closed::<ReadResponse>(&silent);
            let silent: ReadResponse = serde_json::from_value(silent).unwrap();
            assert!(!silent.answering, "an older Gateway does not answer");
            assert_eq!(silent.listening, None);
            let mut listening = result.clone();
            for state in contract["values"]["listening"].as_array().unwrap() {
                listening["listening"] = state.clone();
                for view in listening["works"].as_array_mut().unwrap() {
                    view["notStarted"] = true.into();
                }
                assert_closed::<ReadResponse>(&listening);
            }
            let result: ReadResponse = serde_json::from_value(result.clone()).unwrap();
            assert!(result.answering);
            assert_eq!(result.works.is_empty(), name == "question");
            for view in result.works {
                assert!(view.work.sheet.iter().all(columns_match));
            }
        }
    }

    fn columns_match(part: &SheetPart) -> bool {
        match &part.body {
            SheetBody::Table { columns, rows } => rows.iter().all(|row| row.len() == columns.len()),
            _ => true,
        }
    }

    #[test]
    fn the_ledger_only_values_read_and_write_their_samples() {
        let ledger = &contract()["ledger"];
        assert_closed::<Vec<Attempt>>(&ledger["attempts"]);
        assert_closed::<Vec<Receipt>>(&ledger["receipts"]);
    }

    /// 화면이 이름을 붙이는 값의 목록이다. Desktop 시험이 자기 목록과 견준다.
    #[test]
    fn the_listed_values_are_known() {
        let values = &contract()["values"];
        assert_closed::<Vec<WorkStage>>(&values["workStage"]);
        assert_closed::<Vec<ChunkState>>(&values["chunkState"]);
        assert_closed::<Vec<RowMark>>(&values["rowMark"]);
        assert_closed::<Vec<Role>>(&values["role"]);
        assert_closed::<Vec<AttemptState>>(&values["attemptState"]);
        assert_closed::<Vec<Listening>>(&values["listening"]);
        assert_eq!(serde_json::to_value(Engine::ALL).unwrap(), values["engine"]);
    }

    #[test]
    fn the_first_settings_and_the_ready_list_match_the_sample() {
        let ready: Vec<Engine> = Engine::ALL
            .into_iter()
            .filter(|engine| engine.traits().ready)
            .collect();
        let first = EnginesResponse {
            settings: EngineSettings::default(),
            ready,
        };
        assert_eq!(
            serde_json::to_value(first).unwrap(),
            contract()["methods"]["readEngines"]["result"]
        );
    }
}
