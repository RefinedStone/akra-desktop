//! V3 은 목록에서 지목한 한 프로젝트의 원래 checkout 만 연다 (#4642).
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use crate::adapter::outbound::github::repository::GithubRepository;
use crate::adapter::outbound::project_places::ProjectPlacesAdapter;
use crate::application::port::inbound::project_context_port::ProjectContextPort;
use crate::application::port::outbound::akra_work_project_port::{
    AkraWorkProjectPort, RepositoryIssue as Issue,
};
use crate::application::port::outbound::github_automation_port::{
    AKRA_GITHUB_PUSH_REMOTE_CONFIG_KEY, AKRA_GITHUB_PUSH_REMOTE_ENV_VAR,
    credential_redacted_canonical_github_push_url, parse_github_repository_identity,
    resolve_github_push_remote_name_strict,
};
use crate::application::port::outbound::project_places_port::ProjectPlacesPort;
use crate::domain::akra_work::{WorkRepository, speech::ProjectKey};
use crate::domain::project_context::{
    LocalRepositoryId, Project, ProjectPlace, repository_address::RepositoryAddress,
};
use crate::{git_subprocess, subprocess};

use super::{ProjectContext, repository, repository_issue, work_repository};

pub(super) struct Projects {
    pub context: Arc<ProjectContext>,
    pub home: PathBuf,
}

impl AkraWorkProjectPort for Projects {
    fn lock_changes(&self) -> u64 {
        self.context.lock_changes()
    }

    fn local(&self, key: &ProjectKey) -> Result<(String, String, String), Issue> {
        let before = self.lock_changes();
        let project = self.selected(key, true)?;
        if project.locked {
            return Err(Issue::ProjectUnavailable);
        }
        let checkout = original(&project)?;
        let root = Path::new(&checkout.root);
        let name = target(root)?;
        let branch = local_branch(root)?;
        if before != self.lock_changes() || project != self.selected(key, true)? {
            return Err(Issue::Changed);
        }
        Ok((name, checkout.root, branch))
    }

    fn resolve(
        &self,
        key: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), Issue> {
        let before = self.lock_changes();
        let project = self.selected(key, false)?;
        let found = resolve_selected(&project, expected, |origin| {
            repository::read_repository(&self.home, origin).map_err(repository_issue)
        })?;
        // GitHub 을 기다리는 동안 잊거나 잠갔을 수 있다. 맥락을 끈 뒤에도 쓰지 않는다.
        if self.selected(key, false)? != project || self.lock_changes() != before {
            return Err(Issue::ProjectUnavailable);
        }
        Ok(found)
    }
}

impl Projects {
    fn selected(&self, key: &ProjectKey, read_only: bool) -> Result<Project, Issue> {
        if !self.context.status().is_ok_and(|s| s.enabled) {
            return Err(Issue::ProjectUnavailable);
        }
        // Local progress/guard checks must not queue collection of other talks.
        // Resolution for a new work retains the ordinary catalogue read.
        let known = if read_only {
            self.context.known_for_display()
        } else {
            self.context.known()
        };
        known
            .map_err(|_| Issue::ProjectUnavailable)?
            .into_iter()
            .find(|p| p.id == key.id && p.generation == key.generation)
            .ok_or(Issue::ProjectUnavailable)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Checkout {
    root: String,
    local: Option<LocalRepositoryId>,
}

fn place_path(place: &ProjectPlace) -> &str {
    match place {
        ProjectPlace::Repository { workspace, .. } => workspace,
        ProjectPlace::Folder { path } => path,
    }
}

/// 목록의 경로를 첫 번째 것부터 시도하지 않는다. git 공용 폴더의 대표 checkout 이
/// 자기 자신인 것만 남기고, 같은 곳을 가리키는 junction 과 경로 표기를 하나로 센다.
fn original(project: &Project) -> Result<Checkout, Issue> {
    let mut chosen = None;
    let mut missing = Issue::NoFolder;
    for place in &project.places {
        let path = place_path(place);
        let Some(found) = ProjectPlacesAdapter.repository(path) else {
            if Path::new(path).is_absolute() && Path::new(path).exists() {
                missing = Issue::NotGit;
            }
            // 표지를 알던 원본을 잃었을 때 같은 이름의 다른 폴더로 바꿔치기하지 않는다.
            if matches!(place, ProjectPlace::Repository { .. }) {
                return Err(missing);
            }
            continue;
        };
        let root = place_path(&found.place);
        let real = std::fs::canonicalize(root).map_err(|_| Issue::NoFolder)?;
        if std::fs::canonicalize(path).ok().as_ref() != Some(&real) || !real.join(".git").exists() {
            continue; // 딸린 worktree, slot 또는 bare 저장소
        }
        let local = match &found.place {
            ProjectPlace::Repository { repository_id, .. } => Some(repository_id.clone()),
            ProjectPlace::Folder { .. } => None,
        };
        if let ProjectPlace::Repository { repository_id, .. } = place
            && local.as_ref() != Some(repository_id)
        {
            return Err(Issue::Changed);
        }
        #[cfg(windows)]
        let root = git_folder(root, &real)?;
        #[cfg(not(windows))]
        let root = root.to_owned();
        let checkout = Checkout { root, local };
        if chosen.as_ref().is_some_and(|other| other != &checkout) {
            return Err(Issue::Ambiguous);
        }
        chosen = Some(checkout);
    }
    chosen.ok_or(missing)
}

/// Git for Windows 는 core.longpaths 가 켜져도 긴 경로로 chdir 하지 못한다.
/// Windows 가 돌려준 짧은 이름이 같은 원본을 여는 경우에만 인자로 쓴다.
#[cfg(windows)]
fn git_folder(root: &str, real: &Path) -> Result<String, Issue> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    if root.encode_utf16().count() < 260 {
        return Ok(root.into());
    }
    let input: Vec<_> = real.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: input is NUL-terminated and a null buffer requests the length.
    let size = unsafe { GetShortPathNameW(input.as_ptr(), std::ptr::null_mut(), 0) };
    if size == 0 {
        return Err(Issue::NoFolder);
    }
    let mut buffer = vec![0; size as usize];
    // SAFETY: the output buffer has the exact number of UTF-16 units requested above.
    let n = unsafe { GetShortPathNameW(input.as_ptr(), buffer.as_mut_ptr(), size) };
    if n == 0 || n >= size {
        return Err(Issue::NoFolder);
    }
    let short = String::from_utf16(&buffer[..n as usize]).map_err(|_| Issue::NoFolder)?;
    let short = short.strip_prefix(r"\\?\").unwrap_or(&short);
    if short.encode_utf16().count() >= 260
        || std::fs::canonicalize(short).ok().as_deref() != Some(real)
    {
        return Err(Issue::NoFolder);
    }
    Ok(short.into())
}

/// 읽는 origin, origin 의 모든 push URL, 배달용 push 대상이 하나임을 확인한다.
/// 원격의 원문이나 git 의 진단에는 인증 정보가 있을 수 있어 밖으로 보내지 않는다.
fn target(root: &Path) -> Result<String, Issue> {
    let origin = remote(root, "origin", false)?;
    let push = remote(root, "origin", true)?;
    let delivery = delivery_remote(root)?;
    if !origin.eq_ignore_ascii_case(&push)
        || (delivery != "origin" && !origin.eq_ignore_ascii_case(&remote(root, &delivery, true)?))
    {
        return Err(Issue::Changed);
    }
    Ok(origin)
}

// Git for Windows 는 짧은 이름으로 실행해도 현재 폴더를 긴 이름으로 다시 풀어 버린다.
// 작업 폴더를 바꾸지 않고, 검증한 원본의 git 디렉터리와 작업 폴더를 둘 다 고정한다.
fn run_git(root: &Path, args: &[&str]) -> Result<std::process::Output, Issue> {
    let mut git = git_subprocess::command(["-c", "core.longpaths=true", "--git-dir"]);
    git.arg(root.join(".git"))
        .arg("--work-tree")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    subprocess::command_output_with_timeout(
        &mut git,
        "git read remote",
        subprocess::configured_subprocess_timeout(),
    )
    .map_err(|_| Issue::NotGitHub)
}

/// Explicit project configuration has the same priority as work_repository.
/// A local symbolic origin/HEAD is evidence of the last known default branch;
/// no remote lookup or guessed dev/main is permitted in a read-only check.
fn local_branch(root: &Path) -> Result<String, Issue> {
    let config =
        super::current_process_config_for_workspace(root).map_err(|_| Issue::BranchUnreadable)?;
    branch_from_local_ref(root, config.and_then(super::chosen_branch))
}

fn branch_from_local_ref(root: &Path, configured: Option<String>) -> Result<String, Issue> {
    if let Some(branch) = configured {
        return Ok(branch);
    }
    let read = run_git(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .map_err(|_| Issue::BranchUnreadable)?;
    if !read.status.success() {
        return Err(Issue::BranchUnreadable);
    }
    let reference = std::str::from_utf8(&read.stdout)
        .map_err(|_| Issue::BranchUnreadable)?
        .trim_end_matches(['\r', '\n']);
    let branch = reference
        .strip_prefix("refs/remotes/origin/")
        .filter(|branch| !branch.is_empty() && *branch != "HEAD")
        .ok_or(Issue::BranchUnreadable)?;
    Ok(branch.to_owned())
}

fn delivery_remote(root: &Path) -> Result<String, Issue> {
    if let Some(config) =
        super::current_process_config_for_workspace(root).map_err(|_| Issue::BranchUnreadable)?
    {
        return Ok(config.config.github.push_remote.clone());
    }
    let read = run_git(
        root,
        &["config", "--get", AKRA_GITHUB_PUSH_REMOTE_CONFIG_KEY],
    )?;
    let configured = match read.status.code() {
        Some(0) => Some(
            std::str::from_utf8(&read.stdout)
                .map_err(|_| Issue::NotGitHub)?
                .trim(),
        ),
        Some(1) => None,
        _ => return Err(Issue::NotGitHub),
    };
    let env = std::env::var(AKRA_GITHUB_PUSH_REMOTE_ENV_VAR).ok();
    resolve_github_push_remote_name_strict(env.as_deref(), configured).map_err(|_| Issue::NotGitHub)
}

fn remote(root: &Path, name: &str, push: bool) -> Result<String, Issue> {
    let mut args = vec!["remote", "get-url", "--all"];
    if push {
        args.push("--push");
    }
    args.extend(["--", name]);
    let read = run_git(root, &args)?;
    let raw = std::str::from_utf8(&read.stdout).map_err(|_| Issue::NotGitHub)?;
    let url = raw.strip_suffix('\n').ok_or(Issue::NotGitHub)?;
    let url = url.strip_suffix('\r').unwrap_or(url);
    if !read.status.success()
        || url.contains(['?', '#'])
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(Issue::NotGitHub);
    }
    let canonical = credential_redacted_canonical_github_push_url(url).ok_or(Issue::NotGitHub)?;
    let name = parse_github_repository_identity(&canonical).ok_or(Issue::NotGitHub)?;
    if RepositoryAddress::parse(url) != RepositoryAddress::parse(&canonical) {
        return Err(Issue::NotGitHub);
    }
    Ok(name)
}

fn resolve_selected(
    project: &Project,
    expected: Option<&WorkRepository>,
    github: impl FnOnce(&str) -> Result<GithubRepository, Issue>,
) -> Result<(String, WorkRepository), Issue> {
    let checkout = original(project)?;
    if expected.is_some_and(|r| r.workspace.0 != checkout.root) {
        return Err(Issue::Changed);
    }
    let root = Path::new(&checkout.root);
    let origin = target(root)?;
    let remote = github(&origin)?;
    if original(project)? != checkout || target(root)? != origin {
        return Err(Issue::Changed);
    }
    let (name, found) = work_repository(checkout.root, remote)?;
    // GitHub 의 이름은 바뀔 수 있다. 폴더, 브랜치와 GitHub 의 고유 id 만 견준다.
    if expected.is_some_and(|known| known != &found) {
        return Err(Issue::Changed);
    }
    Ok((name, found))
}

#[cfg(test)]
mod tests;
