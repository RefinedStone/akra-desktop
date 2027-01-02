//! 목표 호스트의 입구이다 (#3927). Gateway 가 `goal/*` 요청을 해석해 넘기고, 유휴 종료 전에 남은 일을 묻는다.
use crate::application::port::goal_protocol::{CapacityChange, CapacityOperation};
use crate::domain::goal::{ControlReceipt, ProjectLink, PublicationSelection, PullLink, Task};
use anyhow::{Result, anyhow, bail, ensure};
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub trait GoalHostPort: Send + Sync {
    /// Answers one `goal/*` request. The work continues when the client leaves.
    fn request(
        self: Arc<Self>,
        request: GoalRequest,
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

/// Decode the Desktop and CLI wire forms before admission or journal access.
#[derive(Debug, PartialEq, Eq)]
pub enum GoalRequest {
    Capabilities,
    Readiness(String),
    /// The dedicated method admits the thread and pins its owner first.
    Plan(GoalPlan),
    Control(GoalCommand),
    Publish(GoalPublication),
}

#[derive(Debug, PartialEq, Eq)]
pub struct GoalPlan {
    pub request_id: String,
    pub thread_id: String,
    pub goal: String,
    pub backend_id: Option<String>,
    pub project: Option<ProjectLink>,
    pub auto: bool,
    pub coordinate: bool,
    pub verified: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct GoalPublication {
    pub id: String,
    pub revision: u64,
    pub repository: String,
    pub confirmed: bool,
    pub selection: Option<PublicationSelection>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GoalCommand {
    List,
    /// Older clients register a plan through goal/control.
    Plan(GoalPlan),
    Change(GoalChange),
}

#[derive(Debug, PartialEq, Eq)]
pub struct GoalChange {
    pub id: String,
    pub revision: u64,
    pub operation: GoalOperation,
    pub receipt: Option<ControlReceipt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalConfirmation {
    /// Older clients can confirm a judgment without confirming external processes.
    Judgment,
    Explicit,
    UnavailableFiles,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GoalOperation {
    Approve,
    Pause,
    Stop,
    Resume,
    Check,
    Confirm(GoalConfirmation),
    Cancel {
        confirmed: bool,
    },
    Rework {
        confirmed: bool,
    },
    RetryNotSent,
    ConfirmProcesses,
    Answer(String),
    Handoff(String),
    LinkPr(PullLink),
    Edit {
        tasks: Vec<Task>,
        reason: Option<String>,
    },
    Auto(bool),
    AutoHandoff(bool),
    Capacity(CapacityChange),
}

impl GoalRequest {
    pub fn parse(method: &str, params: Value) -> Result<Self, GoalRequestError> {
        let request = match method {
            "goal/capabilities" if params.is_null() => return Ok(Self::Capabilities),
            "goal/capabilities" => Self::capabilities,
            "goal/readiness" => Self::readiness,
            "goal/plan" => Self::plan,
            "goal/control" => Self::control,
            "goal/publish" => Self::publish,
            _ => return Err(GoalRequestError::Unsupported),
        };
        Fields::decode(params, request).map_err(|e| GoalRequestError::Refused(e.to_string()))
    }

    fn capabilities(_: &mut Fields) -> Result<Self> {
        Ok(Self::Capabilities)
    }

    fn readiness(p: &mut Fields) -> Result<Self> {
        Ok(Self::Readiness(p.thread()?))
    }

    fn plan(p: &mut Fields) -> Result<Self> {
        ensure!(p.take::<String>("action")? == "plan", "expected a plan");
        Ok(Self::Plan(p.plan()?))
    }

    fn control(p: &mut Fields) -> Result<Self> {
        Ok(Self::Control(p.control()?))
    }

    fn publish(p: &mut Fields) -> Result<Self> {
        Ok(Self::Publish(GoalPublication {
            id: p.id()?,
            revision: p.revision()?,
            repository: p.nonempty("repository", "대상 저장소를 확인하세요.")?,
            confirmed: p
                .take("confirmed")
                .map_err(|_| anyhow!("명시적 확인이 필요합니다."))?,
            selection: p.optional("selection")?,
        }))
    }
}

/// Consume only fields belonging to this operation. A present null is not an omitted flag.
struct Fields(Map<String, Value>);

impl Fields {
    fn decode<T>(params: Value, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let Value::Object(fields) = params else {
            bail!("expected goal request fields")
        };
        let mut p = Self(fields);
        let result = read(&mut p)?;
        ensure!(p.0.is_empty(), "unexpected goal request field");
        Ok(result)
    }

    fn optional<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>> {
        self.0
            .remove(key)
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| anyhow!("invalid {key}"))
    }

    fn take<T: DeserializeOwned>(&mut self, key: &str) -> Result<T> {
        self.optional(key)?
            .ok_or_else(|| anyhow!("{key} is required"))
    }

    fn nonempty(&mut self, key: &str, message: &str) -> Result<String> {
        self.take::<String>(key)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow!("{message}"))
    }

    fn thread(&mut self) -> Result<String> {
        self.nonempty("threadId", "threadId is required")
    }

    fn id(&mut self) -> Result<String> {
        self.nonempty("id", "목표를 찾을 수 없습니다.")
    }

    fn revision(&mut self) -> Result<u64> {
        self.take("revision")
            .map_err(|_| anyhow!("다른 창에서 변경됐습니다. 최신 상태를 확인하세요."))
    }

    fn plan(&mut self) -> Result<GoalPlan> {
        let invalid = "요청 ID 또는 목표를 확인하세요.";
        Ok(GoalPlan {
            request_id: self.nonempty("requestId", invalid)?,
            thread_id: self.thread()?,
            goal: self.nonempty("goal", invalid)?,
            backend_id: self.optional("backendId")?,
            project: self
                .optional("project")
                .map_err(|_| anyhow!("프로젝트 정보를 확인하세요."))?,
            auto: self.optional("auto")?.unwrap_or(false),
            coordinate: self.optional("coordinate")?.unwrap_or(false),
            verified: self.optional("verified")?.unwrap_or(false),
        })
    }

    fn control(&mut self) -> Result<GoalCommand> {
        // Fingerprint the original fields before decoding or defaulting anything. Existing
        // journals distinguish an omitted flag from an explicit false.
        let key = self.optional::<String>("requestKey")?;
        if let Some(key) = &key {
            ensure!(
                (16..=128).contains(&key.len())
                    && key
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_:.".contains(&byte)),
                "요청 키 형식을 확인하세요."
            );
        }
        let receipt = if let Some(key) = key {
            let digest = Sha256::digest(serde_json::to_vec(&self.0)?);
            Some(ControlReceipt {
                key,
                fingerprint: format!("{digest:x}"),
            })
        } else {
            None
        };
        let action = self.take::<String>("action")?;
        match action.as_str() {
            "list" => {
                // Some clients send their current selection even for a read.
                self.optional::<String>("id")?;
                self.optional::<u64>("revision")?;
                self.optional::<bool>("confirmed")?;
                return Ok(GoalCommand::List);
            }
            "plan" => {
                ensure!(receipt.is_none(), "use requestId for a plan");
                return Ok(GoalCommand::Plan(self.plan()?));
            }
            "capacity" => ensure!(
                receipt.is_none(),
                "capacity 변경은 requestKey 대신 hostRevision으로 재전송을 검사합니다."
            ),
            _ => {}
        }
        Ok(GoalCommand::Change(GoalChange {
            id: self.id()?,
            revision: self.revision()?,
            operation: self.operation(&action)?,
            receipt,
        }))
    }

    fn operation(&mut self, action: &str) -> Result<GoalOperation> {
        use GoalOperation::*;
        let confirmed = self.optional::<bool>("confirmed")?.unwrap_or(false);
        Ok(match action {
            "approve" => Approve,
            "pause" => Pause,
            "stop" => Stop,
            "resume" => Resume,
            "check" => Check,
            "cancel" => Cancel { confirmed },
            "rework" => Rework { confirmed },
            "confirm" => {
                let unavailable_files = self.optional("unavailableConfirmed")?.unwrap_or(false);
                Confirm(match (confirmed, unavailable_files) {
                    (false, false) => GoalConfirmation::Judgment,
                    (true, false) => GoalConfirmation::Explicit,
                    (true, true) => GoalConfirmation::UnavailableFiles,
                    (false, true) => bail!("검증이 끝나거나 미충족 조건을 보완한 뒤 확인하세요."),
                })
            }
            "retryNotSent" => {
                ensure!(confirmed, "확정 미전송 단계만 다시 요청할 수 있습니다.");
                RetryNotSent
            }
            "confirmProcesses" => {
                ensure!(confirmed, "외부 실행 종료 확인이 필요합니다.");
                ConfirmProcesses
            }
            "answer" => {
                let invalid = "현재 단계의 질문과 답변을 확인하세요.";
                let answer = self.nonempty("answer", invalid)?;
                ensure!(
                    confirmed && answer.trim().chars().count() <= 1000,
                    "{invalid}"
                );
                // Older clients include coordinator metadata. A user answer is always
                // bound by the goal revision and cannot become internal advice.
                self.optional::<u64>("planVersion")?;
                self.optional::<String>("taskId")?;
                Answer(answer.trim().to_owned())
            }
            "handoff" => {
                ensure!(confirmed, "기존 실행 종료와 새 대화를 확인하세요.");
                Handoff(self.thread()?)
            }
            "linkPr" => {
                ensure!(confirmed, "PR 검증 대상 단계를 확인하세요");
                LinkPr(self.take("link")?)
            }
            "edit" => Edit {
                tasks: self
                    .take("tasks")
                    .map_err(|_| anyhow!("계획 형식 또는 실행 권한을 확인하세요."))?,
                reason: self.optional("reason")?,
            },
            "auto" => Auto(self.take("enabled")?),
            "autoHandoff" => AutoHandoff(self.take("enabled")?),
            "capacity" => {
                ensure!(
                    confirmed,
                    "다른 창에서 변경됐습니다. 호스트 상태를 다시 확인하세요."
                );
                Capacity(self.capacity()?)
            }
            _ => bail!("현재 상태에서는 이 작업을 수행할 수 없습니다."),
        })
    }

    fn capacity(&mut self) -> Result<CapacityChange> {
        let operation = match self.take::<String>("operation")?.as_str() {
            "stop" => CapacityOperation::Stop,
            "resume" => CapacityOperation::Resume,
            "reset" => CapacityOperation::Reset,
            "limits" => {
                let room = self.take::<u64>("room")?;
                let managed = self.take::<u64>("managed")?;
                let total = self.take::<u64>("total")?;
                ensure!(
                    [room, managed, total]
                        .iter()
                        .all(|v| (1..=1024).contains(v)),
                    "한도는 1~1024 사이의 정수입니다"
                );
                ensure!(
                    room <= managed && managed <= total,
                    "대화 ≤ ADE ≤ 호스트 순서로 한도를 지정하세요"
                );
                CapacityOperation::Limits {
                    room,
                    managed,
                    total,
                }
            }
            _ => bail!("호스트 제어 요청 확인 필요"),
        };
        Ok(CapacityChange {
            token: self.nonempty("token", "호스트 제어 요청 확인 필요")?,
            host_revision: self.take("hostRevision")?,
            operation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn desktop_and_legacy_plans_share_fields_but_keep_their_admission_routes() {
        let wire = json!({"action":"plan", "requestId":"new", "threadId":"room", "goal":"test", "verified":true});
        let plan = || GoalPlan {
            request_id: "new".into(),
            thread_id: "room".into(),
            goal: "test".into(),
            backend_id: None,
            project: None,
            auto: false,
            coordinate: false,
            verified: true,
        };
        assert_eq!(
            GoalRequest::parse("goal/plan", wire.clone()),
            Ok(GoalRequest::Plan(plan()))
        );
        assert_eq!(
            GoalRequest::parse("goal/control", wire),
            Ok(GoalRequest::Control(GoalCommand::Plan(plan())))
        );
        assert_eq!(
            GoalRequest::parse("goal/readiness", json!({"threadId":"room"})),
            Ok(GoalRequest::Readiness("room".into()))
        );
        assert_eq!(
            GoalRequest::parse("goal/capabilities", Value::Null),
            Ok(GoalRequest::Capabilities)
        );
        assert_eq!(
            GoalRequest::parse(
                "goal/control",
                json!({"action":"list","id":"one","revision":7,"confirmed":true})
            ),
            Ok(GoalRequest::Control(GoalCommand::List))
        );
        assert_eq!(
            GoalRequest::parse(
                "goal/publish",
                json!({"id":"one","revision":7,"repository":"org/repo","confirmed":false})
            ),
            Ok(GoalRequest::Publish(GoalPublication {
                id: "one".into(),
                revision: 7,
                repository: "org/repo".into(),
                confirmed: false,
                selection: None,
            }))
        );
    }

    #[test]
    fn stop_receipt_matches_the_previous_journal_and_capacity_uses_its_own_revision() {
        let stop = json!({"action":"stop","id":"one","revision":7,"requestKey":"stop-this-goal-1"});
        assert_eq!(
            GoalRequest::parse("goal/control", stop),
            Ok(GoalRequest::Control(GoalCommand::Change(GoalChange {
                id: "one".into(),
                revision: 7,
                operation: GoalOperation::Stop,
                receipt: Some(ControlReceipt {
                    key: "stop-this-goal-1".into(),
                    fingerprint: "29997a95d2344a74bdd089ded8a9bd1907114f04e3c215cab2ebf8fc39660d8e"
                        .into()
                })
            })))
        );
        let mut capacity = json!({"action":"capacity","id":"one","revision":7,"token":"host","hostRevision":0,
            "confirmed":true,"operation":"limits","room":3,"managed":2,"total":4});
        assert!(GoalRequest::parse("goal/control", capacity.clone()).is_err());
        capacity["room"] = json!(2);
        assert_eq!(
            GoalRequest::parse("goal/control", capacity),
            Ok(GoalRequest::Control(GoalCommand::Change(GoalChange {
                id: "one".into(),
                revision: 7,
                receipt: None,
                operation: GoalOperation::Capacity(CapacityChange {
                    token: "host".into(),
                    host_revision: 0,
                    operation: CapacityOperation::Limits {
                        room: 2,
                        managed: 2,
                        total: 4
                    }
                }),
            })))
        );
    }

    #[test]
    fn refuses_incomplete_or_mixed_requests_before_admission() {
        assert_eq!(
            GoalRequest::parse("goal/other", Value::Null),
            Err(GoalRequestError::Unsupported)
        );
        for (method, wire) in [
            (
                "goal/plan",
                json!({"action":"stop","threadId":"room","id":"one","revision":7}),
            ),
            (
                "goal/plan",
                json!({"action":"plan","threadId":"room","goal":"g"}),
            ),
            (
                "goal/plan",
                json!({"action":"plan","threadId":"room","goal":"g","requestId":"a","auto":"false"}),
            ),
            ("goal/readiness", json!({"threadId":" "})),
            (
                "goal/control",
                json!({"action":"confirm","id":"one","revision":7,"unavailableConfirmed":true}),
            ),
            (
                "goal/control",
                json!({"action":"cancel","id":"one","revision":7,"unavailableConfirmed":true}),
            ),
            (
                "goal/control",
                json!({"action":"auto","id":"one","revision":7}),
            ),
            (
                "goal/control",
                json!({"action":"approve","id":"one","revision":7,"tasks":[]}),
            ),
            (
                "goal/publish",
                json!({"id":"one","revision":7,"repository":"org/repo"}),
            ),
        ] {
            assert!(
                matches!(
                    GoalRequest::parse(method, wire.clone()),
                    Err(GoalRequestError::Refused(_))
                ),
                "{wire}"
            );
        }
    }
}
