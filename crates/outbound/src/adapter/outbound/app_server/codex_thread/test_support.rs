//! 정해진 응답을 하는 가짜 Codex 실행 파일과, 그것을 여는 backend 이다.
use super::*;

#[cfg(unix)]
pub struct Fixture(pub(super) IsolatedDirectory);

#[cfg(unix)]
impl Fixture {
    pub fn new(scenario: &str) -> Self {
        let directory = IsolatedDirectory::create().unwrap();
        // This fixture is executed by its shebang, including from a Windows checkout in WSL.
        let fixture = include_str!("fixture.py")
            .replace("\r\n", "\n")
            .replace("D2_SCENARIO", scenario);
        let config = match scenario {
            "user_mcp" => Some("[mcp_servers.user_server]\ncommand = 'x'\n"),
            "user_mcp_bad_name" => Some("[mcp_servers.'user.server']\ncommand = 'x'\n"),
            _ => None,
        };
        if let Some(config) = config {
            fs::write(directory.root.join("config.toml"), config).unwrap();
        }
        crate::test_utils::write_executable_script(&directory.root, "codex-fixture", &fixture);
        Self(directory)
    }
    pub fn backend(&self) -> CodexThreadBackend {
        CodexThreadBackend {
            fixture: Some(self.0.root.join("codex-fixture")),
            ..CodexThreadBackend::default()
        }
    }
    pub fn driver(&self) -> CodexThreadDriver {
        CodexThreadDriver::fixture(self.0.root.join("codex-fixture"))
    }

    pub fn set_specialist_answer(&self, answer: &Value) {
        fs::write(self.0.root.join("answer.json"), answer.to_string()).unwrap();
    }

    pub fn specialist_params(&self) -> (Value, Value) {
        let read =
            |name| serde_json::from_slice(&fs::read(self.0.root.join(name)).unwrap()).unwrap();
        (read("thread.json"), read("turn.json"))
    }

    /// `held_thread` 가 멈춰 둔 `thread/start` 에 답하게 한다.
    pub fn release(&self) {
        fs::write(self.0.root.join("release"), "").unwrap();
    }

    pub fn calls(&self) -> String {
        fs::read_to_string(self.0.root.join("calls")).unwrap_or_default()
    }
}
