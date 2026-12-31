//! 지운 worktree 의 말은 본래 저장소의 잠금과 잊기를 따른다 (#4710). 어느 저장소의 것인지 모르면 잠근 채로 더한다.
use super::*;
use crate::domain::project_context::repository_address::RepositoryAddress;

const SAME: &str = "https://code.example.invalid/team/shop.git";
const MAIN: &str = "간판은 나무로 합니다";
const COPY: &str = "간판은 돌로 합니다";
const GONE: &str = "간판은 유리로 합니다";

impl World {
    /// 주소가 적힌 대화이다. 폴더는 `gone` 이면 대화한 뒤에 지웠다.
    fn say_at_address(&self, name: &str, text: &str) {
        self.say(&format!("talk-{name}"), name, &[text]);
        let mut talks = self.codex.talks.lock().unwrap();
        talks.last_mut().unwrap().talk.repository = RepositoryAddress::parse(SAME);
        if name == "gone" {
            std::fs::remove_dir_all(self.home.0.join("work/gone")).unwrap();
        }
    }

    /// 주소가 같은 저장소가 둘이다.
    fn two_shops(&self) {
        for (name, text) in [("shop", MAIN), ("shop-copy", COPY)] {
            self.repository(name);
            self.say_at_address(name, text);
        }
    }

    fn row(&self, name: &str) -> Option<(bool, bool)> {
        let mut projects = self.context().list().unwrap().projects.into_iter();
        let row = projects.find(|it| it.project.name == name)?;
        Some((row.project.locked, row.repository_unclear))
    }

    fn set_lock(&self, name: &str, locked: bool) {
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

    let all = ClearIndexRequest { project_id: None };
    world.context().clear_index(all).unwrap();
    world.context().set_reading(true).unwrap();
    world.collected(5);
    assert!(world.signs().is_empty());
}
