//! 일의 폴더는 git 이 적은 값이고 목록의 폴더는 원본 대화의 자리에서 찾은 값이다. Windows 에서는 둘의 글자가 다르다. 두 값을 제품이
//! 읽는 길로 얻어, 이 일의 프로젝트를 아는지 본다.
use super::*;
#[cfg(windows)]
use akra_domain::domain::project_context::rules::project_at;
use akra_outbound::adapter::outbound::git::repository_state::GitRepositoryStateAdapter;
use akra_outbound::adapter::outbound::project_places::ProjectPlacesAdapter;
use akra_platform::test_utils::{git_command, platform_safe_temp_dir};
use akra_ports::application::port::outbound::project_places_port::ProjectPlacesPort;
use akra_ports::application::port::outbound::thread_transcript_port::Talk;
use std::path::{Path, PathBuf};

struct Folder(PathBuf);

impl Folder {
    fn root(&self) -> PathBuf {
        self.0.join("Sample-App")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 사람이 연 폴더에서 제품이 읽는 길로 얻은 두 값이다: 목록의 자리와 일의 폴더.
fn places_and_root(opened: &Path) -> (Vec<ProjectPlace>, String) {
    let talk = Talk {
        id: "talk".into(),
        cwd: opened.to_str().unwrap().into(),
        repository: None,
        updated_at: 0,
    };
    let found = ProjectPlacesAdapter.projects(&[talk]).remove(0);
    let root = GitRepositoryStateAdapter::worktree_root(opened);
    (found.project.places, root.unwrap().unwrap())
}

fn repository() -> Folder {
    let name = format!("akra-same-folder-{:032x}", rand::random::<u128>());
    let folder = Folder(platform_safe_temp_dir().join(name));
    let root = folder.root();
    std::fs::create_dir_all(&root).unwrap();
    let made = git_command()
        .args(["init", "--quiet"])
        .current_dir(&root)
        .status();
    assert!(made.unwrap().success());
    folder
}

impl World {
    /// 일과 맥락의 프로젝트가 실제 저장소 하나의 폴더를 가진다.
    fn in_a_repository(&self, context: &FakeProjectContext) -> Folder {
        let folder = repository();
        let (places, root) = places_and_root(&folder.root());
        context.state.lock().unwrap().listed.projects[0]
            .project
            .places = places;
        self.edit(|work| work.repository.as_mut().unwrap().workspace = root.into());
        folder
    }
}

#[test]
fn a_finished_work_gives_back_to_the_project_of_its_folder() {
    let (world, context) = World::giving();
    let _folder = world.in_a_repository(&context);
    world.finish();
    // 검토는 dot 의 말에서 사실을 뽑고, 끝난 일은 결정과 사실을 돌려준다.
    assert_eq!(world.extractions(), 1);
    assert_eq!(context.state.lock().unwrap().puts.len(), 2);
}

#[test]
fn codex_uses_the_locked_project_of_its_own_folder_without_a_question() {
    let mut world = World::one();
    let (context, _host) = world.context(false);
    let _folder = world.in_a_repository(&context);
    world.settings.0.lock().unwrap().on = vec![Engine::Codex];
    let step = world.step();
    assert_eq!(world.questions(), [""; 0]);
    assert_eq!(step, Step::Moved);
    let state = context.state.lock().unwrap();
    assert_eq!(state.finds[0].current_project.as_deref(), Some("p-example"));
    assert_eq!(state.lends.len(), 1);
}

/// 연 길이 달라도 두 값은 실제 폴더의 이름이다. 그래서 대소문자를 고쳐 견주지 않아도 된다.
#[cfg(windows)]
#[test]
fn the_folder_is_the_same_however_the_person_opened_it() {
    let folder = repository();
    let real = folder.root();
    let text = real.to_str().unwrap();
    let linked = folder.0.join("linked");
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .args([&linked, &real])
        .output();
    assert!(made.unwrap().status.success());
    let (places, _) = places_and_root(&real);
    let listed = [Project {
        id: "p-example".into(),
        name: "샘플 프로젝트".into(),
        aliases: vec![],
        places,
        locked: true,
        generation: 1,
    }];
    let opened = [
        text.replace('\\', "/"),
        text.to_lowercase(),
        text.to_uppercase(),
        linked.to_str().unwrap().into(),
    ];
    for opened in opened {
        let (places, root) = places_and_root(Path::new(&opened));
        assert_eq!(places, listed[0].places, "{opened}");
        assert!(project_at(&listed, &[&root]).is_some(), "{opened}: {root}");
    }
    std::fs::remove_dir(linked).unwrap();
}
