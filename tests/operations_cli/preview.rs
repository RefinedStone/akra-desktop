use super::{Operations, prepare_scoped_handoff};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

const REPOSITORY: &str = "fixture-example/selected-test";
const CANARY: &str = "private-preview-canary";

type Snapshot = BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)>;

// Include .git, authority/profile, any empty directories and every file.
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

fn run(op: &Operations, cwd: &str, repo: &str, bytes: &[u8], code: i32) -> Value {
    let before = snapshot(&op.0);
    let mut child = Command::new(env!("CARGO_BIN_EXE_akra"))
        .current_dir(op.0.join("r"))
        .env("AKRA_HOME", op.0.join("p"))
        .env_remove("AKRA_GITHUB_PUSH_REMOTE")
        .args([
            "kernel",
            "inspect",
            "issue-preview",
            "--stdin",
            "--workspace",
            cwd,
            "--repository",
            repo,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.stderr.is_empty());
    assert!(!String::from_utf8_lossy(&output.stdout).contains(CANARY));
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(before == snapshot(&op.0), "preview changed local state");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn draft() -> Value {
    json!({"title":CANARY,"body":"## Impact\nok\n## 완료 기준\n- verify\n",
        "spans":[{"field":"title","start":0,"end":7,"class":"name"}],
        "expectedLabels":[CANARY]})
}

#[test]
fn only_local_draft_counts_are_returned_and_no_files_change() {
    let (op, _) = prepare_scoped_handoff(Operations::new());
    fs::write(
        op.0.join("r/.akra/issue-policy.toml"),
        "[convention]\nrequired_sections = [\"Impact\"]\n",
    )
    .unwrap();
    let check = |value: Value, code| run(&op, ".", REPOSITORY, value.to_string().as_bytes(), code);
    let expected = json!({"status":"requirements_met","validationErrors":0,"markerCount":1,
        "readiness":"ready","missingSections":0});
    assert_eq!(check(draft(), 0), expected);
    assert_eq!(check(draft(), 0), expected);
    // Content readiness alone does not waive any execution or human gate.
    let mut held = draft();
    held["expectedLabels"] = json!(["akra:hold"]);
    assert_eq!(check(held, 0), expected);
    let mut removed = draft();
    removed["spans"][0]["class"] = json!("secret");
    assert_eq!(check(removed, 0)["markerCount"], 0);
    let mut missing = draft();
    missing["body"] = json!("## 완료 기준\n- verify\n");
    assert_eq!(
        check(missing, 2),
        json!({"status":"invalid","validationErrors":1,
        "markerCount":1,"readiness":"needs_info","missingSections":1})
    );
    let mut criteria = draft();
    criteria["body"] = json!("## Impact\nok\n");
    let blocked = check(criteria, 2);
    assert_eq!(blocked["status"], "requirements_met");
    assert_eq!(blocked["readiness"], "needs_info");
    let mut pending = draft();
    pending["spans"][0].as_object_mut().unwrap().remove("class");
    assert_eq!(check(pending, 2)["status"], "needs_confirmation");
    let mut invalid = draft();
    invalid["spans"][0]["end"] = json!(1000);
    assert_eq!(check(invalid, 2)["status"], "invalid_span");
    fs::write(op.0.join("r/.akra/issue-automation.toml"), CANARY).unwrap();
    assert_eq!(check(draft(), 2)["reason"], "policy_blocked");
    fs::write(op.0.join("r/.akra/issue-automation.toml"), "").unwrap();
    fs::write(
        op.0.join("r/.akra/issue-policy.toml"),
        "[convention]\ntemplate = \".github/ISSUE_TEMPLATE/bug.md\"\n",
    )
    .unwrap();
    let unavailable = check(draft(), 2);
    assert_eq!(unavailable["status"], "validator_absent");
    assert_eq!(unavailable["readiness"], "cannot_assess");
    assert_eq!(unavailable["reason"], "requirements_unavailable");
    fs::write(op.0.join("r/.akra/issue-policy.toml"), CANARY).unwrap();
    assert_eq!(check(draft(), 1)["error"]["kind"], "local");
}

#[test]
fn invalid_scope_or_disclosure_authority_is_denied_without_initializing() {
    let op = Operations::new();
    let bytes = serde_json::to_vec(&draft()).unwrap();
    assert_eq!(
        run(&op, ".", REPOSITORY, &bytes, 1)["error"]["kind"],
        "workspace_unavailable"
    );
    let (op, _) = prepare_scoped_handoff(op);
    assert_eq!(
        run(&op, ".", "fixture-example/isolated-test", &bytes, 1)["error"]["kind"],
        "local"
    );
    assert_eq!(
        run(&op, ".akra", REPOSITORY, &bytes, 1)["error"]["kind"],
        "local"
    );
    for field in ["approval", "jira", "publish", "intentId"] {
        let mut input = draft();
        input[field] = json!(CANARY);
        assert_eq!(
            run(&op, ".", REPOSITORY, input.to_string().as_bytes(), 1)["error"]["message"],
            "invalid draft JSON"
        );
    }
    for (field, value) in [
        ("field", json!({"title":null})),
        ("class", json!({"name":null})),
        ("class", Value::Null),
    ] {
        let mut input = draft();
        input["spans"][0][field] = value;
        assert_eq!(
            run(&op, ".", REPOSITORY, input.to_string().as_bytes(), 1)["error"]["message"],
            "invalid draft JSON"
        );
    }
    let mut decision = draft();
    decision["spans"][0]["decision"] = json!("keep");
    assert_eq!(
        run(&op, ".", REPOSITORY, decision.to_string().as_bytes(), 1)["error"]["message"],
        "invalid draft JSON"
    );
    for invalid in [
        r#"["a","b",[],[]]"#,
        r#"{"title":"x","body":"y","spans":[["title",0,1,"name"]]}"#,
        r#"{"title":"x","title":"y","body":"z"}"#,
    ] {
        assert_eq!(
            run(&op, ".", REPOSITORY, invalid.as_bytes(), 1)["error"]["message"],
            "invalid draft JSON"
        );
    }
    let large = vec![b' '; 65537];
    assert_eq!(
        run(&op, ".", REPOSITORY, &large, 1)["error"]["message"],
        "draft exceeds 64 KiB"
    );
    for name in ["selected-test", "another"] {
        op.git(&[
            "remote",
            "set-url",
            "--add",
            "--push",
            "chosen",
            &format!("https://github.com/fixture-example/{name}.git"),
        ]);
    }
    assert_eq!(
        run(&op, ".", REPOSITORY, &bytes, 1)["error"]["kind"],
        "local"
    );
    op.git(&[
        "config",
        "--local",
        "--replace-all",
        "remote.chosen.pushurl",
        "https://github.com/fixture-example/selected-test.git",
    ]);
    op.git(&["config", "--local", "--add", "remote.chosen.pushurl", "   "]);
    assert_eq!(
        run(&op, ".", REPOSITORY, &bytes, 1)["error"]["message"],
        "expected a single GitHub push remote (HTTPS or SSH)"
    );
}

#[cfg(any(windows, unix))]
#[test]
fn redirected_private_runtime_is_not_followed_or_repaired() {
    let (op, _) = prepare_scoped_handoff(Operations::new());
    let profile = op.0.join("p");
    let managed = profile.join("projects");
    let original = profile.join("original");
    fs::rename(&managed, &original).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&original, &managed).unwrap();
    #[cfg(windows)]
    assert!(
        Command::new("cmd.exe")
            .current_dir(&profile)
            .args(["/D", "/C", "mklink", "/J", "projects", "original"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(managed.is_dir());
    let bytes = serde_json::to_vec(&draft()).unwrap();
    assert_eq!(
        run(&op, ".", REPOSITORY, &bytes, 1)["error"]["kind"],
        "workspace_unavailable"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::remove_file(&managed).unwrap();
        fs::rename(original, &managed).unwrap();
        fs::set_permissions(&managed, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            run(&op, ".", REPOSITORY, &bytes, 1)["error"]["kind"],
            "workspace_unavailable"
        );
        assert_eq!(
            fs::metadata(&managed).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}
