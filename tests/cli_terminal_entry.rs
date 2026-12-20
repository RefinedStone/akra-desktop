//! Run the real CLI with an open input stream. A help-only invocation must
//! finish before EOF and cannot depend on a repository or a running Gateway.
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CLI: &str = env!("CARGO_BIN_EXE_akra");
const DEFAULT: &str = env!("CARGO_BIN_EXE_akra-ade");

struct Workspace(PathBuf);

impl Workspace {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("akra-cli-{label}-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn command(&self, bin: &str) -> Command {
        let mut cmd = Command::new(bin);
        cmd.current_dir(&self.0)
            .env("AKRA_HOME", self.0.join("home"))
            .env("CODEX_HOME", self.0.join("codex"))
            .env("AKRA_TRACE", "info")
            .env("AKRA_TRACE_FILE", self.0.join("trace.jsonl"))
            .env_remove("AKRA_GATEWAY_ENDPOINT")
            .env("AKRA_GATEWAY_BIN", self.0.join("missing-gateway"));
        cmd
    }

    fn assert_clean(&self) {
        assert!(
            fs::read_dir(&self.0).unwrap().next().is_none(),
            "unexpected startup side effects"
        );
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_before_input(child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("CLI did not exit without input");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn piped(mut cmd: Command, args: &[&str]) -> Output {
    let mut child = cmd
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Keep stdin open during the wait. Drain stdout even on hosts with small pipe buffers.
    let mut stdout = child.stdout.take().unwrap();
    let drain = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).unwrap();
        bytes
    });
    wait_before_input(&mut child);
    let mut output = child.wait_with_output().unwrap();
    output.stdout = drain.join().unwrap();
    output
}

#[test]
fn help_exits_before_eof_without_loading_configuration_or_starting_a_gateway() {
    let workspace = Workspace::new("pipe");
    let help = piped(workspace.command(CLI), &["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(help.stderr.is_empty());
    let text = std::str::from_utf8(&help.stdout).unwrap();
    assert!(text.contains("Usage: akra") && text.contains("akra describe --json"));
    assert!(!text.contains("akra tui") && !text.contains('\x1b'));
    for args in [
        &[][..],
        &["-h"],
        &["--human"],
        &["--config=conversation.reasoning_effort=max"],
        &["-c", "tui.show_startup_visual=false"],
    ] {
        let output = piped(workspace.command(CLI), args);
        assert_eq!(output.status.code(), Some(0), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty());
        assert_eq!(output.stdout, help.stdout);
    }
    let default = piped(workspace.command(DEFAULT), &[]);
    assert_eq!(default.status.code(), Some(0));
    assert_eq!(default.stdout, help.stdout);
    let json = piped(workspace.command(CLI), &["--json"]);
    assert_eq!(json.status.code(), Some(0));
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(value["text"], text);
    workspace.assert_clean();
}

#[test]
fn retired_command_and_incomplete_config_are_errors_not_help_or_interactive_fallbacks() {
    let workspace = Workspace::new("errors");
    for (args, reason) in [
        (&["tui"][..], "unsupported command: tui"),
        (&["--config"], "requires key=value"),
    ] {
        let output = piped(workspace.command(CLI), args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stderr.is_empty());
        let error: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(error["error"]["message"].as_str().unwrap().contains(reason));
    }
    let human = piped(workspace.command(CLI), &["--human", "tui"]);
    assert_eq!(human.status.code(), Some(1));
    assert!(human.stdout.is_empty());
    assert!(String::from_utf8_lossy(&human.stderr).contains("unsupported command: tui"));
    workspace.assert_clean();
}

#[cfg(unix)]
#[test]
fn no_args_on_a_terminal_prints_plain_help_and_preserves_terminal_mode() {
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::ptr::null_mut;

    fn mode(terminal: &File) -> libc::termios {
        let mut settings = std::mem::MaybeUninit::uninit();
        // SAFETY: tcgetattr initializes the entire result on success.
        assert_eq!(
            unsafe { libc::tcgetattr(terminal.as_raw_fd(), settings.as_mut_ptr()) },
            0
        );
        // SAFETY: we just checked tcgetattr succeeded.
        unsafe { settings.assume_init() }
    }

    let workspace = Workspace::new("tty");
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: valid descriptor slots; null requests the default terminal settings.
    let rc = unsafe { libc::openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut()) };
    assert_eq!(rc, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: openpty returned two independent owned file descriptors.
    let (mut master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    let before = mode(&slave);
    let mut child = workspace
        .command(CLI)
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave.try_clone().unwrap())
        .spawn()
        .unwrap();
    let drain = thread::spawn(move || {
        let mut bytes = Vec::new();
        // Linux PTYs report EIO rather than EOF when the last slave closes.
        if let Err(error) = master.read_to_end(&mut bytes) {
            assert_eq!(error.raw_os_error(), Some(libc::EIO));
        }
        bytes
    });
    wait_before_input(&mut child);
    assert!(child.wait().unwrap().success());
    let after = mode(&slave);
    drop(slave);
    let bytes = drain.join().unwrap();
    assert_eq!(after.c_lflag, before.c_lflag);
    assert_eq!(after.c_iflag, before.c_iflag);
    assert_eq!(after.c_oflag, before.c_oflag);
    assert_eq!(after.c_cflag, before.c_cflag);
    assert_eq!(after.c_cc, before.c_cc);
    let text = String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    assert_eq!(
        text.as_bytes(),
        piped(workspace.command(CLI), &["--help"]).stdout
    );
    assert!(!text.contains('\x1b'));
    workspace.assert_clean();
}
