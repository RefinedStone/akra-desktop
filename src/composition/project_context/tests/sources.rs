//! 이 컴퓨터의 git 과 GitHub 의 출처이다 (#4588). git 은 진짜이고 GitHub 과 문서의 장부는 지어낸 것이다.
use super::*;

const A_FILE: &str = "하나\n환불은 전액이다\n셋\n";

/// 아는 것은 7번과 12번이다. 물은 수를 센다.
#[derive(Default)]
struct Github {
    asked: AtomicUsize,
    down: AtomicBool,
}

impl ExternalResourceVersionPort for Github {
    fn kind(&self) -> &'static str {
        "github"
    }

    fn current_version(&self, resource: &ExternalResourceRef) -> Result<String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let known = ["acme/widgets#7", "acme/widgets#12"].contains(&&*resource.key);
        anyhow::ensure!(known && !self.down.load(Ordering::SeqCst), "unknown");
        Ok("2026-12-30T00:00:00Z".into())
    }
}

pub(super) fn git(folder: &str, args: &[&str]) -> String {
    let output = crate::test_utils::git_command()
        .args(["-C", folder, "-c", "core.hooksPath="])
        .args(["-c", "commit.gpgSign=false", "-c", "user.name=Akra Test"])
        .args(["-c", "user.email=akra@example.invalid"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// `src/a.rs` 가 있는 저장소를 만들고 그 커밋을 준다. `origin/dev` 가 그 커밋이다.
fn repository(folder: &str, remote: &str) -> String {
    std::fs::create_dir_all(Path::new(folder).join("src")).unwrap();
    std::fs::write(Path::new(folder).join("src/a.rs"), A_FILE).unwrap();
    git(folder, &["init", "--quiet"]);
    git(folder, &["remote", "add", "origin", remote]);
    git(folder, &["add", "."]);
    git(folder, &["commit", "--quiet", "-m", "first"]);
    git(folder, &["update-ref", "refs/remotes/origin/dev", "HEAD"]);
    git(folder, &["rev-parse", "HEAD"])
}

fn outside(world: &World, github: &Arc<Github>) {
    // 문서의 장부는 이 폴더에 이은 것만 안다. 9번은 이은 뒤에 없어졌고, 노션은 물을 곳이 없다.
    let documents = |cwd: String| {
        let known = cwd.ends_with("sample-booking");
        let linked = [
            ("github", "acme/widgets#7"),
            ("github", "acme/widgets#9"),
            ("notion", "a-page"),
        ];
        let linked = linked.into_iter().filter(|_| known);
        let document = |(kind, key): (&str, &str)| ContextResource {
            kind: kind.into(),
            key: key.into(),
            url: format!("https://example.invalid/{key}"),
            title: String::new(),
            source: "user".into(),
            first_seen_at: String::new(),
            changed: false,
            version_checked_at: None,
            confirmed_version: None,
            current_version: None,
        };
        Ok(linked.map(document).collect())
    };
    let outside = Outside {
        versions: vec![github.clone()],
        documents: Box::new(documents),
    };
    assert!(world.context().sources.outside.set(outside).is_ok());
}

/// 예약 앱만 저장소이다. 메모는 저장소가 아닌 폴더이다.
fn opened() -> (World, Arc<Github>, String) {
    let world = World::new();
    let booking = world.folder("sample-booking");
    let sha = repository(&booking, "https://github.com/acme/widgets.git");
    crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(&booking)
        .unwrap();
    let github = Arc::default();
    outside(&world, &github);
    world.turn_on();
    world.collected(3);
    (world, github, sha)
}

fn state(mut request: PutPieceRequest) -> PutPieceRequest {
    request.piece.kind = PieceKind::State;
    request.piece.ask = None;
    request
}

#[test]
fn a_source_is_opened_only_in_its_own_project_and_a_file_keeps_its_commit() {
    let (world, _, sha) = opened();
    let (booking, memo) = (
        world.project("sample-booking"),
        world.project("sample-memo"),
    );
    let put = |project: &Project, kind, source_ref: &str| {
        let put = piece(project, kind, source_ref, source_ref);
        world.context().put_piece(put).map(|it| it.source_ref)
    };
    use SourceKind::{Commit, Document, File, PullRequest, Web};
    let good = [
        (Commit, sha.clone(), sha.clone()),
        (
            File,
            format!("{sha}:src/a.rs:2-3"),
            format!("{sha}:src/a.rs:2-3"),
        ),
        (
            File,
            "origin/dev:src/a.rs".into(),
            format!("{sha}:src/a.rs"),
        ),
        (
            PullRequest,
            "acme/widgets#12".into(),
            "acme/widgets#12".into(),
        ),
        (
            Document,
            "github:acme/widgets#7".into(),
            "github:acme/widgets#7".into(),
        ),
    ];
    let missing = || Err(ProjectContextError::Refused("source_missing".into()));
    for (kind, source_ref, kept) in &good {
        assert_eq!(put(&memo, *kind, source_ref), missing(), "{source_ref}");
        assert_eq!(put(&booking, *kind, source_ref), Ok(kept.clone()));
    }
    for (kind, source_ref) in [
        (Commit, sha[..12].to_owned()),
        (Commit, "0".repeat(40)),
        (Commit, "HEAD".into()),
        (File, "src/a.rs:2".into()),
        (File, "HEAD:src/a.rs".into()),
        (File, format!("{sha}:src/a.rs:4")),
        (File, format!("{sha}:src/a.rs:0")),
        (File, format!("{sha}:src/a.rs:3-2")),
        (File, format!("{sha}:src")),
        (File, format!("{sha}:../sample-booking/src/a.rs")),
        (
            File,
            format!("{sha}:{}/src/a.rs", world.folder("sample-booking")),
        ),
        (File, format!("{sha}:.git/config")),
        (PullRequest, "acme/widgets#13".into()),
        (PullRequest, "acme/widgets#0".into()),
        (PullRequest, "acme/other#12".into()),
        (Document, "github:acme/widgets#8".into()),
        (Document, "github:acme/widgets#9".into()),
        (Document, "notion:a-page".into()),
        (Web, "https://example.invalid/guide".into()),
    ] {
        assert_eq!(put(&booking, kind, &source_ref), missing(), "{source_ref}");
    }
}

/// 밖에는 넣을 때 한 번만 묻는다. 끊겨 있어도 목록과 찾기에서 기록이 사라지지 않는다.
#[test]
fn listing_and_finding_ask_nobody_and_keep_the_records_without_a_network() {
    for (kind, source_ref) in [
        (SourceKind::PullRequest, "acme/widgets#12"),
        (SourceKind::Document, "github:acme/widgets#7"),
    ] {
        let (world, github, _) = opened();
        let booking = world.project("sample-booking");
        let put = |text: &str| {
            let request = piece(&booking, kind, source_ref, text);
            world.context().put_piece(state(request))
        };
        let kept = put("환불 화면을 합쳤다").unwrap();
        assert_eq!(kept.source_version.as_deref(), Some("2026-12-30T00:00:00Z"));
        github.down.store(true, Ordering::SeqCst);
        assert_eq!(
            put("다른 말이다"),
            Err(ProjectContextError::Refused("source_missing".into()))
        );
        let asked = github.asked.load(Ordering::SeqCst);
        let listed = world.context().list().unwrap().pieces;
        assert_eq!((listed.len(), listed[0].status), (1, PieceStatus::Current));
        assert_eq!(world.context().find(find("환불")).unwrap().pieces.len(), 1);
        assert_eq!(github.asked.load(Ordering::SeqCst), asked);
    }
}

/// 꺼져 있으면 저장소도 GitHub 도 보지 않는다.
#[test]
fn nothing_is_opened_while_the_context_is_off() {
    let (world, github, _) = opened();
    let booking = world.project("sample-booking");
    world.context().configure(configure(false)).unwrap();
    let request = piece(&booking, SourceKind::PullRequest, "acme/widgets#12", "글");
    assert_eq!(
        world.context().put_piece(request),
        Err(ProjectContextError::Disabled)
    );
    assert_eq!(github.asked.load(Ordering::SeqCst), 0);
}

/// 저장소가 바뀌어 커밋이 없어지면 상태는 "출처 없음" 이고, 결정은 그대로 남는다.
#[test]
fn a_gone_source_marks_a_state_and_leaves_a_decision() {
    let (world, _, sha) = opened();
    let booking = world.project("sample-booking");
    let file = format!("{sha}:src/a.rs:2");
    for request in [
        piece(&booking, SourceKind::File, &file, "환불은 전액이다"),
        state(piece(&booking, SourceKind::File, &file, "환불 글이 있다")),
    ] {
        world.context().put_piece(request).unwrap();
    }
    let git_folder = Path::new(&world.folder("sample-booking")).join(".git/objects");
    std::fs::rename(&git_folder, git_folder.with_file_name("gone")).unwrap();
    let listed = world.context().list().unwrap().pieces;
    let status = |kind| {
        listed
            .iter()
            .find(|it| it.piece.kind == kind)
            .unwrap()
            .status
    };
    assert_eq!(status(PieceKind::Decision), PieceStatus::Current);
    assert_eq!(status(PieceKind::State), PieceStatus::SourceMissing);
}
