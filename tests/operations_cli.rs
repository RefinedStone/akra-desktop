//! An isolated command-only profile. The user Gateway, model and network are not involved.
#[path = "operations_cli/git_journal.rs"]
mod git_journal;

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use akra_verification_native::git_command;
use serde_json::Value;

#[path = "operations_cli/preview.rs"]
mod preview;

struct Operations(PathBuf);

impl Drop for Operations {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("clean fixture");
    }
}

impl Operations {
    fn new() -> Self {
        let parent = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let parent = parent.canonicalize().unwrap();
        let dir = parent.join(format!("ops-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let fixture = Self(dir);
        fs::create_dir(fixture.0.join("r")).unwrap();
        fixture.git(&["init", "-q", "--initial-branch", "fixture"]);
        fixture
    }

    fn git(&self, args: &[&str]) {
        let output = git_command::command(args)
            .env("GIT_MASTER", "1")
            .current_dir(self.0.join("r"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    fn invoke(&self, args: &[&str], exit: i32) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_akra"))
            .current_dir(self.0.join("r"))
            .env("AKRA_HOME", self.0.join("p"))
            .env_remove("AKRA_GITHUB_PUSH_REMOTE")
            .arg("kernel")
            .args(args)
            .args(["--workspace", "."])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(exit), "{args:?} {output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

#[test]
fn task_retry_is_one_effect_and_history_and_operation_recover_the_same_receipt() {
    let op = Operations::new();
    let input = [
        "planning",
        "create_task",
        "--task",
        r#"{"title":"fixture-only-title"}"#,
        "--idempotency-key",
        "fixture-id",
    ];
    let created = op.invoke(&input, 0);
    let replay = op.invoke(&input, 0);
    let id = created["operation"]["op_id"].as_i64().unwrap();
    assert_eq!(replay["operation"]["op_id"], id);
    assert_eq!(replay["operation"]["replayed"], true);
    let mut conflicting = input;
    conflicting[3] = r#"{"title":"different-title"}"#;
    let refusal = op.invoke(&conflicting, 1);
    assert_eq!(refusal["error"]["code"], -32014);
    let plan = op.invoke(&["query", "planning"], 0);
    let active = plan["active_tasks"].as_array().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["task_id"], created["result"]["task_id"]);
    let history = op.invoke(&["history", "--after", "0"], 0);
    let receipt = history["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"]["kind"] == "command_received")
        .unwrap();
    assert_eq!(receipt["event"]["op_id"], id);
    assert!(!receipt.to_string().contains("fixture-only-title"));
    let status = op.invoke(&["operation", &id.to_string()], 0);
    assert_eq!(status["op_id"], id);
    assert!(status["records"].as_array().unwrap().contains(receipt));
}

#[test]
fn local_data_is_not_a_successful_live_fleet_or_remote_read() {
    let op = Operations::new();
    op.invoke(
        &[
            "planning",
            "create_task",
            "--task",
            r#"{"title":"fixture-only-title"}"#,
            "--idempotency-key",
            "fixture-id",
        ],
        0,
    );
    for name in ["issue_automation", "issues", "delegations", "list_tasks"] {
        let first = op.invoke(&["query", name], 0);
        assert_eq!(first["type"], name);
        let later = op.invoke(&["query", name], 0);
        assert_eq!(later["type"], first["type"]);
    }
    let missing = op.invoke(&["query", "parallel"], 1);
    assert!(
        missing["error"]["message"]
            .as_str()
            .unwrap()
            .contains("kernel_unreachable")
    );
    let query = ["query", "pr_review_result", "--number", "42"];
    assert!(op.invoke(&query, 1)["error"].is_object());
    // The PR projection reads only the local review journal, scoped by the push remote.
    op.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/fixture-example/isolated-test.git",
    ]);
    for _ in 0..2 {
        let read = op.invoke(&query, 0);
        assert_eq!(read["number"], 42);
        assert_eq!(read.get("review"), Some(&Value::Null));
    }
}

#[test]
fn inspect_refuses_overrides_and_unavailability_never_returns_an_empty_snapshot() {
    let op = Operations::new();
    let result = Command::new(env!("CARGO_BIN_EXE_akra"))
        .current_dir(op.0.join("r"))
        .env("AKRA_HOME", op.0.join("p"))
        .env_remove("AKRA_GITHUB_PUSH_REMOTE")
        .arg("describe")
        .output()
        .unwrap();
    assert!(result.status.success());
    let spec: Value = serde_json::from_slice(&result.stdout).unwrap();
    let catalog = spec["cli_output"]["inspections"].as_array().unwrap();
    for (name, method) in [
        ("fleet", "akra/kernel/fleet_attention"),
        ("issue-handoff", "akra/issue/handoffCopy"),
    ] {
        assert!(catalog.iter().any(|item| {
            item["method"] == method
                && item["command"]
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("akra kernel inspect {name} "))
        }));
    }
    assert!(catalog.iter().any(|item| {
        item.get("method").is_none()
            && item["command"]
                .as_str()
                .unwrap()
                .starts_with("akra kernel inspect issue-preview ")
    }));
    let active = op.invoke(&["inspect", "fleet"], 1);
    assert!(
        active["error"]["message"]
            .as_str()
            .unwrap()
            .contains("fleet unavailable")
    );
    assert_eq!(active["error"]["kind"], "gateway_unavailable");
    assert!(active["error"].get("code").is_none());
    let issue = [
        "inspect",
        "issue-handoff",
        "--repository",
        "fixture-example/isolated-test",
        "--number",
        "42",
    ];
    let missing = op.invoke(&issue, 1);
    assert!(
        missing["error"]["message"]
            .as_str()
            .unwrap()
            .contains("GitHub push remote")
    );
    for input in [
        &["inspect", "fleet", "--wait"][..],
        &["inspect", "issue-preview", "--repository", "a/b"],
        &[
            "inspect",
            "issue-preview",
            "--repository",
            "a/b",
            "--stdin",
            "--number",
            "1",
        ],
        &[
            "inspect",
            "issue-preview",
            "--repository",
            "a/b",
            "--stdin",
            "--publish",
            "secret",
        ],
        &["inspect", "fleet", "--number", "42"],
        &["inspect", "fleet", "--workspace", "."],
        &[
            "inspect",
            "issue-handoff",
            "--repository",
            "a/b",
            "--number",
            "0",
        ],
        &["inspect", "issue-handoff", "--number", "42"],
        &[
            "inspect",
            "issue-handoff",
            "--repository",
            "a/b",
            "--repository",
            "a/c",
            "--number",
            "42",
        ],
        &[
            "inspect",
            "issue-handoff",
            "--repository",
            "a/b",
            "--number",
            "2147483648",
        ],
        &[
            "inspect",
            "issue-handoff",
            "--number",
            "1",
            "--repository",
            "a/b",
            "--owner",
            "secret",
        ],
        &[
            "inspect",
            "issue-handoff",
            "--number",
            "1",
            "--repository",
            "a/b",
            "--approved",
            "secret",
        ],
        &[
            "inspect",
            "issue-handoff",
            "--repository",
            "a/b",
            "--number",
            "1",
            "--number",
            "2",
        ],
    ] {
        let refused = op.invoke(input, 1);
        let message = refused["error"]["message"].as_str().unwrap();
        assert!(!message.contains("secret"));
        assert!(message.contains("Usage:") || message.contains("positive issue number"));
    }
    assert!(!op.0.join("p").exists());
}

#[cfg(unix)]
fn listen(home: &std::path::Path) -> impl std::future::Future<Output = tokio::net::UnixStream> {
    use std::os::unix::fs::DirBuilderExt;
    let mut dirs = fs::DirBuilder::new();
    dirs.recursive(true)
        .mode(0o700)
        .create(home.join("run"))
        .unwrap();
    let endpoint = home.join("run/gateway.sock");
    let listener = tokio::net::UnixListener::bind(&endpoint).unwrap();
    async move {
        let stream = listener.accept().await.unwrap().0;
        fs::remove_file(endpoint).unwrap();
        stream
    }
}

#[cfg(windows)]
fn listen(
    home: &std::path::Path,
) -> impl std::future::Future<Output = tokio::net::windows::named_pipe::NamedPipeServer> {
    use sha2::{Digest, Sha256};
    use std::os::windows::ffi::OsStrExt;
    // The actual profile-specific pipe; neither change nor probe the user's endpoint.
    let mut hash = Sha256::new();
    hash.update(b"akra-provider-authority-profile-v1\0");
    // Resolve the same profile ID whether this is a first or an existing read.
    let identity = home
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap()
        .join(home.file_name().unwrap());
    for word in identity.as_os_str().encode_wide() {
        hash.update(word.to_le_bytes());
    }
    let sid = akra_native::private_fs::windows_current_user_sid_string().unwrap();
    let endpoint = format!(r"\\.\pipe\akra-gateway-{sid}-{:x}", hash.finalize());
    let listener = tokio::net::windows::named_pipe::ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(endpoint)
        .unwrap();
    async move {
        listener.connect().await.unwrap();
        listener
    }
}

impl Operations {
    async fn inspect(&self, args: &[&str], reply: Value, code: i32) -> (Value, Value) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::{
            accept_hdr_async,
            tungstenite::{
                Message,
                handshake::server::{Request, Response},
            },
        };
        let profile = self.0.join("p");
        let connection = listen(&profile);
        let server = async move {
            #[allow(clippy::result_large_err)]
            let control = |request: &Request, response: Response| {
                assert_eq!(request.uri().path(), "/host/akra-control");
                Ok(response)
            };
            let mut client = accept_hdr_async(connection.await, control).await.unwrap();
            let frame = client.next().await.unwrap().unwrap();
            let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            let mut message = serde_json::json!({"id":request["id"],"jsonrpc":"2.0"});
            message
                .as_object_mut()
                .unwrap()
                .extend(reply.as_object().unwrap().clone());
            client
                .send(Message::text(message.to_string()))
                .await
                .unwrap();
            // No attach/detach, retry, or extra request on the same connection.
            while let Some(Ok(frame)) = client.next().await {
                assert!(!frame.is_text());
            }
            request
        };
        let mut cli = tokio::process::Command::new(env!("CARGO_BIN_EXE_akra"));
        cli.current_dir(self.0.join("r"))
            .kill_on_drop(true)
            .env("AKRA_HOME", &profile)
            .env_remove("AKRA_GITHUB_PUSH_REMOTE")
            .args(["kernel", "inspect"])
            .args(args)
            .args(["--workspace", ".", "--json"]);
        let (request, output) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            tokio::join!(server, async move {
                let output = cli.output().await.unwrap();
                assert_eq!(output.status.code(), Some(code), "{args:?} {output:?}");
                output
            })
        })
        .await
        .expect("inspection should finish on the one local control connection");
        assert!(output.stderr.is_empty());
        (request, serde_json::from_slice(&output.stdout).unwrap())
    }
}

#[tokio::test]
async fn passive_inspections_are_single_scoped_reads_with_no_raw_payload_or_diagnostic() {
    use serde_json::json;
    let op = tokio::task::spawn_blocking(Operations::new).await.unwrap();
    let reply = json!({"result":{"kernel":"repo","raw":"secret","items":[{
        "id":"task:t:rev","cause":"task_proposed","subject":{"kind":"task","id":"t"},
        "summary":"secret title","revision":"rev","next":[{"step":"query","name":"planning"}],"debug":"secret"
    },{
        "id":"issue_decision:d:2","cause":"issue_decision_pending",
        "summary":"secret question","revision":"2","next":[{"step":"ask_user"}],
        "subject":{"kind":"issue_decision","id":"d","issue":{
          "provider":"github","server_id":"github.com","repository_id":"R_1","issue_id":"I_42",
          "project_scope":{"workspace_dir":"/secret/home/repo"}
        }}
    }]}});
    let (fleet, snapshot) = op.inspect(&["fleet"], reply, 0).await;
    assert_eq!(fleet["method"], "akra/kernel/fleet_attention");
    let path = PathBuf::from(fleet["params"]["workspace"].as_str().unwrap());
    assert!(path.is_absolute());
    assert_eq!(
        path.canonicalize().unwrap(),
        op.0.join("r").canonicalize().unwrap()
    );
    assert_eq!(fleet["params"], json!({"workspace":path}));
    assert_eq!(snapshot["kernel"], "repo");
    assert_eq!(snapshot["items"][0]["cause"], "task_proposed");
    assert_eq!(snapshot["items"][0]["summary"], "[redacted]");
    assert_eq!(
        snapshot["items"][0]["subject"],
        json!({"kind":"task","id":"t"})
    );
    assert_eq!(snapshot["items"][0]["revision"], "rev");
    assert_eq!(
        snapshot["items"][0]["next"],
        json!([{"step":"query","name":"planning"}])
    );
    let issue = &snapshot["items"][1]["subject"]["issue"];
    assert_eq!(issue["project_scope"]["workspace_dir"], "[redacted]");
    assert_eq!(issue["issue_id"], "I_42");
    assert!(!snapshot.to_string().contains("secret"));
    let (_, empty) = op
        .inspect(
            &["fleet"],
            json!({"result":{"kernel":"repo","items":[]}}),
            0,
        )
        .await;
    assert_eq!(empty["items"], json!([]));
    for unavailable in [
        json!({"result":{"kernel":"", "items":[]}}),
        json!({"result":{"kernel":"repo","items":[{"incomplete":"secret"}]}}),
        json!({"error":{"code":-32012,"message":"secret"}}),
    ] {
        let expected = unavailable["error"]["code"].clone();
        let (_, failure) = op.inspect(&["fleet"], unavailable, 1).await;
        assert_eq!(failure["error"]["code"], expected);
        assert_eq!(
            failure["error"]["kind"],
            if expected.is_number() { "rpc" } else { "local" }
        );
        assert!(failure["error"]["message"].is_string());
        assert!(!failure.to_string().contains("secret"));
    }
    for malformed in [
        json!({"error":{"message":"secret"}}),
        json!({"error":{"code":"-32012","message":"secret"}}),
        json!({"result":{"kernel":"repo","items":[]},"error":{"code":-32012,"message":"secret"}}),
    ] {
        let (_, failure) = op.inspect(&["fleet"], malformed, 1).await;
        assert_eq!(failure["error"]["kind"], "gateway_unavailable");
        assert!(failure["error"].get("code").is_none());
        assert!(!failure.to_string().contains("secret"));
    }
    let (op, args) = tokio::task::spawn_blocking(move || prepare_scoped_handoff(op))
        .await
        .unwrap();
    let copy = json!({"title":"safe","body":"[[akra-mask:1]]"});
    let reply = json!({"result":{"sharedCopy":{"title":"safe","body":"[[akra-mask:1]]","raw":"secret"},"vault":"secret"}});
    for _ in 0..2 {
        let (handoff, result) = op.inspect(&args, reply.clone(), 0).await;
        assert_eq!(handoff["method"], "akra/issue/handoffCopy");
        assert_eq!(
            handoff["params"],
            json!({"cwd":path,"owner":"fixture-example","repository":"selected-test","number":42})
        );
        assert_eq!(result, json!({"sharedCopy":copy}));
    }
    for invalid in [
        json!({"result":{"original":{"body":"secret"}}}),
        json!({"error":{"code":-32000,"message":"secret"}}),
    ] {
        let expected = invalid["error"]["code"].clone();
        let (_, error) = op.inspect(&args, invalid, 1).await;
        assert_eq!(error["error"]["code"], expected);
        assert_eq!(
            error["error"]["kind"],
            if expected.is_number() { "rpc" } else { "local" }
        );
        assert!(error["error"]["message"].is_string());
        assert!(!error.to_string().contains("secret"));
    }
}

// Git, profile setup and the synchronous CLI probes must not block the IPC runtime.
fn prepare_scoped_handoff(op: Operations) -> (Operations, [&'static str; 5]) {
    op.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/fixture-example/isolated-test.git",
    ]);
    op.git(&[
        "remote",
        "add",
        "chosen",
        "https://github.com/fixture-example/selected-test.git",
    ]);
    fs::create_dir_all(op.0.join("r/.akra")).unwrap();
    fs::write(
        op.0.join("r/.akra/config.toml"),
        "[github]\npush_remote = \"chosen\"\n",
    )
    .unwrap();
    let mismatch = op.invoke(
        &[
            "inspect",
            "issue-handoff",
            "--repository",
            "fixture-example/isolated-test",
            "--number",
            "42",
        ],
        1,
    );
    assert_eq!(mismatch["error"]["kind"], "local");
    assert!(
        mismatch["error"]["message"]
            .as_str()
            .unwrap()
            .contains("does not match")
    );
    let args = [
        "issue-handoff",
        "--repository",
        "Fixture-example/selected-test",
        "--number",
        "42",
    ];
    let unknown = op.invoke(
        &[
            "inspect",
            "issue-handoff",
            "--repository",
            "fixture-example/selected-test",
            "--number",
            "42",
        ],
        1,
    );
    assert_eq!(
        unknown["error"]["kind"], "workspace_unavailable",
        "{unknown}"
    );
    assert!(!op.0.join("r/.git/akra-repository-id").exists());
    // Give only this temporary profile a normal private config before
    // planning creates its runtime. The project must still override origin.
    let configured = Command::new(env!("CARGO_BIN_EXE_akra"))
        .current_dir(op.0.join("r"))
        .env("AKRA_HOME", op.0.join("p"))
        .env_remove("AKRA_GITHUB_PUSH_REMOTE")
        .args(["config", "set", "github.push_remote", "origin"])
        .output()
        .unwrap();
    assert!(configured.status.success(), "{configured:?}");
    // An explicit environment override must not silently query a different
    // repository with the same issue number, even before initialization.
    let overridden = Command::new(env!("CARGO_BIN_EXE_akra"))
        .current_dir(op.0.join("r"))
        .env("AKRA_HOME", op.0.join("p"))
        .env("AKRA_GITHUB_PUSH_REMOTE", "origin")
        .args(["kernel", "inspect"])
        .args(args)
        .args(["--workspace", "."])
        .output()
        .unwrap();
    assert_eq!(overridden.status.code(), Some(1));
    let denial: Value = serde_json::from_slice(&overridden.stdout).unwrap();
    assert!(
        denial["error"]["message"]
            .as_str()
            .unwrap()
            .contains("does not match"),
        "{denial}"
    );
    // Never infer an empty journal for a project with no repository identity.
    op.invoke(
        &[
            "planning",
            "create_task",
            "--task",
            r#"{"title":"fixture"}"#,
            "--idempotency-key",
            "init",
        ],
        0,
    );
    (op, args)
}

#[path = "operations_cli/project.rs"]
mod project;
