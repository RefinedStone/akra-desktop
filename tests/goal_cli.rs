//! Launch the installed-style CLI against an isolated, owner-local fake Gateway. No provider.
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn local_goal_cli_checks_host_version_and_scopes_goal_reads() {
    // One endpoint per case: Windows may still be completing the last pipe's close.
    for (version, action) in [
        (0, "plan"),
        (1, "plan"),
        (1, "decisions"),
        (0, "status"),
        (1, "status"),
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
        let mut command = Command::new(env!("CARGO_BIN_EXE_akra"));
        command
            .env("AKRA_HOME", &home)
            .env_remove("AKRA_GATEWAY_ENDPOINT")
            .env("AKRA_GATEWAY_BIN", home.join("no-external-gateway"))
            .args(["kernel", "goal"])
            .stdin(Stdio::null());
        let request = json!({"action":"plan","threadId":"r","requestId":"g","goal":"Synthetic"});
        if plan {
            let path = home.join("plan.json");
            std::fs::write(&path, request.to_string()).unwrap();
            command.arg("control").arg(path);
        } else {
            command.args([action, "g"]);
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
            socket
                .send(Message::text(
                    json!({"id":rpc["id"], "result":{"backendId":"chatgpt-poc","version":version}})
                        .to_string(),
                ))
                .await
                .unwrap();
            if version == 1 {
                let rpc = recv(socket.next().await.unwrap().unwrap());
                if plan {
                    assert_eq!(rpc["method"], "goal/plan");
                    assert_eq!(rpc["params"], request);
                } else {
                    assert_eq!(rpc["method"], "goal/control");
                    assert_eq!(rpc["params"], json!({"action":"list"}));
                }
                let result = json!({"goals":[{"id":"other","goal":"unrelated"},
                    {"id":"g","threadId":"r","revision":9,"decisionQuestion":"Where?",
                    "phase":"uncertain","tasks":[{"title":"private step"},{"title":"second"}],"index":1,
                    "hasActive":false,"processUnconfirmed":true,"pendingEvidence":false,
                    "capacity":{"token":"hidden"},"events":[{"message":"detail"}],
                    "recovery":{"state":"deliveryUnknown","nextAction":"review","extra":"omitted"},
                    "decisions":[{"taskId":"T1","choice":"dev","reason":"requested"}]}]});
                socket
                    .send(Message::text(
                        json!({"id":rpc["id"],"result":result}).to_string(),
                    ))
                    .await
                    .unwrap();
            }
            let output = cli.await.unwrap();
            let result: Value = serde_json::from_slice(&output.stdout).unwrap();
            if version == 1 && plan {
                assert!(output.status.success(), "{output:?}");
                assert_eq!(result["goals"][1]["id"], "g");
                assert_eq!(result["goals"][1]["threadId"], "r");
            } else if version == 1 && action == "status" {
                assert!(output.status.success(), "{output:?}");
                assert_eq!(result, json!({
                    "id":"g", "threadId":"r", "revision":9, "phase":"uncertain",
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
fn untrusted_goal_input_fails_before_launch() {
    use std::io::Write;
    let home = std::env::temp_dir().join(format!("ag-bad-{:x}", rand::random::<u64>()));
    for (action, error) in [
        ("answer", "interactive terminal"),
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
        let request = json!({"action":action,"requestKey":"not-human-input-1","id":"g","revision":7,"confirmed":true,"answer":"sensitive"});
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
