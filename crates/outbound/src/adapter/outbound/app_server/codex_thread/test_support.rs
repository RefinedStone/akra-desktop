//! 정해진 응답을 하는 가짜 Codex 실행 파일과, 그것을 여는 backend 이다.
use super::*;

#[cfg(unix)]
pub struct Fixture(pub(super) IsolatedDirectory);

#[cfg(unix)]
impl Fixture {
    pub fn new(scenario: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let directory = IsolatedDirectory::create().unwrap();
        let path = directory.root.join("codex-fixture");
        // This fixture is executed by its shebang, including from a Windows checkout in WSL.
        let fixture = include_str!("fixture.py")
            .replace("\r\n", "\n")
            .replace("D2_SCENARIO", scenario);
        fs::write(&path, fixture).unwrap();
        let config = match scenario {
            "user_mcp" => Some("[mcp_servers.user_server]\ncommand = 'x'\n"),
            "user_mcp_bad_name" => Some("[mcp_servers.'user.server']\ncommand = 'x'\n"),
            _ => None,
        };
        if let Some(config) = config {
            fs::write(directory.root.join("config.toml"), config).unwrap();
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(directory)
    }
    pub fn backend(&self) -> CodexThreadBackend {
        CodexThreadBackend {
            fixture: Some(self.0.root.join("codex-fixture")),
        }
    }
    pub fn driver(&self) -> CodexThreadDriver {
        CodexThreadDriver::fixture(self.0.root.join("codex-fixture"))
    }

    pub fn calls(&self) -> String {
        fs::read_to_string(self.0.root.join("calls")).unwrap_or_default()
    }
}
