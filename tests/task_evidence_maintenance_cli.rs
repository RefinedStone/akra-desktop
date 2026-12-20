//! Actual CLI process regression: read-only/denied commands must not run startup initializers.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use akra_verification_native::git_command;

static NEXT: AtomicUsize = AtomicUsize::new(1);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "akra-evidence-maintenance-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst),
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn command(&self, cwd: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_akra"));
        command
            .current_dir(cwd)
            .env("AKRA_HOME", self.0.join("profile"))
            .env("AKRA_TRACE", "info")
            .env("AKRA_TRACE_FILE", self.0.join("unexpected-trace.jsonl"))
            .stdin(Stdio::null());
        command
    }
    fn assert_no_startup_writes(&self) {
        assert!(!self.0.join("profile").exists());
        assert!(!self.0.join("unexpected-trace.jsonl").exists());
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn non_terminal_apply_rejects_before_reading_a_missing_plan_or_creating_configuration() {
    let fixture = Fixture::new();
    let workspace = fixture.0.join("workspace");
    fs::create_dir(&workspace).unwrap();
    let output = fixture
        .command(&workspace)
        .args(["evidence", "cleanup", "apply", ".", "missing-plan.json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let failure: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        failure["error"]["message"]
            .as_str()
            .unwrap()
            .contains("interactive confirmation")
    );
    assert!(output.stderr.is_empty());
    assert_eq!(fs::read_dir(&workspace).unwrap().count(), 0);
    fixture.assert_no_startup_writes();
}

#[test]
fn preview_and_history_on_a_fresh_git_checkout_do_not_initialize_an_authority() {
    let fixture = Fixture::new();
    let workspace = fixture.0.join("workspace");
    fs::create_dir(&workspace).unwrap();
    let git = git_command::command(["init", "--quiet", "--initial-branch", "fixture"])
        .env("GIT_MASTER", "1")
        .current_dir(&workspace)
        .output()
        .unwrap();
    assert!(git.status.success(), "{git:?}");
    for action in ["preview", "history"] {
        let output = fixture
            .command(&workspace)
            .args(["evidence", "cleanup", action, "."])
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "a fresh checkout has no existing authority: {output:?}"
        );
        assert!(!workspace.join(".git/akra-repository-id").exists());
        assert_eq!(fs::read_dir(&workspace).unwrap().count(), 1);
        fixture.assert_no_startup_writes();
    }
}
