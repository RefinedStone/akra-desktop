//! 잠근 저장소의 폴더를 옮겨도 잠겨 있다 (#4700). 저장소는 처음에 Codex 나 Claude Code 에서만 써서 식별자가 없다.
use super::new_folders::identify;
use super::*;

const OLD: &str = "간판은 나무로 합니다";
const FONT: &str = "글꼴은 고딕으로 합니다";
const NEW: &str = "간판은 돌로 바꿉니다";

fn has_identity(folder: &str) -> bool {
    Path::new(folder).join(".git/akra-repository-id").exists()
}

/// 사람이 하듯이 통째로 복사한다. Windows 의 복사는 그 자리의 권한을 물려받는다. 다른 곳에서는 권한을 넓혀 흉내 낸다.
fn copy(from: &str, to: &str) {
    #[cfg(windows)]
    let [shell, option, script] = [
        "powershell",
        "-Command",
        "Copy-Item -Recurse -Force -LiteralPath $env:FROM -Destination $env:TO",
    ];
    #[cfg(unix)]
    let [shell, option, script] = [
        "sh",
        "-c",
        r#"cp -R "$FROM" "$TO" && find "$TO" -name akra-repository-id -exec chmod 644 {} +"#,
    ];
    let mut command = std::process::Command::new(shell);
    command.args([option, script]);
    command.env("FROM", from).env("TO", to);
    let output = crate::subprocess::command_output(&mut command, "copy").unwrap();
    assert!(output.status.success(), "{output:?}");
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

/// 폴더를 복사하고 앞의 것을 지웠다 (#4723): 백업에서 되돌리거나 다른 드라이브로 옮긴 것과 같다.
#[test]
fn a_copy_of_a_locked_or_forgotten_repository_is_locked_or_forgotten() {
    for forgets in [false, true] {
        let world = World::new();
        let shop = world.shop();
        world.turn_on();
        world.collected(4);
        world.lock("shop");
        until("an identity", || world.knows("shop"));
        if forgets {
            world.forget("shop");
        }
        let copied = format!("{shop}-copy");
        copy(&shop, &copied);
        std::fs::remove_dir_all(&shop).unwrap();
        world.work_in(&[&copied]);
        assert_eq!(world.new_folders(), [""; 0]);
        if !forgets {
            world.say("talk-copy", "shop-copy", &[NEW]);
            assert_eq!(world.shops(), [("shop".into(), true, 2)]);
        }
        std::fs::rename(&copied, format!("{copied}-moved")).unwrap();
        world.say("talk-moved", "shop-copy-moved", &[NEW]);
        if forgets {
            assert_eq!(world.shops(), []);
            world.collected(3);
            assert!(!world.stored(NEW));
        } else {
            assert_eq!(world.shops(), [("shop".into(), true, 3)]);
            world.collected(6);
            world.lends_nothing_of_the_shop();
        }
    }
}

/// 다른 사람이 식별자를 잠기지 않은 저장소의 것으로 바꾸었다. 폴더가 이긴다.
#[test]
fn another_identity_does_not_free_a_locked_or_forgotten_folder() {
    for forgets in [false, true] {
        let world = World::new();
        let shop = world.shop();
        let other = world.repository("other");
        world.say("talk-other", "other", &["문은 파랗게 합니다"]);
        for folder in [&shop, &other] {
            identify(folder);
        }
        world.turn_on();
        world.collected(5);
        world.lock("shop");
        if forgets {
            world.forget("shop");
        }
        let marker = |folder: &str| format!("{folder}/.git/akra-repository-id");
        std::fs::remove_file(marker(&shop)).unwrap();
        copy(&marker(&other), &marker(&shop));
        world.say("talk-new", "shop", &[NEW]);
        let expected = [("shop".to_owned(), true, 2)];
        assert_eq!(world.shops(), &expected[usize::from(forgets)..]);
        world.collected(if forgets { 4 } else { 6 });
        assert_eq!(world.texts("간판"), [""; 0]);
        assert!(!world.project("other").locked);
    }
}

/// 식별자를 읽지 못해 경로로만 안 저장소이다. 뒤에 통째로 복사한 것처럼 된다.
fn blocked(world: &World, name: &str) -> PathBuf {
    let marker = Path::new(&world.repository(name)).join(".git/akra-repository-id");
    std::fs::create_dir(&marker).unwrap();
    marker
}

fn becomes_a_copy(marker: &Path, of: &str) {
    std::fs::remove_dir(marker).unwrap();
    identify(of);
    let from = format!("{of}/.git/akra-repository-id");
    copy(&from, marker.to_str().unwrap());
}

/// 본래 저장소의 대화가 없으면, 경로로만 잠근 사본도 식별자를 배운다. 그래서 이름을 바꾸어도 잠겨 있다.
#[test]
fn a_copy_that_was_locked_by_its_path_stays_locked_in_another_folder() {
    let world = World::new();
    let original = world.repository("original");
    let marker = blocked(&world, "shop");
    world.say("talk-old", "shop", &[OLD]);
    // 읽지 못하는 식별자이다. 켜기 전에도 잠긴 것으로 보이고 까닭이 있다.
    let row = || {
        let mut projects = world.context().list().unwrap().projects.into_iter();
        let row = projects.find(|it| it.project.name == "shop").unwrap();
        (row.project.locked, row.repository_unclear)
    };
    assert_eq!(row(), (true, true));
    world.turn_on();
    world.collected(4);
    assert_eq!(row(), (true, true));
    becomes_a_copy(&marker, &original);
    assert_eq!(row(), (true, false));
    assert!(world.knows("shop"));
    world.moves(&world.folder("shop"));
    assert_eq!(world.shops(), [("shop".into(), true, 2)]);
}

/// 저장소와 사본을 따로 모은 뒤이다. 저장소의 말은 사본의 잠금을 따르지 않는다. 따르면 사본의 잠금만 풀어도 나간다.
#[test]
fn the_original_keeps_its_own_lock_when_its_copy_was_listed_apart() {
    for copy_is_first in [true, false] {
        let world = World::new();
        let shop = world.repository("shop");
        let marker = blocked(&world, "shop-copy");
        let mut talks = [("talk-copy", "shop-copy", FONT), ("talk-old", "shop", OLD)];
        if copy_is_first {
            talks.reverse();
        }
        for (id, name, text) in talks {
            world.say(id, name, &[text]);
        }
        world.turn_on();
        world.collected(5);
        becomes_a_copy(&marker, &shop);
        let mut shops = world.shops();
        shops.sort();
        assert_eq!(
            shops,
            [("shop".into(), false, 1), ("shop-copy".into(), true, 1)]
        );
        assert!(world.knows("shop") && !world.knows("shop-copy"));

        world.say("talk-new", "shop", &[NEW]);
        world.collected(6);
        world.lock("shop");
        world.say("talk-later", "shop", &[NEW]);
        world.collected(7);
        let copied = world.project("shop-copy");
        let unlock = LockRequest {
            project_id: copied.id,
            locked: false,
            expected_generation: copied.generation,
        };
        world.context().lock(unlock).unwrap();
        assert_eq!(world.texts("간판"), [""; 0]);
        assert_eq!(world.texts("글꼴"), [FONT]);
    }
}
