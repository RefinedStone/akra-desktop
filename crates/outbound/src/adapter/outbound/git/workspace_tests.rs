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

/// 폴더와 파일의 자리가 바뀌어도 무시된 파일은 남는다. 겹치지 않는 무시된 파일은 이동을 막지 않는다.
#[test]
fn a_checkout_refuses_only_the_ignored_files_in_its_way() {
    let directory = temp_repository("switch-ignored-places");
    commit_file(&directory, ".gitignore", "local*\ncache/\n", "base");
    git(&directory, &["switch", "--quiet", "-c", "next"]);
    for path in [
        "local/tracked",
        "local-folder",
        "cache/tracked",
        "plain/new",
    ] {
        let path = directory.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "from the branch\n").unwrap();
    }
    git(&directory, &["add", "--force", "."]);
    git(&directory, &["commit", "--quiet", "-m", "next"]);
    git(&directory, &["switch", "--quiet", "main"]);
    let path = directory.to_str().unwrap();

    // 무시된 파일이 새 폴더의 자리에 있거나, 새 파일의 자리인 폴더 안에 있다.
    for mine in ["local", "local-folder/note", "cache/tracked"] {
        let file = directory.join(mine);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "mine\n").unwrap();
        let error = GitWorkspaceAdapter
            .switch_branch(path, "next")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("ignored file would be overwritten"),
            "{mine}: {error}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        std::fs::remove_file(&file).unwrap();
    }

    std::fs::remove_dir(directory.join("local-folder")).unwrap();
    std::fs::write(directory.join("cache/mine"), "mine\n").unwrap();
    GitWorkspaceAdapter.switch_branch(path, "next").unwrap();
    assert_eq!(
        std::fs::read_to_string(directory.join("cache/mine")).unwrap(),
        "mine\n"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[cfg(target_os = "linux")]
#[test]
fn a_checkout_protects_an_ignored_file_whose_name_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;

    // (브랜치의 파일, 그 자리에 있는 내 파일)
    for (tracked, mine) in [
        (&b"\xb0\xa1.local"[..], &b"\xb0\xa1.local"[..]),
        (b"[a]\xff.local", b"[a]\xff.local"),
        (b"\xff-cache/\xfe.local", b"\xff-cache/\xfe.local"),
        (b"cache/\xff.local", b"cache"),
        (b"\xffcache/\xff.local", b"\xffcache"),
    ] {
        let directory = temp_repository("switch-ignored-bytes");
        let at = |name: &[u8]| directory.join(std::ffi::OsStr::from_bytes(name));
        commit_file(&directory, ".gitignore", "*.local\n*cache\n", "base");
        git(&directory, &["switch", "--quiet", "-c", "next"]);
        std::fs::create_dir_all(at(tracked).parent().unwrap()).unwrap();
        std::fs::write(at(tracked), "from the branch\n").unwrap();
        git(&directory, &["add", "--force", "."]);
        git(&directory, &["commit", "--quiet", "-m", "next"]);
        git(&directory, &["switch", "--quiet", "main"]);
        std::fs::create_dir_all(at(mine).parent().unwrap()).unwrap();
        std::fs::write(at(mine), "mine\n").unwrap();

        let error = GitWorkspaceAdapter
            .switch_branch(directory.to_str().unwrap(), "next")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("ignored file would be overwritten"),
            "{tracked:?}: {error}"
        );
        assert_eq!(std::fs::read_to_string(at(mine)).unwrap(), "mine\n");
        let _ = std::fs::remove_dir_all(&directory);
    }
}

#[test]
fn a_question_about_many_long_paths_fits_in_the_windows_command_line() {
    let pathspecs = (0..200).map(|index| format!("{index}/{}", "d".repeat(600)).into());
    let batches = ignored::command_batches(pathspecs);

    assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 200);
    for batch in batches {
        let bytes = batch.iter().map(|path| path.len() + 3).sum::<usize>();
        assert!(bytes <= ignored::PATHSPEC_BYTES_PER_COMMAND, "{bytes}");
    }
    assert!(ignored::command_batches(std::iter::empty()).is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn a_checkout_protects_an_ignored_file_when_the_repository_path_is_not_utf8() {
    use std::os::unix::ffi::OsStringExt;

    let link = temp_repository("switch-path-bytes");
    commit_file(&link, ".gitignore", "*.local\n", "base");
    git(&link, &["switch", "--quiet", "-c", "next"]);
    std::fs::write(link.join("a.local"), "from the branch\n").unwrap();
    git(&link, &["add", "--force", "."]);
    git(&link, &["commit", "--quiet", "-m", "next"]);
    git(&link, &["switch", "--quiet", "main"]);
    std::fs::write(link.join("a.local"), "mine\n").unwrap();
    let mut name = link.clone().into_os_string().into_vec();
    name.push(0xff);
    let directory = PathBuf::from(std::ffi::OsString::from_vec(name));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::rename(&link, &directory).unwrap();
    std::os::unix::fs::symlink(&directory, &link).unwrap();

    let error = GitWorkspaceAdapter
        .switch_branch(link.to_str().unwrap(), "next")
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("ignored file would be overwritten"),
        "{error}"
    );
    assert_eq!(
        std::fs::read_to_string(directory.join("a.local")).unwrap(),
        "mine\n"
    );
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_dir_all(&directory);
}

/// macOS 의 경로는 1024 바이트까지라서, 같은 크기의 목록에 파일이 훨씬 많이 필요하다.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_big_ignored_folder_does_not_stop_a_checkout() {
    let directory = temp_repository("switch-big-ignored");
    commit_file(&directory, ".gitignore", "cache/\n", "base");
    git(&directory, &["switch", "--quiet", "-c", "next"]);
    commit_file(&directory, "next.txt", "next\n", "next");
    git(&directory, &["switch", "--quiet", "main"]);
    let mut folder = directory.join("cache");
    folder.extend(std::iter::repeat_n("d".repeat(200), 17));
    std::fs::create_dir_all(&folder).unwrap();
    // 경로 하나가 3400 바이트를 넘으므로, 무시된 파일의 목록은 명령 출력의 한도인 16 MiB 보다 길다.
    for index in 0..5_000 {
        std::fs::File::create(folder.join(index.to_string())).unwrap();
    }

    GitWorkspaceAdapter
        .switch_branch(directory.to_str().unwrap(), "next")
        .unwrap();
    assert!(directory.join("next.txt").is_file());
    let _ = std::fs::remove_dir_all(&directory);
}

#[cfg(unix)]
#[test]
fn a_linked_folder_resolves_to_the_path_that_git_prints() {
    let directory = temp_repository("linked");
    let link = directory.with_extension("link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&directory, &link).unwrap();

    let real = GitWorkspaceAdapter.real_folder(link.to_str().unwrap());
    assert_eq!(
        real.as_deref(),
        Some(git_text(&directory, &["rev-parse", "--show-toplevel"]).as_str())
    );

    std::fs::remove_file(link).unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
