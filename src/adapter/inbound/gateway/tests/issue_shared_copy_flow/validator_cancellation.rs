use super::{World, public_text, publish_request, run_isolated};
use crate::adapter::inbound::gateway::tests::next_json_matching;
use crate::application::port::outbound::issue_code_validator_runner_port::{
    IssueCodeValidatorCancellation, IssueCodeValidatorRunOutcome, IssueCodeValidatorRunRequest,
    IssueCodeValidatorRunnerPort,
};
use crate::application::port::outbound::issue_policy_source_port::IssuePolicySourcePort;
use anyhow::Result;
use futures_util::SinkExt;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PauseAt {
    PolicyRead,
    RunningValidator,
}

struct Pause {
    reached: oneshot::Sender<()>,
    release: mpsc::Receiver<()>,
}

// The real Gateway and service stay in control of publication. Pause one synchronous
// boundary after the client has previewed and approved its edit.
struct ControlledValidator {
    pause_at: PauseAt,
    pause: Mutex<Option<Pause>>,
    runs: AtomicUsize,
}

impl ControlledValidator {
    fn pause_once(&self, stage: PauseAt) {
        if stage == self.pause_at
            && let Some(pause) = self.pause.lock().unwrap().take()
        {
            pause.reached.send(()).expect("Gateway test is listening");
            pause
                .release
                .recv_timeout(Duration::from_secs(20))
                .expect("Gateway test releases the worker");
        }
    }
}

impl IssuePolicySourcePort for ControlledValidator {
    fn load_user_policy_toml(&self) -> Result<Option<String>> {
        self.pause_once(PauseAt::PolicyRead);
        let command = if cfg!(windows) {
            "C:/fixtures/required-validator.exe"
        } else {
            "/fixtures/required-validator"
        };
        Ok(Some(format!(
            "[approved_code_validators.fixture]\ncommand = \"{command}\"\nsha256 = \"{}\"\n",
            "a".repeat(64)
        )))
    }

    fn load_project_policy_toml(&self, _: &str) -> Result<Option<String>> {
        Ok(Some(
            "[[code_validators]]\nid = \"fixture\"\nrequired = true\ntargets = [\"publish\"]\n"
                .to_owned(),
        ))
    }
}

impl IssueCodeValidatorRunnerPort for ControlledValidator {
    fn run(
        &self,
        _: IssueCodeValidatorRunRequest,
        _: &IssueCodeValidatorCancellation,
    ) -> IssueCodeValidatorRunOutcome {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.pause_once(PauseAt::RunningValidator);
        IssueCodeValidatorRunOutcome::Passed
    }
}

async fn check_cancel(pause_at: PauseAt) {
    let mut world = World::new();
    let validator = Arc::new(ControlledValidator {
        pause_at,
        pause: Mutex::default(),
        runs: AtomicUsize::default(),
    });
    world.policy_source = validator.clone();
    world.validator = validator.clone();
    let mut session = world.start().await;
    let mut request = publish_request(&world, &mut session, public_text(), true).await;
    assert!(request["approval"].is_object(), "{request}");
    request["validationId"] = json!("required-edit");
    let (reached, waiting) = oneshot::channel();
    let (release, resume) = mpsc::channel();
    *validator.pause.lock().unwrap() = Some(Pause {
        reached,
        release: resume,
    });

    session.websocket.send(Message::text(json!({
        "jsonrpc": "2.0", "id": "pending-edit", "method": "akra/issue/publish", "params": request
    }).to_string())).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), waiting)
        .await
        .expect("publish reaches the requested boundary")
        .unwrap();
    let cancel = session
        .call(
            "akra/issue/validation/cancel",
            json!({"validationId": "required-edit"}),
        )
        .await;
    assert_eq!(cancel["result"]["cancelled"], true, "{cancel}");
    release.send(()).unwrap();

    let blocked = next_json_matching(&mut session.websocket, |v| v["id"] == "pending-edit").await;
    assert_eq!(blocked["result"]["status"], "blocked", "{blocked}");
    assert_eq!(
        blocked["result"]["preview"]["publishable"], false,
        "{blocked}"
    );
    let errors = &blocked["result"]["preview"]["errors"];
    assert_eq!(errors.as_array().unwrap().len(), 1, "{blocked}");
    assert_eq!(errors[0]["field"], "code_validator", "{blocked}");
    assert_eq!(errors[0]["kind"], "cancelled", "{blocked}");
    let runs = usize::from(pause_at == PauseAt::RunningValidator);
    assert_eq!(validator.runs.load(Ordering::SeqCst), runs);
    assert_eq!(world.writes(), 0);
    let finished = session
        .call(
            "akra/issue/validation/cancel",
            json!({"validationId": "required-edit"}),
        )
        .await;
    assert_eq!(finished["result"]["cancelled"], false, "{finished}");

    let confirmed = session.call("akra/issue/publish", request).await;
    assert_eq!(confirmed["result"]["status"], "confirmed", "{confirmed}");
    assert_eq!(validator.runs.load(Ordering::SeqCst), runs + 1);
    assert_eq!(world.writes(), 1);
    session.close().await;
}

#[test]
fn cancel_before_validator_start_skips_execution_and_remote_write() {
    run_isolated(
        "validator_cancellation::cancel_before_validator_start_skips_execution_and_remote_write",
        check_cancel(PauseAt::PolicyRead),
    );
}

#[test]
fn cancel_during_validation_blocks_late_success_and_remote_write() {
    run_isolated(
        "validator_cancellation::cancel_during_validation_blocks_late_success_and_remote_write",
        check_cancel(PauseAt::RunningValidator),
    );
}
