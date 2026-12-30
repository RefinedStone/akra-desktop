use std::time::SystemTime;

use super::*;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-project-places-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        crate::private_directory::ensure_private_directory(&root).unwrap();
        Self(root)
    }

    fn folder(&self, name: &str) -> String {
        let path = self.0.join(name);
        fs::create_dir_all(&path).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn git(&self, folder: &str, arguments: &[&str]) {
        let output = crate::test_utils::git_command()
            .current_dir(self.0.join(folder))
            .args(["-c", "core.hooksPath=", "-c", "commit.gpgSign=false"])
            .args(["-c", "user.name=Akra Test"])
            .args(["-c", "user.email=akra@example.invalid"])
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn repository(&self, name: &str) -> String {
        let path = self.folder(name);
        self.git(name, &["init", "--quiet"]);
        self.git(name, &["commit", "--quiet", "--allow-empty", "-m", "first"]);
        path
    }

    fn worktree(&self, repository: &str, name: &str) -> String {
        let path = self.0.join(name).to_str().unwrap().to_owned();
        self.git(
            repository,
            &["worktree", "add", "--quiet", "--detach", &path],
        );
        path
    }

    /// git 폴더 안까지 모든 파일의 경로, 바뀐 때, 내용이다.
    fn files(&self) -> Vec<(PathBuf, SystemTime, Vec<u8>)> {
        let mut files = Vec::new();
        let mut folders = vec![self.0.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                let metadata = entry.metadata().unwrap();
                let mut content = Vec::new();
                if metadata.is_dir() {
                    folders.push(entry.path());
                } else {
                    content = fs::read(entry.path()).unwrap();
                }
                files.push((entry.path(), metadata.modified().unwrap(), content));
            }
        }
        files.sort();
        files
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn projects(folders: &[&str]) -> Vec<FoundProject> {
    ProjectPlacesAdapter.projects(&folders.iter().map(|f| f.to_string()).collect::<Vec<_>>())
}

fn real(path: &str) -> String {
    text(&fs::canonicalize(path).unwrap())
}

fn folder_at(path: &str) -> Vec<ProjectPlace> {
    vec![ProjectPlace::Folder { path: path.into() }]
}

#[test]
fn worktrees_and_subfolders_are_one_project_and_nothing_is_written() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let first = fixture.worktree("sample-app", "worktrees/first");
    let second = fixture.worktree("sample-app", "worktrees/second");
    let subfolder = fixture.folder("worktrees/second/docs");
    let removed = format!("{main}/removed/folder");
    let other = fixture.repository("other");
    // 가장 최근의 대화가 worktree 의 것이어도 이름과 자리는 대표 checkout 의 것이다.
    let folders = [&first, &other, &main, &first, &subfolder, &removed, &second].map(|f| &**f);
    let owned = [&first, &main, &subfolder, &removed, &second].map(|f| &**f);
    let before = fixture.files();

    let without_identity = projects(&folders);
    assert_eq!(without_identity.len(), 2);
    assert_eq!(without_identity[0].project.name, "sample-app");
    assert_eq!(without_identity[0].project.places, folder_at(&real(&main)));
    assert_eq!(without_identity[0].folders, owned);
    assert_eq!(without_identity[1].folders, [&*other]);
    assert_eq!(projects(&folders), without_identity);
    assert_eq!(fixture.files(), before);

    // Akra 가 저장소를 열어 식별자가 생긴 뒤이다.
    let identity = SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(&main)
        .unwrap()
        .repository_identity;
    let before = fixture.files();
    let with_identity = projects(&folders);
    assert_eq!(with_identity.len(), 2);
    assert_eq!(
        with_identity[0].project.places,
        [ProjectPlace::Repository {
            repository_id: identity,
            workspace: real(&main),
        }]
    );
    assert_eq!(with_identity[0].folders, owned);
    assert_eq!(with_identity[1], without_identity[1]);
    assert_eq!(fixture.files(), before);
}

#[test]
fn worktrees_without_a_main_checkout_are_one_project() {
    let fixture = Fixture::new();
    fixture.repository("source");
    fixture.git("", &["clone", "--quiet", "--bare", "source", "app.git"]);
    fixture.git("", &["clone", "--quiet", "--bare", "source", "tool/.bare"]);
    fs::write(fixture.0.join("tool/.git"), "gitdir: ./.bare\n").unwrap();
    let app = ["app-first", "app-second"].map(|name| fixture.worktree("app.git", name));
    let tool = ["tool/first", "tool/second"].map(|name| fixture.worktree("tool", name));
    let folders = [
        &*app[0],
        &app[1],
        &tool[0],
        &tool[1],
        &fixture.folder("tool"),
    ];

    let found = projects(&folders);
    let names = found.iter().map(|found| &*found.project.name);
    assert_eq!(names.collect::<Vec<_>>(), ["app", "tool"]);
    assert_eq!(found[0].folders, folders[..2]);
    assert_eq!(found[1].folders, folders[2..]);
    assert_eq!(found[1].project.places, folder_at(&real(folders[4])));
}

#[test]
fn a_copied_repository_keeps_both_paths_in_one_project() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(&main).unwrap();
    let copy = fixture.repository("copy");
    fs::copy(
        format!("{main}/.git/akra-repository-id"),
        format!("{copy}/.git/akra-repository-id"),
    )
    .unwrap();

    let found = projects(&[&main, &copy]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].project.places.len(), 2);
}

#[test]
fn a_folder_that_is_not_a_readable_repository_is_its_own_project() {
    let fixture = Fixture::new();
    let plain = fixture.folder("notes");
    let inside = fixture.folder("notes/2026");
    let missing = fixture.0.join("missing").to_str().unwrap().to_owned();
    let empty_git = fixture.folder("empty-git");
    fixture.folder("empty-git/.git");
    let orphan = fixture.folder("orphan");
    fs::write(
        format!("{orphan}/.git"),
        "gitdir: ../gone/.git/worktrees/orphan\n",
    )
    .unwrap();
    let locked = fixture.repository("locked");
    #[cfg(unix)]
    let permissions = |mode| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
    };
    #[cfg(unix)]
    permissions(0o000);
    // 이 시험은 `crates/outbound` 에서 돈다. 상대 경로를 읽으면 이 저장소가 나온다.
    let folders = [
        &*plain, &inside, &missing, &empty_git, &orphan, &locked, "src", "",
    ];
    let found = projects(&folders);
    #[cfg(unix)]
    permissions(0o700);

    assert_eq!(found.len(), 7, "{found:#?}");
    for (found, folder) in found.iter().zip(folders) {
        assert_eq!(found.folders, [folder]);
        let path = fs::canonicalize(folder).map_or_else(|_| folder.into(), |path| text(&path));
        let expected = if folder == "src" { folder } else { &path };
        assert_eq!(found.project.places, folder_at(expected));
        assert_eq!(
            Some(&*found.project.name),
            folder.rsplit(['/', '\\']).next()
        );
    }
}
