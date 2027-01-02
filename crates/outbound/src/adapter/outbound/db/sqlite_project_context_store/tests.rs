use std::fs;
use std::sync::Barrier;

use super::*;
use crate::domain::project_context::{
    PieceAuthor, PieceKind, ProjectPlace, ReadPiece, ReadState, SourceKind,
};

const SECRET: &str = "password: hunter2hunter2";
const LEDGER: &str = "context.sqlite";
const JOURNAL: &str = "context.sqlite-journal";

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let name = format!("akra-project-context-{:032x}", rand::random::<u128>());
        Self(crate::test_utils::platform_safe_temp_dir().join(name))
    }

    /// 새로 연 장부이다. Gateway 를 다시 켠 것과 같다.
    fn open(&self) -> SqliteProjectContextStore {
        SqliteProjectContextStore::new(&self.0)
    }

    /// 프로젝트 `a` 와 `b` 를 적고 켠 장부이다.
    fn enabled(&self) -> SqliteProjectContextStore {
        let store = self.open();
        store.add_projects(&[project("a"), project("b")]).unwrap();
        store.configure(true, &[], false).unwrap();
        store
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join("context").join(name)
    }

    fn ledger(&self) -> PathBuf {
        self.file(LEDGER)
    }

    /// 장부 폴더의 모든 파일에서 이 글을 찾는다. 빈 쪽도 본다.
    fn holds(&self, text: &str) -> bool {
        fs::read_dir(self.0.join("context")).unwrap().any(|entry| {
            let bytes = fs::read(entry.unwrap().path()).unwrap();
            bytes
                .windows(text.len())
                .any(|window| window == text.as_bytes())
        })
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project(id: &str) -> Project {
    Project {
        id: id.into(),
        name: format!("이름-{id}"),
        aliases: vec![format!("별명-{id}")],
        places: vec![
            ProjectPlace::Repository {
                repository_id: format!("저장소-{id}").into(),
                workspace: format!("/지어낸/작업/{id}"),
            },
            ProjectPlace::Folder {
                path: format!("/지어낸/폴더/{id}"),
            },
        ],
        locked: false,
        generation: 0,
    }
}

/// 잊은 `project(id)` 의 저장소를 식별자로 다시 찾지 않게 하는 표식이다.
fn marker_of_the_repository(forgotten: &ForgottenProject) -> ForgottenProject {
    ForgottenProject {
        project_id: project_id_of(&format!("저장소-{}", forgotten.project_id)),
        ..forgotten.clone()
    }
}

fn decision(project_id: &str, id: &str, text: &str) -> Piece {
    Piece {
        id: id.into(),
        project_id: project_id.into(),
        kind: PieceKind::Decision,
        ask: Some(format!("{text} 의 물음")),
        text: text.into(),
        source_kind: SourceKind::Talk,
        source_ref: format!("codex:대화-{id}:말"),
        source_version: Some("v1".into()),
        seen_at: 1_800_000_000_000,
        said_at: None,
        author: PieceAuthor::Bot {
            work_id: "일-1".into(),
        },
        covered_by: None,
        pinned: false,
    }
}

fn reference(piece: &Piece) -> PieceRef {
    PieceRef {
        piece_id: piece.id.clone(),
        project_id: piece.project_id.clone(),
    }
}

fn lend(attempt_id: &str, piece: &Piece) -> Lend {
    Lend {
        work_id: "일-1".into(),
        attempt_id: attempt_id.into(),
        piece: ReadPiece::from(piece),
        at: 1_800_000_000_001,
    }
}

fn generation(project_id: &str, generation: u64) -> ProjectGeneration {
    ProjectGeneration {
        project_id: project_id.into(),
        generation,
    }
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| (*id).into()).collect()
}

/// 앞의 판이 적은 조각에는 말한 때의 칸이 없다.
#[test]
fn a_piece_written_before_talk_dates_is_read_and_can_be_changed() {
    let home = Home::new();
    let store = home.enabled();
    let old = decision("a", "앞", "상자는 종이로 한다");
    store.save_piece(&old, None, 0).unwrap();
    let ledger = rusqlite::Connection::open(home.ledger()).unwrap();
    let payload: String = ledger
        .query_row("SELECT payload FROM pieces", [], |row| row.get(0))
        .unwrap();
    assert!(!payload.contains("saidAt"), "{payload}");
    let dated = Piece {
        said_at: Some(1_790_000_000_000),
        ..decision("a", "뒤", "상자는 천으로 한다")
    };
    store.save_piece(&dated, Some(&reference(&old)), 0).unwrap();
    let covered = Piece {
        covered_by: Some(dated.id.clone()),
        ..old
    };
    assert_eq!(home.open().pieces(&ids(&["a"])).unwrap(), [covered, dated]);
}

/// 장부에 있는 모두이다.
#[derive(Debug, PartialEq)]
struct Everything {
    status: ContextStatus,
    projects: Vec<Project>,
    pieces: Vec<Piece>,
    lends: Vec<Lend>,
    forgotten: Vec<ForgottenProject>,
}

fn everything(store: &SqliteProjectContextStore) -> Everything {
    Everything {
        status: store.status().unwrap(),
        projects: store.projects().unwrap(),
        pieces: store.pieces(&ids(&["a", "b"])).unwrap(),
        lends: store
            .read(|tx| rows(tx, "SELECT payload FROM lends ORDER BY rowid", []))
            .unwrap(),
        forgotten: store.forgotten().unwrap(),
    }
}

fn assert_stale<T: std::fmt::Debug>(result: StoreResult<T>) {
    assert!(
        matches!(result, Err(ProjectContextStoreError::Stale)),
        "{result:?}"
    );
}

fn assert_storage<T: std::fmt::Debug>(result: StoreResult<T>) {
    assert!(
        matches!(result, Err(ProjectContextStoreError::Storage(_))),
        "{result:?}"
    );
}

#[test]
fn reading_without_a_ledger_is_off_and_empty_and_makes_no_file() {
    let home = Home::new();
    let store = home.open();
    assert_eq!(
        everything(&store),
        Everything {
            status: ContextStatus::default(),
            projects: vec![],
            pieces: vec![],
            lends: vec![],
            forgotten: vec![],
        }
    );
    let piece = reference(&decision("a", "1", "글"));
    assert_eq!(store.project("a").unwrap(), None);
    assert_eq!(store.piece(&piece).unwrap(), None);
    assert_eq!(store.lends(&piece).unwrap(), []);
    assert_eq!(store.attempt_lends(&ids(&["시도"])).unwrap(), []);
    assert!(!store.status().unwrap().enabled);
    assert!(!home.0.exists());

    // 파일이 없을 때 연 장부도 뒤에 생긴 파일을 읽는다.
    home.enabled();
    assert!(store.status().unwrap().enabled);
}

#[cfg(unix)]
#[test]
fn only_the_user_reads_the_ledger() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new();
    let store = home.enabled();
    let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(home.ledger()), 0o600);
    assert_eq!(mode(home.0.join("context")), 0o700);
    drop(store);

    fs::set_permissions(home.ledger(), fs::Permissions::from_mode(0o644)).unwrap();
    assert_storage(home.open().status());
    assert_storage(home.open().configure(true, &[], false));
}

#[test]
fn turning_on_only_adds_locks_and_refuses_an_unknown_project() {
    let home = Home::new();
    let store = home.open();
    store.add_projects(&[project("a"), project("b")]).unwrap();
    let before = everything(&store);
    // 아는 id 를 먼저 잠근 뒤에 거절해도 그 잠금이 남지 않는다.
    assert_stale(store.configure(true, &ids(&["a", "없음"]), false));
    assert_eq!(everything(&home.open()), before);

    assert!(store.configure(true, &ids(&["a"]), false).unwrap().enabled);
    let locked = |store: &SqliteProjectContextStore| -> Vec<bool> {
        let projects = store.projects().unwrap();
        projects.iter().map(|project| project.locked).collect()
    };
    assert_eq!(locked(&store), [true, false]);
    // 목록에 없는 잠금은 끄거나 다시 켜도 풀리지 않는다.
    assert!(!store.configure(false, &[], false).unwrap().enabled);
    assert!(store.configure(true, &ids(&["b"]), false).unwrap().enabled);
    assert_eq!(locked(&home.open()), [true, true]);
    assert_stale(store.configure(false, &ids(&["없음"]), false));
    assert!(home.open().status().unwrap().enabled);
}

#[test]
fn first_use_enables_only_codex_and_never_overwrites_an_earlier_writer() {
    let home = Home::new();
    let late = home.open();
    let first = home.open();
    first.enable_on_first_use().unwrap();
    assert_eq!(
        home.open().status().unwrap(),
        ContextStatus {
            enabled: true,
            ..ContextStatus::default()
        }
    );
    first
        .save_progress(&ReadProgress {
            state: ReadState::Stopped,
            ..ReadProgress::default()
        })
        .unwrap();
    let off = first.configure(false, &[], false).unwrap();
    late.enable_on_first_use().unwrap();
    assert_eq!(home.open().status().unwrap(), off);
    assert!(!off.enabled);
    assert_eq!(off.progress.state, ReadState::Stopped);

    let existing = Home::new();
    existing.open().add_projects(&[project("a")]).unwrap();
    existing.open().enable_on_first_use().unwrap();
    assert!(!existing.open().status().unwrap().enabled);
}

#[test]
fn progress_never_changes_whether_it_is_on() {
    let home = Home::new();
    let store = home.enabled();
    let progress = ReadProgress {
        state: ReadState::Stopped,
        read_talks: 3,
        failed_talks: 1,
        total_talks: 9,
    };
    store.save_progress(&progress).unwrap();
    let status = |enabled| ContextStatus {
        enabled,
        progress,
        claude_talks: false,
    };
    assert_eq!(home.open().status().unwrap(), status(true));
    // 켜고 끄기는 읽은 만큼을 바꾸지 않고, 끈 뒤의 늦은 쓰기는 다시 켜지 않는다.
    assert_eq!(store.configure(false, &[], false).unwrap(), status(false));
    store.save_progress(&progress).unwrap();
    assert_eq!(home.open().status().unwrap(), status(false));
}

/// 앞 판의 Gateway 가 쓴 장부에는 이 칸이 없고, 앞 판은 모르는 칸이 있는 장부를 읽지 않는다.
#[test]
fn only_a_ledger_with_consent_has_the_claude_field() {
    let home = Home::new();
    let store = home.enabled();
    let written = || -> Value {
        let ledger = rusqlite::Connection::open(home.ledger()).unwrap();
        let read = ledger.query_row("SELECT payload FROM status", [], |row| {
            row.get::<_, String>(0)
        });
        serde_json::from_str(&read.unwrap()).unwrap()
    };
    assert!(written().get("claudeTalks").is_none());
    assert!(!home.open().status().unwrap().claude_talks);
    assert!(store.configure(true, &[], true).unwrap().claude_talks);
    store.save_progress(&ReadProgress::default()).unwrap();
    assert_eq!(written()["claudeTalks"], true);
    assert!(home.open().status().unwrap().claude_talks);
    // 끄면서 남기지 않는다.
    assert!(!store.configure(false, &[], true).unwrap().claude_talks);
    assert!(written().get("claudeTalks").is_none());
}

#[test]
fn adding_projects_leaves_what_the_person_changed() {
    let home = Home::new();
    let store = home.enabled();
    let changed = Project {
        name: "사람이 고친 이름".into(),
        aliases: vec!["사람이 부르는 이름".into()],
        locked: true,
        ..project("a")
    };
    // 사람의 화면이 읽은 뒤에 모으기가 더한 자리는 남는다.
    let before_places = Project {
        places: vec![],
        ..changed.clone()
    };
    store.save_project(&before_places, 0).unwrap();

    let found = Project {
        generation: 7,
        ..project("a")
    };
    store.add_projects(&[found, project("c")]).unwrap();
    assert_eq!(
        home.open().projects().unwrap(),
        [changed, project("b"), project("c")]
    );

    // 세대가 다르거나 장부에 없는 프로젝트는 고치지 않는다.
    let next = Project {
        generation: 1,
        ..project("b")
    };
    assert_stale(store.save_project(&project("b"), 1));
    assert_stale(store.save_project(&next, 0));
    assert_stale(store.save_project(&project("d"), 0));
    assert_eq!(store.project("b").unwrap(), Some(project("b")));
}

#[test]
fn a_place_is_added_once_and_only_to_a_project_that_is_there() {
    let home = Home::new();
    let store = home.enabled();
    store.configure(true, &ids(&["a"]), false).unwrap();
    let path = "/지어낸/폴더/a";
    let place = |repository_id: &str, workspace: &str| ProjectPlace::Repository {
        repository_id: repository_id.into(),
        workspace: workspace.into(),
    };
    let (learned, moved) = (place("새 저장소", path), place("새 저장소", "/옮긴/a"));
    for place in [&learned, &moved, &learned, &moved] {
        store.add_place("a", place).unwrap();
    }
    let a = Project {
        places: vec![project("a").places[0].clone(), learned, moved],
        locked: true,
        ..project("a")
    };
    assert_eq!(home.open().projects().unwrap(), [a, project("b")]);

    let secret = store.add_place("a", &place("새 저장소", SECRET));
    assert!(matches!(
        secret,
        Err(ProjectContextStoreError::SecretInText)
    ));
}

/// `b` 는 자리로, `c` 는 `id` 로 자기 저장소를 안다. 잠긴 `d` 만 그것을 함께 배운다.
#[test]
fn an_identity_of_two_projects_belongs_to_the_forgotten_one_and_then_to_the_locked_one() {
    let home = Home::new();
    let store = home.enabled();
    let id_of_c = project_id_of("저장소-c");
    let folder_only = |id: &str| Project {
        places: project(id).places.split_off(1),
        ..project(id)
    };
    let c = Project {
        id: id_of_c.clone(),
        ..folder_only("c")
    };
    store.add_projects(&[c.clone(), folder_only("d")]).unwrap();
    store.configure(true, &ids(&["d"]), false).unwrap();
    let [of_b, of_c] = ["b", "c"].map(|id| project(id).places[0].clone());
    for id in ["a", "d"] {
        store.add_place(id, &of_b).unwrap();
        store.add_place(id, &of_c).unwrap();
    }
    assert_eq!(store.project("a").unwrap(), Some(project("a")));
    let places = store.project("d").unwrap().unwrap().places;
    assert_eq!(places[1..], [of_b.clone(), of_c]);

    // 잊은 `d` 의 저장소는 `b` 가 옮긴 폴더에서도 배우지 않는다. 장부에 따로 있는 `c` 는 잊지 않는다.
    store.forget("d", 0, &[]).unwrap();
    let forgotten = store.forgotten().unwrap().into_iter();
    let forgotten: Vec<_> = forgotten.map(|it| it.project_id).collect();
    assert_eq!(forgotten, ["d".to_owned(), project_id_of("저장소-b")]);
    let moved = ProjectPlace::Repository {
        repository_id: "저장소-b".into(),
        workspace: "/옮긴/b".into(),
    };
    store.add_place("b", &moved).unwrap();
    let all = [project("a"), project("b"), c];
    assert_eq!(store.projects().unwrap(), all);
}

/// 잠근 직후에 잊으면 식별자는 잊은 뒤에 온다.
#[test]
fn an_identity_that_comes_after_a_forget_is_forgotten_too() {
    let home = Home::new();
    let store = home.open();
    let folder = Project {
        places: project("a").places.split_off(1),
        ..project("a")
    };
    store.add_projects(&[folder]).unwrap();
    store.configure(true, &[], false).unwrap();
    let forgotten = store.forget("a", 0, &ids(&["codex:대화-1"])).unwrap();
    assert_eq!(store.forgotten().unwrap(), std::slice::from_ref(&forgotten));
    for _ in 0..2 {
        store.add_place("a", &project("a").places[0]).unwrap();
        let both = [forgotten.clone(), marker_of_the_repository(&forgotten)];
        assert_eq!(home.open().forgotten().unwrap(), both);
    }
    store.add_place("모름", &project("b").places[0]).unwrap();
    assert_eq!(store.forgotten().unwrap().len(), 2);
    assert!(store.projects().unwrap().is_empty());
}

/// 잊은 저장소에서 더 말했다 (#4727).
#[test]
fn a_talk_that_comes_after_a_forget_is_forgotten_once() {
    let home = Home::new();
    let store = home.open();
    store.add_projects(&["a", "b"].map(project)).unwrap();
    store.configure(true, &[], false).unwrap();
    let forgotten = store.forget("a", 0, &ids(&["codex:대화-1"])).unwrap();
    for _ in 0..2 {
        for project_id in ["a", "b"] {
            let later = ids(&["codex:대화-1", "codex:대화-2"]);
            store.forget_talks(project_id, &later).unwrap();
        }
    }
    let both = ForgottenProject {
        source_ids: ids(&["codex:대화-1", "codex:대화-2"]),
        ..forgotten.clone()
    };
    let expected = [both, marker_of_the_repository(&forgotten)];
    assert_eq!(home.open().forgotten().unwrap(), expected);
}

#[test]
fn a_piece_without_a_source_is_refused() {
    let home = Home::new();
    let store = home.enabled();
    for source_ref in ["", " \n"] {
        let piece = Piece {
            source_ref: source_ref.into(),
            ..decision("a", "1", "출처 없는 글")
        };
        assert_storage(store.save_piece(&piece, None, 0));
    }
    assert_eq!(store.pieces(&ids(&["a"])).unwrap(), []);
    assert!(!home.holds("출처 없는 글"));
}

#[test]
fn only_pieces_of_allowed_projects_are_read() {
    let home = Home::new();
    let store = home.enabled();
    let quoted = "따옴표\"와 ' 가 든 id";
    store.add_projects(&[project(quoted)]).unwrap();
    let pieces = ["a", "b", quoted].map(|id| decision(id, "같은 id", "글"));
    for piece in &pieces {
        store.save_piece(piece, None, 0).unwrap();
    }
    let read = |allowed: &[&str]| store.pieces(&ids(allowed)).unwrap();
    assert_eq!(read(&[]), []);
    assert_eq!(read(&["없음"]), []);
    assert_eq!(read(&["b"]), pieces[1..2]);
    assert_eq!(read(&[quoted, "a"]), [pieces[0].clone(), pieces[2].clone()]);
}

#[test]
fn a_covered_piece_stays_and_is_written_with_the_new_one() {
    let home = Home::new();
    let store = home.enabled();
    let old = decision("a", "앞", "앞의 결정");
    let new = decision("a", "뒤", "뒤의 결정");
    store.save_piece(&old, None, 0).unwrap();

    // 덮지 못하면 새 조각도 남지 않는다.
    let before = everything(&store);
    let missing = reference(&decision("a", "없음", "글"));
    assert_stale(store.save_piece(&new, Some(&missing), 0));
    assert_storage(store.save_piece(&decision("b", "뒤", "글"), Some(&reference(&old)), 0));
    assert_stale(store.save_piece(&new, Some(&reference(&new)), 0));
    assert_stale(store.save_piece(&new, Some(&reference(&old)), 1));
    assert_eq!(everything(&store), before);

    store.save_piece(&new, Some(&reference(&old)), 0).unwrap();
    let covered = Piece {
        covered_by: Some("뒤".into()),
        ..old.clone()
    };
    let store = home.open();
    assert_eq!(
        store.pieces(&ids(&["a"])).unwrap(),
        [covered.clone(), new.clone()]
    );
    // 덮이기 전에 읽은 사본도, 두 번째 덮기도, 서로 덮기도 지금 것을 바꾸지 못한다.
    let third = decision("a", "셋", "셋째 결정");
    assert_stale(store.save_piece(&old, None, 0));
    assert_stale(store.save_piece(&third, Some(&reference(&old)), 0));
    assert_stale(store.save_piece(&old, Some(&reference(&new)), 0));
    assert_eq!(
        store.pieces(&ids(&["a"])).unwrap(),
        [covered.clone(), new.clone()]
    );

    // 덮은 조각을 지워도 앞의 조각이 저절로 지금 것이 되지 않는다.
    store.delete_piece(&reference(&new), 0).unwrap();
    assert_eq!(store.pieces(&ids(&["a"])).unwrap(), [covered]);
}

#[test]
fn a_lend_keeps_the_text_of_that_time_and_is_written_once() {
    let home = Home::new();
    let store = home.enabled();
    let piece = decision("a", "1", "빌려준 글");
    let other = decision("b", "1", "다른 프로젝트의 글");
    store.save_piece(&piece, None, 0).unwrap();
    store.save_piece(&other, None, 0).unwrap();
    let first = [lend("시도-1", &piece), lend("시도-1", &other)];
    let current = [generation("a", 0), generation("b", 0)];
    store.save_lends(&first, &current).unwrap();

    let edited = Piece {
        text: "고친 글".into(),
        pinned: true,
        ..piece.clone()
    };
    store.save_piece(&edited, None, 0).unwrap();
    // 같은 시도와 조각을 다시 보내면 처음 것이 남는다. 다른 시도는 고친 글을 읽었다.
    let second = lend("시도-2", &edited);
    store
        .save_lends(&[lend("시도-1", &edited), second.clone()], &current)
        .unwrap();
    let store = home.open();
    assert_eq!(store.piece(&reference(&piece)).unwrap(), Some(edited));
    assert_eq!(
        store.lends(&reference(&piece)).unwrap(),
        [first[0].clone(), second.clone()]
    );
    assert_eq!(store.attempt_lends(&ids(&["시도-1"])).unwrap(), first);
    assert_eq!(store.attempt_lends(&ids(&["시도-2"])).unwrap(), [second]);
    assert_eq!(store.attempt_lends(&[]).unwrap(), []);

    // 하나라도 세대가 다르거나 빠졌으면 아무것도 적지 않는다.
    let before = everything(&store);
    let batch = [lend("시도-3", &piece), lend("시도-3", &other)];
    for stale in [
        vec![generation("a", 0), generation("b", 1)],
        vec![generation("a", 0)],
    ] {
        assert_stale(store.save_lends(&batch, &stale));
    }
    assert_eq!(everything(&store), before);

    // 조각을 지워도 적은 빌림은 남고, 늦은 빌림은 지운 글을 되돌리지 못한다.
    store.delete_piece(&reference(&piece), 0).unwrap();
    assert_stale(store.save_lends(&batch, &current));
    store.save_lends(&first, &current).unwrap();
    assert_eq!(store.lends(&reference(&piece)).unwrap().len(), 2);
}

/// SQLite 는 쪽을 나누거나 합칠 때 옮긴 줄의 앞 사본을 가끔 남긴다. `secure_delete` 는 그 사본을 지우지 않는다.
/// 같은 모양을 늘 만들려고 그 설정을 끄고 줄의 사본을 넣었다가 뺀다.
fn leave_copies(store: &SqliteProjectContextStore) {
    change_file(
        store,
        "PRAGMA secure_delete = OFF;
         INSERT INTO projects SELECT 'x'||id,payload FROM projects;
         DELETE FROM projects WHERE id LIKE 'x%';
         INSERT INTO pieces SELECT 'x'||project_id,id,payload FROM pieces;
         DELETE FROM pieces WHERE project_id LIKE 'x%';
         INSERT INTO lends SELECT 'x'||attempt_id,project_id,piece_id,payload FROM lends;
         DELETE FROM lends WHERE attempt_id LIKE 'x%';
         PRAGMA secure_delete = ON;",
    );
}

#[test]
fn a_forgotten_project_does_not_come_back() {
    let home = Home::new();
    let store = home.enabled();
    let current = [generation("a", 0), generation("b", 0)];
    let [piece, kept] = ["a", "b"].map(|id| decision(id, "1", &format!("앞의 글-{id}")));
    for piece in [&piece, &kept] {
        store.save_piece(piece, None, 0).unwrap();
        store.save_lends(&[lend("시도", piece)], &current).unwrap();
        let new = decision(&piece.project_id, "2", "뒤의 글");
        store.save_piece(&new, Some(&reference(piece)), 0).unwrap();
    }
    leave_copies(&store);
    let before = everything(&store);
    let texts = ["이름-a", "별명-a", "저장소-a", "/폴더/a", "앞의 글-a"];
    for text in texts {
        assert!(home.holds(text), "{text}");
    }

    assert_stale(store.forget("a", 1, &[]));
    assert_stale(store.forget("없음", 0, &[]));
    assert_eq!(everything(&store), before);
    let forgotten = ForgottenProject {
        project_id: "a".into(),
        generation: 1,
        source_ids: ids(&["codex:대화-1", "claude:대화-2"]),
    };
    assert_eq!(
        store.forget("a", 0, &forgotten.source_ids).unwrap(),
        forgotten
    );
    drop(store);

    let store = home.open();
    let after = Everything {
        status: before.status,
        projects: vec![project("b")],
        pieces: store.pieces(&ids(&["b"])).unwrap(),
        lends: vec![lend("시도", &kept)],
        forgotten: vec![forgotten.clone(), marker_of_the_repository(&forgotten)],
    };
    assert_eq!(after.pieces, before.pieces[2..]);
    assert_eq!(everything(&store), after);
    // 처음 세대로 다시 넣으려 해도 들어가지 않으므로, 잊기 전에 시작한 일의 늦은 결과가 통과하지 못한다.
    for late in [0, 1] {
        let project = Project {
            generation: late,
            ..project("a")
        };
        store.add_projects(std::slice::from_ref(&project)).unwrap();
        assert_stale(store.save_project(&project, late));
        assert_stale(store.save_piece(&piece, None, late));
        assert_stale(store.save_lends(&[lend("늦은", &piece)], &[generation("a", late)]));
        assert_stale(store.delete_piece(&reference(&piece), late));
        assert_stale(store.forget("a", late, &[]));
    }
    assert_stale(store.configure(true, &ids(&["a"]), false));
    assert_eq!(everything(&home.open()), after);
    for text in texts {
        assert!(!home.holds(text), "{text}");
    }
}

#[test]
fn the_text_of_a_deleted_or_edited_piece_leaves_the_file() {
    let home = Home::new();
    let store = home.enabled();
    let piece = decision("a", "1", "지울 글");
    let edited = decision("a", "1", "고친 글");
    let writes: [&dyn Fn() -> StoreResult<()>; 2] =
        [&|| store.save_piece(&edited, None, 0), &|| {
            store.delete_piece(&reference(&piece), 0)
        }];
    for write in writes {
        store.save_piece(&piece, None, 0).unwrap();
        leave_copies(&store);
        assert!(home.holds("지울 글"));
        write().unwrap();
        assert!(!home.holds("지울 글"));
    }
    assert_eq!(store.pieces(&ids(&["a"])).unwrap(), []);
}

#[test]
fn text_that_looks_like_a_secret_is_not_in_the_file() {
    let home = Home::new();
    let store = home.enabled();
    let piece = decision("a", "1", "글");
    store.save_piece(&piece, None, 0).unwrap();
    let before = everything(&store);

    let assert_secret = |result: StoreResult<()>| {
        let error = result.unwrap_err();
        assert!(
            matches!(error, ProjectContextStoreError::SecretInText),
            "{error:?}"
        );
        assert!(!format!("{error} {error:?}").contains("hunter2"));
    };
    let new = decision("a", "2", "새 글");
    let secrets: [fn(&mut Piece); 5] = [
        |piece| piece.text = SECRET.into(),
        |piece| piece.ask = Some(SECRET.into()),
        |piece| piece.source_ref = "https://user:hunter2hunter2@example.invalid/x".into(),
        |piece| piece.source_version = Some(SECRET.into()),
        |piece| {
            piece.author = PieceAuthor::Bot {
                work_id: SECRET.into(),
            }
        },
    ];
    for put in secrets {
        let mut secret = new.clone();
        put(&mut secret);
        // 앞의 조각을 덮은 표시도 함께 되돌린다.
        assert_secret(store.save_piece(&secret, Some(&reference(&piece)), 0));
    }
    let good = lend("시도", &piece);
    let mut bad = lend("시도-2", &piece);
    bad.piece.text = SECRET.into();
    assert_secret(store.save_lends(&[good, bad], &[generation("a", 0)]));
    let named = Project {
        name: SECRET.into(),
        ..project("c")
    };
    assert_secret(store.add_projects(&[project("d"), named]));
    assert_eq!(everything(&store), before);
    assert!(!home.holds("hunter2"));

    // 코드의 타입, 브랜치, 커밋은 비밀이 아니다.
    let ordinary = Piece {
        source_kind: SourceKind::Commit,
        source_ref: "0123456789abcdef0123456789abcdef01234567".into(),
        ..decision(
            "a",
            "3",
            "token: string 은 feat/desk-booking-by-room-number 에 있다",
        )
    };
    store.save_piece(&ordinary, None, 0).unwrap();
}

/// 쪽은 파일에 적혔지만 거래는 끝나지 않은 때의 두 파일이다. 원래의 장부에서는 거래가 끝난다.
fn stopped_halfway(
    home: &Home,
    store: &SqliteProjectContextStore,
    operation: impl FnOnce(&Transaction<'_>) -> Result<()>,
) -> Home {
    let stopped = Home::new();
    drop(stopped.enabled());
    store
        .write(|tx| {
            operation(tx)?;
            tx.cache_flush()?;
            for name in [LEDGER, JOURNAL] {
                fs::copy(home.file(name), stopped.file(name))?;
            }
            Ok(())
        })
        .unwrap();
    stopped
}

#[test]
fn a_write_that_stopped_halfway_leaves_pieces_and_lends_as_they_were() {
    let home = Home::new();
    let store = home.enabled();
    let old = decision("a", "앞", "앞의 결정");
    store.save_piece(&old, None, 0).unwrap();
    store
        .save_lends(&[lend("시도-1", &old)], &[generation("a", 0)])
        .unwrap();
    let before = everything(&store);

    let new = decision("a", "뒤", "반쯤 적은 결정");
    let stopped = stopped_halfway(&home, &store, |tx| {
        write_piece(tx, &new, Some(&reference(&old)), 0)?;
        write_lends(tx, &[lend("시도-2", &new)], &[generation("a", 0)])
    });
    assert!(stopped.holds("반쯤 적은 결정"));

    let recovered = stopped.open();
    assert_eq!(everything(&recovered), before);
    assert!(!stopped.holds("반쯤 적은 결정"));
    let after = everything(&store);
    assert_eq!((after.pieces.len(), after.lends.len()), (2, 2));
    // 멈춘 일을 다시 하면 한 번에 적은 것과 같다.
    recovered
        .save_piece(&new, Some(&reference(&old)), 0)
        .unwrap();
    recovered
        .save_lends(&[lend("시도-2", &new)], &[generation("a", 0)])
        .unwrap();
    assert_eq!(everything(&recovered), after);
}

#[test]
fn a_forget_that_stopped_halfway_forgets_nothing_until_it_is_done_again() {
    let home = Home::new();
    let store = home.enabled();
    for id in ["a", "b"] {
        let piece = decision(id, "1", &format!("글-{id}"));
        store.save_piece(&piece, None, 0).unwrap();
        store
            .save_lends(&[lend("시도", &piece)], &[generation(id, 0)])
            .unwrap();
    }
    let before = everything(&store);
    let sources = ids(&["codex:대화-1"]);
    let stopped = stopped_halfway(&home, &store, |tx| {
        write_forgotten(tx, "a", 0, &sources).map(|_| ())
    });
    // 장부에서는 이미 지워졌고, 되돌릴 쪽은 journal 에 있다.
    let half = fs::read(stopped.file(LEDGER)).unwrap();
    assert!(!String::from_utf8_lossy(&half).contains("글-a"));

    let recovered = stopped.open();
    assert_eq!(everything(&recovered), before);
    recovered.forget("a", 0, &sources).unwrap();
    assert_eq!(everything(&recovered), everything(&store));
    assert!(!stopped.holds("글-a"));
}

fn race(left: impl FnOnce() + Send, right: impl FnOnce() + Send) {
    let start = Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            left();
        });
        start.wait();
        right();
    });
}

#[test]
fn two_connections_end_the_same_whichever_writes_first() {
    let progress = ReadProgress {
        read_talks: 3,
        total_talks: 9,
        ..ReadProgress::default()
    };
    let late = decision("a", "1", "늦은 글");
    let written_or_stale = |result: StoreResult<()>| {
        assert!(
            matches!(result, Ok(()) | Err(ProjectContextStoreError::Stale)),
            "{result:?}"
        );
    };
    let forgotten = ForgottenProject {
        project_id: "a".into(),
        generation: 1,
        source_ids: vec![],
    };
    for _ in 0..20 {
        let home = Home::new();
        let (person, worker) = (home.enabled(), home.open());
        assert!(worker.status().unwrap().enabled);
        race(
            || {
                person.forget("a", 0, &[]).unwrap();
            },
            || {
                written_or_stale(worker.save_piece(&late, None, 0));
                written_or_stale(worker.save_lends(&[lend("시도", &late)], &[generation("a", 0)]));
            },
        );
        race(
            || {
                person.configure(false, &ids(&["b"]), false).unwrap();
            },
            || {
                worker.save_progress(&progress).unwrap();
                worker.add_projects(&["a", "b", "c"].map(project)).unwrap();
            },
        );
        assert_eq!(
            everything(&home.open()),
            Everything {
                status: ContextStatus {
                    enabled: false,
                    progress,
                    claude_talks: false
                },
                projects: vec![
                    Project {
                        locked: true,
                        ..project("b")
                    },
                    project("c")
                ],
                pieces: vec![],
                lends: vec![],
                forgotten: vec![forgotten.clone(), marker_of_the_repository(&forgotten)],
            }
        );
    }
}

fn change_file(store: &SqliteProjectContextStore, sql: &str) {
    let mut db = store.db.lock().unwrap();
    db.as_mut().unwrap().parts().0.execute_batch(sql).unwrap();
}

/// 읽기는 꺼짐이나 빈 값이 아니라 오류이고, 쓰기는 거절되며 파일은 그대로이다.
fn assert_closed_to_us(home: &Home) {
    let bytes = fs::read(home.ledger()).unwrap();
    let store = home.open();
    assert_storage(store.status());
    assert_storage(store.projects());
    assert_storage(store.pieces(&ids(&["a"])));
    assert_storage(store.configure(true, &[], false));
    assert_storage(store.add_projects(&[project("c")]));
    assert_storage(store.save_piece(&decision("a", "1", "글"), None, 0));
    assert_eq!(fs::read(home.ledger()).unwrap(), bytes);
}

#[test]
fn a_newer_or_damaged_ledger_is_an_error_and_stays_as_it_is() {
    for sql in [
        "PRAGMA user_version = 2",
        "PRAGMA user_version = 0",
        "DROP TABLE lends",
        "CREATE TABLE other (id TEXT)",
    ] {
        let home = Home::new();
        let store = home.enabled();
        change_file(&store, sql);
        // 열어 둔 장부도 거래마다 다시 본다.
        assert_storage(store.status());
        drop(store);
        assert_closed_to_us(&home);
    }
    let home = Home::new();
    drop(home.enabled());
    fs::write(home.ledger(), b"not a ledger").unwrap();
    assert_closed_to_us(&home);
}

#[test]
fn a_damaged_value_is_an_error_that_does_not_quote_it() {
    let home = Home::new();
    let store = home.enabled();
    for table in ["status", "projects"] {
        let sql = format!("UPDATE {table} SET payload='{{\"남의 글\":1}}'");
        change_file(&store, &sql);
    }
    for error in [store.status().unwrap_err(), store.projects().unwrap_err()] {
        assert!(matches!(error, ProjectContextStoreError::Storage(_)));
        assert!(!format!("{error} {error:?}").contains("남의 글"));
    }
}

#[test]
fn a_first_write_that_stopped_before_the_tables_starts_again() {
    let home = Home::new();
    drop(home.enabled());
    fs::write(home.ledger(), []).unwrap();
    assert!(!home.open().status().unwrap().enabled);
    assert!(home.enabled().status().unwrap().enabled);
}
