//! 임시 프로필의 로컬 연결과 가짜 프로젝트만 쓴다.
use std::time::Duration;

use akra_domain::domain::project_context::{Project, rules::may_lend};
use akra_ports::application::port::inbound::project_context_port::{FindRequest, FindResponse};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};

use super::{Operations, listen};

async fn search(op: &Operations, folder: &str, ambiguous: bool) -> Value {
    let profile = op.0.join("p");
    let cwd = op.0.join(folder);
    std::fs::create_dir_all(&cwd).unwrap();
    let connection = listen(&profile);
    let server = async {
        #[allow(clippy::result_large_err)]
        let control = |request: &Request, response: Response| {
            assert_eq!(request.uri().path(), "/host/akra-control");
            Ok(response)
        };
        let mut socket = accept_hdr_async(connection.await, control).await.unwrap();
        let mut fixture: Value =
            serde_json::from_str(include_str!("../fixtures/project_context_contract_v1.json"))
                .unwrap();
        let list = &mut fixture["methods"]["list"]["result"];
        let project = &mut list["projects"][0]["project"];
        project["locked"] = json!(true);
        project["places"][0]["workspace"] = json!(op.0.join("r"));
        project["places"][1]["path"] = json!(op.0.join("notes"));
        let locked: Project = serde_json::from_value(project.clone()).unwrap();
        if ambiguous {
            let mut other = list["projects"][0].clone();
            other["project"]["id"] = json!("p-other");
            list["projects"].as_array_mut().unwrap().push(other);
        }
        let frame = socket.next().await.unwrap().unwrap();
        let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(request["method"], "akra/project/list");
        assert_eq!(request["params"], json!({}));
        let reply = json!({"jsonrpc":"2.0","id":request["id"],"result":list});
        socket.send(Message::text(reply.to_string())).await.unwrap();

        let frame = socket.next().await.unwrap().unwrap();
        let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(request["method"], "akra/project/find");
        let params: FindRequest = serde_json::from_value(request["params"].clone()).unwrap();
        assert_eq!(params.query, "샘플 저장");
        assert!(params.granted_projects.is_empty());
        let allowed = may_lend(
            std::slice::from_ref(&locked),
            params.current_project.as_deref(),
            &params.granted_projects,
        );
        let result = if allowed.contains(&locked.id) {
            fixture["methods"]["find"]["result"].clone()
        } else {
            json!(FindResponse {
                has_locked: allowed.has_locked,
                ..Default::default()
            })
        };
        let reply = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
        socket.send(Message::text(reply.to_string())).await.unwrap();
    };
    let mut cli = tokio::process::Command::new(env!("CARGO_BIN_EXE_akra"));
    cli.current_dir(cwd)
        .kill_on_drop(true)
        .env("AKRA_HOME", &profile)
        .env_remove("AKRA_GITHUB_PUSH_REMOTE")
        .args(["project", "find", "--query", "샘플 저장", "--json"]);
    let ((), output) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(server, async {
            let output = cli.output().await.unwrap();
            assert!(output.status.success(), "{output:?}");
            output
        })
    })
    .await
    .unwrap();
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[tokio::test]
async fn locked_text_is_only_returned_from_an_unambiguous_project_folder() {
    let op = tokio::task::spawn_blocking(Operations::new).await.unwrap();
    for folder in ["r", "notes"] {
        let shown = search(&op, folder, false).await;
        assert_eq!(shown["excerpts"][0]["text"], "샘플은 로컬에 둔다.");
    }
    for (folder, ambiguous) in [("r-copy", false), ("notes/other", false), ("r", true)] {
        let hidden = search(&op, folder, ambiguous).await;
        assert_eq!(
            hidden,
            json!(FindResponse {
                has_locked: true,
                ..Default::default()
            })
        );
    }
}

#[tokio::test]
async fn only_registered_worktree_roots_share_the_primary_checkout() {
    let op = tokio::task::spawn_blocking(|| {
        let op = Operations::new();
        op.git(&[
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "user.name=fixture",
            "commit",
            "--allow-empty",
            "-qm",
            "seed",
        ]);
        op.git(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            "../linked tree",
            "HEAD",
        ]);
        std::fs::create_dir(op.0.join("copy")).unwrap();
        std::fs::copy(op.0.join("linked tree/.git"), op.0.join("copy/.git")).unwrap();
        op
    })
    .await
    .unwrap();
    let shown = search(&op, "linked tree", false).await;
    assert_eq!(shown["excerpts"][0]["text"], "샘플은 로컬에 둔다.");
    for (folder, ambiguous) in [
        ("copy", false),
        ("linked tree/child", false),
        ("linked tree", true),
    ] {
        let hidden = search(&op, folder, ambiguous).await;
        assert_eq!(
            hidden,
            json!(FindResponse {
                has_locked: true,
                ..Default::default()
            })
        );
    }
}

#[test]
fn project_and_grants_cannot_be_set_from_flags() {
    let op = Operations::new();
    for flag in ["--current-project", "--granted-projects", "--workspace"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_akra"))
            .current_dir(op.0.join("r"))
            .env("AKRA_HOME", op.0.join("p"))
            .args([
                "project",
                "find",
                "--query",
                "샘플",
                flag,
                "p-example",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Usage: akra project find")
        );
    }
}
