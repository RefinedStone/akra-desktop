//! A real kernel behind the Gateway with a fake app-server. No model turn runs (#2804, G2).

use super::*;

use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::composition::repository_kernel::RepositoryKernelRegistry;
use crate::kernel::native_client_runtime::tests::{
    RecordedTurns, TurnGate, recording_runtime_with_turn_gate_for_test,
};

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
    let nothing = json!({"kernel": null, "items": []});
    assert_eq!(
        inactive["result"], nothing,
        "a repository without an identity has nothing that waits"
    );
    let outside_git = KernelTestFolder::new("fleet-outside-git");
    for folder in [a.path.join("deleted-worktree"), outside_git.path.clone()] {
        let answer = kernel_request(
            &mut foreground,
            "none",
            method,
            json!({"workspace": folder}),
        )
        .await;
        assert_eq!(answer["result"], nothing, "{}: {answer}", folder.display());
    }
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
    let stopped = kernel_request(
        &mut other,
        "stopped",
        method,
        json!({"workspace":a.workspace()}),
    )
    .await;
    assert_eq!(
        stopped["result"],
        json!({"kernel": kernel_a, "items": []}),
        "the stores of a stopped kernel are its complete list"
    );
    let runtime = SqlitePlanningAuthorityAdapter::prepare_private_runtime_directory(&a.workspace())
        .unwrap()
        .runtime_dir;
    // A valid plan and a stored failure: the answer holds the failure without its kernel.
    crate::composition::production::build_planning_services_for_workspace(&a.workspace())
        .runtime
        .load_runtime_projection_or_invalid(&a.workspace());
    let planning =
        rusqlite::Connection::open(std::path::Path::new(&runtime).join("planning-authority.db"))
            .unwrap();
    planning
        .execute_batch(
            "INSERT INTO kernel_events (sequence, recorded_at, kind, thread_id, payload_json) VALUES
             (1000, 'now', 'turn_ended', 't', '{\"kind\":\"turn_ended\",\"thread_id\":\"t\",\"turn_id\":\"u\",\"outcome\":\"failed\"}')",
        )
        .unwrap();
    let failed = kernel_request(
        &mut other,
        "stopped-with-failure",
        method,
        json!({"workspace":a.workspace()}),
    )
    .await;
    assert_eq!(
        failed["result"]["items"][0]["subject"]["id"], "t",
        "{failed}"
    );
    // Only a running kernel can word an invalid plan, so the stopped kernel is unknown and not empty.
    let result_output = "relative_path='.akra/planning/result-output.md'";
    let valid: String = planning
        .query_row(
            &format!("SELECT content FROM active_documents WHERE {result_output}"),
            [],
            |row| row.get(0),
        )
        .unwrap();
    let write = format!("UPDATE active_documents SET content=?1 WHERE {result_output}");
    planning.execute(&write, [""]).unwrap();
    let invalid = kernel_request(
        &mut other,
        "stopped-with-invalid-plan",
        method,
        json!({"workspace":a.workspace()}),
    )
    .await;
    assert_eq!(invalid["error"]["code"], -32012, "{invalid}");
    planning.execute(&write, [valid]).unwrap();
    // The answer cannot tell that no offer waits when the offers cannot be read.
    let offers = std::path::Path::new(&runtime).join("pr-creation-offers.sqlite3");
    std::fs::write(&offers, "not a store").unwrap();
    let unreadable = kernel_request(
        &mut other,
        "stopped-with-unreadable-offers",
        method,
        json!({"workspace":a.workspace()}),
    )
    .await;
    assert_eq!(unreadable["error"]["code"], -32012, "{unreadable}");
    std::fs::remove_file(offers).unwrap();
    let readable = kernel_request(
        &mut other,
        "stopped-with-readable-stores",
        method,
        json!({"workspace":a.workspace()}),
    )
    .await;
    assert_eq!(readable["result"]["items"], failed["result"]["items"]);
    // An open decision needs the kernel's judgement too.
    rusqlite::Connection::open(std::path::Path::new(&runtime).join("issue-automation.db"))
        .unwrap()
        .execute_batch(&format!(
            "PRAGMA foreign_keys=OFF; INSERT INTO issue_decision_requests
             VALUES ('d','w','github','s','r','i','b','{}','open','{{}}',1)",
            "0".repeat(64)
        ))
        .unwrap();
    let unknown = kernel_request(
        &mut other,
        "stopped-with-decision",
        method,
        json!({"workspace":a.workspace()}),
    )
    .await;
    assert_eq!(unknown["error"]["code"], -32012, "{unknown}");
    // A folder outside Git can have a kernel too.
    let folder = json!({"workspace": outside_git.workspace()});
    let kernel = attach_transient(&mut foreground, &outside_git.workspace()).await;
    let running = kernel_request(&mut other, "folder-running", method, folder.clone()).await;
    assert_eq!(running["result"]["kernel"], kernel, "{running}");
    kernel_request(
        &mut foreground,
        "folder-detach",
        "akra/kernel/detach",
        json!({}),
    )
    .await;
    wait_until(|| kernels.unload_idle_kernels(std::time::Instant::now()) == [kernel.clone()]).await;
    let stopped = kernel_request(&mut other, "folder-stopped", method, folder).await;
    assert_eq!(stopped["result"], json!({"kernel": kernel, "items": []}));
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
    // ListTasks reads the production SQLite authority directly. Initialize it
    // before the selected command so an unavailable store cannot masquerade as an empty queue.
    SqlitePlanningAuthorityAdapter::prepare_private_runtime_directory(&folder.workspace()).unwrap();
    crate::composition::production::build_planning_services_for_workspace(&folder.workspace())
        .runtime
        .load_runtime_projection_or_invalid(&folder.workspace());
    let gate = TurnGate::with_durable_planning();
    let turns = Arc::new(Mutex::new(Vec::new()));
    let kernels = kernels_with_fake_app_server(gate.clone(), turns.clone());
    let mut cli = connect_kernel_client(kernels.clone()).await;
    attach_transient(&mut cli, &folder.workspace()).await;
    let method = "akra/kernel/command";
    let before = kernel_request(
        &mut cli,
        "before-tasks",
        "akra/kernel/query",
        json!({"query":{"type":"list_tasks"}}),
    )
    .await;
    assert_eq!(before["result"]["tasks"], json!([]), "{before}");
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

#[tokio::test(flavor = "multi_thread")]
async fn control_inspections_never_open_upstream_or_attach_and_only_allow_scoped_handoffs() {
    use crate::application::port::inbound::issue_handoff_port::{
        IssueHandoffPort, IssueHandoffRequest,
    };
    use crate::domain::issue_work::IssueSharedCopy;

    use std::sync::atomic::{AtomicUsize, Ordering};

    // The control side now reads the real configured push URL. Isolate its
    // profile and environment without mutating the parent process.
    const CHILD: &str = "AKRA_TEST_CONTROL_INSPECTION_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let root = KernelTestFolder::new("inspection-profile");
        let test = format!(
            "{}::control_inspections_never_open_upstream_or_attach_and_only_allow_scoped_handoffs",
            module_path!().split_once("::").unwrap().1
        );
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", &test, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env("AKRA_HOME", root.path.join("isolated"))
            .env_remove("AKRA_GITHUB_PUSH_REMOTE");
        let result = crate::subprocess::command_output_with_timeout(
            &mut command,
            "Gateway control fixture",
            Duration::from_secs(60),
        )
        .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(
            String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
        return;
    }

    struct Handoff(String, Arc<AtomicUsize>);
    impl IssueHandoffPort for Handoff {
        fn handoff_copy(&self, request: IssueHandoffRequest) -> anyhow::Result<IssueSharedCopy> {
            self.1.fetch_add(1, Ordering::Relaxed);
            assert_eq!(request.workspace_dir.as_ref(), Some(&self.0));
            assert_eq!(request.locator.owner, "sample");
            assert_eq!(request.locator.repository, "widgets");
            assert_eq!(request.locator.number, 42);
            assert!(request.approved.is_none());
            Ok(IssueSharedCopy {
                title: "shared".into(),
                body: "masked".into(),
            })
        }
    }

    let folder = KernelTestFolder::new("control-inspection");
    for args in [
        &["init", "-q"][..],
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/upstream/widgets.git",
        ],
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://github.com/sample/widgets.git",
        ],
    ] {
        assert!(
            crate::test_utils::git_command()
                .current_dir(&folder.path)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let workspace = folder.workspace();
    let runtimes = Arc::new(Mutex::new(Vec::new()));
    let kernels = kernels_with_fake_app_server(TurnGate::closed(), runtimes.clone());
    let registry = kernels.clone();
    let upstream = EchoUpstream::new(false);
    let hosts = GatewayHosts::new(upstream.clone(), vec![]);
    let services = super::super::session::GatewayServices {
        issue_handoff: Some(Arc::new(Handoff(workspace.clone(), calls.clone()))),
        ..Default::default()
    };
    let (client, server) = tokio::io::duplex(DUPLEX_BUFFER_BYTES);
    tokio::spawn(async move {
        let _ = run_session(server, hosts, registry, services, None).await;
    });
    let (mut control, _) =
        tokio_tungstenite::client_async("ws://localhost/host/akra-control", client)
            .await
            .unwrap();
    for name in [
        "akra/kernel/command",
        "akra/kernel/attach",
        "akra/kernel/query",
        "akra/issue/open",
        "akra/issue/publish",
    ] {
        let denied = kernel_request(&mut control, "no", name, json!({})).await;
        assert_eq!(denied["error"]["code"], -32601, "{denied}");
    }
    let copy = "akra/issue/handoffCopy";
    let mut issue = json!({"owner":"sample","repository":"widgets","number":42});
    let unscoped = kernel_request(&mut control, "bare", copy, issue.clone()).await;
    assert_eq!(unscoped["error"]["code"], -32602);
    issue["cwd"] = json!(workspace);
    let uninitialized = kernel_request(&mut control, "unknown", copy, issue.clone()).await;
    assert_eq!(uninitialized["error"]["code"], -32602);
    assert!(!folder.path.join(".git/akra-repository-id").exists());
    let fleet = "akra/kernel/fleet_attention";
    let query = json!({"workspace":workspace});
    let missing = kernel_request(&mut control, "missing", fleet, query.clone()).await;
    assert_eq!(missing["result"]["kernel"], Value::Null, "{missing}");
    assert!(runtimes.lock().unwrap().is_empty());
    let mut owner = connect_kernel_client(kernels.clone()).await;
    let key = attach_transient(&mut owner, &workspace).await;
    let marker = folder.path.join(".git/akra-repository-id");
    let before = std::fs::read(&marker).unwrap();
    for (field, value) in [("owner", "upstream"), ("repository", "other")] {
        let mut wrong = issue.clone();
        wrong[field] = json!(value);
        let refused = kernel_request(&mut control, "wrong", copy, wrong).await;
        assert_eq!(refused["error"]["code"], -32602, "{refused}");
    }
    assert_eq!(std::fs::read(&marker).unwrap(), before);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let scoped = kernel_request(&mut control, "copy", copy, issue).await;
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        scoped["result"]["sharedCopy"],
        json!({"title":"shared","body":"masked"})
    );
    let available = kernel_request(&mut control, "ready", fleet, query).await;
    assert_eq!(available["result"]["kernel"], key, "{available}");
    assert!(available["result"]["items"].is_array());
    kernel_request(&mut owner, "detach", "akra/kernel/detach", json!({})).await;
    wait_until(|| kernels.unload_idle_kernels(std::time::Instant::now()) == [key.clone()]).await;
    assert_eq!(runtimes.lock().unwrap().len(), 1);
    assert_eq!(*upstream.attempts.lock().unwrap(), 0);
}
