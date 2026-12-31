//! 지난 대화가 없는 새 저장소를 잠긴 저장소의 worktree 나 잊은 저장소와 가린다 (#4694). 일의 폴더는 제품처럼 git 이 준 글이다:
//! Windows 에서는 목록과 구분자가 다르다.
use super::sources::git;
use super::*;
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::adapter::outbound::db::sqlite_akra_work_store::SqliteAkraWorkStore;
use crate::adapter::outbound::git::repository_state::GitRepositoryStateAdapter;
use crate::application::port::outbound::akra_work_store_port::WorkChange;
use crate::domain::akra_work::Work;

impl World {
    pub(super) fn repository(&self, name: &str) -> String {
        let folder = self.folder(name);
        git(&folder, &["init", "--quiet"]);
        let commit = ["commit", "--quiet", "--allow-empty", "-m", "first"];
        git(&folder, &commit);
        root(&folder)
    }

    fn worktree(&self, repository: &str, name: &str) -> String {
        let folder = self.home.0.join("work").join(name);
        let folder = folder.to_str().unwrap();
        let add = ["worktree", "add", "--quiet", "--detach", folder];
        git(repository, &add);
        root(folder)
    }

    pub(super) fn work_in(&self, folders: &[&str]) {
        let ledger = SqliteAkraWorkStore::open(&self.home.0.join("works")).unwrap();
        let contract = include_str!("../../../../tests/fixtures/akra_work_contract_v1.json");
        let contract: serde_json::Value = serde_json::from_str(contract).unwrap();
        let sample = &contract["methods"]["read"]["results"]["deciding"]["works"][0]["work"];
        for (at, folder) in folders.iter().enumerate() {
            let mut work: Work = serde_json::from_value(sample.clone()).unwrap();
            (work.id, work.version) = (format!("w-new-{at}"), 0);
            work.repository.as_mut().unwrap().workspace = folder.to_string();
            ledger.save(&mut work, WorkChange::default()).unwrap();
        }
        self.context().connect_said(Arc::new(ledger));
    }

    pub(super) fn new_folders(&self) -> Vec<String> {
        self.context().list().unwrap().new_folders
    }

    pub(super) fn lock(&self, name: &str) {
        let project = self.project(name);
        let lock = LockRequest {
            project_id: project.id,
            locked: true,
            expected_generation: project.generation,
        };
        self.context().lock(lock).unwrap();
    }

    pub(super) fn forget(&self, name: &str) {
        let project = self.project(name);
        let forget = ForgetRequest {
            project_id: project.id,
            expected_generation: project.generation,
        };
        self.context().forget(forget).unwrap();
    }
}

fn root(folder: &str) -> String {
    let root = GitRepositoryStateAdapter::worktree_root(Path::new(folder));
    root.unwrap().unwrap()
}

/// Akra 가 저장소를 열 때처럼 식별자를 만든다.
pub(super) fn identify(folder: &str) {
    SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(folder).unwrap();
}

#[test]
fn only_a_repository_that_is_neither_listed_nor_forgotten_is_new() {
    let world = World::new();
    let new = world.repository("sample-new");
    let opened = world.repository("sample-opened");
    identify(&opened);
    let booking = world.repository("sample-booking");
    let linked = world.worktree(&booking, "booking-linked");
    let memo = world.repository("sample-memo");
    let memo_linked = world.worktree(&memo, "memo-linked");
    let gone = world.worktree(&booking, "booking-gone");
    std::fs::remove_dir_all(&gone).unwrap();
    let plain = world.folder("sample-plain");
    let broken = world.folder("sample-broken");
    std::fs::write(Path::new(&broken).join(".git"), "gitdir: /nowhere").unwrap();
    let folders = [
        &new,
        &opened,
        &booking,
        &linked,
        &memo,
        &memo_linked,
        &gone,
        &plain,
        &broken,
    ];
    world.work_in(&folders.map(|it| it.as_str()));
    // 꺼져 있으면 아무 이름도 가리지 않으므로 묻지 않는다.
    assert_eq!(world.new_folders(), [""; 0]);

    world.turn_on();
    world.collected(3);
    world.lock("sample-booking");
    world.forget("sample-memo");
    assert_eq!(world.new_folders(), [&*new, &*opened]);
    // 잠그거나 잊은 뒤에 Akra 가 그 저장소를 열어 식별자가 생겨도 같다.
    identify(&booking);
    identify(&memo);
    assert_eq!(world.new_folders(), [&*new, &*opened]);
}

/// 잊은 폴더에 저장소를 새로 만들어도 목록에 없다. 설정이 까닭을 보일 수 있게 그 폴더를 준다 (#4714).
#[test]
fn a_folder_that_is_left_out_because_it_was_forgotten_is_told() {
    let mut world = World::new();
    let shop = world.repository("sample-shop");
    world.say("talk-old", "sample-shop", &["간판은 나무로 합니다"]);
    let told = || {
        let listed = world.context().list().unwrap();
        let mut names = listed.projects.iter().map(|it| &*it.project.name);
        assert_eq!(
            names.any(|it| it == "sample-shop"),
            listed.forgotten_folders.is_empty()
        );
        let folders = listed.forgotten_folders.iter();
        folders.map(std::path::PathBuf::from).collect::<Vec<_>>()
    };
    world.turn_on();
    world.collected(4);
    world.lock("sample-booking");
    assert_eq!(told(), [Path::new(""); 0]);

    world.forget("sample-shop");
    assert_eq!(told(), [Path::new(&shop)]);
    std::fs::remove_dir_all(Path::new(&shop).join(".git")).unwrap();
    world.repository("sample-shop");
    identify(&shop);
    world.say("talk-new", "sample-shop", &["간판은 돌로 합니다"]);
    assert_eq!(told(), [Path::new(&shop)]);
    // 저장소가 아닌 폴더도 같다.
    world.forget("sample-memo");
    assert_eq!(told(), [&world.folder("sample-memo"), &shop].map(Path::new));

    world.context().configure(configure(false)).unwrap();
    assert_eq!(told().len(), 2);
    // 지운 폴더에는 까닭을 보일 것이 없다.
    std::fs::remove_dir_all(&shop).unwrap();
    world.restart();
    let left = world.context().list().unwrap().forgotten_folders;
    assert_eq!(left.len(), 1);
}

/// Claude Code 에서만 쓴 저장소는 처음 볼 때 스스로 잠긴다. 앞의 목록에서 새 것이라고 들은 화면에 잠금이 바뀌었다고 알린다.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_repository_that_is_locked_by_itself_is_announced_as_a_lock() {
    let world = World::new();
    let first = world.repository("sample-first");
    let second = world.repository("sample-second");
    world.work_in(&[&first, &second]);
    world.turn_on();
    world.context().set_claude(true).unwrap();
    world.collected(3);
    assert_eq!(world.new_folders(), [&*first, &*second]);
    let mut changes = world.context().changes();
    settled(&mut changes).await;

    // 한 창이 부른 목록이 찾는다. 다른 창도 알아야 한다.
    world.claude.wrote("first", &first, "간판은 나무로 합니다");
    assert_eq!(world.new_folders(), [&*second]);
    while changed(&mut changes).await < 1 {}
    // 모으기가 찾는다.
    world.claude.wrote("second", &second, "간판은 돌로 합니다");
    world.context().known().unwrap();
    while changed(&mut changes).await < 2 {}
    assert_eq!(world.new_folders(), [""; 0]);
    assert!(world.project("sample-first").locked && world.project("sample-second").locked);
    // 이미 아는 프로젝트는 다시 세지 않는다.
    world.context().known().unwrap();
    world.collected(5);
    let gap = Duration::from_millis(300);
    while let Ok(change) = tokio::time::timeout(gap, changes.next()).await {
        assert_eq!(change.unwrap().lock_changes, 2);
    }
}

#[test]
fn a_new_repository_is_no_longer_new_after_its_first_talk() {
    let world = World::new();
    let new = world.repository("sample-new");
    let linked = world.worktree(&new, "new-linked");
    world.work_in(&[&new, &linked]);
    world.turn_on();
    world.collected(3);
    assert_eq!(world.new_folders(), [&*linked, &*new]);

    world.say("talk-new", "sample-new", &["간판은 나무로 합니다"]);
    assert_eq!(world.new_folders(), [""; 0]);
    world.lock("sample-new");
    assert_eq!(world.new_folders(), [""; 0]);
    world.forget("sample-new");
    assert_eq!(world.new_folders(), [""; 0]);
}
