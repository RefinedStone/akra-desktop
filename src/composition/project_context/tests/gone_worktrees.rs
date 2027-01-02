//! 지운 worktree 의 말은 본래 저장소의 잠금과 잊기를 따른다 (#4710). 어느 저장소의 것인지 모르면 잠근 채로 더한다.
use super::new_folders::identify;
use super::*;
use crate::domain::project_context::repository_address::RepositoryAddress;

const SAME: &str = "https://code.example.invalid/team/shop.git";
const MAIN: &str = "간판은 나무로 합니다";
const COPY: &str = "간판은 돌로 합니다";
const GONE: &str = "간판은 유리로 합니다";
const INSIDE: &str = "간판은 종이로 합니다";

impl World {
    /// 주소가 적힌 대화이다. 글마다 다른 대화이다. 폴더는 `gone` 이면 대화한 뒤에 지웠다.
    fn say_at_address(&self, name: &str, text: &str) {
        // 표식에는 원본의 id 가 남는다. 그래서 id 에 말을 쓰지 않는다.
        let number = [MAIN, COPY, GONE, INSIDE].iter().position(|it| *it == text);
        let id = format!("talk-{}", number.unwrap());
        self.say(&id, name, &[text]);
        let mut talks = self.codex.talks.lock().unwrap();
        talks.last_mut().unwrap().talk.repository = RepositoryAddress::parse(SAME);
        if name == "gone" {
            self.remove("gone");
        }
    }

    fn remove(&self, folder: &str) {
        std::fs::remove_dir_all(self.home.0.join("work").join(folder)).unwrap();
    }

    /// 검색용 사본을 지우고 모두 다시 읽는다.
    fn reads_again(&self, talks: u64) {
        let all = ClearIndexRequest { project_id: None };
        self.context().clear_index(all).unwrap();
        self.context().set_reading(true).unwrap();
        self.collected(talks);
    }

    /// 주소가 같은 저장소가 둘이다.
    fn two_shops(&self) {
        for (name, text) in [("shop", MAIN), ("shop-copy", COPY)] {
            self.repository(name);
            self.say_at_address(name, text);
        }
    }

    pub(super) fn row(&self, name: &str) -> Option<(bool, bool)> {
        let mut projects = self.context().list().unwrap().projects.into_iter();
        let row = projects.find(|it| it.project.name == name)?;
        Some((row.project.locked, row.repository_unclear))
    }

    pub(super) fn set_lock(&self, name: &str, locked: bool) {
        let project = self.project(name);
        let request = LockRequest {
            project_id: project.id,
            locked,
            expected_generation: project.generation,
        };
        self.context().lock(request).unwrap();
    }

    fn signs(&self) -> Vec<String> {
        let mut texts = self.texts("간판");
        texts.sort();
        texts
    }
}

#[test]
fn a_removed_worktree_of_one_of_two_repositories_is_locked_from_the_start() {
    let world = World::new();
    world.two_shops();
    world.say_at_address("gone", GONE);
    // 켜기 전에도 잠긴 것으로 보인다. 켤 때 고르지 않아도 잠긴 채로 더한다.
    assert_eq!(world.row("gone"), Some((true, true)));
    world.turn_on();
    world.collected(6);
    assert_eq!(world.row("gone"), Some((true, true)));
    assert_eq!(world.row("shop"), Some((false, false)));
    assert_eq!(world.signs(), [MAIN, COPY]);
    // 모은 뒤에 저장소 하나를 잠가도 새지 않는다.
    world.set_lock("shop", true);
    assert_eq!(world.signs(), [COPY]);
    // 사람이 그 줄을 풀면 나오고, 다시 모아도 잠기지 않는다.
    world.set_lock("gone", false);
    assert_eq!(world.row("gone"), Some((false, true)));
    assert_eq!(world.signs(), [COPY, GONE]);
}

/// 하나는 잊고 하나는 잠갔으면 잊은 쪽이 먼저이다.
#[test]
fn a_removed_worktree_is_forgotten_with_any_of_its_repositories() {
    for locks in [false, true] {
        let world = World::new();
        world.two_shops();
        world.turn_on();
        world.collected(5);
        if locks {
            world.set_lock("shop-copy", true);
        }
        world.forget("shop");
        world.say_at_address("gone", GONE);
        assert_eq!(world.row("gone"), None);
        world.collected(4);
        assert!(!world.stored(GONE));
        // 잊은 저장소까지 지우면 주소로는 알 수 없다 (#4727).
        world.remove("shop");
        assert_eq!(world.row("gone"), None);
        world.collected(4);
        assert!(!world.stored(GONE));
    }
}

/// git 이 폴더를 다 지우지 못했다. 저장소가 하나이면 본래 저장소의 말이다.
#[test]
fn the_rest_of_a_removed_worktree_follows_the_lock_of_its_only_repository() {
    let world = World::new();
    world.repository("shop");
    world.say_at_address("shop", MAIN);
    world.say_at_address("left", GONE);
    world.turn_on();
    world.collected(5);
    assert_eq!(world.row("left"), None);
    assert_eq!(world.signs(), [MAIN, GONE]);
    world.set_lock("shop", true);
    assert!(world.signs().is_empty());
    world.set_lock("shop", false);
    assert_eq!(world.signs().len(), 2);
}

/// 저장소의 대화가 없는 동안 읽은 것은 따로 남는다. 검색용 사본을 지우고 다시 읽으면 본래 저장소로 간다.
#[test]
fn a_worktree_that_was_read_alone_joins_its_repository_when_the_copy_is_made_again() {
    let world = World::new();
    world.say_at_address("left", GONE);
    world.turn_on();
    world.collected(4);
    world.repository("shop");
    world.say_at_address("shop", MAIN);
    assert_eq!(world.row("shop"), Some((false, false)));
    world.collected(5);
    world.set_lock("shop", true);
    assert_eq!(world.signs(), [GONE]);

    world.reads_again(5);
    assert!(world.signs().is_empty());
}

/// 저장소의 `.git` 을 지우고 그 폴더에서 계속 말했거나, 폴더를 다 지웠다. 주소가 같은 다른 저장소로 가지 않고, 그런 저장소가
/// 없어도 잠기지 않은 새 줄이 되지 않는다.
#[test]
fn what_a_person_did_with_the_folder_itself_comes_before_its_address() {
    for (removed, copies) in [("shop/.git", 1), ("shop", 1), ("shop/.git", 0), ("shop", 0)] {
        for act in ["lock", "lock later", "forget"] {
            let world = World::new();
            if copies == 1 {
                world.two_shops();
            } else {
                world.repository("shop");
                world.say_at_address("shop", MAIN);
            }
            identify(&world.folder("shop"));
            world.turn_on();
            world.collected(4 + copies);
            match act {
                "lock" => world.set_lock("shop", true),
                "forget" => world.forget("shop"),
                _ => {}
            }
            world.remove("shop/.git");
            world.say_at_address("shop", GONE);
            if act != "forget" {
                world.say_at_address("shop/sub", INSIDE);
            }
            if removed == "shop" {
                world.remove("shop");
            }
            if act == "forget" {
                assert!(world.row("shop").is_none());
                world.collected(3 + copies);
                assert!(!world.stored(GONE));
                continue;
            }
            assert_eq!(world.row("sub"), None, "{removed} {act}");
            world.collected(6 + copies);
            if act == "lock later" {
                world.set_lock("shop", true);
            }
            assert_eq!(world.row("shop"), Some((true, false)));
            let others = &[COPY][..copies as usize];
            assert_eq!(world.signs(), others, "{removed} {act}");
            world.reads_again(6 + copies);
            assert_eq!(world.signs(), others, "{removed} {act}");
        }
    }
}

/// 둘 다 잠갔으면 그 폴더의 말은 자기 줄에 남는다. 다른 저장소의 잠금만 풀어도 나오지 않는다.
#[test]
fn a_locked_folder_does_not_move_to_another_locked_repository() {
    let world = World::new();
    world.two_shops();
    world.turn_on();
    world.collected(5);
    world.set_lock("shop", true);
    world.set_lock("shop-copy", true);
    world.remove("shop/.git");
    world.say_at_address("shop", GONE);
    assert_eq!(world.row("shop"), Some((true, false)));
    world.collected(6);
    world.set_lock("shop-copy", false);
    assert_eq!(world.signs(), [COPY]);
}

/// 등록을 잃은 worktree 의 뿌리에서 한 대화에는 주소가 없고 하위 폴더의 것에는 있다. 어느 것이 먼저 나와도 같다.
#[test]
fn the_folders_of_one_lost_worktree_are_locked_together_in_any_order() {
    for root_is_last in [false, true] {
        let world = World::new();
        world.two_shops();
        let file = Path::new(&world.folder("lost")).join(".git");
        std::fs::write(file, "gitdir: ../nowhere/.git/worktrees/lost\n").unwrap();
        for is_root in [!root_is_last, root_is_last] {
            if is_root {
                world.say("talk-lost", "lost", &[GONE]);
            } else {
                world.say_at_address("lost/sub", INSIDE);
            }
        }
        assert_eq!(world.row("lost"), Some((true, true)));
        world.turn_on();
        world.collected(7);
        assert_eq!(world.signs(), [MAIN, COPY]);
    }
}
