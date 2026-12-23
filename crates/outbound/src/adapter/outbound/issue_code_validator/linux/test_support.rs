//! 검증 명령 하나를 쓴 비공개 작업 폴더이다.
//! Native capability evidence; an unavailable namespace is a failure, never a skip.
use super::*;

pub fn fixture(script: &str) -> (Workspace, IssueCodeValidatorRunRequest) {
    assert!(
        program().is_some(),
        "native Linux sandbox prerequisites unavailable"
    );
    let workspace = Workspace::create().unwrap();
    let source = workspace.0.join("source");
    fs::write(&source, script).unwrap();
    let request = IssueCodeValidatorRunRequest {
        command: source.to_string_lossy().into_owned(),
        sha256: format!("{:x}", Sha256::digest(script)),
        timeout: Duration::from_secs(10),
        input_json: r###"{"schemaVersion":1,"target":"publish","title":"Title","body":"## Steps\n\n[masked-1]"}"###.into(),
    };
    (workspace, request)
}
