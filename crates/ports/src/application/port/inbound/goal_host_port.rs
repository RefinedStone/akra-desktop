//! 목표 호스트의 입구이다 (#3927). Gateway 가 `goal/*` 요청을 해석해 넘기고, 유휴 종료 전에 남은 일을 묻는다.
mod request;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
pub use request::*;
use serde_json::Value;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::goal_protocol::{CapacityChange, CapacityOperation};
    use crate::domain::goal::ControlReceipt;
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
