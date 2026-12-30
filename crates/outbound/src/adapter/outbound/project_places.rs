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
        let mut found: Vec<FoundProject> = Vec::new();
        let mut seen = HashSet::new();
        for folder in folders {
            if folder.is_empty() || !seen.insert(folder) {
                continue;
            }
            let (key, place) = locate(Path::new(folder));
            // 잊은 프로젝트도 id 는 남는다. 그래서 경로를 그대로 쓰지 않는다.
            let id = format!("project-{:x}", Sha256::digest(key));
            let index = found.iter().position(|known| known.project.id == id);
            let index = index.unwrap_or_else(|| {
                found.push(FoundProject {
                    project: Project {
                        id,
                        name: name(&place),
                        aliases: Vec::new(),
                        places: Vec::new(),
                        locked: false,
                        generation: 0,
                    },
                    folders: Vec::new(),
                });
                found.len() - 1
            });
            let known = &mut found[index];
            // 통째로 복사한 저장소는 식별자가 같고 경로가 다르다.
            if !known.project.places.contains(&place) {
                known.project.places.push(place);
            }
            known.folders.push(folder.clone());
        }
        found
    }
}

fn name(place: &ProjectPlace) -> String {
    let (ProjectPlace::Repository {
        workspace: path, ..
    }
    | ProjectPlace::Folder { path }) = place;
    let name = Path::new(path).file_name().and_then(|name| name.to_str());
    name.map(|name| name.strip_suffix(".git").unwrap_or(name))
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_owned()
}

/// 같은 프로젝트이면 같은 값과, 폴더가 속한 자리이다.
fn locate(folder: &Path) -> (String, ProjectPlace) {
    // 상대 경로를 읽으면 이 프로세스의 폴더에서 찾게 된다.
    if !folder.is_absolute() {
        return folder_place(folder, folder);
    }
    let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let Some((checkout, common_dir)) = repository(&folder) else {
        return folder_place(&folder, &folder);
    };
    // 읽지 못한 식별자는 없는 것으로 본다. 경로가 남으므로 다음에 읽었을 때 이을 수 있다.
    match SqlitePlanningAuthorityAdapter::existing_repository_identity(&common_dir) {
        Ok(Some(repository_id)) => {
            let workspace = text(&checkout);
            let place = ProjectPlace::Repository {
                repository_id: repository_id.clone(),
                workspace,
            };
            (repository_id, place)
        }
        _ => folder_place(&main_folder(&common_dir), &checkout),
    }
}

fn folder_place(key: &Path, path: &Path) -> (String, ProjectPlace) {
    (text(key), ProjectPlace::Folder { path: text(path) })
}

/// 가장 가까운 저장소의 대표 checkout 과 공통 git 폴더이다.
fn repository(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let (checkout, git_dir) = folder
        .ancestors()
        .find_map(|checkout| Some((checkout, git_dir(checkout)?)))?;
    // `commondir` 은 linked worktree 에만 있다.
    let Some(common_dir) = line(&git_dir.join("commondir")) else {
        return Some((fs::canonicalize(checkout).ok()?, git_dir));
    };
    let common_dir = fs::canonicalize(git_dir.join(common_dir)).ok()?;
    Some((main_folder(&common_dir), common_dir))
}

/// 공통 git 폴더를 쓰는 바로 위의 checkout 이다. 없으면 (bare 저장소) git 폴더 자체이다.
fn main_folder(common_dir: &Path) -> PathBuf {
    common_dir
        .parent()
        .filter(|parent| git_dir(parent).as_deref() == Some(common_dir))
        .unwrap_or(common_dir)
        .to_path_buf()
}

fn git_dir(checkout: &Path) -> Option<PathBuf> {
    let dot_git = checkout.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        checkout.join(line(&dot_git)?.strip_prefix("gitdir: ")?)
    };
    // 비어 있는 `.git` 과, 지워진 저장소를 가리키는 `.git` 은 저장소가 아니다.
    git_dir
        .join("HEAD")
        .exists()
        .then(|| fs::canonicalize(git_dir).ok())?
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
