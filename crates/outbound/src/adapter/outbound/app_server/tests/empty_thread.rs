//! Exercise the actual Codex protocol against the local scripted peer, never a live account.
use super::super::{
    CLI_THREAD_SOURCE, GatewayThreadCreationUnknown, InitialThreadSettings,
    protected_thread_workspace,
};
use super::{
    AppServerConnectionConfig, AppServerExecutionPolicy, ApprovalPolicyValue,
    ApprovalsReviewerValue, CodexAppServerAdapter, SandboxModeValue,
};
use serde_json::{Value, json};
use std::process::Command;

const THREAD_ID: &str = "0193cbe0-ea92-7c6a-8a87-412058bfbf5a";

fn scripted_adapter(scenario: &str) -> (CodexAppServerAdapter, std::path::PathBuf) {
    let program = if cfg!(windows) { "python" } else { "python3" };
    let interpreter = Command::new(program)
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .unwrap();
    assert!(interpreter.status.success());
    let cwd = std::env::current_dir().unwrap();
    let script = crate::test_utils::platform_safe_temp_dir().join(format!(
        "akra-blank-{}-{}.py",
        std::process::id(),
        rand::random::<u64>()
    ));
    let log = script.with_extension("log");
    std::fs::write(&script, super::fake_codex_script()).unwrap();
    let mut environment = vec![
        ("AKRA_FAKE_APP_SERVER_SCENARIO".into(), scenario.into()),
        ("AKRA_CONFORMANCE_CWD".into(), cwd.as_os_str().to_owned()),
        (
            "AKRA_FAKE_APP_SERVER_LOG".into(),
            log.as_os_str().to_owned(),
        ),
        ("PYTHONIOENCODING".into(), "utf-8".into()),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        environment.push(("PATH".into(), path));
    }
    let config = AppServerConnectionConfig::default()
        .with_test_process(
            String::from_utf8(interpreter.stdout).unwrap().trim(),
            environment,
        )
        .with_test_script(&script);
    let adapter = CodexAppServerAdapter::with_configs(
        "akra-cli",
        "fixture",
        config,
        AppServerExecutionPolicy {
            approval_policy: ApprovalPolicyValue::Untrusted,
            approvals_reviewer: Some(ApprovalsReviewerValue::User),
            sandbox_mode: SandboxModeValue::ReadOnly,
        },
    );
    (adapter, script)
}

fn run(scenario: &str, choice: Option<(&str, &str)>, expected: &str) -> Vec<Value> {
    let (adapter, script) = scripted_adapter(scenario);
    let log = script.with_extension("log");
    let cwd = std::env::current_dir().unwrap();
    let mut conn = adapter.open_connection().unwrap();
    conn.initialize().unwrap();
    let settings = choice.map(|(m, e)| InitialThreadSettings::new(m.into(), e.into()).unwrap());
    let result = adapter.start_empty_thread_on(
        &mut conn,
        protected_thread_workspace(cwd.to_str().unwrap()).unwrap(),
        Some(CLI_THREAD_SOURCE),
        settings.as_ref(),
    );
    drop(conn);
    let requests: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let _ = std::fs::remove_file(script);
    let _ = std::fs::remove_file(log);
    assert_eq!(
        requests[0]["params"]["capabilities"]["experimentalApi"],
        false
    );
    assert!(requests.iter().all(|r| matches!(
        r["method"].as_str(),
        Some("initialize" | "initialized" | "model/list" | "thread/start" | "thread/read")
    )));
    let starts = requests
        .iter()
        .filter(|r| r["method"] == "thread/start")
        .count();
    assert_eq!(starts, usize::from(expected != "rejected"), "{scenario}");
    if expected == "observed" {
        let expected_id = if scenario == "cli_empty_blank_id" {
            " "
        } else {
            THREAD_ID
        };
        assert_eq!(result.unwrap().thread_id, expected_id);
        assert_eq!(
            requests.last().unwrap()["params"],
            json!({"threadId":expected_id,"includeTurns":false})
        );
    } else {
        let Err(err) = result else {
            panic!("expected unsuccessful creation");
        };
        assert_eq!(
            err.is::<GatewayThreadCreationUnknown>(),
            expected == "unknown",
            "{scenario}"
        );
        assert!(!format!("{err:#}").contains("sensitive"));
    }
    requests
}

#[test]
fn empty_thread_changes_only_initial_settings_and_never_sends_a_turn() {
    let legacy = run("cli_empty_ok", None, "observed");
    assert!(!legacy.iter().any(|r| r["method"] == "model/list"));
    let selected = run("cli_empty_ok", Some(("test-model", "ultra")), "observed");
    let pages: Vec<_> = selected
        .iter()
        .filter(|r| r["method"] == "model/list")
        .collect();
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|r| r["params"]["includeHidden"] == false));
    assert_eq!(pages[1]["params"]["cursor"], "next");
    let params = |requests: &[Value]| {
        requests
            .iter()
            .find(|r| r["method"] == "thread/start")
            .unwrap()["params"]
            .clone()
    };
    let mut expected = params(&legacy);
    assert_eq!(expected["sandbox"], "read-only");
    assert_eq!(expected["approvalPolicy"], "untrusted");
    assert_eq!(expected["approvalsReviewer"], "user");
    assert!(
        expected["config"]["projects"]
            .as_object()
            .unwrap()
            .values()
            .all(|p| p["trust_level"] == "untrusted")
    );
    expected["model"] = json!("test-model");
    expected["config"]["model_reasoning_effort"] = json!("ultra");
    assert_eq!(params(&selected), expected);
}

#[test]
fn empty_thread_rejects_unadvertised_or_unverifiable_choices_before_creation() {
    for scenario in [
        "cli_empty_hidden",
        "cli_empty_loop",
        "cli_empty_unsupported",
    ] {
        run(scenario, Some(("test-model", "ultra")), "rejected");
    }
    run("cli_empty_ok", Some(("test-model", "other")), "rejected");
    run("cli_empty_ok", Some(("other-model", "ultra")), "rejected");
}

#[test]
fn empty_thread_unconfirmed_settings_or_response_do_not_replay_creation() {
    for scenario in [
        "cli_empty_fallback",
        "cli_empty_missing",
        "cli_empty_stale",
        "cli_empty_lost",
        "cli_empty_read_invalid_id",
    ] {
        run(scenario, Some(("test-model", "ultra")), "unknown");
    }
}

#[test]
fn empty_thread_does_not_read_a_malformed_selected_creation_id() {
    for scenario in ["cli_empty_blank_id", "cli_empty_noncanonical_id"] {
        let requests = run(scenario, Some(("test-model", "ultra")), "unknown");
        assert_eq!(requests.last().unwrap()["method"], "thread/start");
    }
    // This selected-receipt check makes no change to the legacy contract.
    run("cli_empty_blank_id", None, "observed");
}

#[test]
fn implementation_model_is_resolved_for_each_worker_turn() {
    use crate::application::port::outbound::parallel_agent_worker_port::{
        ImplementationModelSelection, ParallelAgentWorkerPort,
        ParallelAgentWorkerStartAuthorization, ParallelAgentWorkerStreamRequest,
    };
    use crate::domain::akra_work::engine::ModelChoice;
    use std::sync::Mutex;

    struct Settings(Mutex<ImplementationModelSelection>);
    impl ParallelAgentWorkerStartAuthorization for Settings {
        fn validate(&self) -> anyhow::Result<()> {
            Ok(())
        }
        fn implementation_model(&self) -> anyhow::Result<ImplementationModelSelection> {
            Ok(self.0.lock().unwrap().clone())
        }
    }
    let (adapter, script) = scripted_adapter("continuation_implementation");
    let log = script.with_extension("log");
    let cwd = std::env::current_dir().unwrap();
    let settings = Settings(Mutex::new(ImplementationModelSelection::Auto));
    let request = ParallelAgentWorkerStreamRequest {
        engine: Default::default(),
        cwd: cwd.to_str().unwrap(),
        evidence_incoming_root: None,
        prompt: "implement task",
        developer_instructions: "isolated worker",
        service_name: "akra-parallel-worker",
    };
    *settings.0.lock().unwrap() = ImplementationModelSelection::Manual(ModelChoice {
        model: "gpt-5.4".into(),
        effort: "ultra".into(),
    });
    let (tx, _rx) = super::conversation_stream_channel();
    adapter
        .run_authorized_isolated_new_thread_stream(request.clone(), tx, &settings)
        .unwrap();
    let effective_path = std::path::PathBuf::from(format!("{}.effective", log.display()));
    let effective = || {
        serde_json::from_str::<Value>(&std::fs::read_to_string(&effective_path).unwrap()).unwrap()
    };
    assert_eq!(effective(), json!({"model":"gpt-5.4","effort":"ultra"}));
    *settings.0.lock().unwrap() = ImplementationModelSelection::Auto;
    let (tx, _rx) = super::conversation_stream_channel();
    adapter.run_isolated_resumed_thread_stream(
        crate::application::port::outbound::parallel_agent_worker_port::ParallelAgentWorkerResumeRequest {
            cwd: request.cwd,
            thread_id: "started-thread",
            evidence_incoming_root: None,
            prompt: "continue",
            developer_instructions: request.developer_instructions,
            service_name: request.service_name,
        }, tx, &settings).unwrap();
    let turns: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|request| request["method"] == "turn/start")
        .map(|request| request["params"].clone())
        .collect();
    let _ = std::fs::remove_file(script);
    let _ = std::fs::remove_file(log);
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0]["model"], "gpt-5.4");
    assert_eq!(turns[0]["effort"], "ultra");
    assert_eq!(turns[1]["model"], "gpt-default");
    assert_eq!(turns[1]["effort"], "low");
    assert_eq!(effective(), json!({"model":"gpt-default","effort":"low"}));
    let _ = std::fs::remove_file(effective_path);
}

#[test]
fn implementation_model_change_or_catalog_error_defers_before_turn_start() {
    use crate::application::port::outbound::parallel_agent_worker_port::{
        ImplementationModelSelection, ParallelAgentWorkerPort,
        ParallelAgentWorkerStartAuthorization, ParallelAgentWorkerStreamRequest,
        WorkerStartDeferred,
    };
    use crate::domain::akra_work::engine::ModelChoice;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    struct Settings(Mutex<Option<ImplementationModelSelection>>);
    impl ParallelAgentWorkerStartAuthorization for Settings {
        fn validate(&self) -> anyhow::Result<()> {
            Ok(())
        }
        fn implementation_model(&self) -> anyhow::Result<ImplementationModelSelection> {
            self.0
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| WorkerStartDeferred.into())
        }
    }
    for mode in ["off", "changed", "catalog_error"] {
        let scenario = if mode == "catalog_error" {
            "continuation_implementation_catalog_error"
        } else {
            "continuation_implementation_race"
        };
        let (adapter, script) = scripted_adapter(scenario);
        let cwd = std::env::current_dir().unwrap();
        let (tx, _rx) = super::conversation_stream_channel();
        let log = script.with_extension("log");
        let pending = std::path::PathBuf::from(format!("{}.catalog-pending", log.display()));
        let release = std::path::PathBuf::from(format!("{}.catalog-release", log.display()));
        let settings = Settings(Mutex::new(Some(ImplementationModelSelection::Manual(
            ModelChoice {
                model: "gpt-5.4".into(),
                effort: "ultra".into(),
            },
        ))));
        let result = std::thread::scope(|scope| {
            if mode != "catalog_error" {
                scope.spawn(|| {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while !pending.exists() {
                        assert!(
                            Instant::now() < deadline,
                            "catalog request did not reach fake peer"
                        );
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    *settings.0.lock().unwrap() = if mode == "off" {
                        None
                    } else {
                        Some(ImplementationModelSelection::Manual(ModelChoice {
                            model: "gpt-default".into(),
                            effort: "low".into(),
                        }))
                    };
                    // The settings change is complete before the catalog response returns.
                    std::fs::write(&release, "released").unwrap();
                });
            }
            adapter.run_authorized_isolated_new_thread_stream(
                ParallelAgentWorkerStreamRequest {
                    engine: Default::default(),
                    cwd: cwd.to_str().unwrap(),
                    evidence_incoming_root: None,
                    prompt: "implement task",
                    developer_instructions: "isolated worker",
                    service_name: "akra-parallel-worker",
                },
                tx,
                &settings,
            )
        });
        assert!(result.unwrap_err().is::<WorkerStartDeferred>(), "{mode}");
        let requests: Vec<Value> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(
            requests
                .iter()
                .any(|request| request["method"] == "model/list"),
            "{mode}"
        );
        assert!(
            !requests
                .iter()
                .any(|request| request["method"] == "turn/start"),
            "{mode}"
        );
        for file in [script, log, pending, release] {
            let _ = std::fs::remove_file(file);
        }
    }
}
