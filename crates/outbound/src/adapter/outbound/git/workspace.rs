//! 작업 트리의 상태를 읽고 저장소를 고친다 (plan 27 G3). 이 저장소에서 사용자 저장소를 고치는 git 명령은 이 파일에만
//! 있다: `update-ref` (백업 ref, 브랜치 이동), `reset --keep`, `switch`.
//!
//! 이 파일의 git 은 `git_subprocess` 의 git 이다. 그 git 은 저장소 설정만 읽는다. 사용자 설정(`~/.gitconfig`)과
//! 시스템 설정은 읽지 않고, hook 을 끈다. 그 위에 이 파일이 지키는 규칙:
//!
//! - 저장소 설정이 프로그램을 실행하면 (필터, `core.worktree`, `diff.external` 등) 거절한다. 판정은
//!   `git_execution_guard` 의 것이다.
//! - 필터 프로그램은 실행되지 않는다. 사용자 설정의 필터(`git lfs install` 이 쓰는 것)를 이 git 은 읽지 않고, 저장소
//!   설정의 필터는 위에서 거절한다. 그런데 필터 없이 체크아웃하면 필터를 쓰는 파일의 내용이 틀린다 (LFS 는 포인터
//!   파일이 된다). 그래서 `.gitattributes` 가 필터를 쓰는 저장소는 거절한다.
//! - 서브모듈로 내려가지 않는다 (`submodule.recurse=false`). 서브모듈의 설정과 속성은 보지 않았다.
//! - 줄 끝 설정은 사용자의 것을 쓴다. Git for Windows 는 `core.autocrlf=true` 를 시스템 설정에 둔다. 그 값을 모르면
//!   사용자의 git 이 CRLF 로 쓴 파일이 모두 "수정됨"으로 보이고, 체크아웃이 LF 로 쓴다. 그래서 줄 끝 키 둘만 사용자
//!   설정과 시스템 설정에서 읽어 명령에 준다. 순서는 git 과 같다: 저장소 설정, 사용자 설정, 시스템 설정.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};

use crate::application::port::outbound::git_workspace_port::{
    GitResetReceipt, GitWorkspaceCondition, GitWorkspacePort,
};
use crate::domain::git_operation::GitOperationImpact;
use crate::{git_execution_guard, git_subprocess, subprocess};

mod cherry_pick;
mod conversation_worktree;
mod ignored;
mod merge;
mod stash;

use super::progress_markers::IN_PROGRESS_MARKERS;

/// git 이 실패했을 때 올리는 글의 길이이다.
const FAILURE_TEXT_LIMIT: usize = 600;
/// `.gitattributes` 에서 필터를 정하는 글이다.
const FILTER_ATTRIBUTE: &str = "filter=";
/// 어느 작업 트리의 rebase 나 bisect 가 쓰는 브랜치를 적은 파일들이다. 작업 트리의 git 폴더 안에 있다.
const BRANCH_IN_USE_FILES: &[&str] = &[
    "rebase-merge/head-name",
    "rebase-apply/head-name",
    "BISECT_START",
];
/// 사용자 설정과 시스템 설정에서 읽어 오는 키와 받는 값이다. 값은 이 목록의 글만 명령에 준다.
const LINE_ENDING_KEYS: &[(&str, &[&str])] = &[
    ("core.autocrlf", &["true", "false", "input"]),
    ("core.eol", &["lf", "crlf", "native"]),
];
const LINE_ENDING_KEYS_REGEX: &str = "^core\\.(autocrlf|eol)$";
/// 저장소의 모든 폴더의 `.gitattributes` 이다.
const ATTRIBUTE_FILES_PATHSPEC: &str = ":(glob)**/.gitattributes";

pub struct GitWorkspaceAdapter;

impl GitWorkspacePort for GitWorkspaceAdapter {
    fn real_folder(&self, folder: &str) -> Option<String> {
        conversation_worktree::git_path(&std::fs::canonicalize(folder).ok()?).ok()
    }

    fn stash_snapshot(
        &self,
        cwd: &str,
    ) -> Result<crate::domain::git_operation::GitStashExpectation> {
        stash::snapshot(absolute(cwd)?)
    }
    fn save_stash(&self, cwd: &str, receipt: &str) -> Result<()> {
        stash::save(absolute(cwd)?, receipt)
    }
    fn apply_stash(&self, cwd: &str, source: &str, receipt: &str) -> Result<()> {
        stash::restore(absolute(cwd)?, source, receipt)
    }

    fn preview_merge(
        &self,
        cwd: &str,
        head: &str,
        source: &str,
    ) -> Result<crate::domain::git_operation::cherry_pick::PickPreview> {
        merge::preview(absolute(cwd)?, head, source)
    }
    fn merge(&self, cwd: &str, source: &str, receipt: &str) -> Result<()> {
        merge::start(absolute(cwd)?, source, receipt)
    }
    fn finish_merge(
        &self,
        cwd: &str,
        action: crate::domain::git_operation::cherry_pick::PickAction,
        receipt: &str,
    ) -> Result<()> {
        merge::finish(absolute(cwd)?, action, receipt)
    }
    fn merge_marker(&self, cwd: &str) -> Result<Option<String>> {
        merge::marker(absolute(cwd)?)
    }
    fn merge_completed(&self, cwd: &str, head: &str, source: &str, receipt: &str) -> Result<bool> {
        merge::completed(absolute(cwd)?, head, source, receipt)
    }

    fn preview_picks(
        &self,
        cwd: &str,
        head: &str,
        commits: &[String],
    ) -> Result<Vec<crate::domain::git_operation::cherry_pick::PickPreview>> {
        cherry_pick::preview(absolute(cwd)?, head, commits)
    }
    fn preview_ordered_picks(
        &self,
        cwd: &str,
        base: &str,
        commits: &[String],
    ) -> Result<Vec<crate::domain::git_operation::cherry_pick::PickPreview>> {
        cherry_pick::preview_in_order(absolute(cwd)?, base, commits.iter().map(String::as_str))
    }
    fn pick_one(&self, cwd: &str, commit: &str, receipt: &str) -> Result<()> {
        let repository = absolute(cwd)?;
        ignored::commit_patch(repository, commit)?;
        cherry_pick::apply(
            repository,
            &["cherry-pick", "--no-edit", "--no-gpg-sign", commit],
            receipt,
        )
    }
    fn finish_pick(
        &self,
        cwd: &str,
        action: crate::domain::git_operation::cherry_pick::PickAction,
        receipt: &str,
    ) -> Result<()> {
        use crate::domain::git_operation::cherry_pick::PickAction;
        let option = match action {
            PickAction::Continue => "--continue",
            PickAction::Skip => "--skip",
            PickAction::Abort => "--abort",
        };
        let repository = absolute(cwd)?;
        if action != PickAction::Continue {
            ignored::tree(repository, "HEAD")?;
        }
        cherry_pick::apply(repository, &["cherry-pick", option], receipt)
    }
    fn pick_marker(&self, cwd: &str) -> Result<Option<String>> {
        let dirs = GitDirs::read(absolute(cwd)?)?;
        if dirs.worktree.join("sequencer").exists() {
            bail!("another multi-commit sequencer owns this worktree");
        }
        match std::fs::read_to_string(dirs.worktree.join("CHERRY_PICK_HEAD")) {
            Ok(value) => Ok(Some(value.trim().to_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn pick_completed(&self, cwd: &str, parent: &str, receipt: &str) -> Result<bool> {
        let repo = absolute(cwd)?;
        let previous = read(
            repo,
            &[
                "show",
                "-s",
                "--format=%P",
                "--no-show-signature",
                "HEAD",
                "--",
            ],
        )?;
        let message = read(
            repo,
            &["reflog", "show", "-1", "--format=%gs", "HEAD", "--"],
        )?;
        Ok(previous.trim() == parent && message.starts_with(&format!("{receipt}: ")))
    }
    fn create_conversation_worktree(
        &self,
        repository_dir: &str,
        destination: &str,
        branch: &str,
        base_commit: &str,
    ) -> Result<()> {
        conversation_worktree::create(repository_dir, destination, branch, base_commit)
    }

    fn inspect_conversation_worktree(
        &self,
        repository_dir: &str,
        destination: &str,
    ) -> Result<
        Option<crate::application::port::outbound::git_workspace_port::GitConversationWorktree>,
    > {
        conversation_worktree::inspect(repository_dir, destination)
    }

    fn read_condition(&self, repository_dir: &str) -> Result<GitWorkspaceCondition> {
        let repository = absolute(repository_dir)?;
        if let Some(refusal) = configuration_refusal(repository) {
            return Ok(refused(refusal));
        }
        let overrides = CommandOverrides::read(repository)?;
        let dirs = GitDirs::read(repository)?;
        // 지금 커밋의 파일과 stage 한 파일을 본다. 대상 커밋의 파일은 고치는 명령이 실행 직전에 본다.
        for source in [Some("HEAD"), None] {
            if let Some(refusal) = filter_attribute_refusal(repository, &dirs, source)? {
                return Ok(refused(refusal));
            }
        }
        let status = read(
            repository,
            &overrides.with(&["status", "--porcelain=v1", "--untracked-files=no"]),
        )?;
        let operation_in_progress = IN_PROGRESS_MARKERS
            .iter()
            .find(|(marker, _)| dirs.worktree.join(marker).exists())
            .map(|(_, name)| (*name).to_string());
        Ok(GitWorkspaceCondition {
            refusal: None,
            tracked_changes: !status.trim().is_empty(),
            operation_in_progress,
            busy_branches: branches_in_use(&dirs.common),
        })
    }

    fn resolve_commit(&self, repository_dir: &str, commit: &str) -> Result<Option<String>> {
        let repository = absolute(repository_dir)?;
        let revision = format!("{commit}^{{commit}}");
        Ok(
            run(repository, &["rev-parse", "--verify", "--quiet", &revision])?
                .ok()
                .map(|line| line.trim().to_string())
                .filter(|line| !line.is_empty()),
        )
    }

    fn read_move_impact(
        &self,
        repository_dir: &str,
        branch: &str,
        from: &str,
        to: &str,
    ) -> Result<GitOperationImpact> {
        let repository = absolute(repository_dir)?;
        let exclude_branch = format!("--exclude={branch}");
        // `--not` 뒤의 것은 모두 빼는 쪽이다. 옮기는 브랜치는 아직 `from` 을 가리키므로 `--branches` 에서 뺀다.
        let unreachable = [
            "rev-list",
            "--count",
            from,
            "--not",
            to,
            exclude_branch.as_str(),
            "--branches",
            "--remotes",
            "--tags",
            "--",
        ];
        Ok(GitOperationImpact {
            dropped: count(
                repository,
                &["rev-list", "--count", from, "--not", to, "--"],
            )?,
            unreachable: count(repository, &unreachable)?,
            gained: count(
                repository,
                &["rev-list", "--count", to, "--not", from, "--"],
            )?,
        })
    }

    fn create_ref(&self, repository_dir: &str, full_ref: &str, commit: &str) -> Result<()> {
        let repository = absolute(repository_dir)?;
        require_full_ref(full_ref)?;
        // 빈 옛 값은 "이 ref 가 없어야 한다"는 뜻이다. ref 만 쓴다. 파일을 쓰지 않으므로 필터와 관계가 없다.
        read(
            repository,
            &["update-ref", "--no-deref", full_ref, commit, ""],
        )
        .map(|_| ())
    }

    fn release_backup(&self, cwd: &str, reference: &str, expected: &str) -> Result<()> {
        require_full_ref(reference)?;
        read(
            absolute(cwd)?,
            &["update-ref", "--no-deref", "-d", reference, expected],
        )
        .map(|_| ())
    }

    fn delete_ref(&self, repository_dir: &str, full_ref: &str) -> Result<()> {
        let repository = absolute(repository_dir)?;
        require_full_ref(full_ref)?;
        read(repository, &["update-ref", "--no-deref", "-d", full_ref]).map(|_| ())
    }

    fn reset_for_group(&self, cwd: &str, commit: &str, receipt: &str) -> Result<()> {
        cherry_pick::reset(absolute(cwd)?, commit, receipt)
    }
    fn reset_receipt(&self, cwd: &str, receipt: &str) -> Result<GitResetReceipt> {
        cherry_pick::reset_receipt(absolute(cwd)?, receipt)
    }
    fn reset_completed(&self, cwd: &str, old: &str, receipt: &str) -> Result<bool> {
        let repo = absolute(cwd)?;
        let previous = read(repo, &["rev-parse", "--verify", "HEAD@{1}"])?;
        let action = read(repo, &["reflog", "-1", "--format=%gs", "HEAD", "--"])?;
        Ok(previous.trim() == old
            && (action.trim() == receipt || action.starts_with(&format!("{receipt}: "))))
    }
    fn reset_to(&self, repository_dir: &str, commit: &str) -> Result<()> {
        ignored::tree(absolute(repository_dir)?, commit)?;
        write_files(repository_dir, commit, &["reset", "--keep", commit])
    }

    fn move_branch(&self, repository_dir: &str, branch: &str, to: &str, from: &str) -> Result<()> {
        let repository = absolute(repository_dir)?;
        let full_ref = format!("refs/heads/{branch}");
        read(
            repository,
            &["update-ref", "-m", "akra: move branch", &full_ref, to, from],
        )
        .map(|_| ())
    }

    fn switch_branch(&self, repository_dir: &str, branch: &str) -> Result<()> {
        let target = format!("refs/heads/{branch}");
        ignored::tree(absolute(repository_dir)?, &target)?;
        // `--no-guess` 는 같은 이름의 원격 브랜치로 새 브랜치를 만들지 않게 한다.
        write_files(repository_dir, &target, &["switch", "--no-guess", branch])
    }

    fn switch_detached(&self, repository_dir: &str, commit: &str) -> Result<()> {
        ignored::tree(absolute(repository_dir)?, commit)?;
        write_files(repository_dir, commit, &["switch", "--detach", commit])
    }
}

fn refused(refusal: String) -> GitWorkspaceCondition {
    GitWorkspaceCondition {
        refusal: Some(refusal),
        ..GitWorkspaceCondition::default()
    }
}

/// 저장소 설정이 프로그램을 실행하면 그 이유이다. 검사를 하지 못한 때도 이유로 본다: 모르는 저장소는 고치지 않는다.
fn configuration_refusal(repository: &Path) -> Option<String> {
    git_execution_guard::ensure_host_git_execution_config_safe(repository)
        .err()
        .map(|error| format!("{error:#}"))
}

/// 작업 트리의 파일을 읽거나 쓰는 명령에 주는 `-c` 인자들이다: 서브모듈로 내려가지 않고, 사용자의 줄 끝 설정을 쓴다.
struct CommandOverrides(Vec<String>);

impl CommandOverrides {
    fn read(repository: &Path) -> Result<Self> {
        let mut overrides = vec!["-c".to_string(), "submodule.recurse=false".to_string()];
        // 찾지 못하면 git 은 실패(1)와 빈 출력으로 답한다.
        let listed = |scope: &str, user_configuration: bool| -> Result<String> {
            let args = ["config", scope, "--get-regexp", LINE_ENDING_KEYS_REGEX];
            let mut command = git_subprocess::command(args);
            if user_configuration {
                // `git_subprocess` 는 사용자 설정 파일을 가린다. 이 읽기 하나만 그 파일을 본다. 키 둘의 값만 읽고,
                // 값은 `LINE_ENDING_KEYS` 의 글일 때만 쓴다. `--global` 은 그 파일의 include 를 따라가지 않는다.
                command.env_remove("GIT_CONFIG_GLOBAL");
            }
            Ok(output_of(repository, command)?.unwrap_or_default())
        };
        overrides.extend(line_ending_overrides(&[
            &listed("--local", false)?,
            &listed("--global", true)?,
            &listed("--system", false)?,
        ]));
        Ok(Self(overrides))
    }

    /// 커밋 작성에 필요한 신원 값만 되살린다. 전역 설정 파일 전체나 실행 설정은 쓰기 명령에 노출하지 않는다.
    fn read_for_commit(repository: &Path) -> Result<Self> {
        let mut overrides = Self::read(repository)?;
        let local = identity_config(repository, "--local")?;
        let user = identity_config(repository, "--global")?;
        let system = identity_config(repository, "--system")?;
        for key in [
            "user.name",
            "user.email",
            "committer.name",
            "committer.email",
        ] {
            if local.contains_key(key) {
                continue;
            }
            if let Some(value) = user.get(key).or_else(|| system.get(key)) {
                overrides
                    .0
                    .extend(["-c".to_owned(), format!("{key}={value}")]);
            }
        }
        Ok(overrides)
    }

    /// `-c` 를 붙인 명령의 인자이다. `-c` 는 하위 명령 앞에 온다.
    fn with<'args>(&'args self, args: &[&'args str]) -> Vec<&'args str> {
        self.0
            .iter()
            .map(String::as_str)
            .chain(args.iter().copied())
            .collect()
    }
}

fn identity_config(
    repository: &Path,
    scope: &str,
) -> Result<std::collections::BTreeMap<String, String>> {
    let mut command = git_subprocess::command([
        "config",
        scope,
        "--no-includes",
        "--null",
        "--get-regexp",
        r"^(user|committer)\.(name|email)$",
    ]);
    if scope == "--global" {
        command.env_remove("GIT_CONFIG_GLOBAL");
    }
    command
        .current_dir(repository)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = subprocess::command_output(&mut command, "git commit identity")?;
    if output.status.code() == Some(1) && output.stdout.is_empty() {
        return Ok(Default::default());
    }
    if !output.status.success() {
        bail!("cannot read Git commit identity from {scope} configuration");
    }
    let listing = String::from_utf8(output.stdout).context("Git commit identity is not UTF-8")?;
    listing
        .split_terminator('\0')
        .map(|entry| {
            let (key, value) = entry
                .split_once('\n')
                .context("invalid Git identity configuration")?;
            Ok((key.to_ascii_lowercase(), value.to_owned()))
        })
        .collect()
}

/// 줄 끝 값을 주는 `-c` 인자들이다. `listings` 는 저장소 설정, 사용자 설정, 시스템 설정의 `git config --get-regexp`
/// 출력이다. 이 순서로 이긴다. 저장소 설정에 있는 키는 주지 않는다: 이 git 이 이미 읽는다.
fn line_ending_overrides(listings: &[&str; 3]) -> Vec<String> {
    let value_of = |listing: &str, key: &str| -> Option<String> {
        listing
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.trim().to_ascii_lowercase())
            .next_back()
    };
    let [local, user, system] = listings;
    LINE_ENDING_KEYS
        .iter()
        .filter(|(key, _)| value_of(local, key).is_none())
        .filter_map(|(key, allowed)| {
            let value = value_of(user, key).or_else(|| value_of(system, key))?;
            allowed
                .contains(&value.as_str())
                .then(|| ["-c".to_string(), format!("{key}={value}")])
        })
        .flatten()
        .collect()
}

/// 어느 작업 트리의 끝나지 않은 rebase 나 bisect 가 쓰는 브랜치들이다. `common` 은 저장소의 git 폴더이다. 대표 작업
/// 트리의 표시는 그 폴더에, 연결된 작업 트리의 표시는 `worktrees/<이름>` 에 있다. 읽지 못한 폴더는 건너뛴다.
fn branches_in_use(common: &Path) -> Vec<String> {
    let mut git_dirs = vec![common.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(common.join("worktrees")) {
        git_dirs.extend(entries.flatten().map(|entry| entry.path()));
    }
    let mut branches: Vec<String> = git_dirs
        .iter()
        .flat_map(|git_dir| {
            BRANCH_IN_USE_FILES
                .iter()
                .map(move |file| git_dir.join(file))
        })
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .map(|name| {
            let name = name.trim();
            name.strip_prefix("refs/heads/").unwrap_or(name).to_string()
        })
        .filter(|name| !name.is_empty())
        .collect();
    branches.sort();
    branches.dedup();
    branches
}

/// `source` 의 파일이 필터를 쓰면 거절하는 이유이다. `source` 는 커밋이나 ref 이고, `None` 은 stage 한 파일이다.
/// `.gitattributes` 의 글만 본다. git 의 속성 계산을 하지 않는다: 필터를 끄는 줄(`-filter`)만 있는 저장소는
/// 거절하지 않고, 필터를 켜는 줄이 하나라도 있으면 그 줄이 어느 파일에도 맞지 않아도 거절한다.
fn filter_attribute_refusal(
    repository: &Path,
    dirs: &GitDirs,
    source: Option<&str>,
) -> Result<Option<String>> {
    // 속성은 저장소의 git 폴더의 `info/attributes` 에도 둘 수 있다.
    let local =
        std::fs::read_to_string(dirs.common.join("info").join("attributes")).unwrap_or_default();
    if local.contains(FILTER_ATTRIBUTE) {
        return Ok(Some(filter_refusal("info/attributes")));
    }
    let mut args = vec![
        "grep",
        "--no-textconv",
        "-I",
        "-l",
        "-F",
        "-e",
        FILTER_ATTRIBUTE,
    ];
    args.push(source.unwrap_or("--cached"));
    args.extend(["--", ATTRIBUTE_FILES_PATHSPEC]);
    // 찾으면 0, 없으면 1 과 빈 출력이다. 오류는 글이 있다.
    match run(repository, &args)? {
        Ok(found) if found.trim().is_empty() => Ok(None),
        Ok(found) => Ok(Some(filter_refusal(found.lines().next().unwrap_or("")))),
        Err(reason) if reason.is_empty() => Ok(None),
        Err(reason) => bail!("git grep failed: {reason}"),
    }
}

fn filter_refusal(place: &str) -> String {
    format!(
        "files in this repository use a content filter such as Git LFS (`{place}`); Akra does not run filters, so use git in a terminal"
    )
}

fn absolute(repository_dir: &str) -> Result<&Path> {
    let repository = Path::new(repository_dir);
    if !repository.is_absolute() {
        bail!("the repository folder must be an absolute path");
    }
    Ok(repository)
}

fn require_full_ref(full_ref: &str) -> Result<()> {
    if !full_ref.starts_with("refs/") {
        bail!("the ref name must start with `refs/`");
    }
    Ok(())
}

/// 저장소의 git 폴더 둘이다.
struct GitDirs {
    /// 이 작업 트리의 git 폴더이다. 연결된 작업 트리는 `.git/worktrees/<이름>` 이다. 끝나지 않은 작업의 표시는
    /// 여기에 있다.
    worktree: PathBuf,
    /// 모든 작업 트리가 함께 쓰는 git 폴더이다. `info/attributes` 는 여기에 있다.
    common: PathBuf,
}

impl GitDirs {
    fn read(repository: &Path) -> Result<Self> {
        let printed = read(repository, &["rev-parse", "--git-dir", "--git-common-dir"])?;
        let mut lines = printed.lines().map(|line| {
            let path = PathBuf::from(line.trim());
            if path.is_absolute() {
                path
            } else {
                repository.join(path)
            }
        });
        match (lines.next(), lines.next()) {
            (Some(worktree), Some(common)) => Ok(Self { worktree, common }),
            _ => bail!("git rev-parse did not print the git folders"),
        }
    }
}

fn count(repository: &Path, args: &[&str]) -> Result<usize> {
    read(repository, args)?
        .trim()
        .parse()
        .context("git rev-list --count printed something that is not a number")
}

/// 작업 트리의 파일을 쓰는 명령이다. 설정과 `target` 의 파일을 실행 직전에 다시 본다: 계획 뒤에 설정이 바뀌었을 수
/// 있고, 대상 커밋만 필터를 쓸 수 있다.
fn write_files(repository_dir: &str, target: &str, args: &[&str]) -> Result<()> {
    let repository = absolute(repository_dir)?;
    if let Some(refusal) = configuration_refusal(repository) {
        bail!(refusal);
    }
    let overrides = CommandOverrides::read(repository)?;
    let dirs = GitDirs::read(repository)?;
    if let Some(refusal) = filter_attribute_refusal(repository, &dirs, Some(target))? {
        bail!(refusal);
    }
    read(repository, &overrides.with(args)).map(|_| ())
}

/// 실패하면 안 되는 명령의 출력이다.
fn read(repository: &Path, args: &[&str]) -> Result<String> {
    let name = args
        .iter()
        .find(|arg| !arg.starts_with('-') && !arg.contains('='))
        .copied()
        .unwrap_or("command");
    run(repository, args)?.map_err(|reason| anyhow::anyhow!("git {name} failed: {reason}"))
}

/// 명령이 성공하면 `Ok(출력)` 이고, 실패하면 `Err(git 이 쓴 오류)` 이다. 실행하지 못하면 바깥 오류이다.
fn run(repository: &Path, args: &[&str]) -> Result<std::result::Result<String, String>> {
    output_of(repository, git_subprocess::command(args.iter().copied()))
}

fn output_of(
    repository: &Path,
    command: std::process::Command,
) -> Result<std::result::Result<String, String>> {
    let output = raw_output_of(repository, command)?;
    Ok(output.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

fn raw_output_of(
    repository: &Path,
    mut command: std::process::Command,
) -> Result<std::result::Result<Vec<u8>, String>> {
    command
        .current_dir(repository)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = subprocess::command_output(&mut command, "git workspace")
        .with_context(|| format!("failed to run git in `{}`", repository.display()))?;
    if output.status.success() {
        return Ok(Ok(output.stdout));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason: String = stderr.trim().chars().take(FAILURE_TEXT_LIMIT).collect();
    Ok(Err(reason))
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
