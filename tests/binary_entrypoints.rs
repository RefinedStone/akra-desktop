use std::process::{Command, Output};

#[cfg(unix)]
use std::io::{self, BufRead, BufReader, Read};
#[cfg(unix)]
use std::process::{Child, ExitStatus, Stdio};
#[cfg(unix)]
use std::sync::mpsc;
#[cfg(unix)]
use std::thread;
#[cfg(unix)]
use std::time::{Duration, Instant};

const DEFAULT_BIN: &str = env!("CARGO_BIN_EXE_akra-ade");
const AKRA_BIN: &str = env!("CARGO_BIN_EXE_akra");
const ADMIN_BIN: &str = env!("CARGO_BIN_EXE_akra-admin");
const TELEGRAM_BIN: &str = env!("CARGO_BIN_EXE_akra-telegram");
const GATEWAY_BIN: &str = env!("CARGO_BIN_EXE_akra-gateway");
#[cfg(unix)]
const TEST_ADMIN_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
#[cfg(unix)]
const ADMIN_INTERRUPT_READINESS_ATTEMPTS: usize = 10;

#[test]
fn default_binary_and_akra_wrapper_share_help_and_error_contracts() {
    let default_help = run_command(DEFAULT_BIN, &["--help"]);
    assert_success(&default_help);
    assert_contains(&default_help.stdout, "akra admin [--port <port>]");

    let akra_help = run_command(AKRA_BIN, &["--help"]);
    assert_success(&akra_help);
    assert_contains(&akra_help.stdout, "Usage: akra telegram");

    let unsupported = run_command(AKRA_BIN, &["not-a-command"]);
    assert_failure(&unsupported);
    let failure: serde_json::Value = serde_json::from_slice(&unsupported.stdout).unwrap();
    assert_eq!(
        failure["error"]["message"],
        "unsupported command: not-a-command"
    );
    assert!(unsupported.stderr.is_empty());
    let human = run_command(AKRA_BIN, &["not-a-command", "--human"]);
    assert_failure(&human);
    assert!(human.stdout.is_empty());
    assert_contains(&human.stderr, "unsupported command: not-a-command");
}

#[test]
fn gateway_binary_shares_help_and_error_contracts() {
    let help = run_command(GATEWAY_BIN, &["--help"]);
    assert_success(&help);
    assert_contains(&help.stdout, "Usage: akra-gateway");

    let unsupported = run_command(GATEWAY_BIN, &["--port", "0"]);
    assert_failure(&unsupported);
    assert_contains(&unsupported.stderr, "unsupported argument: --port");
}

#[test]
fn short_lived_error_exits_flush_trace_guard_for_all_standalone_binaries() {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let folder = std::env::temp_dir().join(format!(
        "akra-standalone-guard-flush-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&folder).unwrap();

    let binaries: [(&str, &[&str], &str); 3] = [
        (ADMIN_BIN, &["--unknown"], "akra_admin"),
        (GATEWAY_BIN, &["--port", "0"], "akra_gateway"),
        (
            TELEGRAM_BIN,
            &["--poll-timeout-seconds", "0"],
            "akra_telegram",
        ),
    ];
    for (index, (binary, args, trace_target)) in binaries.into_iter().enumerate() {
        let trace_path = folder.join(format!("binary-{index}.jsonl"));
        let output = command(binary)
            .args(args)
            .current_dir(&folder)
            .env("AKRA_TRACE", "info")
            .env_remove("RUST_LOG")
            .env("AKRA_TRACE_FILE", &trace_path)
            .output()
            .unwrap_or_else(|error| panic!("{binary} should spawn: {error}"));
        assert_failure(&output);
        let body = fs::read_to_string(&trace_path)
            .unwrap_or_else(|error| panic!("{binary} should flush the trace: {error}"));
        assert!(
            body.contains(&format!(r#""target":"{trace_target}""#)),
            "{binary} must flush its startup event before exiting: {body}"
        );
    }
    fs::remove_dir_all(folder).unwrap();
}

#[cfg(unix)]
#[test]
fn admin_binary_reports_actual_ephemeral_port_and_exits_on_interrupt() {
    for attempt in 1..=ADMIN_INTERRUPT_READINESS_ATTEMPTS {
        assert_admin_binary_exits_on_immediate_interrupt(attempt);
    }
}

#[cfg(unix)]
fn assert_admin_binary_exits_on_immediate_interrupt(attempt: usize) {
    let mut child = command(ADMIN_BIN)
        .args(["--port", "0"])
        .env("AKRA_ADMIN_TOKEN", TEST_ADMIN_TOKEN)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("admin binary should spawn on attempt {attempt}: {error}"));

    let stdout = child.stdout.take().expect("admin stdout should be piped");
    let stderr = child.stderr.take().expect("admin stderr should be piped");
    let first_line = read_first_line_with_timeout(stdout, Duration::from_secs(5));
    let stderr_reader = thread::spawn(move || read_to_string(stderr));

    assert_contains(
        first_line.as_bytes(),
        "local planning admin server listening on http://akra-",
    );
    assert_contains(first_line.as_bytes(), ".localhost:");
    assert!(
        !first_line.trim_end().ends_with(":0"),
        "admin server should report the actual ephemeral port, not the requested port 0: {first_line:?}"
    );

    interrupt_child(&mut child).expect("admin process should receive interrupt");
    let status = wait_for_child(&mut child, Duration::from_secs(5))
        .expect("admin process wait should succeed")
        .unwrap_or_else(|| {
            child
                .kill()
                .expect("timed out admin process should be killed");
            child.wait().expect("killed admin process should be waited")
        });
    let stderr = stderr_reader.join().expect("stderr reader should finish");

    assert!(
        status.success(),
        "admin process should shut down cleanly after immediate interrupt on attempt {attempt}; status={status:?}, stderr={stderr}"
    );
}

#[test]
fn admin_and_telegram_binaries_report_bootstrap_argument_errors() {
    let admin_error = run_command(ADMIN_BIN, &["--unknown"]);
    assert_failure(&admin_error);
    assert_contains(&admin_error.stderr, "unsupported argument: --unknown");

    let missing_noninteractive_token = command(ADMIN_BIN)
        .args(["--port", "0"])
        .env_remove("AKRA_ADMIN_TOKEN")
        .output()
        .expect("non-interactive admin bootstrap should run");
    assert_failure(&missing_noninteractive_token);
    assert_contains(
        &missing_noninteractive_token.stderr,
        "AKRA_ADMIN_TOKEN is required when the admin server is not attached to an interactive terminal",
    );

    let telegram_help = run_command(TELEGRAM_BIN, &["--help"]);
    assert_success(&telegram_help);
    assert_contains(&telegram_help.stdout, "Usage: akra telegram");

    let telegram_error = run_command(TELEGRAM_BIN, &["--poll-timeout-seconds", "0"]);
    assert_failure(&telegram_error);
    assert_contains(
        &telegram_error.stderr,
        "--poll-timeout-seconds must be greater than zero",
    );
}

/// 실행 파일은 시작할 때 홈에 설정을 만들고, admin 은 저장소도 연다. 사용자의 홈에서 하지 않는다.
fn command(binary: &str) -> Command {
    let temp = std::env::temp_dir();
    // macOS 의 임시 폴더는 symlink 이고 저장소는 symlink 를 거절한다. Windows 의 정규화는 `\\?\` 를 붙인다.
    #[cfg(unix)]
    let temp = std::fs::canonicalize(temp).unwrap();
    let mut command = Command::new(binary);
    command.env("AKRA_HOME", temp.join(".akra").join("binaries"));
    command
}

fn run_command(binary: &str, args: &[&str]) -> Output {
    command(binary)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run {binary}: {error}"))
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "expected success, status={:?}, stdout={}, stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_failure(output: &Output) {
    assert!(
        !output.status.success(),
        "expected failure, status={:?}, stdout={}, stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_contains(haystack: &[u8], needle: &str) {
    let haystack = String::from_utf8_lossy(haystack);
    assert!(
        haystack.contains(needle),
        "expected output to contain {needle:?}, got {haystack:?}"
    );
}

#[cfg(unix)]
fn read_first_line_with_timeout(stdout: impl Read + Send + 'static, timeout: Duration) -> String {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let mut reader = BufReader::new(stdout);
        let result = reader.read_line(&mut line).map(|_| line);
        let _ = sender.send(result);
        // 첫 줄 뒤에도 admin 이 더 쓴다 (login 줄). 파이프를 닫으면 그 println 이 Broken pipe 로 끝난다.
        let _ = io::copy(&mut reader, &mut io::sink());
    });
    receiver
        .recv_timeout(timeout)
        .expect("timed out waiting for admin server startup line")
        .expect("admin server startup line should be readable")
}

#[cfg(unix)]
fn read_to_string(stderr: impl Read) -> String {
    let mut body = String::new();
    let mut reader = BufReader::new(stderr);
    reader
        .read_to_string(&mut body)
        .expect("stderr should be readable");
    body
}

#[cfg(unix)]
fn interrupt_child(child: &mut Child) -> io::Result<()> {
    let status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "kill -INT failed with status {status:?}"
        )));
    }
    Ok(())
}

#[cfg(unix)]
fn wait_for_child(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[path = "binary_entrypoints/gateway_endpoint.rs"]
mod gateway_endpoint;
