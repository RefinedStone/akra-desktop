use super::Operations;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

const CANARY: &str = "not-for-journal-output";

type Snapshot = BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)>;

fn snapshot(root: &Path) -> Snapshot {
    let mut contents = Snapshot::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        let metadata = fs::symlink_metadata(&path).unwrap();
        if metadata.is_dir() {
            contents.extend(snapshot(&path));
        }
        let bytes = metadata.is_file().then(|| fs::read(&path).unwrap());
        contents.insert(path, (metadata.modified().unwrap(), bytes));
    }
    contents
}

fn read(op: &Operations, cwd: &Path, exit: i32) -> Value {
    let before = snapshot(&op.0);
    let output = Command::new(env!("CARGO_BIN_EXE_akra"))
        .current_dir(op.0.join("r"))
        .env("AKRA_HOME", op.0.join("p"))
        .args(["kernel", "inspect", "git-operations", "--workspace"])
        .arg(cwd)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(exit), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    assert!(!stdout.contains(CANARY));
    assert_eq!(stdout.lines().count(), 1);
    assert!(before == snapshot(&op.0), "inspection changed local state");
    serde_json::from_str(stdout).unwrap()
}

fn setup(op: &Operations) -> PathBuf {
    op.invoke(
        &[
            "planning",
            "create_task",
            "--task",
            r#"{"title":"local fixture"}"#,
            "--idempotency-key",
            "journal-fixture",
        ],
        0,
    );
    let projects = op.0.join("p/projects");
    let mut entries = fs::read_dir(projects).unwrap();
    let runtime = entries.next().unwrap().unwrap().path().join("runtime");
    assert!(entries.next().is_none());
    assert!(runtime.is_dir());
    runtime.join("git-operations.jsonl")
}

fn record(seq: u32, worktree: &Path, status: &str, operation: Value) -> Value {
    let position = json!({"commit":CANARY,"branch":CANARY});
    let record = json!({
        "opId": format!("19700101T000010Z-{seq:08x}"),
        "worktree": worktree,
        "operation": operation,
        "before": position,
        "after": position,
        "status": status,
        "startedAt": 10,
        "finishedAt": 11,
        "backupRef": CANARY,
        "error": CANARY,
        "undoOf": null,
        "undoneBy": null
    });
    record
}

fn save(journal: &Path, records: &[Value]) {
    let mut body = records
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    if !body.is_empty() {
        body.push('\n');
    }
    fs::write(journal, body).unwrap();
}

#[test]
fn git_journal_inspection_empty_missing_and_incomplete_are_distinct_without_initializing() {
    let op = Operations::new();
    let primary = op.0.join("r");
    assert_eq!(
        read(&op, &primary, 1)["error"]["kind"],
        "workspace_unavailable"
    );
    let journal = setup(&op);
    assert_eq!(
        read(&op, &primary, 0),
        json!({"status":"missing","operations":[]})
    );
    save(&journal, &[]);
    assert_eq!(
        read(&op, &primary, 0),
        json!({"status":"complete","operations":[]})
    );
    fs::write(&journal, format!("{CANARY}\n")).unwrap();
    assert_eq!(
        read(&op, &primary, 2),
        json!({"status":"partial","operations":[]})
    );
    fs::write(&journal, "\n".repeat(2001)).unwrap();
    assert_eq!(
        read(&op, &primary, 2),
        json!({"status":"limit_exceeded","operations":[]})
    );
    fs::write(&journal, " ".repeat(8 * 1024 * 1024 + 1)).unwrap();
    assert_eq!(
        read(&op, &primary, 2),
        json!({"status":"limit_exceeded","operations":[]})
    );
}

#[test]
fn git_journal_inspection_receipts_use_the_shared_runtime_and_worktree_boundary() {
    let op = Operations::new();
    let primary = op.0.join("r");
    let linked = op.0.join(CANARY);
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
        linked.to_str().unwrap(),
        "HEAD",
    ]);
    let journal = setup(&op);
    let reset = json!({"kind":"reset","target":CANARY});
    let move_branch = json!({"kind":"move_branch","branch":CANARY,"target":CANARY});
    let mut records = vec![
        record(1, &primary, "started", reset.clone()),
        record(1, &primary, "done", reset.clone()),
        record(2, &linked, "done", reset.clone()),
        record(3, &linked, "done", move_branch),
        record(4, &primary, "done", json!({"kind":"stash_save"})),
    ];
    records[4]["undoneBy"] = json!(CANARY);
    save(&journal, &records);
    let from_primary = read(&op, &primary, 0);
    assert_eq!(read(&op, &primary, 0), from_primary);
    let from_linked = read(&op, &linked, 0);
    let brief = |view: &Value| {
        view["operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["opId"]
                        .as_str()
                        .unwrap()
                        .rsplit_once('-')
                        .unwrap()
                        .1
                        .to_owned(),
                    r["sameWorktree"].as_bool().unwrap(),
                    r["undoCandidate"].as_bool().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        brief(&from_primary),
        vec![
            ("00000004".into(), true, false),
            ("00000003".into(), false, true),
            ("00000002".into(), false, false),
            ("00000001".into(), true, true),
        ]
    );
    assert_eq!(
        brief(&from_linked),
        vec![
            ("00000004".into(), false, false),
            ("00000003".into(), true, true),
            ("00000002".into(), true, true),
            ("00000001".into(), false, false),
        ]
    );
    assert_eq!(from_primary["operations"][3]["lastRecordedStatus"], "done");

    // A syntactically valid line can still contain an invalid opaque ID or a missing terminator.
    let mut malformed = record(5, &primary, "done", reset.clone());
    malformed["opId"] = json!(CANARY);
    records.push(malformed);
    save(&journal, &records);
    let partial = read(&op, &primary, 2);
    assert_eq!(partial["status"], "partial");
    assert!(
        partial["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("undoCandidate") == Some(&Value::Null))
    );
    fs::write(
        &journal,
        record(6, &primary, "done", reset.clone()).to_string(),
    )
    .unwrap();
    assert_eq!(
        read(&op, &primary, 2),
        json!({"status":"partial","operations":[]})
    );
    let many = (1..=55)
        .map(|seq| record(seq, &primary, "done", reset.clone()))
        .collect::<Vec<_>>();
    save(&journal, &many);
    let bounded = read(&op, &primary, 0);
    assert_eq!(bounded["operations"].as_array().unwrap().len(), 50);
    assert_eq!(
        bounded["operations"][0]["opId"],
        "19700101T000010Z-00000037"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn git_journal_inspection_rejects_shared_file_identity_without_repair() {
    let op = Operations::new();
    let journal = setup(&op);
    let primary = op.0.join("r");
    let other = journal.with_file_name(CANARY);
    fs::write(&other, b"").unwrap();
    fs::hard_link(&other, &journal).unwrap();
    assert_eq!(
        read(&op, &primary, 1)["error"]["kind"],
        "journal_unavailable"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn git_journal_inspection_refuses_a_non_private_journal() {
    let op = Operations::new();
    let journal = setup(&op);
    fs::write(&journal, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&journal, fs::Permissions::from_mode(0o622)).unwrap();
    }
    #[cfg(windows)]
    {
        // In the isolated fixture only: add a second trustee to the ordinary inherited DACL.
        let output = Command::new("icacls.exe")
            .arg(&journal)
            .args(["/grant", "*S-1-5-32-545:(R)"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
    assert_eq!(
        read(&op, &op.0.join("r"), 1)["error"]["kind"],
        "journal_unavailable"
    );
}
