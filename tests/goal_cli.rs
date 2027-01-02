//! Launch the installed-style CLI against an isolated, owner-local fake Gateway. No provider.
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const RAW_ERROR_MARKER: &str = "fixture-private-error-message";
const RAW_DATA_MARKER: &str = "fixture-private-error-data";

fn goal_cli(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_akra"));
    command
        .env("AKRA_HOME", home)
        .env_remove("AKRA_GATEWAY_ENDPOINT")
        .env("AKRA_GATEWAY_BIN", home.join("no-external-gateway"))
        .args(["kernel", "goal"])
        .stdin(Stdio::null());
    command
}

fn rpc_error(id: &Value, code: i64) -> Message {
    Message::text(
        json!({"id":id, "error":{"code":code, "message":RAW_ERROR_MARKER,
            "data":{"detail":RAW_DATA_MARKER}}})
        .to_string(),
    )
}

#[tokio::test]
async fn local_goal_cli_checks_host_version_and_scopes_goal_reads() {
    // One endpoint per case: Windows may still be completing the last pipe's close.
    for (version, action, goal_id, rejection) in [
        (0, "plan", "g", None),
        (1, "plan", "g", None),
        (1, "decisions", "g", None),
        (0, "status", "g", None),
        (1, "status", "g", None),
        (1, "status", "--json", None),
        (1, "status", "--human", None),
        (1, "status", "g", Some(("goal/capabilities", -32601))),
        (1, "status", "g", Some(("goal/control", -32603))),
    ] {
        let plan = action == "plan";
        let home = std::env::temp_dir().join(format!("ag-{:x}", rand::random::<u64>()));
        std::fs::create_dir(&home).unwrap();
        std::fs::create_dir(home.join("run")).unwrap();
        let address = tokio::process::Command::new(env!("CARGO_BIN_EXE_akra-gateway"))
            .env("AKRA_HOME", &home)
            .env_remove("AKRA_GATEWAY_ENDPOINT")
            .arg("--print-endpoint")
            .output()
            .await
            .unwrap();
        assert!(address.status.success(), "{address:?}");
        let name = String::from_utf8(address.stdout).unwrap();
        #[cfg(unix)]
        let listener = tokio::net::UnixListener::bind(name.trim()).unwrap();
        #[cfg(windows)]
        let listener = tokio::net::windows::named_pipe::ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(name.trim())
            .unwrap();
        let mut command = goal_cli(&home);
        let request = json!({"action":"plan","threadId":"r","requestId":"g","goal":"Synthetic"});
        if plan {
            let path = home.join("plan.json");
            std::fs::write(&path, request.to_string()).unwrap();
            command.arg("control").arg(path);
        } else if goal_id.starts_with("--") {
            command
                .arg(action)
                .arg(format!("--id={goal_id}"))
                .arg(goal_id); // An independent output option, not part of the selector.
        } else {
            command.args([action, goal_id]);
        }
        let cli = tokio::task::spawn_blocking(move || command.output().unwrap());
        tokio::time::timeout(Duration::from_secs(12), async {
            #[cfg(unix)]
            let conn = {
                if plan {
                    drop(listener.accept().await.unwrap());
                } // Startup liveness probe.
                listener.accept().await.unwrap().0
            };
            #[cfg(windows)]
            let conn = {
                listener.connect().await.unwrap();
                if plan {
                    let second = tokio::net::windows::named_pipe::ServerOptions::new()
                        .reject_remote_clients(true)
                        .create(name.trim())
                        .unwrap();
                    drop(listener); // Startup liveness probe.
                    second.connect().await.unwrap();
                    second
                } else {
                    listener
                }
            };
            let mut socket = tokio_tungstenite::accept_async(conn).await.unwrap();
            let recv =
                |msg: Message| -> Value { serde_json::from_str(msg.to_text().unwrap()).unwrap() };
            let rpc = recv(socket.next().await.unwrap().unwrap());
            assert_eq!(rpc["method"], "goal/capabilities");
            let capabilities_rejected = rejection.is_some_and(|(method, _)| method == "goal/capabilities");
            let capabilities = if let Some((_, code)) = rejection.filter(|_| capabilities_rejected) {
                rpc_error(&rpc["id"], code)
            } else {
                Message::text(
                    json!({"id":rpc["id"], "result":{"backendId":"chatgpt-poc","version":version}})
                        .to_string(),
                )
            };
            socket.send(capabilities).await.unwrap();
            if !capabilities_rejected && version == 1 {
                let rpc = recv(socket.next().await.unwrap().unwrap());
                if plan {
                    assert_eq!(rpc["method"], "goal/plan");
                    assert_eq!(rpc["params"], request);
                } else {
                    assert_eq!(rpc["method"], "goal/control");
                    assert_eq!(rpc["params"], json!({"action":"list"}));
                }
                let result = json!({"goals":[{"id":"other","goal":"unrelated"},
                    {"id":goal_id,"threadId":"r","revision":9,"decisionQuestion":"Where?",
                    "phase":"uncertain","tasks":[{"title":"private step"},{"title":"second"}],"index":1,
                    "hasActive":false,"processUnconfirmed":true,"pendingEvidence":false,
                    "capacity":{"token":"hidden"},"events":[{"message":"detail"}],
                    "recovery":{"state":"deliveryUnknown","nextAction":"review","extra":"omitted"},
                    "decisions":[{"taskId":"T1","choice":"dev","reason":"requested"}]}]});
                let reply = if let Some((method, code)) = rejection {
                    assert_eq!(rpc["method"], method);
                    rpc_error(&rpc["id"], code)
                } else {
                    Message::text(json!({"id":rpc["id"],"result":result}).to_string())
                };
                socket.send(reply).await.unwrap();
            }
            let output = cli.await.unwrap();
            if goal_id == "--human" {
                assert!(output.status.success(), "{output:?}");
                let human = String::from_utf8(output.stdout).unwrap();
                assert!(human.lines().any(|line| line == "id: \"--human\""), "{human}");
                assert!(human.lines().any(|line| line == "revision: 9"), "{human}");
                assert!(!human.contains("private step"));
                return;
            }
            let result: Value = serde_json::from_slice(&output.stdout).unwrap();
            if let Some((method, code)) = rejection {
                assert_eq!(output.status.code(), Some(1));
                let message = match method {
                    "goal/capabilities" => "goal status requires a compatible Gateway",
                    "goal/control" => "Gateway refused goal status; check `akra web status`",
                    _ => unreachable!(),
                };
                assert_eq!(result, json!({"error":{"code":code,
                    "message":format!("kernel error {code}: {message}")}}));
                assert!(!String::from_utf8_lossy(&output.stderr).contains(RAW_ERROR_MARKER));
                assert!(!String::from_utf8_lossy(&output.stderr).contains(RAW_DATA_MARKER));
                assert!(!matches!(socket.next().await, Some(Ok(Message::Text(_)))));
            } else if version == 1 && plan {
                assert!(output.status.success(), "{output:?}");
                assert_eq!(result["goals"][1]["id"], "g");
                assert_eq!(result["goals"][1]["threadId"], "r");
            } else if version == 1 && action == "status" {
                assert!(output.status.success(), "{output:?}");
                assert_eq!(result, json!({
                    "id":goal_id, "threadId":"r", "revision":9, "phase":"uncertain",
                    "completed":1,"total":2,"hasActive":false,"processUnconfirmed":true,
                    "pendingEvidence":false, "recovery":{"state":"deliveryUnknown","nextAction":"review"}
                }));
            } else if version == 1 {
                assert!(output.status.success(), "{output:?}");
                assert_eq!(result["id"], "g");
                assert_eq!(result["threadId"], "r");
                assert_eq!(result["decisions"][0]["choice"], "dev");
                assert!(!result.to_string().contains("unrelated"));
            } else {
                assert_eq!(output.status.code(), Some(1));
                assert!(
                    result["error"]["message"]
                        .as_str()
                        .unwrap()
                        .contains("version")
                );
                assert!(!matches!(socket.next().await, Some(Ok(Message::Text(_)))));
            }
        })
        .await
        .expect("goal handshake should finish promptly");
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn goal_status_without_gateway_never_starts_one_or_creates_a_profile() {
    for format in [None, Some("--json"), Some("--human")] {
        let home = std::env::temp_dir().join(format!("ag-off-{:x}", rand::random::<u64>()));
        let output = goal_cli(&home)
            .args(["status", "g"])
            .args(format)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let message = if format == Some("--human") {
            let human = String::from_utf8(output.stdout).unwrap();
            assert!(human.starts_with("error: {"), "{human}");
            human
        } else {
            let result: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(result.as_object().unwrap().len(), 1, "{result}");
            result["error"]["message"].as_str().unwrap().to_owned()
        };
        // The nonexistent launcher path would produce a spawn error if used.
        assert!(message.contains("goal Gateway unavailable"), "{message}");
        assert!(output.stderr.is_empty(), "{:?}", output.stderr);
        assert!(!home.exists(), "status unexpectedly created a profile");
    }
}

#[test]
fn untrusted_goal_input_fails_before_launch() {
    use std::io::Write;
    let home = std::env::temp_dir().join(format!("ag-bad-{:x}", rand::random::<u64>()));
    for (action, error) in [
        ("answer", "interactive terminal"),
        ("confirm", "interactive terminal"),
        ("advise", "unsupported goal control"),
    ] {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_akra"))
            .env("AKRA_HOME", &home)
            .args(["kernel", "goal", "control", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut request = json!({"action":action,"requestKey":"not-human-input-1","id":"g","revision":7,"confirmed":true});
        if action == "confirm" {
            request["unavailableConfirmed"] = json!(true);
        } else {
            request["answer"] = json!("sensitive");
        }
        cli.stdin
            .take()
            .unwrap()
            .write_all(request.to_string().as_bytes())
            .unwrap();
        let output = cli.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            result["error"]["message"].as_str().unwrap().contains(error),
            "{result}"
        );
        assert!(!result.to_string().contains("sensitive"));
    }
    assert!(!home.exists());
}
