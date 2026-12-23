//! 이 시험은 서비스를 쓰지 않고 이 module 의 내부 함수를 부르므로 outbound 에 둔다. 저장소는 원격 없이 만든다.
use super::super::*;
use crate::test_utils::git_command;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::mpsc;

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
}

impl Fixture {
    fn new(commit: bool) -> Self {
        let root = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-issue-form-ref-{}-{commit}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let remote = root.join("remote.git");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.name", "Form Fixture"]);
        git(&repo, &["config", "user.email", "fixture@example.invalid"]);
        fs::write(repo.join("README.md"), "base\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "base"]);
        git(&root, &["init", "--bare", "-q", remote.to_str().unwrap()]);
        git(
            &repo,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&repo, &["push", "-q", "origin", "main"]);
        Self { root, repo }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn git(directory: &Path, args: &[&str]) {
    let output = git_command()
        .args(args)
        .current_dir(directory)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
}

struct PreparedRefTransaction {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl PreparedRefTransaction {
    fn new(repository: &IssueFormRepository, reference: &str, next: &str, expected: &str) -> Self {
        let mut child = repository_command(repository, &["update-ref", "--no-deref", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut transaction = Self {
            child,
            input,
            output,
        };
        transaction.send(&format!(
            "start\nupdate {reference} {next} {expected}\nprepare"
        ));
        assert_eq!(transaction.reply(), "start: ok");
        assert_eq!(transaction.reply(), "prepare: ok");
        transaction
    }

    fn send(&mut self, command: &str) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{command}").unwrap();
        input.flush().unwrap();
    }

    fn reply(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        line.trim().to_owned()
    }

    fn finish(mut self, commit: bool) {
        let command = if commit { "commit" } else { "abort" };
        self.send(command);
        assert_eq!(self.reply(), format!("{command}: ok"));
        drop(self.input.take());
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for PreparedRefTransaction {
    fn drop(&mut self) {
        drop(self.input.take());
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn ref_cas_waits_for_prepared_git_transaction_without_overwriting_its_winner() {
    for commit in [false, true] {
        let fixture = Fixture::new(commit);
        let repository = GitIssueFormRepositoryAdapter::new()
            .inspect(fixture.repo.to_str().unwrap(), "main")
            .unwrap();
        let reference = IssueFormTarget {
            repository: "acme/widgets".to_owned(),
            push_remote: "origin".to_owned(),
            push_url: "https://github.com/acme/widgets.git".to_owned(),
            base_branch: "main".to_owned(),
            asset_sha256: format!("{:x}", Sha256::digest(b"form asset")),
        }
        .journal_ref();
        let old = git_line(
            &repository,
            &["hash-object", "-w", "--stdin"],
            Some(b"initial journal"),
        )
        .unwrap();
        let winner = git_line(
            &repository,
            &["hash-object", "-w", "--stdin"],
            Some(b"competing journal"),
        )
        .unwrap();
        let next = git_line(
            &repository,
            &["hash-object", "-w", "--stdin"],
            Some(b"candidate journal"),
        )
        .unwrap();
        git_success(&repository, &["update-ref", &reference, &old], None).unwrap();
        let transaction = PreparedRefTransaction::new(&repository, &reference, &winner, &old);
        let (started_tx, started_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();

        std::thread::scope(|scope| {
            scope.spawn(|| {
                started_tx.send(()).unwrap();
                result_tx
                    .send(cas_ref(&repository, &reference, &next, Some(&old)))
                    .unwrap();
            });
            started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let early = result_rx.recv_timeout(Duration::from_millis(300));
            // End the real Git transaction even when the old implementation fails early.
            transaction.finish(commit);
            assert!(
                matches!(early, Err(mpsc::RecvTimeoutError::Timeout)),
                "CAS must wait for the prepared transaction, got {early:?}"
            );
            assert_eq!(
                result_rx
                    .recv_timeout(Duration::from_secs(6))
                    .unwrap()
                    .unwrap(),
                !commit
            );
        });

        assert_eq!(
            read_ref(&repository, &reference).unwrap().as_deref(),
            Some(if commit {
                winner.as_str()
            } else {
                next.as_str()
            })
        );
    }
}
