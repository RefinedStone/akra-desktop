use super::*;
use std::collections::BTreeSet;

/// Windows 의 명령줄은 32,767 자까지이다.
const PATHS_PER_COMMAND: usize = 64;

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
    incoming.push_str(&patch_paths(repo, &[&base, &index])?);
    let untracked = format!("{stash}^3");
    match run(repo, &["rev-parse", "--quiet", "--verify", &untracked])? {
        Ok(_) => incoming.push_str(&tree_paths(repo, &untracked)?),
        Err(error) if error.trim().is_empty() => {}
        Err(error) => bail!(error),
    }
    ensure_preserved(repo, &incoming)
}

/// `tree` 에 있고 index 에는 없는 파일이다. index 에 있는 파일은 무시된 파일이 아니다.
fn tree_paths(repo: &Path, tree: &str) -> Result<String> {
    read(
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

fn patch_paths(repo: &Path, revisions: &[&str]) -> Result<String> {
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
    read(repo, &args)
}

fn ensure_preserved(repo: &Path, incoming: &str) -> Result<()> {
    if incoming.is_empty() {
        return Ok(());
    }
    let root = read(repo, &["rev-parse", "--show-toplevel"])?;
    let root = Path::new(root.trim_end_matches(['\r', '\n']));
    // UTF-8 이 아닌 저장소 경로는 글로 읽으면 없는 폴더가 된다. 그러면 모든 자리가 비어 보인다.
    if !root.is_dir() {
        bail!("the repository folder cannot be read; ignored files cannot be protected");
    }
    // 무시된 파일을 모두 나열하면 큰 `node_modules` 에서 출력 한도를 넘는다. 들어올 자리만 묻는다.
    let occupied = incoming
        .split('\0')
        .filter_map(|path| occupied(root, path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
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
    for paths in occupied.chunks(PATHS_PER_COMMAND) {
        let pathspecs = paths
            .iter()
            .map(|path| {
                if path.contains(char::REPLACEMENT_CHARACTER) {
                    // 읽지 못한 바이트의 자리에는 어느 글자나 맞는다.
                    let pattern = path.replace(char::REPLACEMENT_CHARACTER, "?*");
                    return format!(":(top,glob){pattern}");
                }
                format!("{magic}{path}")
            })
            .collect::<Vec<_>>();
        let mut args = vec![
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
        ];
        args.extend(pathspecs.iter().map(String::as_str));
        if !read(repo, &args)?.is_empty() {
            bail!("an ignored file would be overwritten");
        }
    }
    Ok(())
}

/// `path` 를 쓰면 없어지는 것의 경로이다. 그 자리의 파일이나 폴더, 또는 상위 폴더 자리에 있는 파일이나 symlink 이다.
fn occupied<'path>(root: &Path, path: &'path str) -> Option<&'path str> {
    // UTF-8 이 아닌 이름은 이 글로 열 수 없다. git 에 바로 묻는다.
    if path.contains(char::REPLACEMENT_CHARACTER) {
        return Some(path);
    }
    let folders = path.match_indices('/').map(|(end, _)| &path[..end]);
    for folder in folders {
        match root.join(folder).symlink_metadata() {
            Ok(metadata) if metadata.is_dir() => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            _ => return Some(folder),
        }
    }
    match root.join(path).symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        _ => Some(path).filter(|path| !path.is_empty()),
    }
}
