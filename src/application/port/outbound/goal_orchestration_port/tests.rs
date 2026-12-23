use futures_util::future::{FutureExt, ready};

use super::*;
use crate::domain::goal_orchestration::model::{
    ExecutionState, ExecutionTarget, GoalAction, GoalControl, GoalTaskKey, PageState, PolicyInput,
    TaskState,
};
use crate::domain::goal_orchestration::next_action;

struct FakeObserver(ExecutionState);

impl GoalObservationPort for FakeObserver {
    fn observe<'a>(
        &'a self,
        binding: &'a ExecutionBinding,
    ) -> BoxFuture<'a, Result<ExecutionObservation>> {
        ready(Ok(ExecutionObservation {
            binding: binding.clone(),
            revision: 1,
            observed_at_ms: 100,
            state: self.0,
            page: PageState::Ready,
        }))
        .boxed()
    }
}

#[test]
fn the_same_contract_accepts_an_alternate_observer_without_the_chatgpt_shim() {
    let binding = ExecutionBinding {
        task: GoalTaskKey {
            workspace_id: "workspace".into(),
            goal_id: "goal".into(),
            plan_version: 1,
            task_id: "task".into(),
        },
        attempt_id: "attempt".into(),
        request_id: "request".into(),
        target: ExecutionTarget {
            account_id: "test-account".into(),
            profile_id: "test-profile".into(),
            tool_host_id: "test-host".into(),
            connector_id: None,
            thread_id: "thread".into(),
            conversation_id: Some("conversation".into()),
        },
        turn_id: Some("turn".into()),
    };
    for (observer, action) in [
        (FakeObserver(ExecutionState::Running), GoalAction::Wait),
        (FakeObserver(ExecutionState::Ended), GoalAction::Verify),
    ] {
        let port: &dyn GoalObservationPort = &observer;
        let observation = port.observe(&binding).now_or_never().unwrap().unwrap();
        assert_eq!(
            next_action(&PolicyInput {
                task: &binding.task,
                control: GoalControl::Running,
                state: TaskState::DispatchClaimed {
                    binding: &binding,
                    observed_through: 0,
                },
                observation: Some(&observation),
                minimum_observation_revision: 1,
                verification: None,
                now_ms: 100,
                observation_max_age_ms: 50,
                page_recoveries_remaining: 0,
                automatic_resume_used: false,
                repair_authorized: false,
            }),
            action,
        );
    }
}
