use super::*;
use std::fs;

const URL: &str = "https://github.com/sample/one.git";

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let root = crate::test_utils::platform_safe_temp_dir()
            .join(format!("akra-n4-{:016x}", rand::random::<u64>()));
        crate::private_directory::ensure_private_directory(&root).unwrap();
        Self(root)
    }

    fn git(&self, name: &str, args: &[&str]) {
        let output = crate::test_utils::git_command()
            .current_dir(&self.0)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=local@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "core.hooksPath=",
                "-c",
                "core.longpaths=true",
            ])
            .arg("-C")
            .arg(name)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn folder(&self, name: &str) -> ProjectPlace {
        ProjectPlace::Folder {
            path: self.0.join(name).to_str().unwrap().into(),
        }
    }

    fn repo(&self, name: &str) -> ProjectPlace {
        fs::create_dir_all(self.0.join(name)).unwrap();
        self.git(name, &["init", "-q", "-b", "local"]);
        self.git(name, &["commit", "-qm", "fixture", "--allow-empty"]);
        self.git(name, &["remote", "add", "origin", URL]);
        self.folder(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project(places: Vec<ProjectPlace>) -> Project {
    Project {
        id: "project-1".into(),
        name: "가상".into(),
        generation: 1,
        locked: false,
        aliases: vec![],
        places,
    }
}

fn github(name: &str) -> Result<GithubRepository, Issue> {
    Ok(GithubRepository {
        id: format!("node/{name}"),
        full_name: name.into(),
        default_branch: "main".into(),
    })
}

fn unexpected(_: &str) -> Result<GithubRepository, Issue> {
    panic!("GitHub must not be read")
}

#[test]
fn only_the_main_checkout_can_be_chosen_and_github_is_read_once() {
    let root = Folder::new();
    let repo = root.repo("one");
    root.git("one", &["worktree", "add", "--detach", "-q", "../slot-1"]);
    let slot = root.folder("slot-1");
    let p = project(vec![slot.clone(), repo.clone()]);
    let calls = std::cell::Cell::new(0);
    let (name, found) = resolve_selected(&p, None, |asked| {
        calls.set(calls.get() + 1);
        github(asked)
    })
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(name, "sample/one");
    assert_eq!(found.id.0, "node/sample/one");
    assert_eq!(found.base_branch.0, "main");
    assert_eq!(
        fs::canonicalize(found.workspace.0).unwrap(),
        fs::canonicalize(place_path(&repo)).unwrap()
    );
    assert_eq!(
        resolve_selected(&project(vec![slot]), None, unexpected),
        Err(Issue::NoFolder)
    );
    fs::remove_dir_all(root.0.join("one")).unwrap();
    assert!(resolve_selected(&p, None, unexpected).is_err());
}

#[test]
fn a_copy_or_replaced_local_repository_cannot_borrow_the_first_remote() {
    let root = Folder::new();
    let plain = root.repo("one");
    let marked = ProjectPlacesAdapter.identify(place_path(&plain)).unwrap();
    let two = root.repo("two");
    for places in [vec![marked.clone(), two.clone()], vec![two, marked.clone()]] {
        assert_eq!(
            resolve_selected(&project(places), None, unexpected),
            Err(Issue::Ambiguous)
        );
    }
    let p = project(vec![marked]);
    let (_, known) = resolve_selected(&p, None, github).unwrap();
    fs::rename(root.0.join("one"), root.0.join("away")).unwrap();
    assert_eq!(
        resolve_selected(&p, Some(&known), unexpected),
        Err(Issue::NoFolder)
    );
    let mut extra = p.clone();
    extra.places.push(root.folder("two"));
    assert_eq!(
        resolve_selected(&extra, None, unexpected),
        Err(Issue::NoFolder)
    );
    root.repo("one");
    assert_eq!(
        resolve_selected(&p, Some(&known), unexpected),
        Err(Issue::Changed)
    );
}

#[test]
fn confirm_origin_and_branch_on_each_use_but_accept_a_rename() {
    let root = Folder::new();
    let p = project(vec![root.repo("one")]);
    let (_, known) = resolve_selected(&p, None, github).unwrap();
    let again = |remote| resolve_selected(&p, Some(&known), remote);
    root.git(
        "one",
        &[
            "remote",
            "set-url",
            "origin",
            "git@github.com:sample/two.git",
        ],
    );
    assert_eq!(again(github), Err(Issue::Changed));
    let (name, repo) = resolve_selected(&p, Some(&known), |name| {
        Ok(GithubRepository {
            id: known.id.0.clone(),
            ..github(name)?
        })
    })
    .unwrap();
    assert_eq!(name, "sample/two");
    assert_eq!(repo, known);
    root.git("one", &["remote", "set-url", "origin", URL]);
    assert_eq!(
        resolve_selected(&p, Some(&known), |name| Ok(GithubRepository {
            default_branch: "other".into(),
            ..github(name)?
        })),
        Err(Issue::Changed)
    );
    assert_eq!(
        resolve_selected(&p, None, |_| Err(Issue::LoginRequired)),
        Err(Issue::LoginRequired)
    );
    assert_eq!(
        resolve_selected(&p, Some(&known), |name| {
            root.git(
                "one",
                &[
                    "remote",
                    "set-url",
                    "origin",
                    "https://github.com/sample/new.git",
                ],
            );
            github(name)
        }),
        Err(Issue::Changed)
    );
}

#[test]
fn never_dispatch_to_a_different_push_target_or_a_non_github_folder() {
    let root = Folder::new();
    let p = project(vec![root.repo("one")]);
    root.git(
        "one",
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://github.com/sample/two.git",
        ],
    );
    assert_eq!(resolve_selected(&p, None, unexpected), Err(Issue::Changed));
    root.git(
        "one",
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.invalid/sample/one.git",
        ],
    );
    assert_eq!(
        resolve_selected(&p, None, unexpected),
        Err(Issue::NotGitHub)
    );
    assert_eq!(
        resolve_selected(&project(vec![root.folder("")]), None, unexpected),
        Err(Issue::NotGit)
    );
}

#[cfg(windows)]
#[test]
fn windows_case_long_paths_and_a_junction_to_one_checkout_are_one_choice() {
    let root = Folder::new();
    let repo = root.repo("MixedCase");
    let junction = root.0.join("alias");
    let status = std::process::Command::new("cmd.exe")
        .current_dir(&root.0)
        .args(["/d", "/c", "mklink", "/J", "alias", "MixedCase"])
        .status()
        .unwrap();
    assert!(status.success());
    let p = project(vec![repo, root.folder("mixedcase"), root.folder("alias")]);
    assert!(resolve_selected(&p, None, github).is_ok());
    fs::remove_dir(junction).unwrap();

    let long_name = std::iter::repeat_n("a-long-directory-for-a-local-sample-project", 7)
        .collect::<Vec<_>>()
        .join("\\");
    root.repo("short");
    let dst = root.0.join(&long_name);
    fs::create_dir_all(dst.parent().unwrap()).unwrap();
    fs::rename(root.0.join("short"), &dst).unwrap();
    let long = root.folder(&long_name);
    assert!(place_path(&long).len() > 260);
    let (_, found) = resolve_selected(&project(vec![long]), None, github).unwrap();
    assert_eq!(
        fs::canonicalize(&found.workspace.0).unwrap(),
        fs::canonicalize(dst).unwrap()
    );
}

#[test]
fn a_second_delivery_target_stops_before_the_github_call() {
    let root = Folder::new();
    let p = project(vec![root.repo("one")]);
    root.git("one", &["remote", "add", "delivery", URL]);
    root.git("one", &["config", "akra.githubPushRemote", "delivery"]);
    root.git("one", &["remote", "set-url", "--push", "delivery", URL]);
    root.git(
        "one",
        &[
            "remote",
            "set-url",
            "--push",
            "--add",
            "delivery",
            "https://github.com/sample/two.git",
        ],
    );
    assert_eq!(
        resolve_selected(&p, None, unexpected),
        Err(Issue::NotGitHub)
    );
}

#[test]
fn local_branch_uses_config_or_last_known_origin_default_never_guessing_dev() {
    let root = Folder::new();
    let place = root.repo("one");
    let repo = Path::new(place_path(&place));
    root.git("one", &["update-ref", "refs/remotes/origin/dev", "HEAD"]);
    assert_eq!(local_branch(repo), Err(Issue::BranchUnreadable));
    root.git("one", &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    root.git(
        "one",
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    assert_eq!(local_branch(repo).unwrap(), "main");
    let (_, known) = resolve_selected(&project(vec![place.clone()]), None, github).unwrap();
    assert_eq!(local_branch(repo).unwrap(), known.base_branch.0);
    let config = root.0.join("project.toml");
    fs::write(
        &config,
        "schema_version = 1\n[parallel]\nintegration_branch = \"dev\"\n",
    )
    .unwrap();
    let resolved = crate::configuration::ConfigurationService::resolve_with_paths(
        crate::configuration::ConfigPaths {
            global: root.0.join("global.toml"),
            project: Some(config),
            workspace_root: Some(repo.into()),
        },
        &[],
    )
    .unwrap();
    assert_eq!(
        branch_from_local_ref(repo, super::super::chosen_branch(resolved)).unwrap(),
        "dev"
    );
    // A non-origin symbolic ref is not evidence of the origin default.
    root.git(
        "one",
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/heads/local",
        ],
    );
    assert_eq!(local_branch(repo), Err(Issue::BranchUnreadable));
}
