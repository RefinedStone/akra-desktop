//! 잠근 저장소의 폴더를 옮겨도 잠겨 있다 (#4700). 저장소는 처음에 Codex 나 Claude Code 에서만 써서 식별자가 없다.
use super::new_folders::identify;
use super::*;

const OLD: &str = "간판은 나무로 합니다";
const FONT: &str = "글꼴은 고딕으로 합니다";
const NEW: &str = "간판은 돌로 바꿉니다";

fn has_identity(folder: &str) -> bool {
    Path::new(folder).join(".git/akra-repository-id").exists()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl World {
    /// 대화가 하나 있는 저장소이다. 예약 앱과 메모의 대화 셋도 있다.
    fn shop(&self) -> String {
        let shop = self.repository("shop");
        self.say("talk-old", "shop", &[OLD, FONT]);
        shop
    }

    /// 장부가 이 프로젝트의 저장소를 식별자로 안다.
    fn knows(&self, name: &str) -> bool {
        let places = self.project(name).places;
        let mut places = places.iter();
        places.any(|it| matches!(it, ProjectPlace::Repository { .. }))
    }

    /// 폴더의 이름을 바꾸고 거기에서 새 대화를 한다. 대화가 없는 동안에도 새 저장소로 보지 않는다.
    fn moves(&self, shop: &str) {
        let moved = format!("{shop}-moved");
        std::fs::rename(shop, &moved).unwrap();
        self.work_in(&[&moved]);
        assert_eq!(self.new_folders(), [""; 0]);
        self.say("talk-new", "shop-moved", &[NEW]);
    }

    /// 이름이 `shop` 으로 시작하는 프로젝트의 이름, 잠금, 대화 수이다.
    fn shops(&self) -> Vec<(String, bool, u64)> {
        let projects = self.context().list().unwrap().projects.into_iter();
        let rows = projects.map(|it| (it.project.name, it.project.locked, it.talks));
        rows.filter(|it| it.0.starts_with("shop")).collect()
    }

    fn lends_nothing_of_the_shop(&self) {
        let found = self.context().find(find("간판")).unwrap();
        assert!(found.has_locked && found.excerpts.is_empty() && found.pieces.is_empty());
    }
}

#[test]
fn a_repository_that_a_person_locked_stays_locked_in_another_folder() {
    let world = World::new();
    let shop = world.shop();
    world.turn_on();
    world.collected(4);
    assert!(!has_identity(&shop));
    let source = talk_item("talk-old", 1);
    let kept = piece(&world.project("shop"), SourceKind::Talk, &source, FONT);
    world.context().put_piece(kept).unwrap();
    world.lock("shop");
    until("an identity", || world.knows("shop"));
    world.moves(&shop);
    assert_eq!(world.shops(), [("shop".into(), true, 2)]);
    world.collected(5);
    world.lends_nothing_of_the_shop();
    // 옮긴 자리도 안다. 잠금을 풀면 앞의 조각과 두 대화가 함께 나온다.
    let shop = world.project("shop");
    let places = shop.places.iter().map(|it| match it {
        ProjectPlace::Repository { workspace, .. } => Path::new(workspace).file_name().unwrap(),
        ProjectPlace::Folder { path } => panic!("{path}"),
    });
    assert_eq!(places.collect::<Vec<_>>(), ["shop", "shop-moved"]);
    let unlock = LockRequest {
        project_id: shop.id,
        locked: false,
        expected_generation: shop.generation,
    };
    world.context().lock(unlock).unwrap();
    assert_eq!(world.texts("간판").len(), 2);
    let found = world.context().find(find("글꼴")).unwrap();
    assert_eq!(found.pieces[0].text, FONT);
}

/// 켤 때 고른 것도 사람이 잠근 것이다.
#[test]
fn a_repository_that_was_locked_while_turning_on_stays_locked_too() {
    let world = World::new();
    let shop = world.shop();
    let id = world.project("shop").id;
    let choice = ConfigureRequest {
        enabled: true,
        locked_projects: vec![id],
    };
    world.context().configure(choice).unwrap();
    until("an identity", || world.knows("shop"));
    world.moves(&shop);
    assert_eq!(world.shops(), [("shop".into(), true, 2)]);
}

/// 만들지 못하면 경로로만 잠근다. 나중에 Akra 가 저장소를 열어 식별자가 생기면 그때 배운다.
#[test]
fn a_lock_by_path_learns_the_identity_when_it_appears() {
    let world = World::new();
    let shop = world.shop();
    let marker = Path::new(&shop).join(".git/akra-repository-id");
    std::fs::create_dir(&marker).unwrap();
    world.turn_on();
    world.collected(4);
    world.lock("shop");
    world.lock("sample-memo");
    world.collected(4);
    world.lends_nothing_of_the_shop();
    assert!(!world.knows("shop"));
    std::fs::remove_dir(&marker).unwrap();
    identify(&shop);
    assert!(world.knows("shop"));
    world.moves(&shop);
    assert_eq!(world.shops(), [("shop".into(), true, 2)]);
}

/// 사람이 한 일이 아니므로 `.git` 에 쓰지 않는다. 옮긴 폴더에서도 Claude Code 만 쓰면 다시 저절로 잠긴다.
#[test]
fn a_repository_that_locked_itself_is_not_written_to_and_locks_itself_again() {
    let world = World::new();
    let shop = world.repository("shop");
    world.turn_on();
    world.context().set_claude(true).unwrap();
    world.collected(3);
    world.claude.wrote("old", &shop, OLD);
    assert_eq!(world.shops(), [("shop".into(), true, 1)]);
    world.collected(4);
    let moved = format!("{shop}-moved");
    std::fs::rename(&shop, &moved).unwrap();
    world.claude.wrote("new", &moved, NEW);
    assert!(world.shops().iter().all(|(_, locked, _)| *locked));
    assert_eq!(world.shops().len(), 2);
    world.collected(5);
    world.lends_nothing_of_the_shop();
    assert!(!has_identity(&moved));
}

/// 식별자가 없을 때 옮겼으므로 저장소 하나에 프로젝트가 둘이다. 식별자는 잠근 쪽만 안다. 앞의 폴더로 되돌리면 폴더는 잠기지
/// 않은 쪽에도 맞는다. 그래도 잊은 쪽이나 잠근 쪽이 이긴다. 자리를 배운 뒤의 두 번째 대화도 같다.
#[test]
fn a_folder_that_an_unlocked_project_knew_belongs_to_the_forgotten_or_locked_one() {
    for forgets in [true, false] {
        let world = World::new();
        let shop = world.shop();
        world.turn_on();
        world.collected(4);
        let moved = format!("{shop}-moved");
        std::fs::rename(&shop, &moved).unwrap();
        world.say("talk-new", "shop-moved", &[NEW]);
        assert_eq!(world.shops().len(), 2);
        world.collected(5);
        world.lock("shop-moved");
        until("an identity", || world.knows("shop-moved"));
        if forgets {
            world.forget("shop-moved");
        }
        std::fs::rename(&moved, &shop).unwrap();
        for (talks, id) in [(2, "talk-back"), (3, "talk-again")] {
            world.say(id, "shop", &[NEW]);
            let mut expected = vec![("shop".to_owned(), false, 1)];
            if !forgets {
                expected.push(("shop-moved".to_owned(), true, talks));
            }
            let mut shops = world.shops();
            shops.sort();
            assert_eq!(shops, expected);
            world.collected(if forgets { 4 } else { 4 + talks });
        }
        assert!(!world.knows("shop"));
        assert_eq!(world.stored(NEW), !forgets);
        assert_eq!(world.texts("간판"), [OLD]);
    }
}

/// 잠글 때 만든 식별자 때문에 잊은 저장소가 돌아오지 않는다. 잊은 뒤에 폴더를 옮겨도, 식별자가 생겨도 같다.
#[test]
fn a_forgotten_repository_does_not_come_back_with_its_identity() {
    for locks in [true, false] {
        let world = World::new();
        let shop = world.shop();
        world.turn_on();
        world.collected(4);
        if locks {
            world.lock("shop");
            until("an identity", || world.knows("shop"));
        }
        world.forget("shop");
        assert_eq!(has_identity(&shop), locks);
        identify(&shop);
        world.say("talk-later", "shop", &[NEW]);
        assert_eq!(world.shops(), []);
        if locks {
            world.moves(&shop);
            assert_eq!(world.shops(), []);
        }
        world.collected(3);
        assert!(!world.stored(OLD) && !world.stored(NEW));
    }
}
