//! A different process per command, with an isolated Git repository, store and no live Gateway.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use akra_verification_native::git_command;
use serde_json::{Value, json};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir();
        #[cfg(target_os = "macos")]
        let root = root.canonicalize().unwrap();
        let path = root.join(format!("ws-{:016x}", rand::random::<u64>()));
        fs::create_dir(&path).unwrap();
        let fixture = Self(path);
        fs::create_dir(fixture.0.join("repo")).unwrap();
        fixture.git(&["init", "--quiet", "--initial-branch", "fixture"]);
        fixture
    }

    fn git(&self, args: &[&str]) -> String {
        let output = git_command::command(args)
            .env("GIT_MASTER", "1")
            .current_dir(self.0.join("repo"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn cli(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_akra"));
        command
            .env("AKRA_HOME", self.0.join("home"))
            .current_dir(self.0.join("repo"))
            .args(args);
        command
    }

    fn run(&self, args: &[&str], code: i32) -> Value {
        let output = self
            .cli(&["kernel", "workspace"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

#[test]
fn conversation_workspace_contract_and_non_mutating_inputs() {
    let fixture = Fixture::new();
    let spec: Value =
        serde_json::from_slice(&fixture.cli(&["describe"]).output().unwrap().stdout).unwrap();
    let commands = spec["conversation_cli"]["workspace"].as_array().unwrap();
    for verb in ["prepare", "get", "inventory"] {
        assert!(
            commands
                .iter()
                .any(|entry| entry["name"] == verb && entry["scope"] == "workspace")
        );
    }
    assert_eq!(
        fixture.run(&["get", "--workspace", ".", "--request-id", "one"], 0),
        Value::Null
    );
    assert_eq!(
        fixture.run(&["inventory", "--workspace", ".", "--json"], 0),
        json!({"items":[],"nextAfter":null})
    );
    let human = fixture
        .cli(&[
            "kernel",
            "workspace",
            "inventory",
            "--workspace",
            ".",
            "--human",
        ])
        .output()
        .unwrap();
    assert!(human.status.success());
    assert!(
        String::from_utf8(human.stdout)
            .unwrap()
            .contains("items: []")
    );
    for args in [
        &["inventory"][..],
        &["inventory", "--workspace", ".", "--after", "../secret"],
        &["inventory", "--workspace", ".", "--wait"],
        &[
            "get",
            "--workspace",
            ".",
            "--request-id",
            "one",
            "--thread-id",
            "secret",
        ],
        &[
            "prepare",
            "--workspace",
            ".",
            "--request-id",
            "one",
            "--base-commit",
            "HEAD",
        ],
        &[
            "prepare",
            "--workspace",
            ".",
            "--request-id",
            "one",
            "--idempotency-key",
            "secret",
        ],
        &["delete", "--workspace", ".", "--request-id", "one"],
    ] {
        let error = fixture.run(args, 1);
        assert!(error["error"]["message"].is_string());
        assert!(!error.to_string().contains("secret"));
    }
    assert!(!fixture.0.join("home").exists());
    assert!(!fixture.0.join("repo/.git/akra-repository-id").exists());
}

#[test]
fn conversation_workspace_matches_ade_and_reuses_after_reconnect() {
    let fixture = Fixture::new();
    let commit = [
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "--allow-empty",
        "-m",
        "base",
    ];
    fixture.git(&commit);
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let prepare = [
        "prepare",
        "--workspace",
        ".",
        "--request-id",
        "one",
        "--base-commit",
        &base,
    ];
    let record = fixture.run(&prepare, 0);
    assert_eq!(record["state"], "prepared");
    assert_eq!(record["requestId"], "one");
    assert_eq!(record["baseCommit"], base);
    assert!(record.get("threadId").is_none());
    let path = PathBuf::from(record["workspaceDir"].as_str().unwrap());
    fs::write(path.join("local"), b"retain").unwrap();
    assert_eq!(fixture.run(&prepare, 0), record);
    let get = ["get", "--workspace", ".", "--request-id", "one"];
    assert_eq!(fixture.run(&get, 0), record);
    // Reuse the same home and request ID against a different repository.
    let other = Fixture::new();
    let foreign = fixture.run(
        &[
            "get",
            "--workspace",
            other.0.join("repo").to_str().unwrap(),
            "--request-id",
            "one",
        ],
        0,
    );
    assert!(foreign.is_null());
    fixture.git(&commit);
    let next = fixture.git(&["rev-parse", "HEAD"]);
    let mut conflict = prepare;
    conflict[6] = &next;
    let error = fixture.run(&conflict, 1);
    assert!(error["error"]["message"].is_string());
    assert!(!error.to_string().contains("workspaceDir"));
    assert_eq!(fs::read(path.join("local")).unwrap(), b"retain");
    let page = fixture.run(&["inventory", "--workspace", "."], 0);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["record"], record);
    assert_eq!(page["items"][0]["currentHead"], base);
    assert_eq!(page["items"][0]["cleanupAllowed"], false);
    assert_eq!(
        fixture.run(&["inventory", "--workspace", ".", "--after", "one"], 0),
        json!({"items":[],"nextAfter":null})
    );
    fs::rename(&path, fixture.0.join("moved")).unwrap();
    let preserved = fixture.run(&prepare, 1);
    assert_eq!(preserved["state"], "preserved");
    assert_eq!(fixture.run(&get, 0), preserved);
    assert!(!path.exists());
    assert_eq!(fs::read(fixture.0.join("moved/local")).unwrap(), b"retain");
}
