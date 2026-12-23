//! Candidate inputs for a separate native recovery consent, not a grant issuer.
//! In production only the checked driver and native owner broker may supply
//! the fresh identity samples. Neither is accepted as a frontend/RPC field.

use super::*;
use crate::application::port::outbound::goal_port::GoalControllerPort;
use crate::domain::delegation::BackendState;
use crate::domain::goal::ExecutionIntent;

fn candidate(
    state: &ChatgptShimState,
    thread: &str,
    request: &str,
    current_account: &str,
    current_web_host: &str,
    status: &ChatBackendStatus,
) -> Option<ExecutionIntent> {
    if state.goal_readiness(thread, Some(current_account), status) != GoalReadiness::Ready {
        return None;
    }
    let intent = state.goals.as_ref()?.active_execution(thread, request)?;
    let pinned = state.store.thread(thread)?;
    let original_turn = pinned
        .turns
        .iter()
        .find(|entry| entry.record.id == request)?;
    let (original_web_host, original_account) = state.approval_identity(thread, request)?;
    let account = format!("{:x}", Sha256::digest(current_account.as_bytes()));
    let configured = state.turn_tools(&pinned.record).ok()??;
    let tool = pinned.record.tool_host.as_ref()?;
    let room = state.room(thread).ok()?;
    if !original_turn.record.send_started
        || original_web_host != current_web_host
        || original_account != account
        || !state.goal_account_matches(thread, &account)
        || !pinned.record.tool_host_recorded
        || tool.location != "local"
        || configured.observation_directory.is_none()
        || intent.scope != room.cwd
        || intent.request != request
        || intent.thread != thread
        || intent.generation == 0
        || intent.target.is_none()
        || intent.target != room.target
    {
        return None;
    }
    Some(intent)
}

struct ReadOnlyGoalFixture(ExecutionIntent);
impl GoalControllerPort for ReadOnlyGoalFixture {
    fn active_execution(&self, thread: &str, request: &str) -> Option<ExecutionIntent> {
        (self.0.thread == thread && self.0.request == request).then(|| self.0.clone())
    }
    fn control(&self, _: &mut dyn GoalExecutorPort, _: &Value, _: i64) -> Result<Value> {
        anyhow::bail!("fixture is read only")
    }
    fn tick(&self, _: &mut dyn GoalExecutorPort, _: i64) -> Result<()> {
        anyhow::bail!("fixture is read only")
    }
    fn turn_blocker(&self, _: Option<&str>) -> Result<Option<Value>> {
        Ok(None)
    }
    fn publish(&self, _: &Value) -> Result<Value> {
        anyhow::bail!("fixture is read only")
    }
}

#[test]
fn paired_native_prompt_candidate_requires_the_verified_owner_and_actual_origin() -> Result<()> {
    use std::sync::Arc;
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path = Scratch(crate::test_utils::platform_safe_temp_dir().join(new_id("akra-r4-issuer")));
    std::fs::create_dir(&path.0)?;
    let mut state = ChatgptShimState::open(&path.0)?;
    state.tool_source = Some(serde_json::from_value(json!({
        "version":2,"defaultToolHost":"local",
        "toolHosts":[{"id":"local","name":"fixture-local","appId":"original-tunnel","label":"Fixture",
            "location":"local","observationDirectory":path.0}]
    }))?);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let connection = state.connect(tx);
    let opened = state
        .start_thread(connection, &json!({}), &mut vec![])
        .map_err(|e| anyhow!(e.message))?;
    let thread = opened["thread"]["id"]
        .as_str()
        .ok_or_else(|| anyhow!("no fixture room"))?;
    let request = "goal-paired-read-fixture";
    let driver_account = "synthetic-owner";
    let driver_host = "verified-webhost";
    state.bind_owner_account(
        thread,
        &format!("{:x}", Sha256::digest(driver_account.as_bytes())),
    )?;
    state.submit(
        thread,
        request,
        "synthetic request without driver execution",
        false,
    )?;
    let room = state.room(thread)?;
    let original = ExecutionIntent {
        goal: "goal-fixture".into(),
        plan_version: 1,
        task: "task-fixture".into(),
        generation: 1,
        request: request.into(),
        thread: thread.into(),
        scope: room.cwd,
        target: room.target,
    };
    state.goals = Some(Arc::new(ReadOnlyGoalFixture(original.clone())));
    let mut ready = ChatBackendStatus::unavailable("fixture");
    ready.status.state = BackendState::Ready;
    ready.account_match = AccountMatch::Match;
    let check =
        |state: &ChatgptShimState, account: &str, host: &str, status: &ChatBackendStatus| {
            candidate(state, thread, request, account, host, status)
        };
    assert!(check(&state, driver_account, driver_host, &ready).is_none());
    state
        .mark_send(thread, request, true, Some(driver_host))
        .map_err(|e| anyhow!(e))?;
    assert_eq!(
        check(&state, driver_account, driver_host, &ready),
        Some(original.clone())
    );
    assert!(check(&state, driver_account, "replacement-webhost", &ready).is_none());
    assert!(check(&state, "replacement-account", driver_host, &ready).is_none());
    ready.account_match = AccountMatch::Unknown;
    assert!(check(&state, driver_account, driver_host, &ready).is_none());
    ready.account_match = AccountMatch::Match;
    state.tool_source = None;
    assert!(check(&state, driver_account, driver_host, &ready).is_none());
    Ok(())
}
