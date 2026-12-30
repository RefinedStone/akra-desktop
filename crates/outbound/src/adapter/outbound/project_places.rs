//! M5 (#4564): 원본 대화의 작업 폴더로 프로젝트 목록 만들기.
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::db::SqlitePlanningAuthorityAdapter;
use crate::application::port::outbound::project_places_port::{FoundProject, ProjectPlacesPort};
use crate::domain::project_context::{Project, ProjectPlace};

/// 폴더가 많으면 git 을 실행하는 시간이 길다. 그래서 git 의 파일을 직접 읽는다.
pub struct ProjectPlacesAdapter;

impl ProjectPlacesPort for ProjectPlacesAdapter {
    fn projects(&self, folders: &[String]) -> Vec<FoundProject> {
        let mut found: Vec<(FoundProject, bool)> = Vec::new();
        let mut seen = HashSet::new();
        for folder in folders {
            if folder.is_empty() || !seen.insert(folder) {
                continue;
            }
            let located = locate(Path::new(folder));
            // 잊은 프로젝트도 id 는 남는다. 그래서 경로를 그대로 쓰지 않는다.
            let id = format!("project-{:x}", Sha256::digest(located.key));
            let index = found.iter().position(|(known, _)| known.project.id == id);
            let index = index.unwrap_or_else(|| {
                let project = Project {
                    id,
                    name: String::new(),
                    aliases: Vec::new(),
                    places: Vec::new(),
                    locked: false,
                    generation: 0,
                };
                let folders = Vec::new();
                found.push((FoundProject { project, folders }, false));
                found.len() - 1
            });
            let (known, stand_in) = &mut found[index];
            known.folders.push(folder.clone());
            let project = &mut known.project;
            // 대표 checkout 을 알게 되면 대신 적은 git 폴더를 지운다. 폴더의 순서가 답을 바꾸지 않는다.
            if *stand_in && !located.stand_in {
                project.places.clear();
            }
            if project.places.is_empty() {
                project.name = name(&located.place);
                project.places.push(located.place);
                *stand_in = located.stand_in;
            } else if !located.stand_in && !project.places.contains(&located.place) {
                // 통째로 복사한 저장소는 식별자가 같고 경로가 다르다.
                project.places.push(located.place);
            }
        }
        found.into_iter().map(|(found, _)| found).collect()
    }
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
    place: ProjectPlace,
    /// 대표 checkout 을 알 수 없어 공통 git 폴더를 적었다. bare 저장소이거나, git 폴더를 따로 둔 저장소의 worktree 이다.
    /// git 은 뒤의 것의 대표 checkout 을 기록하지 않는다.
    stand_in: bool,
}

fn locate(folder: &Path) -> Located {
    // 상대 경로를 읽으면 이 프로세스의 폴더에서 찾게 된다.
    if !folder.is_absolute() {
        return folder_place(folder, folder);
    }
    let folder = real(folder);
    let Some(top) = folder.ancestors().find(|folder| is_top(folder)) else {
        return folder_place(&folder, &folder);
    };
    let top = real(top);
    let Some((checkout, common_dir)) = repository(&top) else {
        return folder_place(&top, &top);
    };
    // 읽지 못한 식별자는 없는 것으로 본다. 경로가 남으므로 다음에 읽었을 때 이을 수 있다.
    let identity = SqlitePlanningAuthorityAdapter::existing_repository_identity(&common_dir);
    let located = match identity {
        Ok(Some(repository_id)) => Located {
            key: repository_id.clone(),
            place: ProjectPlace::Repository {
                repository_id,
                workspace: text(&checkout),
            },
            stand_in: false,
        },
        _ => folder_place(&main_folder(&common_dir), &checkout),
    };
    Located {
        stand_in: checkout == common_dir,
        ..located
    }
}

fn folder_place(key: &Path, path: &Path) -> Located {
    Located {
        key: text(key),
        place: ProjectPlace::Folder { path: text(path) },
        stand_in: false,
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
