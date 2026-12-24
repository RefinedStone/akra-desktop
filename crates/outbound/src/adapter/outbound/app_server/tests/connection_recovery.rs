//! 끊긴 연결 뒤의 복구를 로컬 가짜 app-server 로 확인한다. 실제 계정과 모델은 쓰지 않는다.
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use super::super::runtime::SharedAppServerRuntime;
use super::{AppServerConnectionConfig, AppServerExecutionPolicy, CodexAppServerAdapter};

struct FakeAppServer {
    adapter: CodexAppServerAdapter,
    script: PathBuf,
}

impl FakeAppServer {
    fn start(scenario: &str) -> Self {
        let program = if cfg!(windows) { "python" } else { "python3" };
        let interpreter = Command::new(program)
            .args(["-c", "import sys; print(sys.executable)"])
            .output()
            .unwrap();
        assert!(interpreter.status.success());
        let script = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-recovery-{}-{}.py",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::write(&script, super::fake_codex_script()).unwrap();
        let mut environment = vec![
            ("AKRA_FAKE_APP_SERVER_SCENARIO".into(), scenario.into()),
            (
                "AKRA_FAKE_APP_SERVER_MARKER".into(),
                script.with_extension("marker").into_os_string(),
            ),
            ("PYTHONIOENCODING".into(), "utf-8".into()),
        ];
        if let Some(path) = std::env::var_os("PATH") {
            environment.push(("PATH".into(), path));
        }
        let config = AppServerConnectionConfig::default()
            .with_test_process(
                String::from_utf8(interpreter.stdout).unwrap().trim(),
                environment,
            )
            .with_test_script(&script);
        Self {
            adapter: CodexAppServerAdapter::with_configs(
                "recovery",
                "fixture",
                config,
                AppServerExecutionPolicy::default(),
            ),
            script,
        }
    }
}

impl Drop for FakeAppServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.script.with_extension("marker"));
        let _ = std::fs::remove_file(&self.script);
    }
}

#[test]
fn a_failed_shared_connection_is_replaced_before_the_next_turn() {
    let fake = FakeAppServer::start("invalid_utf8_once");
    let mut runtime = SharedAppServerRuntime::default();
    runtime.ensure_connected(&fake.adapter).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.connection_mut().unwrap().is_alive().is_ok() {
        assert!(
            Instant::now() < deadline,
            "the bad line must fail the connection"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    runtime
        .ensure_connected(&fake.adapter)
        .expect("a failed connection must be replaced like an exited one");

    assert!(runtime.connection_mut().unwrap().is_alive().unwrap());
    let notices = runtime.take_notices();
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("connection failed")),
        "{notices:?}"
    );
}
