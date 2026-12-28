use std::fs;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct EndpointFixture(PathBuf);
impl EndpointFixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "akra-readonly-endpoint-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn home(&self) -> PathBuf {
        self.0.join("profile")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(super::GATEWAY_BIN);
        command
            .args(args)
            .env_clear()
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("AKRA_HOME", self.home())
            .env("AKRA_TRACE", "info")
            .env("AKRA_TRACE_FILE", self.0.join("trace.jsonl"))
            .env("AKRA_GATEWAY_RECORD", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        // coverage 계측 빌드는 이 값이 없으면 현재 폴더에 default.profraw 를 남긴다.
        if let Some(profile_file) = std::env::var_os("LLVM_PROFILE_FILE") {
            command.env("LLVM_PROFILE_FILE", profile_file);
        }
        command
    }

    fn assert_empty(&self) {
        assert_eq!(
            fs::read_dir(&self.0).unwrap().count(),
            0,
            "endpoint discovery must not create a home, log, lock, database, or recording"
        );
    }
}
impl Drop for EndpointFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_helper(mut command: Command) -> Output {
    let mut child = command.spawn().expect("endpoint helper should spawn");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child
            .try_wait()
            .expect("helper status should be readable")
            .is_some()
        {
            return child.wait_with_output().unwrap();
        }
        if Instant::now() >= deadline {
            child.kill().expect("only this test's helper is terminated");
            let _ = child.wait();
            panic!("endpoint discovery must return without starting a daemon");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn successful_endpoint(output: Output) -> String {
    super::assert_success(&output);
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let endpoint = stdout.strip_suffix('\n').expect("one final newline");
    assert!(!endpoint.is_empty());
    assert!(!endpoint.contains(['\r', '\n']));
    #[cfg(windows)]
    {
        let (prefix, profile) = endpoint.rsplit_once('-').unwrap();
        assert!(prefix.starts_with(r"\\.\pipe\akra-gateway-S-1-"));
        assert_eq!(profile.len(), 64);
        assert!(
            profile
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
    }
    endpoint.to_owned()
}

fn assert_failed_without_output(output: Output) {
    super::assert_failure(&output);
    assert!(output.stdout.is_empty());
}

#[test]
fn endpoint_helper_is_read_only_and_stable_across_profile_creation() {
    let fixture = EndpointFixture::new();
    let before = successful_endpoint(run_helper(fixture.command(&["--print-endpoint"])));
    fixture.assert_empty();
    #[cfg(unix)]
    assert_eq!(
        Path::new(&before),
        fixture.home().join("run").join("gateway.sock")
    );
    fs::create_dir(fixture.home()).unwrap();
    let after = successful_endpoint(run_helper(fixture.command(&["--print-endpoint"])));
    assert_eq!(before, after);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
    assert_eq!(fs::read_dir(fixture.home()).unwrap().count(), 0);
}

#[test]
fn stop_helper_answers_one_word_and_starts_nothing_when_no_gateway_runs() {
    let fixture = EndpointFixture::new();
    let output = run_helper(fixture.command(&["--stop"]));
    super::assert_success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim_end(),
        "stopped"
    );
    fixture.assert_empty();
}

#[test]
fn endpoint_helper_keeps_default_profile_and_separates_other_homes() {
    let fixture = EndpointFixture::new();
    let mut default = fixture.command(&["--print-endpoint"]);
    default.env_remove("AKRA_HOME");
    let default_endpoint = successful_endpoint(run_helper(default));
    let mut explicit_default = fixture.command(&["--print-endpoint"]);
    explicit_default.env("AKRA_HOME", fixture.0.join(".akra"));
    assert_eq!(
        default_endpoint,
        successful_endpoint(run_helper(explicit_default))
    );
    let explicit_other = successful_endpoint(run_helper(fixture.command(&["--print-endpoint"])));
    assert_ne!(default_endpoint, explicit_other);
    fixture.assert_empty();
}

#[test]
fn endpoint_helper_rejects_invalid_arguments_and_profiles_before_diagnostics() {
    let fixture = EndpointFixture::new();
    for args in [
        vec!["--print-endpoint", "extra"],
        vec!["--help", "--print-endpoint"],
        vec!["--print-endpoint", "--print-endpoint"],
        vec!["git-operator", "--print-endpoint"],
        vec!["git-operator", "--help", "--print-endpoint"],
    ] {
        let output = run_helper(fixture.command(&args));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("--print-endpoint must be used alone")
        );
        assert_failed_without_output(output);
        fixture.assert_empty();
    }
    for home in ["", "relative-profile"] {
        let mut command = fixture.command(&["--print-endpoint"]);
        command.env("AKRA_HOME", home);
        assert_failed_without_output(run_helper(command));
        fixture.assert_empty();
    }
    let mut removed_environment = fixture.command(&["--print-endpoint"]);
    removed_environment.env("CODEX_EXEC_LOOP_GITHUB_PR", "1");
    let output = run_helper(removed_environment);
    assert!(String::from_utf8_lossy(&output.stderr).contains("removed environment variables"));
    assert_failed_without_output(output);
    fixture.assert_empty();
}

#[cfg(unix)]
#[test]
fn endpoint_helper_refuses_multiline_socket_paths_without_creating_them() {
    let fixture = EndpointFixture::new();
    let mut command = fixture.command(&["--print-endpoint"]);
    command.env("AKRA_HOME", fixture.0.join("line\nbreak"));
    assert_failed_without_output(run_helper(command));
    fixture.assert_empty();
}
