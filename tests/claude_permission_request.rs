//! Claude Code starts the permission hook from the executable that holds the Gateway. That is `akra-gateway`, or
//! `akra` when it has no `akra-gateway` beside it. Both must send the request and print the answer.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const REQUEST: &str = r#"{"tool_name":"Bash","tool_input":{"command":"ls"}}"#;
const ANSWER: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest"}}"#;

fn wait_for_request(directory: &Path) -> PathBuf {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let request = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.to_string_lossy().ends_with(".request.json"));
        if let Some(request) = request {
            return request;
        }
        assert!(Instant::now() < deadline, "the hook must write its request");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn both_gateway_executables_run_the_permission_hook() {
    for (name, executable) in [
        ("akra-gateway", env!("CARGO_BIN_EXE_akra-gateway")),
        ("akra", env!("CARGO_BIN_EXE_akra")),
    ] {
        let directory =
            std::env::temp_dir().join(format!("akra-permission-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut hook = Command::new(executable)
            .arg("claude-permission-request")
            .arg(&directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = hook.stdin.take().unwrap();
        stdin.write_all(REQUEST.as_bytes()).unwrap();
        drop(stdin);

        let request = wait_for_request(&directory);
        assert_eq!(std::fs::read_to_string(&request).unwrap(), REQUEST);
        let answer = request
            .to_string_lossy()
            .replace(".request.json", ".answer.json");
        let partial = directory.join("partial");
        std::fs::write(&partial, ANSWER).unwrap();
        std::fs::rename(partial, answer).unwrap();

        let output = hook.wait_with_output().unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(output.status.success(), "{name}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), ANSWER);
    }
}
