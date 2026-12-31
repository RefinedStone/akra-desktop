//! M5 (#4564): 원본 대화의 작업 폴더로 프로젝트 목록 만들기.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::db::SqlitePlanningAuthorityAdapter;
use super::db::sqlite_planning_authority_adapter::ListedRepositoryIdentity;
use crate::application::port::outbound::project_places_port::{
    FoundProject, FoundRepository, IdentityDoubt, ProjectPlacesPort,
};
use crate::application::port::outbound::thread_transcript_port::Talk;
use crate::domain::project_context::repository_address::RepositoryAddress;
use crate::domain::project_context::{Project, ProjectPlace};

/// 폴더가 많으면 git 을 실행하는 시간이 길다. 그래서 git 의 파일을 직접 읽는다.
pub struct ProjectPlacesAdapter;

impl ProjectPlacesPort for ProjectPlacesAdapter {
    fn projects(&self, talks: &[Talk]) -> Vec<FoundProject> {
        let folders = folders(talks);
        let mut found: Vec<(FoundProject, bool, &ListedRepositoryIdentity)> = Vec::new();
        let mut repositories: HashMap<&RepositoryAddress, BTreeSet<String>> = HashMap::new();
        let mut gone = Vec::new();
        for folder in &folders {
            let located = &folder.located;
            let place = located.place.clone();
            let id = project_id(&located.key);
            if located.kind == Kind::Repository {
                for address in &folder.addresses {
                    let same = repositories.entry(address).or_default();
                    same.insert(id.clone());
                }
            }
            let index = found.iter().position(|it| it.0.project.id == id);
            let index = index.unwrap_or_else(|| {
                let project = Project {
                    id,
                    name: String::new(),
                    aliases: Vec::new(),
                    places: Vec::new(),
                    locked: false,
                    generation: 0,
                };
                let project = FoundProject {
                    project,
                    folders: Vec::new(),
                    old_ids: Vec::new(),
                    candidates: None,
                    doubt: None,
                };
                found.push((project, false, &located.identity));
                found.len() - 1
            });
            if located.kind == Kind::Gone {
                gone.push((index, &folder.addresses));
            }
            let (known, stand_in, _) = &mut found[index];
            known.folders.push(folder.cwd.to_owned());
            let old_id = located.old_key.as_deref().map(project_id);
            let old_id = old_id.filter(|id| !known.old_ids.contains(id));
            known.old_ids.extend(old_id);
            let project = &mut known.project;
            // 대표 checkout 을 알게 되면 대신 적은 git 폴더를 지운다. 폴더의 순서가 답을 바꾸지 않는다.
            if *stand_in && !located.stand_in {
                project.places.clear();
            }
            if project.places.is_empty() {
                project.name = name(&place);
                project.places.push(place);
                *stand_in = located.stand_in;
            } else if !located.stand_in && !project.places.contains(&place) {
                // 통째로 복사한 저장소는 식별자가 같고 경로가 다르다.
                project.places.push(place);
            }
        }
        // 한 자리로 모인 폴더의 주소를 모두 견준다. 폴더의 순서가 답을 바꾸지 않는다.
        for (index, addresses) in gone {
            let same = addresses.iter().filter_map(|it| repositories.get(it));
            let candidates = found[index].0.candidates.get_or_insert_default();
            candidates.extend(same.flatten().cloned());
        }
        let with_doubt = |(found, _, identity): (FoundProject, _, _)| FoundProject {
            doubt: doubt(&found.project, identity),
            ..found
        };
        found.into_iter().map(with_doubt).collect()
    }

    fn repository(&self, folder: &str) -> Option<FoundRepository> {
        let folder = Path::new(folder);
        if !folder.is_absolute() || is_remote(folder) {
            return None;
        }
        let (checkout, common_dir) = repository(&fs::canonicalize(folder).ok()?)?;
        // worktree 의 git 폴더에는 없다. `commondir` 을 읽지 못했으면 본래 저장소를 모른다.
        if !common_dir.join("objects").is_dir() {
            return None;
        }
        let identity = SqlitePlanningAuthorityAdapter::existing_repository_identity(&common_dir);
        let identity = identity.ok()?;
        let path = text(&main_folder(&common_dir));
        let keys = identity.iter().chain([&path]);
        Some(FoundRepository {
            ids: keys.map(|key| project_id(key)).collect(),
            place: repository_place(identity.clone(), &checkout),
        })
    }

    fn identify(&self, folder: &str) -> Option<ProjectPlace> {
        // 읽을 수 있는 저장소에만 만든다.
        self.repository(folder)?;
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(folder).ok()?;
        let place = self.repository(folder)?.place;
        matches!(place, ProjectPlace::Repository { .. }).then_some(place)
    }
}

/// 잊은 프로젝트도 id 는 남는다. 그래서 경로를 그대로 쓰지 않는다.
pub(super) fn project_id(key: &str) -> String {
    format!("project-{:x}", Sha256::digest(key))
}

/// `project` 는 경로만 보고 만들었다.
fn doubt(project: &Project, identity: &ListedRepositoryIdentity) -> Option<IdentityDoubt> {
    let repository_id = match identity {
        ListedRepositoryIdentity::Shared(repository_id) => repository_id,
        ListedRepositoryIdentity::Invalid => return Some(IdentityDoubt::Invalid),
        ListedRepositoryIdentity::Missing | ListedRepositoryIdentity::Private(_) => return None,
    };
    let place = |place| repository_place(Some(repository_id.clone()), Path::new(path_of(place)));
    Some(IdentityDoubt::Shared(Project {
        id: project_id(repository_id),
        places: project.places.iter().map(place).collect(),
        ..project.clone()
    }))
}

/// 끊긴 네트워크의 폴더는 오래 기다리게 한다. Windows 가 아니면 경로로 알 수 없다.
fn is_remote(folder: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;
        let Some(Component::Prefix(prefix)) = folder.components().next() else {
            return true;
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return true;
        };
        let root = [letter, b':', b'\\', 0].map(u16::from);
        // SAFETY: `root` 는 0 으로 끝나고 부르는 동안 남아 있다.
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
    }
    #[cfg(not(windows))]
    {
        let _ = folder;
        false
    }
}

struct Folder<'a> {
    cwd: &'a str,
    located: Located,
    /// 이 폴더의 대화에 적힌 원격 주소이다. 주소를 바꾼 저장소이면 여럿이다.
    addresses: HashSet<&'a RepositoryAddress>,
}

/// 처음 나온 순서의 폴더이다.
fn folders(talks: &[Talk]) -> Vec<Folder<'_>> {
    let mut folders: Vec<Folder<'_>> = Vec::new();
    let mut known = HashMap::new();
    for talk in talks.iter().filter(|talk| !talk.cwd.is_empty()) {
        let index = *known.entry(&*talk.cwd).or_insert_with(|| {
            folders.push(Folder {
                cwd: &talk.cwd,
                located: locate(Path::new(&talk.cwd)),
                addresses: HashSet::new(),
            });
            folders.len() - 1
        });
        folders[index].addresses.extend(&talk.repository);
    }
    folders
}

fn path_of(place: &ProjectPlace) -> &str {
    match place {
        ProjectPlace::Repository { workspace, .. } => workspace,
        ProjectPlace::Folder { path } => path,
    }
}

fn name(place: &ProjectPlace) -> String {
    let path = path_of(place);
    let name = Path::new(path).file_name().and_then(|name| name.to_str());
    name.map(|name| name.strip_suffix(".git").unwrap_or(name))
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_owned()
}

struct Located {
    /// 같은 프로젝트이면 같은 값이다.
    key: String,
    /// 식별자가 있는 저장소에 식별자가 없던 때의 값이다.
    old_key: Option<String>,
    place: ProjectPlace,
    /// 대표 checkout 을 알 수 없어 공통 git 폴더를 적었다. bare 저장소이거나, git 폴더를 따로 둔 저장소의 worktree 이다.
    /// git 은 뒤의 것의 대표 checkout 을 기록하지 않는다.
    stand_in: bool,
    kind: Kind,
    identity: ListedRepositoryIdentity,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 남아 있는 폴더이고, 읽을 수 있는 저장소의 안이다.
    Repository,
    /// 주소를 쓰지 않는 나머지이다. 읽지 못한 저장소, 저장소 안의 없어진 폴더이다. 뒤의 것은 다른 저장소의 worktree 였을 수
    /// 있어 그 주소가 바깥 저장소의 것이 아니다.
    Other,
    /// 상위 폴더까지 저장소가 아니거나, 지워진 저장소를 가리키는 `.git` 파일이 있다. 대화에 주소가 적혀 있으면 그때는 저장소였다:
    /// 지운 worktree 이다. 폴더가 남아 있을 수 있다. Windows 의 git 은 열린 파일이 있는 worktree 의 폴더를 다 지우지 못한다.
    Gone,
}

fn locate(folder: &Path) -> Located {
    // 상대 경로를 읽으면 이 프로세스의 폴더에서 찾게 된다.
    if !folder.is_absolute() {
        return folder_place(folder, folder);
    }
    let folder = real(folder);
    let Some(top) = folder.ancestors().find(|folder| is_top(folder)) else {
        return Located {
            kind: Kind::Gone,
            ..folder_place(&folder, &folder)
        };
    };
    let top = real(top);
    let Some((checkout, common_dir)) = repository(&top) else {
        let pointer = line(&top.join(".git"));
        let git_dir = pointer
            .as_deref()
            .and_then(|it| it.strip_prefix("gitdir: "));
        let is_removed = git_dir.is_some_and(|git_dir| is_missing(&top.join(git_dir)));
        return Located {
            kind: if is_removed { Kind::Gone } else { Kind::Other },
            ..folder_place(&top, &top)
        };
    };
    // 믿을 수 없는 식별자로는 묶지 않는다. 경로가 남으므로 다음에 읽었을 때 이을 수 있다.
    let identity = SqlitePlanningAuthorityAdapter::repository_identity_for_list(&common_dir);
    let by_path = folder_place(&main_folder(&common_dir), &checkout);
    let located = match &identity {
        ListedRepositoryIdentity::Private(repository_id) => Located {
            key: repository_id.clone(),
            old_key: Some(by_path.key),
            place: repository_place(Some(repository_id.clone()), &checkout),
            ..by_path
        },
        _ => by_path,
    };
    Located {
        identity,
        stand_in: checkout == common_dir,
        kind: if is_missing(&folder) {
            Kind::Other
        } else {
            Kind::Repository
        },
        ..located
    }
}

fn repository_place(repository_id: Option<String>, checkout: &Path) -> ProjectPlace {
    let path = text(checkout);
    match repository_id {
        Some(repository_id) => ProjectPlace::Repository {
            repository_id,
            workspace: path,
        },
        None => ProjectPlace::Folder { path },
    }
}

fn folder_place(key: &Path, path: &Path) -> Located {
    Located {
        key: text(key),
        old_key: None,
        place: repository_place(None, path),
        stand_in: false,
        kind: Kind::Other,
        identity: ListedRepositoryIdentity::Missing,
    }
}

/// 저장소가 시작하는 폴더이다. 읽지 못하는 `.git` 도 그렇다: 그 안의 대화를 상위 저장소에 섞지 않는다. 빈 `.git` 폴더는
/// git 처럼 지나간다.
fn is_top(folder: &Path) -> bool {
    let dot_git = folder.join(".git");
    let passed = is_missing(&dot_git) || dot_git.is_dir() && is_missing(&dot_git.join("HEAD"));
    let is_git_folder = || {
        let mut names = ["HEAD", "objects", "refs"].iter();
        names.all(|name| folder.join(name).exists())
    };
    !passed || is_git_folder()
}

fn is_missing(path: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    fs::symlink_metadata(path).is_err_and(|error| matches!(error.kind(), NotFound | NotADirectory))
}

/// 대표 checkout 과 공통 git 폴더이다. 읽지 못하면 없다.
fn repository(top: &Path) -> Option<(PathBuf, PathBuf)> {
    let git_dir = git_dir(top)?;
    // `commondir` 은 linked worktree 에만 있다.
    if let Some(common_dir) = line(&git_dir.join("commondir")) {
        let common_dir = fs::canonicalize(git_dir.join(common_dir)).ok()?;
        return Some((main_folder(&common_dir), common_dir));
    }
    let checkout = if git_dir == top {
        main_folder(top)
    } else {
        top.to_path_buf()
    };
    Some((checkout, git_dir))
}

/// 공통 git 폴더를 쓰는 바로 위의 checkout 이다. 없으면 git 폴더 자체이다.
fn main_folder(common_dir: &Path) -> PathBuf {
    common_dir
        .parent()
        .filter(|parent| git_dir(parent).as_deref() == Some(common_dir))
        .unwrap_or(common_dir)
        .to_path_buf()
}

fn git_dir(top: &Path) -> Option<PathBuf> {
    let dot_git = top.join(".git");
    let git_dir = match line(&dot_git) {
        Some(pointer) => top.join(pointer.strip_prefix("gitdir: ")?),
        None if dot_git.is_dir() => dot_git,
        None => top.to_path_buf(),
    };
    // 지워진 저장소를 가리키는 `.git` 은 저장소가 아니다.
    git_dir
        .join("HEAD")
        .exists()
        .then(|| fs::canonicalize(git_dir).ok())?
}

fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 경로 한 줄만 든 git 의 파일을 읽는다.
fn line(path: &Path) -> Option<String> {
    // 보통 파일이 아니면 (pipe) 여는 일이 끝나지 않을 수 있다.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    let mut file = File::open(path).ok()?.take(4096);
    file.read_to_string(&mut text).ok()?;
    Some(text.trim_end_matches(['\r', '\n']).to_owned())
}

fn text(path: &Path) -> String {
    // 원본에 적힌 경로와 모양을 맞춘다. canonicalize 는 앞에 `\\?\` 를 붙인다.
    #[cfg(windows)]
    let path = &crate::trusted_executable::windows_process_argument_path(path)
        .map_or_else(|_| path.to_path_buf(), PathBuf::from);
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests;
