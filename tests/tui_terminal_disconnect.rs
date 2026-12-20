//! This historical integration target name is temporary: the trusted Dev
//! After-Merge planner still selects deleted test paths. Remove the legacy
//! name once the planner handles deleted targets. For terminal help and
//! mode coverage, see cli_terminal_entry.rs.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn retired_tui_is_rejected_before_loading_an_existing_profile_or_launching_any_runtime() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("akra-retired-tui-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let workspace = Workspace(root);
    let profile = workspace.0.join("home");
    fs::create_dir(&profile).unwrap();
    let config = profile.join("config.toml");
    let malformed = b"[tui";
    fs::write(&config, malformed).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_akra"))
        .arg("tui")
        .current_dir(&workspace.0)
        .env("AKRA_HOME", &profile)
        .env("CODEX_HOME", workspace.0.join("codex"))
        .env("AKRA_GATEWAY_BIN", workspace.0.join("missing-gateway"))
        .env_remove("AKRA_GATEWAY_ENDPOINT")
        .env("AKRA_TRACE", "info")
        .env(
            "AKRA_TRACE_FILE",
            workspace.0.join("unexpected-trace.jsonl"),
        )
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let body: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(body["error"]["message"], "unsupported command: tui");
    assert_eq!(fs::read(&config).unwrap(), malformed);
    assert_eq!(fs::read_dir(&workspace.0).unwrap().count(), 1);
    assert_eq!(fs::read_dir(profile).unwrap().count(), 1);
}
