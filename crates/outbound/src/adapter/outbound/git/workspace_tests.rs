use super::*;
use crate::test_utils::git_command;

fn git(directory: &Path, args: &[&str]) {
    let status = git_command()
        .args(args)
        .current_dir(directory)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git should run");
    assert!(status.success(), "git {args:?} failed");
}

fn git_text(directory: &Path, args: &[&str]) -> String {
    let output = git_command()
        .args(args)
        .current_dir(directory)
        .output()
        .expect("git should run");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn temp_repository(label: &str) -> PathBuf {
    let directory = crate::test_utils::platform_safe_temp_dir()
        .join(format!("akra-git-workspace-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    git(&directory, &["init", "--quiet", "--initial-branch", "main"]);
    git(&directory, &["config", "user.name", "Akra Test"]);
    git(
        &directory,
        &["config", "user.email", "akra-test@example.com"],
    );
    directory
}

/// 파일 하나를 쓰고 커밋한다. 그 커밋의 sha 를 돌려준다.
fn commit_file(directory: &Path, name: &str, body: &str, subject: &str) -> String {
    std::fs::write(directory.join(name), body).unwrap();
    git(directory, &["add", name]);
    git(directory, &["commit", "--quiet", "-m", subject]);
    git_text(directory, &["rev-parse", "HEAD"])
}

#[test]
fn the_line_endings_of_the_user_reach_the_commands_in_the_order_of_git() {
    let system = "core.autocrlf true\ncore.eol CRLF\ncore.fscache true\n";
    assert_eq!(
        line_ending_overrides(&["", "", system]),
        ["-c", "core.autocrlf=true", "-c", "core.eol=crlf"]
    );
    // 사용자 설정이 시스템 설정을 이긴다.
    assert_eq!(
        line_ending_overrides(&["", "core.autocrlf false\n", system]),
        ["-c", "core.autocrlf=false", "-c", "core.eol=crlf"]
    );
    // 저장소 설정에 있는 키는 주지 않는다. 이 git 이 그 값을 이미 읽고, `-c` 는 그 값을 덮는다.
    assert_eq!(
        line_ending_overrides(&["core.autocrlf input\n", "core.autocrlf false\n", system]),
        ["-c", "core.eol=crlf"]
    );
    // 목록에 없는 값은 명령에 주지 않는다.
    assert!(line_ending_overrides(&["", "core.autocrlf yes; rm -rf\n", ""]).is_empty());
    assert!(line_ending_overrides(&["", "", ""]).is_empty());
}

#[test]
fn every_command_that_touches_files_stays_out_of_submodules() {
    let directory = temp_repository("overrides");
    commit_file(&directory, "a.txt", "one\n", "base");

    let overrides = CommandOverrides::read(&directory).unwrap();
    let args = overrides.with(&["switch", "--detach"]);

    // `-c` 는 하위 명령 앞에 온다. 줄 끝 값은 이 기기의 설정에 따라 그 사이에 올 수 있다.
    assert_eq!(args[..2], ["-c", "submodule.recurse=false"]);
    assert_eq!(args[args.len() - 2..], ["switch", "--detach"]);
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_checkout_never_overwrites_an_ignored_file() {
    let directory = temp_repository("switch-ignored");
    commit_file(&directory, ".gitignore", "local.env\n", "base");
    git(&directory, &["switch", "--quiet", "-c", "tracked"]);
    std::fs::write(directory.join("local.env"), "from the branch\n").unwrap();
    git(&directory, &["add", "--force", "local.env"]);
    git(&directory, &["commit", "--quiet", "-m", "track"]);
    let commit = git_text(&directory, &["rev-parse", "HEAD"]);
    git(&directory, &["switch", "--quiet", "main"]);
    std::fs::write(directory.join("local.env"), "my secret\n").unwrap();
    let path = directory.to_str().unwrap();

    for result in [
        GitWorkspaceAdapter.switch_branch(path, "tracked"),
        GitWorkspaceAdapter.switch_detached(path, &commit),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("ignored file would be overwritten"),
            "{error}"
        );
        assert_eq!(
            std::fs::read_to_string(directory.join("local.env")).unwrap(),
            "my secret\n"
        );
    }
    let _ = std::fs::remove_dir_all(&directory);
}
