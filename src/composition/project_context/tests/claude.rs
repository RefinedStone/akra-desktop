//! 이 PC 의 Claude Code 대화이다 (#4585). 기록은 지어낸 것이고, 읽는 것은 제품의 것이다.
use serde_json::json;

use super::*;
use crate::adapter::outbound::claude_cli::{ClaudeGatewayUpstream, ClaudeTalks};

const TERRACE: &str = "테라스 좌석은 비가 오면 닫기로 정했습니다";
const WATER: &str = "수영 기록은 화요일마다 적습니다";
/// 사람의 줄과 답의 줄이다. 진짜 기록의 id 와 같은 모양이다.
const ASKED: &str = "5b0f3a52-7c1e-4d0b-9a65-2f1c8e7d4b10";
const ANSWERED: &str = "c3d9e1f4-08ab-4e52-b7f6-91a2d4c6e833";

/// 부른 수를 센다. 부르지 않으면 기록 파일도 열지 않는다.
pub(super) struct Claude {
    records: PathBuf,
    talks: ClaudeTalks,
    lists: AtomicUsize,
    reads: AtomicUsize,
}

impl Claude {
    pub(super) fn new(home: &Path) -> Self {
        let config = home.join("claude");
        let records = config.join("projects").join("-work");
        std::fs::create_dir_all(&records).unwrap();
        let host = ClaudeGatewayUpstream::open(&home.join("claude-host"), config, false).unwrap();
        Self {
            records,
            talks: host.talks(),
            lists: AtomicUsize::default(),
            reads: AtomicUsize::default(),
        }
    }

    fn calls(&self) -> (usize, usize) {
        let count = |calls: &AtomicUsize| calls.load(Ordering::SeqCst);
        (count(&self.lists), count(&self.reads))
    }

    /// 물음 하나와 답 하나이다. 도구의 출력도 있다.
    fn wrote(&self, session: &str, cwd: &str, answer: &str) {
        let line = |kind: &str, id: &str, parent: Option<&str>, content| {
            json!({
                "type": kind, "uuid": id, "parentUuid": parent, "cwd": cwd, "entrypoint": "cli",
                "timestamp": "2026-01-01T00:00:00Z", "message": { "content": content },
            })
        };
        let output = json!([{ "type": "tool_result", "tool_use_id": "t", "content": "빼는 출력" }]);
        let text = json!([{ "type": "text", "text": answer }]);
        let lines = [
            line("user", ASKED, None, json!("어떻게 정했지?")),
            line("user", "tool", Some(ASKED), output),
            line("assistant", ANSWERED, Some("tool"), text),
        ];
        let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(self.records.join(format!("{session}.jsonl")), lines).unwrap();
    }
}

impl TalkSourcePort for Claude {
    fn talks(&self) -> Result<Vec<Talk>> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        self.talks.talks()
    }

    fn talk_after(&self, talk_id: &str, position: Option<&str>) -> Result<TalkPage> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.talks.talk_after(talk_id, position)
    }
}

/// Codex 에서도 쓰는 예약 앱의 대화 하나와, Claude Code 에서만 쓴 수영의 대화 하나이다.
fn world() -> World {
    let world = World::new();
    let claude = &world.claude;
    claude.wrote("terrace", &world.folder("sample-booking"), TERRACE);
    claude.wrote("water", &world.folder("sample-swim"), WATER);
    world
}

/// 프로젝트의 이름, 잠금, 대화 수이다.
fn listed(world: &World) -> Vec<(String, bool, u64)> {
    let projects = world.context().list().unwrap().projects.into_iter();
    let mut rows: Vec<_> = projects
        .map(|it| (it.project.name, it.project.locked, it.talks))
        .collect();
    rows.sort();
    rows
}

fn row(name: &str, locked: bool, talks: u64) -> (String, bool, u64) {
    (format!("sample-{name}"), locked, talks)
}

fn quote(world: &World) -> PutPieceRequest {
    let booking = world.project("sample-booking");
    let source = format!(r#"claude:claude-terrace:["{ASKED}","{ANSWERED}"]"#);
    piece(&booking, SourceKind::Talk, &source, TERRACE)
}

#[test]
fn records_stay_closed_for_a_person_who_did_not_answer() {
    let mut world = world();
    world.turn_on();
    world.collected(3);
    assert_eq!(
        listed(&world),
        [row("booking", false, 2), row("memo", false, 1)]
    );
    assert!(world.texts("테라스").is_empty());
    let refused = world.context().put_piece(quote(&world)).unwrap_err();
    assert_eq!(refused.to_string(), "source_missing");
    // 앞 판에서 맥락을 켠 사람의 장부에는 답이 없다. 다시 켜도 묻기 전에는 열지 않는다.
    world.restart();
    world.collected(3);
    assert_eq!(world.claude.calls(), (0, 0));
}

#[test]
fn an_answer_before_turning_on_shows_the_projects_first_and_reads_them_after() {
    let world = world();
    assert!(world.context().set_claude(true).unwrap().claude_talks);
    let all = [
        row("booking", false, 3),
        row("memo", false, 1),
        row("swim", false, 1),
    ];
    assert_eq!(listed(&world), all);
    assert_eq!(world.claude.calls().1, 0);
    assert!(!world.files().exists());

    let swim = world.project("sample-swim").id;
    let request = ConfigureRequest {
        enabled: true,
        locked_projects: vec![swim],
    };
    world.context().configure(request).unwrap();
    world.collected(5);
    assert!(listed(&world).contains(&row("swim", true, 1)));
    assert_eq!(world.texts("테라스"), [TERRACE]);
    assert!(
        world.texts("수영").is_empty(),
        "a locked project is not read"
    );
    assert!(!world.stored("빼는 출력"));
    // 답이 가리킨 원본을 연다.
    let put = world.context().put_piece(quote(&world)).unwrap();
    assert_eq!(put.text, TERRACE);
}

#[test]
fn a_project_that_the_person_saw_and_left_open_stays_open() {
    let world = world();
    world.context().set_claude(true).unwrap();
    let seen = listed(&world);
    world.turn_on();
    world.collected(5);
    assert_eq!(listed(&world), seen);
    assert!(seen.contains(&row("swim", false, 1)));
}

/// 기록을 읽는 쪽은 열지 못한 폴더를 알리지 않는다. 동의할 때 보이지 않은 프로젝트도 잠근 채로 들어온다.
#[test]
fn a_project_whose_records_could_not_be_opened_at_the_answer_is_locked_when_it_returns() {
    let world = world();
    world.turn_on();
    world.collected(3);
    let records = &world.claude.records;
    let away = records.with_file_name("away");
    let aside = world.home.0.join("aside");
    std::fs::rename(records, &aside).unwrap();
    std::fs::write(records, "a file where the folder was").unwrap();
    world.context().set_claude(true).unwrap();
    world.collected(3);
    std::fs::remove_file(records).unwrap();
    std::fs::rename(&aside, &away).unwrap();
    listed(&world);
    world.collected(5);
    assert!(listed(&world).contains(&row("swim", true, 1)));
}

#[test]
fn a_later_answer_locks_claude_only_projects_and_taking_it_back_keeps_them_listed() {
    let mut world = world();
    world.turn_on();
    world.collected(3);
    world.context().set_claude(true).unwrap();
    world.collected(5);
    let all = [
        row("booking", false, 3),
        row("memo", false, 1),
        row("swim", true, 1),
    ];
    assert_eq!(listed(&world), all);
    // 답은 다시 켜도 남는다.
    world.restart();
    world.collected(5);
    assert!(world.context().status().unwrap().claude_talks);

    assert!(!world.context().set_claude(false).unwrap().claude_talks);
    world.collected(3);
    let calls = world.claude.calls();
    let left = [
        row("booking", false, 2),
        row("memo", false, 1),
        row("swim", true, 1),
    ];
    assert_eq!(listed(&world), left);
    let swim = world.project("sample-swim");
    assert!(world.stored(WATER));
    let request = ForgetRequest {
        project_id: swim.id,
        expected_generation: swim.generation,
    };
    let forgotten = world.context().forget(request).unwrap();
    assert_eq!(forgotten.source_ids, ["claude:claude-water"]);
    assert!(!world.stored(WATER));
    assert_eq!(world.claude.calls(), calls);

    // 다시 답해도 잊은 프로젝트는 돌아오지 않는다. 맥락을 끄면 답도 없어진다.
    world.context().set_claude(true).unwrap();
    world.collected(4);
    assert_eq!(listed(&world), all[..2]);
    world.context().configure(configure(false)).unwrap();
    world.turn_on();
    assert!(!world.context().status().unwrap().claude_talks);
}
