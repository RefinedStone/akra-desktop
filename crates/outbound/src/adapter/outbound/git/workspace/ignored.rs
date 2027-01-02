use super::*;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};

/// Windows 의 명령줄은 32,767 자까지이다. 경로의 바이트 수는 그 글자 수보다 작지 않다.
pub(super) const PATHSPEC_BYTES_PER_COMMAND: usize = 16 * 1024;

pub(super) fn tree(repo: &Path, tree: &str) -> Result<()> {
    let incoming = tree_paths(repo, tree)?;
    ensure_preserved(repo, &incoming)
}

pub(super) fn commit_patch(repo: &Path, commit: &str) -> Result<()> {
    let incoming = patch_paths(repo, &[commit])?;
    ensure_preserved(repo, &incoming)
}

pub(super) fn stash_patch(repo: &Path, stash: &str) -> Result<()> {
    let base = format!("{stash}^1");
    let index = format!("{stash}^2");
    let mut incoming = patch_paths(repo, &[&base, stash])?;
    incoming.extend(patch_paths(repo, &[&base, &index])?);
    let untracked = format!("{stash}^3");
    match run(repo, &["rev-parse", "--quiet", "--verify", &untracked])? {
        Ok(_) => incoming.extend(tree_paths(repo, &untracked)?),
        Err(error) if error.trim().is_empty() => {}
        Err(error) => bail!(error),
    }
    ensure_preserved(repo, &incoming)
}

/// `tree` 에 있고 index 에는 없는 파일이다. index 에 있는 파일은 무시된 파일이 아니다.
fn tree_paths(repo: &Path, tree: &str) -> Result<Vec<u8>> {
    read_bytes(
        repo,
        &[
            "diff-index",
            "--cached",
            "-R",
            "--no-relative",
            "--no-renames",
            "--diff-filter=A",
            "--name-only",
            "-z",
            tree,
            "--",
        ],
    )
}

fn patch_paths(repo: &Path, revisions: &[&str]) -> Result<Vec<u8>> {
    let mut args = vec![
        "diff-tree",
        "--root",
        "--no-commit-id",
        "--no-relative",
        "--no-renames",
        "--diff-filter=AMT",
        "-r",
        "--name-only",
        "-z",
    ];
    args.extend_from_slice(revisions);
    args.push("--");
    read_bytes(repo, &args)
}

fn ensure_preserved(repo: &Path, incoming: &[u8]) -> Result<()> {
    if incoming.is_empty() {
        return Ok(());
    }
    let root = read_bytes(repo, &["rev-parse", "--show-toplevel"])?;
    let root = PathBuf::from(native_path(root.strip_suffix(b"\n").unwrap_or(&root))?);
    // 저장소 폴더를 찾지 못하면 모든 자리가 비어 보인다.
    if !root.is_dir() {
        bail!("the repository folder cannot be read; ignored files cannot be protected");
    }
    // 무시된 파일을 모두 나열하면 큰 `node_modules` 에서 출력 한도를 넘는다. 들어올 자리만 묻는다.
    let mut occupied = BTreeSet::new();
    for path in incoming.split(|byte| *byte == 0) {
        occupied.extend(occupied_place(&root, path)?);
    }
    if occupied.is_empty() {
        return Ok(());
    }
    let ignore_case = cfg!(windows)
        || run(repo, &["config", "--type=bool", "--get", "core.ignoreCase"])?
            .is_ok_and(|value| value.trim() == "true");
    let magic = if ignore_case {
        ":(top,literal,icase)"
    } else {
        ":(top,literal)"
    };
    let pathspecs = occupied.into_iter().map(|path| {
        let mut pathspec = OsString::from(magic);
        pathspec.push(path);
        pathspec
    });
    for pathspecs in command_batches(pathspecs) {
        let mut args = [
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
        ]
        .map(OsString::from)
        .to_vec();
        args.extend(pathspecs);
        if !read_bytes(repo, &args)?.is_empty() {
            bail!("an ignored file would be overwritten");
        }
    }
    Ok(())
}

/// 명령 하나에 넣을 만큼씩 나눈다. 따옴표와 빈칸으로 3 자를 더 센다.
pub(super) fn command_batches(pathspecs: impl Iterator<Item = OsString>) -> Vec<Vec<OsString>> {
    let mut batches = Vec::<Vec<OsString>>::new();
    let mut bytes = PATHSPEC_BYTES_PER_COMMAND;
    for pathspec in pathspecs {
        let length = pathspec.len() + 3;
        if bytes + length > PATHSPEC_BYTES_PER_COMMAND {
            batches.push(Vec::new());
            bytes = 0;
        }
        bytes += length;
        batches.last_mut().expect("a batch exists").push(pathspec);
    }
    batches
}

/// `path` 를 쓰면 없어지는 것의 경로이다. 그 자리의 파일이나 폴더, 또는 상위 폴더 자리에 있는 파일이나 symlink 이다.
fn occupied_place(root: &Path, path: &[u8]) -> Result<Option<OsString>> {
    if path.is_empty() {
        return Ok(None);
    }
    let folders = path
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'/')
        .map(|(end, _)| &path[..end]);
    for folder in folders {
        let folder = native_path(folder)?;
        match root.join(&folder).symlink_metadata() {
            Ok(metadata) if metadata.is_dir() => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            _ => return Ok(Some(folder)),
        }
    }
    let path = native_path(path)?;
    match root.join(&path).symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Ok(Some(path)),
    }
}

/// git 이 쓴 경로이다. 글로 바꾸면 UTF-8 이 아닌 이름이 다른 이름이 된다.
#[cfg(unix)]
fn native_path(bytes: &[u8]) -> Result<OsString> {
    use std::os::unix::ffi::OsStrExt;
    Ok(OsStr::from_bytes(bytes).to_owned())
}

#[cfg(not(unix))]
fn native_path(bytes: &[u8]) -> Result<OsString> {
    let path = std::str::from_utf8(bytes).context("git printed a path that is not UTF-8")?;
    Ok(path.into())
}

fn read_bytes(repo: &Path, args: &[impl AsRef<OsStr>]) -> Result<Vec<u8>> {
    raw_output_of(repo, git_subprocess::command(args))?
        .map_err(|reason| anyhow::anyhow!("git failed while it looked for ignored files: {reason}"))
}
