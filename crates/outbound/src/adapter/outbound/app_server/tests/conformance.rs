//! Run the same application-owned stream contract against real Codex wire
//! decoding (a scripted local peer) and a non-Codex runtime. No model call.
use crate::adapter::outbound::app_server::{
    AppServerConnectionConfig, AppServerExecutionPolicy, CodexAppServerAdapter,
};
use crate::application::port::conversation_stream::{
    ConversationStreamEvent as Event, ConversationStreamSender, conversation_stream_channel,
};
use crate::application::port::outbound::interactive_turn_runtime_port::InteractiveTurnRuntimePort;
use crate::domain::conversation::{
    ConversationApprovalDecision, ConversationApprovalRequest, ConversationApprovalRequestKind,
    ConversationApprovalResolution, ConversationRuntimeControlTruth, ConversationSnapshot,
    ConversationTurnOptions,
};
use crate::domain::conversation_progressive_activity::{
    ConversationProgressiveActivityBatch, ConversationProgressiveActivityKind,
    ConversationProgressiveActivityObservation, ConversationProgressiveActivityPayload,
    ConversationProgressiveTokenUsage, ConversationProgressiveTokenUsageBreakdown as Tokens,
};
use crate::domain::task_usage::{UsageGap, UsageTurn};
use crate::domain::turn_terminal::{
    ConversationTurnApplicationDelivery, ConversationTurnError, ConversationTurnTerminalOutcome,
    ConversationTurnTerminalReceipt, ConversationTurnTerminalUncertainty,
};
use anyhow::{Result, bail};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    UsageRetry,
    Interrupted,
    Failed,
    Unknown,
    Approval,
    CancelRace,
}

impl Scenario {
    fn wire(self) -> &'static str {
        match self {
            Self::UsageRetry => "conformance_usage_retry",
            Self::Interrupted => "terminal_interrupted",
            Self::Failed => "terminal_failed",
            Self::Unknown => "terminal_unknown",
            Self::Approval => "conformance_approval",
            Self::CancelRace => "conformance_cancel_race",
        }
    }
    fn expected(self) -> &'static str {
        match self {
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            _ => "completed",
        }
    }
    fn approval(self) -> bool {
        matches!(self, Self::Approval | Self::CancelRace)
    }
}

#[derive(Default)]
struct Control {
    active: Option<(String, String)>,
    pending: bool,
    resolution: Option<ConversationApprovalResolution>,
}

struct NonCodex {
    scenario: Scenario,
    control: Mutex<Control>,
    changed: Condvar,
}

impl NonCodex {
    fn run(
        &self,
        thread_id: &str,
        sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        let turn_id = "fake-turn";
        sender.send(Event::ThreadPrepared {
            thread_id: thread_id.into(),
            title: "fixture".into(),
            cwd: "fixture".into(),
            runtime_envelope: Box::default(),
        })?;
        sender.send(Event::TurnStarted {
            turn_id: turn_id.into(),
            runtime_request: Box::default(),
        })?;
        if self.scenario == Scenario::UsageRetry {
            let tokens = Tokens {
                input_tokens: 60,
                total_tokens: 60,
                ..Default::default()
            };
            for sequence in 1..=2 {
                let batch = ConversationProgressiveActivityBatch::single(
                    ConversationProgressiveActivityObservation {
                        sequence,
                        thread_id: thread_id.into(),
                        turn_id: Some(turn_id.into()),
                        item_id: None,
                        kind: ConversationProgressiveActivityKind::TokenUsage,
                        payload: ConversationProgressiveActivityPayload::TokenUsage {
                            usage: ConversationProgressiveTokenUsage {
                                last: tokens,
                                total: tokens,
                                model_context_window: Some(1000),
                            },
                        },
                    },
                )
                .expect("valid synthetic usage");
                sender.send(Event::ProgressiveActivityObserved {
                    batch: Box::new(batch),
                })?;
            }
            sender.send(Event::TurnRetrying {
                thread_id: thread_id.into(),
                turn_id: turn_id.into(),
                error: ConversationTurnError::new("temporary fixture retry", None::<&str>, None),
            })?;
        }
        if self.scenario.approval() {
            let request = ConversationApprovalRequest {
                approval_id: "approval-fake".into(),
                server_request_id: "server-fake".into(),
                method: "fixture".into(),
                kind: ConversationApprovalRequestKind::CommandExecution,
                summary: "fixture".into(),
                details: Vec::new(),
            };
            let identity = request.identity();
            {
                let mut control = self.control.lock().unwrap();
                control.pending = true;
                control.resolution = None;
                control.active = Some((thread_id.into(), turn_id.into()));
            }
            sender.send(Event::ApprovalRequested { request })?;
            let control = self.control.lock().unwrap();
            let (mut control, _) = self
                .changed
                .wait_timeout_while(control, Duration::from_secs(5), |c| c.resolution.is_none())
                .unwrap();
            let resolution = control
                .resolution
                .take()
                .ok_or_else(|| anyhow::anyhow!("fixture approval timed out"))?;
            control.pending = false;
            control.active = None;
            drop(control);
            sender.send(Event::ApprovalResolved {
                request_identity: identity,
                resolution,
            })?;
        }
        let outcome = match self.scenario {
            Scenario::Interrupted => ConversationTurnTerminalOutcome::Interrupted,
            Scenario::Failed => ConversationTurnTerminalOutcome::Failed {
                error: ConversationTurnError::new("fixture failed", None::<&str>, None),
            },
            Scenario::Unknown => ConversationTurnTerminalOutcome::Unknown {
                reason: ConversationTurnTerminalUncertainty::UnknownStatus("fixture".into()),
                observed_error: None,
            },
            _ => ConversationTurnTerminalOutcome::Completed,
        };
        let receipt = ConversationTurnTerminalReceipt::new(thread_id, turn_id, outcome)
            .with_application_delivery(ConversationTurnApplicationDelivery::Confirmed);
        sender.send(Event::TurnTerminal {
            receipt: receipt.clone(),
        })?;
        Ok(receipt)
    }
}

impl InteractiveTurnRuntimePort for NonCodex {
    fn runtime_control_truth(&self) -> ConversationRuntimeControlTruth {
        ConversationRuntimeControlTruth::default()
    }
    fn load_conversation_snapshot(&self, _: &str) -> Result<ConversationSnapshot> {
        bail!("unsupported fixture snapshot")
    }
    fn request_stop_all_sessions(&self) -> Result<()> {
        bail!("unsupported fixture global stop")
    }
    fn run_new_thread_stream(
        &self,
        _: &str,
        _: &str,
        _: &[String],
        _: ConversationTurnOptions,
        sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        self.run("fake-thread", sender)
    }
    fn run_turn_stream(
        &self,
        thread_id: &str,
        _: &str,
        _: &[String],
        _: ConversationTurnOptions,
        sender: ConversationStreamSender,
    ) -> Result<ConversationTurnTerminalReceipt> {
        self.run(thread_id, sender)
    }
    fn resolve_approval_request(
        &self,
        id: &str,
        decision: ConversationApprovalDecision,
    ) -> Result<()> {
        let mut control = self.control.lock().unwrap();
        if !control.pending || id != "approval-fake" {
            bail!("approval is no longer pending");
        }
        control.pending = false;
        control.resolution = Some(match decision {
            ConversationApprovalDecision::Accept => ConversationApprovalResolution::Accepted,
            ConversationApprovalDecision::Decline => ConversationApprovalResolution::Declined,
        });
        self.changed.notify_all();
        Ok(())
    }
    fn request_turn_interrupt(&self, thread_id: &str, turn_id: &str) -> Result<()> {
        let mut control = self.control.lock().unwrap();
        if control.pending
            && control
                .active
                .as_ref()
                .is_some_and(|(thread, turn)| thread == thread_id && turn == turn_id)
        {
            control.pending = false;
            control.resolution = Some(ConversationApprovalResolution::Interrupted);
            self.changed.notify_all();
        }
        Ok(())
    }
}

fn assert_scenario(
    runtime: Arc<dyn InteractiveTurnRuntimePort>,
    cwd: &str,
    scenario: Scenario,
    resume: bool,
) {
    println!("conformance: {scenario:?}, resume={resume}");
    let (sender, receiver) = conversation_stream_channel();
    let worker = runtime.clone();
    let cwd = cwd.to_owned();
    let handle = std::thread::spawn(move || {
        if resume {
            worker.run_turn_stream(
                "resume-thread",
                "synthetic prompt",
                &[],
                ConversationTurnOptions::default(),
                sender,
            )
        } else {
            worker.run_new_thread_stream(
                &cwd,
                "synthetic prompt",
                &[],
                ConversationTurnOptions::default(),
                sender,
            )
        }
    });
    let mut thread = None;
    let mut turn = None;
    let mut usage = None;
    let mut retry_count = 0;
    let mut approval = None;
    let mut approval_resolved = false;
    let mut terminal = None;
    while let Ok(event) = receiver.recv_timeout(Duration::from_secs(15)) {
        assert!(terminal.is_none(), "event after terminal: {event:?}");
        match event {
            Event::ThreadPrepared { thread_id, .. } => {
                assert!(thread.is_none());
                if resume {
                    assert_eq!(thread_id, "resume-thread");
                }
                thread = Some(thread_id);
            }
            Event::TurnStarted { turn_id, .. } => {
                assert!(turn.is_none());
                let thread_id = thread.as_ref().expect("thread precedes turn");
                usage = Some(UsageTurn::new(thread_id.clone(), turn_id.clone(), None, 0));
                turn = Some(turn_id);
            }
            Event::ProgressiveActivityObserved { batch } => {
                for record in batch.records() {
                    let observation = record.observation();
                    if let ConversationProgressiveActivityPayload::TokenUsage { usage: tokens } =
                        &observation.payload
                    {
                        assert_eq!(Some(&observation.thread_id), thread.as_ref());
                        assert_eq!(observation.turn_id.as_ref(), turn.as_ref());
                        usage.as_mut().unwrap().observe(
                            i64::try_from(record.last_sequence()).unwrap(),
                            tokens.last,
                            tokens.total,
                        );
                    }
                }
            }
            Event::TurnRetrying {
                thread_id, turn_id, ..
            } => {
                assert_eq!(Some(&thread_id), thread.as_ref());
                assert_eq!(Some(&turn_id), turn.as_ref());
                retry_count += 1;
            }
            Event::ApprovalRequested { request } => {
                assert!(approval.is_none());
                approval = Some(request.identity());
                if scenario == Scenario::CancelRace {
                    runtime
                        .request_turn_interrupt(
                            thread.as_deref().unwrap(),
                            turn.as_deref().unwrap(),
                        )
                        .unwrap();
                } else {
                    runtime
                        .resolve_approval_request(
                            &request.approval_id,
                            ConversationApprovalDecision::Accept,
                        )
                        .unwrap();
                    assert!(
                        runtime
                            .resolve_approval_request(
                                &request.approval_id,
                                ConversationApprovalDecision::Accept
                            )
                            .is_err()
                    );
                }
            }
            Event::ApprovalResolved {
                request_identity,
                resolution,
            } => {
                assert_eq!(Some(&request_identity), approval.as_ref());
                assert!(!approval_resolved);
                assert_eq!(
                    resolution,
                    if scenario == Scenario::CancelRace {
                        ConversationApprovalResolution::Interrupted
                    } else {
                        ConversationApprovalResolution::Accepted
                    }
                );
                approval_resolved = true;
                assert!(
                    runtime
                        .resolve_approval_request(
                            &request_identity.approval_id,
                            ConversationApprovalDecision::Accept
                        )
                        .is_err()
                );
            }
            Event::TurnTerminal { receipt } => {
                assert_eq!(Some(&receipt.thread_id), thread.as_ref());
                assert_eq!(Some(&receipt.turn_id), turn.as_ref());
                terminal = Some(receipt);
            }
            Event::Failed { message } => panic!("unexpected failure: {message}"),
            _ => {}
        }
    }
    let result = handle.join().unwrap().unwrap();
    let terminal = terminal.expect("one authoritative terminal");
    assert_eq!(result, terminal);
    assert_eq!(terminal.outcome.status_label(), scenario.expected());
    assert_eq!(
        terminal.is_completed_and_confirmed(),
        scenario.expected() == "completed"
    );
    assert_eq!(retry_count, usize::from(scenario == Scenario::UsageRetry));
    assert_eq!(approval_resolved, scenario.approval());
    let execution = usage.unwrap().execution();
    if scenario == Scenario::UsageRetry {
        assert_eq!(execution.observed_tokens.unwrap().total_tokens, 60);
        assert!(execution.gaps.is_empty());
    } else {
        assert!(execution.observed_tokens.is_none());
        assert!(execution.gaps.contains(&UsageGap::UsageNotObserved));
    }
    assert!(
        runtime
            .resolve_approval_request("absent-approval", ConversationApprovalDecision::Accept)
            .is_err()
    );
}

const SCENARIOS: [Scenario; 6] = [
    Scenario::UsageRetry,
    Scenario::Interrupted,
    Scenario::Failed,
    Scenario::Unknown,
    Scenario::Approval,
    Scenario::CancelRace,
];

#[test]
fn runtime_conformance_non_codex() {
    for scenario in SCENARIOS {
        for resume in [false, true] {
            let runtime = Arc::new(NonCodex {
                scenario,
                control: Mutex::default(),
                changed: Condvar::new(),
            });
            assert_scenario(runtime, "fixture", scenario, resume);
        }
    }
}

struct ScriptedCodex {
    executable: std::path::PathBuf,
    cwd: std::path::PathBuf,
    script: std::path::PathBuf,
}

impl Drop for ScriptedCodex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.script);
        let _ = std::fs::remove_file(self.script.with_extension("jsonl"));
    }
}

impl ScriptedCodex {
    fn install() -> Self {
        use std::path::PathBuf;
        use std::process::Command;
        let program = if cfg!(windows) { "python" } else { "python3" };
        let interpreter = Command::new(program)
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .expect("Python interpreter for scripted transport");
        assert!(interpreter.status.success());
        let executable = PathBuf::from(String::from_utf8(interpreter.stdout).unwrap().trim());
        let cwd = std::env::current_dir().unwrap();
        let path = std::env::temp_dir().join(format!(
            "akra-conformance-{}-{}.py",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, super::fake_codex_script()).unwrap();
        Self {
            executable,
            cwd,
            script: path,
        }
    }

    fn config(&self, scenario: &str, log: bool) -> AppServerConnectionConfig {
        let mut environment = vec![
            ("AKRA_FAKE_APP_SERVER_SCENARIO".into(), scenario.into()),
            (
                "AKRA_CONFORMANCE_CWD".into(),
                self.cwd.as_os_str().to_owned(),
            ),
            ("PYTHONIOENCODING".into(), "utf-8".into()),
        ];
        if log {
            environment.push((
                "AKRA_FAKE_APP_SERVER_LOG".into(),
                self.script.with_extension("jsonl").into_os_string(),
            ));
        }
        if let Some(path) = std::env::var_os("PATH") {
            environment.push(("PATH".into(), path));
        }
        AppServerConnectionConfig::default()
            .with_test_process(self.executable.clone(), environment)
            .with_test_script(&self.script)
    }
}

#[test]
fn runtime_conformance_codex_scripted_transport() {
    let fixture = ScriptedCodex::install();
    for scenario in SCENARIOS {
        for resume in [false, true] {
            let config = fixture.config(scenario.wire(), false);
            let runtime = Arc::new(CodexAppServerAdapter::with_configs(
                "conformance",
                "fixture",
                config,
                AppServerExecutionPolicy::default(),
            ));
            assert_scenario(runtime, fixture.cwd.to_str().unwrap(), scenario, resume);
        }
    }
}

fn selected_adapter(
    fixture: &ScriptedCodex,
    scenario: &str,
    saved: Option<ConversationTurnOptions>,
) -> CodexAppServerAdapter {
    use crate::application::port::outbound::conversation_thread_turn_options_port::ConversationThreadTurnOptionsPort;

    struct Saved(Option<ConversationTurnOptions>);
    impl ConversationThreadTurnOptionsPort for Saved {
        fn load_turn_options(
            &self,
            _: &str,
            thread_id: &str,
        ) -> Result<Option<ConversationTurnOptions>> {
            assert_eq!(thread_id, "thread-2");
            Ok(self.0.clone())
        }
        fn store_turn_options(&self, _: &str, _: &str, _: &ConversationTurnOptions) -> Result<()> {
            panic!("a turn does not rewrite the user's stored preferences")
        }
    }

    CodexAppServerAdapter::with_configs_and_prompt_log_and_thread_turn_options(
        "conformance",
        "fixture",
        fixture.config(scenario, true),
        // Deliberately broader than the peer's on-request/read-only thread.
        AppServerExecutionPolicy::default(),
        Arc::new(super::super::NoopAppServerPromptLogPort),
        Arc::new(Saved(saved)),
    )
}

fn baseline_options() -> ConversationTurnOptions {
    ConversationTurnOptions {
        model: Some("gpt-featured".into()),
        reasoning_effort: Some(crate::domain::conversation::ConversationReasoningEffort::Low),
    }
}

fn selected_turn(
    fixture: &ScriptedCodex,
    adapter: &CodexAppServerAdapter,
    choices: Option<ConversationTurnOptions>,
) -> Result<ConversationTurnTerminalReceipt> {
    let (sender, _receiver) = conversation_stream_channel();
    adapter.run_turn_stream_with_overrides(
        "thread-2",
        "selected",
        &[],
        ConversationTurnOptions::default(),
        choices.map(
            |options| crate::domain::conversation::ConversationTurnSelection {
                thread_cwd: fixture.cwd.to_string_lossy().into_owned(),
                options,
            },
        ),
        sender,
    )
}

fn selected_log(fixture: &ScriptedCodex) -> Vec<serde_json::Value> {
    std::fs::read_to_string(fixture.script.with_extension("jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn explicit_turn_selection_uses_the_resumed_account_catalog_and_never_changes_saved_policy() {
    use crate::domain::conversation::ConversationReasoningEffort::{Low, Medium, XHigh};
    let fixture = ScriptedCodex::install();
    let adapter = selected_adapter(&fixture, "cli_selection", Some(baseline_options()));
    let run = |model: Option<&str>,
               reasoning_effort: Option<
        crate::domain::conversation::ConversationReasoningEffort,
    >| {
        let overrides =
            (model.is_some() || reasoning_effort.is_some()).then_some(ConversationTurnOptions {
                model: model.map(str::to_owned),
                reasoning_effort,
            });
        selected_turn(&fixture, &adapter, overrides)
    };
    for (model, effort) in [
        (Some("model-B"), Some(XHigh)),
        (Some("model-B"), None),
        (None, Some(Medium)),
        (None, None),
    ] {
        assert!(run(model, effort).unwrap().is_completed_and_confirmed());
    }
    assert!(run(Some("model-B"), Some(Low)).is_err());
    assert!(run(Some("unavailable"), Some(XHigh)).is_err());

    let requests = selected_log(&fixture);
    let params = |method: &str| {
        requests
            .iter()
            .filter(|request| request["method"] == method)
            .map(|request| &request["params"])
            .collect::<Vec<_>>()
    };
    assert!(params("thread/start").is_empty());
    assert_eq!(params("model/list").len(), 10);
    assert!(
        params("model/list")
            .iter()
            .all(|request| request["includeHidden"] == false)
    );
    let restores = params("thread/settings/update");
    assert_eq!(restores.len(), 6);
    for restore in restores {
        assert_eq!(
            restore,
            &serde_json::json!({"threadId":"thread-2","model":"gpt-featured","effort":"low"})
        );
    }
    for applied in params("fake/before_resume") {
        assert_eq!(
            applied,
            &serde_json::json!({"model":"gpt-featured","effort":"low"})
        );
    }
    for (index, resume) in params("thread/resume").iter().enumerate() {
        assert_eq!(resume["threadId"], "thread-2");
        if index == 3 {
            assert_eq!(resume["model"], "gpt-featured");
        } else {
            for key in ["model", "approvalPolicy", "approvalsReviewer", "sandbox"] {
                assert!(resume.get(key).is_none(), "{key}");
            }
        }
    }
    let turns = params("turn/start");
    assert_eq!(
        turns.len(),
        4,
        "invalid choices must not trigger a fallback turn"
    );
    for (turn, (model, effort)) in turns.iter().zip([
        ("model-B", "xhigh"),
        ("model-B", "medium"),
        ("gpt-featured", "medium"),
        ("gpt-featured", "low"),
    ]) {
        assert_eq!(turn["threadId"], "thread-2");
        assert_eq!(turn["model"], model);
        assert_eq!(turn["effort"], effort);
        if effort == "low" {
            assert_eq!(turn["approvalPolicy"], "never");
            assert_eq!(turn["sandboxPolicy"]["type"], "dangerFullAccess");
        } else {
            for key in ["approvalPolicy", "approvalsReviewer", "sandboxPolicy"] {
                assert!(turn.get(key).is_none(), "{key}");
            }
        }
    }
}

#[test]
fn explicit_turn_selection_rejects_an_unbound_or_drifting_baseline_without_sending() {
    use crate::domain::conversation::{TURN_SELECTION_UNBOUND, TURN_SELECTION_UNSUPPORTED};
    let saved = baseline_options();
    for (scenario, options) in [
        ("cli_selection", None),
        (
            "cli_selection",
            Some(ConversationTurnOptions::app_server_default()),
        ),
        (
            "cli_selection",
            Some(ConversationTurnOptions {
                reasoning_effort: None,
                ..saved.clone()
            }),
        ),
        (
            "cli_selection",
            Some(ConversationTurnOptions {
                model: None,
                ..saved.clone()
            }),
        ),
        ("cli_selection_drift", Some(saved.clone())),
        ("cli_selection_old", Some(saved.clone())),
        ("cli_selection_stable", Some(saved.clone())),
        ("cli_selection_busy", Some(saved.clone())),
        ("cli_selection_busy_resume", Some(saved.clone())),
    ] {
        let fixture = ScriptedCodex::install();
        let adapter = selected_adapter(&fixture, scenario, options.clone());
        let error = selected_turn(
            &fixture,
            &adapter,
            Some(ConversationTurnOptions {
                model: Some("model-B".into()),
                reasoning_effort: None,
            }),
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            if matches!(scenario, "cli_selection_old" | "cli_selection_stable") {
                TURN_SELECTION_UNSUPPORTED
            } else {
                TURN_SELECTION_UNBOUND
            }
        );
        assert!(
            !selected_log(&fixture)
                .iter()
                .any(|r| r["method"] == "turn/start")
        );
        if options.is_none() {
            // An existing legacy/external thread still inherits its own defaults.
            assert!(
                selected_turn(&fixture, &adapter, None)
                    .unwrap()
                    .is_completed_and_confirmed()
            );
            let requests = selected_log(&fixture);
            let start = requests
                .iter()
                .find(|r| r["method"] == "turn/start")
                .unwrap();
            for field in ["model", "effort"] {
                assert!(start["params"].get(field).is_none());
            }
        }
    }
}

#[test]
fn explicit_turn_selection_restores_after_interruption_and_failure_and_never_retries_a_turn() {
    for scenario in [
        "cli_selection_error",
        "cli_selection_interrupted",
        "cli_selection_failed",
        "cli_selection_lost_restore",
    ] {
        let fixture = ScriptedCodex::install();
        let adapter = selected_adapter(&fixture, scenario, Some(baseline_options()));
        let result = selected_turn(
            &fixture,
            &adapter,
            Some(ConversationTurnOptions {
                model: Some("model-B".into()),
                reasoning_effort: None,
            }),
        );
        match scenario {
            "cli_selection_lost_restore" => assert_eq!(
                result.unwrap_err().to_string(),
                crate::domain::conversation::TURN_SELECTION_RESTORE_FAILED
            ),
            "cli_selection_error" => assert!(result.is_err()),
            "cli_selection_interrupted" => assert_eq!(
                result.unwrap().outcome,
                ConversationTurnTerminalOutcome::Interrupted
            ),
            _ => assert!(matches!(
                result.unwrap().outcome,
                ConversationTurnTerminalOutcome::Failed { .. }
            )),
        }
        let requests = selected_log(&fixture);
        assert_eq!(
            requests
                .iter()
                .filter(|r| r["method"] == "turn/start")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|r| r["method"] == "thread/settings/update")
                .count(),
            2
        );
        // Even with a failed restoration and a reset process, the next Akra
        // turn must explicitly send BOTH original settings, never inherit.
        let _ = selected_turn(&fixture, &adapter, None);
        let requests = selected_log(&fixture);
        let observed = requests
            .iter()
            .rev()
            .find(|r| r["method"] == "fake/before_resume")
            .unwrap();
        assert_eq!(
            observed["params"]["effort"],
            if scenario == "cli_selection_lost_restore" {
                "medium"
            } else {
                "low"
            }
        );
        let start = requests
            .iter()
            .rev()
            .find(|r| r["method"] == "turn/start")
            .unwrap();
        assert_eq!(start["params"]["effort"], "low");
        assert_eq!(start["params"]["model"], "gpt-featured");
    }
}

#[test]
fn explicit_turn_selection_never_falls_through_to_an_unsupported_runtime() {
    let runtime = NonCodex {
        scenario: Scenario::UsageRetry,
        control: Mutex::default(),
        changed: Condvar::new(),
    };
    let (sender, receiver) = conversation_stream_channel();
    let result = runtime.run_turn_stream_with_overrides(
        "thread-2",
        "selected",
        &[],
        ConversationTurnOptions::default(),
        Some(crate::domain::conversation::ConversationTurnSelection {
            thread_cwd: "/repo".into(),
            options: ConversationTurnOptions::default(),
        }),
        sender,
    );
    assert_eq!(
        result.unwrap_err().to_string(),
        crate::domain::conversation::TURN_SELECTION_UNSUPPORTED
    );
    assert_eq!(receiver.try_iter().count(), 0);
}
