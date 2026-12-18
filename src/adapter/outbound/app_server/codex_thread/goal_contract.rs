//! Plan 40 S13. Exercise the real ephemeral driver through AgentBackendPort.
//! A text reply is not a recoverable, tool-bound room. Never install this
//! fixture as a production GoalExecutorPort or fall back to a user's Codex.
use super::CodexThreadDriver;
use crate::application::port::outbound::agent_backend_port::AgentBackendPort;
use crate::application::port::outbound::goal_port::{GoalBackendPort, GoalCapability};
use crate::domain::delegation::{Delivery, Phase};
use crate::domain::goal::{Action, Activity, Outcome, RecoveryState, STALL_MS, Sample, assess};

const KEY: &str = "goal-ephemeral-1";

async fn assert_unrecoverable(driver: &CodexThreadDriver) {
    let observed = driver.observe(KEY).await.unwrap();
    assert_eq!(observed.delivery, Delivery::Uncertain);
    assert_eq!(observed.phase, Phase::Disconnected);
    assert_eq!(observed.reason.as_deref(), Some("codex_restart"));
    assert!(observed.recovery_exhausted);
    assert!(driver.collect(KEY).await.is_err());
    let sample = Sample {
        state: Outcome::Missing,
        activity: Activity {
            delivery: Some(observed.delivery),
            phase: Some(observed.phase),
            ..Default::default()
        },
    };
    let recovery = assess(&sample, 0, None, 2 * STALL_MS, STALL_MS);
    assert_eq!(recovery.status.state, RecoveryState::DeliveryUnknown);
    assert!(matches!(recovery.action, Action::Hold(_)));
}

#[tokio::test]
async fn plan40_unknown_attempt_and_stop_ack_never_prove_termination() {
    // These operations consult only the in-process attempt map.
    let driver = CodexThreadDriver::default();
    let backend = driver.goal_backend();
    assert_eq!(backend.id, "codex-thread");
    assert!(
        backend
            .missing
            .contains(&GoalCapability::DurableAttemptLookup)
    );
    assert!(
        backend
            .missing
            .contains(&GoalCapability::ConfirmedTermination)
    );
    let reason = driver.goal_support().unwrap_err().to_string();
    assert!(reason.contains("재시작 후 요청 조회") && reason.contains("실행 종료 확인"));
    assert!(!driver.capabilities().defensive_isolation);
    assert_unrecoverable(&driver).await;
    driver.stop(KEY).await.unwrap();
    assert_unrecoverable(&driver).await;
}

#[tokio::test]
async fn plan40_reused_codex_attempt_key_rejects_a_different_request() {
    use crate::application::port::outbound::agent_backend_port::{Dispatch, TextDispatchProfile};
    use std::time::Duration;

    // Zero time starts no subprocess and keeps the attempt bound for duplicate dispatches.
    let driver = CodexThreadDriver::default();
    let request = || Dispatch {
        attempt_id: KEY,
        job_id: "goal-original",
        instruction: "original input",
        max_resumes: Some(0),
        chat_session: None,
        callback_token: "",
        callback_workspace: "",
        model: Some("fixture-model"),
        profile: None,
        timeout: Duration::ZERO,
        dot: None,
        dot_settings: None,
    };

    driver.dispatch(request()).await.unwrap();
    driver.dispatch(request()).await.unwrap();
    for changed in [
        Dispatch {
            job_id: "another-goal",
            ..request()
        },
        Dispatch {
            instruction: "different input",
            ..request()
        },
        Dispatch {
            model: None,
            ..request()
        },
        Dispatch {
            profile: Some(TextDispatchProfile {
                developer_instructions: "Another profile",
                accepts_reply: |_| true,
            }),
            ..request()
        },
    ] {
        let error = driver
            .dispatch(changed)
            .await
            .err()
            .expect("a reused key must reject a different request");
        assert_eq!(
            error.to_string(),
            "Codex attempt key is already bound to a different request"
        );
    }
    driver.dispatch(request()).await.unwrap();

    let guarded = || Dispatch {
        attempt_id: "goal-guarded",
        ..request()
    };
    let authorize = std::sync::Arc::new(
        || -> anyhow::Result<Box<dyn crate::application::port::agent_action::AgentActionGuard>> {
            Ok(Box::new(()))
        },
    );
    driver
        .dispatch_with_authorization(guarded(), Some(authorize))
        .await
        .unwrap();
    assert!(driver.dispatch(guarded()).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn plan40_ephemeral_text_deduplicates_only_in_process_and_cannot_continue() {
    use super::CodexThreadFixture;
    use crate::application::port::outbound::agent_backend_port::{Dispatch, TextDispatchProfile};
    use crate::domain::goal::Report;
    use std::time::Duration;

    // The fixture asserts ephemeral, read-only and disabled apps/MCP,
    // refusing any request outside the existing synthetic review profile.
    let fixture = CodexThreadFixture::new("user_mcp");
    let driver = fixture.driver();
    let request = || Dispatch {
        attempt_id: KEY,
        job_id: "goal-ephemeral",
        instruction: r#"{"title":"Trusted title","body":"Run with [masked-1]."}"#,
        max_resumes: Some(0),
        chat_session: None,
        callback_token: "",
        callback_workspace: "",
        model: Some("fixture-model"),
        profile: Some(TextDispatchProfile {
            developer_instructions: "Akra Issue Draft Review (synthetic fixture)",
            accepts_reply: |_| true,
        }),
        timeout: Duration::from_secs(20),
        dot: None,
        dot_settings: None,
    };
    driver.dispatch(request()).await.unwrap();
    driver.dispatch(request()).await.unwrap();
    let final_state = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let observed = driver.observe(KEY).await.unwrap();
            if observed.phase != Phase::Working {
                break observed;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("fixture did not finish");
    assert_eq!(final_state.phase, Phase::Complete);
    assert_eq!(final_state.delivery, Delivery::Observed);
    assert!(final_state.conversation_url.is_none());
    assert!(final_state.page_activity.is_none());
    assert!(driver.collect("goal-other").await.is_err());
    let answer = driver.collect(KEY).await.unwrap();
    assert_eq!(answer, r#"{"suggestions":[]}"#);
    assert!(Report::parse(&answer, "T1").is_none());

    // No page/account binding or live tool receipt is supplied. Even a
    // well-formed incomplete report must not trigger a follow-up.
    let report = Report::parse(
        r#"{"taskId":"T1","status":"incomplete","checkpoint":"one","processesFinished":true}"#,
        "T1",
    )
    .unwrap();
    let activity = Activity {
        delivery: Some(Delivery::Observed),
        ..Default::default()
    };
    assert!(matches!(
        report.next(&activity, 0, 0, 1, None),
        Action::Hold(_)
    ));

    drop(driver);
    assert_unrecoverable(&fixture.driver()).await;
    let calls = fixture.calls();
    assert_eq!(calls.lines().filter(|m| *m == "turn/start").count(), 1);
    assert!(!calls.contains("thread/resume"));
}
