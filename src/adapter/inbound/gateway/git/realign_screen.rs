//! Real Electron + real Git service. Only the conversation list is replayed.
//! The remote step uses the real G5 operator against a disposable bare origin.
use super::*;
use crate::adapter::outbound::filesystem::git_operation_journal::GitOperationJournalAdapter;
use crate::adapter::outbound::github::automation::protected_push::GitOperatorRepositoryAdapter;
use crate::application::port::inbound::git_operator_port::{GitOperatorPort, GitProtectionChange};
use crate::application::service::git_operator::GitOperatorService;
use crate::composition::production::{build_git_graph, build_git_operations};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
#[ignore = "requires a built Desktop and Electron; run the realign_graph_screen fixture explicitly"]
fn realign_graph_screen() {
    let root = crate::test_utils::platform_safe_temp_dir()
        .join(format!("akra-group-screen-{}", rand::random::<u64>()));
    let repo = root.join("repo");
    let journal = root.join("journal");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&journal).unwrap();
    let operator_journal = journal.clone();
    let operator = GitOperatorService::new(
        Arc::new(GitOperatorRepositoryAdapter),
        Arc::new(GitOperationJournalAdapter::new(move |_| {
            Ok(operator_journal.clone())
        })),
    );
    let ports = GitPorts {
        graph: build_git_graph(),
        operations: Some(build_git_operations(Arc::default(), move |_| {
            Ok(journal.clone())
        })),
    };
    let mut proc = Command::new("node")
        .args([
            "--experimental-strip-types",
            "--disable-warning=ExperimentalWarning",
            "--disable-warning=MODULE_TYPELESS_PACKAGE_JSON",
            "test/e2e/fixtures/realignGit.mjs",
        ])
        .arg(&root)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/desktop"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = proc.stdin.take().unwrap();
    for line in BufReader::new(proc.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if !line.starts_with('{') {
            eprintln!("{line}");
            continue;
        }
        let envelope: Value = serde_json::from_str(&line).unwrap();
        let cwd = envelope["params"]["cwd"].as_str().unwrap();
        assert_eq!(
            std::fs::canonicalize(cwd).unwrap(),
            std::fs::canonicalize(&repo).unwrap()
        );
        let method = envelope["method"].as_str().unwrap();
        let reply = if method == "akra/git/operator" {
            operator_reply(&operator, envelope["id"].clone(), &envelope["params"])
        } else {
            respond(&ports, envelope["id"].clone(), method, &line)
        };
        writeln!(input, "{reply}").unwrap();
        input.flush().unwrap();
    }
    let status = proc.wait().unwrap();
    std::fs::remove_dir_all(root).unwrap();
    assert!(status.success(), "Electron scenario failed: {status}");
}

/// Stands in for `akra git-operator`; this test is the operator who answers its native confirmation.
fn operator_reply(git: &dyn GitOperatorPort, id: Value, params: &Value) -> String {
    let cwd = params["cwd"].as_str().unwrap();
    let branch = params["branch"].as_str().unwrap_or_default();
    let edit = |change| {
        let seen = git.destination(cwd, "origin")?;
        git.edit(cwd, &seen, change).map(|()| String::new())
    };
    let result = match params["action"].as_str().unwrap() {
        "review" => edit(GitProtectionChange::Review),
        "add" => edit(GitProtectionChange::Add(branch.to_owned())),
        "remove" => edit(GitProtectionChange::Remove(branch.to_owned())),
        "group-preview" => git.plan(cwd, "origin", branch).map(|p| {
            json!({"url": p.destination.url, "branch": p.branch, "sha": p.remote_sha}).to_string()
        }),
        "group-publish" => git
            .group_publication(cwd, branch)
            .and_then(|plan| git.execute(cwd, &plan))
            .map(|()| "완료".to_owned()),
        action => panic!("unexpected operator action {action}"),
    };
    match result {
        Ok(text) => json!({"id": id, "result": text}).to_string(),
        Err(error) => json!({"id": id, "error": {"message": format!("{error:#}")}}).to_string(),
    }
}
