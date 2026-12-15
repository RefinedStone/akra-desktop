//! A real kernel behind the Gateway with a fake app-server. No model turn runs (#2804, G2).

use super::*;

use crate::composition::native_client_runtime::tests::{
    RecordedTurns, TurnGate, recording_runtime_with_turn_gate_for_test,
};
use crate::composition::repository_kernel::RepositoryKernelRegistry;

/// Every new kernel gets a runtime whose app-server lists `thread-2` and whose turns wait for the gate.
fn kernels_with_fake_app_server(
    gate: TurnGate,
    turns: Arc<Mutex<Vec<RecordedTurns>>>,
) -> Arc<RepositoryKernelRegistry> {
    Arc::new(RepositoryKernelRegistry::with_attach_runtime_for_test(
        move |_workspace, issues, admission| {
            let (mut runtime, recorded) = recording_runtime_with_turn_gate_for_test(gate.clone());
            turns.lock().unwrap().push(recorded);
            runtime.attach_issue_binding_pause(
                issues
                    .binding_pause_service()
                    .expect("the kernel test collection has a binding pause"),
                admission,
            )?;
            Ok(runtime)
        },
    ))
}

async fn attach_transient(client: &mut WebSocketStream<DuplexStream>, workspace: &str) -> String {
    let attached = kernel_request(
        client,
        "attach",
        "akra/kernel/attach",
        json!({"workspace": workspace, "client_name": "akra-cli", "transient": true}),
    )
    .await;
    attached["result"]["kernel"]
        .as_str()
        .unwrap_or_else(|| panic!("{attached}"))
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn fleet_attention_reads_only_running_kernels_without_switching_the_foreground_client() {
    let a = KernelTestFolder::new("fleet-first");
    let b = KernelTestFolder::new("fleet-second");
    for repo in [&a, &b] {
        assert!(
            crate::test_utils::git_command()
                .current_dir(&repo.path)
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
    }
    let turns = Arc::new(Mutex::new(Vec::new()));
    let kernels = kernels_with_fake_app_server(TurnGate::closed(), turns.clone());
    let mut foreground = connect_kernel_client(kernels.clone()).await;
    let method = "akra/kernel/fleet_attention";
    let inactive = kernel_request(
        &mut foreground,
        "inactive",
        method,
        json!({"workspace":b.workspace()}),
    )
    .await;
    assert!(inactive["error"].is_object(), "{inactive}");
    assert!(
        turns.lock().unwrap().is_empty(),
        "passive read created a runtime"
    );
    let kernel_a = attach_transient(&mut foreground, &a.workspace()).await;
    let mut other = connect_kernel_client(kernels.clone()).await;
    let kernel_b = attach_transient(&mut other, &b.workspace()).await;
    assert_ne!(kernel_a, kernel_b);
    let background = kernel_request(
        &mut foreground,
        "background",
        method,
        json!({"workspace":b.workspace()}),
    )
    .await;
    let from_b = kernel_request(
        &mut other,
        "original",
        "akra/kernel/query",
        json!({"query":{"type":"attention"}}),
    )
    .await;
    assert_eq!(background["result"]["kernel"], kernel_b, "{background}");
    assert!(background["result"]["items"].is_array());
    assert_eq!(background["result"]["items"], from_b["result"]["items"]);
    // Detaching the foreground client unloads A, not B. A passive read did not attach a new client.
    kernel_request(&mut foreground, "detach", "akra/kernel/detach", json!({})).await;
    wait_until(|| kernels.unload_idle_kernels(std::time::Instant::now()) == [kernel_a.clone()])
        .await;
    assert_eq!(turns.lock().unwrap().len(), 2);
}

async fn wait_until(condition: impl Fn() -> bool) {
    tokio::time::timeout(TEST_TIMEOUT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the condition should hold in time");
}

/*
 * The client reads only `describe`. It finds the thread prompt command and the operation query by their input
 * fields, follows `next` of a rejection, and polls the operation until its state is an end. It names no command
 * and no reason code. `waiting` runs when the client starts to wait for an event.
 */
async fn describe_only_client(
    client: &mut WebSocketStream<DuplexStream>,
    workspace: &str,
    thread_id: &str,
    mut waiting: impl FnMut(),
) -> Value {
    let spec = kernel_request(client, "describe", "akra/kernel/describe", json!({})).await;
    let spec = &spec["result"];
    let command = spec["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| {
            let properties = &entry["input"]["properties"];
            properties.get("prompt").is_some()
                && properties.get("thread_id").is_some()
                && properties.get("expected_turn_id").is_none()
        })
        .expect("describe names one thread prompt command");
    let query = spec["queries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["input"]["properties"].get("op_id").is_some())
        .expect("describe names the operation query");
    let attached = kernel_request(
        client,
        "describe-attach",
        "akra/kernel/attach",
        json!({"workspace": workspace, "client_name": "spec-only-client", "transient": true}),
    )
    .await;
    assert!(attached["result"]["kernel"].is_string(), "{attached}");

    let input = json!({"type": command["name"], "thread_id": thread_id, "prompt": "a prompt"});
    let mut rejected = 0;
    let op_id = loop {
        let id = format!("prompt-{rejected}");
        let answer = kernel_request(
            client,
            &id,
            "akra/kernel/command",
            json!({"command": input, "idempotency_key": id}),
        )
        .await;
        let answer = &answer["result"];
        let Some(next) = answer["rejection"]["next"].as_array() else {
            break answer["operation"]["op_id"].clone();
        };
        rejected += 1;
        assert!(rejected < 5, "the client keeps being rejected: {answer}");
        let mut resend = false;
        for step in next {
            match step["step"].as_str().unwrap() {
                "wait_for" => {
                    waiting();
                    next_json_matching(client, |value| {
                        value["params"]["event"]["type"] == step["event"]
                    })
                    .await;
                }
                "resend" => resend = true,
                other => panic!("the client cannot follow `{other}`: {answer}"),
            }
        }
        assert!(resend, "{answer}");
    };
    assert!(
        rejected > 0,
        "the kernel was busy, so the client followed `next`"
    );

    tokio::time::timeout(TEST_TIMEOUT, async {
        loop {
            let operation = kernel_request(
                client,
                "operation",
                "akra/kernel/query",
                json!({"query": {"type": query["name"], "op_id": op_id}}),
            )
            .await;
            let state = operation["result"]["state"].as_str().unwrap().to_string();
            if !["accepted", "running"].contains(&state.as_str()) {
                return operation["result"].clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the operation should end")
}

async fn selected_operation_status(
    cli: &mut WebSocketStream<DuplexStream>,
    op_id: &Value,
) -> Value {
    let status = tokio::time::timeout(TEST_TIMEOUT, async {
        loop {
            let answer = kernel_request(
                cli,
                "status",
                "akra/kernel/query",
                json!({
                    "query":{"type":"operation","op_id":op_id}
                }),
            )
            .await;
            let status = &answer["result"];
            if !matches!(status["state"].as_str(), Some("accepted" | "running")) {
                break status.clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("selection failure must be terminal");
    assert_eq!(status["state"], "failed", "{status}");
    status
}

#[tokio::test(flavor = "multi_thread")]
async fn explicit_turn_selection_reaches_the_fake_runtime_once_for_a_gateway_key() {
    use crate::domain::conversation::{ConversationReasoningEffort, ConversationTurnOptions};
    let folder = KernelTestFolder::new("selected-turn");
    let gate = TurnGate::default();
    let turns = Arc::new(Mutex::new(Vec::new()));
    let kernels = kernels_with_fake_app_server(gate.clone(), turns.clone());
    let mut cli = connect_kernel_client(kernels.clone()).await;
    attach_transient(&mut cli, &folder.workspace()).await;
    let method = "akra/kernel/command";
    let request = |model: &str, effort: &str| {
        json!({
            "command":{"type":"submit_prompt","thread_id":"thread-2","prompt":"review",
                       "model":model,"effort":effort},
            "idempotency_key":"selected-prompt"
        })
    };
    // The provider can reject a syntactically valid selection after admission.
    // No generic Ready task must survive that failure or a replay of the key.
    let mut invalid = request("unavailable", "xhigh");
    invalid["idempotency_key"] = json!("unsupported-prompt");
    let failed = kernel_request(&mut cli, "invalid", method, invalid.clone()).await;
    let failed_id = &failed["result"]["operation"]["op_id"];
    assert!(failed_id.is_number(), "{failed}");
    let status = selected_operation_status(&mut cli, failed_id).await;
    let events = status["records"].as_array().unwrap();
    assert_eq!(
        events.last().unwrap()["event"]["detail"],
        crate::domain::conversation::TURN_SELECTION_UNAVAILABLE,
        "{status}"
    );
    assert!(
        !events
            .iter()
            .any(|r| r["event"]["kind"] == "thread_prompt_queued")
    );
    let retry = kernel_request(&mut cli, "invalid-replay", method, invalid).await;
    assert_eq!(retry["result"]["operation"]["op_id"], *failed_id);
    assert_eq!(retry["result"]["operation"]["replayed"], true);
    let tasks = kernel_request(
        &mut cli,
        "tasks",
        "akra/kernel/query",
        json!({"query":{"type":"list_tasks"}}),
    )
    .await;
    assert_eq!(tasks["result"]["tasks"], json!([]), "{tasks}");
    assert!(turns.lock().unwrap()[0].lock().unwrap().is_empty());
    assert!(gate.selections.lock().unwrap().is_empty());

    let params = request("model-B", "xhigh");
    let first = kernel_request(&mut cli, "submit", method, params.clone()).await;
    let operation = &first["result"]["operation"];
    assert_eq!(operation["state"], "accepted", "{first}");
    let replay = kernel_request(&mut cli, "retry", method, params).await;
    assert_eq!(replay["result"]["operation"]["replayed"], true, "{replay}");
    assert_eq!(replay["result"]["operation"]["op_id"], operation["op_id"]);
    for (id, changed) in [
        ("model", request("model-C", "xhigh")),
        ("effort", request("model-B", "max")),
    ] {
        let denied = kernel_request(&mut cli, id, method, changed).await;
        assert_eq!(denied["error"]["code"], -32014, "{denied}");
    }
    let status = selected_operation_status(&mut cli, &operation["op_id"]).await;
    let records = status["records"].as_array().unwrap();
    let ended = records
        .iter()
        .find(|row| row["event"]["kind"] == "turn_ended")
        .expect("the turn ran before settings restoration failed");
    assert_eq!(ended["event"]["turn_id"], "selected-turn-1");
    assert_eq!(ended["event"]["outcome"], "failed");
    let last = &records.last().unwrap()["event"];
    assert_eq!(last["kind"], "command_completed");
    assert_eq!(
        last["detail"],
        crate::domain::conversation::TURN_SELECTION_RESTORE_FAILED
    );
    let retry = kernel_request(
        &mut cli,
        "after-restore-failure",
        method,
        request("model-B", "xhigh"),
    )
    .await;
    assert_eq!(retry["result"]["operation"]["op_id"], operation["op_id"]);
    assert_eq!(retry["result"]["operation"]["replayed"], true);
    let recorded = turns.lock().unwrap()[0].clone();
    wait_until(|| !recorded.lock().unwrap().is_empty()).await;
    assert_eq!(recorded.lock().unwrap().len(), 1);
    assert_eq!(recorded.lock().unwrap()[0].0, "thread-2");
    assert_eq!(
        gate.selections.lock().unwrap().as_slice(),
        [ConversationTurnOptions {
            model: Some("model-B".into()),
            reasoning_effort: Some(ConversationReasoningEffort::XHigh),
        }]
    );
    cli.close(None).await.expect("close");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_prompt_reaches_a_thread_after_the_kernel_lost_its_session_list() {
    let folder = KernelTestFolder::new("unknown-thread");
    let workspace = folder.workspace();
    let gate = TurnGate::closed();
    let turns = Arc::new(Mutex::new(Vec::new()));
    let kernels = kernels_with_fake_app_server(gate.clone(), turns.clone());
    let idle = super::super::register_idle_notification(&kernels);

    // 1. The CLI loads the session list and leaves. Its kernel goes down and forgets the list.
    let mut cli = connect_kernel_client(kernels.clone()).await;
    let first_kernel = attach_transient(&mut cli, &workspace).await;
    let loaded = kernel_request(
        &mut cli,
        "load",
        "akra/kernel/command",
        json!({"command": {"type": "load_sessions"}}),
    )
    .await;
    assert!(loaded["result"].get("rejection").is_none(), "{loaded}");
    let unloaded = idle.0.notified();
    tokio::pin!(unloaded);
    unloaded.as_mut().enable();
    cli.close(None).await.expect("close");
    tokio::time::timeout(TEST_TIMEOUT, unloaded)
        .await
        .expect("the transient close wakes the idle reaper");
    wait_until(|| kernels.unload_idle_kernels(std::time::Instant::now()) == [first_kernel.clone()])
        .await;

    // 2. The CLI sends a prompt to a new kernel. The kernel asks the app-server about the thread and accepts it.
    let mut cli = connect_kernel_client(kernels.clone()).await;
    attach_transient(&mut cli, &workspace).await;
    let submitted = kernel_request(
        &mut cli,
        "submit",
        "akra/kernel/command",
        json!({
            "command": {"type": "submit_prompt", "thread_id": "thread-2", "prompt": "fix the test"},
            "idempotency_key": "cli-submit",
        }),
    )
    .await;
    assert!(
        submitted["result"].get("rejection").is_none(),
        "{submitted}"
    );
    assert_eq!(
        submitted["result"]["operation"]["state"],
        json!("accepted"),
        "{submitted}"
    );
    cli.close(None).await.expect("close");
    let second_turns = turns.lock().unwrap()[1].clone();
    wait_until(|| second_turns.lock().unwrap().len() == 1).await;
    assert_eq!(second_turns.lock().unwrap()[0].0, "thread-2");
    assert!(
        kernels
            .unload_idle_kernels(std::time::Instant::now())
            .is_empty(),
        "the turn of the CLI prompt keeps the kernel up"
    );

    // 3. G2: a client that reads only `describe` prompts the busy kernel, follows `next`, and sees the end.
    let mut client = connect_kernel_client(kernels.clone()).await;
    let operation = describe_only_client(&mut client, &workspace, "thread-2", || gate.open()).await;
    assert_eq!(operation["state"], json!("failed"), "{operation}");
    assert_eq!(second_turns.lock().unwrap().len(), 2);
}
