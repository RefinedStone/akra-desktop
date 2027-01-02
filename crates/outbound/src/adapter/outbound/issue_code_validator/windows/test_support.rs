//! 시험 실행 파일을 다시 부르는 검증기이다.
use crate::application::port::outbound::issue_code_validator_runner_port::IssueCodeValidatorRunRequest;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

pub struct Fixture {
    pub root: PathBuf,
    pub image: PathBuf,
    digest: String,
}

impl Fixture {
    pub fn create() -> Self {
        Self::with_source(include_str!("native_fixture.rs"))
    }
    fn with_source(content: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "akra-validator-test-{:032x}",
            rand::random::<u128>()
        ));
        fs::create_dir(&root).unwrap();
        let mut fixture = Self {
            image: root.join("fixture.exe"),
            root,
            digest: String::new(),
        };
        let root = &fixture.root;
        let source = root.join("fixture.rs");
        let image = root.join("fixture.exe");
        fs::write(&source, content).unwrap();
        let mut compiler = Command::new("rustc");
        compiler.args([
            "--edition=2024",
            "-C",
            "opt-level=1",
            "-C",
            "debuginfo=0",
            "-C",
            "target-feature=+crt-static",
            "-C",
            "panic=abort",
        ]);
        let output = compiler
            .arg(&source)
            .arg("-o")
            .arg(&image)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "native fixture compiler: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let digest = format!("{:x}", Sha256::digest(fs::read(&image).unwrap()));
        fixture.digest = digest;
        fixture
    }
    pub fn request(&self, input: &str) -> IssueCodeValidatorRunRequest {
        IssueCodeValidatorRunRequest {
            command: self.image.to_str().unwrap().to_owned(),
            sha256: self.digest.clone(),
            timeout: Duration::from_secs(3),
            input_json: input.to_owned(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
