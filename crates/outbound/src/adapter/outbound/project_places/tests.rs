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
                // Windows 의 폴더 목록이 주는 때는 늦게 바뀐다. 그래서 하나씩 열어 읽는다.
                let metadata = fs::symlink_metadata(entry.path()).unwrap();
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
    projects_of(&folders.iter().map(|f| (*f, None)).collect::<Vec<_>>())
}

/// 폴더와 원본에 적힌 원격 주소이다.
fn projects_of(folders: &[(&str, Option<&str>)]) -> Vec<FoundProject> {
    let talk = |(cwd, url): &(&str, Option<&str>)| Talk {
        id: "talk".into(),
        cwd: cwd.to_string(),
        repository: url.map(|url| RepositoryAddress::parse(url).unwrap()),
        updated_at: 0,
    };
    ProjectPlacesAdapter.projects(&folders.iter().map(talk).collect::<Vec<_>>())
}

/// 이 폴더의 대화에 적힌 주소와 주소가 같은 저장소의 이름이다. 어느 폴더도 다른 폴더와 섞이지 않았다.
fn same_address(talks: &[(&str, Option<&str>)], folder: &str) -> Vec<String> {
    let found = projects_of(talks);
    let own = found.iter().find(|it| it.folders == [folder]);
    let own = own.unwrap_or_else(|| panic!("{found:#?}"));
    let candidates = own.candidates.clone().unwrap_or_default();
    let same = found
        .iter()
        .filter(|it| candidates.contains(&it.project.id));
    let same: Vec<_> = same.map(|it| it.project.name.clone()).collect();
    assert_eq!(same.len(), candidates.len());
    same
}

fn shown(path: &str) -> String {
    text(&real(Path::new(path)))
}

fn folder_at(path: &str) -> Vec<ProjectPlace> {
    vec![ProjectPlace::Folder { path: path.into() }]
}

fn paths(found: &FoundProject) -> Vec<&str> {
    found.project.places.iter().map(path_of).collect()
}

fn marker(repository: &str) -> PathBuf {
    Path::new(repository).join(".git/akra-repository-id")
}

/// 새 파일이 그 폴더의 권한을 물려받는다. Linux 에서는 권한을 넓혀 흉내 낸다.
fn copy_as_windows_does(from: &Path, to: &Path) {
    fs::copy(from, to).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(to, fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// Akra 가 저장소를 열 때처럼 식별자를 만든다.
fn identify(repository: &str) -> String {
    SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(repository)
        .unwrap()
        .repository_identity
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
    assert_eq!(without_identity[0].project.places, folder_at(&shown(&main)));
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
            workspace: shown(&main),
        }]
    );
    assert_eq!(with_identity[0].folders, owned);
    assert_eq!(with_identity[1], without_identity[1]);
    assert_eq!(fixture.files(), before);
}

#[test]
fn a_bare_repository_and_its_worktrees_are_one_project() {
    let fixture = Fixture::new();
    fixture.repository("source");
    fixture.git("", &["clone", "--quiet", "--bare", "source", "app.git"]);
    fixture.git("", &["clone", "--quiet", "--bare", "source", "tool/.bare"]);
    fs::write(fixture.0.join("tool/.git"), "gitdir: ./.bare\n").unwrap();
    let app = ["app-first", "app-second"].map(|name| fixture.worktree("app.git", name));
    let tool = ["tool/first", "tool/second"].map(|name| fixture.worktree("tool", name));
    let [app_git, tool_folder] = ["app.git", "tool"].map(|name| fixture.folder(name));
    let folders = [&app[0], &app[1], &app_git, &tool[0], &tool[1], &tool_folder].map(|f| &**f);

    for identified in [false, true] {
        if identified {
            for worktree in [&app[0], &tool[0]] {
                identify(worktree);
            }
        }
        let found = projects(&folders);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!(found[0].project.name, "app");
        assert_eq!(found[1].project.name, "tool");
        assert_eq!(found[0].folders, folders[..3]);
        assert_eq!(found[1].folders, folders[3..]);
        assert_eq!(paths(&found[0]), [shown(&app_git)]);
        assert_eq!(paths(&found[1]), [shown(&tool_folder)]);
    }
}

#[test]
fn a_known_main_checkout_replaces_a_separate_git_folder_in_any_order() {
    let fixture = Fixture::new();
    let main = fixture.folder("app");
    fixture.git(
        "app",
        &["init", "--quiet", "--separate-git-dir=../metadata"],
    );
    fixture.git(
        "app",
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    let linked = fixture.worktree("app", "linked");

    for identified in [false, true] {
        if identified {
            identify(&main);
        }
        let main_first = projects(&[&main, &linked]).remove(0).project;
        let linked_first = projects(&[&linked, &main]);
        assert_eq!(linked_first.len(), 1);
        assert_eq!(linked_first[0].project, main_first);
        assert_eq!(main_first.name, "app");
        assert_eq!(paths(&linked_first[0]), [shown(&main)]);
        // git 도 worktree 만 보고는 대표 checkout 을 모른다. id 는 같다.
        let alone = projects(&[&linked]).remove(0);
        assert_eq!(alone.project.id, main_first.id);
        assert_eq!(paths(&alone), [shown(&fixture.folder("metadata"))]);
    }
}

#[test]
fn a_broken_repository_is_not_part_of_the_repository_around_it() {
    let fixture = Fixture::new();
    let outer = fixture.repository("outer");
    // git 도 빈 `.git` 폴더는 지나간다.
    fixture.folder("outer/docs/.git");
    let docs = fixture.folder("outer/docs");
    let broken = fixture.folder("outer/broken");
    fs::write(format!("{broken}/.git"), "gitdir: /gone/worktrees/x\n").unwrap();
    let inside = fixture.folder("outer/broken/docs");

    let found = projects(&[&outer, &docs, &inside, &broken]);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert_eq!(found[0].folders, [&*outer, &docs]);
    assert_eq!(found[1].folders, [&*inside, &broken]);
    assert_eq!(found[1].project.places, folder_at(&shown(&broken)));
}

#[cfg(unix)]
#[test]
fn a_repository_without_permission_is_not_part_of_the_repository_around_it() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let outer = fixture.repository("outer");
    let locked = fixture.repository("outer/locked");
    // 읽을 수 있으면 자리가 `Repository` 가 된다. 그래서 권한이 막지 않으면 이 시험은 실패한다.
    identify(&locked);
    for denied in [format!("{locked}/.git"), locked.clone()] {
        let permit = |mode| {
            fs::set_permissions(&denied, fs::Permissions::from_mode(mode)).unwrap();
        };
        permit(0o000);
        let found = projects(&[&outer, &locked]);
        permit(0o700);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!(found[1].project.places, folder_at(&shown(&locked)));
    }
}

#[test]
fn a_copied_repository_keeps_both_paths_in_one_project() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    identify(&main);
    let copy = fixture.repository("copy");
    // Linux 의 복사처럼 사용자만의 권한이 남는다.
    identify(&copy);
    fs::write(marker(&copy), fs::read(marker(&main)).unwrap()).unwrap();

    let found = projects(&[&main, &copy]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].project.places.len(), 2);
    assert_eq!(found[0].doubt, None);
}

/// Windows 의 복사는 그 자리의 권한을 물려받는다. 그 식별자는 목록에서만 쓰고, 장부는 그것으로 열지 않는다.
#[test]
fn an_identity_that_others_can_change_or_that_is_not_valid_is_told_apart() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let repository_id = identify(&main);
    let copy = fixture.repository("copy");
    let linked = fixture.worktree("copy", "linked");
    copy_as_windows_does(&marker(&main), &marker(&copy));
    let files = fixture.files();

    let found = projects(&[&main, &copy, &linked]);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].doubt, None);
    let by_path = &found[1].project;
    assert_eq!(by_path.places, folder_at(&shown(&copy)));
    assert_eq!(found[1].folders, [&*copy, &linked]);
    let claim = Project {
        id: found[0].project.id.clone(),
        places: vec![ProjectPlace::Repository {
            repository_id,
            workspace: shown(&copy),
        }],
        ..by_path.clone()
    };
    assert_eq!(found[1].doubt, Some(IdentityDoubt::Shared(claim)));
    assert_eq!(ProjectPlacesAdapter.repository(&copy), None);
    assert_eq!(ProjectPlacesAdapter.identify(&copy), None);
    let open = SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace;
    assert!(open(&copy).is_err());
    assert!(fixture.files() == files);

    let doubt = || projects(&[&copy]).remove(0).doubt;
    let long = [fs::read(marker(&main)).unwrap(), vec![b'\n'; 300]].concat();
    for content in ["", "not an identity\n"]
        .map(Vec::from)
        .iter()
        .chain([&long])
    {
        fs::write(marker(&copy), content).unwrap();
        assert_eq!(doubt(), Some(IdentityDoubt::Invalid));
    }
    fs::remove_file(marker(&copy)).unwrap();
    assert_eq!(doubt(), None);
    fs::create_dir(marker(&copy)).unwrap();
    assert_eq!(doubt(), Some(IdentityDoubt::Invalid));
}

/// `id` 는 목록이 이 저장소에 주는 것이다.
#[test]
fn a_repository_is_found_with_the_ids_of_its_project_before_and_after_it_has_an_identity() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let linked = fixture.worktree("sample-app", "linked");
    let listed = || projects(&[&main]).remove(0);
    let before = listed();
    let found = ProjectPlacesAdapter.repository(&linked).unwrap();
    assert_eq!(found.ids, [before.project.id.clone()]);
    assert_eq!([found.place], *before.project.places);
    assert!(before.old_ids.is_empty());
    identify(&main);
    let after = listed();
    assert_eq!(after.old_ids, [before.project.id.clone()]);
    let found = ProjectPlacesAdapter.repository(&linked).unwrap();
    assert_eq!(found.ids, [after.project.id, before.project.id]);
    assert_eq!([&found.place], [&after.project.places[0]]);
    assert_eq!(ProjectPlacesAdapter.repository(&main), Some(found));
}

/// 만드는 식별자는 Akra 가 저장소를 열 때와 같은 것이다. 다른 폴더에는 아무것도 적지 않는다.
#[test]
fn only_a_repository_with_a_checkout_gets_an_identity() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let linked = fixture.worktree("sample-app", "linked");
    let place = ProjectPlacesAdapter.identify(&linked).unwrap();
    let repository_id = identify(&main);
    let workspace = shown(&main);
    let expected = ProjectPlace::Repository {
        repository_id,
        workspace,
    };
    assert_eq!(place, expected);
    assert_eq!(ProjectPlacesAdapter.identify(&main), Some(expected));

    let plain = fixture.folder("plain");
    let bare = fixture.folder("bare.git");
    fixture.git("bare.git", &["init", "--quiet", "--bare"]);
    let gone = format!("{plain}-gone");
    for folder in [&plain, &bare, &gone] {
        assert_eq!(ProjectPlacesAdapter.identify(folder), None, "{folder}");
        assert!(!Path::new(folder).join("akra-repository-id").exists());
    }
}

#[test]
fn a_folder_that_does_not_surely_start_a_repository_is_not_found() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let gone = format!("{main}-gone");
    let inside = fixture.folder("sample-app/docs");
    let broken = fixture.folder("broken");
    fs::write(Path::new(&broken).join(".git"), "gitdir: ../nowhere").unwrap();
    let unread = fixture.repository("unread");
    identify(&unread);
    for entry in fs::read_dir(Path::new(&unread).join(".git")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_str().unwrap().contains("akra") && path.is_file() {
            fs::write(path, "not an identity").unwrap();
        }
    }
    // 본래 저장소를 읽지 못하는 worktree 이다. 그 저장소가 잠겼을 수 있다.
    let cut = ["cut", "empty"].map(|name| fixture.worktree("sample-app", name));
    let common_dir = |name: &str| format!("{main}/.git/worktrees/{name}/commondir");
    fs::remove_file(common_dir("cut")).unwrap();
    fs::write(common_dir("empty"), "").unwrap();
    // 뒤의 둘은 네트워크의 폴더이다. 묻지 않으므로 곧바로 답한다.
    let network = [
        "//fixture.invalid/share/app",
        r"\\fixture.invalid\share\app",
    ];
    let folders = [
        &*gone,
        &inside,
        &broken,
        &unread,
        &cut[0],
        &cut[1],
        "sample-app",
        "",
    ];
    let started = std::time::Instant::now();
    for folder in folders.iter().chain(&network) {
        assert_eq!(ProjectPlacesAdapter.repository(folder), None, "{folder}");
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn a_folder_outside_a_repository_is_its_own_project() {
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
    // 이 시험은 `crates/outbound` 에서 돈다. 상대 경로를 읽으면 이 저장소가 나온다.
    let folders = [&*plain, &inside, &missing, &empty_git, &orphan, "src", ""];
    let found = projects(&folders);
    assert_eq!(found.len(), 6, "{found:#?}");
    for (found, folder) in found.iter().zip(folders) {
        assert_eq!(found.folders, [folder]);
        let path = shown(folder);
        let expected = if folder == "src" { folder } else { &path };
        assert_eq!(found.project.places, folder_at(expected));
        assert_eq!(
            Some(&*found.project.name),
            folder.rsplit(['/', '\\']).next()
        );
    }
}

const SSH: &str = "git@code.example.invalid:team/sample.git";
const HTTPS: &str = "https://code.example.invalid/team/sample";
const FORK: &str = "https://code.example.invalid/fork/sample";

#[test]
fn a_removed_worktree_outside_the_repository_knows_the_repository_with_its_address() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let worktree = fixture.worktree("sample-app", "elsewhere/first");
    let fork = fixture.repository("fork");
    let talks = [
        (&*worktree, Some(SSH)),
        (&*fork, Some(FORK)),
        (&*main, Some(HTTPS)),
    ];
    for identified in [false, true] {
        if identified {
            fixture.git(
                "sample-app",
                &["worktree", "add", "--quiet", "--detach", &worktree],
            );
            identify(&main);
        }
        let before = projects_of(&talks);
        assert_eq!(before.len(), 2);
        assert_eq!(before[0].folders, [&*worktree, &main]);
        fixture.git("sample-app", &["worktree", "remove", "--force", &worktree]);
        let files = fixture.files();
        // 저장소의 이름, 자리, id 는 그대로이다.
        let after = projects_of(&talks);
        assert_eq!(after.len(), 3);
        assert_eq!(after[0].folders, [&*worktree]);
        let same = [after[2].project.id.clone()].into();
        assert_eq!(after[0].candidates, Some(same));
        assert_eq!(after[2].project, before[0].project);
        assert_eq!(fixture.files(), files);
    }
}

#[test]
fn a_removed_folder_without_one_clear_repository_stays_alone() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let copy = fixture.repository("copy");
    // 주소는 대화에 적힌 것만 본다. 저장소의 설정은 읽지 않는다.
    fixture.git("sample-app", &["remote", "add", "origin", SSH]);
    let notes = fixture.folder("notes");
    let gone = ["gone-first", "gone-second"].map(|name| {
        let path = fixture.0.join(name);
        path.to_str().unwrap().to_owned()
    });
    let same = |talks: &[(&str, Option<&str>)]| same_address(talks, &gone[0]);
    let none = [""; 0];
    // 적힌 주소가 한쪽에 없다.
    assert_eq!(same(&[(&main, None), (&gone[0], Some(SSH))]), none);
    assert_eq!(same(&[(&main, Some(SSH)), (&gone[0], None)]), none);
    // 같은 주소의 저장소가 둘이다. 두 저장소도 섞지 않는다.
    let two = [
        (&*main, Some(SSH)),
        (&*copy, Some(HTTPS)),
        (&*gone[0], Some(SSH)),
    ];
    assert_eq!(same(&two), ["sample-app", "copy"]);
    let found = projects_of(&two);
    assert_eq!(found.len(), 3);
    assert!(found[..2].iter().all(|it| it.candidates.is_none()));
    // 다른 저장소이다. 저장소가 아닌 폴더와 없어진 폴더끼리는 견주지 않는다.
    let others = [
        (&*main, Some(FORK)),
        (&*notes, Some(SSH)),
        (&*gone[0], Some(SSH)),
        (&*gone[1], Some(SSH)),
    ];
    assert_eq!(same(&others), none);
    // 주소가 바뀐 적이 있어 저장소 둘과 이어진다.
    let changed = [
        (&*main, Some(SSH)),
        (&*copy, Some(FORK)),
        (&*gone[0], Some(SSH)),
        (&*gone[0], Some(FORK)),
    ];
    assert_eq!(same(&changed), ["sample-app", "copy"]);
}

/// 지운 worktree 가 폴더를 남겼거나, 남은 worktree 가 저장소를 잃었다. 대화에 적힌 주소만 본다.
#[test]
fn what_is_left_of_a_removed_worktree_knows_the_repository_only_by_its_address() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let left = fixture.worktree("sample-app", "elsewhere/left");
    let lost = fixture.worktree("sample-app", "elsewhere/lost");
    fs::remove_file(format!("{left}/.git")).unwrap();
    fs::remove_dir_all(format!("{main}/.git/worktrees/lost")).unwrap();
    // 사람의 보통 폴더이다. 그 대화에는 주소가 없다.
    let notes = fixture.folder("notes");
    let talks = |address| {
        [
            (&*left, address),
            (&*main, Some(HTTPS)),
            (&*notes, None),
            (&*lost, address),
        ]
    };
    for folder in [&left, &lost] {
        assert_eq!(same_address(&talks(Some(SSH)), folder), ["sample-app"]);
        for address in [None, Some(FORK)] {
            assert_eq!(same_address(&talks(address), folder), [""; 0]);
        }
    }
    assert_eq!(same_address(&talks(Some(SSH)), &notes), [""; 0]);
    // 저장소를 옮겨도 worktree 의 `.git` 은 옛 자리를 가리킨다.
    let moved = format!("{main}-moved");
    let still = fixture.worktree("sample-app", "elsewhere/still");
    fs::rename(&main, &moved).unwrap();
    let talks = [(&*moved, Some(SSH)), (&*still, Some(SSH))];
    assert_eq!(same_address(&talks, &still), ["sample-app-moved"]);
    // 남아 있는 저장소는 주소가 같아도 견주지 않는다.
    let copy = fixture.repository("copy");
    let talks = [(&*moved, Some(SSH)), (&*copy, Some(SSH))];
    assert_eq!(same_address(&talks, &copy), [""; 0]);
}

/// 등록을 잃은 worktree 의 하위 폴더도 같은 자리이다. 뒤에 나온 폴더에만 주소가 적혀 있어도 저장소를 모두 안다.
#[test]
fn the_folders_of_one_lost_worktree_are_seen_together_in_any_order() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let copy = fixture.repository("copy");
    let lost = fixture.worktree("sample-app", "elsewhere/lost");
    let inside = ["docs", "src"].map(|it| fixture.folder(&format!("elsewhere/lost/{it}")));
    fs::remove_dir_all(format!("{main}/.git/worktrees/lost")).unwrap();
    let mut talks = [
        (&*lost, None),
        (&*inside[0], Some(SSH)),
        (&*inside[1], Some(FORK)),
        (&*main, Some(HTTPS)),
        (&*copy, Some(FORK)),
    ];
    for _ in 0..2 {
        let found = projects_of(&talks);
        assert_eq!(found.len(), 3);
        let known = |folder: &str| {
            let mut found = found.iter();
            found.find(|it| it.folders.iter().any(|it| it == folder))
        };
        let both = [&main, &copy].map(|it| known(it).unwrap().project.id.clone());
        assert_eq!(known(&lost).unwrap().candidates, Some(both.into()));
        talks.reverse();
    }
}

#[test]
fn a_removed_folder_inside_a_repository_stays_there_whatever_its_address() {
    let fixture = Fixture::new();
    let main = fixture.repository("sample-app");
    let copy = fixture.repository("copy");
    let removed = format!("{main}/worktrees/removed");
    let found = projects_of(&[(&main, None), (&copy, Some(SSH)), (&removed, Some(SSH))]);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].folders, [&*main, &removed]);

    // 그 폴더의 주소로 바깥 저장소를 찾지 않는다. 다른 저장소의 worktree 였을 수 있다.
    let gone = fixture.0.join("gone").to_str().unwrap().to_owned();
    let found = projects_of(&[
        (&main, Some(FORK)),
        (&removed, Some(SSH)),
        (&copy, Some(SSH)),
        (&gone, Some(SSH)),
    ]);
    assert_eq!(found.len(), 3);
    assert_eq!(found[2].folders, [&*gone]);
    let same = [found[1].project.id.clone()].into();
    assert_eq!(found[2].candidates, Some(same));
}
