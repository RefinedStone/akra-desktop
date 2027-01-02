use std::process::Command;

#[test]
fn describe_prints_json_without_creating_configuration() {
    let home =
        std::env::temp_dir().join(format!("akra-kernel-cli-describe-{}", std::process::id()));
    assert!(!home.exists());
    let output = Command::new(env!("CARGO_BIN_EXE_akra"))
        .args(["describe", "--json"])
        .env("AKRA_HOME", &home)
        .output()
        .expect("run CLI");
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), 1);
    let spec: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(spec["commands"].is_array());
    assert!(!home.exists(), "describe must not initialize configuration");
}

#[test]
fn web_describe_reports_the_local_contract_without_starting_gateway() {
    let home = std::env::temp_dir().join(format!("akra-web-cli-describe-{}", std::process::id()));
    assert!(!home.exists());
    let output = Command::new(env!("CARGO_BIN_EXE_akra"))
        .args(["web", "describe", "--json"])
        .env("AKRA_HOME", &home)
        .output()
        .expect("run web CLI");
    assert!(output.status.success(), "{output:?}");
    let contract: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(contract["transport"], "local_owner");
    assert!(
        contract["commands"]
            .as_array()
            .unwrap()
            .iter()
            .any(|command| {
                command["command"] == "request-approval" && command["humanConfirmation"] == true
            })
    );
    assert!(!home.exists());
}

#[test]
fn delegation_cli_uses_the_embedded_command_schemas() {
    let home =
        std::env::temp_dir().join(format!("akra-kernel-cli-callback-{}", std::process::id()));
    assert!(!home.exists());
    for (command, missing) in [
        ("checkpoint_delegation", "token"),
        ("report_delegation_result", "token"),
        ("retry_delegation", "id"),
    ] {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_akra"));
        cli.args(["kernel", "delegation", command, "--json"]);
        match command {
            "checkpoint_delegation" => cli.args(["--id", "job-1", "--message", "working"]),
            "report_delegation_result" => cli.args(["--id", "job-1", "--result", "finished"]),
            _ => cli.args(["--idempotency-key", "same-retry"]),
        };
        let output = cli.env("AKRA_HOME", &home).output().expect("run CLI");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let error: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let message = error["error"]["message"].as_str().unwrap();
        assert!(message.contains(missing), "{error}");
        assert!(!message.contains("unknown kernel"), "{error}");
    }
    assert!(
        !home.exists(),
        "schema checks must not initialize configuration"
    );
}

#[test]
fn invalid_kernel_input_is_json_before_startup_configuration() {
    let home = std::env::temp_dir().join(format!("akra-kernel-cli-invalid-{}", std::process::id()));
    assert!(!home.exists());
    let output = Command::new(env!("CARGO_BIN_EXE_akra"))
        .args(["kernel", "missing-scope", "missing-command", "--json"])
        .env("AKRA_HOME", &home)
        .output()
        .expect("run CLI");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), 1);
    let error: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(error["error"]["message"].is_string());
    assert!(
        !home.exists(),
        "invalid input must not initialize configuration"
    );
}

#[cfg(windows)]
#[test]
fn gateway_start_closes_captured_cli_streams_while_the_daemon_is_still_running() {
    use std::time::Duration;
    let root = std::env::temp_dir().join(format!(
        "akra-gateway-pipes-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let command = |exe: &str, home: &str| {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&root)
            .env("AKRA_HOME", root.join(home))
            .env("CODEX_HOME", root.join("codex"))
            .env("AKRA_DOTS_CLOUD", "0")
            .env("AKRA_CHATGPT_SHIM", "0")
            .env_remove("AKRA_GATEWAY_ENDPOINT")
            .env("AKRA_GATEWAY_BIN", env!("CARGO_BIN_EXE_akra-gateway"));
        cmd
    };
    // Never start or stop anything unless this build has per-profile endpoint isolation.
    let endpoint = |home: &str| {
        let out = command(env!("CARGO_BIN_EXE_akra-gateway"), home)
            .arg("--print-endpoint")
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let expected = endpoint("fixture");
    assert_ne!(expected, endpoint("other"));
    let gateway = |action: &str| {
        let mut cmd = command(env!("CARGO_BIN_EXE_akra"), "fixture");
        cmd.args(["gateway", action, "--json"]);
        cmd
    };
    // The daemon must leave the folder of the client that started it, such as a worktree.
    let start_folder = root.join("worktree");
    std::fs::create_dir(&start_folder).unwrap();
    let mut child = gateway("start")
        .current_dir(&start_folder)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let status = child.wait().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    // A leaked handle still blocks wait_with_output after the CLI process has exited.
    let reader = std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let before_stop = rx.recv_timeout(Duration::from_secs(5));
    let left_start_folder = std::fs::remove_dir(&start_folder);
    let stop = || {
        let mut stopped = serde_json::Value::Null;
        for _ in 0..50 {
            let result = gateway("stop").output().unwrap();
            stopped = serde_json::from_slice(&result.stdout).unwrap();
            if stopped["error"]["code"] != "gateway_busy" {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        stopped
    };
    let stopped = stop();
    assert_eq!(stopped["already_stopped"], false, "{stopped}");
    left_start_folder.expect("the daemon must not hold the start folder");
    reader.join().unwrap();
    assert!(status.success());
    let captured = before_stop
        .expect("Gateway must not retain CLI pipes")
        .unwrap();
    let started: serde_json::Value = serde_json::from_slice(&captured.stdout).unwrap();
    assert_eq!(started["endpoint"], expected);

    // A Gateway that is stopping still owns the lock. The start waits for it and then launches again.
    let owner = std::fs::File::open(root.join("fixture/run/gateway.lock")).unwrap();
    owner.lock().unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        drop(owner);
    });
    let restarted = gateway("start").output().unwrap();
    release.join().unwrap();
    assert!(restarted.status.success(), "{restarted:?}");

    // Desktop asks through the Gateway binary, which answers one word. A connected client keeps the Gateway.
    let ask = || {
        let mut cmd = command(env!("CARGO_BIN_EXE_akra-gateway"), "fixture");
        let answer = cmd.arg("--stop").output().unwrap();
        assert!(answer.status.success(), "{answer:?}");
        String::from_utf8(answer.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    };
    let client = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&expected)
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ask(), "busy");
    drop(client);
    let mut answer = ask();
    for _ in 0..50 {
        if answer != "busy" {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        answer = ask();
    }
    assert_eq!(answer, "stopped");
    assert_eq!(stop()["already_stopped"], true);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cli_gateway_activation_is_local_and_separates_reads_storage_and_execution() {
    let root = std::env::temp_dir().join(format!(
        "akra-x2-{}-{:x}",
        std::process::id(),
        rand::random::<u32>()
    ));
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let profile = root.join("home");
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let missing = root.join("no-such-launcher");
    let cli = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_akra"));
        cmd.current_dir(&root)
            .env("AKRA_HOME", &profile)
            .env("CODEX_HOME", root.join("codex"))
            .env_remove("AKRA_GATEWAY_ENDPOINT")
            .env("AKRA_GATEWAY_BIN", &missing)
            .args(args);
        if args[0] == "kernel" {
            cmd.arg("--workspace").arg(&workspace);
        }
        cmd
    };
    let json = |output: std::process::Output| -> serde_json::Value {
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
    };
    let mut remote = cli(&["gateway", "start", "--json"]);
    remote.env("AKRA_GATEWAY_ENDPOINT", "wss://remote.invalid");
    assert_eq!(
        json(remote.output().unwrap())["error"]["code"],
        "non_local_target"
    );
    for args in [
        &["kernel", "query", "planning", "--json"][..],
        &["kernel", "thread", "create_thread", "--json"],
    ] {
        let mut remote = cli(args);
        remote.env("AKRA_GATEWAY_ENDPOINT", "wss://remote.invalid");
        let denied = json(remote.output().unwrap());
        assert!(
            denied["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("local profile")),
            "{denied}"
        );
    }
    for args in [
        &["dots", "throws", "--json"][..],
        &["extensions", "list", "--json"],
        &[
            "extensions",
            "call",
            "akra.example",
            "echo",
            "--input",
            r#"{"text":"fixture"}"#,
            "--json",
        ],
        &[
            "extensions",
            "call",
            "akra.example",
            "missing",
            "--input",
            "{}",
            "--json",
        ],
        &[
            "extensions",
            "call",
            "akra.example",
            "count",
            "--version",
            "999",
            "--input",
            "{}",
            "--json",
        ],
    ] {
        let response = json(cli(args).output().unwrap());
        assert!(
            response["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("start akra-gateway")
                    && !message.contains("no-such-launcher")),
            "{args:?}: {response}"
        );
    }
    let already = json(cli(&["gateway", "stop", "--json"]).output().unwrap());
    assert_eq!(already["already_stopped"], true);
    assert!(!profile.join("run/gateway.lock").exists());
    let read = json(
        cli(&["kernel", "query", "planning", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(read["type"], "planning", "{read}");
    let sessions = json(
        cli(&["kernel", "session", "load_sessions", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        sessions["rejection"]["reason"], "kernel_unreachable",
        "{sessions}"
    );
    let stored = json(
        cli(&[
            "kernel",
            "planning",
            "create_task",
            "--task",
            r#"{"title":"fixture"}"#,
            "--json",
        ])
        .output()
        .unwrap(),
    );
    assert_eq!(stored["result"]["type"], "task_created", "{stored}");
    for args in [
        &["kernel", "thread", "create_thread", "--json"][..],
        &["kernel", "thread", "stop_all", "--json"],
        &[
            "extensions",
            "call",
            "akra.example",
            "count",
            "--input",
            r#"{"steps":2,"delay_ms":0}"#,
            "--json",
        ],
    ] {
        let output = cli(args).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let response = json(output);
        assert!(
            response["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("no-such-launcher")),
            "{response}"
        );
    }
    // The Windows pipe name belongs to the user, and this test must not throw through the Gateway of a developer.
    #[cfg(unix)]
    {
        let thrown = json(
            cli(&["dots", "throw", "fixture", "--id", "w-1"])
                .output()
                .unwrap(),
        );
        assert_eq!(
            [&thrown["id"], &thrown["delivery"]],
            ["w-1", "not_sent"],
            "{thrown}"
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

/*
 * plan 18 K4-9a: the `reset` entrance does not run the reset. It sends `reset_planning` to the repository kernel.
 * No Gateway runs under this home, so the command-only kernel runs it under the repository lock and records it.
 * The user sees the same text as before. No app-server starts and no model turn runs.
 *
 * Unix only: the Gateway socket is under `AKRA_HOME`, so the temporary home has no Gateway. The Windows pipe name
 * belongs to the user, and this test must not reach the Gateway of a developer.
 */
#[cfg(unix)]
#[test]
fn the_reset_entrance_sends_a_kernel_command_and_shows_the_cause_of_a_failure() {
    let root = std::env::temp_dir().join(format!("akra-kernel-cli-reset-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("test folder");
    // The temporary folder is behind a link on macOS (`/var` -> `/private/var`). The planning store opens its
    // database without following links, so the test uses the real path.
    let root = root.canonicalize().expect("real path of the test folder");
    let home = root.join("home");
    // The folder has no planning workspace. The reset fails, and that failure is the thing to observe.
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace folder");
    let akra = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_akra"))
            .args(arguments)
            .env("AKRA_HOME", &home)
            .output()
            .expect("run CLI")
    };
    let workspace_text = workspace.to_str().expect("utf-8 path");

    let reset = akra(&["reset", "queue", workspace_text]);
    let rendered = String::from_utf8(reset.stdout).unwrap();
    assert_eq!(reset.status.code(), Some(1), "{rendered}");
    assert!(rendered.contains("command: reset"), "{rendered}");
    assert!(rendered.contains("target: queue"), "{rendered}");
    assert!(
        rendered.contains("issue: planning workspace is unavailable; initialize planning first"),
        "{rendered}"
    );

    let history = akra(&[
        "kernel",
        "history",
        "--after",
        "0",
        "--workspace",
        workspace_text,
        "--json",
    ]);
    assert!(history.status.success(), "{history:?}");
    let history: serde_json::Value = serde_json::from_slice(&history.stdout).unwrap();
    let records = history["records"].as_array().expect("records");
    assert_eq!(records.len(), 2, "{history}");
    let received = &records[0]["event"];
    assert_eq!(received["kind"], "command_received");
    assert_eq!(received["command"], "reset_planning");
    assert_eq!(received["caller"], "akra-cli");
    let completed = &records[1]["event"];
    assert_eq!(completed["kind"], "command_completed");
    assert_eq!(completed["op_id"], received["op_id"]);
    assert_eq!(completed["result"], "failed");
    assert_eq!(
        completed["detail"],
        "planning workspace is unavailable; initialize planning first"
    );

    // An unconfirmed destructive reset is refused at the entrance. Nothing reaches the kernel.
    let refused = akra(&["reset", "all", workspace_text]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        String::from_utf8(refused.stdout)
            .unwrap()
            .contains("Rerun with --confirm")
    );
    let after = akra(&[
        "kernel",
        "history",
        "--after",
        "0",
        "--workspace",
        workspace_text,
        "--json",
    ]);
    let after: serde_json::Value = serde_json::from_slice(&after.stdout).unwrap();
    assert_eq!(after["records"].as_array().expect("records").len(), 2);

    let _ = std::fs::remove_dir_all(&root);
}

/*
 * plan 18 K4-9d: a stored task command runs without a Gateway and without a kernel. The command-only kernel runs it
 * under the repository lock, answers with the result, and records it. The planning query reads the store.
 * Unix only, for the same reason as the reset test above.
 */
#[cfg(unix)]
#[test]
fn a_stored_task_command_runs_without_a_gateway_and_a_stale_revision_is_rejected() {
    let root = std::env::temp_dir().join(format!("akra-kernel-cli-task-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("test folder");
    let root = root.canonicalize().expect("real path of the test folder");
    let home = root.join("home");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace folder");
    let workspace_text = workspace.to_str().expect("utf-8 path").to_string();
    let akra = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_akra"))
            .args(arguments)
            .args(["--workspace", &workspace_text, "--json"])
            .env("AKRA_HOME", &home)
            .output()
            .expect("run CLI");
        let answer: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("one JSON line");
        (output.status.code(), answer)
    };

    let (code, created) = akra(&[
        "kernel",
        "planning",
        "create_task",
        "--task",
        r#"{"title":"Write the test"}"#,
    ]);
    assert_eq!(code, Some(0), "{created}");
    assert_eq!(created["result"]["type"], "task_created");
    let task_id = created["result"]["task_id"].as_str().expect("task id");
    let revision = created["result"]["planning_revision"]
        .as_i64()
        .expect("revision");

    // The planning query needs no kernel. It answers the revision that the next change must send.
    let (code, planning) = akra(&["kernel", "query", "planning"]);
    assert_eq!(code, Some(0), "{planning}");
    assert_eq!(planning["revision"], revision);
    assert_eq!(planning["active_tasks"][0]["task_id"], task_id);

    // A stale revision: exit 2, nothing changed, and the next steps are data.
    let stale = (revision - 1).to_string();
    let (code, rejected) = akra(&[
        "kernel",
        "planning",
        "update_task",
        "--task-id",
        task_id,
        "--task",
        r#"{"title":"Changed"}"#,
        "--expected-planning-revision",
        &stale,
    ]);
    assert_eq!(code, Some(2), "{rejected}");
    assert_eq!(rejected["rejection"]["reason"], "planning_revision_stale");
    assert_eq!(rejected["rejection"]["next"][0]["step"], "query");
    assert_eq!(rejected["rejection"]["next"][0]["name"], "planning");

    // A delete needs the confirmation and the current revision.
    let current = revision.to_string();
    let (code, unconfirmed) = akra(&[
        "kernel",
        "planning",
        "delete_task",
        "--task-id",
        task_id,
        "--expected-planning-revision",
        &current,
    ]);
    assert_eq!(code, Some(1), "{unconfirmed}");
    assert_eq!(unconfirmed["error"]["code"], -32010);
    let (code, deleted) = akra(&[
        "kernel",
        "planning",
        "delete_task",
        "--task-id",
        task_id,
        "--expected-planning-revision",
        &current,
        "--confirm",
        "true",
    ]);
    assert_eq!(code, Some(0), "{deleted}");
    assert_eq!(deleted["result"]["type"], "task_deleted");
    let (_, planning) = akra(&["kernel", "query", "planning"]);
    assert!(
        planning["active_tasks"]
            .as_array()
            .is_none_or(|tasks| tasks.is_empty()),
        "{planning}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn output_contract_has_one_machine_shape_and_an_explicit_human_rendering() {
    let home = std::env::temp_dir().join(format!("akra-cli-format-{}", std::process::id()));
    assert!(!home.exists());
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_akra"))
            .args(args)
            .env("AKRA_HOME", &home)
            .env("AKRA_TRACE", "info")
            .env("AKRA_TRACE_FILE", home.join("diagnostics.jsonl"))
            .output()
            .unwrap()
    };

    let help = run(&[]);
    assert!(help.status.success() && help.stderr.is_empty());
    assert_eq!(help.stdout, run(&["--help"]).stdout);
    let usage = String::from_utf8(help.stdout).unwrap();
    assert!(usage.contains("Usage: akra"));
    assert!(!usage.contains("akra tui"));

    let describe = run(&["describe"]);
    assert!(describe.status.success() && describe.stderr.is_empty());
    assert_eq!(describe.stdout, run(&["describe", "--json"]).stdout);
    let spec: serde_json::Value = serde_json::from_slice(&describe.stdout).unwrap();
    let output = &spec["cli_output"];
    assert_eq!(output["default"], "json");
    assert_eq!(output["retry"]["create_thread_unknown"], false);
    let keyed = &output["retry"]["keyed"];
    assert!(
        keyed["receipt_unknown"]
            .as_str()
            .unwrap()
            .contains("same idempotency key")
    );
    assert!(
        keyed["confirmed_rejection"]
            .as_str()
            .unwrap()
            .contains("new idempotency key")
    );
    let busy = spec["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "busy")
        .unwrap();
    assert_eq!(
        keyed["submit_prompt_busy"]["wait_for"],
        busy["next"][0]["event"]
    );
    assert_eq!(busy["next"][1]["step"], "resend");
    assert_eq!(keyed["submit_prompt_busy"]["resend"], "new_key");
    let codes = &output["exit_codes"];
    assert!(codes["0"].as_str().unwrap().contains("successful query"));
    assert!(
        codes["1"]
            .as_str()
            .unwrap()
            .contains("reset all or kernel delete_task")
    );
    assert!(
        codes["2"]
            .as_str()
            .unwrap()
            .contains("issue-form install needs_confirmation")
    );
    assert_eq!(codes["3"], "issue-form install conflict.");
    assert!(
        spec["commands"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["input"].is_object()
                && entry["output"].is_object()
                && entry["idempotency"].is_string())
    );

    // The old text consumer can opt in without having to parse the report envelope.
    let config = run(&["config", "path"]);
    assert!(config.status.success() && config.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&config.stdout).unwrap();
    assert_eq!(report["exit_code"], 0);
    assert_eq!(report["ok"], true);
    let human = run(&["--human", "config", "path"]);
    assert!(human.status.success() && human.stderr.is_empty());
    assert_eq!(human.stdout, report["text"].as_str().unwrap().as_bytes());

    let failure = run(&["kernel", "missing", "unknown"]);
    assert_eq!(failure.status.code(), Some(1));
    assert!(failure.stderr.is_empty());
    assert_eq!(
        failure.stdout,
        run(&["kernel", "missing", "unknown", "--json"]).stdout
    );
    let error: serde_json::Value = serde_json::from_slice(&failure.stdout).unwrap();
    let human = run(&["kernel", "missing", "unknown", "--human"]);
    assert_eq!(human.status, failure.status);
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.starts_with("error: "));
    assert!(text.contains(error["error"]["message"].as_str().unwrap()));

    let early = run(&["--human", "config", "path", "--config"]);
    assert_eq!(early.status.code(), Some(1));
    assert!(early.stdout.is_empty());
    assert!(String::from_utf8_lossy(&early.stderr).contains("requires key=value"));

    for args in [
        &["--json", "config", "path", "--human"][..],
        &[
            "mcp", "add", "example", "--config", "bad", "--", "echo", "--human",
        ],
        &["describe", "--json", "--json"],
        &["--config"],
        &["web", "watch"],
    ] {
        let invalid = run(args);
        assert_eq!(invalid.status.code(), Some(1));
        assert!(serde_json::from_slice::<serde_json::Value>(&invalid.stdout).unwrap()["error"]["message"].is_string());
    }
    assert!(
        !home.exists(),
        "no startup or tracing for read-only commands"
    );
}

#[cfg(unix)]
#[test]
fn tty_stdout_has_the_same_machine_result_as_a_pipe() {
    use std::fs::File;
    use std::io::{BufRead, BufReader, IsTerminal};
    use std::os::fd::FromRawFd;
    use std::ptr::null_mut;

    let mut master = -1;
    let mut slave = -1;
    // SAFETY: Valid descriptor destinations; default terminal settings.
    let rc = unsafe { libc::openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut()) };
    assert_eq!(rc, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: On success openpty transfers two distinct descriptors.
    let (master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    assert!(slave.is_terminal());

    // TTY stdin alone may not prompt if stderr is a pipe. A missing plan or
    // workspace would fail differently if validation ever ran before this check.
    let root = std::env::temp_dir().join(format!("akra-cli-tty-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    for arguments in [
        &["evidence", "cleanup", "apply", "missing", "plan.json"][..],
        &[
            "vault", "delete", "missing", "github", "server", "repo", "issue",
        ],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_akra"))
            .args(arguments)
            .current_dir(&root)
            .env("AKRA_HOME", root.join("home"))
            .stdin(slave.try_clone().unwrap())
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("interactive confirmation")
        );
    }
    std::fs::remove_dir_all(root).unwrap();

    let invoke = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_akra"));
        command.args(["kernel", "missing", "unknown"]);
        command
    };
    let pipe = invoke().output().unwrap();
    let tty = invoke().stdout(slave).output().unwrap();
    assert!(tty.stderr.is_empty() && pipe.stderr.is_empty());
    assert_eq!(tty.status.code(), Some(1));
    let mut line = String::new();
    BufReader::new(master).read_line(&mut line).unwrap();
    assert_eq!(
        line.trim_end(),
        String::from_utf8(pipe.stdout).unwrap().trim_end()
    );
    assert!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap()["error"]["message"].is_string()
    );
}
