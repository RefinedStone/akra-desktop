//! A different process per command, with an isolated Git repository, store and no live Gateway.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use akra_verification_native::git_command;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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

    fn commit(&self) -> String {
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
        self.git(&commit);
        self.git(&["rev-parse", "HEAD"])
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
fn a_command_without_process_configuration_refuses_an_override() {
    let fixture = Fixture::new();
    for command in [
        &["kernel", "goal", "list"][..],
        &["kernel", "workspace", "inventory", "--workspace", "."],
        &["web", "watch", "one", "--human"],
        &["gateway", "stop", "--json"],
        &["evidence", "cleanup", "history", "."],
    ] {
        let args = [&["-c", "subprocess.timeout_secs=300"], command].concat();
        let output = fixture.cli(&args).output().unwrap();
        assert!(!output.status.success(), "{args:?} {output:?}");
        let text = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        assert!(
            text.contains("-c/--config has no effect"),
            "{args:?} {text}"
        );
    }
}

#[test]
fn conversation_workspace_contract_and_non_mutating_inputs() {
    let fixture = Fixture::new();
    let spec: Value =
        serde_json::from_slice(&fixture.cli(&["describe"]).output().unwrap().stdout).unwrap();
    let commands = spec["conversation_cli"]["workspace"].as_array().unwrap();
    for verb in ["prepare", "get", "inventory", "worktrees"] {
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
            "get",
            "--workspace",
            ".",
            "--request-id=--review",
            "--request-id",
            "two",
        ],
        &[
            "inventory",
            "--workspace",
            ".",
            "--after=--review",
            "--after",
            "two",
        ],
        &["delete", "--workspace", ".", "--request-id", "one"],
    ] {
        let error = fixture.run(args, 1);
        assert!(error["error"]["message"].is_string());
        assert!(!error.to_string().contains("secret"));
    }
    let refusal = fixture.run(
        &[
            "prepare",
            "--workspace",
            ".",
            "--request-id",
            "one",
            "--base-commit",
            &fixture.commit(),
            "--idempotency-key",
            "secret",
        ],
        1,
    );
    assert_eq!(
        refusal["error"]["message"],
        "workspace commands do not accept --wait or --idempotency-key"
    );
    assert!(!fixture.0.join("home").exists());
    assert!(!fixture.0.join("repo/.git/akra-repository-id").exists());
}

#[test]
fn conversation_workspace_reuses_after_cli_reconnect() {
    let fixture = Fixture::new();
    let base = fixture.commit();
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
    let next = fixture.commit();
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

#[test]
fn missing_git_identity_is_not_an_empty_workspace() {
    let fixture = Fixture::new();
    // An ordinary folder and a damaged Git checkout both fail before creating a profile.
    let other = fixture.0.join("other");
    fs::create_dir(&other).unwrap();
    for broken in [false, true] {
        if broken {
            fs::write(
                other.join(".git"),
                b"gitdir: missing
",
            )
            .unwrap();
        }
        let cwd = other.to_str().unwrap();
        let get = fixture.run(&["get", "--workspace", cwd, "--request-id", "one"], 1);
        assert_eq!(get["error"]["message"], "workspace lookup failed");
        let page = fixture.run(&["inventory", "--workspace", cwd], 1);
        assert_eq!(page["error"]["message"], "workspace inventory failed");
        assert!(!fixture.0.join("home").exists());
        assert_eq!(other.read_dir().unwrap().count(), usize::from(broken));
    }
}

#[test]
fn option_like_ade_ids_round_trip_across_the_real_page_boundary() {
    let fixture = Fixture::new();
    let base = fixture.commit();
    let record = fixture.run(
        &[
            "prepare",
            "--workspace",
            ".",
            "--request-id=--review",
            "--base-commit",
            &base,
        ],
        0,
    );
    assert_eq!(record["requestId"], "--review");
    assert_eq!(
        fixture.run(&["get", "--workspace", ".", "--request-id=--review"], 0),
        record
    );

    // Simulate existing ADE records in this disposable store, without allocating 50 more
    // worktrees. All reads below still use the public binary, keyset query and validation.
    let allocation = PathBuf::from(record["workspaceDir"].as_str().unwrap());
    let directory = allocation.parent().unwrap();
    let db = directory
        .parent()
        .unwrap()
        .join("conversation-workspaces.db");
    let mut connection =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .unwrap();
    let tx = connection.transaction().unwrap();
    let mut ids: Vec<String> = (0..47).map(|i| format!("--{i:02}")).collect();
    ids.extend(["--config", "--human", "--review", "-c"].map(String::from));
    for id in &ids {
        if id == "--review" {
            continue;
        }
        let key = format!("{:x}", Sha256::digest(id.as_bytes()));
        let mut stored = record.clone();
        stored["requestId"] = json!(id);
        stored["workspaceDir"] = json!(directory.join(&key));
        stored["branch"] = json!(format!("akra-conversation/{key}"));
        tx.execute(
            "INSERT INTO conversation_workspaces(request_id, payload) VALUES (?1, ?2)",
            rusqlite::params![id, stored.to_string()],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    drop(connection);
    for id in ["--config", "--human", "-c"] {
        let got = fixture.run(
            &["get", "--workspace", ".", &format!("--request-id={id}")],
            0,
        );
        assert_eq!(got["requestId"], id);
    }
    let page = fixture.run(&["inventory", "--workspace", "."], 0);
    let cursor = page["nextAfter"].as_str().unwrap();
    assert_eq!(cursor, "--review");
    let next = fixture.run(
        &[
            "inventory",
            "--workspace",
            ".",
            &format!("--after={cursor}"),
        ],
        0,
    );
    assert!(next["nextAfter"].is_null());
    let rows: Vec<_> = [&page, &next]
        .into_iter()
        .flat_map(|p| p["items"].as_array().unwrap())
        .map(|item| item["record"]["requestId"].as_str().unwrap())
        .collect();
    assert_eq!(rows, ids);
}

#[test]
fn registered_worktrees_are_not_allocations_or_permission_to_delete() {
    let fixture = Fixture::new();
    let base = fixture.commit();
    let target = fixture.0.join("detached");
    let detached = target.to_str().unwrap();
    let args = ["worktrees", "--workspace", "."];
    let initial = fixture.run(&args, 0);
    assert_eq!(initial["worktrees"].as_array().unwrap().len(), 1);
    assert_eq!(initial["head"], base);
    assert_eq!(initial["worktrees"][0]["branch"], "fixture");
    assert_eq!(initial["conflictedFiles"], 0);
    assert!(initial["operationInProgress"].is_null());

    fixture.git(&["worktree", "add", "--quiet", "--detach", detached, "HEAD"]);
    fs::write(target.join("local"), b"retain").unwrap();
    let rows = fixture.run(&args, 0);
    assert_ne!(rows["refsDigest"], initial["refsDigest"]);
    assert_eq!(rows["worktrees"].as_array().unwrap().len(), 2);
    assert_eq!(
        rows.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "head",
            "refsDigest",
            "worktrees",
            "operationInProgress",
            "conflictedFiles"
        ]
        .into_iter()
        .collect()
    );
    for row in rows["worktrees"].as_array().unwrap() {
        assert_eq!(row.as_object().unwrap().len(), 3);
        assert!(
            ["head", "branch", "path"]
                .iter()
                .all(|key| row.get(*key).is_some())
        );
    }
    assert!(!rows.to_string().contains("fixture@example.invalid"));
    assert_eq!(rows, fixture.run(&args, 0));
    let entry = rows["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["branch"].is_null())
        .unwrap();
    assert_eq!(entry["head"], base);
    assert_eq!(
        PathBuf::from(entry["path"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        target.canonicalize().unwrap()
    );
    let from_detached = fixture.run(&["worktrees", "--workspace", detached], 0);
    assert_eq!(from_detached["worktrees"], rows["worktrees"]);

    let page = fixture.run(&["inventory", "--workspace", "."], 0);
    assert_eq!(page, json!({"items":[],"nextAfter":null}));
    let error = fixture.run(
        &["worktrees", "--workspace", fixture.0.to_str().unwrap()],
        1,
    );
    assert!(error["error"]["message"].is_string());
    assert!(!error.to_string().contains("workspaceDir"));
    assert!(
        !error
            .to_string()
            .contains(fixture.0.file_name().unwrap().to_str().unwrap())
    );
    fixture.run(&["worktrees", "--workspace", ".", "--after", "x"], 1);
    assert!(!fixture.0.join("home").exists());
    assert!(!fixture.0.join("repo/.git/akra-repository-id").exists());
    assert_eq!(fs::read(target.join("local")).unwrap(), b"retain");
}

#[test]
fn worktree_conflicts_are_scoped_to_the_selected_tree() {
    let fixture = Fixture::new();
    fixture.commit();
    let target = fixture.0.join("separate");
    let detached = target.to_str().unwrap();
    fixture.git(&["worktree", "add", "--quiet", "--detach", detached, "HEAD"]);
    let write = |content: &str| {
        fs::write(fixture.0.join("repo/private.txt"), content).unwrap();
        fixture.git(&["add", "private.txt"]);
        fixture.git(&[
            "-c",
            "user.name=Private Commit Author",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "sensitive subject",
        ]);
    };
    fixture.git(&["checkout", "--quiet", "-b", "topic"]);
    write("other");
    fixture.git(&["checkout", "--quiet", "fixture"]);
    write("mine");
    let output = git_command::command([
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "merge",
        "--no-edit",
        "topic",
    ])
    .env("GIT_MASTER", "1")
    .current_dir(fixture.0.join("repo"))
    .output()
    .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let progress = fixture.run(&["worktrees", "--workspace", "."], 0);
    assert_eq!(progress["operationInProgress"], "merge");
    assert_eq!(progress["conflictedFiles"], 1);
    assert!(!progress.to_string().contains("private.txt"));
    assert!(!progress.to_string().contains("sensitive subject"));
    assert!(!progress.to_string().contains("Private Commit Author"));
    let other = fixture.run(&["worktrees", "--workspace", detached], 0);
    assert!(other["operationInProgress"].is_null());
    assert_eq!(other["conflictedFiles"], 0);
    assert_eq!(fixture.run(&["worktrees", "--workspace", "."], 0), progress);
    assert!(fixture.0.join("repo/.git/MERGE_HEAD").exists());
    assert!(!fixture.0.join("home").exists());
}

#[cfg(unix)]
#[test]
fn worktree_path_with_line_break_is_one_literal_entry() {
    let fixture = Fixture::new();
    fixture.commit();
    let linked = fixture.0.join("linked\nHEAD fake");
    fixture.git(&[
        "worktree",
        "add",
        "--quiet",
        "--detach",
        linked.to_str().unwrap(),
        "HEAD",
    ]);
    let rows = fixture.run(&["worktrees", "--workspace", "."], 0);
    let entries = rows["worktrees"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .any(|entry| entry["path"] == linked.to_str().unwrap())
    );
}
